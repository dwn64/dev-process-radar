//! Compact command header, live radar KPI strip, Raycast-style search input,
//! top action controls, and three-tab navigation bar.

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2,
};
use radar_core::{format_bytes, SnapshotStats, SystemSnapshot, WslHostStatus};

use crate::theme::{
    badge_pill, blend, hairline, keycap, paint_radar_emblem, paint_search_icon, paint_status_dot,
    subtle_button, RadarPalette,
};
use crate::{RadarUiState, UiTab, ViewMode};

/// Deterministic egui `Id` for the command-palette search input (used for focus detection & shortcuts).
pub fn search_input_id() -> Id {
    Id::new("radar_command_search_input")
}

/// Outputs emitted by the top command header during a frame.
#[derive(Debug, Default)]
pub struct HeaderSignals {
    pub refresh_requested: bool,
    pub theme_toggled: bool,
}

/// Counts shown in the three navigation tab badges.
#[derive(Debug, Clone, Copy, Default)]
pub struct TabCounts {
    pub processes: usize,
    pub ports: usize,
    pub wsl_items: usize,
}

/// Render the top header panel (brand + live status strip, search + controls, and tab bar).
pub fn show_header(
    ctx: &egui::Context,
    state: &mut RadarUiState,
    snapshot: &SystemSnapshot,
    stats: &SnapshotStats,
    tab_counts: TabCounts,
    p: &RadarPalette,
) -> HeaderSignals {
    let mut signals = HeaderSignals::default();

    egui::TopBottomPanel::top("radar_command_header")
        .frame(
            egui::Frame::NONE
                .fill(p.bg_header)
                .inner_margin(Margin {
                    left: 14,
                    right: 14,
                    top: 10,
                    bottom: 0,
                }),
        )
        .show(ctx, |ui| {
            // --- Row 1: Brand + Live Counter Strip + WSL Status Pill + Shortcut Hint + Theme Toggle ---
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 26.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;

                    // Brand mark & title
                    paint_radar_emblem(ui, 20.0, p);
                    ui.label(
                        RichText::new("Dev Process Radar")
                            .size(14.5)
                            .strong()
                            .color(p.text_primary),
                    );
                    if snapshot.is_demo {
                        badge_pill(ui, "DEMO", p.accent_indigo, p, true);
                    }

                    ui.add_space(4.0);

                    // Live Radar Counter Strip
                    egui::Frame::NONE
                        .fill(p.bg_recessed)
                        .stroke(Stroke::new(1.0_f32, p.border_subtle))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            ui.label(
                                RichText::new(format!("{} dev", stats.visible_dev_processes))
                                    .size(11.3)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            dot_sep(ui, p);
                            let (sys_text, sys_color) = if state.filter.show_system {
                                (
                                    format!("{} sys shown", stats.hidden_system_processes),
                                    p.amber,
                                )
                            } else {
                                (
                                    format!("{} sys hidden", stats.hidden_system_processes),
                                    p.text_muted,
                                )
                            };
                            ui.label(RichText::new(sys_text).size(11.3).color(sys_color));
                            dot_sep(ui, p);
                            ui.label(
                                RichText::new(format!("{} ports", stats.listening_ports_count))
                                    .size(11.3)
                                    .strong()
                                    .color(p.emerald),
                            );
                            dot_sep(ui, p);
                            ui.label(
                                RichText::new(format_bytes(stats.dev_memory_bytes))
                                    .monospace()
                                    .size(11.2)
                                    .color(p.text_secondary),
                            );
                        });

                    // Clickable WSL Status Pill
                    let wsl_clicked = render_wsl_status_pill(ui, &snapshot.wsl_status, p);
                    if wsl_clicked {
                        state.active_tab = UiTab::WslAndContainers;
                    }

                    // Right-aligned shortcut hint & theme toggle
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 26.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            let theme_label = if state.dark_mode { "Light" } else { "Dark" };
                            if subtle_button(ui, theme_label, false, p)
                                .on_hover_text("Switch Dark / Light theme")
                                .clicked()
                            {
                                state.dark_mode = !state.dark_mode;
                                signals.theme_toggled = true;
                            }

                            ui.add_space(2.0);
                            ui.label(RichText::new("hide").size(10.8).color(p.text_muted));
                            keycap(ui, "Esc", p);
                            dot_sep(ui, p);
                            keycap(ui, &state.hotkey_label, p);
                        },
                    );
                },
            );

            ui.add_space(7.0);

            // --- Row 2: Command Search Input + Top Action Controls (strictly 28px tall) ---
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    // Refresh button
                    if subtle_button(ui, "Refresh", false, p)
                        .on_hover_text("Refresh snapshot now (F5 / Ctrl+R)")
                        .clicked()
                    {
                        signals.refresh_requested = true;
                    }

                    // Live / Paused toggle pill
                    let pause_resp = render_live_pause_toggle(ui, state.paused, p);
                    if pause_resp.clicked() {
                        state.paused = !state.paused;
                    }

                    // Flat / Tree segmented toggle (shown on Processes tab)
                    if state.active_tab == UiTab::Processes {
                        render_view_mode_toggle(ui, &mut state.view_mode, p);
                    }

                    // Prominent Show System toggle
                    let sys_resp = render_show_system_toggle(ui, state.filter.show_system, p);
                    if sys_resp.clicked() {
                        state.filter.show_system = !state.filter.show_system;
                    }

                    // Remaining horizontal width -> Command Palette Search Box
                    let search_width = ui.available_width().max(180.0);
                    render_search_box(ui, state, search_width, p);
                },
            );

            ui.add_space(6.0);

            // --- Row 3: Three Developer-First Navigation Tabs (strictly 30px tall) ---
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 30.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;

                    render_tab_button(
                        ui,
                        "1",
                        "Processes",
                        &tab_counts.processes.to_string(),
                        state.active_tab == UiTab::Processes,
                        p.accent_sky,
                        p,
                        || {
                            state.active_tab = UiTab::Processes;
                        },
                    );
                    render_tab_button(
                        ui,
                        "2",
                        "Ports",
                        &tab_counts.ports.to_string(),
                        state.active_tab == UiTab::Ports,
                        p.emerald,
                        p,
                        || {
                            state.active_tab = UiTab::Ports;
                        },
                    );

                    let (wsl_badge, wsl_accent) = match &snapshot.wsl_status {
                        WslHostStatus::Sleeping => ("Stopped".to_string(), p.text_muted),
                        WslHostStatus::Unavailable => ("N/A".to_string(), p.text_muted),
                        WslHostStatus::Error { .. } => ("Err".to_string(), p.amber),
                        WslHostStatus::Active { .. } => (tab_counts.wsl_items.to_string(), p.teal),
                    };
                    render_tab_button(
                        ui,
                        "3",
                        "WSL & Containers",
                        &wsl_badge,
                        state.active_tab == UiTab::WslAndContainers,
                        wsl_accent,
                        p,
                        || {
                            state.active_tab = UiTab::WslAndContainers;
                        },
                    );

                    // Subtle host telemetry on right of tab bar
                    if snapshot.total_memory_bytes > 0 {
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 30.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "CPU {:.0}%",
                                        snapshot.total_cpu_percent.clamp(0.0, 100.0)
                                    ))
                                    .monospace()
                                    .size(11.0)
                                    .color(p.text_muted),
                                );
                                dot_sep(ui, p);
                                ui.label(
                                    RichText::new(format!(
                                        "Host RAM {} / {}",
                                        format_bytes(snapshot.used_memory_bytes),
                                        format_bytes(snapshot.total_memory_bytes)
                                    ))
                                    .monospace()
                                    .size(11.0)
                                    .color(p.text_muted),
                                );
                            },
                        );
                    }
                },
            );

            hairline(ui, p.border);
        });

    signals
}

fn dot_sep(ui: &mut Ui, p: &RadarPalette) {
    ui.label(RichText::new("·").size(11.5).color(p.text_muted));
}

fn render_wsl_status_pill(ui: &mut Ui, status: &WslHostStatus, p: &RadarPalette) -> bool {
    let (label, dot_color, accent, tooltip) = match status {
        WslHostStatus::Active { running_distros } => {
            let text = match running_distros.as_slice() {
                [] => "WSL: Active".to_string(),
                [one] => format!("WSL: {one}"),
                many => format!("WSL: {} distros", many.len()),
            };
            (
                text,
                p.emerald,
                p.teal,
                "WSL2 is running — click to view WSL processes & containers".to_string(),
            )
        }
        WslHostStatus::Sleeping => (
            "WSL: Stopped".to_string(),
            p.text_muted,
            p.text_muted,
            "Zero-Wake Mode Active — vmmemWSL is inactive (0 wsl.exe calls)".to_string(),
        ),
        WslHostStatus::Unavailable => (
            "WSL: Unavailable".to_string(),
            p.text_muted,
            p.text_muted,
            "WSL2 is not available on this host".to_string(),
        ),
        WslHostStatus::Error { message } => (
            "WSL: Warning".to_string(),
            p.amber,
            p.amber,
            format!("WSL host warning: {message}"),
        ),
    };

    let is_active = matches!(status, WslHostStatus::Active { .. });
    let (bg, border, fg) = if is_active {
        p.pill_colors(accent)
    } else {
        (p.bg_chip, p.border, p.text_secondary)
    };

    let font = FontId::new(11.2, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(label, font, fg);
    let desired = Vec2::new(galley.size().x + 24.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() {
            blend(bg, accent, 0.16)
        } else {
            bg
        };
        let stroke_col = if response.hovered() {
            p.border_focus
        } else {
            border
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(11),
            fill,
            Stroke::new(1.0_f32, stroke_col),
            StrokeKind::Inside,
        );
        let dot_pos = Pos2::new(rect.left() + 10.0, rect.center().y);
        if is_active {
            ui.painter()
                .circle_filled(dot_pos, 4.4, dot_color.linear_multiply(0.32));
        }
        ui.painter().circle_filled(dot_pos, 2.8, dot_color);
        ui.painter().galley(
            Pos2::new(rect.left() + 18.0, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
    }

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
        .clicked()
}

fn render_show_system_toggle(ui: &mut Ui, show_system: bool, p: &RadarPalette) -> egui::Response {
    let (bg, border, fg, dot) = if show_system {
        let (b, st, f) = p.pill_colors(p.amber);
        (b, st, f, p.amber)
    } else {
        (p.bg_chip, p.border, p.text_secondary, p.text_muted)
    };

    let label = "Show System";
    let font = FontId::new(11.8, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let desired = Vec2::new(galley.size().x + 28.0, 26.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() {
            blend(bg, if show_system { p.amber } else { p.accent_sky }, 0.14)
        } else {
            bg
        };
        let stroke_col = if response.hovered() {
            if show_system {
                p.amber
            } else {
                p.border_focus
            }
        } else {
            border
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            fill,
            Stroke::new(1.0_f32, stroke_col),
            StrokeKind::Inside,
        );
        let dot_center = Pos2::new(rect.left() + 11.0, rect.center().y);
        if show_system {
            ui.painter().circle_filled(dot_center, 3.3, dot);
        } else {
            ui.painter()
                .circle_stroke(dot_center, 3.0, Stroke::new(1.2_f32, dot));
        }
        ui.painter().galley(
            Pos2::new(rect.left() + 20.0, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
    }

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if show_system {
            "System noise is visible — click to restore Smart Dev Filter"
        } else {
            "Smart Filter active (OS noise hidden) — click to show system processes"
        })
}

/// Compact fixed-size `Flat | Tree` segmented control (never expands in `right_to_left` rows).
fn render_view_mode_toggle(ui: &mut Ui, mode: &mut ViewMode, p: &RadarPalette) {
    let font = FontId::new(11.4, FontFamily::Proportional);
    let flat_galley = ui.painter().layout_no_wrap(
        "Flat".to_string(),
        font.clone(),
        if *mode == ViewMode::FlatList {
            p.accent_sky
        } else {
            p.text_secondary
        },
    );
    let tree_galley = ui.painter().layout_no_wrap(
        "Tree".to_string(),
        font,
        if *mode == ViewMode::ProcessTree {
            p.accent_sky
        } else {
            p.text_secondary
        },
    );

    let flat_w = (flat_galley.size().x + 16.0).ceil();
    let tree_w = (tree_galley.size().x + 16.0).ceil();
    let pad = 3.0;
    let gap = 2.0;
    let total_w = pad * 2.0 + flat_w + gap + tree_w;
    let total_h = 26.0;

    let (outer_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, total_h), Sense::hover());

    let flat_rect = Rect::from_min_size(
        Pos2::new(outer_rect.left() + pad, outer_rect.top() + pad),
        Vec2::new(flat_w, total_h - pad * 2.0),
    );
    let tree_rect = Rect::from_min_size(
        Pos2::new(flat_rect.right() + gap, outer_rect.top() + pad),
        Vec2::new(tree_w, total_h - pad * 2.0),
    );

    let flat_resp = ui
        .interact(flat_rect, ui.id().with("radar_view_flat"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Flat sortable process table");
    let tree_resp = ui
        .interact(tree_rect, ui.id().with("radar_view_tree"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Parent-child process tree with subtree memory");

    if flat_resp.clicked() {
        *mode = ViewMode::FlatList;
    }
    if tree_resp.clicked() {
        *mode = ViewMode::ProcessTree;
    }

    if ui.is_rect_visible(outer_rect) {
        let painter = ui.painter();
        painter.rect(
            outer_rect,
            CornerRadius::same(6),
            p.bg_recessed,
            Stroke::new(1.0_f32, p.border),
            StrokeKind::Inside,
        );

        let flat_selected = *mode == ViewMode::FlatList;
        let flat_fill = if flat_selected {
            p.bg_chip_active
        } else if flat_resp.hovered() {
            p.bg_row_hover
        } else {
            Color32::TRANSPARENT
        };
        painter.rect_filled(flat_rect, CornerRadius::same(4), flat_fill);
        painter.galley(
            flat_rect.center() - flat_galley.size() * 0.5,
            flat_galley,
            if flat_selected {
                p.accent_sky
            } else {
                p.text_secondary
            },
        );

        let tree_selected = *mode == ViewMode::ProcessTree;
        let tree_fill = if tree_selected {
            p.bg_chip_active
        } else if tree_resp.hovered() {
            p.bg_row_hover
        } else {
            Color32::TRANSPARENT
        };
        painter.rect_filled(tree_rect, CornerRadius::same(4), tree_fill);
        painter.galley(
            tree_rect.center() - tree_galley.size() * 0.5,
            tree_galley,
            if tree_selected {
                p.accent_sky
            } else {
                p.text_secondary
            },
        );
    }
}

fn render_live_pause_toggle(ui: &mut Ui, paused: bool, p: &RadarPalette) -> egui::Response {
    let (label, dot_col, accent) = if paused {
        ("Paused", p.amber, p.amber)
    } else {
        ("Live", p.emerald, p.emerald)
    };
    let (bg, border, fg) = if paused {
        p.pill_colors(accent)
    } else {
        (p.bg_chip, p.border, p.text_primary)
    };

    let font = FontId::new(11.6, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let desired = Vec2::new(galley.size().x + 26.0, 26.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() {
            blend(bg, accent, 0.14)
        } else {
            bg
        };
        let stroke_col = if response.hovered() { accent } else { border };
        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            fill,
            Stroke::new(1.0_f32, stroke_col),
            StrokeKind::Inside,
        );
        let dot_pos = Pos2::new(rect.left() + 10.5, rect.center().y);
        if !paused {
            ui.painter()
                .circle_filled(dot_pos, 4.4, dot_col.linear_multiply(0.30));
        }
        ui.painter().circle_filled(dot_pos, 2.8, dot_col);
        ui.painter().galley(
            Pos2::new(rect.left() + 19.0, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
    }

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if paused {
            "Snapshot polling is paused — click to resume live updates"
        } else {
            "Live updates active — click to pause table while inspecting"
        })
}

/// Fixed-height Raycast-style search input filling the remaining width in Row 2.
fn render_search_box(ui: &mut Ui, state: &mut RadarUiState, width: f32, p: &RadarPalette) {
    let id = search_input_id();
    let is_focused = ui.ctx().memory(|m| m.has_focus(id));
    let border_col = if is_focused { p.border_focus } else { p.border };
    let box_w = width.max(160.0);
    let box_h = 26.0;

    let (outer_rect, _) = ui.allocate_exact_size(Vec2::new(box_w, box_h), Sense::hover());
    if ui.is_rect_visible(outer_rect) {
        ui.painter().rect(
            outer_rect,
            CornerRadius::same(7),
            p.bg_recessed,
            Stroke::new(if is_focused { 1.3_f32 } else { 1.0_f32 }, border_col),
            StrokeKind::Inside,
        );
    }

    let inner_rect = Rect::from_min_max(
        Pos2::new(outer_rect.left() + 8.0, outer_rect.top() + 2.0),
        Pos2::new(outer_rect.right() - 8.0, outer_rect.bottom() - 2.0),
    );
    let mut child_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child_ui.spacing_mut().item_spacing.x = 6.0;

    paint_search_icon(
        &mut child_ui,
        14.0,
        if is_focused {
            p.accent_sky
        } else {
            p.text_muted
        },
    );

    let accessory_w = 24.0;
    let edit_w = (child_ui.available_width() - accessory_w - 6.0).max(80.0);

    let edit = TextEdit::singleline(&mut state.filter.query)
        .id(id)
        .frame(false)
        .desired_width(edit_w)
        .hint_text(
            RichText::new("Search processes, :port, pid:, cwd, wsl:...").color(p.text_muted),
        );
    let resp = child_ui.add(edit);

    if state.focus_search_requested {
        resp.request_focus();
        state.focus_search_requested = false;
    }

    child_ui.allocate_ui_with_layout(
        Vec2::new(child_ui.available_width().max(accessory_w), box_h - 4.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            if !state.filter.query.is_empty() {
                let clear_btn = ui.add(
                    egui::Button::new(
                        RichText::new("×")
                            .size(13.0)
                            .strong()
                            .color(p.text_secondary),
                    )
                    .frame(false),
                );
                if clear_btn.on_hover_text("Clear search (Esc)").clicked() {
                    state.filter.query.clear();
                    resp.request_focus();
                }
            } else {
                keycap(ui, "/", p);
            }
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn render_tab_button(
    ui: &mut Ui,
    shortcut: &str,
    label: &str,
    badge: &str,
    active: bool,
    accent: Color32,
    p: &RadarPalette,
    on_click: impl FnOnce(),
) {
    let text_col = if active {
        p.text_primary
    } else {
        p.text_secondary
    };
    let font = FontId::new(12.5, FontFamily::Proportional);
    let label_galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, text_col);
    let badge_font = FontId::new(10.5, FontFamily::Monospace);
    let badge_fg = if active { accent } else { p.text_muted };
    let badge_galley = ui
        .painter()
        .layout_no_wrap(badge.to_string(), badge_font, badge_fg);

    let badge_w = badge_galley.size().x + 10.0;
    let total_w = 18.0 + label_galley.size().x + 8.0 + badge_w + 14.0;
    let desired = Vec2::new(total_w, 30.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        if response.hovered() && !active {
            ui.painter().rect_filled(
                Rect::from_min_max(
                    Pos2::new(rect.left(), rect.top() + 2.0),
                    Pos2::new(rect.right(), rect.bottom() - 2.0),
                ),
                CornerRadius::same(6),
                p.bg_row_hover,
            );
        }

        // Shortcut digit
        ui.painter().text(
            Pos2::new(rect.left() + 8.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            shortcut,
            FontId::new(10.2, FontFamily::Monospace),
            p.text_muted,
        );

        // Tab title
        let label_x = rect.left() + 20.0;
        ui.painter().galley(
            Pos2::new(label_x, rect.center().y - label_galley.size().y * 0.5),
            label_galley.clone(),
            text_col,
        );

        // Count pill
        let badge_x = label_x + label_galley.size().x + 7.0;
        let badge_rect = Rect::from_min_size(
            Pos2::new(badge_x, rect.center().y - 8.5),
            Vec2::new(badge_w, 17.0),
        );
        let badge_bg = if active {
            blend(p.bg_header, accent, 0.18)
        } else {
            p.bg_chip
        };
        ui.painter()
            .rect_filled(badge_rect, CornerRadius::same(8), badge_bg);
        ui.painter().galley(
            badge_rect.center() - badge_galley.size() * 0.5,
            badge_galley,
            badge_fg,
        );

        // Crisp 2px active underline indicator
        if active {
            let line_y = rect.bottom() - 1.0;
            ui.painter().line_segment(
                [
                    Pos2::new(rect.left() + 6.0, line_y),
                    Pos2::new(rect.right() - 6.0, line_y),
                ],
                Stroke::new(2.0_f32, accent),
            );
        }
    }

    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        on_click();
    }
}

/// Paint a small status dot for reuse in sub-headers.
#[allow(dead_code)]
pub fn status_dot_inline(ui: &mut Ui, color: Color32, halo: bool) {
    paint_status_dot(ui, color, halo);
}
