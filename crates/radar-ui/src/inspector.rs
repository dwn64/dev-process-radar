//! Collapsible right-hand **Process Inspector** drawer showing full developer context,
//! trust/signer status, PID/PPID navigation, command line, CWD, executable path,
//! listening ports, clickable child processes, and termination controls.

use egui::{
    Align, CornerRadius, Layout, Margin, RichText, ScrollArea, Sense, SidePanel, Stroke, Ui, Vec2,
};
use radar_core::{
    format_bytes, format_uptime_ms, is_system_noise, ActionRequest, KillMode, KillScope,
    ProcessIdentity, ProcessInfo, ProcessOrigin, ProcessTree, SystemSnapshot,
};

use crate::processes_view::dispatch_or_confirm_kill;
use crate::theme::{
    action_button, badge_pill, blend, clickable_pill, compact_dev_title, hairline, metric_tile,
    subtle_button, truncate_ellipsis, RadarPalette,
};
use crate::RadarUiState;

/// Render the collapsible right-hand Process Inspector side panel when a process is selected.
pub fn show_inspector_panel(
    ctx: &egui::Context,
    state: &mut RadarUiState,
    snapshot: &SystemSnapshot,
    all_procs: &[ProcessInfo],
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let Some(sel) = state.selected.clone() else {
        return;
    };

    let Some(proc) = snapshot.find_process(&sel.origin, sel.pid).cloned() else {
        // Process exited since last frame — close inspector cleanly.
        state.selected = None;
        return;
    };

    let mut close_inspector = false;
    let mut jump_to: Option<ProcessIdentity> = None;

    let parent_proc = if proc.ppid > 0 && proc.ppid != proc.pid {
        snapshot.find_process(&proc.origin, proc.ppid).cloned()
    } else {
        None
    };

    let children: Vec<ProcessInfo> = full_tree
        .children_of(all_procs, &proc.origin, proc.pid)
        .into_iter()
        .cloned()
        .collect();

    let desc_count = full_tree
        .descendants_postorder(&proc.origin, proc.pid)
        .len()
        .saturating_sub(1);
    let subtree_mem = full_tree.subtree_memory_bytes(all_procs, &proc.origin, proc.pid);

    SidePanel::right("radar_process_inspector")
        .resizable(true)
        .default_width(360.0)
        .width_range(310.0..=500.0)
        .frame(
            egui::Frame::NONE
                .fill(p.bg_elevated)
                .stroke(Stroke::new(1.0_f32, p.border))
                .inner_margin(Margin::same(14)),
        )
        .show(ctx, |ui| {
            // Reserve sticky bottom action bar so it stays visible while details scroll
            let action_bar_height = 50.0;
            let body_height = (ui.available_height() - action_bar_height).max(120.0);

            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), body_height),
                Layout::top_down(Align::LEFT),
                |ui| {
                    // --- Header: Badges + Close Button ---
                    ui.horizontal(|ui| {
                        let badge_text = if proc.dev.badge.is_empty() {
                            proc.dev.category.display_name()
                        } else {
                            proc.dev.badge.as_str()
                        };
                        badge_pill(
                            ui,
                            badge_text,
                            p.category_color(proc.dev.category),
                            p,
                            false,
                        );
                        match &proc.origin {
                            ProcessOrigin::Windows => {
                                badge_pill(ui, "Windows", p.accent_sky, p, true);
                            }
                            ProcessOrigin::Wsl(distro) => {
                                badge_pill(ui, &format!("WSL · {distro}"), p.teal, p, true);
                            }
                        }
                        if is_system_noise(&proc) {
                            badge_pill(ui, "System", p.text_muted, p, true);
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("×")
                                            .size(15.0)
                                            .strong()
                                            .color(p.text_secondary),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Close inspector (Esc)")
                                .clicked()
                            {
                                close_inspector = true;
                            }
                        });
                    });

                    ui.add_space(6.0);

                    let badge_text = if proc.dev.badge.is_empty() {
                        proc.dev.category.display_name()
                    } else {
                        proc.dev.badge.as_str()
                    };
                    let title = compact_dev_title(badge_text, proc.display_title());
                    ui.label(
                        RichText::new(title)
                            .size(15.5)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            RichText::new(&proc.name)
                                .monospace()
                                .size(11.3)
                                .color(p.text_secondary),
                        );
                        if let Some(detail) = &proc.dev.detail {
                            ui.label(RichText::new("·").color(p.text_muted));
                            ui.label(
                                RichText::new(truncate_ellipsis(detail, 36))
                                    .size(11.3)
                                    .color(p.text_muted),
                            );
                        }
                    });

                    ui.add_space(8.0);

                    // --- Trust / Signer Row ---
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        badge_pill(
                            ui,
                            &proc.trust.to_string(),
                            p.trust_color(proc.trust),
                            p,
                            false,
                        );
                        if let Some(signer) = &proc.signer {
                            ui.label(RichText::new(signer).size(11.2).color(p.text_secondary));
                        }
                        if proc.is_wow64 {
                            badge_pill(ui, "32-bit", p.text_muted, p, true);
                        }
                    });

                    if proc.access_denied {
                        ui.add_space(6.0);
                        egui::Frame::NONE
                            .fill(blend(p.bg_elevated, p.amber, 0.12))
                            .stroke(Stroke::new(1.0_f32, blend(p.bg_elevated, p.amber, 0.40)))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(
                                        "Protected / elevated process — full PEB details unavailable without elevation.",
                                    )
                                    .size(11.0)
                                    .color(p.amber),
                                );
                            });
                    }

                    ui.add_space(10.0);

                    // --- KPI Metric Strip (RAM, CPU, Threads, Uptime) ---
                    let avail = ui.available_width();
                    let gap = 6.0;
                    let tile_w = ((avail - gap * 3.0) / 4.0).max(64.0);
                    let uptime_str = proc
                        .uptime_ms(snapshot.timestamp_ms)
                        .map(format_uptime_ms)
                        .unwrap_or_else(|| "—".into());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        let ram_tile = metric_tile(
                            ui,
                            "RAM",
                            &format_bytes(proc.memory_bytes),
                            p.memory_color(proc.memory_bytes),
                            p,
                            tile_w,
                        );
                        if let Some(priv_b) = proc.private_bytes {
                            ram_tile.on_hover_text(format!(
                                "Working Set: {}\nPrivate Bytes: {}\nSubtree Total: {}",
                                format_bytes(proc.memory_bytes),
                                format_bytes(priv_b),
                                format_bytes(subtree_mem)
                            ));
                        }
                        metric_tile(
                            ui,
                            "CPU",
                            &format!("{:.1}%", proc.cpu_percent),
                            p.cpu_color(proc.cpu_percent),
                            p,
                            tile_w,
                        );
                        let thr_tile = metric_tile(
                            ui,
                            "Threads",
                            &proc.thread_count.to_string(),
                            p.text_primary,
                            p,
                            tile_w,
                        );
                        if let Some(handles) = proc.handle_count {
                            thr_tile.on_hover_text(format!("OS Handles: {handles}"));
                        }
                        metric_tile(ui, "Uptime", &uptime_str, p.text_secondary, p, tile_w);
                    });

                    ui.add_space(10.0);
                    hairline(ui, p.border_subtle);
                    ui.add_space(8.0);

                    // --- Scrollable Details Body ---
                    ScrollArea::vertical()
                        .id_salt("radar_inspector_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 10.0;

                            // Lineage: PID, clickable PPID, User, Session
                            section_heading(ui, "IDENTITY & LINEAGE", p);
                            egui::Frame::NONE
                                .fill(p.bg_recessed)
                                .stroke(Stroke::new(1.0_f32, p.border_subtle))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 5.0;

                                    kv_row(ui, "PID", p, |ui| {
                                        ui.label(
                                            RichText::new(proc.pid.to_string())
                                                .monospace()
                                                .strong()
                                                .size(11.8)
                                                .color(p.text_primary),
                                        );
                                    });

                                    kv_row(ui, "PPID", p, |ui| {
                                        if let Some(parent) = &parent_proc {
                                            let p_title = truncate_ellipsis(
                                                compact_dev_title(
                                                    &parent.dev.badge,
                                                    parent.display_title(),
                                                ),
                                                22,
                                            );
                                            if clickable_pill(
                                                ui,
                                                &format!("{} · {p_title}", parent.pid),
                                                p.accent_sky,
                                                p,
                                                true,
                                            )
                                            .on_hover_text("Click to inspect parent process")
                                            .clicked()
                                            {
                                                jump_to = Some(parent.identity());
                                            }
                                        } else {
                                            ui.label(
                                                RichText::new(proc.ppid.to_string())
                                                    .monospace()
                                                    .size(11.6)
                                                    .color(p.text_muted),
                                            );
                                        }
                                    });

                                    if let Some(user) = &proc.user {
                                        kv_row(ui, "User", p, |ui| {
                                            ui.label(
                                                RichText::new(user)
                                                    .monospace()
                                                    .size(11.2)
                                                    .color(p.text_secondary),
                                            );
                                        });
                                    }

                                    if let Some(sess) = proc.session_id {
                                        kv_row(ui, "Session", p, |ui| {
                                            ui.label(
                                                RichText::new(format!("Session {sess}"))
                                                    .monospace()
                                                    .size(11.2)
                                                    .color(p.text_secondary),
                                            );
                                        });
                                    }
                                });

                            // Listening Ports
                            if !proc.ports.is_empty() {
                                section_heading(
                                    ui,
                                    &format!("LISTENING PORTS ({})", proc.ports.len()),
                                    p,
                                );
                                egui::Frame::NONE
                                    .fill(p.bg_recessed)
                                    .stroke(Stroke::new(1.0_f32, p.border_subtle))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(10, 8))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.spacing_mut().item_spacing.y = 5.0;
                                        for binding in &proc.ports {
                                            ui.horizontal(|ui| {
                                                let proto_lbl = match binding.protocol {
                                                    radar_core::Protocol::Tcp => "TCP",
                                                    radar_core::Protocol::Udp => "UDP",
                                                };
                                                badge_pill(
                                                    ui,
                                                    proto_lbl,
                                                    p.protocol_color(binding.protocol),
                                                    p,
                                                    true,
                                                );
                                                ui.label(
                                                    RichText::new(binding.display_endpoint())
                                                        .monospace()
                                                        .size(11.6)
                                                        .color(p.text_primary),
                                                );
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        let (scope_lbl, scope_col) =
                                                            if binding.is_wildcard() {
                                                                ("All", p.amber)
                                                            } else if binding.is_loopback() {
                                                                ("Local", p.emerald)
                                                            } else {
                                                                ("Bind", p.text_muted)
                                                            };
                                                        badge_pill(
                                                            ui, scope_lbl, scope_col, p, false,
                                                        );
                                                    },
                                                );
                                            });
                                        }
                                    });
                            }

                            // Full Command Line
                            copyable_code_section(
                                ui,
                                ctx,
                                "COMMAND LINE",
                                proc.cmdline.as_deref(),
                                "Command line unavailable",
                                None,
                                actions,
                                p,
                            );

                            // Working Directory (with [Copy] + [Open Folder])
                            let open_origin = proc.origin.clone();
                            copyable_code_section(
                                ui,
                                ctx,
                                "WORKING DIRECTORY",
                                proc.cwd.as_deref(),
                                "Working directory unavailable",
                                Some(&open_origin),
                                actions,
                                p,
                            );

                            // Executable Path
                            copyable_code_section(
                                ui,
                                ctx,
                                "EXECUTABLE PATH",
                                proc.exe_path.as_deref(),
                                "Executable path unavailable",
                                None,
                                actions,
                                p,
                            );

                            // Child Processes
                            section_heading(
                                ui,
                                &format!("CHILD PROCESSES ({})", children.len()),
                                p,
                            );
                            if children.is_empty() {
                                ui.label(
                                    RichText::new("No direct child processes.")
                                        .size(11.5)
                                        .color(p.text_muted),
                                );
                            } else {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    for child in &children {
                                        if render_child_item(ui, child, p) {
                                            jump_to = Some(child.identity());
                                        }
                                    }
                                });
                            }

                            ui.add_space(6.0);
                        });
                },
            );

            // --- Sticky Bottom Action Bar ---
            hairline(ui, p.border);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                if subtle_button(ui, "Graceful Close", false, p)
                    .on_hover_text("Send polite termination signal (WM_CLOSE / SIGTERM)")
                    .clicked()
                {
                    dispatch_or_confirm_kill(
                        &proc,
                        KillMode::Graceful,
                        KillScope::Single,
                        desc_count,
                        state,
                        actions,
                    );
                }

                if action_button(ui, "Force Kill", p.rose, false, p)
                    .on_hover_text("Immediately terminate this process (TerminateProcess / SIGKILL)")
                    .clicked()
                {
                    dispatch_or_confirm_kill(
                        &proc,
                        KillMode::Force,
                        KillScope::Single,
                        desc_count,
                        state,
                        actions,
                    );
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let tree_label = if desc_count > 0 {
                        format!("Kill Tree ({})", desc_count + 1)
                    } else {
                        "Kill Tree".to_string()
                    };
                    if action_button(ui, &tree_label, p.rose, true, p)
                        .on_hover_text("Terminate this process and all descendants bottom-up")
                        .clicked()
                    {
                        dispatch_or_confirm_kill(
                            &proc,
                            KillMode::Force,
                            KillScope::ProcessTree,
                            desc_count,
                            state,
                            actions,
                        );
                    }
                });
            });
        });

    if close_inspector {
        state.selected = None;
    } else if let Some(target_id) = jump_to {
        state.selected = Some(target_id);
        state.scroll_to_selected = true;
    }
}

fn section_heading(ui: &mut Ui, title: &str, p: &RadarPalette) {
    ui.label(
        RichText::new(title)
            .size(10.4)
            .strong()
            .color(p.text_muted),
    );
}

fn kv_row(ui: &mut Ui, key: &str, p: &RadarPalette, add_val: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [62.0, 16.0],
            egui::Label::new(RichText::new(key).size(11.3).color(p.text_muted)).selectable(false),
        );
        add_val(ui);
    });
}

#[allow(clippy::too_many_arguments)]
fn copyable_code_section(
    ui: &mut Ui,
    ctx: &egui::Context,
    heading: &str,
    value: Option<&str>,
    empty_text: &str,
    open_folder_origin: Option<&ProcessOrigin>,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            section_heading(ui, heading, p);
            if let Some(text) = value {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    if let Some(origin) = open_folder_origin {
                        if action_button(ui, "Open Folder", p.accent_sky, false, p)
                            .on_hover_text("Open directory in system file explorer")
                            .clicked()
                        {
                            actions.push(ActionRequest::OpenFolder {
                                path: text.to_string(),
                                origin: origin.clone(),
                            });
                        }
                    }
                    if action_button(ui, "Copy", p.text_secondary, false, p)
                        .on_hover_text("Copy to clipboard")
                        .clicked()
                    {
                        ctx.copy_text(text.to_string());
                        actions.push(ActionRequest::CopyText {
                            text: text.to_string(),
                        });
                    }
                });
            }
        });

        egui::Frame::NONE
            .fill(p.bg_recessed)
            .stroke(Stroke::new(1.0_f32, p.border_subtle))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(9, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(text) = value {
                    ui.add(
                        egui::Label::new(
                            RichText::new(text)
                                .monospace()
                                .size(11.0)
                                .color(p.text_primary),
                        )
                        .wrap(),
                    );
                } else {
                    ui.label(
                        RichText::new(empty_text)
                            .size(11.3)
                            .italics()
                            .color(p.text_muted),
                    );
                }
            });
    });
}

fn render_child_item(ui: &mut Ui, child: &ProcessInfo, p: &RadarPalette) -> bool {
    let frame = egui::Frame::NONE
        .fill(p.bg_recessed)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let badge = if child.dev.badge.is_empty() {
                    child.dev.category.display_name()
                } else {
                    child.dev.badge.as_str()
                };
                badge_pill(ui, badge, p.category_color(child.dev.category), p, false);
                let title = truncate_ellipsis(compact_dev_title(badge, child.display_title()), 22);
                ui.add(
                    egui::Label::new(
                        RichText::new(title)
                            .size(11.8)
                            .strong()
                            .color(p.text_primary),
                    )
                    .truncate()
                    .selectable(false),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format_bytes(child.memory_bytes))
                            .monospace()
                            .size(10.8)
                            .color(p.text_secondary),
                    );
                    ui.label(
                        RichText::new(format!("#{}", child.pid))
                            .monospace()
                            .size(10.6)
                            .color(p.text_muted),
                    );
                });
            });
        });

    let resp = frame
        .response
        .interact(Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Click to inspect child process");
    if resp.hovered() {
        ui.painter().rect_stroke(
            frame.response.rect,
            CornerRadius::same(6),
            Stroke::new(1.0_f32, p.border_focus),
            egui::StrokeKind::Inside,
        );
    }
    resp.clicked()
}
