//! **Processes (Dev Radar)** tab: sleek quick filter chips, sortable flat table,
//! and collapsible parent-child process tree with vector guides, inline telemetry
//! micro-bars, quiet-until-hover actions, and crisp selection rails.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Pos2, Rect, Response,
    RichText, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use egui_extras::{Column, TableBuilder};
use radar_core::{
    filter_processes, format_bytes, is_system_noise, ActionRequest, FilterOptions, KillMode,
    KillScope, OriginFilter, ProcessIdentity, ProcessInfo, ProcessOrigin, ProcessTree, SortColumn,
    SystemSnapshot,
};

use crate::overlays::{requires_kill_confirmation, PendingKillConfirm};
use crate::theme::{
    badge_pill, blend, clickable_pill, compact_dev_title, empty_state, ghost_action_button,
    paint_micro_bar, paint_selection_rail, paint_sort_arrow, paint_tree_chevron, truncate_ellipsis,
    ActionTone, RadarPalette,
};
use crate::{QuickFilter, RadarUiState, ViewMode};

/// Threshold for the `High Mem` quick filter chip (256 MB).
pub const HIGH_MEM_THRESHOLD_BYTES: u64 = 256 * 1024 * 1024;

const MB: u64 = 1024 * 1024;
const FLAT_ROW_HEIGHT: f32 = 46.0;
const TREE_ROW_HEIGHT: f32 = 48.0;
const TABLE_HEADER_HEIGHT: f32 = 28.0;
const LEFT_RAIL_PAD: f32 = 8.0;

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
                        if desc {
                            c.reverse()
                        } else {
                            c
                        }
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
                        if desc {
                            c.reverse()
                        } else {
                            c
                        }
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

/// Compute clean scaling ceilings for inline RAM & CPU micro-bars across the visible process list.
fn compute_telemetry_ceilings(visible: &[&ProcessInfo]) -> (u64, f32) {
    let max_mem = visible
        .iter()
        .map(|proc| proc.memory_bytes)
        .max()
        .unwrap_or(0);
    // Relative to max visible process, clamped between 256 MB (avoid exaggerating tiny daemons)
    // and 2 GB (so 2+ GB hogs like vmmemWSL saturate cleanly at 100%).
    let mem_cap = max_mem.clamp(256 * MB, 2048 * MB);

    let max_cpu = visible
        .iter()
        .map(|proc| proc.cpu_percent)
        .fold(0.0_f32, f32::max);
    // Relative to 25% cap under calm workloads, scaling smoothly up to 100% when hogs spike.
    let cpu_cap = max_cpu.clamp(25.0, 100.0);

    (mem_cap, cpu_cap)
}

fn memory_bar_color(bytes: u64, p: &RadarPalette) -> Color32 {
    if bytes >= 1536 * MB {
        p.rose
    } else if bytes >= 512 * MB {
        p.amber
    } else if bytes >= 192 * MB {
        p.accent_sky
    } else {
        p.emerald
    }
}

fn cpu_bar_color(cpu_percent: f32, p: &RadarPalette) -> Color32 {
    if cpu_percent >= 40.0 {
        p.rose
    } else if cpu_percent >= 15.0 {
        p.amber
    } else if cpu_percent >= 4.0 {
        p.accent_sky
    } else {
        p.emerald
    }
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

    // --- Sleek Quick Filter Chips Strip ---
    egui::Frame::NONE
        .fill(p.bg_canvas)
        .inner_margin(Margin {
            left: 14,
            right: 14,
            top: 8,
            bottom: 7,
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

                // Right-side contextual controls
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;

                    if state.process_sort != ProcessSortKey::Relevance
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Reset sort")
                                        .size(11.2)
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
                                        .size(11.2)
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
    let (mem_cap, cpu_cap) = compute_telemetry_ceilings(visible);

    let hover_state_id = Id::new("radar_processes_flat_hovered_row");
    let prev_hovered_row: Option<usize> = if state.pending_confirm.is_none() {
        ui.data(|d| d.get_temp::<Option<usize>>(hover_state_id))
            .flatten()
    } else {
        None
    };
    let mut next_hovered_row: Option<usize> = None;

    let mut next_selected: Option<ProcessIdentity> = None;
    let mut filter_port: Option<u16> = None;

    egui::Frame::NONE
        .inner_margin(Margin::symmetric(12, 0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let table_outer_rect = ui.available_rect_before_wrap();
            let pointer_pos = if state.pending_confirm.is_none() {
                ui.ctx().pointer_hover_pos()
            } else {
                None
            };

            let mut builder = TableBuilder::new(ui)
                .id_salt("radar_processes_flat_table")
                .striped(false)
                .sense(Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center))
                .auto_shrink([false, false])
                .column(Column::remainder().at_least(210.0).clip(true)) // Process
                .column(Column::initial(148.0).at_least(96.0).clip(true)) // CWD / Project
                .column(Column::initial(108.0).at_least(78.0).clip(true)) // Ports
                .column(Column::exact(96.0)) // Memory + micro-bar
                .column(Column::exact(68.0)) // CPU + micro-bar
                .column(Column::exact(106.0)); // Quiet-until-hover Actions

            if state.scroll_to_selected {
                if let Some(idx) = selected_idx {
                    builder = builder.scroll_to_row(idx, None);
                }
                state.scroll_to_selected = false;
            }

            let mut header_left = table_outer_rect.left();

            builder
                .header(TABLE_HEADER_HEIGHT, |mut header| {
                    header.col(|ui| {
                        header_left = ui.max_rect().left();
                        ui.add_space(LEFT_RAIL_PAD);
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
                        let rect = ui.max_rect();
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("ACTIONS")
                                    .size(10.5)
                                    .strong()
                                    .color(p.text_muted),
                            );
                        });
                        paint_full_row_divider(
                            ui,
                            header_left,
                            rect.right(),
                            rect.bottom() - 0.5,
                            p.border_subtle,
                        );
                    });
                })
                .body(|body| {
                    body.rows(FLAT_ROW_HEIGHT, visible.len(), |mut row| {
                        let row_idx = row.index();
                        let proc = visible[row_idx];
                        let is_selected = state
                            .selected
                            .as_ref()
                            .is_some_and(|s| s.origin == proc.origin && s.pid == proc.pid);
                        row.set_selected(is_selected);
                        if prev_hovered_row == Some(row_idx) && !is_selected {
                            row.set_hovered(true);
                        }

                        let mut row_action_clicked = false;
                        let mut row_left = table_outer_rect.left();
                        let mut is_row_hovered = prev_hovered_row == Some(row_idx);

                        let desc_count = full_tree
                            .descendants_postorder(&proc.origin, proc.pid)
                            .len()
                            .saturating_sub(1);

                        // Col 0: Selection rail + Runtime badge + Dev title + raw exe / PID
                        row.col(|ui| {
                            let cell_rect = ui.max_rect();
                            row_left = cell_rect.left();
                            let row_band = Rect::from_min_max(
                                Pos2::new(table_outer_rect.left(), cell_rect.top()),
                                Pos2::new(table_outer_rect.right(), cell_rect.bottom()),
                            );
                            let live_hover = pointer_pos.is_some_and(|pos| {
                                ui.clip_rect().y_range().contains(pos.y) && row_band.contains(pos)
                            });
                            is_row_hovered = live_hover;
                            if live_hover {
                                next_hovered_row = Some(row_idx);
                            }

                            if is_selected {
                                paint_selection_rail(ui, cell_rect, p);
                            }

                            ui.add_space(LEFT_RAIL_PAD);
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

                        // Col 3: Memory + inline micro-bar (vertically centered)
                        row.col(|ui| {
                            render_memory_cell(ui, proc.memory_bytes, None, mem_cap, p);
                        });

                        // Col 4: CPU % + inline micro-bar (vertically centered)
                        row.col(|ui| {
                            render_cpu_cell(ui, proc.cpu_percent, cpu_cap, p);
                        });

                        // Col 5: Quiet-until-hover Kill & Tree ghost buttons + continuous 1px row hairline
                        row.col(|ui| {
                            let cell_rect = ui.max_rect();
                            let emphasized = is_row_hovered || is_selected;
                            if render_row_actions(
                                ui,
                                proc,
                                desc_count,
                                emphasized,
                                state,
                                actions,
                                p,
                            ) {
                                row_action_clicked = true;
                            }
                            paint_full_row_divider(
                                ui,
                                row_left,
                                cell_rect.right(),
                                cell_rect.bottom() - 0.5,
                                p.row_separator,
                            );
                        });

                        if row.response().clicked() && !row_action_clicked {
                            next_selected = Some(proc.identity());
                        }
                    });
                });
        });

    ui.data_mut(|d| d.insert_temp(hover_state_id, next_hovered_row));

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
    let (mem_cap, cpu_cap) = compute_telemetry_ceilings(visible);

    let selected_idx = state.selected.as_ref().and_then(|sel| {
        tree_rows.iter().position(|r| {
            let proc = &owned[r.proc_idx];
            proc.origin == sel.origin && proc.pid == sel.pid
        })
    });

    let hover_state_id = Id::new("radar_processes_tree_hovered_row");
    let prev_hovered_row: Option<usize> = if state.pending_confirm.is_none() {
        ui.data(|d| d.get_temp::<Option<usize>>(hover_state_id))
            .flatten()
    } else {
        None
    };
    let mut next_hovered_row: Option<usize> = None;

    let mut next_selected: Option<ProcessIdentity> = None;
    let mut toggle_collapse: Option<(ProcessOrigin, u32)> = None;
    let mut filter_port: Option<u16> = None;

    egui::Frame::NONE
        .inner_margin(Margin::symmetric(12, 0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let table_outer_rect = ui.available_rect_before_wrap();
            let pointer_pos = if state.pending_confirm.is_none() {
                ui.ctx().pointer_hover_pos()
            } else {
                None
            };

            let mut builder = TableBuilder::new(ui)
                .id_salt("radar_processes_tree_table")
                .striped(false)
                .sense(Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center))
                .auto_shrink([false, false])
                .column(Column::remainder().at_least(220.0).clip(true)) // Process Hierarchy
                .column(Column::initial(138.0).at_least(92.0).clip(true)) // CWD / Project
                .column(Column::initial(104.0).at_least(76.0).clip(true)) // Ports
                .column(Column::exact(102.0)) // Memory + micro-bar + subtree total
                .column(Column::exact(68.0)) // CPU + micro-bar
                .column(Column::exact(106.0)); // Quiet-until-hover Actions

            if state.scroll_to_selected {
                if let Some(idx) = selected_idx {
                    builder = builder.scroll_to_row(idx, None);
                }
                state.scroll_to_selected = false;
            }

            let mut header_left = table_outer_rect.left();

            builder
                .header(TABLE_HEADER_HEIGHT, |mut header| {
                    header.col(|ui| {
                        header_left = ui.max_rect().left();
                        ui.add_space(LEFT_RAIL_PAD);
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
                        let rect = ui.max_rect();
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("ACTIONS")
                                    .size(10.5)
                                    .strong()
                                    .color(p.text_muted),
                            );
                        });
                        paint_full_row_divider(
                            ui,
                            header_left,
                            rect.right(),
                            rect.bottom() - 0.5,
                            p.border_subtle,
                        );
                    });
                })
                .body(|body| {
                    body.rows(TREE_ROW_HEIGHT, tree_rows.len(), |mut row| {
                        let row_idx = row.index();
                        let tr = &tree_rows[row_idx];
                        let proc = &owned[tr.proc_idx];
                        let is_selected = state
                            .selected
                            .as_ref()
                            .is_some_and(|s| s.origin == proc.origin && s.pid == proc.pid);
                        row.set_selected(is_selected);
                        if prev_hovered_row == Some(row_idx) && !is_selected {
                            row.set_hovered(true);
                        }

                        let mut row_action_clicked = false;
                        let mut row_left = table_outer_rect.left();
                        let mut is_row_hovered = prev_hovered_row == Some(row_idx);

                        let desc_count = full_tree
                            .descendants_postorder(&proc.origin, proc.pid)
                            .len()
                            .saturating_sub(1);

                        // Col 0: Selection rail + Tree guides + chevron + runtime pill + title
                        row.col(|ui| {
                            let cell_rect = ui.max_rect();
                            row_left = cell_rect.left();
                            let row_band = Rect::from_min_max(
                                Pos2::new(table_outer_rect.left(), cell_rect.top()),
                                Pos2::new(table_outer_rect.right(), cell_rect.bottom()),
                            );
                            let live_hover = pointer_pos.is_some_and(|pos| {
                                ui.clip_rect().y_range().contains(pos.y) && row_band.contains(pos)
                            });
                            is_row_hovered = live_hover;
                            if live_hover {
                                next_hovered_row = Some(row_idx);
                            }

                            if is_selected {
                                paint_selection_rail(ui, cell_rect, p);
                            }

                            ui.add_space(LEFT_RAIL_PAD);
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

                        // Col 3: Memory + inline micro-bar + optional Subtree Total (all vertically centered!)
                        row.col(|ui| {
                            let subtree = if tr.descendant_count > 0 {
                                Some((tr.subtree_memory_bytes, tr.descendant_count))
                            } else {
                                None
                            };
                            render_memory_cell(ui, proc.memory_bytes, subtree, mem_cap, p);
                        });

                        // Col 4: CPU % + inline micro-bar (vertically centered)
                        row.col(|ui| {
                            render_cpu_cell(ui, proc.cpu_percent, cpu_cap, p);
                        });

                        // Col 5: Quiet-until-hover Actions + continuous 1px row hairline
                        row.col(|ui| {
                            let cell_rect = ui.max_rect();
                            let emphasized = is_row_hovered || is_selected;
                            if render_row_actions(
                                ui,
                                proc,
                                desc_count,
                                emphasized,
                                state,
                                actions,
                                p,
                            ) {
                                row_action_clicked = true;
                            }
                            paint_full_row_divider(
                                ui,
                                row_left,
                                cell_rect.right(),
                                cell_rect.bottom() - 0.5,
                                p.row_separator,
                            );
                        });

                        if row.response().clicked() && !row_action_clicked {
                            next_selected = Some(proc.identity());
                        }
                    });
                });
        });

    ui.data_mut(|d| d.insert_temp(hover_state_id, next_hovered_row));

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

/// Paint crisp 1px vector tree connector guides (`│`, `├─`, `└─`) seamlessly across full row height.
fn paint_tree_indent_guides(ui: &mut Ui, tr: &VisualTreeRow, p: &RadarPalette) {
    if tr.depth == 0 {
        return;
    }
    let clamped_depth = tr.depth.min(5);
    let step = 16.0;
    let total_w = clamped_depth as f32 * step;
    let row_h = ui.max_rect().height().max(TREE_ROW_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total_w, row_h), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter();
    let guide_color = blend(p.bg_canvas, p.border_strong, 0.78);
    let stroke = Stroke::new(1.0_f32, guide_color);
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
            painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], stroke);
        }
    }

    // Current level connector (`├─` or `└─`)
    let x = rect.left() + (clamped_depth - 1) as f32 * step + 7.5;
    let bottom_y = if tr.is_last_sibling {
        mid_y
    } else {
        rect.bottom()
    };
    painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, bottom_y)], stroke);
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

    // Vertically center the two-line process title + meta block inside the fixed-height row cell
    let full = ui.max_rect();
    let stack_h = 34.0_f32;
    let top_y = (full.center().y - stack_h * 0.5).max(full.top() + 2.0);
    let left_x = ui.cursor().left().min(full.max.x);
    let centered_rect = Rect::from_min_max(Pos2::new(left_x, top_y), full.max);

    ui.scope_builder(egui::UiBuilder::new().max_rect(centered_rect), |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;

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

                if proc.origin.distro().is_some() {
                    badge_pill(ui, "WSL", p.teal, p, true);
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
                            .size(10.3)
                            .color(p.text_muted),
                    )
                    .truncate()
                    .selectable(false),
                );
            });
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
                RichText::new(truncate_ellipsis(short, 26))
                    .monospace()
                    .size(11.1)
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
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let first_port = unique_ports[0];
        let resp = clickable_pill(ui, &format!(":{first_port}"), p.emerald, p, true)
            .on_hover_text(format!("Click to filter by :{first_port}"));
        if resp.clicked() {
            clicked_port = Some(first_port);
        }

        if unique_ports.len() > 1 {
            let extra = unique_ports.len() - 1;
            let all_summary = proc.listening_ports_summary();
            compact_meta_pill(ui, &format!("+{extra}"), p.text_secondary, p)
                .on_hover_text(format!("Listening ports: {all_summary}"));
        }
    });
    clicked_port
}

/// Vertically centered right-aligned Memory cell with tabular monospace value,
/// slim 2.5px–3px inline micro-bar, and optional tucked `tree X.XX GB` subtree readout.
fn render_memory_cell(
    ui: &mut Ui,
    memory_bytes: u64,
    subtree: Option<(u64, usize)>,
    mem_cap: u64,
    p: &RadarPalette,
) {
    let rect = ui.max_rect();
    let (_, resp) = ui.allocate_exact_size(rect.size(), Sense::hover());

    if ui.is_rect_visible(rect) {
        let right_x = rect.right() - 2.0;
        let bar_w = (rect.width() - 6.0).clamp(48.0, 76.0);
        let ratio = (memory_bytes as f64 / mem_cap.max(1) as f64) as f32;
        let bar_color = memory_bar_color(memory_bytes, p);

        let val_font = FontId::new(11.5, FontFamily::Monospace);
        let val_color = p.memory_color(memory_bytes);
        let val_galley = ui
            .painter()
            .layout_no_wrap(format_bytes(memory_bytes), val_font, val_color);

        if let Some((subtree_bytes, _)) = subtree {
            let sub_font = FontId::new(9.8, FontFamily::Monospace);
            let sub_galley = ui.painter().layout_no_wrap(
                format!("tree {}", format_bytes(subtree_bytes)),
                sub_font,
                p.accent_sky,
            );
            let bar_h = 2.5_f32;
            let gap_bar = 2.5_f32;
            let gap_sub = 2.5_f32;
            let total_h = val_galley.size().y + gap_bar + bar_h + gap_sub + sub_galley.size().y;
            let top_y = rect.center().y - total_h * 0.5;

            let val_pos = Pos2::new(right_x - val_galley.size().x, top_y);
            let bar_y = top_y + val_galley.size().y + gap_bar;
            let bar_rect = Rect::from_min_size(Pos2::new(right_x - bar_w, bar_y), Vec2::new(bar_w, bar_h));
            let sub_y = bar_y + bar_h + gap_sub;
            let sub_pos = Pos2::new(right_x - sub_galley.size().x, sub_y);

            ui.painter().galley(val_pos, val_galley, val_color);
            paint_micro_bar(ui, bar_rect, ratio, bar_color, p.track_bg);
            ui.painter().galley(sub_pos, sub_galley, p.accent_sky);
        } else {
            let bar_h = 3.0_f32;
            let gap = 3.5_f32;
            let total_h = val_galley.size().y + gap + bar_h;
            let top_y = rect.center().y - total_h * 0.5;

            let val_pos = Pos2::new(right_x - val_galley.size().x, top_y);
            let bar_y = top_y + val_galley.size().y + gap;
            let bar_rect = Rect::from_min_size(Pos2::new(right_x - bar_w, bar_y), Vec2::new(bar_w, bar_h));

            ui.painter().galley(val_pos, val_galley, val_color);
            paint_micro_bar(ui, bar_rect, ratio, bar_color, p.track_bg);
        }
    }

    if let Some((subtree_bytes, desc_count)) = subtree {
        resp.on_hover_text(format!(
            "Process RSS: {}\nSubtree total (+{} descendant{}): {}",
            format_bytes(memory_bytes),
            desc_count,
            if desc_count == 1 { "" } else { "s" },
            format_bytes(subtree_bytes)
        ));
    }
}

/// Vertically centered right-aligned CPU % cell with tabular monospace value and 3px micro-bar.
fn render_cpu_cell(ui: &mut Ui, cpu_percent: f32, cpu_cap: f32, p: &RadarPalette) {
    let rect = ui.max_rect();
    ui.allocate_exact_size(rect.size(), Sense::hover());

    if !ui.is_rect_visible(rect) {
        return;
    }

    let right_x = rect.right() - 2.0;
    let bar_w = (rect.width() - 6.0).clamp(38.0, 56.0);
    let bar_h = 3.0_f32;
    let gap = 3.5_f32;
    let ratio = (cpu_percent / cpu_cap.max(1.0)).clamp(0.0, 1.0);
    let bar_color = cpu_bar_color(cpu_percent, p);

    let val_font = FontId::new(11.5, FontFamily::Monospace);
    let val_color = p.cpu_color(cpu_percent);
    let val_galley = ui
        .painter()
        .layout_no_wrap(format!("{cpu_percent:.1}%"), val_font, val_color);

    let total_h = val_galley.size().y + gap + bar_h;
    let top_y = rect.center().y - total_h * 0.5;

    let val_pos = Pos2::new(right_x - val_galley.size().x, top_y);
    let bar_y = top_y + val_galley.size().y + gap;
    let bar_rect = Rect::from_min_size(Pos2::new(right_x - bar_w, bar_y), Vec2::new(bar_w, bar_h));

    ui.painter().galley(val_pos, val_galley, val_color);
    paint_micro_bar(ui, bar_rect, ratio, bar_color, p.track_bg);
}

#[allow(clippy::too_many_arguments)]
fn render_row_actions(
    ui: &mut Ui,
    proc: &ProcessInfo,
    descendant_count: usize,
    emphasized: bool,
    state: &mut RadarUiState,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) -> bool {
    let mut clicked = false;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.add_space(2.0);

        let tree_tip = if descendant_count > 0 {
            format!(
                "Kill process tree ({} total processes)",
                descendant_count + 1
            )
        } else {
            "Kill process tree".to_string()
        };
        if ghost_action_button(ui, "Tree", ActionTone::Warning, emphasized, p)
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

        if ghost_action_button(ui, "Kill", ActionTone::Danger, emphasized, p)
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
        if right_aligned {
            ui.add_space(2.0);
        }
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

/// Paint a crisp continuous 1px horizontal divider spanning across the full table row width.
pub(crate) fn paint_full_row_divider(
    ui: &Ui,
    left_x: f32,
    right_x: f32,
    y: f32,
    color: Color32,
) {
    if right_x <= left_x {
        return;
    }
    ui.painter().line_segment(
        [Pos2::new(left_x, y), Pos2::new(right_x, y)],
        Stroke::new(1.0_f32, color),
    );
}

/// Compact non-clickable hover-capable pill (used for `+N` port overflow badge with tooltip).
fn compact_meta_pill(ui: &mut Ui, text: &str, fg_accent: Color32, p: &RadarPalette) -> Response {
    let font = FontId::new(10.4, FontFamily::Monospace);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, fg_accent);
    let desired = galley.size() + Vec2::new(10.0, 4.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::hover());

    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() {
            p.bg_row_hover
        } else {
            p.surface_raised
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(5),
            fill,
            Stroke::new(1.0_f32, p.border_subtle),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg_accent);
    }

    response
}

/// Sleek filter chip with crisp active fill and a subtle nested numeric count badge.
#[allow(clippy::too_many_arguments)]
pub(crate) fn quick_chip(
    ui: &mut Ui,
    label: &str,
    count: usize,
    active: bool,
    accent: Color32,
    p: &RadarPalette,
    on_click: impl FnOnce(),
) {
    let (bg, border, fg, count_bg, count_fg) = if active {
        let (pill_bg, pill_border, pill_fg) = p.pill_colors(accent);
        let c_bg = if p.dark_mode {
            blend(p.bg_canvas, accent, 0.14)
        } else {
            p.bg_elevated
        };
        (pill_bg, pill_border, pill_fg, c_bg, pill_fg)
    } else {
        let c_bg = if p.dark_mode {
            p.bg_recessed
        } else {
            p.bg_elevated
        };
        (
            p.bg_chip,
            p.border_subtle,
            p.text_secondary,
            c_bg,
            p.text_muted,
        )
    };

    let label_font = FontId::new(11.3, FontFamily::Proportional);
    let count_font = FontId::new(10.2, FontFamily::Monospace);
    let label_galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), label_font.clone(), fg);
    let count_galley = ui
        .painter()
        .layout_no_wrap(count.to_string(), count_font.clone(), count_fg);

    let pad_left = 10.0_f32;
    let pad_right = 6.0_f32;
    let gap = 6.0_f32;
    let count_w = (count_galley.size().x + 9.0).max(18.0);
    let count_h = 16.0_f32;
    let total_w = (pad_left + label_galley.size().x + gap + count_w + pad_right).ceil();
    let total_h = 24.0_f32;

    let (rect, response) = ui.allocate_exact_size(Vec2::new(total_w, total_h), Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fill = if hovered && !active {
            blend(p.bg_chip, accent, if p.dark_mode { 0.12 } else { 0.08 })
        } else {
            bg
        };
        let stroke_col = if hovered && !active {
            p.border
        } else {
            border
        };
        let label_fg = if hovered && !active {
            p.text_primary
        } else {
            fg
        };

        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(12),
            fill,
            Stroke::new(1.0_f32, stroke_col),
            StrokeKind::Inside,
        );

        let cy = rect.center().y;
        let label_pos = Pos2::new(rect.left() + pad_left, cy - label_galley.size().y * 0.5);
        let label_draw = if label_fg == fg {
            label_galley
        } else {
            painter.layout_no_wrap(label.to_string(), label_font, label_fg)
        };
        painter.galley(label_pos, label_draw, label_fg);

        let count_x = rect.right() - pad_right - count_w;
        let count_rect = Rect::from_min_size(
            Pos2::new(count_x, cy - count_h * 0.5),
            Vec2::new(count_w, count_h),
        );
        painter.rect_filled(count_rect, CornerRadius::same(8), count_bg);
        painter.galley(
            count_rect.center() - count_galley.size() * 0.5,
            count_galley,
            count_fg,
        );
    }

    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        on_click();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use radar_core::DemoDataProvider;

    #[test]
    fn telemetry_ceilings_clamp_cleanly_for_hogs_and_small_lists() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let state = RadarUiState::new();
        let visible = compute_visible_processes(&snap, &state);

        let (mem_cap, cpu_cap) = compute_telemetry_ceilings(&visible);
        // Demo includes vmmemWSL (~2.09 GB), so mem_cap saturates at 2 GB cap
        assert_eq!(mem_cap, 2048 * MB);
        // Demo max CPU is < 25%, so cpu_cap uses calm 25% baseline
        assert!((cpu_cap - 25.0).abs() < f32::EPSILON);

        // Empty list falls back to safe lower bounds
        let (empty_mem, empty_cpu) = compute_telemetry_ceilings(&[]);
        assert_eq!(empty_mem, 256 * MB);
        assert!((empty_cpu - 25.0).abs() < f32::EPSILON);
    }

    #[test]
    fn bar_colors_escalate_from_calm_to_amber_to_rose() {
        let dark = RadarPalette::DARK;
        assert_eq!(memory_bar_color(64 * MB, &dark), dark.emerald);
        assert_eq!(memory_bar_color(300 * MB, &dark), dark.accent_sky);
        assert_eq!(memory_bar_color(600 * MB, &dark), dark.amber);
        assert_eq!(memory_bar_color(2000 * MB, &dark), dark.rose);

        assert_eq!(cpu_bar_color(1.0, &dark), dark.emerald);
        assert_eq!(cpu_bar_color(6.5, &dark), dark.accent_sky);
        assert_eq!(cpu_bar_color(20.0, &dark), dark.amber);
        assert_eq!(cpu_bar_color(55.0, &dark), dark.rose);
    }

    #[test]
    fn multi_port_flat_and_tree_tables_render_cleanly_in_dark_and_light() {
        let mut demo = DemoDataProvider::new();
        let mut snap = demo.collect_system_snapshot();
        // Give the first host dev process multiple unique listening ports to exercise `+N` badge
        if let Some(first) = snap.host_processes.first_mut() {
            first.ports.push(radar_core::PortBinding::tcp("127.0.0.1", 3001));
            first.ports.push(radar_core::PortBinding::tcp("127.0.0.1", 9229));
        }

        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        state.select_first_visible(&snap);

        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));
        for (mode, dark) in [
            (ViewMode::FlatList, true),
            (ViewMode::FlatList, false),
            (ViewMode::ProcessTree, true),
            (ViewMode::ProcessTree, false),
        ] {
            state.set_view_mode(mode);
            state.set_dark_mode(dark);
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                let _ = state.show_frame(ctx, &snap);
            });
        }
    }

    #[test]
    fn clicking_memory_cell_still_selects_table_row() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));

        // Frame 1: settle layout
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = state.show_frame(ctx, &snap);
            },
        );
        assert!(state.selected.is_none());

        // Click inside the Memory column of the first visible row (~x=1010 without inspector, y=195)
        let click_pos = Pos2::new(1010.0, 195.0);
        let press = egui::RawInput {
            screen_rect: Some(screen),
            events: vec![
                egui::Event::PointerMoved(click_pos),
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(press, |ctx| {
            let _ = state.show_frame(ctx, &snap);
        });
        let release = egui::RawInput {
            screen_rect: Some(screen),
            events: vec![
                egui::Event::PointerMoved(click_pos),
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(release, |ctx| {
            let _ = state.show_frame(ctx, &snap);
        });

        assert!(
            state.selected.is_some(),
            "clicking on the Memory cell must still select the row"
        );
    }
}
