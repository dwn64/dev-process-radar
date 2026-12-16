//! Inline safety confirmation modal for system/protected process kills and
//! bottom-right auto-dismissing toast notification stack.

use std::time::Duration;

use egui::{
    Align, Align2, Area, Color32, CornerRadius, Id, Layout, Margin, Order, Pos2, Rect, RichText,
    Stroke, StrokeKind, Vec2,
};
use radar_core::{
    is_system_noise, ActionRequest, KillMode, KillScope, ProcessIdentity, ProcessInfo, TrustStatus,
};

use crate::theme::{
    action_button, badge_pill, blend, paint_status_dot, subtle_button, RadarPalette,
};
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

/// Render the inline safety confirmation dialog if a system/protected kill is pending.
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

    // Subtle modal scrim across the viewport
    let screen = ctx.content_rect();
    Area::new(Id::new("radar_confirm_scrim"))
        .fixed_pos(screen.min)
        .order(Order::Middle)
        .interactable(true)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
            ui.painter().rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_black_alpha(if p.dark_mode { 145 } else { 70 }),
            );
            if resp.clicked() {
                dismiss = true;
            }
        });

    Area::new(Id::new("radar_confirm_dialog"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .order(Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(p.bg_elevated)
                .stroke(Stroke::new(1.2_f32, p.rose))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(16))
                .shadow(ctx.style().visuals.window_shadow)
                .show(ui, |ui| {
                    ui.set_width(430.0);

                    ui.horizontal(|ui| {
                        badge_pill(
                            ui,
                            if confirm.is_protected {
                                "PROTECTED PROCESS"
                            } else {
                                "SYSTEM PROCESS"
                            },
                            p.rose,
                            p,
                            true,
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Confirm Termination")
                                .size(14.0)
                                .strong()
                                .color(p.text_primary),
                        );
                    });

                    ui.add_space(10.0);

                    // Target process summary box
                    egui::Frame::NONE
                        .fill(p.bg_recessed)
                        .stroke(Stroke::new(1.0_f32, p.border_subtle))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&confirm.display_title)
                                        .strong()
                                        .size(13.0)
                                        .color(p.text_primary),
                                );
                                ui.label(
                                    RichText::new(format!("PID {}", confirm.target.pid))
                                        .monospace()
                                        .size(11.6)
                                        .color(p.text_secondary),
                                );
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&confirm.exe_name)
                                        .monospace()
                                        .size(11.2)
                                        .color(p.text_muted),
                                );
                                ui.label(RichText::new("·").color(p.text_muted));
                                ui.label(
                                    RichText::new(confirm.target.origin.to_string())
                                        .size(11.2)
                                        .color(p.text_secondary),
                                );
                                ui.label(RichText::new("·").color(p.text_muted));
                                badge_pill(
                                    ui,
                                    &confirm.trust.to_string(),
                                    p.trust_color(confirm.trust),
                                    p,
                                    false,
                                );
                            });
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(format!("Action: {}", confirm.action_summary()))
                                    .size(11.5)
                                    .color(p.amber),
                            );
                        });

                    ui.add_space(8.0);
                    let warning = if confirm.is_protected {
                        "This process is marked Protected (PPL) or elevated. Windows will likely deny termination, and interrupting critical OS services may cause instability."
                    } else {
                        "This process is classified as an OS system process. Terminating it may disrupt desktop sessions, networking, or background services."
                    };
                    ui.label(RichText::new(warning).size(11.8).color(p.text_secondary));

                    ui.add_space(12.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 26.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            if action_button(ui, "Confirm Kill", p.rose, true, p).clicked() {
                                execute = true;
                            }
                            ui.add_space(6.0);
                            if subtle_button(ui, "Cancel (Esc)", false, p).clicked() {
                                dismiss = true;
                            }
                        },
                    );
                });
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

/// Update auto-dismiss timers and render the bottom-right toast stack.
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

    Area::new(Id::new("radar_toast_stack"))
        .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-16.0, -16.0))
        .order(Order::Foreground)
        .show(ctx, |ui| {
            ui.set_max_width(370.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                // Show up to the 4 most recent toasts
                let start_idx = toasts.len().saturating_sub(4);
                for toast in &toasts[start_idx..] {
                    let accent = if toast.notice.ok { p.emerald } else { p.rose };
                    let card_bg = blend(p.bg_elevated, accent, if p.dark_mode { 0.08 } else { 0.05 });
                    let border = blend(p.border, accent, 0.45);

                    let frame_resp = egui::Frame::NONE
                        .fill(card_bg)
                        .stroke(Stroke::new(1.0_f32, border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin {
                            left: 12,
                            right: 8,
                            top: 8,
                            bottom: 8,
                        })
                        .shadow(ctx.style().visuals.popup_shadow)
                        .show(ui, |ui| {
                            ui.set_min_width(240.0);
                            ui.horizontal(|ui| {
                                paint_status_dot(ui, accent, true);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&toast.notice.message)
                                            .size(12.0)
                                            .color(p.text_primary),
                                    )
                                    .wrap(),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("×")
                                                    .size(13.0)
                                                    .color(p.text_muted),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_text("Dismiss")
                                        .clicked()
                                    {
                                        dismiss_id = Some(toast.id);
                                    }
                                });
                            });
                        });

                    // Left accent stripe painted cleanly over the card edge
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
