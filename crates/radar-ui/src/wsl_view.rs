//! **WSL & Containers** view: serene OrbStack-inspired Zero-Wake idle state, clean distro
//! headers, and hairline-divided container & Linux user-space process lists with hover actions.

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, Ui, Vec2,
};
use radar_core::{
    filter_containers, filter_processes, format_bytes, ActionRequest, ContainerActionKind,
    ContainerInfo, ContainerState, FilterOptions, OriginFilter, ProcessIdentity, ProcessInfo,
    ProcessTree, SortColumn, SystemSnapshot, WslDistroSnapshot, WslHostStatus,
};

use crate::context_menu::{
    detect_row_secondary_click, menu_anchor_below_button, open_context_menu, ContainerMenuData,
    ContextMenuTarget, GroupMenuData,
};
use crate::processes_view::{group_visible_processes, AppGroup};
use crate::theme::{
    blend, card_action_button, clickable_inline_port, more_actions_button, paint_micro_bar,
    paint_process_icon, paint_selection_rail, paint_status_dot, paint_zero_wake_emblem,
    subtle_button, truncate_ellipsis, ActionTone, RadarPalette,
};
use crate::RadarUiState;

const MB_BYTES: u64 = 1024 * 1024;
const ROW_HEIGHT: f32 = 64.0;
const TABLE_HEADER_HEIGHT: f32 = 30.0;
const ROW_INNER_PAD_X: f32 = 14.0;

struct ContainerListCols {
    name_x: f32,
    name_w: f32,
    group_x: Option<f32>,
    group_w: f32,
    ports_x: Option<f32>,
    ports_w: f32,
    actions_x: f32,
    actions_w: f32,
}

impl ContainerListCols {
    fn compute(inner: Rect) -> Self {
        let gap = 12.0;
        let actions_w = 88.0;
        let actions_x = inner.right() - actions_w;

        let (ports_x, ports_w, right_of_group) = if inner.width() >= 440.0 {
            let pw = if inner.width() >= 540.0 { 168.0 } else { 124.0 };
            let px = actions_x - gap - pw;
            (Some(px), pw, px)
        } else {
            (None, 0.0, actions_x)
        };

        let (group_x, group_w, right_of_name) = if inner.width() >= 600.0 {
            let gw = 140.0;
            let gx = right_of_group - gap - gw;
            (Some(gx), gw, gx)
        } else {
            (None, 0.0, right_of_group)
        };

        let name_x = inner.left();
        let name_w = (right_of_name - gap - name_x).max(60.0);

        Self {
            name_x,
            name_w,
            group_x,
            group_w,
            ports_x,
            ports_w,
            actions_x,
            actions_w,
        }
    }
}

struct WslProcListCols {
    app_x: f32,
    app_w: f32,
    port_x: Option<f32>,
    port_w: f32,
    mem_x: f32,
    mem_w: f32,
    cpu_x: Option<f32>,
    cpu_w: f32,
    actions_x: f32,
    actions_w: f32,
}

impl WslProcListCols {
    fn compute(inner: Rect) -> Self {
        let gap = 12.0;
        let actions_w = 36.0;
        let actions_x = inner.right() - actions_w;

        let (cpu_x, cpu_w, right_of_mem) = if inner.width() >= 480.0 {
            let cw = 66.0;
            let cx = actions_x - gap - cw;
            (Some(cx), cw, cx)
        } else {
            (None, 0.0, actions_x)
        };

        let mem_w = if inner.width() >= 360.0 { 92.0 } else { 76.0 };
        let mem_x = right_of_mem - gap - mem_w;

        let (port_x, port_w, right_of_app) = if inner.width() >= 400.0 {
            let pw = if inner.width() >= 520.0 { 110.0 } else { 84.0 };
            let px = mem_x - gap - pw;
            (Some(px), pw, px)
        } else {
            (None, 0.0, mem_x)
        };

        let app_x = inner.left();
        let app_w = (right_of_app - gap - app_x).max(40.0);

        Self {
            app_x,
            app_w,
            port_x,
            port_w,
            mem_x,
            mem_w,
            cpu_x,
            cpu_w,
            actions_x,
            actions_w,
        }
    }
}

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

/// Count of visible WSL dev processes + containers for the sidebar navigation badge.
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
                "未检测到 WSL2",
                "当前设备未安装或未启用 Windows Subsystem for Linux (WSL2)。启用后可在此管理 Linux 开发服务与 Docker / Podman 容器。",
                p.text_muted,
                None,
                p,
            );
        }
        WslHostStatus::Error { message } => {
            refresh_clicked = render_status_notice_card(
                ui,
                "WSL2 连接异常",
                message,
                p.amber,
                Some("重试连接"),
                p,
            );
        }
        WslHostStatus::Active { running_distros } => {
            if snapshot.wsl_distros.is_empty() {
                let names = if running_distros.is_empty() {
                    "WSL2 虚拟机已启动，正在等待发行版代理上报快照...".to_string()
                } else {
                    format!("正在连接 {}...", running_distros.join(", "))
                };
                refresh_clicked = render_status_notice_card(
                    ui,
                    "正在连接活跃的 WSL2 发行版",
                    &names,
                    p.teal,
                    Some("立即刷新"),
                    p,
                );
            } else {
                ScrollArea::vertical()
                    .id_salt("radar_wsl_scroll")
                    .animated(false)
                    .scroll_source(crate::theme::static_scroll_source())
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::NONE
                            .inner_margin(Margin::symmetric(22, 16))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 22.0;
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

fn render_zero_wake_idle_card(ui: &mut Ui, p: &RadarPalette) -> bool {
    let mut check_clicked = false;
    let avail_h = ui.available_height();
    let top_pad = ((avail_h - 330.0) * 0.42).clamp(32.0, 110.0);

    ui.vertical_centered(|ui| {
        ui.add_space(top_pad);
        egui::Frame::NONE
            .fill(p.bg_elevated)
            .stroke(Stroke::new(1.0_f32, p.border_subtle))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::symmetric(44, 36))
            .show(ui, |ui| {
                ui.set_max_width(510.0);
                ui.vertical_centered(|ui| {
                    let (emblem_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(68.0), Sense::hover());
                    paint_zero_wake_emblem(ui, emblem_rect.center(), 30.0, p);

                    ui.add_space(18.0);
                    ui.label(
                        RichText::new("WSL2 已休眠")
                            .size(19.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(8.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(430.0_f32.min(ui.available_width()).max(0.0), 0.0),
                        Layout::top_down(Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(
                                    "已启用零唤醒模式：当 vmmemWSL 未运行时，不会执行任何 wsl.exe 查询命令，Linux 发行版保持休眠零打扰。",
                                )
                                .size(13.8)
                                .color(p.text_secondary),
                            );
                        },
                    );

                    ui.add_space(20.0);
                    if subtle_button(ui, "检查状态", false, p)
                        .on_hover_text("检查宿主机进程表是否已有活跃的 vmmemWSL 实例")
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
    let top_pad = ((avail_h - 210.0) * 0.38).clamp(32.0, 100.0);

    ui.vertical_centered(|ui| {
        ui.add_space(top_pad);
        egui::Frame::NONE
            .fill(p.bg_elevated)
            .stroke(Stroke::new(1.0_f32, blend(p.border_subtle, accent, 0.35)))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::symmetric(36, 28))
            .show(ui, |ui| {
                ui.set_max_width(490.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(title)
                            .size(17.5)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(8.0);
                    ui.label(RichText::new(body).size(13.5).color(p.text_secondary));
                    if let Some(btn) = action_label {
                        ui.add_space(18.0);
                        if subtle_button(ui, btn, true, p).clicked() {
                            clicked = true;
                        }
                    }
                });
            });
    });
    clicked
}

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

        // Clean borderless Distro Header Strip
        let header_w = ui.available_width();
        let (distro_hdr_rect, _) =
            ui.allocate_exact_size(Vec2::new(header_w, 28.0), Sense::hover());
        let mut distro_hdr_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(distro_hdr_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        distro_hdr_ui.shrink_clip_rect(distro_hdr_rect);
        distro_hdr_ui.spacing_mut().item_spacing.x = 10.0;

        paint_status_dot(&mut distro_hdr_ui, p.emerald, true);
        distro_hdr_ui.label(
            RichText::new(&distro.distro)
                .size(18.5)
                .strong()
                .color(p.text_primary),
        );
        let engines_label = match (distro.docker_available, distro.podman_available) {
            (true, true) => Some("Docker · Podman"),
            (true, false) => Some("Docker"),
            (false, true) => Some("Podman"),
            (false, false) => None,
        };
        if let Some(engines) = engines_label {
            distro_hdr_ui.label(
                RichText::new(engines)
                    .size(12.2)
                    .color(p.text_muted),
            );
        }

        distro_hdr_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if let Some(kernel) = &distro.kernel_version {
                ui.label(
                    RichText::new(truncate_ellipsis(kernel, 34))
                        .monospace()
                        .size(12.0)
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
                        .size(12.2)
                        .color(p.text_secondary),
                );
            }
        });

        ui.add_space(4.0);
        let (summary_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
        let summary_inner = Rect::from_min_max(
            Pos2::new(summary_rect.left() + 18.0, summary_rect.top()),
            summary_rect.max,
        );
        let mut summary_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(summary_inner)
                .layout(Layout::left_to_right(Align::Center)),
        );
        summary_ui.shrink_clip_rect(summary_inner);
        summary_ui.spacing_mut().item_spacing.x = 7.0;
        summary_ui.label(
            RichText::new(format!("{running_containers} 运行中"))
                .size(13.0)
                .color(if running_containers > 0 {
                    p.emerald
                } else {
                    p.text_muted
                }),
        );
        summary_dot(&mut summary_ui, p);
        summary_ui.label(
            RichText::new(format!("{stopped_containers} 已停止"))
                .size(13.0)
                .color(p.text_muted),
        );
        summary_dot(&mut summary_ui, p);
        summary_ui.label(
            RichText::new(format!("{exposed_ports} 暴露端口"))
                .size(13.0)
                .color(p.text_secondary),
        );
        summary_dot(&mut summary_ui, p);
        summary_ui.label(
            RichText::new(format!("{} 个 Linux 进程", procs.len()))
                .size(13.0)
                .color(p.text_secondary),
        );

        ui.add_space(18.0);

        // --- Containers Section ---
        let (c_hdr_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
        let mut c_hdr_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(c_hdr_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        c_hdr_ui.spacing_mut().item_spacing.x = 8.0;
        c_hdr_ui.label(
            RichText::new("容器")
                .size(12.0)
                .strong()
                .color(p.text_muted),
        );
        c_hdr_ui.label(
            RichText::new(format!("{running_containers}/{}", distro.containers.len()))
                .monospace()
                .size(12.0)
                .color(p.text_muted),
        );
        ui.add_space(8.0);

        unified_list_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;

            if containers.is_empty() {
                egui::Frame::NONE
                    .inner_margin(Margin::symmetric(18, 16))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(if state.filter.query.is_empty() {
                                "当前发行版中未检测到 Docker 或 Podman 容器。"
                            } else {
                                "没有符合当前搜索条件的容器。"
                            })
                            .size(13.5)
                            .color(p.text_muted),
                        );
                    });
            } else {
                render_containers_table_header(ui, p);
                full_width_divider(ui, p.row_separator);
                let count = containers.len();
                for (idx, c) in containers.iter().enumerate() {
                    render_container_row(ui, c, idx + 1 == count, state, actions, p);
                    if idx + 1 < count {
                        inset_row_divider(ui, ROW_INNER_PAD_X, p.row_separator);
                    }
                }
            }
        });

        ui.add_space(22.0);

        // --- Linux Services Section (grouped cleanly just like desktop view) ---
        let wsl_groups = group_visible_processes(&procs);
        let (p_hdr_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
        let mut p_hdr_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(p_hdr_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        p_hdr_ui.spacing_mut().item_spacing.x = 8.0;
        p_hdr_ui.label(
            RichText::new("LINUX 服务与应用")
                .size(12.0)
                .strong()
                .color(p.text_muted),
        );
        p_hdr_ui.label(
            RichText::new(wsl_groups.len().to_string())
                .monospace()
                .size(12.0)
                .color(p.text_muted),
        );
        ui.add_space(8.0);

        let mem_scale = wsl_groups
            .iter()
            .map(|g| g.total_memory_bytes)
            .max()
            .unwrap_or(0)
            .max(512 * MB_BYTES) as f32;

        unified_list_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;

            if wsl_groups.is_empty() {
                egui::Frame::NONE
                    .inner_margin(Margin::symmetric(18, 16))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(if state.filter.query.is_empty() {
                                "当前发行版中没有运行中的用户态开发进程。"
                            } else {
                                "没有符合当前搜索条件的 WSL 进程。"
                            })
                            .size(13.5)
                            .color(p.text_muted),
                        );
                    });
            } else {
                render_wsl_procs_table_header(ui, p);
                full_width_divider(ui, p.row_separator);
                let count = wsl_groups.len();
                for (idx, grp) in wsl_groups.iter().enumerate() {
                    render_wsl_group_row(
                        ui,
                        grp,
                        idx + 1 == count,
                        mem_scale,
                        state,
                        actions,
                        p,
                    );
                    if idx + 1 < count {
                        inset_row_divider(ui, ROW_INNER_PAD_X, p.row_separator);
                    }
                }
            }
        });
    });
    let _ = full_tree;
}

fn unified_list_frame(p: &RadarPalette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.bg_elevated)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(1))
}

fn summary_dot(ui: &mut Ui, p: &RadarPalette) {
    ui.label(RichText::new("·").size(11.2).color(p.text_muted));
}

fn full_width_divider(ui: &mut Ui, color: Color32) {
    let avail = ui.available_width().max(0.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, 1.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().line_segment(
            [
                Pos2::new(rect.left(), rect.center().y),
                Pos2::new(rect.right(), rect.center().y),
            ],
            Stroke::new(1.0_f32, color),
        );
    }
}

fn inset_row_divider(ui: &mut Ui, inset_x: f32, color: Color32) {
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

fn row_corner_radius(is_last: bool) -> CornerRadius {
    CornerRadius {
        nw: 0,
        ne: 0,
        sw: if is_last { 9 } else { 0 },
        se: if is_last { 9 } else { 0 },
    }
}

fn paint_table_header_cell(ui: &mut Ui, rect: Rect, label: &str, align: Align, p: &RadarPalette) {
    let mut cell_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(match align {
                Align::Max => Layout::right_to_left(Align::Center),
                Align::Min | Align::Center => Layout::left_to_right(Align::Center),
            }),
    );
    cell_ui.shrink_clip_rect(rect);
    cell_ui.add(
        egui::Label::new(
            RichText::new(label)
                .size(11.5)
                .strong()
                .color(p.text_muted),
        )
        .truncate()
        .selectable(false),
    );
}

fn render_containers_table_header(ui: &mut Ui, p: &RadarPalette) {
    let avail_w = ui.available_width().max(0.0);
    let (header_rect, _) =
        ui.allocate_exact_size(Vec2::new(avail_w, TABLE_HEADER_HEIGHT), Sense::hover());
    if ui.is_rect_visible(header_rect) {
        ui.painter().rect_filled(
            header_rect,
            CornerRadius {
                nw: 9,
                ne: 9,
                sw: 0,
                se: 0,
            },
            p.bg_row_stripe,
        );
    }
    let inner = Rect::from_min_max(
        Pos2::new(header_rect.left() + ROW_INNER_PAD_X, header_rect.top()),
        Pos2::new(header_rect.right() - ROW_INNER_PAD_X, header_rect.bottom()),
    );
    let cols = ContainerListCols::compute(inner);
    let col_rect = |x: f32, w: f32| {
        Rect::from_min_max(
            Pos2::new(x, inner.top()),
            Pos2::new(x + w, inner.bottom()),
        )
    };

    paint_table_header_cell(
        ui,
        col_rect(cols.name_x, cols.name_w),
        "容器 / 镜像",
        Align::LEFT,
        p,
    );
    if let Some(group_x) = cols.group_x {
        paint_table_header_cell(
            ui,
            col_rect(group_x, cols.group_w),
            "分组 / 引擎",
            Align::LEFT,
            p,
        );
    }
    if let Some(ports_x) = cols.ports_x {
        paint_table_header_cell(
            ui,
            col_rect(ports_x, cols.ports_w),
            "端口映射",
            Align::LEFT,
            p,
        );
    }
    paint_table_header_cell(
        ui,
        col_rect(cols.actions_x, cols.actions_w),
        "操作",
        Align::RIGHT,
        p,
    );
}

fn render_wsl_procs_table_header(ui: &mut Ui, p: &RadarPalette) {
    let avail_w = ui.available_width().max(0.0);
    let (header_rect, _) =
        ui.allocate_exact_size(Vec2::new(avail_w, TABLE_HEADER_HEIGHT), Sense::hover());
    if ui.is_rect_visible(header_rect) {
        ui.painter().rect_filled(
            header_rect,
            CornerRadius {
                nw: 9,
                ne: 9,
                sw: 0,
                se: 0,
            },
            p.bg_row_stripe,
        );
    }
    let inner = Rect::from_min_max(
        Pos2::new(header_rect.left() + ROW_INNER_PAD_X, header_rect.top()),
        Pos2::new(header_rect.right() - ROW_INNER_PAD_X, header_rect.bottom()),
    );
    let cols = WslProcListCols::compute(inner);
    let col_rect = |x: f32, w: f32| {
        Rect::from_min_max(
            Pos2::new(x, inner.top()),
            Pos2::new(x + w, inner.bottom()),
        )
    };

    paint_table_header_cell(
        ui,
        col_rect(cols.app_x, cols.app_w),
        "应用 / 服务",
        Align::LEFT,
        p,
    );
    if let Some(port_x) = cols.port_x {
        paint_table_header_cell(
            ui,
            col_rect(port_x, cols.port_w),
            "端口",
            Align::LEFT,
            p,
        );
    }
    paint_table_header_cell(
        ui,
        col_rect(cols.mem_x, cols.mem_w),
        "内存",
        Align::RIGHT,
        p,
    );
    if let Some(cpu_x) = cols.cpu_x {
        paint_table_header_cell(
            ui,
            col_rect(cpu_x, cols.cpu_w),
            "CPU",
            Align::RIGHT,
            p,
        );
    }
}

fn render_container_row(
    ui: &mut Ui,
    c: &ContainerInfo,
    is_last: bool,
    state: &mut RadarUiState,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let state_color = p.container_state_color(c.state);
    let runtime_color = p.container_runtime_color(c.runtime);
    let is_running = c.state.is_running();

    let avail_w = ui.available_width();
    let (row_rect, _row_resp) = ui.allocate_exact_size(Vec2::new(avail_w, ROW_HEIGHT), Sense::click());
    let is_hovered = ui.rect_contains_pointer(row_rect);

    if ui.is_rect_visible(row_rect) && is_hovered {
        ui.painter()
            .rect_filled(row_rect, row_corner_radius(is_last), p.bg_row_hover);
    }

    if let Some(pos) = detect_row_secondary_click(ui, row_rect, state) {
        open_context_menu(
            state,
            ui.ctx(),
            pos,
            ContextMenuTarget::Container(ContainerMenuData::from_container(c)),
        );
    }

    let menu_open_here = state.context_menu.as_ref().is_some_and(|m| {
        matches!(
            &m.target,
            ContextMenuTarget::Container(cm) if cm.container_id == c.id && cm.distro == c.distro
        )
    });

    let inner = Rect::from_min_max(
        Pos2::new(row_rect.left() + ROW_INNER_PAD_X, row_rect.top()),
        Pos2::new(row_rect.right() - ROW_INNER_PAD_X, row_rect.bottom()),
    );
    let cols = ContainerListCols::compute(inner);

    let line1_h = 20.0_f32;
    let line_gap = 3.0_f32;
    let line2_h = 17.0_f32;
    let stack_top = inner.center().y - (line1_h + line_gap + line2_h) * 0.5;
    let line1_top = stack_top;
    let line1_bot = stack_top + line1_h;
    let line2_top = line1_bot + line_gap;
    let line2_bot = line2_top + line2_h;

    // 1. Container Name / Image + Status column
    let dot_rect = Rect::from_min_max(
        Pos2::new(cols.name_x, inner.top()),
        Pos2::new(cols.name_x + 12.0, inner.bottom()),
    );
    let mut dot_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(dot_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    paint_status_dot(&mut dot_ui, state_color, is_running);

    let text_x = cols.name_x + 20.0;
    let text_right = (cols.name_x + cols.name_w).max(text_x + 8.0);

    let name_line1_rect = Rect::from_min_max(
        Pos2::new(text_x, line1_top),
        Pos2::new(text_right, line1_bot),
    );
    let mut c_l1_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(name_line1_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    c_l1_ui.shrink_clip_rect(name_line1_rect);
    c_l1_ui.add(
        egui::Label::new(
            RichText::new(&c.name)
                .size(14.8)
                .strong()
                .color(if is_running {
                    p.text_primary
                } else {
                    p.text_secondary
                }),
        )
        .truncate()
        .selectable(false),
    );

    let name_line2_rect = Rect::from_min_max(
        Pos2::new(text_x, line2_top),
        Pos2::new(text_right, line2_bot),
    );
    let mut c_l2_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(name_line2_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    c_l2_ui.shrink_clip_rect(name_line2_rect);
    c_l2_ui.spacing_mut().item_spacing.x = 6.0;

    let img_g = c_l2_ui.painter().layout_no_wrap(
        c.image.clone(),
        FontId::new(12.2, FontFamily::Monospace),
        p.text_muted,
    );
    let status_color = if is_running {
        p.text_secondary
    } else {
        p.text_muted
    };
    let status_g = c_l2_ui.painter().layout_no_wrap(
        c.status.clone(),
        FontId::new(12.2, FontFamily::Proportional),
        status_color,
    );
    if img_g.size().x + status_g.size().x + 18.0 <= name_line2_rect.width() {
        c_l2_ui.add(
            egui::Label::new(
                RichText::new(&c.image)
                    .monospace()
                    .size(12.2)
                    .color(p.text_muted),
            )
            .selectable(false),
        );
        c_l2_ui.label(RichText::new("·").size(12.0).color(p.text_muted));
        c_l2_ui.add(
            egui::Label::new(RichText::new(&c.status).size(12.2).color(status_color))
                .truncate()
                .selectable(false),
        );
    } else {
        let img_budget = (name_line2_rect.width() * 0.52).max(40.0);
        c_l2_ui.allocate_ui_with_layout(
            Vec2::new(img_budget.min(img_g.size().x + 2.0), line2_h),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(&c.image)
                            .monospace()
                            .size(12.2)
                            .color(p.text_muted),
                    )
                    .truncate()
                    .selectable(false),
                )
                .on_hover_text(&c.image);
            },
        );
        c_l2_ui.label(RichText::new("·").size(12.0).color(p.text_muted));
        c_l2_ui
            .add(
                egui::Label::new(RichText::new(&c.status).size(12.2).color(status_color))
                    .truncate()
                    .selectable(false),
            )
            .on_hover_text(&c.status);
    }

    // 2. Compose Project / Runtime column (clean plain text, zero pill badges)
    if let Some(group_x) = cols.group_x {
        let group_rect = Rect::from_min_max(
            Pos2::new(group_x, inner.top()),
            Pos2::new(group_x + cols.group_w, inner.bottom()),
        );
        let mut group_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(group_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        group_ui.shrink_clip_rect(group_rect);
        group_ui.spacing_mut().item_spacing.x = 5.0;
        let runtime_text = c.runtime.to_string();
        if let Some(proj) = &c.compose_project {
            let rt_g = group_ui.painter().layout_no_wrap(
                runtime_text.clone(),
                FontId::new(12.5, FontFamily::Proportional),
                runtime_color,
            );
            let dot_g = group_ui.painter().layout_no_wrap(
                "·".into(),
                FontId::new(12.5, FontFamily::Proportional),
                p.text_muted,
            );
            let proj_max_w = (group_rect.width() - rt_g.size().x - dot_g.size().x - 10.0).max(48.0);
            let proj_g = group_ui.painter().layout_no_wrap(
                proj.clone(),
                FontId::new(12.5, FontFamily::Proportional),
                p.text_secondary,
            );
            if proj_g.size().x > proj_max_w {
                group_ui.allocate_ui_with_layout(
                    Vec2::new(proj_max_w, ROW_HEIGHT),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(proj)
                                    .size(12.5)
                                    .color(p.text_secondary),
                            )
                            .truncate()
                            .selectable(false),
                        )
                        .on_hover_text(proj);
                    },
                );
            } else {
                group_ui.add(
                    egui::Label::new(
                        RichText::new(proj)
                            .size(12.5)
                            .color(p.text_secondary),
                    )
                    .selectable(false),
                );
            }
            group_ui.label(RichText::new("·").size(12.5).color(p.text_muted));
            group_ui.label(RichText::new(runtime_text).size(12.5).color(runtime_color));
        } else {
            group_ui.label(RichText::new(runtime_text).size(12.5).color(runtime_color));
        }
    }

    // 3. Port Mapping column (clickable_inline_port or muted or "—")
    if let Some(ports_x) = cols.ports_x {
        let ports_rect = Rect::from_min_max(
            Pos2::new(ports_x, inner.top()),
            Pos2::new(ports_x + cols.ports_w, inner.bottom()),
        );
        let mut ports_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(ports_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        ports_ui.shrink_clip_rect(ports_rect);
        ports_ui.spacing_mut().item_spacing.x = 6.0;
        if c.ports.is_empty() {
            ports_ui.label(RichText::new("—").size(12.5).color(p.text_muted));
        } else {
            let first = c
                .ports
                .iter()
                .find(|pm| pm.host_port.is_some())
                .unwrap_or(&c.ports[0]);
            if let Some(hp) = first.host_port {
                let label = format!(":{hp} → {}", first.container_port);
                if clickable_inline_port(
                    &mut ports_ui,
                    &label,
                    if is_running { p.emerald } else { p.text_muted },
                    p,
                )
                .on_hover_text(format!("点击复制 localhost:{hp}"))
                .clicked()
                {
                    actions.push(ActionRequest::CopyText {
                        text: format!("localhost:{hp}"),
                    });
                }
            } else {
                ports_ui.label(
                    RichText::new(format!("{}/{}", first.container_port, first.protocol))
                        .monospace()
                        .size(12.2)
                        .color(p.text_muted),
                );
            }
            if c.ports.len() > 1 {
                let all_ports_tip = c
                    .ports
                    .iter()
                    .map(|pm| match pm.host_port {
                        Some(hp) => format!(":{hp} → {}/{}", pm.container_port, pm.protocol),
                        None => format!("{}/{}", pm.container_port, pm.protocol),
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                ports_ui
                    .label(
                        RichText::new(format!("+{}", c.ports.len() - 1))
                            .monospace()
                            .size(11.5)
                            .color(p.text_muted),
                    )
                    .on_hover_text(all_ports_tip);
            }
        }
    }

    // 4. Actions column (`启动` when stopped + `⋯`)
    let actions_rect = Rect::from_min_max(
        Pos2::new(cols.actions_x, inner.top()),
        Pos2::new(cols.actions_x + cols.actions_w, inner.bottom()),
    );
    let mut actions_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(actions_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    actions_ui.shrink_clip_rect(actions_rect);
    actions_ui.spacing_mut().item_spacing.x = 6.0;

    let more_resp = more_actions_button(&mut actions_ui, is_hovered, menu_open_here, p);
    if more_resp.clicked() {
        open_context_menu(
            state,
            ui.ctx(),
            menu_anchor_below_button(more_resp.rect),
            ContextMenuTarget::Container(ContainerMenuData::from_container(c)),
        );
    }
    if !(is_running
        || matches!(
            c.state,
            ContainerState::Paused | ContainerState::Restarting
        ))
        && card_action_button(&mut actions_ui, "启动", ActionTone::Success, is_hovered, p)
            .on_hover_text(format!("启动 {} ({})", c.name, c.runtime))
            .clicked()
    {
        actions.push(ActionRequest::ContainerAction {
            distro: c.distro.clone(),
            runtime: c.runtime,
            container_id: c.id.clone(),
            action: ContainerActionKind::Start,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn render_wsl_group_row(
    ui: &mut Ui,
    group: &AppGroup<'_>,
    is_last: bool,
    mem_scale: f32,
    state: &mut RadarUiState,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let is_selected = state
        .selected
        .as_ref()
        .is_some_and(|s| group.members.iter().any(|m| s.matches_process(m)));
    let total_members = group.members.len();

    let avail_w = ui.available_width();
    let (row_rect, row_resp) = ui.allocate_exact_size(Vec2::new(avail_w, ROW_HEIGHT), Sense::click());
    let is_hovered = ui.rect_contains_pointer(row_rect);
    let emphasized = is_hovered || is_selected;

    if ui.is_rect_visible(row_rect) {
        let cr = row_corner_radius(is_last);
        if is_selected {
            ui.painter().rect_filled(row_rect, cr, p.bg_row_selected);
            paint_selection_rail(ui, row_rect, p);
        } else if is_hovered {
            ui.painter().rect_filled(row_rect, cr, p.bg_row_hover);
        }
    }

    if let Some(pos) = detect_row_secondary_click(ui, row_rect, state) {
        let menu_data = GroupMenuData::from_group(group, state, false);
        state.selected = Some(group.primary.identity());
        open_context_menu(
            state,
            ui.ctx(),
            pos,
            ContextMenuTarget::AppGroup(menu_data),
        );
    }

    let menu_open_here = state.context_menu.as_ref().is_some_and(|m| {
        matches!(
            &m.target,
            ContextMenuTarget::AppGroup(g) if g.group_key == group.group_key
        )
    });

    let mut action_clicked = false;

    let inner = Rect::from_min_max(
        Pos2::new(row_rect.left() + ROW_INNER_PAD_X, row_rect.top()),
        Pos2::new(row_rect.right() - ROW_INNER_PAD_X, row_rect.bottom()),
    );
    let cols = WslProcListCols::compute(inner);

    let line1_h = 20.0_f32;
    let line_gap = 3.0_f32;
    let line2_h = 17.0_f32;
    let stack_top = inner.center().y - (line1_h + line_gap + line2_h) * 0.5;
    let line1_top = stack_top;
    let line1_bot = stack_top + line1_h;
    let line2_top = line1_bot + line_gap;
    let line2_bot = line2_top + line2_h;

    // 1. App / Service column (Icon + aligned 2 lines)
    let avatar_rect = Rect::from_min_max(
        Pos2::new(cols.app_x, inner.top()),
        Pos2::new(cols.app_x + 28.0, inner.bottom()),
    );
    let mut avatar_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(avatar_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    paint_process_icon(
        &mut avatar_ui,
        None,
        group.primary.dev.category,
        !group.ports.is_empty(),
        28.0,
        p,
    );

    let text_x = cols.app_x + 28.0 + 12.0;
    let text_right = (cols.app_x + cols.app_w).max(text_x + 8.0);

    let app_l1_rect = Rect::from_min_max(
        Pos2::new(text_x, line1_top),
        Pos2::new(text_right, line1_bot),
    );
    let mut app_l1_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(app_l1_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    app_l1_ui.shrink_clip_rect(app_l1_rect);
    app_l1_ui.add(
        egui::Label::new(
            RichText::new(&group.display_title)
                .size(15.0)
                .strong()
                .color(p.text_primary),
        )
        .truncate()
        .selectable(false),
    );

    let app_l2_rect = Rect::from_min_max(
        Pos2::new(text_x, line2_top),
        Pos2::new(text_right, line2_bot),
    );
    let mut app_l2_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(app_l2_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    app_l2_ui.shrink_clip_rect(app_l2_rect);
    app_l2_ui.spacing_mut().item_spacing.x = 6.0;

    let proc_count_text = (total_members > 1).then(|| format!("{total_members} 进程"));
    let cwd_text = group
        .primary
        .dev
        .short_cwd
        .as_deref()
        .map(|s| truncate_ellipsis(s, 32));

    let dot_w = app_l2_ui
        .painter()
        .layout_no_wrap("·".into(), FontId::new(12.0, FontFamily::Proportional), p.text_muted)
        .size()
        .x;
    let count_w = proc_count_text.as_ref().map_or(0.0, |t| {
        app_l2_ui
            .painter()
            .layout_no_wrap(t.clone(), FontId::new(12.2, FontFamily::Proportional), p.text_muted)
            .size()
            .x
            + dot_w
            + 12.0
    });
    let purpose_g = app_l2_ui.painter().layout_no_wrap(
        group.purpose_subtitle.clone(),
        FontId::new(12.8, FontFamily::Proportional),
        p.text_secondary,
    );

    let avail_after_count = (app_l2_rect.width() - count_w).max(60.0);
    if purpose_g.size().x > avail_after_count {
        app_l2_ui.allocate_ui_with_layout(
            Vec2::new(avail_after_count, line2_h),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(&group.purpose_subtitle)
                            .size(12.8)
                            .color(p.text_secondary),
                    )
                    .truncate()
                    .selectable(false),
                );
            },
        );
    } else {
        app_l2_ui.add(
            egui::Label::new(
                RichText::new(&group.purpose_subtitle)
                    .size(12.8)
                    .color(p.text_secondary),
            )
            .selectable(false),
        );
    }

    if let Some(count_label) = &proc_count_text {
        app_l2_ui.label(RichText::new("·").size(12.0).color(p.text_muted));
        app_l2_ui.label(RichText::new(count_label).size(12.2).color(p.text_muted));
    }

    if let Some(cwd) = cwd_text {
        let used_w = purpose_g.size().x.min(avail_after_count) + count_w;
        if app_l2_rect.width() - used_w >= 48.0 {
            app_l2_ui.label(RichText::new("·").size(12.0).color(p.text_muted));
            app_l2_ui.add(
                egui::Label::new(
                    RichText::new(cwd)
                        .monospace()
                        .size(12.0)
                        .color(p.text_muted),
                )
                .truncate()
                .selectable(false),
            );
        }
    }

    // 2. Port column (clickable_inline_port or "—")
    if let Some(port_x) = cols.port_x {
        let port_rect = Rect::from_min_max(
            Pos2::new(port_x, inner.top()),
            Pos2::new(port_x + cols.port_w, inner.bottom()),
        );
        let mut port_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(port_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        port_ui.shrink_clip_rect(port_rect);
        port_ui.spacing_mut().item_spacing.x = 5.0;
        if let Some(first_port) = group.ports.first() {
            if clickable_inline_port(&mut port_ui, &first_port.display_port(), p.emerald, p)
                .on_hover_text(format!("点击复制 localhost:{}", first_port.port))
                .clicked()
            {
                actions.push(ActionRequest::CopyText {
                    text: format!("localhost:{}", first_port.port),
                });
                action_clicked = true;
            }
            let mut unique_ports: Vec<u16> = group.ports.iter().map(|b| b.port).collect();
            unique_ports.sort_unstable();
            unique_ports.dedup();
            if unique_ports.len() > 1 {
                let all_ports = unique_ports
                    .iter()
                    .map(|port| format!(":{port}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                port_ui
                    .label(
                        RichText::new(format!("+{}", unique_ports.len() - 1))
                            .monospace()
                            .size(11.5)
                            .color(p.text_muted),
                    )
                    .on_hover_text(all_ports);
            }
        } else {
            port_ui.label(RichText::new("—").size(12.5).color(p.text_muted));
        }
    }

    // 3. Memory column (right-aligned + bar)
    let mem_rect = Rect::from_min_max(
        Pos2::new(cols.mem_x, inner.top()),
        Pos2::new(cols.mem_x + cols.mem_w, inner.bottom()),
    );
    let mut mem_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(mem_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    mem_ui.shrink_clip_rect(mem_rect);
    render_wsl_metric_bar(
        &mut mem_ui,
        &format_bytes(group.total_memory_bytes),
        p.memory_color(group.total_memory_bytes),
        (group.total_memory_bytes as f32 / mem_scale.max(1.0)).clamp(0.0, 1.0),
        if group.total_memory_bytes >= 1536 * MB_BYTES {
            p.rose
        } else if group.total_memory_bytes >= 512 * MB_BYTES {
            p.amber
        } else {
            p.teal
        },
        cols.mem_w,
        p,
    );

    // 4. CPU column (right-aligned + bar)
    if let Some(cpu_x) = cols.cpu_x {
        let cpu_rect = Rect::from_min_max(
            Pos2::new(cpu_x, inner.top()),
            Pos2::new(cpu_x + cols.cpu_w, inner.bottom()),
        );
        let mut cpu_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(cpu_rect)
                .layout(Layout::right_to_left(Align::Center)),
        );
        cpu_ui.shrink_clip_rect(cpu_rect);
        render_wsl_metric_bar(
            &mut cpu_ui,
            &format!("{:.1}%", group.total_cpu_percent),
            p.cpu_color(group.total_cpu_percent),
            (group.total_cpu_percent / 25.0).clamp(0.0, 1.0),
            if group.total_cpu_percent >= 40.0 {
                p.rose
            } else if group.total_cpu_percent >= 15.0 {
                p.amber
            } else {
                p.accent_sky
            },
            cols.cpu_w,
            p,
        );
    }

    // 5. Actions column (centered `⋯`)
    let actions_rect = Rect::from_min_max(
        Pos2::new(cols.actions_x, inner.top()),
        Pos2::new(cols.actions_x + cols.actions_w, inner.bottom()),
    );
    let mut actions_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(actions_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    actions_ui.shrink_clip_rect(actions_rect);
    actions_ui.add_space(((cols.actions_w - 26.0) * 0.5).max(0.0));
    let more_resp = more_actions_button(&mut actions_ui, emphasized, menu_open_here, p);
    if more_resp.clicked() {
        let menu_data = GroupMenuData::from_group(group, state, false);
        state.selected = Some(group.primary.identity());
        open_context_menu(
            state,
            ui.ctx(),
            menu_anchor_below_button(more_resp.rect),
            ContextMenuTarget::AppGroup(menu_data),
        );
        action_clicked = true;
    }

    if row_resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
        && !action_clicked
    {
        state.selected = Some(group.primary.identity());
    }
}

fn render_wsl_metric_bar(
    ui: &mut Ui,
    value_text: &str,
    value_color: Color32,
    ratio: f32,
    bar_color: Color32,
    width: f32,
    p: &RadarPalette,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let val_galley = painter.layout_no_wrap(
        value_text.to_string(),
        FontId::new(13.0, FontFamily::Monospace),
        value_color,
    );
    let bar_h = 3.5_f32;
    let gap = 4.0_f32;
    let total_h = val_galley.size().y + gap + bar_h;
    let top_y = rect.center().y - total_h * 0.5;
    let right_x = rect.right();

    painter.galley(
        Pos2::new(right_x - val_galley.size().x, top_y),
        val_galley.clone(),
        value_color,
    );
    let bar_w = (rect.width() - 4.0).max(24.0);
    let bar_rect = Rect::from_min_size(
        Pos2::new(right_x - bar_w, top_y + val_galley.size().y + gap),
        Vec2::new(bar_w, bar_h),
    );
    paint_micro_bar(ui, bar_rect, ratio, bar_color, p.track_bg);
}

#[cfg(test)]
mod tests {
    use super::*;
    use radar_core::DemoDataProvider;

    #[test]
    fn wsl_active_and_sleeping_views_render_cleanly_in_dark_and_light() {
        let mut demo = DemoDataProvider::new();
        let active_snap = demo.collect_system_snapshot();
        let mut sleeping_snap = active_snap.clone();
        sleeping_snap.wsl_status = WslHostStatus::Sleeping;
        sleeping_snap.wsl_distros.clear();

        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        state.set_tab(crate::UiTab::WslAndContainers);
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));

        for snap in [&active_snap, &sleeping_snap] {
            for dark in [true, false] {
                state.set_dark_mode(dark);
                let raw = egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                let _ = ctx.run(raw, |ctx| {
                    let _ = state.show_frame(ctx, snap);
                });
            }
        }
    }

    #[test]
    fn wsl_cols_never_overlap_across_widths() {
        for w in [240.0_f32, 282.0, 420.0, 500.0, 640.0, 920.0] {
            let inner = Rect::from_min_size(Pos2::new(20.0, 0.0), Vec2::new(w, 64.0));

            let c_cols = ContainerListCols::compute(inner);
            let mut c_spans = vec![(c_cols.name_x, c_cols.name_x + c_cols.name_w)];
            if let Some(gx) = c_cols.group_x {
                c_spans.push((gx, gx + c_cols.group_w));
            }
            if let Some(px) = c_cols.ports_x {
                c_spans.push((px, px + c_cols.ports_w));
            }
            c_spans.push((c_cols.actions_x, c_cols.actions_x + c_cols.actions_w));
            for pair in c_spans.windows(2) {
                assert!(
                    pair[0].1 <= pair[1].0 + 0.01,
                    "container col overlap at {w}: {:?} vs {:?}",
                    pair[0],
                    pair[1]
                );
            }
            assert!(c_spans[0].0 >= inner.left() - 0.01);
            assert!(c_spans.last().unwrap().1 <= inner.right() + 0.01);

            let p_cols = WslProcListCols::compute(inner);
            let mut p_spans = vec![(p_cols.app_x, p_cols.app_x + p_cols.app_w)];
            if let Some(px) = p_cols.port_x {
                p_spans.push((px, px + p_cols.port_w));
            }
            p_spans.push((p_cols.mem_x, p_cols.mem_x + p_cols.mem_w));
            if let Some(cx) = p_cols.cpu_x {
                p_spans.push((cx, cx + p_cols.cpu_w));
            }
            p_spans.push((p_cols.actions_x, p_cols.actions_x + p_cols.actions_w));
            for pair in p_spans.windows(2) {
                assert!(
                    pair[0].1 <= pair[1].0 + 0.01,
                    "wsl proc col overlap at {w}: {:?} vs {:?}",
                    pair[0],
                    pair[1]
                );
            }
            assert!(p_spans[0].0 >= inner.left() - 0.01);
            assert!(p_spans.last().unwrap().1 <= inner.right() + 0.01);
        }
    }
}
