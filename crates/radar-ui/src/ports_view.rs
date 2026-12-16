//! **Ports (Port Radar)** tab: focused listening TCP/UDP socket table sorted by port number,
//! with quick-filter chips (`All`, `TCP`, `UDP`, `Windows`, `WSL`), semantic bind-scope clarity,
//! 3px selection rail, crisp 1px row hairlines, and quiet-until-hover `[Kill Tree]` actions.

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Ui, Vec2,
};
use egui_extras::{Column, TableBuilder};
use radar_core::{
    format_bytes, fuzzy_score, is_system_noise, ActionRequest, KillMode, KillScope, PortBinding,
    ProcessIdentity, ProcessInfo, ProcessOrigin, ProcessTree, Protocol, SystemSnapshot,
};

use crate::processes_view::{dispatch_or_confirm_kill, paint_full_row_divider, quick_chip};
use crate::theme::{
    badge_pill, blend, compact_dev_title, empty_state, ghost_action_button, paint_selection_rail,
    paint_sort_arrow, truncate_ellipsis, ActionTone, RadarPalette,
};
use crate::RadarUiState;

const PORT_ROW_HEIGHT: f32 = 44.0;
const TABLE_HEADER_HEIGHT: f32 = 28.0;
const LEFT_RAIL_PAD: f32 = 8.0;

/// Quick filter chip selection on the **Ports (Port Radar)** tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PortQuickFilter {
    #[default]
    All,
    Tcp,
    Udp,
    Windows,
    Wsl,
}

impl PortQuickFilter {
    fn matches(self, proc: &ProcessInfo, binding: &PortBinding) -> bool {
        match self {
            PortQuickFilter::All => true,
            PortQuickFilter::Tcp => binding.protocol == Protocol::Tcp,
            PortQuickFilter::Udp => binding.protocol == Protocol::Udp,
            PortQuickFilter::Windows => proc.origin.is_windows(),
            PortQuickFilter::Wsl => proc.origin.is_wsl(),
        }
    }
}

/// Counts displayed on the Ports tab quick-filter chips.
#[derive(Debug, Clone, Copy, Default)]
struct PortChipCounts {
    all: usize,
    tcp: usize,
    udp: usize,
    windows: usize,
    wsl: usize,
}

/// Sort column for the **Ports (Port Radar)** tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PortSortKey {
    #[default]
    Port,
    Bind,
    Process,
    Origin,
    Pid,
    Memory,
}

impl PortSortKey {
    pub fn default_descending(self) -> bool {
        matches!(self, PortSortKey::Memory)
    }
}

/// Filter and sort all listening `(process, port)` bindings across Windows and WSL.
pub fn compute_visible_ports<'a>(
    snapshot: &'a SystemSnapshot,
    state: &RadarUiState,
) -> Vec<(&'a ProcessInfo, &'a PortBinding)> {
    compute_visible_ports_with_filter(snapshot, state, PortQuickFilter::All)
}

/// Filter and sort listening `(process, port)` bindings applying an active [`PortQuickFilter`].
pub fn compute_visible_ports_with_filter<'a>(
    snapshot: &'a SystemSnapshot,
    state: &RadarUiState,
    quick_filter: PortQuickFilter,
) -> Vec<(&'a ProcessInfo, &'a PortBinding)> {
    let tokens: Vec<String> = state
        .filter
        .query
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .collect();

    let mut rows: Vec<(&'a ProcessInfo, &'a PortBinding)> = snapshot
        .all_listening_ports()
        .into_iter()
        .filter(|(proc, binding)| {
            if !state.filter.show_system && is_system_noise(proc) {
                return false;
            }
            if !quick_filter.matches(proc, binding) {
                return false;
            }
            if tokens.is_empty() {
                return true;
            }
            tokens
                .iter()
                .all(|tok| matches_port_token(tok, proc, binding))
        })
        .collect();

    let desc = state.port_sort_descending;
    rows.sort_by(|(pa, ba), (pb, bb)| {
        let ord = match state.port_sort {
            PortSortKey::Port => ba
                .port
                .cmp(&bb.port)
                .then_with(|| ba.protocol.cmp(&bb.protocol)),
            PortSortKey::Bind => ba
                .protocol
                .cmp(&bb.protocol)
                .then_with(|| ba.local_addr.cmp(&bb.local_addr))
                .then_with(|| ba.port.cmp(&bb.port)),
            PortSortKey::Process => {
                let ta = compact_dev_title(&pa.dev.badge, pa.display_title()).to_ascii_lowercase();
                let tb = compact_dev_title(&pb.dev.badge, pb.display_title()).to_ascii_lowercase();
                ta.cmp(&tb)
            }
            PortSortKey::Origin => pa.origin.cmp(&pb.origin),
            PortSortKey::Pid => pa.pid.cmp(&pb.pid),
            PortSortKey::Memory => pa.memory_bytes.cmp(&pb.memory_bytes),
        };
        let ordered = if desc { ord.reverse() } else { ord };
        ordered
            .then_with(|| ba.port.cmp(&bb.port))
            .then_with(|| pa.pid.cmp(&pb.pid))
    });

    rows
}

/// Ordered deduplicated owning [`ProcessIdentity`] list for keyboard `↑`/`↓` navigation on Ports tab.
pub fn visible_port_identities(
    snapshot: &SystemSnapshot,
    state: &RadarUiState,
) -> Vec<ProcessIdentity> {
    let mut seen = Vec::new();
    for (proc, _) in compute_visible_ports(snapshot, state) {
        let id = proc.identity();
        if !seen.iter().any(|existing: &ProcessIdentity| {
            existing.origin == id.origin && existing.pid == id.pid
        }) {
            seen.push(id);
        }
    }
    seen
}

fn compute_port_chip_counts(base_rows: &[(&ProcessInfo, &PortBinding)]) -> PortChipCounts {
    let mut counts = PortChipCounts {
        all: base_rows.len(),
        ..Default::default()
    };
    for &(proc, binding) in base_rows {
        match binding.protocol {
            Protocol::Tcp => counts.tcp += 1,
            Protocol::Udp => counts.udp += 1,
        }
        if proc.origin.is_windows() {
            counts.windows += 1;
        } else {
            counts.wsl += 1;
        }
    }
    counts
}

fn matches_port_token(tok: &str, proc: &ProcessInfo, binding: &PortBinding) -> bool {
    if let Some(port_part) = tok.strip_prefix(':') {
        if !port_part.is_empty() {
            return binding.port.to_string().starts_with(port_part);
        }
    }
    if let Some(pid_part) = tok.strip_prefix("pid:") {
        if !pid_part.is_empty() {
            return proc.pid.to_string().starts_with(pid_part);
        }
    }
    if let Some(distro_part) = tok.strip_prefix("wsl:") {
        return match &proc.origin {
            ProcessOrigin::Wsl(d) => {
                distro_part.is_empty() || fuzzy_score(distro_part, d).is_some()
            }
            ProcessOrigin::Windows => false,
        };
    }

    if binding.port.to_string().starts_with(tok)
        || binding.protocol.to_string() == tok
        || binding.local_addr.to_ascii_lowercase().contains(tok)
        || proc.pid.to_string().starts_with(tok)
    {
        return true;
    }

    fuzzy_score(tok, proc.display_title()).is_some()
        || fuzzy_score(tok, &proc.dev.badge).is_some()
        || fuzzy_score(tok, &proc.name).is_some()
        || proc
            .dev
            .short_cwd
            .as_deref()
            .is_some_and(|c| fuzzy_score(tok, c).is_some())
        || proc
            .cwd
            .as_deref()
            .is_some_and(|c| fuzzy_score(tok, c).is_some())
        || fuzzy_score(tok, proc.origin.label()).is_some()
        || (proc.origin.is_wsl() && tok == "wsl")
}

/// Render the **Ports (Port Radar)** tab.
pub fn show_ports_tab(
    ui: &mut Ui,
    state: &mut RadarUiState,
    snapshot: &SystemSnapshot,
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let filter_id = Id::new("radar_ports_quick_filter");
    let mut quick_filter = ui
        .data(|d| d.get_temp::<PortQuickFilter>(filter_id))
        .unwrap_or_default();

    let all_matching = compute_visible_ports(snapshot, state);
    let counts = compute_port_chip_counts(&all_matching);

    let rows: Vec<(&ProcessInfo, &PortBinding)> = if quick_filter == PortQuickFilter::All {
        all_matching
    } else {
        all_matching
            .into_iter()
            .filter(|(proc, binding)| quick_filter.matches(proc, binding))
            .collect()
    };

    let exposed_count = rows.iter().filter(|(_, b)| b.is_wildcard()).count();

    // --- Compact Quick Filter Chips + Live Endpoint Summary Strip ---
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
                    quick_filter == PortQuickFilter::All,
                    p.emerald,
                    p,
                    || quick_filter = PortQuickFilter::All,
                );
                quick_chip(
                    ui,
                    "TCP",
                    counts.tcp,
                    quick_filter == PortQuickFilter::Tcp,
                    p.accent_sky,
                    p,
                    || quick_filter = PortQuickFilter::Tcp,
                );
                quick_chip(
                    ui,
                    "UDP",
                    counts.udp,
                    quick_filter == PortQuickFilter::Udp,
                    p.accent_indigo,
                    p,
                    || quick_filter = PortQuickFilter::Udp,
                );
                quick_chip(
                    ui,
                    "Windows",
                    counts.windows,
                    quick_filter == PortQuickFilter::Windows,
                    p.accent_sky,
                    p,
                    || quick_filter = PortQuickFilter::Windows,
                );
                quick_chip(
                    ui,
                    "WSL",
                    counts.wsl,
                    quick_filter == PortQuickFilter::Wsl,
                    p.teal,
                    p,
                    || quick_filter = PortQuickFilter::Wsl,
                );

                // Right-side live endpoint summary & sort reset
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    if (state.port_sort != PortSortKey::Port || state.port_sort_descending)
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Reset sort")
                                        .size(11.1)
                                        .color(p.accent_sky),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        state.port_sort = PortSortKey::Port;
                        state.port_sort_descending = false;
                    }

                    if exposed_count > 0 {
                        let exposed_col = if p.dark_mode {
                            p.amber
                        } else {
                            blend(p.amber, Color32::BLACK, 0.18)
                        };
                        ui.label(
                            RichText::new(format!("{exposed_count} exposed"))
                                .size(11.1)
                                .color(exposed_col),
                        )
                        .on_hover_text(
                            "Endpoints bound to 0.0.0.0 or :: (reachable across network interfaces)",
                        );
                        ui.label(RichText::new("·").size(11.1).color(p.text_muted));
                    }

                    let noun = if rows.len() == 1 {
                        "endpoint"
                    } else {
                        "endpoints"
                    };
                    ui.label(
                        RichText::new(format!("{} {noun}", rows.len()))
                            .size(11.2)
                            .color(p.text_secondary),
                    );
                });
            });
        });

    ui.data_mut(|d| d.insert_temp(filter_id, quick_filter));

    if rows.is_empty() {
        let subtitle = if !state.filter.query.is_empty() {
            format!(
                "No listening ports match \"{}\". Press Esc to clear search.",
                state.filter.query
            )
        } else if quick_filter != PortQuickFilter::All {
            if quick_filter == PortQuickFilter::Udp && !state.filter.show_system {
                "No developer UDP endpoints detected. Try toggling \"Show System\" or switching to All."
                    .into()
            } else {
                "No listening endpoints match the selected filter chip. Click All to view every port."
                    .into()
            }
        } else {
            "No active listening TCP/UDP ports were detected.".into()
        };
        empty_state(ui, "No listening ports", &subtitle, p);
        return;
    }

    let selected_idx = state.selected.as_ref().and_then(|sel| {
        rows.iter()
            .position(|(proc, _)| proc.origin == sel.origin && proc.pid == sel.pid)
    });

    let hover_state_id = Id::new("radar_ports_table_hovered_row");
    let prev_hovered_row: Option<usize> = if state.pending_confirm.is_none() {
        ui.data(|d| d.get_temp::<Option<usize>>(hover_state_id))
            .flatten()
    } else {
        None
    };
    let mut next_hovered_row: Option<usize> = None;
    let mut next_selected: Option<ProcessIdentity> = None;

    egui::Frame::NONE
        .inner_margin(Margin::symmetric(12, 0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.spacing_mut().item_spacing.y = 0.0;
            let table_outer_rect = ui.available_rect_before_wrap();
            let pointer_pos = if state.pending_confirm.is_none() {
                ui.ctx().pointer_hover_pos()
            } else {
                None
            };

            let mut builder = TableBuilder::new(ui)
                .id_salt("radar_ports_table")
                .striped(false)
                .sense(Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center))
                .auto_shrink([false, false])
                .column(Column::exact(70.0)) // Port (includes 8px left selection rail pad)
                .column(Column::exact(144.0).clip(true)) // Proto / Bind
                .column(Column::remainder().at_least(148.0).clip(true)) // Process
                .column(Column::initial(114.0).at_least(86.0).clip(true)) // CWD / Project
                .column(Column::exact(58.0)) // Origin
                .column(Column::exact(52.0)) // PID
                .column(Column::exact(70.0)) // Memory
                .column(Column::exact(78.0)); // Quiet-until-hover Kill Tree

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
                        port_sort_header(ui, "PORT", PortSortKey::Port, false, state, p);
                    });
                    header.col(|ui| {
                        port_sort_header(ui, "PROTO / BIND", PortSortKey::Bind, false, state, p);
                    });
                    header.col(|ui| {
                        port_sort_header(ui, "PROCESS", PortSortKey::Process, false, state, p);
                    });
                    header.col(|ui| {
                        ui.label(
                            RichText::new("CWD / PROJECT")
                                .size(10.5)
                                .strong()
                                .color(p.text_muted),
                        );
                    });
                    header.col(|ui| {
                        port_sort_header(ui, "ORIGIN", PortSortKey::Origin, false, state, p);
                    });
                    header.col(|ui| {
                        port_sort_header(ui, "PID", PortSortKey::Pid, true, state, p);
                    });
                    header.col(|ui| {
                        port_sort_header(ui, "MEMORY", PortSortKey::Memory, true, state, p);
                    });
                    header.col(|ui| {
                        let rect = ui.max_rect();
                        #[cfg(test)]
                        ui.data_mut(|d| {
                            d.insert_temp(Id::new("radar_ports_test_action_right"), rect.right());
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new("ACTION")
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
                    body.rows(PORT_ROW_HEIGHT, rows.len(), |mut row| {
                        let row_idx = row.index();
                        let (proc, binding) = rows[row_idx];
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

                        // Col 0: Selection rail + Port pill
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
                            badge_pill(ui, &binding.display_port(), p.emerald, p, true);
                        });

                        // Col 1: Protocol badge + Semantic Bind Address clarity
                        row.col(|ui| {
                            render_proto_bind_cell(ui, binding, p);
                        });

                        // Col 2: Owning process dev label + exe (vertically centered)
                        row.col(|ui| {
                            render_port_process_cell(ui, proc, is_selected, p);
                        });

                        // Col 3: CWD / Project
                        row.col(|ui| {
                            if let Some(short) = proc
                                .dev
                                .short_cwd
                                .as_deref()
                                .or(proc.dev.project_name.as_deref())
                            {
                                let resp = ui.add(
                                    egui::Label::new(
                                        RichText::new(truncate_ellipsis(short, 22))
                                            .monospace()
                                            .size(11.0)
                                            .color(p.text_secondary),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                                if let Some(full) = &proc.cwd {
                                    resp.on_hover_text(full);
                                }
                            } else {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new("—").size(11.5).color(p.text_muted),
                                    )
                                    .selectable(false),
                                );
                            }
                        });

                        // Col 4: Origin badge
                        row.col(|ui| match &proc.origin {
                            ProcessOrigin::Windows => {
                                badge_pill(ui, "Win", p.accent_sky, p, true);
                            }
                            ProcessOrigin::Wsl(distro) => {
                                let label = if distro.len() <= 9 {
                                    distro.as_str()
                                } else {
                                    "WSL"
                                };
                                badge_pill(ui, label, p.teal, p, true);
                            }
                        });

                        // Col 5: PID (tabular right-aligned)
                        row.col(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(2.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(proc.pid.to_string())
                                            .monospace()
                                            .size(11.4)
                                            .color(p.text_secondary),
                                    )
                                    .selectable(false),
                                );
                            });
                        });

                        // Col 6: Memory (tabular right-aligned)
                        row.col(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(2.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format_bytes(proc.memory_bytes))
                                            .monospace()
                                            .size(11.4)
                                            .color(p.memory_color(proc.memory_bytes)),
                                    )
                                    .selectable(false),
                                );
                            });
                        });

                        // Col 7: Calm-until-hover [Kill Tree] ghost button + continuous 1px row hairline
                        row.col(|ui| {
                            let cell_rect = ui.max_rect();
                            let emphasized = is_row_hovered || is_selected;

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(2.0);
                                let tip = if desc_count > 0 {
                                    format!(
                                        "Free {} by terminating PID {} + {} child(ren)",
                                        binding.display_port(),
                                        proc.pid,
                                        desc_count
                                    )
                                } else {
                                    format!(
                                        "Free {} by terminating PID {}",
                                        binding.display_port(),
                                        proc.pid
                                    )
                                };
                                let btn_resp = ghost_action_button(
                                    ui,
                                    "Kill Tree",
                                    ActionTone::Danger,
                                    emphasized,
                                    p,
                                )
                                .on_hover_text(tip);
                                #[cfg(test)]
                                ui.data_mut(|d| {
                                    d.insert_temp(
                                        Id::new("radar_ports_test_kill_btn_right"),
                                        btn_resp.rect.right(),
                                    );
                                });
                                if btn_resp.clicked() {
                                    dispatch_or_confirm_kill(
                                        proc,
                                        KillMode::Force,
                                        KillScope::ProcessTree,
                                        desc_count,
                                        state,
                                        actions,
                                    );
                                    row_action_clicked = true;
                                }
                            });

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
}

/// Render Protocol badge + semantically differentiated bind address:
/// - Wildcard (`0.0.0.0`, `::`, `*`): subtle amber indicator dot + crisp amber mono address + `LAN` micro-tag
/// - Loopback (`127.0.0.1`, `::1`): calm muted indicator dot + clean muted mono address
fn render_proto_bind_cell(ui: &mut Ui, binding: &PortBinding, p: &RadarPalette) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;

        let proto_label = match binding.protocol {
            Protocol::Tcp => "TCP",
            Protocol::Udp => "UDP",
        };
        badge_pill(
            ui,
            proto_label,
            p.protocol_color(binding.protocol),
            p,
            true,
        );

        let is_wildcard = binding.is_wildcard();
        let is_loopback = binding.is_loopback();

        // Semantic bind-scope dot (amber with soft glow for exposed wildcard, muted ring for loopback)
        let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
        if ui.is_rect_visible(dot_rect) {
            let center = dot_rect.center();
            if is_wildcard {
                ui.painter()
                    .circle_filled(center, 3.8, p.amber.linear_multiply(0.24));
                ui.painter().circle_filled(center, 2.2, p.amber);
            } else if is_loopback {
                ui.painter().circle_stroke(
                    center,
                    2.2,
                    Stroke::new(1.1_f32, blend(p.bg_canvas, p.text_muted, 0.72)),
                );
            } else {
                ui.painter().circle_filled(center, 2.2, p.accent_sky);
            }
        }

        let scope_tip = if is_wildcard {
            "Exposed bind (0.0.0.0 / ::) — reachable across all network interfaces / LAN"
        } else if is_loopback {
            "Local loopback only (localhost — not exposed to external network)"
        } else {
            "Specific network interface binding"
        };

        let addr_color = if is_wildcard {
            if p.dark_mode {
                p.amber
            } else {
                blend(p.amber, Color32::BLACK, 0.18)
            }
        } else if is_loopback {
            p.text_muted
        } else {
            p.text_secondary
        };

        ui.add(
            egui::Label::new(
                RichText::new(&binding.local_addr)
                    .monospace()
                    .size(11.1)
                    .color(addr_color),
            )
            .truncate()
            .selectable(false),
        )
        .on_hover_text(scope_tip);

        if is_wildcard {
            paint_exposed_micro_tag(ui, p).on_hover_text(scope_tip);
        }
    });
}

fn paint_exposed_micro_tag(ui: &mut Ui, p: &RadarPalette) -> egui::Response {
    let fg = if p.dark_mode {
        p.amber
    } else {
        blend(p.amber, Color32::BLACK, 0.18)
    };
    let bg = blend(p.bg_elevated, p.amber, if p.dark_mode { 0.14 } else { 0.11 });
    let border = blend(p.bg_elevated, p.amber, if p.dark_mode { 0.36 } else { 0.32 });

    let font = FontId::new(9.2, FontFamily::Monospace);
    let galley = ui.painter().layout_no_wrap("ALL".to_string(), font, fg);
    let desired = galley.size() + Vec2::new(7.0, 3.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::hover());

    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            CornerRadius::same(4),
            bg,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg);
    }

    resp
}

fn render_port_process_cell(
    ui: &mut Ui,
    proc: &ProcessInfo,
    is_selected: bool,
    p: &RadarPalette,
) {
    let badge_text = if proc.dev.badge.is_empty() {
        proc.dev.category.display_name()
    } else {
        proc.dev.badge.as_str()
    };
    let title = compact_dev_title(badge_text, proc.display_title());

    let full = ui.max_rect();
    let stack_h = 33.0_f32;
    let top_y = (full.center().y - stack_h * 0.5).max(full.top() + 2.0);
    let left_x = ui.cursor().left().min(full.max.x);
    let centered_rect = Rect::from_min_max(Pos2::new(left_x, top_y), full.max);

    ui.scope_builder(egui::UiBuilder::new().max_rect(centered_rect), |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.5;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                badge_pill(
                    ui,
                    badge_text,
                    p.category_color(proc.dev.category),
                    p,
                    false,
                );
                let title_color = if is_system_noise(proc) && !is_selected {
                    p.text_secondary
                } else {
                    p.text_primary
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(title)
                            .size(12.3)
                            .strong()
                            .color(title_color),
                    )
                    .truncate()
                    .selectable(false),
                );
            });
            ui.add(
                egui::Label::new(
                    RichText::new(&proc.name)
                        .monospace()
                        .size(10.2)
                        .color(p.text_muted),
                )
                .truncate()
                .selectable(false),
            );
        });
    });
}

fn port_sort_header(
    ui: &mut Ui,
    label: &str,
    key: PortSortKey,
    right_aligned: bool,
    state: &mut RadarUiState,
    p: &RadarPalette,
) {
    let active = state.port_sort == key;
    let color = if active { p.emerald } else { p.text_muted };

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
            paint_sort_arrow(ui, state.port_sort_descending, color);
        }
        let resp = ui
            .add(
                egui::Label::new(RichText::new(label).size(10.5).strong().color(color))
                    .sense(Sense::click())
                    .selectable(false),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if !right_aligned && active {
            paint_sort_arrow(ui, state.port_sort_descending, color);
        }

        if resp.clicked() {
            state.toggle_port_sort(key);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use radar_core::DemoDataProvider;

    #[test]
    fn port_quick_filters_partition_tcp_udp_windows_and_wsl() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let mut state = RadarUiState::new();
        state.set_show_system(true);

        let all = compute_visible_ports_with_filter(&snap, &state, PortQuickFilter::All);
        let tcp = compute_visible_ports_with_filter(&snap, &state, PortQuickFilter::Tcp);
        let udp = compute_visible_ports_with_filter(&snap, &state, PortQuickFilter::Udp);
        let win = compute_visible_ports_with_filter(&snap, &state, PortQuickFilter::Windows);
        let wsl = compute_visible_ports_with_filter(&snap, &state, PortQuickFilter::Wsl);

        assert!(!all.is_empty());
        assert!(!tcp.is_empty());
        assert!(!udp.is_empty(), "demo system snapshot includes UDP :5353");
        assert_eq!(tcp.len() + udp.len(), all.len());
        assert!(tcp.iter().all(|(_, b)| b.protocol == Protocol::Tcp));
        assert!(udp.iter().all(|(_, b)| b.protocol == Protocol::Udp));

        assert!(!win.is_empty());
        assert!(!wsl.is_empty());
        assert_eq!(win.len() + wsl.len(), all.len());
        assert!(win.iter().all(|(p, _)| p.origin.is_windows()));
        assert!(wsl.iter().all(|(p, _)| p.origin.is_wsl()));
    }

    #[test]
    fn ports_table_fits_inside_central_panel_with_inspector_open_at_1240x780() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        state.set_tab(crate::UiTab::Ports);
        state.select_first_visible(&snap);

        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));
        let mut central_rect = Rect::NOTHING;
        for _ in 0..2 {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                let _ = state.show_frame(ctx, &snap);
                central_rect = ctx.available_rect();
            });
        }

        let action_right = ctx
            .data(|d| d.get_temp::<f32>(Id::new("radar_ports_test_action_right")))
            .expect("ACTION header rendered");
        let kill_btn_right = ctx
            .data(|d| d.get_temp::<f32>(Id::new("radar_ports_test_kill_btn_right")))
            .expect("Kill Tree button rendered");

        assert!(
            action_right <= central_rect.right() - 10.0,
            "ACTION header clipped against Inspector: action_right={action_right:.1}, central_right={:.1}",
            central_rect.right()
        );
        assert!(
            kill_btn_right <= central_rect.right() - 10.0,
            "[Kill Tree] button clipped against Inspector: kill_btn_right={kill_btn_right:.1}, central_right={:.1}",
            central_rect.right()
        );
    }
}
