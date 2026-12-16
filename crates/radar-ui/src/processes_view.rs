//! **Processes (Dev Radar)** tab: quick filter chips, sortable flat table,
//! and collapsible parent-child process tree with vector guides & subtree memory.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Pos2, RichText, Sense,
    Stroke, StrokeKind, Ui, Vec2,
};
use egui_extras::{Column, TableBuilder};
use radar_core::{
    filter_processes, format_bytes, is_system_noise, ActionRequest, FilterOptions, KillMode,
    KillScope, OriginFilter, ProcessIdentity, ProcessInfo, ProcessOrigin, ProcessTree, SortColumn,
    SystemSnapshot,
};

use crate::overlays::{requires_kill_confirmation, PendingKillConfirm};
use crate::theme::{
    action_button, badge_pill, blend, clickable_pill, compact_dev_title, empty_state,
    paint_sort_arrow, paint_tree_chevron, truncate_ellipsis, RadarPalette,
};
use crate::{QuickFilter, RadarUiState, ViewMode};

/// Threshold for the `High Mem` quick filter chip (256 MB).
pub const HIGH_MEM_THRESHOLD_BYTES: u64 = 256 * 1024 * 1024;

/// Active table column sort key for the Processes tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProcessSortKey {
    #[default]
    Relevance,
    Process,
    Cwd,
    Ports,
    Memory,
    Cpu,
}

impl ProcessSortKey {
    pub fn to_core_sort(self) -> SortColumn {
        match self {
            ProcessSortKey::Relevance => SortColumn::Relevance,
            ProcessSortKey::Process => SortColumn::Name,
            ProcessSortKey::Cwd => SortColumn::Name,
            ProcessSortKey::Ports => SortColumn::Port,
            ProcessSortKey::Memory => SortColumn::Memory,
            ProcessSortKey::Cpu => SortColumn::Cpu,
        }
    }

    pub fn default_descending(self) -> bool {
        match self {
            ProcessSortKey::Relevance => true,
            ProcessSortKey::Process | ProcessSortKey::Cwd | ProcessSortKey::Ports => false,
            ProcessSortKey::Memory | ProcessSortKey::Cpu => true,
        }
    }
}

/// Counts displayed on the quick filter chips.
#[derive(Debug, Clone, Copy, Default)]
struct QuickChipCounts {
    all: usize,
    listening: usize,
    high_mem: usize,
    windows: usize,
    wsl: usize,
}

/// One flattened visual row for Tree Mode rendering.
#[derive(Debug, Clone)]
struct VisualTreeRow {
    proc_idx: usize,
    depth: usize,
    /// For each ancestor depth `0..depth`, whether that ancestor still has a following sibling
    /// (so a continuous vertical guide line should be drawn at that column).
    ancestor_has_next: Vec<bool>,
    is_last_sibling: bool,
    has_children: bool,
    is_collapsed: bool,
    descendant_count: usize,
    subtree_memory_bytes: u64,
}

/// Compute the filtered and sorted list of processes for the Processes tab (used by both
/// Flat & Tree views, keyboard navigation, and unit tests).
pub fn compute_visible_processes<'a>(
    snapshot: &'a SystemSnapshot,
    state: &RadarUiState,
) -> Vec<&'a ProcessInfo> {
    let all_procs: Vec<ProcessInfo> = snapshot.all_processes().into_iter().cloned().collect();
    let mut opts = state.filter.clone();
    opts.sort_by = state.process_sort.to_core_sort();
    opts.sort_descending = state.filter.sort_descending;

    match state.quick_filter {
        QuickFilter::All => {}
        QuickFilter::Listening => opts.only_with_ports = true,
        QuickFilter::HighMem => {}
        QuickFilter::Windows => opts.origin = OriginFilter::WindowsOnly,
        QuickFilter::Wsl => opts.origin = OriginFilter::WslOnly,
    }

    let mut filtered = filter_processes(&all_procs, &opts);
    if state.quick_filter == QuickFilter::HighMem {
        filtered.retain(|fp| fp.process.memory_bytes >= HIGH_MEM_THRESHOLD_BYTES);
    }

    // Map back to borrowed `&'a ProcessInfo` in `snapshot` cleanly by `(origin, pid)`
    let mut lookup: HashMap<(ProcessOrigin, u32), &'a ProcessInfo> =
        HashMap::with_capacity(all_procs.len());
    for proc in snapshot.all_processes() {
        lookup.insert((proc.origin.clone(), proc.pid), proc);
    }

    let mut out: Vec<&'a ProcessInfo> = filtered
        .into_iter()
        .filter_map(|fp| lookup.get(&(fp.process.origin.clone(), fp.process.pid)).copied())
        .collect();

    // Custom sort overrides where `radar_core::SortColumn` has different polarity or lacks CWD
    let desc = state.filter.sort_descending;
    match state.process_sort {
        ProcessSortKey::Relevance => {} // Already ordered by relevance score from filter_processes
        ProcessSortKey::Process => {
            out.sort_by(|a, b| {
                let ta = compact_dev_title(&a.dev.badge, a.display_title()).to_ascii_lowercase();
                let tb = compact_dev_title(&b.dev.badge, b.display_title()).to_ascii_lowercase();
                let ord = ta.cmp(&tb);
                let ordered = if desc { ord.reverse() } else { ord };
                ordered.then_with(|| a.pid.cmp(&b.pid))
            });
        }
        ProcessSortKey::Cwd => {
            out.sort_by(|a, b| {
                let ca = cwd_sort_key(a);
                let cb = cwd_sort_key(b);
                let ord = match (ca.is_empty(), cb.is_empty()) {
                    (true, true) => Ordering::Equal,
                    (true, false) => Ordering::Greater, // Always push empty CWDs to bottom
                    (false, true) => Ordering::Less,
                    (false, false) => {
                        let c = ca.cmp(&cb);
                        if desc { c.reverse() } else { c }
                    }
                };
                ord.then_with(|| a.pid.cmp(&b.pid))
            });
        }
        ProcessSortKey::Ports => {
            out.sort_by(|a, b| {
                let pa = a.ports.iter().map(|p| p.port).min();
                let pb = b.ports.iter().map(|p| p.port).min();
                let ord = match (pa, pb) {
                    (None, None) => Ordering::Equal,
                    (None, Some(_)) => Ordering::Greater, // Push non-listening to bottom
                    (Some(_), None) => Ordering::Less,
                    (Some(x), Some(y)) => {
                        let c = x.cmp(&y);
                        if desc { c.reverse() } else { c }
                    }
                };
                ord.then_with(|| a.pid.cmp(&b.pid))
            });
        }
        ProcessSortKey::Memory => {
            out.sort_by(|a, b| {
                let ord = a.memory_bytes.cmp(&b.memory_bytes);
                let ordered = if desc { ord.reverse() } else { ord };
                ordered.then_with(|| a.pid.cmp(&b.pid))
            });
        }
        ProcessSortKey::Cpu => {
            out.sort_by(|a, b| {
                let ord = a
                    .cpu_percent
                    .partial_cmp(&b.cpu_percent)
                    .unwrap_or(Ordering::Equal);
                let ordered = if desc { ord.reverse() } else { ord };
                ordered.then_with(|| a.pid.cmp(&b.pid))
            });
        }
    }

    out
}

/// Ordered list of visible [`ProcessIdentity`] entries in the Processes tab (respects Flat vs Tree
/// order so `↑`/`↓` keyboard navigation walks the exact rows shown on screen).
pub fn visible_process_identities(
    snapshot: &SystemSnapshot,
    state: &RadarUiState,
) -> Vec<ProcessIdentity> {
    let procs = compute_visible_processes(snapshot, state);
    match state.view_mode {
        ViewMode::FlatList => procs.into_iter().map(ProcessInfo::identity).collect(),
        ViewMode::ProcessTree => {
            let owned: Vec<ProcessInfo> = procs.iter().map(|p| (*p).clone()).collect();
            let tree = ProcessTree::build(&owned);
            let rows = build_visual_tree_rows(&owned, &tree, &state.collapsed_nodes);
            rows.into_iter()
                .map(|r| owned[r.proc_idx].identity())
                .collect()
        }
    }
}

fn cwd_sort_key(p: &ProcessInfo) -> String {
    p.dev
        .short_cwd
        .as_deref()
        .or(p.dev.project_name.as_deref())
        .or(p.cwd.as_deref())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn compute_chip_counts(snapshot: &SystemSnapshot, state: &RadarUiState) -> QuickChipCounts {
    let all_procs: Vec<ProcessInfo> = snapshot.all_processes().into_iter().cloned().collect();
    let opts = FilterOptions {
        query: state.filter.query.clone(),
        show_system: state.filter.show_system,
        only_with_ports: false,
        origin: OriginFilter::All,
        category: state.filter.category,
        sort_by: SortColumn::Relevance,
        sort_descending: true,
    };
    let base = filter_processes(&all_procs, &opts);
    let mut counts = QuickChipCounts {
        all: base.len(),
        ..Default::default()
    };
    for fp in base {
        if !fp.process.ports.is_empty() {
            counts.listening += 1;
        }
        if fp.process.memory_bytes >= HIGH_MEM_THRESHOLD_BYTES {
            counts.high_mem += 1;
        }
        if fp.process.origin.is_windows() {
            counts.windows += 1;
        } else {
            counts.wsl += 1;
        }
    }
    counts
}

/// Render the **Processes (Dev Radar)** tab.
pub fn show_processes_tab(
    ui: &mut Ui,
    state: &mut RadarUiState,
    snapshot: &SystemSnapshot,
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let counts = compute_chip_counts(snapshot, state);

    // --- Quick Filter Chips Bar ---
    egui::Frame::NONE
        .fill(p.bg_canvas)
        .inner_margin(Margin {
            left: 14,
            right: 14,
            top: 8,
            bottom: 6,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                quick_chip(
                    ui,
                    "All",
                    counts.all,
                    state.quick_filter == QuickFilter::All,
                    p.accent_sky,
                    p,
                    || state.quick_filter = QuickFilter::All,
                );
                quick_chip(
                    ui,
                    "Listening",
                    counts.listening,
                    state.quick_filter == QuickFilter::Listening,
                    p.emerald,
                    p,
                    || state.quick_filter = QuickFilter::Listening,
                );
                quick_chip(
                    ui,
                    "High Mem",
                    counts.high_mem,
                    state.quick_filter == QuickFilter::HighMem,
                    p.amber,
                    p,
                    || state.quick_filter = QuickFilter::HighMem,
                );
                quick_chip(
                    ui,
                    "Windows",
                    counts.windows,
                    state.quick_filter == QuickFilter::Windows,
                    p.accent_sky,
                    p,
                    || state.quick_filter = QuickFilter::Windows,
                );
                quick_chip(
                    ui,
                    "WSL",
                    counts.wsl,
                    state.quick_filter == QuickFilter::Wsl,
                    p.teal,
                    p,
                    || state.quick_filter = QuickFilter::Wsl,
                );

                // Right side hints & reset sort
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if state.process_sort != ProcessSortKey::Relevance
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Reset sort")
                                        .size(11.0)
                                        .color(p.accent_sky),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        state.process_sort = ProcessSortKey::Relevance;
                        state.filter.sort_by = SortColumn::Relevance;
                        state.filter.sort_descending = true;
                    }

                    if state.view_mode == ViewMode::ProcessTree
                        && !state.collapsed_nodes.is_empty()
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Expand all")
                                        .size(11.0)
                                        .color(p.text_secondary),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        state.collapsed_nodes.clear();
                    }
                });
            });
        });

    let visible = compute_visible_processes(snapshot, state);
    if visible.is_empty() {
        let subtitle = if !state.filter.query.is_empty() {
            format!(
                "No processes match \"{}\". Press Esc to clear search.",
                state.filter.query
            )
        } else if !state.filter.show_system {
            "No developer processes match the active filter. Try toggling \"Show System\".".into()
        } else {
            "No processes match the current filter.".into()
        };
        empty_state(ui, "No matching processes", &subtitle, p);
        return;
    }

    match state.view_mode {
        ViewMode::FlatList => {
            show_flat_table(ui, state, &visible, full_tree, actions, p);
        }
        ViewMode::ProcessTree => {
            show_tree_table(ui, state, &visible, full_tree, actions, p);
        }
    }
}

fn show_flat_table(
    ui: &mut Ui,
    state: &mut RadarUiState,
    visible: &[&ProcessInfo],
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let selected_idx = state.selected.as_ref().and_then(|sel| {
        visible
            .iter()
            .position(|proc| proc.origin == sel.origin && proc.pid == sel.pid)
    });

    let mut next_selected: Option<ProcessIdentity> = None;
    let mut filter_port: Option<u16> = None;

    egui::Frame::NONE
        .inner_margin(Margin::symmetric(12, 0))
        .show(ui, |ui| {
            let mut builder = TableBuilder::new(ui)
                .id_salt("radar_processes_flat_table")
                .striped(true)
                .sense(Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center))
                .auto_shrink([false, false])
                .column(Column::remainder().at_least(230.0).clip(true)) // Process
                .column(Column::initial(168.0).at_least(105.0).clip(true)) // CWD / Project
                .column(Column::initial(118.0).at_least(80.0).clip(true)) // Ports
                .column(Column::exact(84.0)) // Memory
                .column(Column::exact(60.0)) // CPU
                .column(Column::exact(106.0)); // Actions

            if state.scroll_to_selected {
                if let Some(idx) = selected_idx {
                    builder = builder.scroll_to_row(idx, None);
                }
                state.scroll_to_selected = false;
            }

            builder
                .header(26.0, |mut header| {
                    header.col(|ui| {
                        sort_header_cell(ui, "PROCESS", ProcessSortKey::Process, false, state, p);
                    });
                    header.col(|ui| {
                        sort_header_cell(ui, "CWD / PROJECT", ProcessSortKey::Cwd, false, state, p);
                    });
                    header.col(|ui| {
                        sort_header_cell(ui, "PORTS", ProcessSortKey::Ports, false, state, p);
                    });
                    header.col(|ui| {
                        sort_header_cell(ui, "MEMORY", ProcessSortKey::Memory, true, state, p);
                    });
                    header.col(|ui| {
                        sort_header_cell(ui, "CPU", ProcessSortKey::Cpu, true, state, p);
                    });
                    header.col(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new("ACTIONS")
                                    .size(10.5)
                                    .strong()
                                    .color(p.text_muted),
                            );
                        });
                    });
                })
                .body(|body| {
                    body.rows(44.0, visible.len(), |mut row| {
                        let proc = visible[row.index()];
                        let is_selected = state
                            .selected
                            .as_ref()
                            .is_some_and(|s| s.origin == proc.origin && s.pid == proc.pid);
                        row.set_selected(is_selected);

                        let mut row_action_clicked = false;
                        let desc_count = full_tree
                            .descendants_postorder(&proc.origin, proc.pid)
                            .len()
                            .saturating_sub(1);

                        // Col 0: Runtime badge + Dev title + raw exe / PID
                        row.col(|ui| {
                            render_process_cell(ui, proc, is_selected, p);
                        });

                        // Col 1: Shortened CWD / Project
                        row.col(|ui| {
                            render_cwd_cell(ui, proc, p);
                        });

                        // Col 2: Listening Port Pills
                        row.col(|ui| {
                            if let Some(port) = render_ports_cell(ui, proc, p) {
                                filter_port = Some(port);
                                row_action_clicked = true;
                            }
                        });

                        // Col 3: Memory
                        row.col(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format_bytes(proc.memory_bytes))
                                        .monospace()
                                        .size(11.8)
                                        .color(p.memory_color(proc.memory_bytes)),
                                );
                            });
                        });

                        // Col 4: CPU %
                        row.col(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!("{:.1}%", proc.cpu_percent))
                                        .monospace()
                                        .size(11.8)
                                        .color(p.cpu_color(proc.cpu_percent)),
                                );
                            });
                        });

                        // Col 5: Kill & Tree buttons
                        row.col(|ui| {
                            if render_row_actions(ui, proc, desc_count, state, actions, p) {
                                row_action_clicked = true;
                            }
                        });

                        if row.response().clicked() && !row_action_clicked {
                            next_selected = Some(proc.identity());
                        }
                    });
                });
        });

    if let Some(id) = next_selected {
        state.selected = Some(id);
    }
    if let Some(port) = filter_port {
        state.filter.query = format!(":{port}");
    }
}

fn show_tree_table(
    ui: &mut Ui,
    state: &mut RadarUiState,
    visible: &[&ProcessInfo],
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let owned: Vec<ProcessInfo> = visible.iter().map(|proc| (*proc).clone()).collect();
    let local_tree = ProcessTree::build(&owned);
    let tree_rows = build_visual_tree_rows(&owned, &local_tree, &state.collapsed_nodes);

    let selected_idx = state.selected.as_ref().and_then(|sel| {
        tree_rows.iter().position(|r| {
            let proc = &owned[r.proc_idx];
            proc.origin == sel.origin && proc.pid == sel.pid
        })
    });

    let mut next_selected: Option<ProcessIdentity> = None;
    let mut toggle_collapse: Option<(ProcessOrigin, u32)> = None;
    let mut filter_port: Option<u16> = None;

    egui::Frame::NONE
        .inner_margin(Margin::symmetric(12, 0))
        .show(ui, |ui| {
            let mut builder = TableBuilder::new(ui)
                .id_salt("radar_processes_tree_table")
                .striped(true)
                .sense(Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center))
                .auto_shrink([false, false])
                .column(Column::remainder().at_least(250.0).clip(true)) // Process Tree
                .column(Column::initial(155.0).at_least(100.0).clip(true)) // CWD
                .column(Column::initial(114.0).at_least(80.0).clip(true)) // Ports
                .column(Column::exact(96.0)) // Memory (+ subtree)
                .column(Column::exact(60.0)) // CPU
                .column(Column::exact(106.0)); // Actions

            if state.scroll_to_selected {
                if let Some(idx) = selected_idx {
                    builder = builder.scroll_to_row(idx, None);
                }
                state.scroll_to_selected = false;
            }

            builder
                .header(26.0, |mut header| {
                    header.col(|ui| {
                        sort_header_cell(
                            ui,
                            "PROCESS HIERARCHY",
                            ProcessSortKey::Process,
                            false,
                            state,
                            p,
                        );
                    });
                    header.col(|ui| {
                        sort_header_cell(ui, "CWD / PROJECT", ProcessSortKey::Cwd, false, state, p);
                    });
                    header.col(|ui| {
                        sort_header_cell(ui, "PORTS", ProcessSortKey::Ports, false, state, p);
                    });
                    header.col(|ui| {
                        sort_header_cell(ui, "MEMORY", ProcessSortKey::Memory, true, state, p);
                    });
                    header.col(|ui| {
                        sort_header_cell(ui, "CPU", ProcessSortKey::Cpu, true, state, p);
                    });
                    header.col(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new("ACTIONS")
                                    .size(10.5)
                                    .strong()
                                    .color(p.text_muted),
                            );
                        });
                    });
                })
                .body(|body| {
                    body.rows(46.0, tree_rows.len(), |mut row| {
                        let tr = &tree_rows[row.index()];
                        let proc = &owned[tr.proc_idx];
                        let is_selected = state
                            .selected
                            .as_ref()
                            .is_some_and(|s| s.origin == proc.origin && s.pid == proc.pid);
                        row.set_selected(is_selected);

                        let mut row_action_clicked = false;
                        let desc_count = full_tree
                            .descendants_postorder(&proc.origin, proc.pid)
                            .len()
                            .saturating_sub(1);

                        // Col 0: Tree guides + chevron + runtime pill + title
                        row.col(|ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                paint_tree_indent_guides(ui, tr, p);

                                if tr.has_children {
                                    let chev =
                                        paint_tree_chevron(ui, !tr.is_collapsed, p.text_secondary);
                                    if chev.clicked() {
                                        toggle_collapse = Some((proc.origin.clone(), proc.pid));
                                        row_action_clicked = true;
                                    }
                                } else {
                                    ui.add_space(10.0);
                                }

                                render_process_cell_with_tree_meta(
                                    ui,
                                    proc,
                                    is_selected,
                                    tr.descendant_count,
                                    p,
                                );
                            });
                        });

                        // Col 1: CWD
                        row.col(|ui| {
                            render_cwd_cell(ui, proc, p);
                        });

                        // Col 2: Ports
                        row.col(|ui| {
                            if let Some(port) = render_ports_cell(ui, proc, p) {
                                filter_port = Some(port);
                                row_action_clicked = true;
                            }
                        });

                        // Col 3: Memory + Subtree Total
                        row.col(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                        ui.label(
                                            RichText::new(format_bytes(proc.memory_bytes))
                                                .monospace()
                                                .size(11.6)
                                                .color(p.memory_color(proc.memory_bytes)),
                                        );
                                    });
                                    if tr.descendant_count > 0 {
                                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "tree {}",
                                                    format_bytes(tr.subtree_memory_bytes)
                                                ))
                                                .monospace()
                                                .size(10.0)
                                                .color(p.accent_sky),
                                            )
                                            .on_hover_text(format!(
                                                "Total memory across this process + {} descendant(s)",
                                                tr.descendant_count
                                            ));
                                        });
                                    }
                                });
                            });
                        });

                        // Col 4: CPU %
                        row.col(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!("{:.1}%", proc.cpu_percent))
                                        .monospace()
                                        .size(11.8)
                                        .color(p.cpu_color(proc.cpu_percent)),
                                );
                            });
                        });

                        // Col 5: Actions
                        row.col(|ui| {
                            if render_row_actions(ui, proc, desc_count, state, actions, p) {
                                row_action_clicked = true;
                            }
                        });

                        if row.response().clicked() && !row_action_clicked {
                            next_selected = Some(proc.identity());
                        }
                    });
                });
        });

    if let Some(key) = toggle_collapse {
        if !state.collapsed_nodes.remove(&key) {
            state.collapsed_nodes.insert(key);
        }
    }
    if let Some(id) = next_selected {
        state.selected = Some(id);
    }
    if let Some(port) = filter_port {
        state.filter.query = format!(":{port}");
    }
}

fn build_visual_tree_rows(
    procs: &[ProcessInfo],
    tree: &ProcessTree,
    collapsed: &HashSet<(ProcessOrigin, u32)>,
) -> Vec<VisualTreeRow> {
    let mut rows = Vec::with_capacity(procs.len());
    let mut visited = HashSet::new();
    let roots = tree.roots();
    for (i, &root_idx) in roots.iter().enumerate() {
        let is_last = i + 1 == roots.len();
        let mut guides = Vec::new();
        push_tree_node(
            procs,
            tree,
            collapsed,
            root_idx,
            0,
            &mut guides,
            is_last,
            &mut visited,
            &mut rows,
        );
    }
    rows
}

#[allow(clippy::too_many_arguments)]
fn push_tree_node(
    procs: &[ProcessInfo],
    tree: &ProcessTree,
    collapsed: &HashSet<(ProcessOrigin, u32)>,
    idx: usize,
    depth: usize,
    ancestor_has_next: &mut Vec<bool>,
    is_last_sibling: bool,
    visited: &mut HashSet<usize>,
    out: &mut Vec<VisualTreeRow>,
) {
    if !visited.insert(idx) {
        return;
    }
    let proc = &procs[idx];
    let children = tree.child_indices(idx);
    let has_children = !children.is_empty();
    let is_collapsed = collapsed.contains(&(proc.origin.clone(), proc.pid));
    let descendant_count = tree
        .subtree_indices(&proc.origin, proc.pid)
        .len()
        .saturating_sub(1);
    let subtree_memory_bytes = tree.subtree_memory_bytes(procs, &proc.origin, proc.pid);

    out.push(VisualTreeRow {
        proc_idx: idx,
        depth,
        ancestor_has_next: ancestor_has_next.clone(),
        is_last_sibling,
        has_children,
        is_collapsed,
        descendant_count,
        subtree_memory_bytes,
    });

    if !is_collapsed {
        ancestor_has_next.push(!is_last_sibling);
        for (i, &child_idx) in children.iter().enumerate() {
            let child_last = i + 1 == children.len();
            push_tree_node(
                procs,
                tree,
                collapsed,
                child_idx,
                depth + 1,
                ancestor_has_next,
                child_last,
                visited,
                out,
            );
        }
        ancestor_has_next.pop();
    }
}

/// Paint crisp 1px vector tree connector guides (`│`, `├─`, `└─`) without relying on font glyphs.
fn paint_tree_indent_guides(ui: &mut Ui, tr: &VisualTreeRow, p: &RadarPalette) {
    if tr.depth == 0 {
        return;
    }
    let clamped_depth = tr.depth.min(5);
    let step = 16.0;
    let total_w = clamped_depth as f32 * step;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total_w, 44.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter();
    let stroke = Stroke::new(1.0_f32, p.border);
    let mid_y = rect.center().y;

    // Continuing vertical guide lines for ancestors (`0..clamped_depth - 1`)
    for level in 0..clamped_depth.saturating_sub(1) {
        let has_next = tr
            .ancestor_has_next
            .get(level + 1)
            .copied()
            .unwrap_or(false);
        if has_next {
            let x = rect.left() + level as f32 * step + 7.5;
            painter.line_segment(
                [Pos2::new(x, rect.top() - 2.0), Pos2::new(x, rect.bottom() + 2.0)],
                stroke,
            );
        }
    }

    // Current level connector (`├─` or `└─`)
    let x = rect.left() + (clamped_depth - 1) as f32 * step + 7.5;
    let bottom_y = if tr.is_last_sibling {
        mid_y
    } else {
        rect.bottom() + 2.0
    };
    painter.line_segment([Pos2::new(x, rect.top() - 2.0), Pos2::new(x, bottom_y)], stroke);
    painter.line_segment(
        [Pos2::new(x, mid_y), Pos2::new(rect.right() - 1.0, mid_y)],
        stroke,
    );
}

fn render_process_cell(ui: &mut Ui, proc: &ProcessInfo, is_selected: bool, p: &RadarPalette) {
    render_process_cell_with_tree_meta(ui, proc, is_selected, 0, p);
}

fn render_process_cell_with_tree_meta(
    ui: &mut Ui,
    proc: &ProcessInfo,
    is_selected: bool,
    tree_descendants: usize,
    p: &RadarPalette,
) {
    let badge_text = if proc.dev.badge.is_empty() {
        proc.dev.category.display_name()
    } else {
        proc.dev.badge.as_str()
    };
    let title = compact_dev_title(badge_text, proc.display_title());
    let cat_color = p.category_color(proc.dev.category);
    let sys_noise = is_system_noise(proc);

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;

        // Top line: runtime badge + bold dev label + optional WSL / tree-count / SYS tag
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            badge_pill(ui, badge_text, cat_color, p, false);

            let title_col = if sys_noise {
                p.text_secondary
            } else {
                p.text_primary
            };
            ui.add(
                egui::Label::new(
                    RichText::new(title)
                        .size(12.6)
                        .strong()
                        .color(if is_selected { p.text_primary } else { title_col }),
                )
                .truncate()
                .selectable(false),
            );

            if tree_descendants > 0 {
                badge_pill(
                    ui,
                    &format!("+{tree_descendants}"),
                    p.accent_indigo,
                    p,
                    true,
                );
            }

            if let Some(distro) = proc.origin.distro() {
                badge_pill(ui, "WSL", p.teal, p, true);
                let _ = distro;
            }
            if sys_noise {
                badge_pill(ui, "SYS", p.text_muted, p, true);
            }
        });

        // Bottom subtle line: raw exe name + monospace PID (+ WSL distro name if WSL)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let meta = match &proc.origin {
                ProcessOrigin::Windows => format!("{}  ·  PID {}", proc.name, proc.pid),
                ProcessOrigin::Wsl(distro) => {
                    format!("{}  ·  PID {}  ·  {}", proc.name, proc.pid, distro)
                }
            };
            ui.add(
                egui::Label::new(
                    RichText::new(meta)
                        .monospace()
                        .size(10.4)
                        .color(p.text_muted),
                )
                .truncate()
                .selectable(false),
            );
        });
    });
}

fn render_cwd_cell(ui: &mut Ui, proc: &ProcessInfo, p: &RadarPalette) {
    let display = proc
        .dev
        .short_cwd
        .as_deref()
        .or(proc.dev.project_name.as_deref());

    if let Some(short) = display {
        let label = ui.add(
            egui::Label::new(
                RichText::new(truncate_ellipsis(short, 28))
                    .monospace()
                    .size(11.2)
                    .color(p.text_secondary),
            )
            .truncate()
            .selectable(false),
        );
        if let Some(full) = &proc.cwd {
            label.on_hover_text(full);
        }
    } else {
        ui.add(
            egui::Label::new(RichText::new("—").size(11.5).color(p.text_muted)).selectable(false),
        );
    }
}

fn render_ports_cell(ui: &mut Ui, proc: &ProcessInfo, p: &RadarPalette) -> Option<u16> {
    if proc.ports.is_empty() {
        ui.add(
            egui::Label::new(RichText::new("—").size(11.5).color(p.text_muted)).selectable(false),
        );
        return None;
    }

    let mut unique_ports: Vec<u16> = proc.ports.iter().map(|b| b.port).collect();
    unique_ports.sort_unstable();
    unique_ports.dedup();

    let mut clicked_port = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for &port in unique_ports.iter().take(2) {
            let resp = clickable_pill(ui, &format!(":{port}"), p.emerald, p, true)
                .on_hover_text(format!("Click to filter by :{port}"));
            if resp.clicked() {
                clicked_port = Some(port);
            }
        }
        if unique_ports.len() > 2 {
            let extra = unique_ports.len() - 2;
            let all_summary = proc.listening_ports_summary();
            badge_pill(ui, &format!("+{extra}"), p.text_muted, p, true);
            let _ = all_summary;
        }
    });
    clicked_port
}

fn render_row_actions(
    ui: &mut Ui,
    proc: &ProcessInfo,
    descendant_count: usize,
    state: &mut RadarUiState,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) -> bool {
    let mut clicked = false;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 5.0;

        let tree_tip = if descendant_count > 0 {
            format!(
                "Kill process tree ({} total processes)",
                descendant_count + 1
            )
        } else {
            "Kill process tree".to_string()
        };
        if action_button(ui, "Tree", p.amber, false, p)
            .on_hover_text(tree_tip)
            .clicked()
        {
            dispatch_or_confirm_kill(
                proc,
                KillMode::Force,
                KillScope::ProcessTree,
                descendant_count,
                state,
                actions,
            );
            clicked = true;
        }

        if action_button(ui, "Kill", p.rose, false, p)
            .on_hover_text(format!("Force kill PID {}", proc.pid))
            .clicked()
        {
            dispatch_or_confirm_kill(
                proc,
                KillMode::Force,
                KillScope::Single,
                descendant_count,
                state,
                actions,
            );
            clicked = true;
        }
    });
    clicked
}

/// Shared helper: emit `ActionRequest::KillProcess` immediately for regular dev processes,
/// or open the inline safety confirmation overlay for system / protected processes.
pub fn dispatch_or_confirm_kill(
    proc: &ProcessInfo,
    mode: KillMode,
    scope: KillScope,
    descendant_count: usize,
    state: &mut RadarUiState,
    actions: &mut Vec<ActionRequest>,
) {
    if requires_kill_confirmation(proc) {
        state.pending_confirm = Some(PendingKillConfirm::from_process(
            proc,
            mode,
            scope,
            descendant_count,
        ));
    } else {
        actions.push(ActionRequest::KillProcess {
            target: proc.identity(),
            mode,
            scope,
        });
    }
}

fn sort_header_cell(
    ui: &mut Ui,
    label: &str,
    key: ProcessSortKey,
    right_aligned: bool,
    state: &mut RadarUiState,
    p: &RadarPalette,
) {
    let active = state.process_sort == key;
    let color = if active { p.accent_sky } else { p.text_muted };

    let layout = if right_aligned {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };

    ui.with_layout(layout, |ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        if right_aligned && active {
            paint_sort_arrow(ui, state.filter.sort_descending, color);
        }
        let resp = ui
            .add(
                egui::Label::new(RichText::new(label).size(10.5).strong().color(color))
                    .sense(Sense::click())
                    .selectable(false),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if !right_aligned && active {
            paint_sort_arrow(ui, state.filter.sort_descending, color);
        }

        if resp.clicked() {
            state.toggle_process_sort(key);
        }
    });
}

fn quick_chip(
    ui: &mut Ui,
    label: &str,
    count: usize,
    active: bool,
    accent: Color32,
    p: &RadarPalette,
    on_click: impl FnOnce(),
) {
    let (bg, border, fg) = if active {
        p.pill_colors(accent)
    } else {
        (p.bg_chip, p.border_subtle, p.text_secondary)
    };

    let text = format!("{label}  {count}");
    let font = FontId::new(11.3, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(text, font, fg);
    let desired = Vec2::new(galley.size().x + 16.0, 23.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() && !active {
            blend(p.bg_chip, accent, 0.12)
        } else {
            bg
        };
        let stroke_col = if response.hovered() && !active {
            p.border
        } else {
            border
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(12),
            fill,
            Stroke::new(1.0_f32, stroke_col),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg);
    }

    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        on_click();
    }
}
