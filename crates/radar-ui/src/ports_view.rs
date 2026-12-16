//! **Ports (Port Radar)** tab: focused listening TCP/UDP socket table sorted by port number,
//! with bind-scope indicators, origin badges, owning developer context, and one-click `[Kill Tree]`.

use egui::{Align, Layout, Margin, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};
use radar_core::{
    format_bytes, fuzzy_score, is_system_noise, ActionRequest, KillMode, KillScope, PortBinding,
    ProcessIdentity, ProcessInfo, ProcessOrigin, ProcessTree, SystemSnapshot,
};

use crate::processes_view::dispatch_or_confirm_kill;
use crate::theme::{
    action_button, badge_pill, compact_dev_title, empty_state, paint_sort_arrow, truncate_ellipsis,
    RadarPalette,
};
use crate::RadarUiState;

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
            if tokens.is_empty() {
                return true;
            }
            tokens.iter().all(|tok| matches_port_token(tok, proc, binding))
        })
        .collect();

    let desc = state.port_sort_descending;
    rows.sort_by(|(pa, ba), (pb, bb)| {
        let ord = match state.port_sort {
            PortSortKey::Port => ba.port.cmp(&bb.port).then_with(|| ba.protocol.cmp(&bb.protocol)),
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
    let rows = compute_visible_ports(snapshot, state);

    // Compact subtitle strip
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
                ui.label(
                    RichText::new(format!("{} listening endpoint(s)", rows.len()))
                        .size(11.8)
                        .strong()
                        .color(p.text_primary),
                );
                ui.label(RichText::new("·").color(p.text_muted));
                ui.label(
                    RichText::new("Click any row to inspect, or Kill Tree to free a busy port instantly")
                        .size(11.3)
                        .color(p.text_muted),
                );
            });
        });

    if rows.is_empty() {
        let subtitle = if !state.filter.query.is_empty() {
            format!(
                "No listening ports match \"{}\". Press Esc to clear search.",
                state.filter.query
            )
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

    let mut next_selected: Option<ProcessIdentity> = None;

    egui::Frame::NONE
        .inner_margin(Margin::symmetric(12, 0))
        .show(ui, |ui| {
            let mut builder = TableBuilder::new(ui)
                .id_salt("radar_ports_table")
                .striped(true)
                .sense(Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center))
                .auto_shrink([false, false])
                .column(Column::exact(82.0)) // Port
                .column(Column::exact(144.0)) // Proto / Bind
                .column(Column::remainder().at_least(200.0).clip(true)) // Process
                .column(Column::initial(155.0).at_least(95.0).clip(true)) // CWD
                .column(Column::exact(88.0)) // Origin
                .column(Column::exact(64.0)) // PID
                .column(Column::exact(80.0)) // Memory
                .column(Column::exact(94.0)); // Action

            if state.scroll_to_selected {
                if let Some(idx) = selected_idx {
                    builder = builder.scroll_to_row(idx, None);
                }
                state.scroll_to_selected = false;
            }

            builder
                .header(26.0, |mut header| {
                    header.col(|ui| {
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
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new("ACTION")
                                    .size(10.5)
                                    .strong()
                                    .color(p.text_muted),
                            );
                        });
                    });
                })
                .body(|body| {
                    body.rows(42.0, rows.len(), |mut row| {
                        let (proc, binding) = rows[row.index()];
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

                        // Col 0: Port pill
                        row.col(|ui| {
                            badge_pill(ui, &binding.display_port(), p.emerald, p, true);
                        });

                        // Col 1: Protocol badge + bind address
                        row.col(|ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let proto_label = match binding.protocol {
                                    radar_core::Protocol::Tcp => "TCP",
                                    radar_core::Protocol::Udp => "UDP",
                                };
                                badge_pill(
                                    ui,
                                    proto_label,
                                    p.protocol_color(binding.protocol),
                                    p,
                                    true,
                                );
                                let scope_tip = if binding.is_wildcard() {
                                    "Bound to all network interfaces (reachable on LAN)"
                                } else if binding.is_loopback() {
                                    "Loopback only (localhost)"
                                } else {
                                    "Specific interface binding"
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&binding.local_addr)
                                            .monospace()
                                            .size(11.3)
                                            .color(if binding.is_wildcard() {
                                                p.amber
                                            } else {
                                                p.text_secondary
                                            }),
                                    )
                                    .truncate()
                                    .selectable(false),
                                )
                                .on_hover_text(scope_tip);
                            });
                        });

                        // Col 2: Owning process dev label + exe
                        row.col(|ui| {
                            let badge_text = if proc.dev.badge.is_empty() {
                                proc.dev.category.display_name()
                            } else {
                                proc.dev.badge.as_str()
                            };
                            let title = compact_dev_title(badge_text, proc.display_title());
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    badge_pill(
                                        ui,
                                        badge_text,
                                        p.category_color(proc.dev.category),
                                        p,
                                        false,
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(title)
                                                .size(12.4)
                                                .strong()
                                                .color(p.text_primary),
                                        )
                                        .truncate()
                                        .selectable(false),
                                    );
                                });
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&proc.name)
                                            .monospace()
                                            .size(10.3)
                                            .color(p.text_muted),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                            });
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
                                        RichText::new(truncate_ellipsis(short, 24))
                                            .monospace()
                                            .size(11.1)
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
                                let label = if distro.len() <= 10 {
                                    distro.as_str()
                                } else {
                                    "WSL"
                                };
                                badge_pill(ui, label, p.teal, p, true);
                            }
                        });

                        // Col 5: PID
                        row.col(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(proc.pid.to_string())
                                        .monospace()
                                        .size(11.6)
                                        .color(p.text_secondary),
                                );
                            });
                        });

                        // Col 6: Memory
                        row.col(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format_bytes(proc.memory_bytes))
                                        .monospace()
                                        .size(11.6)
                                        .color(p.memory_color(proc.memory_bytes)),
                                );
                            });
                        });

                        // Col 7: Prominent [Kill Tree] button
                        row.col(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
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
                                if action_button(ui, "Kill Tree", p.rose, true, p)
                                    .on_hover_text(tip)
                                    .clicked()
                                {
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
