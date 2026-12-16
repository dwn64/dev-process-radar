//! **WSL & Containers** tab: zero-wake stopped idle card, per-distro live WSL cards,
//! user-space Linux dev processes, and Docker / Podman container management controls.

use egui::{
    Align, CornerRadius, Layout, Margin, Pos2, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui,
    Vec2,
};
use radar_core::{
    filter_containers, filter_processes, format_bytes, ActionRequest, ContainerActionKind,
    ContainerInfo, ContainerState, FilterOptions, KillMode, KillScope, OriginFilter,
    ProcessIdentity, ProcessInfo, ProcessTree, SortColumn, SystemSnapshot, WslDistroSnapshot,
    WslHostStatus,
};

use crate::processes_view::dispatch_or_confirm_kill;
use crate::theme::{
    action_button, badge_pill, blend, card_frame, clickable_pill, compact_dev_title, hairline,
    paint_status_dot, subtle_button, truncate_ellipsis, RadarPalette,
};
use crate::RadarUiState;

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
                            .inner_margin(Margin::same(14))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 14.0;
                                for distro in &snapshot.wsl_distros {
                                    render_distro_card(ui, distro, state, full_tree, actions, p);
                                }
                            });
                    });
            }
        }
    }

    refresh_clicked
}

/// Polished zero-wake idle card rendered when `WslHostStatus::Sleeping` (no `vmmemWSL` running).
fn render_zero_wake_idle_card(ui: &mut Ui, p: &RadarPalette) -> bool {
    let mut check_clicked = false;

    ui.vertical_centered(|ui| {
        ui.add_space(46.0);
        egui::Frame::NONE
            .fill(p.bg_elevated)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(28, 24))
            .show(ui, |ui| {
                ui.set_max_width(540.0);
                ui.vertical_centered(|ui| {
                    // Dormant radar icon
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
                    if ui.is_rect_visible(rect) {
                        let c = rect.center();
                        let painter = ui.painter();
                        painter.circle_filled(
                            c,
                            22.0,
                            blend(p.bg_elevated, p.accent_indigo, 0.12),
                        );
                        painter.circle_stroke(
                            c,
                            22.0,
                            Stroke::new(1.2_f32, blend(p.bg_elevated, p.accent_indigo, 0.45)),
                        );
                        painter.circle_stroke(
                            c,
                            13.0,
                            Stroke::new(1.0_f32, p.border),
                        );
                        painter.circle_filled(c, 4.0, p.text_muted);
                    }

                    ui.add_space(10.0);
                    badge_pill(ui, "ZERO-WAKE MODE ACTIVE", p.teal, p, true);
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("WSL: Stopped — Zero-Wake Mode Active")
                            .size(16.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "vmmemWSL / vmmem is currently inactive. Dev Process Radar skips all wsl.exe polling so your stopped Linux distributions remain completely asleep with 0% CPU and 0 MB cold-boot overhead.",
                        )
                        .size(12.3)
                        .color(p.text_secondary),
                    );

                    ui.add_space(14.0);
                    // Center the 3 status chips horizontally inside the idle card
                    let chips: &[(&str, egui::Color32, bool)] = &[
                        ("0 wsl.exe calls", p.emerald, true),
                        ("vmmemWSL idle", p.text_muted, true),
                        ("Auto-attaches on launch", p.accent_sky, false),
                    ];
                    let total_chips_w: f32 = chips
                        .iter()
                        .map(|(text, _, mono)| {
                            let font = if *mono {
                                egui::FontId::new(10.8, egui::FontFamily::Monospace)
                            } else {
                                egui::FontId::new(10.8, egui::FontFamily::Proportional)
                            };
                            ui.painter()
                                .layout_no_wrap((*text).to_string(), font, p.text_primary)
                                .size()
                                .x
                                + 12.0
                        })
                        .sum::<f32>()
                        + 16.0; // two 8px gaps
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

                    ui.add_space(16.0);
                    if subtle_button(ui, "Check Status", false, p)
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
    accent: egui::Color32,
    action_label: Option<&str>,
    p: &RadarPalette,
) -> bool {
    let mut clicked = false;
    ui.vertical_centered(|ui| {
        ui.add_space(48.0);
        egui::Frame::NONE
            .fill(p.bg_elevated)
            .stroke(Stroke::new(1.0_f32, blend(p.border, accent, 0.45)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(24, 20))
            .show(ui, |ui| {
                ui.set_max_width(500.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(title)
                            .size(15.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(6.0);
                    ui.label(RichText::new(body).size(12.2).color(p.text_secondary));
                    if let Some(btn) = action_label {
                        ui.add_space(14.0);
                        if subtle_button(ui, btn, false, p).clicked() {
                            clicked = true;
                        }
                    }
                });
            });
    });
    clicked
}

fn render_distro_card(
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
        .filter(|c| c.state == ContainerState::Running)
        .count();

    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());

        // --- Distro Card Header ---
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            paint_status_dot(ui, p.emerald, true);
            ui.label(
                RichText::new(&distro.distro)
                    .size(14.5)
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
                if let Some(kernel) = &distro.kernel_version {
                    ui.label(
                        RichText::new(truncate_ellipsis(kernel, 32))
                            .monospace()
                            .size(10.8)
                            .color(p.text_muted),
                    )
                    .on_hover_text(kernel);
                }
                if let Some(host) = &distro.hostname {
                    ui.label(RichText::new("·").color(p.text_muted));
                    ui.label(
                        RichText::new(host)
                            .monospace()
                            .size(11.0)
                            .color(p.text_secondary),
                    );
                }
            });
        });

        ui.add_space(8.0);
        hairline(ui, p.border_subtle);
        ui.add_space(10.0);

        // --- Subsection A: Containers (Docker / Podman) ---
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("CONTAINERS (DOCKER / PODMAN)")
                    .size(10.8)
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
        ui.add_space(6.0);

        if containers.is_empty() {
            ui.label(
                RichText::new(if state.filter.query.is_empty() {
                    "No Docker or Podman containers detected in this distro."
                } else {
                    "No containers match the current search query."
                })
                .size(11.8)
                .color(p.text_muted),
            );
        } else {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                for c in containers {
                    render_container_row(ui, c, actions, p);
                }
            });
        }

        ui.add_space(14.0);
        hairline(ui, p.border_subtle);
        ui.add_space(10.0);

        // --- Subsection B: User-space WSL Dev Processes ---
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("WSL USER-SPACE DEV PROCESSES")
                    .size(10.8)
                    .strong()
                    .color(p.text_muted),
            );
            badge_pill(ui, &procs.len().to_string(), p.teal, p, true);
        });
        ui.add_space(6.0);

        if procs.is_empty() {
            ui.label(
                RichText::new(if state.filter.query.is_empty() {
                    "No user-space developer processes running inside this distro."
                } else {
                    "No WSL processes match the current search query."
                })
                .size(11.8)
                .color(p.text_muted),
            );
        } else {
            let mut filter_port: Option<u16> = None;
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                for proc in procs {
                    if let Some(port) =
                        render_wsl_process_row(ui, proc, state, full_tree, actions, p)
                    {
                        filter_port = Some(port);
                    }
                }
            });
            if let Some(port) = filter_port {
                state.filter.query = format!(":{port}");
            }
        }
    });
}

fn render_container_row(
    ui: &mut Ui,
    c: &ContainerInfo,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let state_color = p.container_state_color(c.state);
    let runtime_color = p.container_runtime_color(c.runtime);
    let is_running = c.state.is_running();

    egui::Frame::NONE
        .fill(p.bg_recessed)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 40.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    // Right: Container lifecycle buttons
                    if is_running
                        || matches!(
                            c.state,
                            ContainerState::Paused | ContainerState::Restarting
                        )
                    {
                        if action_button(ui, "Stop", p.rose, false, p)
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
                        if action_button(ui, "Restart", p.accent_sky, false, p)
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
                    } else if action_button(ui, "Start", p.emerald, true, p)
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

                    // Port mappings right-adjacent to actions
                    if !c.ports.is_empty() {
                        ui.add_space(4.0);
                        for pm in c.ports.iter().take(2) {
                            let label = match pm.host_port {
                                Some(hp) => format!(":{hp} -> {}", pm.container_port),
                                None => format!("{}/{}", pm.container_port, pm.protocol),
                            };
                            badge_pill(
                                ui,
                                &label,
                                if is_running { p.emerald } else { p.text_muted },
                                p,
                                true,
                            );
                        }
                        if c.ports.len() > 2 {
                            badge_pill(
                                ui,
                                &format!("+{}", c.ports.len() - 2),
                                p.text_muted,
                                p,
                                true,
                            );
                        }
                    }

                    // Left: Status dot, name, image, runtime badge, status text
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width().max(120.0), 40.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            paint_status_dot(ui, state_color, is_running);

                            ui.vertical(|ui| {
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
                                            .size(10.5)
                                            .color(p.text_muted),
                                    );
                                });
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(
                                        RichText::new(&c.image)
                                            .monospace()
                                            .size(11.1)
                                            .color(p.text_secondary),
                                    );
                                    ui.label(RichText::new("·").color(p.text_muted));
                                    ui.label(
                                        RichText::new(&c.status)
                                            .size(11.1)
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
                },
            );
        });
}

fn render_wsl_process_row(
    ui: &mut Ui,
    proc: &ProcessInfo,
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

    let bg = if is_selected {
        p.bg_row_selected
    } else {
        p.bg_recessed
    };
    let border = if is_selected {
        p.accent_sky
    } else {
        p.border_subtle
    };

    let mut action_clicked = false;
    let mut clicked_port = None;

    let frame_resp = egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 40.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    if action_button(ui, "Kill Tree", p.amber, false, p)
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
                    if action_button(ui, "Kill", p.rose, false, p)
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

                    // Telemetry: CPU & RAM
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("{:.1}%", proc.cpu_percent))
                            .monospace()
                            .size(11.4)
                            .color(p.cpu_color(proc.cpu_percent)),
                    );
                    ui.label(
                        RichText::new(format_bytes(proc.memory_bytes))
                            .monospace()
                            .size(11.4)
                            .color(p.memory_color(proc.memory_bytes)),
                    );

                    // Ports
                    for b in proc.ports.iter().take(2) {
                        if clickable_pill(ui, &b.display_port(), p.emerald, p, true)
                            .on_hover_text(format!("Click to filter by :{}", b.port))
                            .clicked()
                        {
                            clicked_port = Some(b.port);
                            action_clicked = true;
                        }
                    }

                    // Left: runtime pill, title, CWD, PID
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width().max(120.0), 40.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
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
                                ui.spacing_mut().item_spacing.y = 1.0;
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
                                let sub = match proc.dev.short_cwd.as_deref().or(proc.cwd.as_deref())
                                {
                                    Some(cwd) => format!(
                                        "{}  ·  PID {}  ·  {}",
                                        proc.name,
                                        proc.pid,
                                        truncate_ellipsis(cwd, 34)
                                    ),
                                    None => format!("{}  ·  PID {}", proc.name, proc.pid),
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(sub)
                                            .monospace()
                                            .size(10.4)
                                            .color(p.text_muted),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                            });
                        },
                    );
                },
            );
        });

    let interact = frame_resp.response.interact(Sense::click());
    if interact.hovered() && !is_selected {
        let r = frame_resp.response.rect;
        ui.painter().rect_stroke(
            r,
            CornerRadius::same(7),
            Stroke::new(1.0_f32, p.border),
            StrokeKind::Inside,
        );
    }
    if interact.clicked() && !action_clicked {
        state.selected = Some(proc.identity());
    }

    // Subtle left selection indicator bar
    if is_selected {
        let r = frame_resp.response.rect;
        ui.painter().line_segment(
            [
                Pos2::new(r.left() + 1.5, r.top() + 5.0),
                Pos2::new(r.left() + 1.5, r.bottom() - 5.0),
            ],
            Stroke::new(2.5_f32, p.accent_sky),
        );
    }

    clicked_port
}
