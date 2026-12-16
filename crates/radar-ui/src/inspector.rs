//! Collapsible right-hand **Process Inspector** drawer showing developer context,
//! live rolling CPU & Memory sparklines, trust/origin badges, PID/PPID navigation,
//! listening ports, elevated code wells (command line, CWD, executable path),
//! clickable child processes, and a sticky bottom termination action bar.

use egui::scroll_area::ScrollBarVisibility;
use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Pos2, Rect, Response,
    RichText, ScrollArea, Sense, SidePanel, Stroke, StrokeKind, Ui, Vec2,
};
use radar_core::{
    format_bytes, format_uptime_ms, is_system_noise, ActionRequest, KillMode, KillScope,
    ProcessIdentity, ProcessInfo, ProcessOrigin, ProcessTree, SystemSnapshot,
};

use crate::processes_view::dispatch_or_confirm_kill;
use crate::theme::{
    action_button, badge_pill, blend, clickable_pill, compact_dev_title, ghost_action_button,
    hairline, paint_sparkline, truncate_ellipsis, ActionTone, RadarPalette,
};
use crate::RadarUiState;

const MB_BYTES: u64 = 1024 * 1024;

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

    let proc_id = proc.identity();
    let fallback_mem_mb = proc.memory_bytes as f32 / (MB_BYTES as f32);
    let (cpu_samples, mem_samples): (Vec<f32>, Vec<f32>) = match state.process_history(&proc_id) {
        Some(hist) => (hist.cpu_samples.clone(), hist.mem_mb_samples.clone()),
        None => (vec![proc.cpu_percent.max(0.0)], vec![fallback_mem_mb]),
    };

    SidePanel::right("radar_process_inspector")
        .resizable(true)
        .default_width(372.0)
        .width_range(320.0..=520.0)
        .show_separator_line(true)
        .frame(
            egui::Frame::NONE
                .fill(p.bg_elevated)
                .inner_margin(Margin {
                    left: 13,
                    right: 13,
                    top: 8,
                    bottom: 7,
                }),
        )
        .show(ctx, |ui| {
            // Exact explicit vertical rhythm across header, scroll region, and sticky action bar
            ui.spacing_mut().item_spacing.y = 0.0;

            // Reserve sticky bottom action bar (1px hairline + 7px gap + 22px buttons)
            let action_bar_height = 32.0;
            let body_height = (ui.available_height() - action_bar_height).max(120.0);

            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), body_height),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    // --- Compact Header: Badges + Close Button ---
                    let badge_text = if proc.dev.badge.is_empty() {
                        proc.dev.category.display_name()
                    } else {
                        proc.dev.badge.as_str()
                    };

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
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
                            if render_close_button(ui, p) {
                                close_inspector = true;
                            }
                        });
                    });

                    ui.add_space(4.0);

                    // --- Title + Executable Name (deduplicated against detail) ---
                    let title = compact_dev_title(badge_text, proc.display_title());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0;
                        ui.add(
                            egui::Label::new(
                                RichText::new(title)
                                    .size(15.0)
                                    .strong()
                                    .color(p.text_primary),
                            )
                            .truncate(),
                        );
                        if !proc.name.eq_ignore_ascii_case(title) {
                            ui.label(
                                RichText::new(&proc.name)
                                    .monospace()
                                    .size(11.0)
                                    .color(p.text_muted),
                            );
                        }
                    });

                    if let Some(detail) = &proc.dev.detail {
                        let trimmed = detail.trim();
                        if !trimmed.is_empty()
                            && !trimmed.eq_ignore_ascii_case(title)
                            && !trimmed.eq_ignore_ascii_case(&proc.name)
                        {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(truncate_ellipsis(trimmed, 48))
                                        .size(11.0)
                                        .color(p.text_secondary),
                                )
                                .truncate(),
                            );
                        }
                    }

                    ui.add_space(4.0);

                    // --- Trust / Origin Status Row ---
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        match &proc.origin {
                            ProcessOrigin::Wsl(distro) => {
                                badge_pill(ui, "WSL / Linux", p.teal, p, false);
                                ui.label(
                                    RichText::new(format!("Linux ELF · {distro}"))
                                        .size(10.8)
                                        .color(p.text_secondary),
                                );
                            }
                            ProcessOrigin::Windows => {
                                badge_pill(
                                    ui,
                                    &proc.trust.to_string(),
                                    p.trust_color(proc.trust),
                                    p,
                                    false,
                                );
                                if let Some(signer) = &proc.signer {
                                    ui.label(
                                        RichText::new(truncate_ellipsis(signer, 34))
                                            .size(10.8)
                                            .color(p.text_secondary),
                                    );
                                }
                            }
                        }
                        if proc.is_wow64 {
                            badge_pill(ui, "32-bit", p.text_muted, p, true);
                        }
                    });

                    if proc.access_denied {
                        ui.add_space(5.0);
                        egui::Frame::NONE
                            .fill(blend(p.bg_elevated, p.amber, 0.12))
                            .stroke(Stroke::new(1.0_f32, blend(p.bg_elevated, p.amber, 0.40)))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(
                                        "Protected / elevated process — full PEB details unavailable without elevation.",
                                    )
                                    .size(10.8)
                                    .color(p.amber),
                                );
                            });
                    }

                    ui.add_space(5.0);

                    // --- Live Memory & CPU Sparkline Cards ---
                    let avail = ui.available_width();
                    let gap = 7.0;
                    let card_w = ((avail - gap) * 0.5).max(120.0);

                    let mem_peak = mem_samples
                        .iter()
                        .copied()
                        .filter(|v| v.is_finite())
                        .fold(0.0_f32, f32::max);
                    let mem_max = (mem_peak * 1.22).max(16.0);
                    let mem_stroke = if proc.memory_bytes >= 1536 * MB_BYTES {
                        p.rose
                    } else if proc.memory_bytes >= 512 * MB_BYTES {
                        p.amber
                    } else {
                        p.accent_sky
                    };

                    let cpu_peak = cpu_samples
                        .iter()
                        .copied()
                        .filter(|v| v.is_finite())
                        .fold(0.0_f32, f32::max);
                    let cpu_max = (cpu_peak * 1.35).max(5.0);
                    let cpu_stroke = if proc.cpu_percent >= 40.0 {
                        p.rose
                    } else if proc.cpu_percent >= 15.0 {
                        p.amber
                    } else {
                        p.emerald
                    };

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;

                        let ram_card = telemetry_sparkline_card(
                            ui,
                            "MEMORY",
                            &format_bytes(proc.memory_bytes),
                            p.memory_color(proc.memory_bytes),
                            &mem_samples,
                            mem_max,
                            mem_stroke,
                            p,
                            card_w,
                        );
                        let mut ram_tip = format!(
                            "Working Set: {}\nSubtree Total: {}",
                            format_bytes(proc.memory_bytes),
                            format_bytes(subtree_mem)
                        );
                        if let Some(priv_b) = proc.private_bytes {
                            ram_tip = format!(
                                "Working Set: {}\nPrivate Bytes: {}\nSubtree Total: {}",
                                format_bytes(proc.memory_bytes),
                                format_bytes(priv_b),
                                format_bytes(subtree_mem)
                            );
                        }
                        ram_card.on_hover_text(ram_tip);

                        let cpu_card = telemetry_sparkline_card(
                            ui,
                            "CPU",
                            &format!("{:.1}%", proc.cpu_percent),
                            p.cpu_color(proc.cpu_percent),
                            &cpu_samples,
                            cpu_max,
                            cpu_stroke,
                            p,
                            card_w,
                        );
                        cpu_card.on_hover_text(format!(
                            "Current CPU: {:.1}%\nWindow Peak: {:.1}% ({} samples)",
                            proc.cpu_percent,
                            cpu_peak,
                            cpu_samples.len()
                        ));
                    });

                    ui.add_space(5.0);

                    // --- Compact Metadata Pill Strip (Threads · Uptime · Subtree / Handles) ---
                    let uptime_str = proc
                        .uptime_ms(snapshot.timestamp_ms)
                        .map(format_uptime_ms)
                        .unwrap_or_else(|| "—".into());

                    egui::Frame::NONE
                        .fill(p.surface_raised)
                        .stroke(Stroke::new(1.0_f32, p.border_subtle))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(9, 3))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                meta_kv(ui, "Threads", &proc.thread_count.to_string(), p);
                                meta_dot(ui, p);
                                meta_kv(ui, "Uptime", &uptime_str, p);
                                if desc_count > 0 {
                                    meta_dot(ui, p);
                                    meta_kv(ui, "Subtree", &format_bytes(subtree_mem), p);
                                } else if let Some(handles) = proc.handle_count {
                                    meta_dot(ui, p);
                                    meta_kv(ui, "Handles", &handles.to_string(), p);
                                }
                            });
                        });

                    ui.add_space(6.0);
                    hairline(ui, p.border_subtle);
                    ui.add_space(5.0);

                    // --- Scrollable Details Body ---
                    ScrollArea::vertical()
                        .id_salt("radar_inspector_scroll")
                        .auto_shrink([false, false])
                        .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 5.0;

                            // 1. Identity & Lineage (compact elevated surface well)
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.5;
                                section_heading(ui, "IDENTITY & LINEAGE", p);
                                well_frame(p, Margin::symmetric(9, 4)).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 2.5;

                                    // Row 1: PID on left, optional Session on right
                                    ui.horizontal(|ui| {
                                        ui.add_sized(
                                            [48.0, 16.0],
                                            egui::Label::new(
                                                RichText::new("PID").size(10.8).color(p.text_muted),
                                            )
                                            .selectable(false),
                                        );
                                        ui.label(
                                            RichText::new(proc.pid.to_string())
                                                .monospace()
                                                .strong()
                                                .size(11.4)
                                                .color(p.text_primary),
                                        );
                                        if let Some(sess) = proc.session_id {
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(format!("Session {sess}"))
                                                            .monospace()
                                                            .size(10.6)
                                                            .color(p.text_secondary),
                                                    );
                                                },
                                            );
                                        }
                                    });

                                    // Row 2: Clickable PPID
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
                                                    .size(11.2)
                                                    .color(p.text_muted),
                                            );
                                        }
                                    });

                                    // Row 3: User
                                    if let Some(user) = &proc.user {
                                        kv_row(ui, "User", p, |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(user)
                                                        .monospace()
                                                        .size(10.8)
                                                        .color(p.text_secondary),
                                                )
                                                .truncate(),
                                            );
                                        });
                                    }
                                });
                            });

                            // 2. Listening Ports
                            if !proc.ports.is_empty() {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.5;
                                    section_heading(
                                        ui,
                                        &format!("LISTENING PORTS ({})", proc.ports.len()),
                                        p,
                                    );
                                    well_frame(p, Margin::symmetric(9, 4)).show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.spacing_mut().item_spacing.y = 3.0;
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
                                                        .size(11.2)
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
                                });
                            }

                            // 3. Full Command Line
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

                            // 4. Working Directory (with ghost [Copy] + [Open Folder])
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

                            // 5. Executable Path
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

                            // 6. Child Processes (unified hairline-divided surface well)
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                section_heading(
                                    ui,
                                    &format!("CHILD PROCESSES ({})", children.len()),
                                    p,
                                );
                                if children.is_empty() {
                                    ui.label(
                                        RichText::new("No direct child processes.")
                                            .size(11.0)
                                            .color(p.text_muted),
                                    );
                                } else {
                                    well_frame(p, Margin::same(1)).show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        let count = children.len();
                                        for (idx, child) in children.iter().enumerate() {
                                            if render_child_item(
                                                ui,
                                                child,
                                                idx == 0,
                                                idx + 1 == count,
                                                p,
                                            ) {
                                                jump_to = Some(child.identity());
                                            }
                                            if idx + 1 < count {
                                                inset_divider(ui, 8.0, p.row_separator);
                                            }
                                        }
                                    });
                                }
                            });

                            // Generous bottom breathing space above the sticky action bar
                            ui.add_space(8.0);
                        });
                },
            );

            // --- Sticky Bottom Action Bar ---
            hairline(ui, p.border_subtle);
            ui.add_space(7.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                if ghost_action_button(ui, "Graceful Close", ActionTone::Neutral, true, p)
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

                if ghost_action_button(ui, "Force Kill", ActionTone::Danger, true, p)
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

fn well_frame(p: &RadarPalette, margin: Margin) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.surface_raised)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(margin)
}

fn render_close_button(ui: &mut Ui, p: &RadarPalette) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if resp.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(5), p.bg_row_hover);
        }
        let col = if resp.hovered() {
            p.text_primary
        } else {
            p.text_secondary
        };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "×",
            FontId::new(14.5, FontFamily::Proportional),
            col,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Close inspector (Esc)")
        .clicked()
}

#[allow(clippy::too_many_arguments)]
fn telemetry_sparkline_card(
    ui: &mut Ui,
    label: &str,
    value: &str,
    value_color: Color32,
    samples: &[f32],
    max_val: f32,
    spark_stroke: Color32,
    p: &RadarPalette,
    width: f32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 48.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(7),
            p.surface_raised,
            Stroke::new(1.0_f32, p.border_subtle),
            StrokeKind::Inside,
        );

        painter.text(
            Pos2::new(rect.left() + 8.0, rect.top() + 5.5),
            Align2::LEFT_TOP,
            label,
            FontId::new(9.6, FontFamily::Proportional),
            p.text_muted,
        );
        painter.text(
            Pos2::new(rect.right() - 8.0, rect.top() + 4.5),
            Align2::RIGHT_TOP,
            value,
            FontId::new(11.8, FontFamily::Monospace),
            value_color,
        );

        let spark_rect = Rect::from_min_max(
            Pos2::new(rect.left() + 7.0, rect.top() + 21.0),
            Pos2::new(rect.right() - 7.0, rect.bottom() - 4.0),
        );
        let fill_alpha = if p.dark_mode { 58 } else { 42 };
        paint_sparkline(ui, spark_rect, samples, max_val, spark_stroke, fill_alpha);
    }
    response
}

fn meta_kv(ui: &mut Ui, label: &str, value: &str, p: &RadarPalette) {
    ui.label(RichText::new(label).size(10.5).color(p.text_muted));
    ui.label(
        RichText::new(value)
            .monospace()
            .size(10.6)
            .color(p.text_secondary),
    );
}

fn meta_dot(ui: &mut Ui, p: &RadarPalette) {
    ui.label(RichText::new("·").size(10.6).color(p.text_muted));
}

fn section_heading(ui: &mut Ui, title: &str, p: &RadarPalette) {
    ui.label(
        RichText::new(title)
            .size(10.0)
            .strong()
            .color(p.text_muted),
    );
}

fn kv_row(ui: &mut Ui, key: &str, p: &RadarPalette, add_val: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [48.0, 16.0],
            egui::Label::new(RichText::new(key).size(10.8).color(p.text_muted)).selectable(false),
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
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 22.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                section_heading(ui, heading, p);
                if let Some(text) = value {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        if let Some(origin) = open_folder_origin {
                            if ghost_action_button(
                                ui,
                                "Open Folder",
                                ActionTone::Accent,
                                false,
                                p,
                            )
                            .on_hover_text("Open directory in system file explorer")
                            .clicked()
                            {
                                actions.push(ActionRequest::OpenFolder {
                                    path: text.to_string(),
                                    origin: origin.clone(),
                                });
                            }
                        }
                        if ghost_action_button(ui, "Copy", ActionTone::Neutral, false, p)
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
            },
        );

        well_frame(p, Margin::symmetric(9, 4)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(text) = value {
                ui.add(
                    egui::Label::new(
                        RichText::new(text)
                            .monospace()
                            .size(10.6)
                            .color(p.text_primary),
                    )
                    .wrap(),
                );
            } else {
                ui.label(
                    RichText::new(empty_text)
                        .size(10.8)
                        .italics()
                        .color(p.text_muted),
                );
            }
        });
    });
}

fn inset_divider(ui: &mut Ui, inset_x: f32, color: Color32) {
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

fn render_child_item(
    ui: &mut Ui,
    child: &ProcessInfo,
    is_first: bool,
    is_last: bool,
    p: &RadarPalette,
) -> bool {
    let avail = ui.available_width();
    let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(avail, 28.0), Sense::click());
    let is_hovered = ui.rect_contains_pointer(row_rect);

    if ui.is_rect_visible(row_rect) && is_hovered {
        let cr = CornerRadius {
            nw: if is_first { 5 } else { 0 },
            ne: if is_first { 5 } else { 0 },
            sw: if is_last { 5 } else { 0 },
            se: if is_last { 5 } else { 0 },
        };
        ui.painter().rect_filled(row_rect, cr, p.bg_row_hover);
    }

    let inner = Rect::from_min_max(
        Pos2::new(row_rect.left() + 8.0, row_rect.top()),
        Pos2::new(row_rect.right() - 8.0, row_rect.bottom()),
    );
    let mut row_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    row_ui.spacing_mut().item_spacing.x = 6.0;

    let badge = if child.dev.badge.is_empty() {
        child.dev.category.display_name()
    } else {
        child.dev.badge.as_str()
    };
    badge_pill(
        &mut row_ui,
        badge,
        p.category_color(child.dev.category),
        p,
        false,
    );
    let title = truncate_ellipsis(compact_dev_title(badge, child.display_title()), 20);
    row_ui.add(
        egui::Label::new(
            RichText::new(title)
                .size(11.4)
                .strong()
                .color(p.text_primary),
        )
        .truncate()
        .selectable(false),
    );
    row_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(
            RichText::new(format_bytes(child.memory_bytes))
                .monospace()
                .size(10.6)
                .color(p.text_secondary),
        );
        ui.label(
            RichText::new(format!("#{}", child.pid))
                .monospace()
                .size(10.4)
                .color(p.text_muted),
        );
    });

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Click to inspect child process")
        .clicked()
}
