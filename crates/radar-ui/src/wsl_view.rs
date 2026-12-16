//! **WSL & Containers** tab: refined Zero-Wake stopped idle card, OrbStack-style
//! per-distro header & unified hairline-divided container list, and unified
//! user-space Linux dev process list with inline RAM/CPU micro-bars.

use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, Ui, Vec2,
};
use radar_core::{
    filter_containers, filter_processes, format_bytes, ActionRequest, ContainerActionKind,
    ContainerInfo, ContainerState, FilterOptions, KillMode, KillScope, OriginFilter,
    ProcessIdentity, ProcessInfo, ProcessTree, SortColumn, SystemSnapshot, WslDistroSnapshot,
    WslHostStatus,
};

use crate::processes_view::dispatch_or_confirm_kill;
use crate::theme::{
    badge_pill, blend, clickable_pill, compact_dev_title, ghost_action_button, paint_micro_bar,
    paint_selection_rail, paint_status_dot, paint_zero_wake_emblem, subtle_button,
    truncate_ellipsis, ActionTone, RadarPalette,
};
use crate::RadarUiState;

const MB_BYTES: u64 = 1024 * 1024;
const ROW_HEIGHT: f32 = 48.0;
const ACTIONS_COL_WIDTH: f32 = 122.0;

/// Ordered list of visible WSL process identities (for keyboard `↑`/`↓` navigation on WSL tab).
pub fn visible_wsl_identities(
    snapshot: &SystemSnapshot,
    state: &RadarUiState,
) -> Vec<ProcessIdentity> {
    let mut ids = Vec::new();
    for distro in &snapshot.wsl_distros {
        for proc in filtered_distro_processes(distro, state) {
            ids.push(proc.identity());
        }
    }
    ids
}

/// Count of visible WSL dev processes + containers for the tab header badge.
pub fn wsl_tab_item_count(snapshot: &SystemSnapshot, state: &RadarUiState) -> usize {
    snapshot
        .wsl_distros
        .iter()
        .map(|d| {
            filtered_distro_processes(d, state).len()
                + filter_containers(&d.containers, &state.filter.query).len()
        })
        .sum()
}

fn filtered_distro_processes<'a>(
    distro: &'a WslDistroSnapshot,
    state: &RadarUiState,
) -> Vec<&'a ProcessInfo> {
    let opts = FilterOptions {
        query: state.filter.query.clone(),
        show_system: state.filter.show_system,
        only_with_ports: false,
        origin: OriginFilter::All,
        category: None,
        sort_by: SortColumn::Relevance,
        sort_descending: true,
    };
    filter_processes(&distro.processes, &opts)
        .into_iter()
        .map(|fp| fp.process)
        .collect()
}

/// Render the **WSL & Containers** tab. Returns `true` if the user clicked a Refresh/Check button.
pub fn show_wsl_tab(
    ui: &mut Ui,
    state: &mut RadarUiState,
    snapshot: &SystemSnapshot,
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) -> bool {
    let mut refresh_clicked = false;

    match &snapshot.wsl_status {
        WslHostStatus::Sleeping => {
            refresh_clicked = render_zero_wake_idle_card(ui, p);
        }
        WslHostStatus::Unavailable => {
            render_status_notice_card(
                ui,
                "WSL2 Unavailable",
                "WSL2 was not detected on this machine. Install or enable Windows Subsystem for Linux to monitor Linux dev servers and Docker/Podman containers here.",
                p.text_muted,
                None,
                p,
            );
        }
        WslHostStatus::Error { message } => {
            refresh_clicked = render_status_notice_card(
                ui,
                "WSL Agent Connection Warning",
                message,
                p.amber,
                Some("Retry Connection"),
                p,
            );
        }
        WslHostStatus::Active { running_distros } => {
            if snapshot.wsl_distros.is_empty() {
                let names = if running_distros.is_empty() {
                    "WSL2 VM is active; waiting for distro agent snapshot...".to_string()
                } else {
                    format!(
                        "Connecting to live WSL2 agent(s) for {}...",
                        running_distros.join(", ")
                    )
                };
                refresh_clicked = render_status_notice_card(
                    ui,
                    "Attaching to Active WSL2 Distros",
                    &names,
                    p.teal,
                    Some("Refresh Now"),
                    p,
                );
            } else {
                ScrollArea::vertical()
                    .id_salt("radar_wsl_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::NONE
                            .inner_margin(Margin::symmetric(16, 12))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 18.0;
                                for distro in &snapshot.wsl_distros {
                                    render_distro_section(ui, distro, state, full_tree, actions, p);
                                }
                            });
                    });
            }
        }
    }

    refresh_clicked
}

/// Refined zero-wake idle card rendered when `WslHostStatus::Sleeping` (no `vmmemWSL` running).
fn render_zero_wake_idle_card(ui: &mut Ui, p: &RadarPalette) -> bool {
    let mut check_clicked = false;
    let avail_h = ui.available_height();
    let top_pad = ((avail_h - 332.0) * 0.40).clamp(24.0, 96.0);

    ui.vertical_centered(|ui| {
        ui.add_space(top_pad);
        egui::Frame::NONE
            .fill(p.bg_elevated)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::symmetric(34, 28))
            .shadow(ui.ctx().style().visuals.popup_shadow)
            .show(ui, |ui| {
                ui.set_max_width(530.0);
                ui.vertical_centered(|ui| {
                    // Refined layered dormant radar emblem
                    let (emblem_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                    paint_zero_wake_emblem(ui, emblem_rect.center(), 28.0, p);

                    ui.add_space(12.0);
                    badge_pill(ui, "ZERO-WAKE MODE ACTIVE", p.teal, p, true);
                    ui.add_space(9.0);
                    ui.label(
                        RichText::new("WSL: Stopped — Zero-Wake Mode Active")
                            .size(16.5)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(7.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(456.0_f32.min(ui.available_width()), 0.0),
                        Layout::top_down(Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(
                                    "vmmemWSL / vmmem is currently inactive. Dev Process Radar skips all wsl.exe polling so your stopped Linux distributions remain completely asleep with 0% CPU and 0 MB cold-boot overhead.",
                                )
                                .size(12.2)
                                .color(p.text_secondary),
                            );
                        },
                    );

                    ui.add_space(16.0);
                    // Balanced centered 3-chip status row
                    let chips: &[(&str, Color32, bool)] = &[
                        ("0 wsl.exe calls", p.emerald, true),
                        ("vmmemWSL idle", p.text_muted, true),
                        ("Auto-attaches on launch", p.accent_sky, false),
                    ];
                    let total_chips_w: f32 = chips
                        .iter()
                        .map(|(text, _, mono)| {
                            let font = if *mono {
                                FontId::new(10.8, FontFamily::Monospace)
                            } else {
                                FontId::new(10.8, FontFamily::Proportional)
                            };
                            ui.painter()
                                .layout_no_wrap((*text).to_string(), font, p.text_primary)
                                .size()
                                .x
                                + 12.0
                        })
                        .sum::<f32>()
                        + 16.0;
                    ui.allocate_ui_with_layout(
                        Vec2::new(total_chips_w, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            for (text, color, mono) in chips {
                                badge_pill(ui, text, *color, p, *mono);
                            }
                        },
                    );

                    ui.add_space(18.0);
                    if subtle_button(ui, "Check Status", true, p)
                        .on_hover_text("Check host process table for an active vmmemWSL instance")
                        .clicked()
                    {
                        check_clicked = true;
                    }
                });
            });
    });

    check_clicked
}

fn render_status_notice_card(
    ui: &mut Ui,
    title: &str,
    body: &str,
    accent: Color32,
    action_label: Option<&str>,
    p: &RadarPalette,
) -> bool {
    let mut clicked = false;
    let avail_h = ui.available_height();
    let top_pad = ((avail_h - 200.0) * 0.36).clamp(28.0, 96.0);

    ui.vertical_centered(|ui| {
        ui.add_space(top_pad);
        egui::Frame::NONE
            .fill(p.bg_elevated)
            .stroke(Stroke::new(1.0_f32, blend(p.border, accent, 0.45)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(28, 22))
            .shadow(ui.ctx().style().visuals.popup_shadow)
            .show(ui, |ui| {
                ui.set_max_width(500.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(title)
                            .size(15.5)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(6.0);
                    ui.label(RichText::new(body).size(12.2).color(p.text_secondary));
                    if let Some(btn) = action_label {
                        ui.add_space(14.0);
                        if subtle_button(ui, btn, true, p).clicked() {
                            clicked = true;
                        }
                    }
                });
            });
    });
    clicked
}

/// Render an OrbStack-style distro header + unified hairline-divided Containers card +
/// unified hairline-divided WSL User-Space Dev Processes card.
fn render_distro_section(
    ui: &mut Ui,
    distro: &WslDistroSnapshot,
    state: &mut RadarUiState,
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let procs = filtered_distro_processes(distro, state);
    let containers = filter_containers(&distro.containers, &state.filter.query);

    let running_containers = distro
        .containers
        .iter()
        .filter(|c| c.state.is_running())
        .count();
    let stopped_containers = distro.containers.len().saturating_sub(running_containers);
    let exposed_ports: usize = distro
        .containers
        .iter()
        .filter(|c| c.state.is_running())
        .map(|c| c.ports.iter().filter(|pm| pm.host_port.is_some()).count())
        .sum();

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;

        // --- OrbStack-Style Distro Header Card ---
        egui::Frame::NONE
            .fill(p.bg_elevated)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 4.0;

                // Row 1: Distro identity + runtime pills + host/kernel metadata
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    paint_status_dot(ui, p.emerald, true);
                    ui.label(
                        RichText::new(&distro.distro)
                            .size(15.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    badge_pill(ui, "Agent Live", p.emerald, p, false);
                    if distro.docker_available {
                        badge_pill(ui, "Docker", p.accent_sky, p, false);
                    }
                    if distro.podman_available {
                        badge_pill(ui, "Podman", p.violet, p, false);
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if let Some(kernel) = &distro.kernel_version {
                            ui.label(
                                RichText::new(truncate_ellipsis(kernel, 34))
                                    .monospace()
                                    .size(10.8)
                                    .color(p.text_muted),
                            )
                            .on_hover_text(kernel);
                        }
                        if let Some(host) = &distro.hostname {
                            if distro.kernel_version.is_some() {
                                ui.label(RichText::new("·").color(p.text_muted));
                            }
                            ui.label(
                                RichText::new(host)
                                    .monospace()
                                    .size(11.0)
                                    .color(p.text_secondary),
                            );
                        }
                    });
                });

                // Row 2: Crisp summary strip (`4 running · 1 stopped · 6 exposed ports`)
                ui.horizontal(|ui| {
                    ui.add_space(17.0);
                    ui.spacing_mut().item_spacing.x = 6.0;

                    ui.label(
                        RichText::new(format!("{running_containers} running"))
                            .size(11.3)
                            .strong()
                            .color(if running_containers > 0 {
                                p.emerald
                            } else {
                                p.text_muted
                            }),
                    );
                    summary_dot(ui, p);
                    ui.label(
                        RichText::new(format!("{stopped_containers} stopped"))
                            .size(11.3)
                            .color(p.text_secondary),
                    );
                    summary_dot(ui, p);
                    ui.label(
                        RichText::new(format!(
                            "{exposed_ports} exposed {}",
                            if exposed_ports == 1 { "port" } else { "ports" }
                        ))
                        .size(11.3)
                        .color(if exposed_ports > 0 {
                            p.accent_sky
                        } else {
                            p.text_muted
                        }),
                    );
                    summary_dot(ui, p);
                    ui.label(
                        RichText::new(format!(
                            "{} dev {}",
                            procs.len(),
                            if procs.len() == 1 {
                                "process"
                            } else {
                                "processes"
                            }
                        ))
                        .size(11.3)
                        .color(p.teal),
                    );
                });
            });

        ui.add_space(11.0);

        // --- Subsection A: Unified Containers Surface ---
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            ui.label(
                RichText::new("CONTAINERS")
                    .size(10.5)
                    .strong()
                    .color(p.text_muted),
            );
            badge_pill(
                ui,
                &format!("{running_containers}/{} running", distro.containers.len()),
                if running_containers > 0 {
                    p.emerald
                } else {
                    p.text_muted
                },
                p,
                true,
            );
        });
        ui.add_space(5.0);

        unified_list_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;

            if containers.is_empty() {
                egui::Frame::NONE
                    .inner_margin(Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(if state.filter.query.is_empty() {
                                "No Docker or Podman containers detected in this distro."
                            } else {
                                "No containers match the current search query."
                            })
                            .size(11.8)
                            .color(p.text_muted),
                        );
                    });
            } else {
                let count = containers.len();
                for (idx, c) in containers.iter().enumerate() {
                    render_container_row(ui, c, idx == 0, idx + 1 == count, actions, p);
                    if idx + 1 < count {
                        inset_row_divider(ui, 12.0, p.row_separator);
                    }
                }
            }
        });

        ui.add_space(12.0);

        // --- Subsection B: Unified WSL User-Space Dev Processes Surface ---
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            ui.label(
                RichText::new("WSL USER-SPACE DEV PROCESSES")
                    .size(10.5)
                    .strong()
                    .color(p.text_muted),
            );
            badge_pill(ui, &procs.len().to_string(), p.teal, p, true);
        });
        ui.add_space(5.0);

        let mem_scale = procs
            .iter()
            .map(|pr| pr.memory_bytes)
            .max()
            .unwrap_or(0)
            .max(512 * MB_BYTES) as f32;

        let mut filter_port: Option<u16> = None;
        unified_list_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;

            if procs.is_empty() {
                egui::Frame::NONE
                    .inner_margin(Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(if state.filter.query.is_empty() {
                                "No user-space developer processes running inside this distro."
                            } else {
                                "No WSL processes match the current search query."
                            })
                            .size(11.8)
                            .color(p.text_muted),
                        );
                    });
            } else {
                let count = procs.len();
                for (idx, proc) in procs.iter().enumerate() {
                    if let Some(port) = render_wsl_process_row(
                        ui,
                        proc,
                        idx == 0,
                        idx + 1 == count,
                        mem_scale,
                        state,
                        full_tree,
                        actions,
                        p,
                    ) {
                        filter_port = Some(port);
                    }
                    if idx + 1 < count {
                        inset_row_divider(ui, 12.0, p.row_separator);
                    }
                }
            }
        });
        if let Some(port) = filter_port {
            state.filter.query = format!(":{port}");
        }
    });
}

fn unified_list_frame(p: &RadarPalette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.bg_elevated)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(1))
}

fn summary_dot(ui: &mut Ui, p: &RadarPalette) {
    ui.label(RichText::new("·").size(11.3).color(p.text_muted));
}

fn inset_row_divider(ui: &mut Ui, inset_x: f32, color: Color32) {
    let avail = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, 1.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().line_segment(
            [
                Pos2::new(rect.left() + inset_x, rect.center().y),
                Pos2::new(rect.right() - inset_x, rect.center().y),
            ],
            Stroke::new(1.0_f32, color),
        );
    }
}

fn row_corner_radius(is_first: bool, is_last: bool) -> CornerRadius {
    CornerRadius {
        nw: if is_first { 9 } else { 0 },
        ne: if is_first { 9 } else { 0 },
        sw: if is_last { 9 } else { 0 },
        se: if is_last { 9 } else { 0 },
    }
}

fn render_container_row(
    ui: &mut Ui,
    c: &ContainerInfo,
    is_first: bool,
    is_last: bool,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let state_color = p.container_state_color(c.state);
    let runtime_color = p.container_runtime_color(c.runtime);
    let is_running = c.state.is_running();

    let avail_w = ui.available_width();
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, ROW_HEIGHT), Sense::hover());
    let is_hovered = ui.rect_contains_pointer(row_rect);

    if ui.is_rect_visible(row_rect) && is_hovered {
        ui.painter().rect_filled(
            row_rect,
            row_corner_radius(is_first, is_last),
            p.bg_row_hover,
        );
    }

    let inner = Rect::from_min_max(
        Pos2::new(row_rect.left() + 13.0, row_rect.top()),
        Pos2::new(row_rect.right() - 13.0, row_rect.bottom()),
    );
    let mut row_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::right_to_left(Align::Center)),
    );
    row_ui.spacing_mut().item_spacing.x = 8.0;

    // Right: Fixed-width lifecycle action zone (calm ghost at rest, tinted on row hover)
    row_ui.allocate_ui_with_layout(
        Vec2::new(ACTIONS_COL_WIDTH, ROW_HEIGHT),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if is_running
                || matches!(
                    c.state,
                    ContainerState::Paused | ContainerState::Restarting
                )
            {
                if ghost_action_button(ui, "Stop", ActionTone::Danger, is_hovered, p)
                    .on_hover_text(format!("Stop {} ({})", c.name, c.runtime))
                    .clicked()
                {
                    actions.push(ActionRequest::ContainerAction {
                        distro: c.distro.clone(),
                        runtime: c.runtime,
                        container_id: c.id.clone(),
                        action: ContainerActionKind::Stop,
                    });
                }
                if ghost_action_button(ui, "Restart", ActionTone::Accent, is_hovered, p)
                    .on_hover_text(format!("Restart {} ({})", c.name, c.runtime))
                    .clicked()
                {
                    actions.push(ActionRequest::ContainerAction {
                        distro: c.distro.clone(),
                        runtime: c.runtime,
                        container_id: c.id.clone(),
                        action: ContainerActionKind::Restart,
                    });
                }
            } else if ghost_action_button(ui, "Start", ActionTone::Success, is_hovered, p)
                .on_hover_text(format!("Start {} ({})", c.name, c.runtime))
                .clicked()
            {
                actions.push(ActionRequest::ContainerAction {
                    distro: c.distro.clone(),
                    runtime: c.runtime,
                    container_id: c.id.clone(),
                    action: ContainerActionKind::Start,
                });
            }
        },
    );

    // Right-adjacent: Cleanly right-aligned tabular port-mapping pills (`:5433 → 5432`)
    // Added directly in reverse order inside right_to_left so they stay compact and left-to-right.
    if !c.ports.is_empty() {
        if c.ports.len() > 2 {
            badge_pill(
                &mut row_ui,
                &format!("+{}", c.ports.len() - 2),
                p.text_muted,
                p,
                true,
            );
        }
        for pm in c.ports.iter().take(2).rev() {
            let label = match pm.host_port {
                Some(hp) => format!(":{hp} → {}", pm.container_port),
                None => format!("{}/{}", pm.container_port, pm.protocol),
            };
            badge_pill(
                &mut row_ui,
                &label,
                if is_running { p.emerald } else { p.text_muted },
                p,
                true,
            );
        }
    }

    // Left: Status dot, container name, runtime/compose pills, image & status
    let left_w = row_ui.available_width().max(120.0);
    row_ui.allocate_ui_with_layout(
        Vec2::new(left_w, ROW_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 9.0;
            paint_status_dot(ui, state_color, is_running);

            ui.vertical(|ui| {
                ui.add_space(7.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new(&c.name)
                            .size(12.8)
                            .strong()
                            .color(if is_running {
                                p.text_primary
                            } else {
                                p.text_secondary
                            }),
                    );
                    badge_pill(ui, &c.runtime.to_string(), runtime_color, p, false);
                    if let Some(proj) = &c.compose_project {
                        badge_pill(ui, proj, p.accent_indigo, p, true);
                    }
                    ui.label(
                        RichText::new(&c.short_id)
                            .monospace()
                            .size(10.4)
                            .color(p.text_muted),
                    );
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new(&c.image)
                            .monospace()
                            .size(11.0)
                            .color(p.text_secondary),
                    );
                    ui.label(RichText::new("·").color(p.text_muted));
                    ui.label(
                        RichText::new(&c.status)
                            .size(11.0)
                            .color(if is_running {
                                p.emerald
                            } else {
                                p.text_muted
                            }),
                    );
                });
            });
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn render_wsl_process_row(
    ui: &mut Ui,
    proc: &ProcessInfo,
    is_first: bool,
    is_last: bool,
    mem_scale: f32,
    state: &mut RadarUiState,
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) -> Option<u16> {
    let is_selected = state
        .selected
        .as_ref()
        .is_some_and(|s| s.origin == proc.origin && s.pid == proc.pid);
    let desc_count = full_tree
        .descendants_postorder(&proc.origin, proc.pid)
        .len()
        .saturating_sub(1);

    let avail_w = ui.available_width();
    let (row_rect, row_resp) = ui.allocate_exact_size(Vec2::new(avail_w, ROW_HEIGHT), Sense::click());
    let is_hovered = ui.rect_contains_pointer(row_rect);
    let emphasized = is_hovered || is_selected;

    if ui.is_rect_visible(row_rect) {
        let cr = row_corner_radius(is_first, is_last);
        if is_selected {
            ui.painter().rect_filled(row_rect, cr, p.bg_row_selected);
            paint_selection_rail(ui, row_rect, p);
        } else if is_hovered {
            ui.painter().rect_filled(row_rect, cr, p.bg_row_hover);
        }
    }

    let mut action_clicked = false;
    let mut clicked_port = None;

    let inner = Rect::from_min_max(
        Pos2::new(row_rect.left() + 13.0, row_rect.top()),
        Pos2::new(row_rect.right() - 13.0, row_rect.bottom()),
    );
    let mut row_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::right_to_left(Align::Center)),
    );
    row_ui.spacing_mut().item_spacing.x = 10.0;

    // Right: Fixed-width quiet-until-hover action buttons
    row_ui.allocate_ui_with_layout(
        Vec2::new(ACTIONS_COL_WIDTH, ROW_HEIGHT),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if ghost_action_button(ui, "Kill Tree", ActionTone::Warning, emphasized, p)
                .on_hover_text(format!("Terminate WSL PID {} and descendants", proc.pid))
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
                action_clicked = true;
            }
            if ghost_action_button(ui, "Kill", ActionTone::Danger, emphasized, p)
                .on_hover_text(format!("Force kill WSL PID {}", proc.pid))
                .clicked()
            {
                dispatch_or_confirm_kill(
                    proc,
                    KillMode::Force,
                    KillScope::Single,
                    desc_count,
                    state,
                    actions,
                );
                action_clicked = true;
            }
        },
    );

    // CPU cell with inline micro-bar
    let cpu_ratio = (proc.cpu_percent / 25.0).clamp(0.0, 1.0);
    let cpu_bar_col = if proc.cpu_percent >= 40.0 {
        p.rose
    } else if proc.cpu_percent >= 15.0 {
        p.amber
    } else {
        p.emerald
    };
    paint_metric_bar_cell(
        &mut row_ui,
        58.0,
        &format!("{:.1}%", proc.cpu_percent),
        p.cpu_color(proc.cpu_percent),
        cpu_ratio,
        cpu_bar_col,
        p,
    );

    // Memory cell with inline micro-bar
    let mem_ratio = (proc.memory_bytes as f32 / mem_scale).clamp(0.0, 1.0);
    let mem_bar_col = if proc.memory_bytes >= 1536 * MB_BYTES {
        p.rose
    } else if proc.memory_bytes >= 512 * MB_BYTES {
        p.amber
    } else {
        p.accent_sky
    };
    paint_metric_bar_cell(
        &mut row_ui,
        82.0,
        &format_bytes(proc.memory_bytes),
        p.memory_color(proc.memory_bytes),
        mem_ratio,
        mem_bar_col,
        p,
    );

    // Clickable listening port pills (added directly in reverse inside right_to_left)
    if !proc.ports.is_empty() {
        if proc.ports.len() > 2 {
            badge_pill(
                &mut row_ui,
                &format!("+{}", proc.ports.len() - 2),
                p.text_muted,
                p,
                true,
            );
        }
        for b in proc.ports.iter().take(2).rev() {
            if clickable_pill(&mut row_ui, &b.display_port(), p.emerald, p, true)
                .on_hover_text(format!("Click to filter by :{}", b.port))
                .clicked()
            {
                clicked_port = Some(b.port);
                action_clicked = true;
            }
        }
    }

    // Left: runtime pill, title, executable + PID + CWD
    let left_w = row_ui.available_width().max(120.0);
    row_ui.allocate_ui_with_layout(
        Vec2::new(left_w, ROW_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let badge_text = if proc.dev.badge.is_empty() {
                proc.dev.category.display_name()
            } else {
                proc.dev.badge.as_str()
            };
            let title = compact_dev_title(badge_text, proc.display_title());
            badge_pill(
                ui,
                badge_text,
                p.category_color(proc.dev.category),
                p,
                false,
            );
            ui.vertical(|ui| {
                ui.add_space(7.5);
                ui.spacing_mut().item_spacing.y = 2.0;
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
                let sub = match proc.dev.short_cwd.as_deref().or(proc.cwd.as_deref()) {
                    Some(cwd) => format!(
                        "{}  ·  PID {}  ·  {}",
                        proc.name,
                        proc.pid,
                        truncate_ellipsis(cwd, 38)
                    ),
                    None => format!("{}  ·  PID {}", proc.name, proc.pid),
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(sub)
                            .monospace()
                            .size(10.5)
                            .color(p.text_muted),
                    )
                    .truncate()
                    .selectable(false),
                );
            });
        },
    );

    if row_resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
        && !action_clicked
    {
        state.selected = Some(proc.identity());
    }

    clicked_port
}

fn paint_metric_bar_cell(
    ui: &mut Ui,
    width: f32,
    value: &str,
    value_color: Color32,
    ratio: f32,
    bar_fill: Color32,
    p: &RadarPalette,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, ROW_HEIGHT), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let cy = rect.center().y;
    ui.painter().text(
        Pos2::new(rect.right(), cy - 4.5),
        Align2::RIGHT_CENTER,
        value,
        FontId::new(11.3, FontFamily::Monospace),
        value_color,
    );

    let bar_w = (width - 2.0).min(64.0);
    let bar_rect = Rect::from_min_size(
        Pos2::new(rect.right() - bar_w, cy + 5.5),
        Vec2::new(bar_w, 3.0),
    );
    paint_micro_bar(ui, bar_rect, ratio, bar_fill, p.track_bg);
}
