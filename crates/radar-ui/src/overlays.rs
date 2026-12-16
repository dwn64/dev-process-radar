//! Elevated inline safety confirmation modal for system/protected process kills and
//! polished bottom-right auto-dismissing toast notification stack.

use std::time::Duration;

use egui::{
    Align, Align2, Area, Color32, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Order,
    Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};
use radar_core::{
    is_system_noise, ActionRequest, KillMode, KillScope, ProcessIdentity, ProcessInfo, TrustStatus,
};

use crate::header::FOOTER_HEIGHT;
use crate::theme::{badge_pill, blend, hairline, keycap, RadarPalette};
use crate::ToastNotice;

/// Default auto-dismiss duration for transient toast notifications.
pub const TOAST_TTL_SECS: f64 = 4.5;

/// Pending safety confirmation dialog state when the user requests terminating a
/// system-noise, protected (PPL), or critical process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingKillConfirm {
    pub target: ProcessIdentity,
    pub display_title: String,
    pub exe_name: String,
    pub trust: TrustStatus,
    pub mode: KillMode,
    pub scope: KillScope,
    pub descendant_count: usize,
    pub is_protected: bool,
}

impl PendingKillConfirm {
    pub fn from_process(
        proc: &ProcessInfo,
        mode: KillMode,
        scope: KillScope,
        descendant_count: usize,
    ) -> Self {
        Self {
            target: proc.identity(),
            display_title: proc.display_title().to_string(),
            exe_name: proc.name.clone(),
            trust: proc.trust,
            mode,
            scope,
            descendant_count,
            is_protected: proc.trust == TrustStatus::Protected || proc.access_denied,
        }
    }

    pub fn action_summary(&self) -> String {
        match (self.mode, self.scope) {
            (KillMode::Graceful, KillScope::Single) => "Graceful Close (single process)".into(),
            (KillMode::Force, KillScope::Single) => "Force Kill (single process)".into(),
            (KillMode::Graceful, KillScope::ProcessTree) => {
                let total = self.descendant_count + 1;
                format!("Graceful Close Process Tree ({total} process(es))")
            }
            (KillMode::Force, KillScope::ProcessTree) => {
                let total = self.descendant_count + 1;
                format!("Force Kill Process Tree ({total} process(es))")
            }
        }
    }
}

/// Returns `true` if terminating `proc` should prompt for inline safety confirmation
/// rather than executing immediately on a single click.
pub fn requires_kill_confirmation(proc: &ProcessInfo) -> bool {
    is_system_noise(proc)
        || proc.trust == TrustStatus::Protected
        || proc.access_denied
        || proc.pid <= 4
}

/// Timestamped entry inside the bottom-right toast stack.
#[derive(Debug, Clone)]
pub struct TimedToast {
    pub id: u64,
    pub notice: ToastNotice,
    /// `egui` input time when this toast was first shown (`None` until first frame).
    pub shown_at_secs: Option<f64>,
}

/// Render the elevated inline safety confirmation modal if a system/protected kill is pending.
pub fn show_kill_confirm_overlay(
    ctx: &egui::Context,
    pending: &mut Option<PendingKillConfirm>,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let Some(confirm) = pending.clone() else {
        return;
    };

    let mut dismiss = false;
    let mut execute = false;

    // Soft translucent backdrop dim across the viewport
    let screen = ctx.content_rect();
    Area::new(Id::new("radar_confirm_scrim"))
        .fixed_pos(screen.min)
        .order(Order::Middle)
        .interactable(true)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_black_alpha(if p.dark_mode { 156 } else { 78 }),
            );
            if resp.clicked() {
                dismiss = true;
            }
        });

    let accent = if confirm.is_protected || confirm.mode == KillMode::Force {
        p.rose
    } else {
        p.amber
    };

    Area::new(Id::new("radar_confirm_dialog"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .order(Order::Foreground)
        .show(ctx, |ui| {
            let card_resp = egui::Frame::NONE
                .fill(p.bg_elevated)
                .stroke(Stroke::new(1.0_f32, p.border_strong))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin {
                    left: 18,
                    right: 18,
                    top: 18,
                    bottom: 16,
                })
                .shadow(ctx.style().visuals.window_shadow)
                .show(ui, |ui| {
                    ui.set_width(436.0);

                    // Header: warning vector emblem + title + classification badge
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        paint_warning_emblem(ui, accent, p);

                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.label(
                                RichText::new("Confirm Process Termination")
                                    .size(14.5)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                badge_pill(
                                    ui,
                                    if confirm.is_protected {
                                        "PROTECTED PROCESS"
                                    } else {
                                        "SYSTEM PROCESS"
                                    },
                                    accent,
                                    p,
                                    true,
                                );
                                ui.label(
                                    RichText::new(confirm.target.origin.to_string())
                                        .size(11.2)
                                        .color(p.text_muted),
                                );
                            });
                        });
                    });

                    ui.add_space(12.0);

                    // Process context & impact summary well
                    egui::Frame::NONE
                        .fill(p.surface_raised)
                        .stroke(Stroke::new(1.0_f32, p.border_subtle))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());

                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&confirm.display_title)
                                        .strong()
                                        .size(13.0)
                                        .color(p.text_primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!("PID {}", confirm.target.pid))
                                            .monospace()
                                            .size(11.4)
                                            .color(p.text_secondary),
                                    );
                                });
                            });

                            ui.add_space(4.0);

                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(
                                    RichText::new(&confirm.exe_name)
                                        .monospace()
                                        .size(11.2)
                                        .color(p.text_muted),
                                );
                                ui.label(RichText::new("·").size(11.0).color(p.text_muted));
                                let (trust_label, trust_color) = if confirm.target.origin.is_wsl()
                                    && confirm.trust == TrustStatus::Unknown
                                {
                                    ("WSL / Linux".to_string(), p.teal)
                                } else {
                                    (confirm.trust.to_string(), p.trust_color(confirm.trust))
                                };
                                badge_pill(ui, &trust_label, trust_color, p, false);
                            });

                            ui.add_space(8.0);
                            hairline(ui, p.border_subtle);
                            ui.add_space(8.0);

                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(
                                    RichText::new("Impact:")
                                        .size(11.4)
                                        .color(p.text_muted),
                                );
                                ui.label(
                                    RichText::new(confirm.action_summary())
                                        .size(11.6)
                                        .strong()
                                        .color(accent),
                                );
                            });
                        });

                    ui.add_space(10.0);

                    let warning = if confirm.is_protected {
                        "This process is marked Protected (PPL) or elevated. Windows will likely deny termination, and interrupting critical OS services may cause instability."
                    } else {
                        "This process is classified as an OS system process. Terminating it may disrupt desktop sessions, networking, or background services."
                    };
                    ui.label(RichText::new(warning).size(11.8).color(p.text_secondary));

                    ui.add_space(14.0);
                    hairline(ui, p.border_subtle);
                    ui.add_space(12.0);

                    // Footer button hierarchy: quiet Esc hint on left, Cancel + Danger CTA on right
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 28.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            keycap(ui, "Esc", p);
                            ui.label(
                                RichText::new("to cancel")
                                    .size(10.8)
                                    .color(p.text_muted),
                            );

                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 28.0),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let confirm_label = match confirm.scope {
                                        KillScope::ProcessTree => "Confirm Kill Tree",
                                        KillScope::Single => "Confirm Kill",
                                    };
                                    if modal_primary_danger_button(ui, confirm_label, p).clicked() {
                                        execute = true;
                                    }
                                    if modal_secondary_button(ui, "Cancel", p).clicked() {
                                        dismiss = true;
                                    }
                                },
                            );
                        },
                    );
                });

            // Crisp 3px top warning accent stripe inset cleanly along the card top edge
            let r = card_resp.response.rect;
            let stripe = Rect::from_min_max(
                Pos2::new(r.left() + 14.0, r.top() + 1.0),
                Pos2::new(r.right() - 14.0, r.top() + 4.0),
            );
            ui.painter()
                .rect_filled(stripe, CornerRadius::same(2), accent);
        });

    if execute {
        actions.push(ActionRequest::KillProcess {
            target: confirm.target,
            mode: confirm.mode,
            scope: confirm.scope,
        });
        *pending = None;
    } else if dismiss {
        *pending = None;
    }
}

/// Update auto-dismiss timers and render the polished bottom-right toast stack,
/// anchored cleanly ABOVE the 26px bottom status footer so it never overlaps it.
pub fn show_toast_stack(
    ctx: &egui::Context,
    toasts: &mut Vec<TimedToast>,
    p: &RadarPalette,
) {
    if toasts.is_empty() {
        return;
    }

    let now = ctx.input(|i| i.time);
    for t in toasts.iter_mut() {
        if t.shown_at_secs.is_none() {
            t.shown_at_secs = Some(now);
        }
    }

    // Auto-dismiss expired toasts
    toasts.retain(|t| {
        let start = t.shown_at_secs.unwrap_or(now);
        (now - start) < TOAST_TTL_SECS
    });

    if toasts.is_empty() {
        return;
    }

    // Schedule gentle wakeup so toasts disappear cleanly even while idle
    ctx.request_repaint_after(Duration::from_millis(250));

    let mut dismiss_id: Option<u64> = None;

    // Anchor cleanly above the 26px bottom footer with 12px vertical clearance
    let bottom_clearance = -(FOOTER_HEIGHT + 12.0);
    Area::new(Id::new("radar_toast_stack"))
        .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-16.0, bottom_clearance))
        .order(Order::Foreground)
        .show(ctx, |ui| {
            ui.set_max_width(376.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 7.0;
                // Show up to the 4 most recent toasts
                let start_idx = toasts.len().saturating_sub(4);
                for toast in &toasts[start_idx..] {
                    let accent = if toast.notice.ok { p.emerald } else { p.rose };
                    let card_bg =
                        blend(p.bg_elevated, accent, if p.dark_mode { 0.05 } else { 0.03 });
                    let border = blend(p.border_strong, accent, if p.dark_mode { 0.28 } else { 0.22 });

                    let frame_resp = egui::Frame::NONE
                        .fill(card_bg)
                        .stroke(Stroke::new(1.0_f32, border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin {
                            left: 14,
                            right: 10,
                            top: 9,
                            bottom: 9,
                        })
                        .shadow(ctx.style().visuals.popup_shadow)
                        .show(ui, |ui| {
                            ui.set_min_width(252.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;

                                paint_toast_status_icon(ui, toast.notice.ok, accent, p);

                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&toast.notice.message)
                                            .size(12.0)
                                            .color(p.text_primary),
                                    )
                                    .wrap(),
                                );

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let (btn_rect, btn_resp) =
                                        ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                                    if ui.is_rect_visible(btn_rect) {
                                        if btn_resp.hovered() {
                                            ui.painter().rect_filled(
                                                btn_rect,
                                                CornerRadius::same(4),
                                                p.bg_row_hover,
                                            );
                                        }
                                        ui.painter().text(
                                            btn_rect.center(),
                                            Align2::CENTER_CENTER,
                                            "×",
                                            FontId::new(13.0, FontFamily::Proportional),
                                            if btn_resp.hovered() {
                                                p.text_primary
                                            } else {
                                                p.text_muted
                                            },
                                        );
                                    }
                                    if btn_resp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text("Dismiss")
                                        .clicked()
                                    {
                                        dismiss_id = Some(toast.id);
                                    }
                                });
                            });
                        });

                    // Crisp 3px left semantic accent bar
                    let r = frame_resp.response.rect;
                    let stripe = Rect::from_min_max(
                        Pos2::new(r.left() + 1.0, r.top() + 5.0),
                        Pos2::new(r.left() + 4.0, r.bottom() - 5.0),
                    );
                    ui.painter().rect(
                        stripe,
                        CornerRadius::same(2),
                        accent,
                        Stroke::NONE,
                        StrokeKind::Inside,
                    );
                }
            });
        });

    if let Some(id) = dismiss_id {
        toasts.retain(|t| t.id != id);
    }
}

/// Paint a crisp 32x32 vector warning emblem for the confirmation modal header.
fn paint_warning_emblem(ui: &mut Ui, accent: Color32, p: &RadarPalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let fill = blend(p.bg_elevated, accent, if p.dark_mode { 0.16 } else { 0.11 });
    let border = blend(p.bg_elevated, accent, if p.dark_mode { 0.42 } else { 0.34 });
    painter.rect(
        rect,
        CornerRadius::same(8),
        fill,
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );

    let c = rect.center();
    let tri = vec![
        Pos2::new(c.x, c.y - 7.5),
        Pos2::new(c.x + 7.5, c.y + 6.0),
        Pos2::new(c.x - 7.5, c.y + 6.0),
    ];
    painter.add(Shape::closed_line(tri, Stroke::new(1.5_f32, accent)));
    painter.line_segment(
        [Pos2::new(c.x, c.y - 2.2), Pos2::new(c.x, c.y + 1.8)],
        Stroke::new(1.6_f32, accent),
    );
    painter.circle_filled(Pos2::new(c.x, c.y + 4.0), 1.0, accent);
}

/// Paint a crisp 16x16 semantic check / alert icon for toast notifications.
fn paint_toast_status_icon(ui: &mut Ui, ok: bool, accent: Color32, p: &RadarPalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let c = rect.center();
    let disc = blend(p.bg_elevated, accent, if p.dark_mode { 0.20 } else { 0.14 });
    painter.circle_filled(c, 7.5, disc);

    if ok {
        let pts = vec![
            Pos2::new(c.x - 3.2, c.y + 0.2),
            Pos2::new(c.x - 0.8, c.y + 2.6),
            Pos2::new(c.x + 3.5, c.y - 2.4),
        ];
        painter.add(Shape::line(pts, Stroke::new(1.6_f32, accent)));
    } else {
        painter.line_segment(
            [Pos2::new(c.x, c.y - 3.2), Pos2::new(c.x, c.y + 0.8)],
            Stroke::new(1.6_f32, accent),
        );
        painter.circle_filled(Pos2::new(c.x, c.y + 3.1), 1.0, accent);
    }
}

fn modal_secondary_button(ui: &mut Ui, label: &str, p: &RadarPalette) -> Response {
    let font = FontId::new(12.0, FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, p.text_primary);
    let desired = Vec2::new((galley.size().x + 22.0).max(74.0), 28.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fill = if hovered { p.bg_row_hover } else { p.bg_chip };
        let border = if hovered { p.border_focus } else { p.border };
        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            fill,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, p.text_primary);
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn modal_primary_danger_button(ui: &mut Ui, label: &str, p: &RadarPalette) -> Response {
    let font = FontId::new(12.0, FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, Color32::WHITE);
    let desired = Vec2::new((galley.size().x + 24.0).max(108.0), 28.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let pressed = response.is_pointer_button_down_on();
        let fill = if pressed {
            blend(p.rose, Color32::BLACK, 0.14)
        } else if hovered {
            blend(p.rose, Color32::WHITE, 0.12)
        } else {
            p.rose
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            fill,
            Stroke::new(1.0_f32, fill),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, Color32::WHITE);
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;
    use radar_core::DemoDataProvider;

    #[test]
    fn confirm_modal_and_toast_stack_render_cleanly_above_footer() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let sys_proc = snap
            .all_processes()
            .into_iter()
            .find(|p| is_system_noise(p))
            .expect("demo has system process");

        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));

        for dark_mode in [true, false] {
            let p = RadarPalette::for_mode(dark_mode);
            let mut pending = Some(PendingKillConfirm::from_process(
                sys_proc,
                KillMode::Force,
                KillScope::ProcessTree,
                2,
            ));
            let mut toasts = vec![
                TimedToast {
                    id: 1,
                    notice: ToastNotice {
                        ok: true,
                        message: "Terminated process cleanly".into(),
                    },
                    shown_at_secs: None,
                },
                TimedToast {
                    id: 2,
                    notice: ToastNotice {
                        ok: false,
                        message: "Access denied for protected process".into(),
                    },
                    shown_at_secs: None,
                },
            ];
            let mut actions = Vec::new();
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                show_kill_confirm_overlay(ctx, &mut pending, &mut actions, &p);
                show_toast_stack(ctx, &mut toasts, &p);
            });
            assert!(pending.is_some());
            assert_eq!(toasts.len(), 2);
            assert!(actions.is_empty());
        }
    }
}
