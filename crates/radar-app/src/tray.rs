//! Cross-platform helpers for translating configured hotkeys to Win32 virtual keys
//! and building zero-easing instant mouse wheel bursts for `egui`.

use crate::cli::HotkeyKey;

/// Vertical/horizontal point delta applied per standard Win32 mouse wheel detent (120 units).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub const WHEEL_NOTCH_PT: f32 = 72.0;

// Strictly below egui's 8.0pt smooth-scroll threshold so every wheel event moves immediately
// in a single frame with zero exponential smoothing frames.
const MAX_INSTANT_WHEEL_CHUNK_PT: f32 = 7.5;
const MAX_WHEEL_CHUNKS: usize = 256;
const MAX_SINGLE_WHEEL_BURST_PT: f32 = 864.0; // <= 116 sub-8pt chunks, preserving invariant
const MAX_QUEUED_WHEEL_EVENTS: usize = 1024;

/// Split a mouse wheel delta into sub-8pt `MouseWheelUnit::Point` events in the same frame so
/// `egui` applies the entire scroll offset immediately without smooth-scroll easing.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn push_instant_wheel_events(
    events: &mut Vec<egui::Event>,
    delta: egui::Vec2,
    modifiers: egui::Modifiers,
) {
    if !delta.x.is_finite() || !delta.y.is_finite() {
        return;
    }
    let len = delta.length();
    if !len.is_finite() || len <= f32::EPSILON {
        return;
    }
    let clamped = if len > MAX_SINGLE_WHEEL_BURST_PT {
        delta * (MAX_SINGLE_WHEEL_BURST_PT / len)
    } else {
        delta
    };
    let clamped_len = clamped.length();
    let steps = ((clamped_len / MAX_INSTANT_WHEEL_CHUNK_PT).ceil() as usize).clamp(1, MAX_WHEEL_CHUNKS);
    let remaining_cap = MAX_QUEUED_WHEEL_EVENTS.saturating_sub(events.len());
    if remaining_cap == 0 {
        return;
    }
    let steps = steps.min(remaining_cap);
    let chunk = clamped / steps as f32;
    if !chunk.x.is_finite() || !chunk.y.is_finite() || chunk.length() >= 8.0 {
        return;
    }
    events.reserve(steps);
    for _ in 0..steps {
        events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: chunk,
            modifiers,
        });
    }
}

/// Safely clamp an initial window width or height against a monitor work area without ever
/// triggering `clamp(min > max)` panics on compact or high-DPI screens (e.g. 1366x768@125%).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn clamp_initial_window_size(desired: i32, min_size: i32, work_size: i32) -> i32 {
    let work = work_size.max(1);
    let eff_min = min_size.max(1).min(work);
    let margin = (work - 32).max(work / 2).max(1);
    let upper = margin.max(eff_min).min(work);
    desired.clamp(eff_min, upper)
}

/// Return the Win32 virtual-key code for a configured hotkey key.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn virtual_key(key: HotkeyKey) -> u32 {
    match key {
        HotkeyKey::Space => 0x20,
        HotkeyKey::Letter(c) => c.to_ascii_uppercase() as u32,
        HotkeyKey::Digit(d) => b'0' as u32 + u32::from(d.min(9)),
        HotkeyKey::Function(n) => 0x70 + u32::from(n.saturating_sub(1).min(23)),
        HotkeyKey::Tab => 0x09,
        HotkeyKey::Enter => 0x0D,
        HotkeyKey::Escape => 0x1B,
        HotkeyKey::Backquote => 0xC0,
        HotkeyKey::Minus => 0xBD,
        HotkeyKey::Equal => 0xBB,
        HotkeyKey::BracketLeft => 0xDB,
        HotkeyKey::BracketRight => 0xDD,
        HotkeyKey::Backslash => 0xDC,
        HotkeyKey::Semicolon => 0xBA,
        HotkeyKey::Quote => 0xDE,
        HotkeyKey::Comma => 0xBC,
        HotkeyKey::Period => 0xBE,
        HotkeyKey::Slash => 0xBF,
        HotkeyKey::ArrowUp => 0x26,
        HotkeyKey::ArrowDown => 0x28,
        HotkeyKey::ArrowLeft => 0x25,
        HotkeyKey::ArrowRight => 0x27,
        HotkeyKey::Home => 0x24,
        HotkeyKey::End => 0x23,
        HotkeyKey::PageUp => 0x21,
        HotkeyKey::PageDown => 0x22,
        HotkeyKey::Insert => 0x2D,
        HotkeyKey::Delete => 0x2E,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn instant_wheel_burst_moves_scroll_area_without_follow_up_animation_frames() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| {
            s.animation_time = 0.0;
            s.scroll_animation = egui::style::ScrollAnimation::none();
            s.spacing.scroll = egui::style::ScrollStyle::solid();
        });

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(320.0, 240.0));

        // Warm up layout + pointer hover state across two frames so scroll offset is settled.
        for (idx, t) in [0.0, 0.016].iter().enumerate() {
            let warm_events = if idx == 0 {
                vec![egui::Event::PointerMoved(egui::Pos2::new(120.0, 120.0))]
            } else {
                Vec::new()
            };
            let warm_raw = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(*t),
                events: warm_events,
                ..Default::default()
            };
            let _ = ctx.run(warm_raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .animated(false)
                        .show(ui, |ui| {
                            for i in 0..80 {
                                ui.label(format!("Row {i}"));
                            }
                        });
                });
            });
        }

        // Frame A: push full wheel detent as sub-8pt chunks; 100% must apply immediately.
        let mut events = Vec::new();
        push_instant_wheel_events(
            &mut events,
            egui::Vec2::new(0.0, -WHEEL_NOTCH_PT),
            egui::Modifiers::NONE,
        );
        assert!(events.len() > 2);

        let mut raw_scroll = egui::Vec2::ZERO;
        let mut smooth_scroll = egui::Vec2::ZERO;
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(0.05),
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            ctx.input(|i| {
                raw_scroll = i.raw_scroll_delta;
                smooth_scroll = i.smooth_scroll_delta;
            });
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .animated(false)
                    .show(ui, |ui| {
                        for i in 0..80 {
                            ui.label(format!("Row {i}"));
                        }
                    });
            });
        });

        assert!(
            (raw_scroll.y + WHEEL_NOTCH_PT).abs() < 0.01,
            "expected raw scroll sum = -{WHEEL_NOTCH_PT}, got {:?}",
            raw_scroll
        );
        assert!(
            (smooth_scroll.y + WHEEL_NOTCH_PT).abs() < 0.01,
            "expected entire delta applied in smooth_scroll_delta in 1 frame, got {:?}",
            smooth_scroll
        );

        // Frame B (idle): verify ZERO leftover exponential smoothing delta.
        let mut leftover_smooth_b = egui::Vec2::ZERO;
        let settle_b = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(0.08),
                ..Default::default()
            },
            |ctx| {
                ctx.input(|i| {
                    leftover_smooth_b = i.smooth_scroll_delta;
                });
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .animated(false)
                        .show(ui, |ui| {
                            for i in 0..80 {
                                ui.label(format!("Row {i}"));
                            }
                        });
                });
            },
        );
        assert_eq!(
            leftover_smooth_b,
            egui::Vec2::ZERO,
            "expected zero leftover smooth-scroll decay on follow-up frame"
        );
        let _ = settle_b;

        // Frame C (idle): after egui's 2-pass `outstanding=1` settle counter drains,
        // verify zero ongoing animation repaints.
        let mut leftover_smooth_c = egui::Vec2::ZERO;
        let settle_out_c = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(0.11),
                ..Default::default()
            },
            |ctx| {
                ctx.input(|i| {
                    leftover_smooth_c = i.smooth_scroll_delta;
                });
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .animated(false)
                        .show(ui, |ui| {
                            for i in 0..80 {
                                ui.label(format!("Row {i}"));
                            }
                        });
                });
            },
        );
        assert_eq!(leftover_smooth_c, egui::Vec2::ZERO);
        let delay = settle_out_c.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        assert_eq!(
            delay,
            Duration::MAX,
            "expected zero ongoing animation repaints once settled, got repaint_delay={delay:?}"
        );
    }

    #[test]
    fn instant_wheel_handles_extreme_deltas_and_preserves_sub_8pt_chunks() {
        let mut events = Vec::new();
        // NaN, INFINITY, and overflowing magnitude (`hypot(1e38, 1e38) == inf`) must be skipped.
        push_instant_wheel_events(
            &mut events,
            egui::Vec2::new(f32::NAN, 10.0),
            egui::Modifiers::NONE,
        );
        push_instant_wheel_events(
            &mut events,
            egui::Vec2::new(f32::INFINITY, 0.0),
            egui::Modifiers::NONE,
        );
        push_instant_wheel_events(
            &mut events,
            egui::Vec2::new(3e38, 3e38),
            egui::Modifiers::NONE,
        );
        assert!(events.is_empty());

        // Huge finite deltas (1e25 or multi-notch 20_000pt surge) clamp into valid < 8pt chunks.
        push_instant_wheel_events(
            &mut events,
            egui::Vec2::new(1e25, 1e25),
            egui::Modifiers::NONE,
        );
        push_instant_wheel_events(
            &mut events,
            egui::Vec2::new(0.0, 20_000.0),
            egui::Modifiers::NONE,
        );
        assert!(!events.is_empty());
        assert!(events.len() <= MAX_QUEUED_WHEEL_EVENTS);
        for ev in &events {
            if let egui::Event::MouseWheel { delta, .. } = ev {
                assert!(delta.x.is_finite() && delta.y.is_finite());
                assert!(delta.length() < 8.0);
            }
        }
    }

    #[test]
    fn clamp_initial_window_size_never_panics_on_compact_or_hidpi_work_areas() {
        // 1366x768 at 125% DPI (~728px height, min_h=700, desired=1025).
        let h_125 = clamp_initial_window_size(1025, 700, 728);
        assert!((700..=728).contains(&h_125));

        // 800x600 screen where work_size < min_size.
        let w_800 = clamp_initial_window_size(1240, 900, 800);
        assert_eq!(w_800, 800);

        // Extreme tiny / degenerate work areas must not panic.
        assert_eq!(clamp_initial_window_size(1240, 900, 320), 320);
        assert_eq!(clamp_initial_window_size(1240, 900, 1), 1);
        assert_eq!(clamp_initial_window_size(1240, 900, 0), 1);
    }
}
