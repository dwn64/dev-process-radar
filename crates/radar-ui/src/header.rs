//! Native desktop spatial chrome for **Dev Process Radar**:
//!
//! - [`show_header`]: Unified full-width `52px` top command & navigation bar with sidebar toggle,
//!   brand mark, segmented view switcher (`应用` / `端口` / `WSL`), centered search box,
//!   compact layout mode switcher, live/paused pill, refresh button, and theme toggle.
//! - [`show_sidebar`]: Calm collapsible `192px` left filter & host telemetry rail positioned
//!   cleanly below the top command bar.
//! - [`render_footer`]: Quiet `28px` full-width status & keyboard shortcut bar with single-baseline
//!   explicit painting.

use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Pos2, Rect,
    Response, RichText, Sense, Shape, SidePanel, Stroke, StrokeKind, TextEdit, TopBottomPanel, Ui,
    Vec2,
};
use radar_core::{format_bytes, SnapshotStats, SystemSnapshot, WslHostStatus};

use crate::ports_view::{PortChipCounts, PortQuickFilter};
use crate::processes_view::QuickChipCounts;
use crate::theme::{
    blend, hairline, keycap, paint_micro_bar, paint_search_icon, paint_sidebar_toggle_icon,
    paint_status_dot, paint_theme_icon, RadarPalette,
};
use crate::{QuickFilter, RadarUiState, UiTab, ViewMode};

/// Fixed height of the unified full-width top command & navigation bar.
pub const COMMAND_BAR_HEIGHT: f32 = 52.0;

/// Fixed width of the collapsible left filter & telemetry sidebar.
pub const SIDEBAR_WIDTH: f32 = 192.0;

/// Fixed height of the bottom status & keyboard shortcut bar (also used to anchor toasts cleanly above it).
pub const FOOTER_HEIGHT: f32 = 28.0;

/// Deterministic egui `Id` for the command-palette search input (used for focus detection & shortcuts).
pub fn search_input_id() -> Id {
    Id::new("radar_command_search_input")
}

/// Outputs emitted by the top command bar / sidebar during a frame.
#[derive(Debug, Default)]
pub struct HeaderSignals {
    pub refresh_requested: bool,
    pub theme_toggled: bool,
}

/// Counts shown in the top navigation switcher badges.
#[derive(Debug, Clone, Copy, Default)]
pub struct TabCounts {
    pub processes: usize,
    pub ports: usize,
    pub wsl_items: usize,
}

/// Render the calm collapsible `192px` left filter & host telemetry rail starting below the top bar.
#[allow(clippy::too_many_arguments)]
pub fn show_sidebar(
    ctx: &egui::Context,
    state: &mut RadarUiState,
    snapshot: &SystemSnapshot,
    stats: &SnapshotStats,
    _tab_counts: TabCounts,
    proc_counts: QuickChipCounts,
    port_counts: PortChipCounts,
    p: &RadarPalette,
) -> HeaderSignals {
    let signals = HeaderSignals::default();

    SidePanel::left("radar_sidebar")
        .resizable(false)
        .exact_width(SIDEBAR_WIDTH)
        .show_separator_line(false)
        .frame(
            egui::Frame::NONE
                .fill(p.bg_sidebar)
                .inner_margin(Margin::ZERO),
        )
        .show(ctx, |ui| {
            let panel_rect = ui.max_rect();
            ui.spacing_mut().item_spacing.y = 0.0;

            let bottom_block_h = 148.0;
            let middle_h = (ui.available_height() - bottom_block_h).max(120.0);

            // --- 1. Contextual Filter Area ---
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), middle_h),
                Layout::top_down(Align::LEFT),
                |ui| {
                    egui::Frame::NONE
                        .inner_margin(Margin {
                            left: 10,
                            right: 10,
                            top: 12,
                            bottom: 8,
                        })
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;

                            match state.active_tab {
                                UiTab::Processes => {
                                    sidebar_section_label(ui, "筛选条件", p);
                                    ui.add_space(4.0);
                                    let counts = proc_counts;
                                    sidebar_filter_item(
                                        ui,
                                        "全部应用",
                                        counts.all,
                                        state.quick_filter == QuickFilter::All,
                                        p.accent_sky,
                                        "显示所有已过滤的开发应用与工具",
                                        p,
                                        || state.quick_filter = QuickFilter::All,
                                    );
                                    sidebar_filter_item(
                                        ui,
                                        "监听端口",
                                        counts.listening,
                                        state.quick_filter == QuickFilter::Listening,
                                        p.accent_sky,
                                        "只显示正在监听网络端口的服务",
                                        p,
                                        || state.quick_filter = QuickFilter::Listening,
                                    );
                                    sidebar_filter_item(
                                        ui,
                                        "高内存 (≥256M)",
                                        counts.high_mem,
                                        state.quick_filter == QuickFilter::HighMem,
                                        p.accent_sky,
                                        "只显示内存占用大于等于 256 MB 的应用",
                                        p,
                                        || state.quick_filter = QuickFilter::HighMem,
                                    );
                                    sidebar_filter_item(
                                        ui,
                                        "仅 Windows",
                                        counts.windows,
                                        state.quick_filter == QuickFilter::Windows,
                                        p.accent_sky,
                                        "只显示 Windows 宿主机进程",
                                        p,
                                        || state.quick_filter = QuickFilter::Windows,
                                    );
                                    sidebar_filter_item(
                                        ui,
                                        "仅 WSL2",
                                        counts.wsl,
                                        state.quick_filter == QuickFilter::Wsl,
                                        p.accent_sky,
                                        "只显示 WSL2 Linux 子系统进程",
                                        p,
                                        || state.quick_filter = QuickFilter::Wsl,
                                    );
                                }
                                UiTab::Ports => {
                                    sidebar_section_label(ui, "端口筛选", p);
                                    ui.add_space(4.0);
                                    let counts = port_counts;
                                    sidebar_filter_item(
                                        ui,
                                        "全部端口",
                                        counts.all,
                                        state.port_quick_filter == PortQuickFilter::All,
                                        p.emerald,
                                        "显示所有监听中的端口",
                                        p,
                                        || state.port_quick_filter = PortQuickFilter::All,
                                    );
                                    sidebar_filter_item(
                                        ui,
                                        "仅 TCP",
                                        counts.tcp,
                                        state.port_quick_filter == PortQuickFilter::Tcp,
                                        p.emerald,
                                        "仅显示 TCP 监听端点",
                                        p,
                                        || state.port_quick_filter = PortQuickFilter::Tcp,
                                    );
                                    sidebar_filter_item(
                                        ui,
                                        "仅 UDP",
                                        counts.udp,
                                        state.port_quick_filter == PortQuickFilter::Udp,
                                        p.emerald,
                                        "仅显示 UDP 监听端点",
                                        p,
                                        || state.port_quick_filter = PortQuickFilter::Udp,
                                    );
                                    sidebar_filter_item(
                                        ui,
                                        "仅 Windows",
                                        counts.windows,
                                        state.port_quick_filter == PortQuickFilter::Windows,
                                        p.emerald,
                                        "只显示 Windows 宿主机监听的端口",
                                        p,
                                        || state.port_quick_filter = PortQuickFilter::Windows,
                                    );
                                    sidebar_filter_item(
                                        ui,
                                        "仅 WSL2",
                                        counts.wsl,
                                        state.port_quick_filter == PortQuickFilter::Wsl,
                                        p.emerald,
                                        "只显示 WSL2 内部监听的端口",
                                        p,
                                        || state.port_quick_filter = PortQuickFilter::Wsl,
                                    );
                                }
                                UiTab::WslAndContainers => {
                                    sidebar_section_label(ui, "WSL2 状态", p);
                                    ui.add_space(4.0);
                                    render_sidebar_wsl_status(ui, &snapshot.wsl_status, p);
                                }
                            }
                        });
                },
            );

            // --- 2. Bottom-Pinned Host Telemetry + Show System Process Switch ---
            hairline(ui, p.border_subtle);
            egui::Frame::NONE
                .inner_margin(Margin::symmetric(16, 10))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;

                    sidebar_section_label_flush(ui, "系统资源", p);

                    let cpu_pct = snapshot.total_cpu_percent.clamp(0.0, 100.0);
                    let cpu_tone = if cpu_pct >= 75.0 {
                        p.rose
                    } else if cpu_pct >= 45.0 {
                        p.amber
                    } else {
                        p.accent_sky
                    };
                    sidebar_meter_row(
                        ui,
                        "CPU",
                        &format!("{cpu_pct:.0}%"),
                        cpu_pct / 100.0,
                        cpu_tone,
                        p,
                    )
                    .on_hover_text(format!(
                        "宿主机 CPU: {cpu_pct:.1}% ({} 逻辑核心)",
                        snapshot.cpu_count.max(1)
                    ));

                    let ram_ratio = if snapshot.total_memory_bytes > 0 {
                        (snapshot.used_memory_bytes as f32 / snapshot.total_memory_bytes as f32)
                            .clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let ram_tone = if ram_ratio >= 0.85 {
                        p.rose
                    } else if ram_ratio >= 0.68 {
                        p.amber
                    } else {
                        p.teal
                    };
                    let ram_val = if snapshot.total_memory_bytes > 0 {
                        format_ram_compact(snapshot.used_memory_bytes, snapshot.total_memory_bytes)
                    } else {
                        "—".into()
                    };
                    sidebar_meter_row(ui, "内存", &ram_val, ram_ratio, ram_tone, p).on_hover_text(
                        format!(
                            "宿主机内存: {} / {} ({:.0}%)\n开发进程合计: {}",
                            format_bytes(snapshot.used_memory_bytes),
                            format_bytes(snapshot.total_memory_bytes),
                            ram_ratio * 100.0,
                            format_bytes(stats.dev_memory_bytes),
                        ),
                    );

                    if render_sidebar_show_system_row(
                        ui,
                        state.filter.show_system,
                        stats.hidden_system_processes,
                        p,
                    )
                    .clicked()
                    {
                        state.filter.show_system = !state.filter.show_system;
                    }
                });

            // Crisp 1px right border separating sidebar from central panel
            ui.painter().line_segment(
                [
                    Pos2::new(panel_rect.right() - 0.5, panel_rect.top()),
                    Pos2::new(panel_rect.right() - 0.5, panel_rect.bottom()),
                ],
                Stroke::new(1.0_f32, p.border_subtle),
            );
        });

    signals
}

/// Render the unified full-width `52px` native desktop top toolbar.
pub fn show_header(
    ctx: &egui::Context,
    state: &mut RadarUiState,
    snapshot: &SystemSnapshot,
    _stats: &SnapshotStats,
    tab_counts: TabCounts,
    p: &RadarPalette,
) -> HeaderSignals {
    let mut signals = HeaderSignals::default();

    TopBottomPanel::top("radar_command_header")
        .exact_height(COMMAND_BAR_HEIGHT)
        .show_separator_line(false)
        .frame(
            egui::Frame::NONE
                .fill(p.bg_header)
                .inner_margin(Margin::ZERO),
        )
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;

            egui::Frame::NONE
                .inner_margin(Margin::symmetric(14, 0))
                .show(ui, |ui| {
                    let row_h = COMMAND_BAR_HEIGHT - 1.0;
                    let (row_rect, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::hover());

                    // 1. Left cluster: sidebar toggle, hairline, primary tabs (+ DEMO badge if demo mode)
                    let mut left_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(row_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    left_ui.spacing_mut().item_spacing.x = 8.0;

                    render_sidebar_toggle_button(&mut left_ui, state, p);

                    let (sep_rect, _) =
                        left_ui.allocate_exact_size(Vec2::new(1.0, 18.0), Sense::hover());
                    if left_ui.is_rect_visible(sep_rect) {
                        left_ui.painter().line_segment(
                            [
                                Pos2::new(sep_rect.center().x, sep_rect.top()),
                                Pos2::new(sep_rect.center().x, sep_rect.bottom()),
                            ],
                            Stroke::new(1.0_f32, p.border_subtle),
                        );
                    }

                    render_top_nav_tabs(&mut left_ui, state, snapshot, tab_counts, p);
                    if snapshot.is_demo {
                        let (bg, _, fg) = p.pill_colors(p.accent_indigo);
                        let font = FontId::new(9.5, FontFamily::Monospace);
                        let g = left_ui.painter().layout_no_wrap("DEMO".into(), font, fg);
                        let (r, _) = left_ui.allocate_exact_size(
                            Vec2::new((g.size().x + 8.0).ceil(), 17.0),
                            Sense::hover(),
                        );
                        if left_ui.is_rect_visible(r) {
                            left_ui.painter().rect_filled(r, CornerRadius::same(4), bg);
                            left_ui.painter().galley(r.center() - g.size() * 0.5, g, fg);
                        }
                    }
                    let left_end = left_ui.min_rect().right();

                    // 2. Right cluster: theme toggle, refresh, Live/Paused, layout mode switcher
                    let mut right_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(row_rect)
                            .layout(Layout::right_to_left(Align::Center)),
                    );
                    right_ui.spacing_mut().item_spacing.x = 8.0;

                    if render_theme_toggle_button(&mut right_ui, state.dark_mode, p).clicked() {
                        state.dark_mode = !state.dark_mode;
                        signals.theme_toggled = true;
                    }

                    if render_refresh_icon_button(&mut right_ui, p).clicked() {
                        signals.refresh_requested = true;
                    }

                    if render_live_pause_toggle(&mut right_ui, state.paused, p).clicked() {
                        state.paused = !state.paused;
                    }

                    match state.active_tab {
                        UiTab::Processes => {
                            render_view_mode_toggle(&mut right_ui, &mut state.view_mode, true, p);
                        }
                        UiTab::Ports => {
                            render_view_mode_toggle(&mut right_ui, &mut state.view_mode, false, p);
                        }
                        UiTab::WslAndContainers => {}
                    }
                    let right_start = right_ui.min_rect().left();

                    // 3. Middle search box spanning remaining width smoothly
                    let mid_gap = 10.0_f32;
                    let search_left = left_end + mid_gap;
                    let search_right = (right_start - mid_gap).max(search_left + 120.0);
                    let search_rect = Rect::from_min_max(
                        Pos2::new(search_left, row_rect.top()),
                        Pos2::new(search_right, row_rect.bottom()),
                    );
                    let mut mid_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(search_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    let search_w = mid_ui.available_width().max(120.0);
                    render_search_box(&mut mid_ui, state, search_w, p);
                });

            hairline(ui, p.border_subtle);
        });

    signals
}

/// Render the quiet `28px` full-width bottom status & keyboard shortcut bar.
pub fn render_footer(
    ctx: &egui::Context,
    state: &RadarUiState,
    snapshot: &SystemSnapshot,
    stats: &SnapshotStats,
    tab_counts: TabCounts,
    p: &RadarPalette,
) {
    TopBottomPanel::bottom("radar_footer")
        .exact_height(FOOTER_HEIGHT)
        .show_separator_line(false)
        .frame(
            egui::Frame::NONE
                .fill(p.bg_sidebar)
                .inner_margin(Margin::ZERO),
        )
        .show(ctx, |ui| {
            let (bar_rect, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), FOOTER_HEIGHT),
                Sense::hover(),
            );
            if !ui.is_rect_visible(bar_rect) {
                return;
            }
            let painter = ui.painter();

            // Exact 1px top hairline inside bar_rect.top()
            painter.line_segment(
                [
                    Pos2::new(bar_rect.left(), bar_rect.top() + 0.5),
                    Pos2::new(bar_rect.right(), bar_rect.top() + 0.5),
                ],
                Stroke::new(1.0_f32, p.border_subtle),
            );

            let inner = Rect::from_min_max(
                Pos2::new(bar_rect.left() + 16.0, bar_rect.top() + 1.0),
                Pos2::new(bar_rect.right() - 16.0, bar_rect.bottom()),
            );
            let cy = inner.center().y.round();

            // --- Left side (explicit single-baseline layout against cy) ---
            let mut cursor_x = inner.left();

            let (dot_color, halo) = if state.paused {
                (p.amber, false)
            } else {
                (p.emerald, true)
            };
            let dot_center = Pos2::new(cursor_x + 4.0, cy);
            if halo {
                painter.circle_filled(dot_center, 4.4, dot_color.linear_multiply(0.24));
            }
            painter.circle_filled(dot_center, 2.6, dot_color);
            cursor_x += 14.0;

            let prop_font = FontId::new(12.0, FontFamily::Proportional);
            if state.paused {
                let paused_g = painter.layout_no_wrap("已暂停".to_string(), prop_font.clone(), p.amber);
                let pw = paused_g.size().x;
                painter.galley(
                    Pos2::new(cursor_x, cy - paused_g.size().y * 0.5),
                    paused_g,
                    p.amber,
                );
                cursor_x += pw + 6.0;

                let sep_g = painter.layout_no_wrap("·".to_string(), prop_font.clone(), p.text_muted);
                let sw = sep_g.size().x;
                painter.galley(
                    Pos2::new(cursor_x, cy - sep_g.size().y * 0.5),
                    sep_g,
                    p.text_muted,
                );
                cursor_x += sw + 6.0;
            }

            let summary = footer_summary_text(state, snapshot, stats, tab_counts);
            let sum_g = painter.layout_no_wrap(summary, prop_font.clone(), p.text_muted);
            let sum_w = sum_g.size().x;
            painter.galley(
                Pos2::new(cursor_x, cy - sum_g.size().y * 0.5),
                sum_g,
                p.text_muted,
            );
            cursor_x += sum_w;

            if !state.sidebar_open {
                let cpu_pct = snapshot.total_cpu_percent.clamp(0.0, 100.0);
                let ram_val = if snapshot.total_memory_bytes > 0 {
                    format_ram_compact(snapshot.used_memory_bytes, snapshot.total_memory_bytes)
                } else {
                    "—".into()
                };
                let host_text = format!(" · CPU {cpu_pct:.0}% · 内存 {ram_val}");
                let host_g = painter.layout_no_wrap(host_text, prop_font.clone(), p.text_secondary);
                let hw = host_g.size().x;
                if cursor_x + hw <= inner.right() {
                    painter.galley(
                        Pos2::new(cursor_x, cy - host_g.size().y * 0.5),
                        host_g,
                        p.text_secondary,
                    );
                    cursor_x += hw;
                }
            }

            if !state.hotkey_label.is_empty() {
                let sep_g = painter.layout_no_wrap(" · ".to_string(), prop_font, p.text_muted);
                let hk_g = painter.layout_no_wrap(
                    state.hotkey_label.clone(),
                    FontId::new(11.5, FontFamily::Monospace),
                    p.text_muted,
                );
                let need_w = sep_g.size().x + hk_g.size().x;
                if cursor_x + need_w <= inner.right() {
                    let sw = sep_g.size().x;
                    painter.galley(
                        Pos2::new(cursor_x, cy - sep_g.size().y * 0.5),
                        sep_g,
                        p.text_muted,
                    );
                    cursor_x += sw;
                    let hw = hk_g.size().x;
                    painter.galley(
                        Pos2::new(cursor_x, cy - hk_g.size().y * 0.5),
                        hk_g,
                        p.text_muted,
                    );
                    cursor_x += hw;
                }
            }

            // --- Right side (right-to-left explicit keycap + label painting against cy) ---
            const HINTS: [(&str, &str); 5] = [
                ("Esc", "隐藏"),
                ("Ctrl+B", "侧栏"),
                ("/", "搜索"),
                ("1-3", "视图"),
                ("↑↓", "选择"),
            ];

            let lbl_font = FontId::new(11.5, FontFamily::Proportional);
            let key_fill = if p.dark_mode {
                p.surface_raised
            } else {
                p.bg_canvas
            };
            let key_border = if p.dark_mode {
                p.border_subtle
            } else {
                p.border
            };

            let mut right_x = inner.right();
            for (key, label) in HINTS {
                if right_x <= cursor_x + 20.0 {
                    break;
                }
                let key_font = if key.is_ascii() {
                    FontId::new(10.5, FontFamily::Monospace)
                } else {
                    FontId::new(11.5, FontFamily::Proportional)
                };
                let key_g =
                    painter.layout_no_wrap(key.to_string(), key_font, p.text_secondary);
                let lbl_g =
                    painter.layout_no_wrap(label.to_string(), lbl_font.clone(), p.text_muted);

                let kw = (key_g.size().x + 10.0).ceil();
                let gap = 5.0_f32;
                let pair_w = kw + gap + lbl_g.size().x;
                let pair_left = right_x - pair_w;

                if pair_left < cursor_x + 16.0 {
                    break;
                }

                let key_rect =
                    Rect::from_min_size(Pos2::new(pair_left, cy - 8.5), Vec2::new(kw, 17.0));
                painter.rect(
                    key_rect,
                    CornerRadius::same(4),
                    key_fill,
                    Stroke::new(1.0_f32, key_border),
                    StrokeKind::Inside,
                );
                painter.galley(
                    Pos2::new(
                        key_rect.center().x - key_g.size().x * 0.5,
                        cy - key_g.size().y * 0.5,
                    ),
                    key_g,
                    p.text_secondary,
                );
                painter.galley(
                    Pos2::new(pair_left + kw + gap, cy - lbl_g.size().y * 0.5),
                    lbl_g,
                    p.text_muted,
                );

                right_x = pair_left - 12.0;
            }
        });
}

fn render_sidebar_toggle_button(ui: &mut Ui, state: &mut RadarUiState, p: &RadarPalette) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let pressed = resp.is_pointer_button_down_on();
        if pressed {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), p.bg_chip_active);
        } else if hovered {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), p.bg_row_hover);
        }
        let col = if hovered {
            p.text_primary
        } else if state.sidebar_open {
            p.text_secondary
        } else {
            p.text_muted
        };
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(16.0));
        paint_sidebar_toggle_icon(ui, icon_rect, state.sidebar_open, col);
    }

    if resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if state.sidebar_open {
            "收起筛选栏 (Ctrl+B)"
        } else {
            "展开筛选栏 (Ctrl+B)"
        })
        .clicked()
    {
        state.sidebar_open = !state.sidebar_open;
    }
}

fn render_top_nav_tabs(
    ui: &mut Ui,
    state: &mut RadarUiState,
    snapshot: &SystemSnapshot,
    tab_counts: TabCounts,
    p: &RadarPalette,
) {
    let label_font = FontId::new(13.0, FontFamily::Proportional);
    let badge_font = FontId::new(11.5, FontFamily::Monospace);

    let (wsl_badge, wsl_accent) = match &snapshot.wsl_status {
        WslHostStatus::Sleeping => ("休眠".to_string(), p.text_muted),
        WslHostStatus::Unavailable => ("不可用".to_string(), p.text_muted),
        WslHostStatus::Error { .. } => ("异常".to_string(), p.amber),
        WslHostStatus::Active { .. } => (tab_counts.wsl_items.to_string(), p.teal),
    };

    let proc_sel = state.active_tab == UiTab::Processes;
    let port_sel = state.active_tab == UiTab::Ports;
    let wsl_sel = state.active_tab == UiTab::WslAndContainers;

    let label_col = |sel: bool| {
        if sel {
            p.text_primary
        } else {
            p.text_secondary
        }
    };
    let count_col = |sel: bool| if sel { p.text_secondary } else { p.text_muted };

    let proc_lbl_fg = label_col(proc_sel);
    let proc_cnt_fg = count_col(proc_sel);
    let port_lbl_fg = label_col(port_sel);
    let port_cnt_fg = count_col(port_sel);
    let wsl_lbl_fg = label_col(wsl_sel);

    let proc_lg = ui
        .painter()
        .layout_no_wrap("应用".into(), label_font.clone(), proc_lbl_fg);
    let proc_bg = ui.painter().layout_no_wrap(
        tab_counts.processes.to_string(),
        badge_font.clone(),
        proc_cnt_fg,
    );

    let port_lg = ui
        .painter()
        .layout_no_wrap("端口".into(), label_font.clone(), port_lbl_fg);
    let port_bg = ui.painter().layout_no_wrap(
        tab_counts.ports.to_string(),
        badge_font.clone(),
        port_cnt_fg,
    );

    let wsl_lg = ui
        .painter()
        .layout_no_wrap("WSL".into(), label_font, wsl_lbl_fg);
    let wsl_bg = ui
        .painter()
        .layout_no_wrap(wsl_badge, badge_font, wsl_accent);

    let gap_lbl_badge = 5.0_f32;
    let seg_pad_x = 8.0_f32;
    let seg_w = |lg: &egui::Galley, bg: &egui::Galley| -> f32 {
        (lg.size().x + gap_lbl_badge + bg.size().x + seg_pad_x * 2.0).ceil()
    };

    let proc_w = seg_w(&proc_lg, &proc_bg);
    let port_w = seg_w(&port_lg, &port_bg);
    let wsl_w = seg_w(&wsl_lg, &wsl_bg);

    let pad = 3.0_f32;
    let gap = 2.0_f32;
    let total_w = (pad * 2.0 + proc_w + port_w + wsl_w + gap * 2.0).ceil();
    let total_h = 32.0_f32;
    let seg_h = total_h - pad * 2.0;

    let (outer_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, total_h), Sense::hover());

    let proc_rect = Rect::from_min_size(
        Pos2::new(outer_rect.left() + pad, outer_rect.top() + pad),
        Vec2::new(proc_w, seg_h),
    );
    let port_rect = Rect::from_min_size(
        Pos2::new(proc_rect.right() + gap, outer_rect.top() + pad),
        Vec2::new(port_w, seg_h),
    );
    let wsl_rect = Rect::from_min_size(
        Pos2::new(port_rect.right() + gap, outer_rect.top() + pad),
        Vec2::new(wsl_w, seg_h),
    );

    let proc_resp = ui
        .interact(proc_rect, ui.id().with("radar_top_tab_procs"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("运行中的应用与服务 (快捷键 1)");
    let port_resp = ui
        .interact(port_rect, ui.id().with("radar_top_tab_ports"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("监听中的 TCP/UDP 端口 (快捷键 2)");
    let wsl_resp = ui
        .interact(wsl_rect, ui.id().with("radar_top_tab_wsl"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("WSL2 与 Docker/Podman 容器 (快捷键 3)");

    if proc_resp.clicked() {
        state.active_tab = UiTab::Processes;
    }
    if port_resp.clicked() {
        state.active_tab = UiTab::Ports;
    }
    if wsl_resp.clicked() {
        state.active_tab = UiTab::WslAndContainers;
    }

    if ui.is_rect_visible(outer_rect) {
        let painter = ui.painter();
        painter.rect_filled(outer_rect, CornerRadius::same(8), p.bg_recessed);

        let active_fill = if p.dark_mode {
            p.surface_raised
        } else {
            p.bg_canvas
        };
        let active_stroke = if p.dark_mode {
            Stroke::NONE
        } else {
            Stroke::new(1.0_f32, p.border_subtle)
        };

        let paint_tab = |rect: Rect,
                         selected: bool,
                         hovered: bool,
                         lg: std::sync::Arc<egui::Galley>,
                         lfg: Color32,
                         bg: std::sync::Arc<egui::Galley>,
                         bfg: Color32| {
            if selected {
                painter.rect(
                    rect,
                    CornerRadius::same(6),
                    active_fill,
                    active_stroke,
                    StrokeKind::Inside,
                );
            } else if hovered {
                painter.rect_filled(rect, CornerRadius::same(6), p.bg_row_hover);
            }
            let content_w = lg.size().x + gap_lbl_badge + bg.size().x;
            let start_x = rect.center().x - content_w * 0.5;
            let lw = lg.size().x;
            painter.galley(
                Pos2::new(start_x, rect.center().y - lg.size().y * 0.5),
                lg,
                if hovered && !selected {
                    p.text_primary
                } else {
                    lfg
                },
            );
            painter.galley(
                Pos2::new(start_x + lw + gap_lbl_badge, rect.center().y - bg.size().y * 0.5),
                bg,
                bfg,
            );
        };

        paint_tab(
            proc_rect,
            proc_sel,
            proc_resp.hovered(),
            proc_lg,
            proc_lbl_fg,
            proc_bg,
            proc_cnt_fg,
        );
        paint_tab(
            port_rect,
            port_sel,
            port_resp.hovered(),
            port_lg,
            port_lbl_fg,
            port_bg,
            port_cnt_fg,
        );
        paint_tab(
            wsl_rect,
            wsl_sel,
            wsl_resp.hovered(),
            wsl_lg,
            wsl_lbl_fg,
            wsl_bg,
            wsl_accent,
        );
    }
}

fn sidebar_section_label(ui: &mut Ui, title: &str, p: &RadarPalette) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 16.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().text(
            Pos2::new(rect.left() + 6.0, rect.center().y),
            Align2::LEFT_CENTER,
            title,
            FontId::new(11.0, FontFamily::Proportional),
            p.text_muted,
        );
    }
}

fn sidebar_section_label_flush(ui: &mut Ui, title: &str, p: &RadarPalette) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 16.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().text(
            Pos2::new(rect.left(), rect.center().y),
            Align2::LEFT_CENTER,
            title,
            FontId::new(11.0, FontFamily::Proportional),
            p.text_muted,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn sidebar_filter_item(
    ui: &mut Ui,
    label: &str,
    count: usize,
    active: bool,
    accent: Color32,
    tooltip: &str,
    p: &RadarPalette,
    on_click: impl FnOnce(),
) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 33.0), Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let painter = ui.painter();

        if active {
            painter.rect_filled(rect, CornerRadius::same(7), p.surface_raised);
            let pip = Rect::from_min_max(
                Pos2::new(rect.left() + 2.0, rect.top() + 8.0),
                Pos2::new(rect.left() + 4.5, rect.bottom() - 8.0),
            );
            painter.rect_filled(pip, CornerRadius::same(2), accent);
        } else if hovered {
            painter.rect_filled(rect, CornerRadius::same(7), p.bg_row_hover);
        }

        let text_col = if active || hovered {
            p.text_primary
        } else {
            p.text_secondary
        };
        let label_g = painter.layout_no_wrap(
            label.to_string(),
            FontId::new(13.0, FontFamily::Proportional),
            text_col,
        );
        painter.galley(
            Pos2::new(rect.left() + 9.0, rect.center().y - label_g.size().y * 0.5),
            label_g,
            text_col,
        );

        let count_col = if active { p.text_secondary } else { p.text_muted };
        let count_g = painter.layout_no_wrap(
            count.to_string(),
            FontId::new(11.8, FontFamily::Monospace),
            count_col,
        );
        painter.galley(
            Pos2::new(
                rect.right() - 10.0 - count_g.size().x,
                rect.center().y - count_g.size().y * 0.5,
            ),
            count_g,
            count_col,
        );
    }

    if resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
        .clicked()
    {
        on_click();
    }
}

fn render_sidebar_wsl_status(ui: &mut Ui, status: &WslHostStatus, p: &RadarPalette) {
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            match status {
                WslHostStatus::Active { running_distros } => {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        paint_status_dot(ui, p.emerald, true);
                        ui.label(
                            RichText::new("虚拟机运行中")
                                .size(12.0)
                                .strong()
                                .color(p.text_primary),
                        );
                    });
                    for d in running_distros {
                        ui.label(
                            RichText::new(format!("  {d}"))
                                .monospace()
                                .size(11.0)
                                .color(p.text_secondary),
                        );
                    }
                }
                WslHostStatus::Sleeping => {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        paint_status_dot(ui, p.text_muted, false);
                        ui.label(
                            RichText::new("零唤醒休眠中")
                                .size(12.0)
                                .color(p.text_secondary),
                        );
                    });
                    ui.label(
                        RichText::new("0 次 wsl.exe 调用")
                            .size(10.8)
                            .color(p.text_muted),
                    );
                }
                WslHostStatus::Unavailable => {
                    ui.label(
                        RichText::new("未检测到 WSL2")
                            .size(11.8)
                            .color(p.text_muted),
                    );
                }
                WslHostStatus::Error { .. } => {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        paint_status_dot(ui, p.amber, false);
                        ui.label(
                            RichText::new("WSL2 连接异常")
                                .size(11.8)
                                .color(p.amber),
                        );
                    });
                }
            }
        });
    });
}

fn sidebar_meter_row(
    ui: &mut Ui,
    label: &str,
    value: &str,
    ratio: f32,
    tone: Color32,
    p: &RadarPalette,
) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.text(
            Pos2::new(rect.left(), rect.top() + 1.0),
            Align2::LEFT_TOP,
            label,
            FontId::new(11.8, FontFamily::Proportional),
            p.text_muted,
        );
        painter.text(
            Pos2::new(rect.right(), rect.top()),
            Align2::RIGHT_TOP,
            value,
            FontId::new(12.0, FontFamily::Monospace),
            p.text_secondary,
        );
        let bar_rect = Rect::from_min_size(
            Pos2::new(rect.left(), rect.bottom() - 5.0),
            Vec2::new(rect.width(), 4.0),
        );
        paint_micro_bar(ui, bar_rect, ratio, tone, p.track_bg);
    }

    resp
}

fn render_sidebar_show_system_row(
    ui: &mut Ui,
    show_system: bool,
    hidden_count: usize,
    p: &RadarPalette,
) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let painter = ui.painter();
        if hovered {
            painter.rect_filled(
                rect.expand2(Vec2::new(4.0, 0.0)),
                CornerRadius::same(7),
                p.bg_row_hover,
            );
        }

        let title_col = if show_system || hovered {
            p.text_primary
        } else {
            p.text_secondary
        };
        painter.text(
            Pos2::new(rect.left(), rect.top() + 2.0),
            Align2::LEFT_TOP,
            "显示系统进程",
            FontId::new(12.5, FontFamily::Proportional),
            title_col,
        );
        let sub = if show_system {
            format!("{hidden_count} 项已显示")
        } else {
            format!("已隐藏 {hidden_count} 项")
        };
        painter.text(
            Pos2::new(rect.left(), rect.bottom() - 2.0),
            Align2::LEFT_BOTTOM,
            sub,
            FontId::new(10.8, FontFamily::Proportional),
            if show_system { p.amber } else { p.text_muted },
        );

        let sw_w = 30.0_f32;
        let sw_h = 17.0_f32;
        let track = Rect::from_min_size(
            Pos2::new(rect.right() - sw_w, rect.center().y - sw_h * 0.5),
            Vec2::new(sw_w, sw_h),
        );
        let track_fill = if show_system { p.amber } else { p.track_bg };
        painter.rect_filled(track, CornerRadius::same(9), track_fill);

        let thumb_r = 5.5_f32;
        let thumb_x = if show_system {
            track.right() - thumb_r - 3.0
        } else {
            track.left() + thumb_r + 3.0
        };
        let thumb_col = if show_system {
            Color32::WHITE
        } else {
            p.text_muted
        };
        painter.circle_filled(Pos2::new(thumb_x, track.center().y), thumb_r, thumb_col);
    }

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if show_system {
            "当前已显示系统进程 — 点击隐藏系统噪音"
        } else {
            "智能过滤已隐藏系统进程 — 点击显示"
        })
}

fn format_ram_compact(used_bytes: u64, total_bytes: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if total_bytes as f64 >= GB {
        let used_gb = used_bytes as f64 / GB;
        let total_gb = total_bytes as f64 / GB;
        if (total_gb - total_gb.round()).abs() < 0.05 {
            format!("{used_gb:.1}/{total_gb:.0} GB")
        } else {
            format!("{used_gb:.1}/{total_gb:.1} GB")
        }
    } else {
        let used_mb = used_bytes as f64 / MB;
        let total_mb = total_bytes as f64 / MB;
        format!("{used_mb:.0}/{total_mb:.0} MB")
    }
}

fn footer_summary_text(
    state: &RadarUiState,
    snapshot: &SystemSnapshot,
    stats: &SnapshotStats,
    tab_counts: TabCounts,
) -> String {
    match state.active_tab {
        UiTab::Processes => {
            let unit = if matches!(state.view_mode, ViewMode::FlatList | ViewMode::Cards) {
                "个应用"
            } else {
                "个进程"
            };
            let filtered =
                !state.filter.query.trim().is_empty() || state.quick_filter != QuickFilter::All;
            if filtered {
                format!(
                    "筛选命中 {} 项 (共 {} 开发者进程)",
                    tab_counts.processes, stats.visible_dev_processes
                )
            } else if state.filter.show_system {
                format!(
                    "{} {unit} · 已显示 {} 个系统进程",
                    tab_counts.processes, stats.hidden_system_processes
                )
            } else {
                format!(
                    "{} {unit} · 已隐藏 {} 个系统进程",
                    tab_counts.processes, stats.hidden_system_processes
                )
            }
        }
        UiTab::Ports => format!(
            "{} 个监听端口 · {} 个开发者进程",
            tab_counts.ports, stats.visible_dev_processes
        ),
        UiTab::WslAndContainers => match &snapshot.wsl_status {
            WslHostStatus::Active { running_distros } => {
                let d = running_distros.len().max(1);
                format!(
                    "WSL2 ({d} 个发行版) · {} 个容器 · {} 个进程",
                    stats.total_containers, stats.wsl_processes
                )
            }
            WslHostStatus::Sleeping => "零唤醒模式 · 0 次 wsl.exe 调用".to_string(),
            WslHostStatus::Unavailable => "未检测到 WSL2".to_string(),
            WslHostStatus::Error { .. } => "WSL2 异常 · 按 F5 重试".to_string(),
        },
    }
}

fn render_theme_toggle_button(ui: &mut Ui, dark_mode: bool, p: &RadarPalette) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fill = if response.is_pointer_button_down_on() {
            p.bg_chip_active
        } else if hovered {
            p.bg_row_hover
        } else {
            p.bg_recessed
        };
        ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
        let icon_col = if hovered {
            if dark_mode { p.amber } else { p.accent_indigo }
        } else {
            p.text_secondary
        };
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(15.0));
        paint_theme_icon(ui, icon_rect, dark_mode, icon_col);
    }

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if dark_mode {
            "切换浅色主题"
        } else {
            "切换深色主题"
        })
}

#[derive(Clone, Copy)]
enum ViewToggleIcon {
    List,
    Cards,
    Tree,
}

fn paint_view_toggle_icon(ui: &Ui, center: Pos2, kind: ViewToggleIcon, col: Color32) {
    let painter = ui.painter();
    let stroke = Stroke::new(1.3_f32, col);
    match kind {
        ViewToggleIcon::List => {
            for dy in [-3.2_f32, 0.0, 3.2] {
                painter.line_segment(
                    [
                        Pos2::new(center.x - 4.5, center.y + dy),
                        Pos2::new(center.x + 4.5, center.y + dy),
                    ],
                    stroke,
                );
            }
        }
        ViewToggleIcon::Cards => {
            for (ox, oy) in [(-4.4, -4.4), (0.8, -4.4), (-4.4, 0.8), (0.8, 0.8)] {
                let r = Rect::from_min_size(Pos2::new(center.x + ox, center.y + oy), Vec2::splat(3.6));
                painter.rect_stroke(r, CornerRadius::same(1), stroke, StrokeKind::Inside);
            }
        }
        ViewToggleIcon::Tree => {
            let v_x = center.x - 3.2;
            painter.line_segment(
                [Pos2::new(v_x, center.y - 4.2), Pos2::new(v_x, center.y + 3.2)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(v_x, center.y - 1.2), Pos2::new(center.x + 4.2, center.y - 1.2)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(v_x, center.y + 3.2), Pos2::new(center.x + 4.2, center.y + 3.2)],
                stroke,
            );
            painter.circle_filled(Pos2::new(v_x, center.y - 4.2), 1.4, col);
        }
    }
}

fn render_view_mode_toggle(
    ui: &mut Ui,
    mode: &mut ViewMode,
    include_tree: bool,
    p: &RadarPalette,
) {
    let font = FontId::new(12.5, FontFamily::Proportional);
    let list_selected =
        *mode == ViewMode::FlatList || (!include_tree && *mode == ViewMode::ProcessTree);
    let cards_selected = *mode == ViewMode::Cards;
    let tree_selected = include_tree && *mode == ViewMode::ProcessTree;

    let fg_for = |sel: bool| if sel { p.text_primary } else { p.text_muted };

    let list_fg = fg_for(list_selected);
    let cards_fg = fg_for(cards_selected);
    let tree_fg = fg_for(tree_selected);

    let list_g = ui.painter().layout_no_wrap("列表".into(), font.clone(), list_fg);
    let cards_g = ui.painter().layout_no_wrap("卡片".into(), font.clone(), cards_fg);
    let tree_g = if include_tree {
        Some(ui.painter().layout_no_wrap("树形".into(), font, tree_fg))
    } else {
        None
    };

    let icon_pad = 15.0_f32;
    let seg_pad = 13.0_f32;
    let list_w = (list_g.size().x + icon_pad + seg_pad).ceil();
    let cards_w = (cards_g.size().x + icon_pad + seg_pad).ceil();
    let tree_w = tree_g
        .as_ref()
        .map_or(0.0, |g| (g.size().x + icon_pad + seg_pad).ceil());

    let pad = 3.0_f32;
    let gap = 2.0_f32;
    let total_w = if include_tree {
        (pad * 2.0 + list_w + cards_w + tree_w + gap * 2.0).ceil()
    } else {
        (pad * 2.0 + list_w + cards_w + gap).ceil()
    };
    let total_h = 32.0_f32;
    let seg_h = total_h - pad * 2.0;

    let (outer_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, total_h), Sense::hover());

    let list_rect = Rect::from_min_size(
        Pos2::new(outer_rect.left() + pad, outer_rect.top() + pad),
        Vec2::new(list_w, seg_h),
    );
    let cards_rect = Rect::from_min_size(
        Pos2::new(list_rect.right() + gap, outer_rect.top() + pad),
        Vec2::new(cards_w, seg_h),
    );
    let tree_rect = Rect::from_min_size(
        Pos2::new(cards_rect.right() + gap, outer_rect.top() + pad),
        Vec2::new(tree_w, seg_h),
    );

    let list_resp = ui
        .interact(list_rect, ui.id().with("radar_view_flat"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("紧凑条形列表布局");
    let cards_resp = ui
        .interact(cards_rect, ui.id().with("radar_view_cards"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("多列卡片概览布局");
    let tree_resp = if include_tree {
        Some(
            ui.interact(tree_rect, ui.id().with("radar_view_tree"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("父子进程层级树"),
        )
    } else {
        None
    };

    if list_resp.clicked() {
        *mode = ViewMode::FlatList;
    }
    if cards_resp.clicked() {
        *mode = ViewMode::Cards;
    }
    if tree_resp.as_ref().is_some_and(Response::clicked) {
        *mode = ViewMode::ProcessTree;
    }

    if ui.is_rect_visible(outer_rect) {
        let painter = ui.painter();
        painter.rect_filled(outer_rect, CornerRadius::same(8), p.bg_recessed);

        let active_fill = if p.dark_mode {
            p.surface_raised
        } else {
            p.bg_canvas
        };
        let active_stroke = if p.dark_mode {
            Stroke::NONE
        } else {
            Stroke::new(1.0_f32, p.border_subtle)
        };

        let paint_seg = |rect: Rect,
                         selected: bool,
                         hovered: bool,
                         kind: ViewToggleIcon,
                         galley: std::sync::Arc<egui::Galley>,
                         fg: Color32| {
            if selected {
                painter.rect(
                    rect,
                    CornerRadius::same(6),
                    active_fill,
                    active_stroke,
                    StrokeKind::Inside,
                );
            } else if hovered {
                painter.rect_filled(rect, CornerRadius::same(6), p.bg_row_hover);
            }
            let content_w = 11.0 + 4.0 + galley.size().x;
            let start_x = rect.center().x - content_w * 0.5;
            paint_view_toggle_icon(
                ui,
                Pos2::new(start_x + 5.5, rect.center().y),
                kind,
                if selected { p.accent_sky } else { fg },
            );
            painter.galley(
                Pos2::new(start_x + 15.0, rect.center().y - galley.size().y * 0.5),
                galley,
                fg,
            );
        };

        paint_seg(
            list_rect,
            list_selected,
            list_resp.hovered(),
            ViewToggleIcon::List,
            list_g,
            list_fg,
        );
        paint_seg(
            cards_rect,
            cards_selected,
            cards_resp.hovered(),
            ViewToggleIcon::Cards,
            cards_g,
            cards_fg,
        );
        if let (Some(g), Some(resp)) = (tree_g, tree_resp) {
            paint_seg(
                tree_rect,
                tree_selected,
                resp.hovered(),
                ViewToggleIcon::Tree,
                g,
                tree_fg,
            );
        }
    }
}

fn render_live_pause_toggle(ui: &mut Ui, paused: bool, p: &RadarPalette) -> Response {
    let (label, dot_col) = if paused {
        ("已暂停", p.amber)
    } else {
        ("实时", p.emerald)
    };
    let fg = if paused { p.amber } else { p.text_secondary };
    let font = FontId::new(12.5, FontFamily::Proportional);
    let g = ui.painter().layout_no_wrap(label.into(), font, fg);
    let desired = Vec2::new((g.size().x + 28.0).ceil(), 32.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fill = if paused {
            blend(p.bg_canvas, p.amber, if p.dark_mode { 0.12 } else { 0.09 })
        } else if hovered {
            p.bg_row_hover
        } else {
            p.bg_recessed
        };
        ui.painter().rect_filled(rect, CornerRadius::same(8), fill);

        let dot_pos = Pos2::new(rect.left() + 12.0, rect.center().y);
        if !paused {
            ui.painter()
                .circle_filled(dot_pos, 4.5, dot_col.linear_multiply(0.24));
        }
        ui.painter().circle_filled(dot_pos, 2.8, dot_col);
        ui.painter().galley(
            Pos2::new(rect.left() + 20.0, rect.center().y - g.size().y * 0.5),
            g,
            if hovered { p.text_primary } else { fg },
        );
    }

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if paused {
            "实时采集已暂停 — 点击恢复"
        } else {
            "实时采集中 — 点击暂停"
        })
}

fn render_refresh_icon_button(ui: &mut Ui, p: &RadarPalette) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fill = if response.is_pointer_button_down_on() {
            p.bg_chip_active
        } else if hovered {
            p.bg_row_hover
        } else {
            p.bg_recessed
        };
        ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
        let icon_col = if hovered {
            p.text_primary
        } else {
            p.text_secondary
        };
        paint_refresh_icon(ui, rect.center(), 5.5, icon_col);
    }

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("立即刷新 (F5 / Ctrl+R)")
}

fn paint_refresh_icon(ui: &Ui, center: Pos2, radius: f32, color: Color32) {
    let painter = ui.painter();
    let end_angle = -std::f32::consts::FRAC_PI_4;
    let sweep = std::f32::consts::TAU * 0.76;
    let start_angle = end_angle - sweep;
    let steps = 16;
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let a = start_angle + sweep * (i as f32 / steps as f32);
            Pos2::new(center.x + radius * a.cos(), center.y + radius * a.sin())
        })
        .collect();
    painter.add(Shape::line(pts, Stroke::new(1.45_f32, color)));

    let tip = Pos2::new(
        center.x + radius * end_angle.cos(),
        center.y + radius * end_angle.sin(),
    );
    let wing_a = Pos2::new(tip.x - 3.6, tip.y - 0.3);
    let wing_b = Pos2::new(tip.x + 0.3, tip.y - 3.6);
    painter.line_segment([tip, wing_a], Stroke::new(1.45_f32, color));
    painter.line_segment([tip, wing_b], Stroke::new(1.45_f32, color));
}

fn render_search_box(ui: &mut Ui, state: &mut RadarUiState, width: f32, p: &RadarPalette) {
    let id = search_input_id();
    let is_focused = ui.ctx().memory(|m| m.has_focus(id));
    let box_w = width.max(120.0);
    let box_h = 34.0;

    let (outer_rect, outer_resp) = ui.allocate_exact_size(Vec2::new(box_w, box_h), Sense::click());
    if ui.is_rect_visible(outer_rect) {
        let painter = ui.painter();
        let border_col = if is_focused {
            p.border_focus
        } else if outer_resp.hovered() {
            p.border
        } else {
            p.border_subtle
        };
        painter.rect(
            outer_rect,
            CornerRadius::same(8),
            p.bg_recessed,
            Stroke::new(if is_focused { 1.35_f32 } else { 1.0_f32 }, border_col),
            StrokeKind::Inside,
        );
    }

    let inner_rect = Rect::from_min_max(
        Pos2::new(outer_rect.left() + 10.0, outer_rect.top() + 2.0),
        Pos2::new(outer_rect.right() - 8.0, outer_rect.bottom() - 2.0),
    );
    let mut child_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child_ui.spacing_mut().item_spacing.x = 7.0;

    paint_search_icon(
        &mut child_ui,
        14.0,
        if is_focused { p.accent_sky } else { p.text_muted },
    );

    let has_query = !state.filter.query.is_empty();
    let show_keycap = !has_query && box_w >= 180.0;
    let accessory_w = if has_query || show_keycap { 24.0 } else { 0.0 };
    let edit_w = (child_ui.available_width()
        - accessory_w
        - if accessory_w > 0.0 { 7.0 } else { 0.0 })
        .max(72.0);

    let edit = TextEdit::singleline(&mut state.filter.query)
        .id(id)
        .frame(false)
        .margin(Margin::ZERO)
        .font(FontId::new(13.5, FontFamily::Proportional))
        .desired_width(edit_w)
        .hint_text(
            RichText::new("搜索应用、项目或 :端口...")
                .size(13.5)
                .color(p.text_muted),
        );
    let resp = child_ui.add(edit);

    if state.focus_search_requested || outer_resp.clicked() {
        resp.request_focus();
        state.focus_search_requested = false;
    }

    if has_query || show_keycap {
        child_ui.allocate_ui_with_layout(
            Vec2::new(child_ui.available_width().max(accessory_w), box_h - 4.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                if has_query {
                    let (clear_rect, clear_resp) =
                        ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
                    if ui.is_rect_visible(clear_rect) {
                        if clear_resp.hovered() {
                            ui.painter()
                                .rect_filled(clear_rect, CornerRadius::same(5), p.bg_row_hover);
                        }
                        ui.painter().text(
                            clear_rect.center(),
                            Align2::CENTER_CENTER,
                            "×",
                            FontId::new(14.5, FontFamily::Proportional),
                            if clear_resp.hovered() {
                                p.text_primary
                            } else {
                                p.text_secondary
                            },
                        );
                    }
                    if clear_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("清空搜索 (Esc)")
                        .clicked()
                    {
                        state.filter.query.clear();
                        resp.request_focus();
                    }
                } else {
                    keycap(ui, "/", p);
                }
            },
        );
    }
}

#[allow(dead_code)]
pub fn status_dot_inline(ui: &mut Ui, color: Color32, halo: bool) {
    paint_status_dot(ui, color, halo);
}

#[cfg(test)]
mod tests {
    use super::*;
    use radar_core::DemoDataProvider;

    #[test]
    fn compact_ram_formats_cleanly_for_gb_and_mb() {
        const MB: u64 = 1024 * 1024;
        const GB: u64 = 1024 * MB;
        assert_eq!(format_ram_compact(14 * GB + 512 * MB, 32 * GB), "14.5/32 GB");
        assert_eq!(format_ram_compact(512 * MB, 768 * MB), "512/768 MB");
    }

    #[test]
    fn header_and_footer_stay_tight_at_1240x780() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));

        let mut avail = Rect::NOTHING;
        for _ in 0..2 {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                let _ = state.show_frame(ctx, &snap);
                avail = ctx.available_rect();
            });
        }

        let header_h = avail.top();
        let sidebar_w = avail.left();
        let footer_h = screen.bottom() - avail.bottom();
        assert!(
            (48.0..=58.0).contains(&header_h),
            "expected unified 52px top command bar, got {header_h:.1}px"
        );
        assert!(
            (186.0..=198.0).contains(&sidebar_w),
            "expected 192px left sidebar, got {sidebar_w:.1}px"
        );
        assert!(
            (26.0..=32.0).contains(&footer_h),
            "expected quiet ~28px footer, got {footer_h:.1}px"
        );
        assert!(
            avail.height() >= 690.0,
            "expected spacious central panel >= 690px, got {:.1}px",
            avail.height()
        );

        state.set_sidebar_open(false);
        for _ in 0..2 {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                let _ = state.show_frame(ctx, &snap);
                avail = ctx.available_rect();
            });
        }
        assert_eq!(avail.left(), 0.0, "expected collapsed sidebar avail.left() == 0.0");
    }
}
