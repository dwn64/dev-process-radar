//! Decluttered command header, visual host telemetry meters, Raycast-style search input,
//! refined action controls, three-tab navigation bar, and sleek 26px bottom status footer.

use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Pos2, Rect,
    Response, RichText, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui, Vec2,
};
use radar_core::{format_bytes, SnapshotStats, SystemSnapshot, WslHostStatus};

use crate::ports_view::PortSortKey;
use crate::processes_view::ProcessSortKey;
use crate::theme::{
    badge_pill, blend, hairline, host_meter_chip, keycap, paint_radar_emblem, paint_search_icon,
    paint_status_dot, paint_theme_icon, RadarPalette,
};
use crate::{QuickFilter, RadarUiState, UiTab, ViewMode};

/// Fixed height of the bottom status & keyboard shortcut bar (also used to anchor toasts cleanly above it).
pub const FOOTER_HEIGHT: f32 = 26.0;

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

/// Render the compact 3-row command header (~106px total height):
/// - Row 1 (26px): Brand + calm inline KPI readout + WSL pill | Host RAM/CPU meters + icon theme toggle
/// - Row 2 (30px): Raycast-style search input | Show System switch, Flat|Tree toggle, Live/Paused, Refresh
/// - Row 3 (30px): Three developer tabs with crisp 2px active underline + quiet view context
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
        .show_separator_line(false)
        .frame(
            egui::Frame::NONE
                .fill(p.bg_header)
                .inner_margin(Margin::ZERO),
        )
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;

            egui::Frame::NONE
                .inner_margin(Margin {
                    left: 14,
                    right: 14,
                    top: 8,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;

                    // --- Row 1 (26px): Brand + Borderless Inline KPI + WSL Pill | Host Meters + Theme Icon ---
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 26.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;

                            // Brand emblem & title
                            paint_radar_emblem(ui, 20.0, p);
                            ui.label(
                                RichText::new("Dev Process Radar")
                                    .size(14.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            if snapshot.is_demo {
                                badge_pill(ui, "DEMO", p.accent_indigo, p, true);
                            }

                            vertical_divider(ui, 13.0, p.border_subtle);

                            // Calm, borderless inline KPI readout
                            render_inline_kpi_readout(ui, state, stats, p);

                            ui.add_space(2.0);

                            // Clickable WSL Status Pill
                            if render_wsl_status_pill(ui, &snapshot.wsl_status, p) {
                                state.active_tab = UiTab::WslAndContainers;
                            }

                            // Right-aligned Host RAM/CPU mini-meters + Sun/Moon icon Theme Toggle
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 26.0),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;

                                    if render_theme_toggle_button(ui, state.dark_mode, p).clicked()
                                    {
                                        state.dark_mode = !state.dark_mode;
                                        signals.theme_toggled = true;
                                    }

                                    if snapshot.total_memory_bytes > 0 || snapshot.cpu_count > 0 {
                                        let cpu_pct =
                                            snapshot.total_cpu_percent.clamp(0.0, 100.0);
                                        let cpu_ratio = cpu_pct / 100.0;
                                        let cpu_tone = if cpu_pct >= 75.0 {
                                            p.rose
                                        } else if cpu_pct >= 45.0 {
                                            p.amber
                                        } else {
                                            p.accent_sky
                                        };
                                        let cpu_resp = host_meter_chip(
                                            ui,
                                            "CPU",
                                            &format!("{cpu_pct:>2.0}%"),
                                            cpu_ratio,
                                            cpu_tone,
                                            p,
                                        );
                                        let cores_note = if snapshot.cpu_count > 0 {
                                            format!(" ({} logical cores)", snapshot.cpu_count)
                                        } else {
                                            String::new()
                                        };
                                        cpu_resp.on_hover_text(format!(
                                            "Host CPU: {cpu_pct:.1}%{cores_note}"
                                        ));
                                    }

                                    if snapshot.total_memory_bytes > 0 {
                                        let ram_ratio = (snapshot.used_memory_bytes as f32
                                            / snapshot.total_memory_bytes as f32)
                                            .clamp(0.0, 1.0);
                                        let ram_tone = if ram_ratio >= 0.85 {
                                            p.rose
                                        } else if ram_ratio >= 0.68 {
                                            p.amber
                                        } else {
                                            p.teal
                                        };
                                        let ram_text = format_ram_compact(
                                            snapshot.used_memory_bytes,
                                            snapshot.total_memory_bytes,
                                        );
                                        host_meter_chip(
                                            ui, "RAM", &ram_text, ram_ratio, ram_tone, p,
                                        )
                                        .on_hover_text(format!(
                                            "Host RAM: {} / {} ({:.0}%)\nVisible dev processes: {}",
                                            format_bytes(snapshot.used_memory_bytes),
                                            format_bytes(snapshot.total_memory_bytes),
                                            ram_ratio * 100.0,
                                            format_bytes(stats.dev_memory_bytes),
                                        ));
                                    }
                                },
                            );
                        },
                    );

                    ui.add_space(6.0);

                    // --- Row 2 (30px): Raycast-Style Search Input + Action Controls ---
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 30.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;

                            // Refresh icon + text button
                            if render_refresh_button(ui, p).clicked() {
                                signals.refresh_requested = true;
                            }

                            // Live / Paused toggle pill
                            if render_live_pause_toggle(ui, state.paused, p).clicked() {
                                state.paused = !state.paused;
                            }

                            // Flat | Tree segmented toggle (only on Processes tab, exact width)
                            if state.active_tab == UiTab::Processes {
                                render_view_mode_toggle(ui, &mut state.view_mode, p);
                            }

                            // Refined Show System switch pill
                            if render_show_system_toggle(ui, state.filter.show_system, p).clicked()
                            {
                                state.filter.show_system = !state.filter.show_system;
                            }

                            // Remaining width -> Sleek Raycast-style Command Search Input
                            let search_width = ui.available_width().max(180.0);
                            render_search_box(ui, state, search_width, p);
                        },
                    );

                    ui.add_space(5.0);

                    // --- Row 3 (30px): Clean Tab Bar + Quiet Context Cue ---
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
                                WslHostStatus::Active { .. } => {
                                    (tab_counts.wsl_items.to_string(), p.teal)
                                }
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

                            // Airy right side: quiet active sort/view cue (no redundant RAM/CPU text)
                            let cue = tab_context_cue(state, snapshot, stats);
                            if !cue.is_empty() && ui.available_width() > 140.0 {
                                ui.allocate_ui_with_layout(
                                    Vec2::new(ui.available_width(), 30.0),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(cue).size(10.8).color(p.text_muted),
                                        );
                                    },
                                );
                            }
                        },
                    );
                });

            // Crisp full-bleed 1px bottom hairline
            hairline(ui, p.border_subtle);
        });

    signals
}

/// Render the sleek 26px bottom status & keyboard shortcut footer (`TopBottomPanel::bottom("radar_footer")`).
///
/// Call after [`show_header`] and BEFORE the side inspector and central panel so it spans
/// the full window width cleanly underneath all views.
pub fn render_footer(
    ctx: &egui::Context,
    state: &RadarUiState,
    snapshot: &SystemSnapshot,
    stats: &SnapshotStats,
    tab_counts: TabCounts,
    p: &RadarPalette,
) {
    egui::TopBottomPanel::bottom("radar_footer")
        .exact_height(FOOTER_HEIGHT)
        .show_separator_line(false)
        .frame(
            egui::Frame::NONE
                .fill(p.bg_header)
                .inner_margin(Margin::ZERO),
        )
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;

            // Crisp full-bleed 1px top hairline
            hairline(ui, p.border_subtle);

            egui::Frame::NONE
                .inner_margin(Margin::symmetric(14, 0))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), FOOTER_HEIGHT - 1.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;

                            // Left: Live/Paused dot + Active view summary + Global hotkey pill
                            let (dot_color, halo) = if state.paused {
                                (p.amber, false)
                            } else {
                                (p.emerald, true)
                            };
                            paint_status_dot(ui, dot_color, halo);

                            if state.paused {
                                ui.label(
                                    RichText::new("Paused")
                                        .size(11.0)
                                        .strong()
                                        .color(p.amber),
                                );
                                dot_sep(ui, p);
                            }

                            let summary = footer_summary_text(state, snapshot, stats, tab_counts);
                            ui.label(
                                RichText::new(summary)
                                    .size(11.0)
                                    .color(p.text_secondary),
                            );

                            vertical_divider(ui, 11.0, p.border_subtle);
                            footer_keycap(ui, &state.hotkey_label, p);

                            // Right: Quiet keyboard legend (emitted right-to-left)
                            if ui.available_width() >= 410.0 {
                                ui.allocate_ui_with_layout(
                                    Vec2::new(ui.available_width(), FOOTER_HEIGHT - 1.0),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;

                                        footer_shortcut_item(ui, "Esc", "Hide", p);
                                        dot_sep(ui, p);
                                        footer_shortcut_item(ui, "/", "Search", p);
                                        dot_sep(ui, p);
                                        footer_shortcut_item(ui, "1–3", "Tabs", p);
                                        dot_sep(ui, p);
                                        footer_shortcut_item(ui, "Enter", "Inspect", p);
                                        dot_sep(ui, p);
                                        footer_shortcut_item(ui, "↑↓", "Navigate", p);
                                    },
                                );
                            }
                        },
                    );
                });
        });
}

fn render_inline_kpi_readout(
    ui: &mut Ui,
    state: &RadarUiState,
    stats: &SnapshotStats,
    p: &RadarPalette,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(
            RichText::new(format!("{} dev", stats.visible_dev_processes))
                .size(11.4)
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
        ui.label(RichText::new(sys_text).size(11.4).color(sys_color));
        dot_sep(ui, p);
        ui.label(
            RichText::new(format!("{} ports", stats.listening_ports_count))
                .size(11.4)
                .strong()
                .color(p.emerald),
        );
    });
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

fn tab_context_cue(
    state: &RadarUiState,
    snapshot: &SystemSnapshot,
    stats: &SnapshotStats,
) -> String {
    match state.active_tab {
        UiTab::Processes => {
            if state.view_mode == ViewMode::ProcessTree {
                "Process Tree · Subtree RAM".to_string()
            } else {
                let col = match state.process_sort {
                    ProcessSortKey::Relevance => "Relevance",
                    ProcessSortKey::Process => "Name",
                    ProcessSortKey::Cwd => "Folder",
                    ProcessSortKey::Ports => "Ports",
                    ProcessSortKey::Memory => "Memory",
                    ProcessSortKey::Cpu => "CPU",
                };
                let dir = if state.filter.sort_descending {
                    "↓"
                } else {
                    "↑"
                };
                format!("Sorted by {col} {dir}")
            }
        }
        UiTab::Ports => {
            let col = match state.port_sort {
                PortSortKey::Port => "Port",
                PortSortKey::Bind => "Bind",
                PortSortKey::Process => "Process",
                PortSortKey::Origin => "Origin",
                PortSortKey::Pid => "PID",
                PortSortKey::Memory => "Memory",
            };
            let dir = if state.port_sort_descending {
                "↓"
            } else {
                "↑"
            };
            format!("Sorted by {col} {dir}")
        }
        UiTab::WslAndContainers => match &snapshot.wsl_status {
            WslHostStatus::Active { .. } => {
                if stats.total_containers > 0 {
                    format!(
                        "{} running · {} containers",
                        stats.running_containers, stats.total_containers
                    )
                } else {
                    "WSL2 live telemetry".to_string()
                }
            }
            WslHostStatus::Sleeping => "Zero-Wake · 0 wsl.exe calls".to_string(),
            WslHostStatus::Unavailable => "WSL2 unavailable".to_string(),
            WslHostStatus::Error { .. } => "WSL bridge warning".to_string(),
        },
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
            let filtered =
                !state.filter.query.trim().is_empty() || state.quick_filter != QuickFilter::All;
            if filtered {
                format!(
                    "Showing {} matching processes · {} dev total",
                    tab_counts.processes, stats.visible_dev_processes
                )
            } else if state.filter.show_system {
                format!(
                    "Showing {} processes · {} Windows system shown",
                    tab_counts.processes, stats.hidden_system_processes
                )
            } else {
                format!(
                    "Showing {} dev processes · {} Windows system hidden",
                    tab_counts.processes, stats.hidden_system_processes
                )
            }
        }
        UiTab::Ports => format!(
            "Showing {} listening ports · {} dev processes",
            tab_counts.ports, stats.visible_dev_processes
        ),
        UiTab::WslAndContainers => match &snapshot.wsl_status {
            WslHostStatus::Active { running_distros } => {
                let distros = running_distros.len().max(1);
                let distro_word = if distros == 1 { "distro" } else { "distros" };
                format!(
                    "WSL2 active ({distros} {distro_word}) · {} containers · {} Linux processes",
                    stats.total_containers, stats.wsl_processes
                )
            }
            WslHostStatus::Sleeping => {
                "Zero-Wake Mode active · vmmemWSL idle (0 wsl.exe calls)".to_string()
            }
            WslHostStatus::Unavailable => "WSL2 is unavailable on this host".to_string(),
            WslHostStatus::Error { .. } => {
                "WSL2 telemetry warning · press F5 to retry".to_string()
            }
        },
    }
}

fn dot_sep(ui: &mut Ui, p: &RadarPalette) {
    ui.label(RichText::new("·").size(11.0).color(p.text_muted));
}

fn vertical_divider(ui: &mut Ui, height: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(1.0, height), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().line_segment(
            [
                Pos2::new(rect.center().x, rect.top()),
                Pos2::new(rect.center().x, rect.bottom()),
            ],
            Stroke::new(1.0_f32, color),
        );
    }
}

fn footer_keycap(ui: &mut Ui, label: &str, p: &RadarPalette) {
    let font = FontId::new(9.8, FontFamily::Monospace);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, p.text_secondary);
    let desired = Vec2::new((galley.size().x + 8.0).ceil(), 16.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());

    if ui.is_rect_visible(rect) {
        let bg = if p.dark_mode {
            p.bg_recessed
        } else {
            p.surface_raised
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(4),
            bg,
            Stroke::new(1.0_f32, p.border_subtle),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, p.text_secondary);
    }
}

/// Render one `[key] Label` shortcut legend entry inside a `right_to_left` footer strip.
fn footer_shortcut_item(ui: &mut Ui, key: &str, label: &str, p: &RadarPalette) {
    let key_font = FontId::new(9.8, FontFamily::Monospace);
    let label_font = FontId::new(10.6, FontFamily::Proportional);
    let key_galley = ui
        .painter()
        .layout_no_wrap(key.to_string(), key_font, p.text_secondary);
    let label_galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), label_font, p.text_muted);

    let key_w = (key_galley.size().x + 8.0).ceil();
    let gap = 4.0;
    let total_w = key_w + gap + label_galley.size().x;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total_w, 16.0), Sense::hover());

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let key_rect = Rect::from_min_size(rect.min, Vec2::new(key_w, 16.0));
        let key_bg = if p.dark_mode {
            p.bg_recessed
        } else {
            p.surface_raised
        };
        painter.rect(
            key_rect,
            CornerRadius::same(4),
            key_bg,
            Stroke::new(1.0_f32, p.border_subtle),
            StrokeKind::Inside,
        );
        painter.galley(
            key_rect.center() - key_galley.size() * 0.5,
            key_galley,
            p.text_secondary,
        );
        painter.galley(
            Pos2::new(
                key_rect.right() + gap,
                rect.center().y - label_galley.size().y * 0.5,
            ),
            label_galley,
            p.text_muted,
        );
    }
}

fn render_theme_toggle_button(ui: &mut Ui, dark_mode: bool, p: &RadarPalette) -> Response {
    let desired = Vec2::new(26.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fill = if hovered {
            p.bg_row_hover
        } else if p.dark_mode {
            p.bg_recessed
        } else {
            p.surface_raised
        };
        let border = if hovered {
            p.border_focus
        } else {
            p.border_subtle
        };
        let icon_color = if hovered {
            if dark_mode {
                p.amber
            } else {
                p.accent_indigo
            }
        } else {
            p.text_secondary
        };

        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            fill,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(13.0));
        paint_theme_icon(ui, icon_rect, dark_mode, icon_color);
    }

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if dark_mode {
            "Switch to Daylight Light theme"
        } else {
            "Switch to Obsidian Dark theme"
        })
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
        (p.bg_chip, p.border_subtle, p.text_secondary)
    };

    let font = FontId::new(11.1, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(label, font, fg);
    let desired = Vec2::new((galley.size().x + 24.0).ceil(), 22.0);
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
                .circle_filled(dot_pos, 4.3, dot_color.linear_multiply(0.30));
        }
        ui.painter().circle_filled(dot_pos, 2.7, dot_color);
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

/// Refined `Show System` switch pill with clear visual ON/OFF mini-switch and semantic tint.
fn render_show_system_toggle(ui: &mut Ui, show_system: bool, p: &RadarPalette) -> Response {
    let (bg, border, fg) = if show_system {
        p.pill_colors(p.amber)
    } else {
        (p.bg_chip, p.border_subtle, p.text_secondary)
    };

    let label = "Show System";
    let font = FontId::new(11.5, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let switch_w = 20.0_f32;
    let switch_h = 11.0_f32;
    let desired = Vec2::new((galley.size().x + switch_w + 22.0).ceil(), 26.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fill = if hovered {
            blend(bg, if show_system { p.amber } else { p.accent_sky }, 0.14)
        } else {
            bg
        };
        let stroke_col = if hovered {
            if show_system {
                p.amber
            } else {
                p.border_focus
            }
        } else {
            border
        };

        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(6),
            fill,
            Stroke::new(1.0_f32, stroke_col),
            StrokeKind::Inside,
        );

        // Mini switch track + thumb
        let track_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 8.0, rect.center().y - switch_h * 0.5),
            Vec2::new(switch_w, switch_h),
        );
        let track_fill = if show_system { p.amber } else { p.track_bg };
        painter.rect_filled(track_rect, CornerRadius::same(6), track_fill);

        let thumb_r = 3.6_f32;
        let thumb_x = if show_system {
            track_rect.right() - thumb_r - 2.0
        } else {
            track_rect.left() + thumb_r + 2.0
        };
        let thumb_color = if show_system {
            Color32::WHITE
        } else {
            p.text_muted
        };
        painter.circle_filled(Pos2::new(thumb_x, track_rect.center().y), thumb_r, thumb_color);

        painter.galley(
            Pos2::new(
                track_rect.right() + 7.0,
                rect.center().y - galley.size().y * 0.5,
            ),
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
    let flat_selected = *mode == ViewMode::FlatList;
    let tree_selected = *mode == ViewMode::ProcessTree;

    let active_fg = p.text_primary;
    let flat_fg = if flat_selected {
        active_fg
    } else {
        p.text_muted
    };
    let tree_fg = if tree_selected {
        active_fg
    } else {
        p.text_muted
    };

    let flat_galley = ui
        .painter()
        .layout_no_wrap("Flat".to_string(), font.clone(), flat_fg);
    let tree_galley = ui
        .painter()
        .layout_no_wrap("Tree".to_string(), font, tree_fg);

    let flat_w = (flat_galley.size().x + 16.0).ceil();
    let tree_w = (tree_galley.size().x + 16.0).ceil();
    let pad = 2.5_f32;
    let gap = 2.0_f32;
    let total_w = (pad * 2.0 + flat_w + gap + tree_w).ceil();
    let total_h = 26.0_f32;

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
        let track_fill = if p.dark_mode {
            p.bg_recessed
        } else {
            p.surface_raised
        };
        painter.rect(
            outer_rect,
            CornerRadius::same(6),
            track_fill,
            Stroke::new(1.0_f32, p.border_subtle),
            StrokeKind::Inside,
        );

        let active_pill_fill = if p.dark_mode {
            p.bg_chip_active
        } else {
            p.bg_elevated
        };
        let active_pill_border = if p.dark_mode {
            blend(p.border_strong, p.accent_sky, 0.35)
        } else {
            p.border
        };

        // Flat segment
        if flat_selected {
            painter.rect(
                flat_rect,
                CornerRadius::same(4),
                active_pill_fill,
                Stroke::new(1.0_f32, active_pill_border),
                StrokeKind::Inside,
            );
        } else if flat_resp.hovered() {
            painter.rect_filled(flat_rect, CornerRadius::same(4), p.bg_row_hover);
        }
        painter.galley(
            flat_rect.center() - flat_galley.size() * 0.5,
            flat_galley,
            flat_fg,
        );

        // Tree segment
        if tree_selected {
            painter.rect(
                tree_rect,
                CornerRadius::same(4),
                active_pill_fill,
                Stroke::new(1.0_f32, active_pill_border),
                StrokeKind::Inside,
            );
        } else if tree_resp.hovered() {
            painter.rect_filled(tree_rect, CornerRadius::same(4), p.bg_row_hover);
        }
        painter.galley(
            tree_rect.center() - tree_galley.size() * 0.5,
            tree_galley,
            tree_fg,
        );
    }
}

fn render_live_pause_toggle(ui: &mut Ui, paused: bool, p: &RadarPalette) -> Response {
    let (label, dot_col, accent) = if paused {
        ("Paused", p.amber, p.amber)
    } else {
        ("Live", p.emerald, p.emerald)
    };
    let (bg, border, fg) = if paused {
        p.pill_colors(accent)
    } else {
        (p.bg_chip, p.border_subtle, p.text_primary)
    };

    let font = FontId::new(11.5, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let desired = Vec2::new((galley.size().x + 26.0).ceil(), 26.0);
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
                .circle_filled(dot_pos, 4.3, dot_col.linear_multiply(0.28));
        }
        ui.painter().circle_filled(dot_pos, 2.7, dot_col);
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

/// Crisp `Refresh` button with vector circular-arrow icon and label.
fn render_refresh_button(ui: &mut Ui, p: &RadarPalette) -> Response {
    let font = FontId::new(11.5, FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap("Refresh".to_string(), font, p.text_primary);
    let icon_w = 12.0_f32;
    let desired = Vec2::new((galley.size().x + icon_w + 22.0).ceil(), 26.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let pressed = response.is_pointer_button_down_on();
        let fill = if pressed {
            p.bg_chip_active
        } else if hovered {
            p.bg_row_hover
        } else {
            p.bg_chip
        };
        let border = if hovered {
            p.border_focus
        } else {
            p.border_subtle
        };
        let icon_col = if hovered {
            p.accent_sky
        } else {
            p.text_secondary
        };

        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            fill,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );

        let icon_center = Pos2::new(rect.left() + 13.5, rect.center().y);
        paint_refresh_icon(ui, icon_center, 4.4, icon_col);

        ui.painter().galley(
            Pos2::new(rect.left() + 23.0, rect.center().y - galley.size().y * 0.5),
            galley,
            p.text_primary,
        );
    }

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Refresh snapshot now (F5 / Ctrl+R)")
}

/// Paint a crisp minimalist circular refresh arrow centered at `center`.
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
    painter.add(Shape::line(pts, Stroke::new(1.35_f32, color)));

    // Arrowhead at the leading top-right tip pointing clockwise toward the open gap
    let tip = Pos2::new(
        center.x + radius * end_angle.cos(),
        center.y + radius * end_angle.sin(),
    );
    let wing_a = Pos2::new(tip.x - 3.2, tip.y - 0.3);
    let wing_b = Pos2::new(tip.x + 0.3, tip.y - 3.2);
    painter.line_segment([tip, wing_a], Stroke::new(1.35_f32, color));
    painter.line_segment([tip, wing_b], Stroke::new(1.35_f32, color));
}

/// Fixed-height Raycast-style command search input filling the remaining width in Row 2.
fn render_search_box(ui: &mut Ui, state: &mut RadarUiState, width: f32, p: &RadarPalette) {
    let id = search_input_id();
    let is_focused = ui.ctx().memory(|m| m.has_focus(id));
    let box_w = width.max(160.0);
    let box_h = 26.0;

    let (outer_rect, outer_resp) = ui.allocate_exact_size(Vec2::new(box_w, box_h), Sense::hover());
    if ui.is_rect_visible(outer_rect) {
        let painter = ui.painter();
        let bg = if p.dark_mode {
            p.bg_recessed
        } else {
            p.surface_raised
        };

        // Crisp focus halo when search input has keyboard focus
        if is_focused {
            let halo = Color32::from_rgba_unmultiplied(
                p.border_focus.r(),
                p.border_focus.g(),
                p.border_focus.b(),
                if p.dark_mode { 52 } else { 38 },
            );
            painter.rect_stroke(
                outer_rect.expand(1.0),
                CornerRadius::same(8),
                Stroke::new(2.0_f32, halo),
                StrokeKind::Inside,
            );
        }

        let border_col = if is_focused {
            p.border_focus
        } else if outer_resp.hovered() {
            p.border_strong
        } else {
            p.border_subtle
        };
        painter.rect(
            outer_rect,
            CornerRadius::same(7),
            bg,
            Stroke::new(if is_focused { 1.25_f32 } else { 1.0_f32 }, border_col),
            StrokeKind::Inside,
        );
    }

    let inner_rect = Rect::from_min_max(
        Pos2::new(outer_rect.left() + 9.0, outer_rect.top() + 2.0),
        Pos2::new(outer_rect.right() - 7.0, outer_rect.bottom() - 2.0),
    );
    let mut child_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child_ui.spacing_mut().item_spacing.x = 6.0;

    paint_search_icon(
        &mut child_ui,
        13.5,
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
        .margin(Margin::ZERO)
        .font(FontId::new(12.2, FontFamily::Proportional))
        .desired_width(edit_w)
        .hint_text(
            RichText::new("Search processes, :port, pid:, cwd, wsl:...")
                .size(12.0)
                .color(p.text_muted),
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
                let (clear_rect, clear_resp) =
                    ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                if ui.is_rect_visible(clear_rect) {
                    if clear_resp.hovered() {
                        ui.painter().rect_filled(
                            clear_rect,
                            CornerRadius::same(4),
                            p.bg_row_hover,
                        );
                    }
                    ui.painter().text(
                        clear_rect.center(),
                        Align2::CENTER_CENTER,
                        "×",
                        FontId::new(13.0, FontFamily::Proportional),
                        if clear_resp.hovered() {
                            p.text_primary
                        } else {
                            p.text_secondary
                        },
                    );
                }
                if clear_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Clear search (Esc)")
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
    let badge_font = FontId::new(10.3, FontFamily::Monospace);
    let (pill_bg, _, pill_fg) = p.pill_colors(accent);
    let badge_fg = if active { pill_fg } else { p.text_muted };
    let badge_galley = ui
        .painter()
        .layout_no_wrap(badge.to_string(), badge_font, badge_fg);

    let badge_w = (badge_galley.size().x + 11.0).ceil();
    let total_w = (19.0 + label_galley.size().x + 7.0 + badge_w + 11.0).ceil();
    let desired = Vec2::new(total_w, 30.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() && !active {
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(rect.left(), rect.top() + 3.0),
                    Pos2::new(rect.right(), rect.bottom() - 3.0),
                ),
                CornerRadius::same(6),
                p.bg_row_hover,
            );
        }

        // Subtle shortcut digit
        painter.text(
            Pos2::new(rect.left() + 8.0, rect.center().y),
            Align2::LEFT_CENTER,
            shortcut,
            FontId::new(10.2, FontFamily::Monospace),
            if active {
                p.text_secondary
            } else {
                p.text_muted
            },
        );

        // Tab title
        let label_x = rect.left() + 19.0;
        painter.galley(
            Pos2::new(label_x, rect.center().y - label_galley.size().y * 0.5),
            label_galley.clone(),
            text_col,
        );

        // Numeric badge pill
        let badge_x = label_x + label_galley.size().x + 7.0;
        let badge_rect = Rect::from_min_size(
            Pos2::new(badge_x, rect.center().y - 8.5),
            Vec2::new(badge_w, 17.0),
        );
        let badge_bg = if active {
            pill_bg
        } else if p.dark_mode {
            p.surface_raised
        } else {
            p.bg_chip
        };
        painter.rect_filled(badge_rect, CornerRadius::same(8), badge_bg);
        painter.galley(
            badge_rect.center() - badge_galley.size() * 0.5,
            badge_galley,
            badge_fg,
        );

        // Crisp 2px active bottom indicator bar
        if active {
            let bar_rect = Rect::from_min_max(
                Pos2::new(rect.left() + 6.0, rect.bottom() - 2.0),
                Pos2::new(rect.right() - 6.0, rect.bottom()),
            );
            painter.rect_filled(bar_rect, CornerRadius::same(1), accent);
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
        let footer_h = screen.bottom() - avail.bottom();
        assert!(
            (98.0..=112.0).contains(&header_h),
            "expected tight header in 98..=112px, got {header_h:.1}px"
        );
        assert!(
            (24.0..=28.0).contains(&footer_h),
            "expected sleek ~26px footer, got {footer_h:.1}px"
        );
        assert!(
            avail.height() >= 640.0,
            "expected central panel height >= 640px, got {:.1}px",
            avail.height()
        );
    }
}
