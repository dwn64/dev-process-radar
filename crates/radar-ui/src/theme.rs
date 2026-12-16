//! Visual design system for **Dev Process Radar**: Obsidian Dark & Daylight Light palettes,
//! `egui 0.33` visuals configuration, semantic category/status colors, and reusable pills/icons.

use egui::{
    Align2, Color32, CornerRadius, FontFamily, FontId, Margin, Pos2, Rect, Response, RichText,
    Sense, Shadow, Stroke, StrokeKind, TextStyle, Ui, Vec2, Visuals,
};
use radar_core::{ContainerRuntime, ContainerState, DevCategory, Protocol, TrustStatus};

/// Complete semantic color palette for a theme mode (Obsidian Dark or Daylight Light).
#[derive(Debug, Clone, Copy)]
pub struct RadarPalette {
    pub dark_mode: bool,

    // Surfaces
    pub bg_canvas: Color32,
    pub bg_elevated: Color32,
    pub bg_header: Color32,
    pub bg_recessed: Color32,
    pub bg_row_stripe: Color32,
    pub bg_row_hover: Color32,
    pub bg_row_selected: Color32,
    pub bg_chip: Color32,
    pub bg_chip_active: Color32,

    // Borders & hairlines
    pub border: Color32,
    pub border_subtle: Color32,
    pub border_focus: Color32,

    // Typography
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,

    // Semantic accents
    pub accent_sky: Color32,
    pub accent_indigo: Color32,
    pub emerald: Color32,
    pub amber: Color32,
    pub rose: Color32,
    pub teal: Color32,
    pub violet: Color32,
}

impl RadarPalette {
    /// Deep obsidian dark developer palette (default).
    pub const DARK: Self = Self {
        dark_mode: true,

        bg_canvas: Color32::from_rgb(0x0D, 0x10, 0x17),       // #0D1017
        bg_elevated: Color32::from_rgb(0x13, 0x18, 0x23),     // #131823
        bg_header: Color32::from_rgb(0x10, 0x15, 0x20),       // #101520
        bg_recessed: Color32::from_rgb(0x09, 0x0C, 0x12),     // #090C12
        bg_row_stripe: Color32::from_rgb(0x10, 0x14, 0x1E),   // #10141E
        bg_row_hover: Color32::from_rgb(0x1B, 0x22, 0x30),    // #1B2230
        bg_row_selected: Color32::from_rgb(0x17, 0x26, 0x3B), // #17263B
        bg_chip: Color32::from_rgb(0x16, 0x1C, 0x29),         // #161C29
        bg_chip_active: Color32::from_rgb(0x1B, 0x2F, 0x4A),  // #1B2F4A

        border: Color32::from_rgb(0x26, 0x30, 0x44),          // #263044
        border_subtle: Color32::from_rgb(0x1C, 0x24, 0x34),   // #1C2434
        border_focus: Color32::from_rgb(0x38, 0xBD, 0xF8),    // #38BDF8

        text_primary: Color32::from_rgb(0xEC, 0xF1, 0xF8),    // #ECF1F8
        text_secondary: Color32::from_rgb(0x98, 0xA6, 0xBC),  // #98A6BC
        text_muted: Color32::from_rgb(0x64, 0x74, 0x8B),      // #64748B

        accent_sky: Color32::from_rgb(0x38, 0xBD, 0xF8),      // #38BDF8
        accent_indigo: Color32::from_rgb(0x63, 0x66, 0xF1),   // #6366F1
        emerald: Color32::from_rgb(0x10, 0xB9, 0x81),         // #10B981
        amber: Color32::from_rgb(0xF5, 0x9E, 0x0B),           // #F59E0B
        rose: Color32::from_rgb(0xF4, 0x3F, 0x5E),            // #F43F5E
        teal: Color32::from_rgb(0x2D, 0xD4, 0xBF),            // #2DD4BF
        violet: Color32::from_rgb(0xA7, 0x8B, 0xFA),          // #A78BFA
    };

    /// Crisp daylight light developer palette.
    pub const LIGHT: Self = Self {
        dark_mode: false,

        bg_canvas: Color32::from_rgb(0xF4, 0xF7, 0xFB),       // #F4F7FB
        bg_elevated: Color32::from_rgb(0xFF, 0xFF, 0xFF),     // #FFFFFF
        bg_header: Color32::from_rgb(0xFC, 0xFD, 0xFF),       // #FCFDFF
        bg_recessed: Color32::from_rgb(0xEE, 0xF2, 0xF7),     // #EEF2F7
        bg_row_stripe: Color32::from_rgb(0xF8, 0xFA, 0xFC),   // #F8FAFC
        bg_row_hover: Color32::from_rgb(0xE8, 0xEF, 0xF8),    // #E8EFF8
        bg_row_selected: Color32::from_rgb(0xDB, 0xEA, 0xFE), // #DBEAFE
        bg_chip: Color32::from_rgb(0xEE, 0xF2, 0xF7),         // #EEF2F7
        bg_chip_active: Color32::from_rgb(0xE0, 0xF2, 0xFE),  // #E0F2FE

        border: Color32::from_rgb(0xCE, 0xD8, 0xE6),          // #CED8E6
        border_subtle: Color32::from_rgb(0xE2, 0xE8, 0xF0),   // #E2E8F0
        border_focus: Color32::from_rgb(0x02, 0x84, 0xC7),    // #0284C7

        text_primary: Color32::from_rgb(0x0F, 0x17, 0x2A),    // #0F172A
        text_secondary: Color32::from_rgb(0x47, 0x55, 0x69),  // #475569
        text_muted: Color32::from_rgb(0x64, 0x74, 0x8B),      // #64748B

        accent_sky: Color32::from_rgb(0x02, 0x84, 0xC7),      // #0284C7
        accent_indigo: Color32::from_rgb(0x4F, 0x46, 0xE5),   // #4F46E5
        emerald: Color32::from_rgb(0x05, 0x96, 0x69),         // #059669
        amber: Color32::from_rgb(0xD9, 0x77, 0x06),           // #D97706
        rose: Color32::from_rgb(0xE1, 0x1D, 0x48),            // #E11D48
        teal: Color32::from_rgb(0x0D, 0x94, 0x88),            // #0D9488
        violet: Color32::from_rgb(0x7C, 0x3A, 0xED),          // #7C3AED
    };

    pub const fn for_mode(dark_mode: bool) -> Self {
        if dark_mode {
            Self::DARK
        } else {
            Self::LIGHT
        }
    }

    /// Blend `accent` over `base` by `alpha` (`0.0..=1.0`) to produce an opaque tinted fill.
    pub fn tint(&self, accent: Color32, alpha: f32) -> Color32 {
        blend(self.bg_elevated, accent, alpha)
    }

    /// Subtle translucent pill background + crisp border + foreground text color for a semantic color.
    pub fn pill_colors(&self, accent: Color32) -> (Color32, Color32, Color32) {
        if self.dark_mode {
            (
                blend(self.bg_elevated, accent, 0.16),
                blend(self.bg_elevated, accent, 0.42),
                accent,
            )
        } else {
            (
                blend(self.bg_elevated, accent, 0.11),
                blend(self.bg_elevated, accent, 0.34),
                darken(accent, 0.12),
            )
        }
    }

    /// Semantic accent color for a [`DevCategory`] runtime badge.
    pub fn category_color(&self, category: DevCategory) -> Color32 {
        if self.dark_mode {
            match category {
                DevCategory::NodeJs => Color32::from_rgb(0x34, 0xD3, 0x99),
                DevCategory::Python => Color32::from_rgb(0xFB, 0xBF, 0x24),
                DevCategory::Rust => Color32::from_rgb(0xFB, 0x92, 0x3C),
                DevCategory::Go => Color32::from_rgb(0x22, 0xD3, 0xEE),
                DevCategory::Java => Color32::from_rgb(0xF8, 0x71, 0x71),
                DevCategory::Ruby => Color32::from_rgb(0xFB, 0x71, 0x85),
                DevCategory::Php => Color32::from_rgb(0xA7, 0x8B, 0xFA),
                DevCategory::DotNet => Color32::from_rgb(0xC0, 0x84, 0xFC),
                DevCategory::Database => Color32::from_rgb(0x81, 0x8C, 0xF8),
                DevCategory::Container => Color32::from_rgb(0x38, 0xBD, 0xF8),
                DevCategory::Wsl => Color32::from_rgb(0x2D, 0xD4, 0xBF),
                DevCategory::WebServer => Color32::from_rgb(0x10, 0xB9, 0x81),
                DevCategory::BuildTool => Color32::from_rgb(0xF5, 0x9E, 0x0B),
                DevCategory::Editor => Color32::from_rgb(0x60, 0xA5, 0xFA),
                DevCategory::Terminal => Color32::from_rgb(0x94, 0xA3, 0xB8),
                DevCategory::System => Color32::from_rgb(0x64, 0x74, 0x8B),
                DevCategory::Other => Color32::from_rgb(0x94, 0xA3, 0xB8),
            }
        } else {
            match category {
                DevCategory::NodeJs => Color32::from_rgb(0x05, 0x96, 0x69),
                DevCategory::Python => Color32::from_rgb(0xB4, 0x53, 0x09),
                DevCategory::Rust => Color32::from_rgb(0xC2, 0x41, 0x0C),
                DevCategory::Go => Color32::from_rgb(0x0E, 0x74, 0x90),
                DevCategory::Java => Color32::from_rgb(0xB9, 0x1C, 0x1C),
                DevCategory::Ruby => Color32::from_rgb(0xBE, 0x12, 0x3C),
                DevCategory::Php => Color32::from_rgb(0x6D, 0x28, 0xD9),
                DevCategory::DotNet => Color32::from_rgb(0x7E, 0x22, 0xCE),
                DevCategory::Database => Color32::from_rgb(0x43, 0x38, 0xCA),
                DevCategory::Container => Color32::from_rgb(0x02, 0x84, 0xC7),
                DevCategory::Wsl => Color32::from_rgb(0x0F, 0x76, 0x6E),
                DevCategory::WebServer => Color32::from_rgb(0x04, 0x78, 0x57),
                DevCategory::BuildTool => Color32::from_rgb(0xA1, 0x62, 0x07),
                DevCategory::Editor => Color32::from_rgb(0x1D, 0x4E, 0xD8),
                DevCategory::Terminal => Color32::from_rgb(0x47, 0x55, 0x69),
                DevCategory::System => Color32::from_rgb(0x64, 0x74, 0x8B),
                DevCategory::Other => Color32::from_rgb(0x47, 0x55, 0x69),
            }
        }
    }

    pub fn trust_color(&self, trust: TrustStatus) -> Color32 {
        match trust {
            TrustStatus::MicrosoftSigned => self.accent_sky,
            TrustStatus::VerifiedVendor => self.emerald,
            TrustStatus::Unsigned => self.amber,
            TrustStatus::Protected => self.rose,
            TrustStatus::Unknown => self.text_muted,
        }
    }

    pub fn container_state_color(&self, state: ContainerState) -> Color32 {
        match state {
            ContainerState::Running => self.emerald,
            ContainerState::Restarting => self.accent_sky,
            ContainerState::Paused => self.amber,
            ContainerState::Dead => self.rose,
            ContainerState::Exited | ContainerState::Created | ContainerState::Unknown => {
                self.text_muted
            }
        }
    }

    pub fn container_runtime_color(&self, runtime: ContainerRuntime) -> Color32 {
        match runtime {
            ContainerRuntime::Docker => self.accent_sky,
            ContainerRuntime::Podman => self.violet,
        }
    }

    pub fn protocol_color(&self, proto: Protocol) -> Color32 {
        match proto {
            Protocol::Tcp => self.accent_sky,
            Protocol::Udp => self.accent_indigo,
        }
    }

    /// Memory telemetry color (escalates to amber >= 512 MB, rose >= 1.5 GB).
    pub fn memory_color(&self, bytes: u64) -> Color32 {
        const MB: u64 = 1024 * 1024;
        if bytes >= 1536 * MB {
            self.rose
        } else if bytes >= 512 * MB {
            self.amber
        } else {
            self.text_primary
        }
    }

    /// CPU telemetry color (escalates to amber >= 15%, rose >= 40%).
    pub fn cpu_color(&self, cpu_percent: f32) -> Color32 {
        if cpu_percent >= 40.0 {
            self.rose
        } else if cpu_percent >= 15.0 {
            self.amber
        } else if cpu_percent >= 1.0 {
            self.text_primary
        } else {
            self.text_secondary
        }
    }
}

/// Apply Dev Process Radar's typography, spacing, and Obsidian Dark / Daylight Light theme.
pub fn apply_theme_mode(ctx: &egui::Context, dark_mode: bool) {
    let p = RadarPalette::for_mode(dark_mode);
    let mut visuals = if dark_mode {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.dark_mode = dark_mode;
    visuals.override_text_color = Some(p.text_primary);
    visuals.panel_fill = p.bg_canvas;
    visuals.window_fill = p.bg_elevated;
    visuals.extreme_bg_color = p.bg_recessed;
    visuals.faint_bg_color = p.bg_row_stripe;
    visuals.code_bg_color = p.bg_recessed;
    visuals.hyperlink_color = p.accent_sky;
    visuals.warn_fg_color = p.amber;
    visuals.error_fg_color = p.rose;

    visuals.window_stroke = Stroke::new(1.0_f32, p.border);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.window_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(if dark_mode { 110 } else { 32 }),
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: Color32::from_black_alpha(if dark_mode { 90 } else { 24 }),
    };

    visuals.selection.bg_fill = p.bg_row_selected;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent_sky);

    visuals.widgets.noninteractive.bg_fill = p.bg_elevated;
    visuals.widgets.noninteractive.weak_bg_fill = p.bg_elevated;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_secondary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = p.bg_chip;
    visuals.widgets.inactive.weak_bg_fill = p.bg_chip;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = p.bg_row_hover;
    visuals.widgets.hovered.weak_bg_fill = p.bg_row_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.border_focus);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = p.bg_chip_active;
    visuals.widgets.active.weak_bg_fill = p.bg_chip_active;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent_sky);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = p.bg_chip_active;
    visuals.widgets.open.weak_bg_fill = p.bg_chip_active;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, p.accent_sky);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.open.corner_radius = CornerRadius::same(6);

    visuals.striped = true;
    visuals.text_cursor.stroke = Stroke::new(1.5_f32, p.accent_sky);

    ctx.set_visuals(visuals);

    ctx.style_mut(|style| {
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.button_padding = Vec2::new(9.0, 4.0);
        style.spacing.window_margin = Margin::same(12);
        style.spacing.scroll.bar_width = 6.0;
        style.spacing.scroll.floating = true;

        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(15.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Body,
            FontId::new(12.8, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(12.2, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(11.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(12.0, FontFamily::Monospace),
        );
    });
}

/// Linearly blend `fg` over `bg` by `alpha` (`0.0..=1.0`).
pub fn blend(bg: Color32, fg: Color32, alpha: f32) -> Color32 {
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    let r = (bg.r() as f32 * inv + fg.r() as f32 * a).round() as u8;
    let g = (bg.g() as f32 * inv + fg.g() as f32 * a).round() as u8;
    let b = (bg.b() as f32 * inv + fg.b() as f32 * a).round() as u8;
    Color32::from_rgb(r, g, b)
}

fn darken(c: Color32, amount: f32) -> Color32 {
    let k = (1.0 - amount).clamp(0.0, 1.0);
    Color32::from_rgb(
        (c.r() as f32 * k).round() as u8,
        (c.g() as f32 * k).round() as u8,
        (c.b() as f32 * k).round() as u8,
    )
}

/// Render a non-interactive rounded semantic pill badge (runtime, protocol, trust, status).
///
/// Uses `layout_no_wrap` + `allocate_exact_size` so the pill always stays tightly sized
/// inside `right_to_left`, `vertical_centered`, and table cell layouts.
pub fn badge_pill(ui: &mut Ui, text: &str, accent: Color32, p: &RadarPalette, mono: bool) {
    let (bg, border, fg) = p.pill_colors(accent);
    let font = if mono {
        FontId::new(10.8, FontFamily::Monospace)
    } else {
        FontId::new(10.8, FontFamily::Proportional)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, fg);
    let desired = galley.size() + Vec2::new(12.0, 4.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());

    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            CornerRadius::same(5),
            bg,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg);
    }
}

/// Render a clickable semantic pill (e.g. port badge `:3000` or clickable PPID chip).
pub fn clickable_pill(
    ui: &mut Ui,
    text: &str,
    accent: Color32,
    p: &RadarPalette,
    mono: bool,
) -> Response {
    let (bg, border, fg) = p.pill_colors(accent);
    let font = if mono {
        FontId::new(11.2, FontFamily::Monospace)
    } else {
        FontId::new(11.0, FontFamily::Proportional)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, fg);
    let desired = galley.size() + Vec2::new(12.0, 4.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() {
            blend(bg, accent, 0.22)
        } else {
            bg
        };
        let stroke_col = if response.hovered() { accent } else { border };
        ui.painter().rect(
            rect,
            CornerRadius::same(5),
            fill,
            Stroke::new(1.0_f32, stroke_col),
            StrokeKind::Inside,
        );
        ui.painter().galley(
            rect.center() - galley.size() * 0.5,
            galley,
            fg,
        );
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Render a compact styled action button (e.g. `[Kill]`, `[Tree]`, `[Stop]`, `[Start]`).
pub fn action_button(
    ui: &mut Ui,
    label: &str,
    accent: Color32,
    filled: bool,
    p: &RadarPalette,
) -> Response {
    let font = FontId::new(11.3, FontFamily::Proportional);
    let text_color = if filled {
        Color32::WHITE
    } else if p.dark_mode {
        accent
    } else {
        darken(accent, 0.10)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, text_color);
    let desired = Vec2::new((galley.size().x + 14.0).max(40.0), 22.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let (fill, stroke) = if filled {
            let f = if response.hovered() {
                blend(accent, Color32::WHITE, 0.14)
            } else {
                accent
            };
            (f, Stroke::new(1.0_f32, f))
        } else {
            let base = if p.dark_mode {
                blend(p.bg_elevated, accent, 0.12)
            } else {
                blend(p.bg_elevated, accent, 0.08)
            };
            let f = if response.hovered() {
                blend(p.bg_elevated, accent, if p.dark_mode { 0.28 } else { 0.18 })
            } else {
                base
            };
            let s = if response.hovered() {
                accent
            } else {
                blend(p.bg_elevated, accent, 0.40)
            };
            (f, Stroke::new(1.0_f32, s))
        };

        ui.painter().rect(
            rect,
            CornerRadius::same(5),
            fill,
            stroke,
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, text_color);
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Render a neutral crisp secondary button (for `[Copy]`, `[Open Folder]`, `[Cancel]`, etc.).
pub fn subtle_button(ui: &mut Ui, label: &str, active: bool, p: &RadarPalette) -> Response {
    let fg = if active {
        p.accent_sky
    } else {
        p.text_primary
    };
    let font = FontId::new(11.8, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let desired = Vec2::new(galley.size().x + 16.0, 24.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let fill = if active {
            p.bg_chip_active
        } else if response.hovered() {
            p.bg_row_hover
        } else {
            p.bg_chip
        };
        let border = if active {
            p.accent_sky
        } else if response.hovered() {
            p.border_focus
        } else {
            p.border
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            fill,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg);
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Render a subtle keyboard shortcut keycap (e.g. `Alt+Space`, `Esc`, `/`).
///
/// Uses `allocate_exact_size` so it never stretches in `right_to_left` or centered rows.
pub fn keycap(ui: &mut Ui, label: &str, p: &RadarPalette) {
    let font = FontId::new(10.4, FontFamily::Monospace);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, p.text_muted);
    let desired = galley.size() + Vec2::new(10.0, 4.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());

    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            CornerRadius::same(4),
            p.bg_recessed,
            Stroke::new(1.0_f32, p.border),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, p.text_muted);
    }
}

/// Paint a tiny crisp vector Radar emblem (concentric rings + sweep line + blip).
pub fn paint_radar_emblem(ui: &mut Ui, size: f32, p: &RadarPalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let center = rect.center();
    let radius = size * 0.46;

    // Outer dark/tinted disc
    let disc_fill = blend(p.bg_canvas, p.accent_sky, if p.dark_mode { 0.14 } else { 0.12 });
    painter.circle_filled(center, radius, disc_fill);
    painter.circle_stroke(center, radius, Stroke::new(1.2_f32, p.accent_sky));
    painter.circle_stroke(
        center,
        radius * 0.58,
        Stroke::new(1.0_f32, blend(p.bg_canvas, p.accent_sky, 0.45)),
    );

    // Radar sweep line at -40 deg
    let angle = -0.70_f32;
    let tip = Pos2::new(
        center.x + radius * 0.88 * angle.cos(),
        center.y + radius * 0.88 * angle.sin(),
    );
    painter.line_segment([center, tip], Stroke::new(1.5_f32, p.accent_sky));

    // Center dot + glowing emerald target blip
    painter.circle_filled(center, 1.8, p.accent_sky);
    let blip = Pos2::new(center.x + radius * 0.42, center.y - radius * 0.34);
    painter.circle_filled(blip, 2.2, p.emerald);
}

/// Paint a crisp small search magnifier icon.
pub fn paint_search_icon(ui: &mut Ui, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let r = size * 0.28;
    let c = Pos2::new(rect.left() + size * 0.40, rect.top() + size * 0.40);
    painter.circle_stroke(c, r, Stroke::new(1.5_f32, color));
    let start = Pos2::new(c.x + r * 0.72, c.y + r * 0.72);
    let end = Pos2::new(rect.right() - size * 0.14, rect.bottom() - size * 0.14);
    painter.line_segment([start, end], Stroke::new(1.6_f32, color));
}

/// Paint a small solid status indicator dot (with optional subtle halo ring).
pub fn paint_status_dot(ui: &mut Ui, color: Color32, halo: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let center = rect.center();
    if halo {
        painter.circle_filled(center, 4.8, color.linear_multiply(0.30));
    }
    painter.circle_filled(center, 3.0, color);
}

/// Paint a small collapse/expand chevron (`expanded`: downward, collapsed: rightward).
pub fn paint_tree_chevron(ui: &mut Ui, expanded: bool, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let c = rect.center();
        let col = if response.hovered() {
            Color32::WHITE
        } else {
            color
        };
        let pts = if expanded {
            vec![
                Pos2::new(c.x - 3.5, c.y - 2.0),
                Pos2::new(c.x + 3.5, c.y - 2.0),
                Pos2::new(c.x, c.y + 2.5),
            ]
        } else {
            vec![
                Pos2::new(c.x - 2.0, c.y - 3.5),
                Pos2::new(c.x + 2.5, c.y),
                Pos2::new(c.x - 2.0, c.y + 3.5),
            ]
        };
        ui.painter()
            .add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Strip redundant leading `"{badge} · "` prefix from `dev.title` when the runtime pill is
/// already rendered beside it (e.g. `[Node]` + `"next dev"` instead of `[Node] Node · next dev`).
pub fn compact_dev_title<'a>(badge: &str, display_title: &'a str) -> &'a str {
    if !badge.is_empty() {
        if let Some(rest) = display_title.strip_prefix(badge) {
            if let Some(trimmed) = rest.strip_prefix(" · ") {
                if !trimmed.is_empty() {
                    return trimmed;
                }
            }
        }
    }
    display_title
}

/// Paint a centered section empty state with title and subtitle.
pub fn empty_state(ui: &mut Ui, title: &str, subtitle: &str, p: &RadarPalette) {
    ui.add_space(48.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(title)
                .size(14.5)
                .strong()
                .color(p.text_primary),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(subtitle)
                .size(12.2)
                .color(p.text_muted),
        );
    });
}

/// Helper for rendering an elevated surface card.
pub fn card_frame(p: &RadarPalette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.bg_elevated)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
}

/// Helper for rendering a compact metric tile in the inspector or status cards.
pub fn metric_tile(
    ui: &mut Ui,
    label: &str,
    value: &str,
    value_color: Color32,
    p: &RadarPalette,
    width: f32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 44.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            p.bg_recessed,
            Stroke::new(1.0_f32, p.border_subtle),
            StrokeKind::Inside,
        );
        ui.painter().text(
            Pos2::new(rect.left() + 8.0, rect.top() + 7.0),
            Align2::LEFT_TOP,
            label,
            FontId::new(10.2, FontFamily::Proportional),
            p.text_muted,
        );
        ui.painter().text(
            Pos2::new(rect.left() + 8.0, rect.bottom() - 7.0),
            Align2::LEFT_BOTTOM,
            value,
            FontId::new(12.6, FontFamily::Monospace),
            value_color,
        );
    }
    response
}

/// Shorten a long string cleanly at char boundaries with an ellipsis (`...`).
pub fn truncate_ellipsis(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars || max_chars < 4 {
        return s.to_string();
    }
    let head: String = s.chars().take(max_chars - 3).collect();
    format!("{head}...")
}

/// Draw a horizontal 1px hairline divider inside a panel or card.
pub fn hairline(ui: &mut Ui, color: Color32) {
    let avail = ui.available_width();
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

/// Draw a small painted sort indicator chevron (ascending or descending).
pub fn paint_sort_arrow(ui: &mut Ui, descending: bool, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(10.0, 12.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let c = rect.center();
    let pts = if descending {
        vec![
            Pos2::new(c.x - 3.2, c.y - 1.5),
            Pos2::new(c.x + 3.2, c.y - 1.5),
            Pos2::new(c.x, c.y + 2.5),
        ]
    } else {
        vec![
            Pos2::new(c.x - 3.2, c.y + 2.0),
            Pos2::new(c.x + 3.2, c.y + 2.0),
            Pos2::new(c.x, c.y - 2.0),
        ]
    };
    ui.painter()
        .add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

/// Helper to create a `Rect` aligned inside a cell for custom row painting.
pub fn inset_rect(rect: Rect, dx: f32, dy: f32) -> Rect {
    Rect::from_min_max(
        Pos2::new(rect.left() + dx, rect.top() + dy),
        Pos2::new(rect.right() - dx, rect.bottom() - dy),
    )
}
