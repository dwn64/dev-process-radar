//! Pure-Rust procedural RGBA icon generator for **Dev Process Radar**.
//!
//! Renders a crisp dark obsidian circular badge with glowing cyan concentric radar rings,
//! subtle scope crosshairs, a luminous sweep sector + arm, and an emerald active blip.
//! Uses 4×4 supersampling per pixel for clean anti-aliasing at both 32×32 (tray) and 64×64 (window).

use std::f32::consts::{PI, TAU};

/// Default tray icon dimensions (32×32 RGBA).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub const TRAY_ICON_SIZE: u32 = 32;
/// Window titlebar/taskbar icon dimensions (64×64 RGBA).
pub const WINDOW_ICON_SIZE: u32 = 64;

/// Generate a procedural `size × size` RGBA8 radar icon (4 bytes per pixel, unmultiplied sRGB).
pub fn generate_radar_icon_rgba(size: u32) -> Vec<u8> {
    assert!(size > 0, "icon size must be positive");
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let inv_size = 1.0 / (size as f32);
    // 4×4 supersampling grid per pixel for smooth anti-aliased edges and rings.
    const SAMPLES: usize = 4;
    const INV_SAMPLES: f32 = 1.0 / (SAMPLES as f32);
    const TOTAL_SAMPLES: f32 = (SAMPLES * SAMPLES) as f32;

    for y in 0..size {
        for x in 0..size {
            let mut sum_r = 0.0_f32;
            let mut sum_g = 0.0_f32;
            let mut sum_b = 0.0_f32;
            let mut sum_a = 0.0_f32;

            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let u = ((x as f32) + (sx as f32 + 0.5) * INV_SAMPLES) * inv_size * 2.0 - 1.0;
                    let v = ((y as f32) + (sy as f32 + 0.5) * INV_SAMPLES) * inv_size * 2.0 - 1.0;
                    let [r, g, b, a] = sample_radar_pixel(u, v);
                    // Accumulate premultiplied color for proper anti-aliased edge blending.
                    sum_r += r * a;
                    sum_g += g * a;
                    sum_b += b * a;
                    sum_a += a;
                }
            }

            let out_a = (sum_a / TOTAL_SAMPLES).clamp(0.0, 1.0);
            let (out_r, out_g, out_b) = if out_a > 1e-4 {
                (
                    (sum_r / sum_a).clamp(0.0, 1.0),
                    (sum_g / sum_a).clamp(0.0, 1.0),
                    (sum_b / sum_a).clamp(0.0, 1.0),
                )
            } else {
                (0.0, 0.0, 0.0)
            };

            let idx = ((y * size + x) * 4) as usize;
            rgba[idx] = to_u8(out_r);
            rgba[idx + 1] = to_u8(out_g);
            rgba[idx + 2] = to_u8(out_b);
            rgba[idx + 3] = to_u8(out_a);
        }
    }

    rgba
}

/// Build an [`egui::IconData`] for the application window viewport.
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn app_window_icon() -> egui::IconData {
    egui::IconData {
        rgba: generate_radar_icon_rgba(WINDOW_ICON_SIZE),
        width: WINDOW_ICON_SIZE,
        height: WINDOW_ICON_SIZE,
    }
}

/// Evaluate the procedural radar emblem at normalized coordinates `u, v in [-1, 1]`.
fn sample_radar_pixel(u: f32, v: f32) -> [f32; 4] {
    let dist = (u * u + v * v).sqrt();
    let badge_radius = 0.94_f32;
    if dist > badge_radius {
        return [0.0, 0.0, 0.0, 0.0];
    }

    // Deep obsidian radial background (#0B101B center -> #070B13 rim) with subtle cyan ambient glow.
    let t = (dist / badge_radius).clamp(0.0, 1.0);
    let mut r = lerp(0.075, 0.035, t);
    let mut g = lerp(0.115, 0.055, t);
    let mut b = lerp(0.185, 0.105, t);

    // Subtle crosshair lines inside the radar scope.
    let inside_scope = dist <= 0.84;
    if inside_scope {
        let axis_dist = u.abs().min(v.abs());
        if axis_dist < 0.022 {
            let k = (1.0 - axis_dist / 0.022) * 0.22;
            r = lerp(r, 0.22, k);
            g = lerp(g, 0.74, k);
            b = lerp(b, 0.97, k);
        }
    }

    // Radar sweep angle: pointing upper-right at -42 degrees (in screen coords where +v is down).
    let sweep_angle = -42.0_f32.to_radians();
    let angle = v.atan2(u);
    // Angular distance behind the sweep arm (counter-clockwise trailing wake).
    let mut delta = sweep_angle - angle;
    while delta < 0.0 {
        delta += TAU;
    }
    while delta >= TAU {
        delta -= TAU;
    }

    // Luminous cyan sweep trail covering ~70 degrees behind the arm.
    let trail_span = 70.0_f32.to_radians();
    if inside_scope && delta <= trail_span {
        let fade = (1.0 - delta / trail_span).powf(1.8);
        let radial = (dist / 0.84).clamp(0.15, 1.0);
        let intensity = fade * radial * 0.42;
        r = (r + 0.14 * intensity).min(1.0);
        g = (g + 0.76 * intensity).min(1.0);
        b = (b + 0.96 * intensity).min(1.0);
    }

    // Concentric glowing cyan rings at 0.34, 0.60, and 0.84.
    let rings = [(0.34_f32, 0.036_f32, 0.65_f32), (0.60, 0.036, 0.78), (0.84, 0.052, 0.96)];
    for (ring_r, width, strength) in rings {
        let d = (dist - ring_r).abs();
        if d < width * 2.2 {
            let core = (1.0 - (d / width).min(1.0)).powf(1.3);
            let glow = (1.0 - (d / (width * 2.2)).min(1.0)).powf(2.0) * 0.35;
            let k = ((core + glow) * strength).clamp(0.0, 1.0);
            r = lerp(r, 0.22, k);
            g = lerp(g, 0.82, k);
            b = lerp(b, 0.98, k);
        }
    }

    // Outer metallic slate-cyan bevel rim.
    let rim_d = (dist - 0.91).abs();
    if rim_d < 0.045 {
        let k = (1.0 - rim_d / 0.045) * 0.55;
        r = lerp(r, 0.16, k);
        g = lerp(g, 0.45, k);
        b = lerp(b, 0.66, k);
    }

    // Crisp glowing sweep arm line segment from center to outer ring along `sweep_angle`.
    let dir_x = sweep_angle.cos();
    let dir_y = sweep_angle.sin();
    let proj = u * dir_x + v * dir_y;
    if (0.0..=0.84).contains(&proj) {
        let perp = (u * (-dir_y) + v * dir_x).abs();
        if perp < 0.065 {
            let core = (1.0 - (perp / 0.030).min(1.0)).powf(1.2);
            let glow = (1.0 - (perp / 0.065).min(1.0)).powf(2.0) * 0.45;
            let k = (core + glow).clamp(0.0, 1.0);
            r = lerp(r, 0.62, k);
            g = lerp(g, 0.95, k);
            b = lerp(b, 1.00, k);
        }
    }

    // Emerald active target blip near the sweep trail (#10B981 / #34D399).
    let blip_angle = sweep_angle - 24.0_f32.to_radians();
    let bx = 0.52 * blip_angle.cos();
    let by = 0.52 * blip_angle.sin();
    let bdist = ((u - bx).powi(2) + (v - by).powi(2)).sqrt();
    if bdist < 0.17 {
        let core = (1.0 - (bdist / 0.075).min(1.0)).powf(1.2);
        let halo = (1.0 - (bdist / 0.17).min(1.0)).powf(2.2) * 0.55;
        let k = (core + halo).clamp(0.0, 1.0);
        r = lerp(r, 0.24, k);
        g = lerp(g, 0.96, k);
        b = lerp(b, 0.68, k);
    }

    // Secondary subtle indigo/cyan blip in lower-left quadrant for visual balance.
    let bx2 = 0.44 * (PI * 0.78).cos();
    let by2 = 0.44 * (PI * 0.78).sin();
    let bdist2 = ((u - bx2).powi(2) + (v - by2).powi(2)).sqrt();
    if bdist2 < 0.11 {
        let k = (1.0 - bdist2 / 0.11).powf(1.8) * 0.65;
        r = lerp(r, 0.40, k);
        g = lerp(g, 0.85, k);
        b = lerp(b, 0.98, k);
    }

    // Bright center emitter dot (solid bright core for crisp visibility at 32x32).
    if dist < 0.16 {
        let core = if dist <= 0.065 {
            1.0
        } else {
            (1.0 - ((dist - 0.065) / 0.095).min(1.0)).powf(1.4)
        };
        let k = core.clamp(0.0, 1.0);
        r = lerp(r, 0.78, k);
        g = lerp(g, 0.97, k);
        b = lerp(b, 1.00, k);
    }

    [r, g, b, 1.0]
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_32x32_rgba_radar_icon() {
        let rgba = generate_radar_icon_rgba(TRAY_ICON_SIZE);
        assert_eq!(rgba.len(), (TRAY_ICON_SIZE * TRAY_ICON_SIZE * 4) as usize);

        // Corners lie outside the circular badge and must be fully transparent.
        assert_eq!(rgba[3], 0);
        let last_alpha = rgba[rgba.len() - 1];
        assert_eq!(last_alpha, 0);

        // Center pixel must be opaque and bright cyan/white.
        let center_idx = (((TRAY_ICON_SIZE / 2) * TRAY_ICON_SIZE + (TRAY_ICON_SIZE / 2)) * 4) as usize;
        assert_eq!(rgba[center_idx + 3], 255);
        assert!(rgba[center_idx + 1] > 180, "center green channel should glow");
        assert!(rgba[center_idx + 2] > 200, "center blue channel should glow");

        // Verify non-uniform, richly colored pixels (both dark background and cyan highlights).
        let mut bright_cyan = 0usize;
        let mut dark_bg = 0usize;
        for px in rgba.as_chunks::<4>().0 {
            if px[3] == 255 {
                if px[2] > 170 && px[1] > 140 {
                    bright_cyan += 1;
                } else if px[0] < 40 && px[1] < 60 {
                    dark_bg += 1;
                }
            }
        }
        assert!(bright_cyan > 30, "expected glowing radar rings/sweep pixels");
        assert!(dark_bg > 100, "expected dark circular badge interior");
    }

    #[test]
    fn builds_window_icon_data_with_expected_dimensions() {
        let icon = app_window_icon();
        assert_eq!(icon.width, WINDOW_ICON_SIZE);
        assert_eq!(icon.height, WINDOW_ICON_SIZE);
        assert_eq!(icon.rgba.len(), (WINDOW_ICON_SIZE * WINDOW_ICON_SIZE * 4) as usize);
    }
}
