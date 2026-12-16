//! Spacious editorial right-hand **Process Inspector** drawer:
//! live CPU & Memory sparkline cards, borderless hairline-separated lineage & telemetry rows,
//! recessed monospace code wells with quiet `Copy` / `Open` links, child navigation,
//! and a clean sticky termination bar.

use egui::scroll_area::ScrollBarVisibility;
use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Pos2, Rect, Response,
    RichText, ScrollArea, Sense, SidePanel, Stroke, StrokeKind, Ui, Vec2,
};
use radar_core::{
    format_bytes, format_uptime_ms, is_system_noise, ActionRequest, KillMode, KillScope,
    ProcessIdentity, ProcessInfo, ProcessOrigin, ProcessTree, SystemSnapshot, TrustStatus,
};

use crate::processes_view::{dispatch_or_confirm_kill, find_group_in_visible};
use crate::theme::{
    blend, clickable_inline_port, compact_dev_title, ghost_action_button, hairline,
    human_purpose_and_title, inline_ghost_link, paint_micro_bar, paint_process_icon,
    static_scroll_source, truncate_ellipsis, ActionTone, RadarPalette,
};
use crate::RadarUiState;

const MB_BYTES: u64 = 1024 * 1024;

/// Render the collapsible right-hand Process Inspector drawer when a process is selected.
#[allow(clippy::too_many_arguments)]
pub fn show_inspector_panel(
    ctx: &egui::Context,
    state: &mut RadarUiState,
    snapshot: &SystemSnapshot,
    all_procs: &[&ProcessInfo],
    visible_procs: &[&ProcessInfo],
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let Some(sel) = state.selected.clone() else {
        return;
    };

    let Some(proc) = snapshot.find_process_identity(&sel) else {
        state.selected = None;
        return;
    };

    let mut close_inspector = false;
    let mut jump_to: Option<ProcessIdentity> = None;

    let parent_proc = if proc.ppid > 0 && proc.ppid != proc.pid {
        snapshot.find_process(&proc.origin, proc.ppid)
    } else {
        None
    };

    let children = full_tree.children_of_refs(all_procs, &proc.origin, proc.pid);
    let desc_count = full_tree.descendant_count(&proc.origin, proc.pid);
    let subtree_mem = full_tree
        .index_of(&proc.origin, proc.pid)
        .map_or(0, |i| full_tree.subtree_memory_by_index(i));

    let group_info = find_group_in_visible(visible_procs, &sel).map(|g| {
        (
            g.display_title,
            g.purpose_subtitle,
            g.total_memory_bytes,
            g.members,
        )
    });

    SidePanel::right("radar_process_inspector")
        .resizable(true)
        .default_width(380.0)
        .width_range(340.0..=500.0)
        .show_separator_line(false)
        .frame(
            egui::Frame::NONE
                .fill(p.bg_elevated)
                .inner_margin(Margin {
                    left: 18,
                    right: 18,
                    top: 16,
                    bottom: 12,
                }),
        )
        .show(ctx, |ui| {
            let panel_rect = ui.max_rect();
            ui.painter().line_segment(
                [
                    Pos2::new(panel_rect.left() - 18.0 + 0.5, panel_rect.top() - 16.0),
                    Pos2::new(panel_rect.left() - 18.0 + 0.5, panel_rect.bottom() + 12.0),
                ],
                Stroke::new(1.0_f32, p.border_subtle),
            );

            ui.spacing_mut().item_spacing.y = 0.0;

            let action_bar_height = 48.0;
            let body_height = (ui.available_height() - action_bar_height).max(140.0);

            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), body_height),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;

                    // --- Header: Runtime dot + Origin + Close ---
                    let badge_text = if proc.dev.badge.is_empty() {
                        proc.dev.category.display_name()
                    } else {
                        proc.dev.badge.as_str()
                    };

                    let header_w = ui.available_width();
                    ui.allocate_ui_with_layout(
                        Vec2::new(header_w, 26.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            if render_close_button(ui, p) {
                                close_inspector = true;
                            }

                            let left_w = ui.available_width().max(60.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 26.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let (dot_rect, _) =
                                        ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                                    if ui.is_rect_visible(dot_rect) {
                                        ui.painter().circle_filled(
                                            dot_rect.center(),
                                            3.2,
                                            p.category_color(proc.dev.category),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(badge_text)
                                            .size(12.2)
                                            .color(p.text_primary),
                                    );
                                    ui.label(RichText::new("·").size(12.2).color(p.text_muted));

                                    match &proc.origin {
                                        ProcessOrigin::Windows => {
                                            ui.label(
                                                RichText::new("Windows")
                                                    .size(12.2)
                                                    .color(p.text_muted),
                                            );
                                        }
                                        ProcessOrigin::Wsl(distro) => {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!("WSL · {distro}"))
                                                        .size(12.2)
                                                        .color(p.teal),
                                                )
                                                .truncate(),
                                            );
                                        }
                                    }

                                    if is_system_noise(proc) {
                                        ui.label(
                                            RichText::new("· 系统进程")
                                                .size(12.0)
                                                .color(p.text_muted),
                                        );
                                    }
                                },
                            );
                        },
                    );

                    ui.add_space(9.0);

                    // --- Title + Purpose / PID ---
                    let (friendly_title, purpose) = human_purpose_and_title(proc);
                    if let Some(icon_tex) = state.lookup_process_icon(proc) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            paint_process_icon(
                                ui,
                                Some(icon_tex),
                                proc.dev.category,
                                !proc.ports.is_empty(),
                                26.0,
                                p,
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&friendly_title)
                                        .size(17.5)
                                        .strong()
                                        .color(p.text_primary),
                                )
                                .truncate(),
                            );
                        });
                    } else {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&friendly_title)
                                    .size(17.5)
                                    .strong()
                                    .color(p.text_primary),
                            )
                            .truncate(),
                        );
                    }
                    ui.add_space(3.0);
                    let subtitle = format!("{purpose}  ·  {} ({})", proc.name, proc.pid);
                    ui.add(
                        egui::Label::new(
                            RichText::new(subtitle)
                                .size(12.8)
                                .color(p.text_secondary),
                        )
                        .truncate(),
                    );

                    if proc.access_denied {
                        ui.add_space(8.0);
                        egui::Frame::NONE
                            .fill(blend(p.bg_elevated, p.amber, if p.dark_mode { 0.11 } else { 0.08 }))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(
                                            "受保护或提权进程 — 部分 PEB 详细信息受系统限制。",
                                        )
                                        .size(11.0)
                                        .color(p.amber),
                                    )
                                    .wrap(),
                                );
                            });
                    }

                    ui.add_space(12.0);

                    // --- Two Static Telemetry Metric Cards ---
                    let avail = ui.available_width();
                    let gap = 8.0;
                    let card_w = ((avail - gap) * 0.5).max(116.0);

                    let mem_cap = (2048 * MB_BYTES).max(subtree_mem).max(1);
                    let mem_ratio = (proc.memory_bytes as f32 / mem_cap as f32).clamp(0.0, 1.0);
                    let mem_sub = if let Some(priv_b) = proc.private_bytes {
                        format!("私有工作集 {}", format_bytes(priv_b))
                    } else if desc_count > 0 {
                        format!("进程树 {}", format_bytes(subtree_mem))
                    } else {
                        "工作集".to_string()
                    };
                    let mem_bar_color = if proc.memory_bytes >= 1536 * MB_BYTES {
                        p.rose
                    } else if proc.memory_bytes >= 512 * MB_BYTES {
                        p.amber
                    } else {
                        p.accent_sky
                    };

                    let cpu_pct = proc.cpu_percent.max(0.0);
                    let cpu_ratio = (cpu_pct / 100.0).clamp(0.0, 1.0);
                    let cpu_sub = format!("{} 线程", proc.thread_count);
                    let cpu_bar_color = if cpu_pct >= 40.0 {
                        p.rose
                    } else if cpu_pct >= 15.0 {
                        p.amber
                    } else {
                        p.emerald
                    };

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;

                        let ram_card = static_metric_card(
                            ui,
                            "内存",
                            &format_bytes(proc.memory_bytes),
                            p.memory_color(proc.memory_bytes),
                            &mem_sub,
                            mem_ratio,
                            mem_bar_color,
                            p,
                            card_w,
                        );
                        let mut ram_tip = format!(
                            "工作集：{}\n进程树合计：{}",
                            format_bytes(proc.memory_bytes),
                            format_bytes(subtree_mem)
                        );
                        if let Some(priv_b) = proc.private_bytes {
                            ram_tip = format!(
                                "工作集：{}\n私有工作集：{}\n进程树合计：{}",
                                format_bytes(proc.memory_bytes),
                                format_bytes(priv_b),
                                format_bytes(subtree_mem)
                            );
                        }
                        ram_card.on_hover_text(ram_tip);

                        let cpu_card = static_metric_card(
                            ui,
                            "CPU",
                            &format!("{cpu_pct:.1}%"),
                            p.cpu_color(cpu_pct),
                            &cpu_sub,
                            cpu_ratio,
                            cpu_bar_color,
                            p,
                            card_w,
                        );
                        cpu_card.on_hover_text(format!(
                            "CPU 占用：{cpu_pct:.1}%\n线程数：{}",
                            proc.thread_count
                        ));
                    });

                    ui.add_space(12.0);
                    hairline(ui, p.border_subtle);
                    ui.add_space(10.0);

                    // --- Scrollable Editorial Details ---
                    ScrollArea::vertical()
                        .id_salt("radar_inspector_scroll")
                        .animated(false)
                        .scroll_source(static_scroll_source())
                        .auto_shrink([false, false])
                        .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 12.0;

                            // 1. Borderless Key-Value Details
                            let uptime_str = proc
                                .uptime_ms(snapshot.timestamp_ms)
                                .map(format_uptime_ms)
                                .unwrap_or_else(|| "—".into());

                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 5.0;
                                section_heading(ui, "基本信息", p);

                                kv_text_row(ui, "运行时长", &uptime_str, p.text_primary, p);
                                kv_text_row(
                                    ui,
                                    "线程数",
                                    &proc.thread_count.to_string(),
                                    p.text_primary,
                                    p,
                                );
                                if desc_count > 0 {
                                    kv_text_row(
                                        ui,
                                        "进程树",
                                        &format!(
                                            "{} ({desc_count} 个子进程)",
                                            format_bytes(subtree_mem),
                                        ),
                                        p.accent_sky,
                                        p,
                                    );
                                } else if let Some(handles) = proc.handle_count {
                                    kv_text_row(
                                        ui,
                                        "句柄数",
                                        &handles.to_string(),
                                        p.text_secondary,
                                        p,
                                    );
                                }

                                kv_row(ui, "父进程", p, |ui| {
                                    if let Some(parent) = &parent_proc {
                                        let p_title = truncate_ellipsis(
                                            compact_dev_title(
                                                &parent.dev.badge,
                                                parent.display_title(),
                                            ),
                                            16,
                                        );
                                        if clickable_inline_port(
                                            ui,
                                            &format!("{} · {p_title}", parent.pid),
                                            p.accent_sky,
                                            p,
                                        )
                                        .on_hover_text("点击查看父进程详情")
                                        .clicked()
                                        {
                                            jump_to = Some(parent.identity());
                                        }
                                    } else {
                                        ui.label(
                                            RichText::new(proc.ppid.to_string())
                                                .monospace()
                                                .size(12.4)
                                                .color(p.text_muted),
                                        );
                                    }
                                });

                                // Trust / Signer
                                kv_row(ui, "信任签名", p, |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    match &proc.origin {
                                        ProcessOrigin::Wsl(_) => {
                                            paint_quiet_dot(ui, p.teal, 2.8);
                                            ui.label(
                                                RichText::new("WSL / Linux")
                                                    .size(12.2)
                                                    .color(p.teal),
                                            );
                                        }
                                        ProcessOrigin::Windows => {
                                            let trust_col = p.trust_color(proc.trust);
                                            paint_quiet_dot(ui, trust_col, 2.8);
                                            ui.label(
                                                RichText::new(trust_label(proc.trust))
                                                    .size(12.2)
                                                    .color(trust_col),
                                            );
                                            if let Some(signer) = &proc.signer {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(truncate_ellipsis(
                                                            signer, 20,
                                                        ))
                                                        .size(11.4)
                                                        .color(p.text_muted),
                                                    )
                                                    .truncate(),
                                                );
                                            }
                                        }
                                    }
                                });

                                if let Some(user) = &proc.user {
                                    kv_text_row(ui, "用户", user, p.text_secondary, p);
                                }
                            });

                            // 2. Listening Ports
                            if !proc.ports.is_empty() {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    section_heading(
                                        ui,
                                        &format!("监听端口 ({})", proc.ports.len()),
                                        p,
                                    );
                                    for binding in &proc.ports {
                                        let row_w = ui.available_width();
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(row_w, 22.0),
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                let (scope_lbl, scope_col) =
                                                    if binding.is_wildcard() {
                                                        ("局域网", p.amber)
                                                    } else if binding.is_loopback() {
                                                        ("仅本机", p.text_muted)
                                                    } else {
                                                        ("指定地址", p.text_muted)
                                                    };
                                                ui.label(
                                                    RichText::new(scope_lbl)
                                                        .size(11.0)
                                                        .color(scope_col),
                                                );

                                                let left_w = ui.available_width().max(80.0);
                                                ui.allocate_ui_with_layout(
                                                    Vec2::new(left_w, 22.0),
                                                    Layout::left_to_right(Align::Center),
                                                    |ui| {
                                                        ui.spacing_mut().item_spacing.x = 8.0;
                                                        let proto_lbl = match binding.protocol {
                                                            radar_core::Protocol::Tcp => "TCP",
                                                            radar_core::Protocol::Udp => "UDP",
                                                        };
                                                        ui.label(
                                                            RichText::new(proto_lbl)
                                                                .monospace()
                                                                .size(11.5)
                                                                .color(p.protocol_color(
                                                                    binding.protocol,
                                                                )),
                                                        );
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(
                                                                    binding.display_endpoint(),
                                                                )
                                                                .monospace()
                                                                .size(11.6)
                                                                .color(p.text_primary),
                                                            )
                                                            .truncate(),
                                                        );
                                                    },
                                                );
                                            },
                                        );
                                    }
                                });
                            }

                            // 3. Command Line
                            copyable_code_section(
                                ui,
                                ctx,
                                "命令行",
                                proc.cmdline.as_deref(),
                                "命令行不可用",
                                None,
                                actions,
                                p,
                            );

                            // 4. Working Directory
                            let open_origin = proc.origin.clone();
                            copyable_code_section(
                                ui,
                                ctx,
                                "工作目录",
                                proc.cwd.as_deref(),
                                "工作目录不可用",
                                Some(&open_origin),
                                actions,
                                p,
                            );

                            // 5. Executable Path
                            copyable_code_section(
                                ui,
                                ctx,
                                "可执行文件",
                                proc.exe_path.as_deref(),
                                "可执行文件路径不可用",
                                None,
                                actions,
                                p,
                            );

                            // 5.5 Grouped App Members (when multiple child/sibling processes share this app)
                            if let Some((_g_title, _g_sub, group_mem_bytes, ref members)) = group_info {
                                if members.len() > 1 {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 6.0;
                                        let hdr_w = ui.available_width();
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(hdr_w, 20.0),
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "合计 {}",
                                                        format_bytes(group_mem_bytes)
                                                    ))
                                                    .monospace()
                                                    .size(11.5)
                                                    .color(p.accent_sky),
                                                );
                                                let left_w = ui.available_width().max(80.0);
                                                ui.allocate_ui_with_layout(
                                                    Vec2::new(left_w, 20.0),
                                                    Layout::left_to_right(Align::Center),
                                                    |ui| {
                                                        section_heading(
                                                            ui,
                                                            &format!(
                                                                "同组进程 ({})",
                                                                members.len()
                                                            ),
                                                            p,
                                                        );
                                                    },
                                                );
                                            },
                                        );
                                        egui::Frame::NONE
                                            .fill(p.bg_recessed)
                                            .stroke(Stroke::new(1.0_f32, p.border_subtle))
                                            .corner_radius(CornerRadius::same(8))
                                            .inner_margin(Margin::same(4))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.spacing_mut().item_spacing.y = 0.0;
                                                let count = members.len();
                                                for (idx, member) in members.iter().enumerate() {
                                                    if render_child_item(
                                                        ui,
                                                        member,
                                                        idx == 0,
                                                        idx + 1 == count,
                                                        p,
                                                    ) {
                                                        jump_to = Some(member.identity());
                                                    }
                                                    if idx + 1 < count {
                                                        inset_divider(ui, 8.0, p.row_separator);
                                                    }
                                                }
                                            });
                                    });
                                }
                            }

                            // 6. Child Processes
                            if !children.is_empty() {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    section_heading(
                                        ui,
                                        &format!("子进程 ({})", children.len()),
                                        p,
                                    );
                                    egui::Frame::NONE
                                        .fill(p.bg_recessed)
                                        .stroke(Stroke::new(1.0_f32, p.border_subtle))
                                        .corner_radius(CornerRadius::same(7))
                                        .inner_margin(Margin::same(2))
                                        .show(ui, |ui| {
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
                                });
                            }

                            ui.add_space(10.0);
                        });
                },
            );

            // --- Clean Sticky Bottom Action Bar (every action goes through confirmation) ---
            hairline(ui, p.border_subtle);
            ui.add_space(10.0);
            let bar_w = ui.available_width();
            ui.allocate_ui_with_layout(
                Vec2::new(bar_w, 32.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    if ghost_action_button(ui, "停止", ActionTone::Neutral, true, p)
                        .on_hover_text("发送礼貌退出信号（需二次确认）")
                        .clicked()
                    {
                        dispatch_or_confirm_kill(
                            proc,
                            KillMode::Graceful,
                            KillScope::Single,
                            desc_count,
                            state,
                            actions,
                        );
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if desc_count > 0
                            && ghost_action_button(
                                ui,
                                &format!("结束进程树 ({})", desc_count + 1),
                                ActionTone::Danger,
                                true,
                                p,
                            )
                            .on_hover_text("强制结束该进程及其全部子进程（需二次确认）")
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
                        }

                        if ghost_action_button(ui, "强制结束", ActionTone::Danger, true, p)
                            .on_hover_text("立即强制结束该进程（需二次确认）")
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
                        }
                    });
                },
            );
        });

    if close_inspector {
        state.selected = None;
    } else if let Some(target_id) = jump_to {
        state.selected = Some(target_id);
        state.scroll_to_selected = true;
    }
}

fn render_close_button(ui: &mut Ui, p: &RadarPalette) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if resp.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), p.bg_row_hover);
        }
        let col = if resp.hovered() {
            p.text_primary
        } else {
            p.text_muted
        };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "×",
            FontId::new(16.5, FontFamily::Proportional),
            col,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("关闭详情面板 (Esc)")
        .clicked()
}

fn trust_label(trust: TrustStatus) -> &'static str {
    match trust {
        TrustStatus::MicrosoftSigned => "微软签名",
        TrustStatus::VerifiedVendor => "可信厂商",
        TrustStatus::Unsigned => "未签名",
        TrustStatus::Protected => "系统受保护",
        TrustStatus::Unknown => "未知",
    }
}

fn paint_quiet_dot(ui: &mut Ui, color: Color32, radius: f32) {
    let size = (radius * 2.0 + 1.5).ceil();
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().circle_filled(rect.center(), radius, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn static_metric_card(
    ui: &mut Ui,
    label: &str,
    value: &str,
    value_color: Color32,
    sub_label: &str,
    ratio: f32,
    bar_color: Color32,
    p: &RadarPalette,
    width: f32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 64.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(9),
            p.bg_recessed,
            Stroke::new(1.0_f32, p.border_subtle),
            StrokeKind::Inside,
        );

        painter.text(
            Pos2::new(rect.left() + 10.0, rect.top() + 8.0),
            Align2::LEFT_TOP,
            label,
            FontId::new(10.8, FontFamily::Proportional),
            p.text_muted,
        );
        painter.text(
            Pos2::new(rect.right() - 10.0, rect.top() + 8.0),
            Align2::RIGHT_TOP,
            sub_label,
            FontId::new(10.5, FontFamily::Proportional),
            p.text_muted,
        );
        painter.text(
            Pos2::new(rect.left() + 10.0, rect.top() + 26.0),
            Align2::LEFT_TOP,
            value,
            FontId::new(16.5, FontFamily::Monospace),
            value_color,
        );

        let bar_rect = Rect::from_min_max(
            Pos2::new(rect.left() + 10.0, rect.bottom() - 10.0),
            Pos2::new(rect.right() - 10.0, rect.bottom() - 6.0),
        );
        paint_micro_bar(ui, bar_rect, ratio, bar_color, p.track_bg);
    }
    response
}

fn section_heading(ui: &mut Ui, title: &str, p: &RadarPalette) {
    ui.label(
        RichText::new(title)
            .size(11.2)
            .strong()
            .color(p.text_muted),
    );
}

fn kv_row(ui: &mut Ui, key: &str, p: &RadarPalette, add_val: impl FnOnce(&mut Ui)) {
    let row_w = ui.available_width();
    ui.allocate_ui_with_layout(
        Vec2::new(row_w, 22.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.allocate_ui_with_layout(
                Vec2::new(74.0, 22.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(key).size(12.6).color(p.text_muted),
                        )
                        .selectable(false),
                    );
                },
            );
            add_val(ui);
        },
    );
}

fn kv_text_row(ui: &mut Ui, key: &str, value: &str, val_color: Color32, p: &RadarPalette) {
    kv_row(ui, key, p, |ui| {
        ui.add(
            egui::Label::new(
                RichText::new(value)
                    .monospace()
                    .size(12.6)
                    .color(val_color),
            )
            .truncate(),
        );
    });
}

#[allow(clippy::too_many_arguments)]
fn copyable_code_section(
    ui: &mut Ui,
    _ctx: &egui::Context,
    heading: &str,
    value: Option<&str>,
    empty_text: &str,
    open_folder_origin: Option<&ProcessOrigin>,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 24.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                section_heading(ui, heading, p);
                if let Some(text) = value {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if let Some(origin) = open_folder_origin {
                            if inline_ghost_link(ui, "打开", Some(p.accent_sky), p)
                                .on_hover_text("在文件资源管理器中打开")
                                .clicked()
                            {
                                actions.push(ActionRequest::OpenFolder {
                                    path: text.to_string(),
                                    origin: origin.clone(),
                                });
                            }
                        }
                        if inline_ghost_link(ui, "复制", None, p)
                            .on_hover_text("复制到剪贴板")
                            .clicked()
                        {
                            actions.push(ActionRequest::CopyText {
                                text: text.to_string(),
                            });
                        }
                    });
                }
            },
        );

        egui::Frame::NONE
            .fill(p.bg_recessed)
            .stroke(Stroke::new(1.0_f32, p.border_subtle))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(text) = value {
                    ui.add(
                        egui::Label::new(
                            RichText::new(text)
                                .monospace()
                                .size(12.0)
                                .color(p.text_secondary),
                        )
                        .wrap(),
                    );
                } else {
                    ui.label(
                        RichText::new(empty_text)
                            .size(12.0)
                            .italics()
                            .color(p.text_muted),
                    );
                }
            });
    });
}

fn inset_divider(ui: &mut Ui, inset_x: f32, color: Color32) {
    let avail = ui.available_width().max(0.0);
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
    let avail = ui.available_width().max(0.0);
    let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(avail, 34.0), Sense::click());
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
            .layout(Layout::right_to_left(Align::Center)),
    );
    row_ui.spacing_mut().item_spacing.x = 7.0;

    row_ui.label(
        RichText::new(format_bytes(child.memory_bytes))
            .monospace()
            .size(11.8)
            .color(p.text_secondary),
    );
    row_ui.label(
        RichText::new(format!("#{}", child.pid))
            .monospace()
            .size(11.4)
            .color(p.text_muted),
    );

    let left_w = row_ui.available_width().max(40.0);
    row_ui.allocate_ui_with_layout(
        Vec2::new(left_w, 34.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            paint_quiet_dot(ui, p.category_color(child.dev.category), 2.8);

            let badge = if child.dev.badge.is_empty() {
                child.dev.category.display_name()
            } else {
                child.dev.badge.as_str()
            };
            let title = compact_dev_title(badge, child.display_title());
            ui.add(
                egui::Label::new(
                    RichText::new(title)
                        .size(12.5)
                        .strong()
                        .color(p.text_primary),
                )
                .truncate()
                .selectable(false),
            );
        },
    );

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("点击查看进程详情")
        .clicked()
}
