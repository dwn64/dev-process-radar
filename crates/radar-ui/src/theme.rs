//! Visual design system for **Dev Process Radar**: Obsidian Dark & Daylight Studio Light palettes,
//! `egui 0.33` visuals configuration, semantic category/status colors, calm-until-hover controls,
//! and precision vector micro-visualizations (selection rails, micro-bars, sparklines, emblems).

use egui::{
    epaint::{Mesh, PathShape, Vertex, WHITE_UV},
    Align2, Color32, CornerRadius, FontFamily, FontId, Margin, Pos2, Rect, Response, RichText,
    Sense, Shadow, Shape, Stroke, StrokeKind, TextStyle, Ui, Vec2, Visuals,
};
use radar_core::{ContainerRuntime, ContainerState, DevCategory, Protocol, TrustStatus};

/// Convenient alias for [`RadarPalette`] used across UI components.
pub type Palette = RadarPalette;

/// Complete semantic color palette for a theme mode (Obsidian Dark or Daylight Studio Light).
#[derive(Debug, Clone, Copy)]
pub struct RadarPalette {
    pub dark_mode: bool,

    // Layered surfaces
    pub bg_canvas: Color32,
    pub bg_elevated: Color32,
    pub bg_header: Color32,
    pub surface_raised: Color32,
    pub bg_recessed: Color32,
    pub bg_row_stripe: Color32,
    pub bg_row_hover: Color32,
    pub bg_row_selected: Color32,
    pub bg_chip: Color32,
    pub bg_chip_active: Color32,
    pub track_bg: Color32,

    // Borders & hairlines
    pub border: Color32,
    pub border_strong: Color32,
    pub border_subtle: Color32,
    pub row_separator: Color32,
    pub border_focus: Color32,
    pub selection_rail: Color32,

    // Typography (WCAG AA+ contrast across panel surfaces)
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
    /// Deep Obsidian Dark developer palette (default) — layered contrast inspired by Linear / Raycast.
    pub const DARK: Self = Self {
        dark_mode: true,

        bg_canvas: Color32::from_rgb(0x0B, 0x0E, 0x14),       // #0B0E14
        bg_elevated: Color32::from_rgb(0x11, 0x16, 0x21),     // #111621
        bg_header: Color32::from_rgb(0x11, 0x16, 0x21),       // #111621
        surface_raised: Color32::from_rgb(0x16, 0x1D, 0x2B),  // #161D2B
        bg_recessed: Color32::from_rgb(0x0D, 0x11, 0x19),     // #0D1119
        bg_row_stripe: Color32::from_rgb(0x0E, 0x12, 0x1B),   // #0E121B
        bg_row_hover: Color32::from_rgb(0x1B, 0x24, 0x36),    // #1B2436
        bg_row_selected: Color32::from_rgb(0x19, 0x27, 0x3F), // #19273F
        bg_chip: Color32::from_rgb(0x16, 0x1D, 0x2B),         // #161D2B
        bg_chip_active: Color32::from_rgb(0x1B, 0x2F, 0x4C),  // #1B2F4C
        track_bg: Color32::from_rgb(0x1E, 0x29, 0x3B),        // #1E293B

        border: Color32::from_rgb(0x2A, 0x37, 0x50),          // #2A3750
        border_strong: Color32::from_rgb(0x2A, 0x37, 0x50),   // #2A3750
        border_subtle: Color32::from_rgb(0x1E, 0x28, 0x3B),   // #1E283B
        row_separator: Color32::from_rgb(0x17, 0x20, 0x32),   // #172032
        border_focus: Color32::from_rgb(0x38, 0xBD, 0xF8),    // #38BDF8
        selection_rail: Color32::from_rgb(0x38, 0xBD, 0xF8),  // #38BDF8

        text_primary: Color32::from_rgb(0xF1, 0xF5, 0xF9),    // #F1F5F9
        text_secondary: Color32::from_rgb(0x94, 0xA3, 0xB8),  // #94A3B8
        text_muted: Color32::from_rgb(0x76, 0x87, 0xA1),      // #7687A1 (WCAG AA on #161D2B)

        accent_sky: Color32::from_rgb(0x38, 0xBD, 0xF8),      // #38BDF8
        accent_indigo: Color32::from_rgb(0x81, 0x8C, 0xF8),   // #818CF8
        emerald: Color32::from_rgb(0x10, 0xB9, 0x81),         // #10B981
        amber: Color32::from_rgb(0xF5, 0x9E, 0x0B),           // #F59E0B
        rose: Color32::from_rgb(0xF4, 0x3F, 0x5E),            // #F43F5E
        teal: Color32::from_rgb(0x2D, 0xD4, 0xBF),            // #2DD4BF
        violet: Color32::from_rgb(0xA7, 0x8B, 0xFA),          // #A78BFA
    };

    /// Crisp Daylight Studio light palette — crisp white cards on cool slate canvas.
    pub const LIGHT: Self = Self {
        dark_mode: false,

        bg_canvas: Color32::from_rgb(0xF8, 0xFA, 0xFC),       // #F8FAFC
        bg_elevated: Color32::from_rgb(0xFF, 0xFF, 0xFF),     // #FFFFFF
        bg_header: Color32::from_rgb(0xFF, 0xFF, 0xFF),       // #FFFFFF
        surface_raised: Color32::from_rgb(0xF1, 0xF5, 0xF9),  // #F1F5F9
        bg_recessed: Color32::from_rgb(0xF1, 0xF5, 0xF9),     // #F1F5F9
        bg_row_stripe: Color32::from_rgb(0xF3, 0xF6, 0xFA),   // #F3F6FA
        bg_row_hover: Color32::from_rgb(0xED, 0xF2, 0xF7),    // #EDF2F7
        bg_row_selected: Color32::from_rgb(0xE0, 0xF2, 0xFE), // #E0F2FE
        bg_chip: Color32::from_rgb(0xF1, 0xF5, 0xF9),         // #F1F5F9
        bg_chip_active: Color32::from_rgb(0xE0, 0xF2, 0xFE),  // #E0F2FE
        track_bg: Color32::from_rgb(0xE2, 0xE8, 0xF0),        // #E2E8F0

        border: Color32::from_rgb(0xCB, 0xD5, 0xE1),          // #CBD5E1
        border_strong: Color32::from_rgb(0xCB, 0xD5, 0xE1),   // #CBD5E1
        border_subtle: Color32::from_rgb(0xE2, 0xE8, 0xF0),   // #E2E8F0
        row_separator: Color32::from_rgb(0xE6, 0xEC, 0xF2),   // #E6ECF2
        border_focus: Color32::from_rgb(0x02, 0x84, 0xC7),    // #0284C7
        selection_rail: Color32::from_rgb(0x02, 0x84, 0xC7),  // #0284C7

        text_primary: Color32::from_rgb(0x0F, 0x17, 0x2A),    // #0F172A
        text_secondary: Color32::from_rgb(0x47, 0x55, 0x69),  // #475569
        text_muted: Color32::from_rgb(0x5B, 0x6B, 0x82),      // #5B6B82 (WCAG AA on #F1F5F9)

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

    /// Blend `accent` over `bg_elevated` by `alpha` (`0.0..=1.0`) to produce an opaque tinted fill.
    pub fn tint(&self, accent: Color32, alpha: f32) -> Color32 {
        blend(self.bg_elevated, accent, alpha)
    }

    /// Subtle translucent pill background + crisp border + WCAG-AA foreground color for a semantic accent.
    pub fn pill_colors(&self, accent: Color32) -> (Color32, Color32, Color32) {
        if self.dark_mode {
            (
                blend(self.bg_elevated, accent, 0.14),
                blend(self.bg_elevated, accent, 0.36),
                lighten(accent, 0.14),
            )
        } else {
            (
                blend(self.bg_elevated, accent, 0.10),
                blend(self.bg_elevated, accent, 0.30),
                darken(accent, 0.18),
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
                DevCategory::System => Color32::from_rgb(0x76, 0x87, 0xA1),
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
                DevCategory::System => Color32::from_rgb(0x5B, 0x6B, 0x82),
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

/// Semantic tone for calm-until-hover [`ghost_action_button`] controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionTone {
    Danger,
    Warning,
    Neutral,
    Success,
    Accent,
}

impl ActionTone {
    /// Resolve this tone into a concrete semantic accent color from `palette`.
    pub fn accent(self, palette: &RadarPalette) -> Color32 {
        match self {
            ActionTone::Danger => palette.rose,
            ActionTone::Warning => palette.amber,
            ActionTone::Neutral => palette.text_secondary,
            ActionTone::Success => palette.emerald,
            ActionTone::Accent => palette.accent_sky,
        }
    }
}

/// Apply Dev Process Radar's typography, spacing, and Obsidian Dark / Daylight Studio Light theme.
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

    visuals.window_stroke = Stroke::new(1.0_f32, p.border_strong);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.window_shadow = Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(if dark_mode { 130 } else { 28 }),
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: Color32::from_black_alpha(if dark_mode { 96 } else { 22 }),
    };

    visuals.selection.bg_fill = p.bg_row_selected;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.selection_rail);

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
        style.spacing.scroll.bar_width = 5.5;
        style.spacing.scroll.floating = true;
        style.interaction.tooltip_delay = 0.35;

        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(15.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Body,
            FontId::new(13.0, FontFamily::Proportional),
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

fn lighten(c: Color32, amount: f32) -> Color32 {
    blend(c, Color32::WHITE, amount)
}

/// Paint a crisp 3px rounded left accent rail on a selected row (Linear / Raycast style).
pub fn paint_selection_rail(ui: &Ui, row_rect: Rect, palette: &RadarPalette) {
    let v_inset = if row_rect.height() >= 12.0 { 3.0 } else { 1.0 };
    let rail_rect = Rect::from_min_max(
        Pos2::new(row_rect.left() + 1.0, row_rect.top() + v_inset),
        Pos2::new(row_rect.left() + 4.0, row_rect.bottom() - v_inset),
    );
    if rail_rect.height() <= 0.0 || !ui.is_rect_visible(rail_rect) {
        return;
    }
    ui.painter()
        .rect_filled(rail_rect, CornerRadius::same(2), palette.selection_rail);
}

/// Paint a slim rounded micro progress bar (`2.5px`–`3.5px` tall) for inline RAM/CPU cells
/// and host telemetry meters.
pub fn paint_micro_bar(ui: &Ui, rect: Rect, ratio: f32, fill: Color32, track: Color32) {
    if rect.width() <= 0.5 || rect.height() <= 0.5 || !ui.is_rect_visible(rect) {
        return;
    }
    let radius = (rect.height() * 0.5).clamp(1.0, 4.0).round() as u8;
    let cr = CornerRadius::same(radius);
    let painter = ui.painter();

    painter.rect_filled(rect, cr, track);

    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if clamped > 0.001 {
        let min_sliver = rect.height().min(rect.width());
        let fill_w = (rect.width() * clamped).max(min_sliver).min(rect.width());
        let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
        painter.rect_filled(fill_rect, cr, fill);
    }
}

/// Paint a smooth vector area + line sparkline chart for live Process Inspector CPU/RAM telemetry.
pub fn paint_sparkline(
    ui: &Ui,
    rect: Rect,
    samples: &[f32],
    max_val: f32,
    stroke: Color32,
    fill_alpha: u8,
) {
    if rect.width() < 4.0 || rect.height() < 4.0 || !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let pad_y = 2.0_f32.min(rect.height() * 0.2);
    let top_y = rect.top() + pad_y;
    let bottom_y = rect.bottom() - pad_y;
    let usable_h = (bottom_y - top_y).max(1.0);

    if samples.is_empty() {
        painter.line_segment(
            [Pos2::new(rect.left(), bottom_y), Pos2::new(rect.right(), bottom_y)],
            Stroke::new(1.0_f32, stroke.linear_multiply(0.35)),
        );
        return;
    }

    let sample_peak = samples
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(0.0_f32, f32::max);
    let ceiling = max_val.max(sample_peak).max(1e-3);

    let map_y = |v: f32| -> f32 {
        let norm = if v.is_finite() {
            (v / ceiling).clamp(0.0, 1.0)
        } else {
            0.0
        };
        bottom_y - norm * usable_h
    };

    let points: Vec<Pos2> = if samples.len() == 1 {
        let y = map_y(samples[0]);
        vec![Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)]
    } else {
        let denom = (samples.len() - 1) as f32;
        samples
            .iter()
            .enumerate()
            .map(|(i, &val)| {
                let t = i as f32 / denom;
                Pos2::new(rect.left() + t * rect.width(), map_y(val))
            })
            .collect()
    };

    // Vertical fading translucent area gradient under the polyline
    if fill_alpha > 0 && points.len() >= 2 {
        let top_col = Color32::from_rgba_unmultiplied(stroke.r(), stroke.g(), stroke.b(), fill_alpha);
        let bot_col = Color32::TRANSPARENT;
        let mut mesh = Mesh::default();
        let base_y = rect.bottom();

        for seg in points.windows(2) {
            let p0 = seg[0];
            let p1 = seg[1];
            let b0 = Pos2::new(p0.x, base_y);
            let b1 = Pos2::new(p1.x, base_y);
            let idx = mesh.vertices.len() as u32;
            mesh.vertices.push(Vertex {
                pos: p0,
                uv: WHITE_UV,
                color: top_col,
            });
            mesh.vertices.push(Vertex {
                pos: p1,
                uv: WHITE_UV,
                color: top_col,
            });
            mesh.vertices.push(Vertex {
                pos: b1,
                uv: WHITE_UV,
                color: bot_col,
            });
            mesh.vertices.push(Vertex {
                pos: b0,
                uv: WHITE_UV,
                color: bot_col,
            });
            mesh.indices.extend_from_slice(&[idx, idx + 1, idx + 2, idx, idx + 2, idx + 3]);
        }
        painter.add(Shape::mesh(mesh));
    }

    // Crisp vector telemetry line
    painter.add(Shape::line(points.clone(), Stroke::new(1.5_f32, stroke)));

    // Live endpoint anchor dot with soft halo
    if let Some(&last) = points.last() {
        painter.circle_filled(last, 4.0, stroke.linear_multiply(0.26));
        painter.circle_filled(last, 2.0, stroke);
    }
}

/// Calm-until-hover action button that stays visually quiet at rest (`emphasized == false`)
/// and smoothly reveals its semantic tint when the row is hovered/selected (`emphasized == true`)
/// or when directly hovered.
pub fn ghost_action_button(
    ui: &mut Ui,
    label: &str,
    tone: ActionTone,
    emphasized: bool,
    palette: &RadarPalette,
) -> Response {
    let font = FontId::new(11.2, FontFamily::Proportional);
    let measure = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), palette.text_primary);
    let desired = Vec2::new((measure.size().x + 14.0).max(40.0), 22.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let pressed = response.is_pointer_button_down_on();
        let accent = tone.accent(palette);

        let (fill, border, fg) = if hovered || pressed {
            match tone {
                ActionTone::Neutral => (
                    if pressed {
                        palette.bg_chip_active
                    } else {
                        palette.bg_row_hover
                    },
                    palette.border_focus,
                    palette.text_primary,
                ),
                _ => {
                    if palette.dark_mode {
                        (
                            blend(palette.bg_elevated, accent, if pressed { 0.34 } else { 0.24 }),
                            lighten(accent, 0.08),
                            lighten(accent, 0.24),
                        )
                    } else {
                        (
                            blend(palette.bg_elevated, accent, if pressed { 0.22 } else { 0.15 }),
                            accent,
                            darken(accent, 0.22),
                        )
                    }
                }
            }
        } else if emphasized {
            match tone {
                ActionTone::Neutral => (palette.bg_chip, palette.border, palette.text_primary),
                _ => {
                    if palette.dark_mode {
                        (
                            blend(palette.bg_elevated, accent, 0.13),
                            blend(palette.bg_elevated, accent, 0.42),
                            lighten(accent, 0.14),
                        )
                    } else {
                        (
                            blend(palette.bg_elevated, accent, 0.09),
                            blend(palette.bg_elevated, accent, 0.34),
                            darken(accent, 0.16),
                        )
                    }
                }
            }
        } else {
            // Calm resting ghost state: eliminates loud red/orange button walls
            let quiet_fg = match tone {
                ActionTone::Neutral => palette.text_muted,
                _ => {
                    if palette.dark_mode {
                        blend(palette.text_muted, accent, 0.16)
                    } else {
                        blend(palette.text_secondary, accent, 0.10)
                    }
                }
            };
            (Color32::TRANSPARENT, palette.border_subtle, quiet_fg)
        };

        let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
        ui.painter().rect(
            rect,
            CornerRadius::same(5),
            fill,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg);
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Compact sleek host telemetry chip combining a muted label, crisp tabular monospace readout,
/// and a slim rounded micro progress bar.
pub fn host_meter_chip(
    ui: &mut Ui,
    label: &str,
    value_text: &str,
    ratio: f32,
    tone: Color32,
    palette: &RadarPalette,
) -> Response {
    let label_font = FontId::new(10.2, FontFamily::Proportional);
    let value_font = FontId::new(11.0, FontFamily::Monospace);

    let label_galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), label_font, palette.text_muted);
    let value_galley = ui
        .painter()
        .layout_no_wrap(value_text.to_string(), value_font, palette.text_primary);

    let bar_w = 34.0_f32;
    let bar_h = 3.5_f32;
    let pad_x = 8.0_f32;
    let gap_label_val = 5.0_f32;
    let gap_val_bar = 7.0_f32;

    let total_w = (pad_x * 2.0
        + label_galley.size().x
        + gap_label_val
        + value_galley.size().x
        + gap_val_bar
        + bar_w)
        .ceil();
    let total_h = 22.0_f32;

    let (rect, response) = ui.allocate_exact_size(Vec2::new(total_w, total_h), Sense::hover());

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let bg = if palette.dark_mode {
            palette.bg_recessed
        } else {
            palette.surface_raised
        };
        painter.rect(
            rect,
            CornerRadius::same(6),
            bg,
            Stroke::new(1.0_f32, palette.border_subtle),
            StrokeKind::Inside,
        );

        let cy = rect.center().y;
        let label_x = rect.left() + pad_x;
        let val_x = label_x + label_galley.size().x + gap_label_val;
        let bar_x = val_x + value_galley.size().x + gap_val_bar;

        painter.galley(
            Pos2::new(label_x, cy - label_galley.size().y * 0.5),
            label_galley,
            palette.text_muted,
        );
        painter.galley(
            Pos2::new(val_x, cy - value_galley.size().y * 0.5),
            value_galley,
            palette.text_primary,
        );

        let bar_rect = Rect::from_min_size(
            Pos2::new(bar_x, cy - bar_h * 0.5),
            Vec2::new(bar_w, bar_h),
        );
        paint_micro_bar(ui, bar_rect, ratio, tone, palette.track_bg);
    }

    response
}

/// Paint a crisp vector Sun (`dark_mode == true`, switches to Light) or Crescent Moon
/// (`dark_mode == false`, switches to Dark) icon centered inside `rect`.
pub fn paint_theme_icon(ui: &Ui, rect: Rect, dark_mode: bool, color: Color32) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let center = rect.center();
    let r = rect.width().min(rect.height()) * 0.44;
    if r < 2.0 {
        return;
    }

    if dark_mode {
        // Crisp minimalist Sun (center ring + 8 radial rays)
        let core_r = r * 0.44;
        painter.circle_stroke(center, core_r, Stroke::new(1.4_f32, color));

        let inner_ray = r * 0.72;
        let outer_ray = r * 1.02;
        for i in 0..8 {
            let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
            let (sin, cos) = angle.sin_cos();
            let p0 = Pos2::new(center.x + cos * inner_ray, center.y + sin * inner_ray);
            let p1 = Pos2::new(center.x + cos * outer_ray, center.y + sin * outer_ray);
            painter.line_segment([p0, p1], Stroke::new(1.35_f32, color));
        }
    } else {
        // Crisp vector Crescent Moon (exact two-circle intersection outline + subtle fill)
        paint_crescent_moon(painter, center, r * 0.92, color, true);
    }
}

/// Paint a refined layered Zero-Wake dormant emblem (concentric ambient glow rings + cardinal
/// radar ticks + calm crescent moon core + dormant pulse blip) for the WSL Stopped card.
pub fn paint_zero_wake_emblem(ui: &Ui, center: Pos2, radius: f32, palette: &RadarPalette) {
    let bounds = Rect::from_center_size(center, Vec2::splat(radius * 2.2));
    if radius < 4.0 || !ui.is_rect_visible(bounds) {
        return;
    }
    let painter = ui.painter();
    let accent = palette.teal;
    let base = palette.bg_elevated;

    // Layer 1: Soft outer ambient glow disc + hairline ring
    let outer_fill = blend(base, accent, if palette.dark_mode { 0.07 } else { 0.05 });
    let outer_ring = blend(base, accent, if palette.dark_mode { 0.22 } else { 0.20 });
    painter.circle_filled(center, radius, outer_fill);
    painter.circle_stroke(center, radius, Stroke::new(1.0_f32, outer_ring));

    // Layer 2: Middle dormant radar ring + 4 subtle cardinal tick marks
    let mid_r = radius * 0.72;
    let mid_fill = blend(base, accent, if palette.dark_mode { 0.11 } else { 0.09 });
    let mid_ring = blend(base, accent, if palette.dark_mode { 0.34 } else { 0.28 });
    painter.circle_filled(center, mid_r, mid_fill);
    painter.circle_stroke(center, mid_r, Stroke::new(1.0_f32, mid_ring));

    let tick_col = blend(base, accent, if palette.dark_mode { 0.42 } else { 0.36 });
    for i in 0..4 {
        let angle = (i as f32) * std::f32::consts::FRAC_PI_2;
        let (sin, cos) = angle.sin_cos();
        let p0 = Pos2::new(center.x + cos * (mid_r - 3.0), center.y + sin * (mid_r - 3.0));
        let p1 = Pos2::new(center.x + cos * (mid_r + 3.0), center.y + sin * (mid_r + 3.0));
        painter.line_segment([p0, p1], Stroke::new(1.1_f32, tick_col));
    }

    // Layer 3: Elevated central medallion disc
    let core_r = radius * 0.44;
    let core_fill = if palette.dark_mode {
        palette.surface_raised
    } else {
        palette.bg_elevated
    };
    let core_stroke = blend(base, accent, if palette.dark_mode { 0.60 } else { 0.52 });
    painter.circle_filled(center, core_r, core_fill);
    painter.circle_stroke(center, core_r, Stroke::new(1.3_f32, core_stroke));

    // Calm dormant crescent glyph inside medallion
    let glyph_col = if palette.dark_mode {
        lighten(accent, 0.16)
    } else {
        darken(accent, 0.12)
    };
    paint_crescent_moon(painter, center, core_r * 0.56, glyph_col, true);

    // Subtle dormant satellite indicator blip on the middle ring (-38 deg)
    let blip_angle = -0.66_f32;
    let blip_pos = Pos2::new(
        center.x + mid_r * blip_angle.cos(),
        center.y + mid_r * blip_angle.sin(),
    );
    painter.circle_filled(blip_pos, 4.6, palette.emerald.linear_multiply(0.24));
    painter.circle_filled(blip_pos, 2.3, palette.emerald);
}

/// Geometrically exact concave crescent moon rendered via triangle-strip mesh + closed outline.
fn paint_crescent_moon(
    painter: &egui::Painter,
    center: Pos2,
    r: f32,
    color: Color32,
    soft_fill: bool,
) {
    let theta = -std::f32::consts::FRAC_PI_4; // cutout offset toward upper-right
    let d = r * 0.64;
    let r2 = r * 0.84;
    let cos_alpha = ((r * r + d * d - r2 * r2) / (2.0 * r * d)).clamp(-1.0, 1.0);
    let alpha = cos_alpha.acos();

    let c2 = Pos2::new(center.x + d * theta.cos(), center.y + d * theta.sin());

    let outer_start = theta + alpha;
    let outer_end = theta + std::f32::consts::TAU - alpha;

    let p_start = Pos2::new(
        center.x + r * outer_start.cos(),
        center.y + r * outer_start.sin(),
    );
    let p_end = Pos2::new(
        center.x + r * outer_end.cos(),
        center.y + r * outer_end.sin(),
    );

    let a_start = (p_start.y - c2.y).atan2(p_start.x - c2.x);
    let a_end = (p_end.y - c2.y).atan2(p_end.x - c2.x);
    let mut delta_inner = a_end - a_start;
    while delta_inner > std::f32::consts::PI {
        delta_inner -= std::f32::consts::TAU;
    }
    while delta_inner < -std::f32::consts::PI {
        delta_inner += std::f32::consts::TAU;
    }

    const STEPS: usize = 16;
    let mut outer_pts = Vec::with_capacity(STEPS + 1);
    let mut inner_pts = Vec::with_capacity(STEPS + 1);
    for i in 0..=STEPS {
        let t = i as f32 / STEPS as f32;
        let ao = outer_start + (outer_end - outer_start) * t;
        outer_pts.push(Pos2::new(center.x + r * ao.cos(), center.y + r * ao.sin()));

        let ai = a_start + delta_inner * t;
        inner_pts.push(Pos2::new(c2.x + r2 * ai.cos(), c2.y + r2 * ai.sin()));
    }

    if soft_fill {
        let fill_col = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 38);
        let mut mesh = Mesh::default();
        for i in 0..STEPS {
            let idx = mesh.vertices.len() as u32;
            mesh.vertices.push(Vertex {
                pos: outer_pts[i],
                uv: WHITE_UV,
                color: fill_col,
            });
            mesh.vertices.push(Vertex {
                pos: outer_pts[i + 1],
                uv: WHITE_UV,
                color: fill_col,
            });
            mesh.vertices.push(Vertex {
                pos: inner_pts[i + 1],
                uv: WHITE_UV,
                color: fill_col,
            });
            mesh.vertices.push(Vertex {
                pos: inner_pts[i],
                uv: WHITE_UV,
                color: fill_col,
            });
            mesh.indices
                .extend_from_slice(&[idx, idx + 1, idx + 2, idx, idx + 2, idx + 3]);
        }
        painter.add(Shape::mesh(mesh));
    }

    // Closed crisp outline tracing outer arc forward and inner arc back
    let mut outline = Vec::with_capacity(STEPS * 2);
    outline.extend_from_slice(&outer_pts);
    for p in inner_pts.iter().skip(1).take(STEPS.saturating_sub(1)).rev() {
        outline.push(*p);
    }
    painter.add(Shape::Path(PathShape::closed_line(
        outline,
        Stroke::new(1.35_f32, color),
    )));
}

/// Render a non-interactive rounded semantic pill badge (runtime, protocol, trust, status).
///
/// Uses `layout_no_wrap` + `allocate_exact_size` so the pill always stays tightly sized
/// inside `right_to_left`, `vertical_centered`, and table cell layouts.
pub fn badge_pill(ui: &mut Ui, text: &str, accent: Color32, p: &RadarPalette, mono: bool) {
    let (bg, border, fg) = p.pill_colors(accent);
    let font = if mono {
        FontId::new(10.6, FontFamily::Monospace)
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
        FontId::new(11.0, FontFamily::Monospace)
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
        lighten(accent, 0.14)
    } else {
        darken(accent, 0.16)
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
                blend(p.bg_elevated, accent, if p.dark_mode { 0.26 } else { 0.16 })
            } else {
                base
            };
            let s = if response.hovered() {
                accent
            } else {
                blend(p.bg_elevated, accent, 0.38)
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
    let font = FontId::new(10.2, FontFamily::Monospace);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, p.text_secondary);
    let desired = galley.size() + Vec2::new(10.0, 4.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());

    if ui.is_rect_visible(rect) {
        let fill = if p.dark_mode {
            p.surface_raised
        } else {
            p.bg_elevated
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(4),
            fill,
            Stroke::new(1.0_f32, p.border),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, p.text_secondary);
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
            let luma = (color.r() as u16 + color.g() as u16 + color.b() as u16) / 3;
            if luma >= 128 {
                lighten(color, 0.45)
            } else {
                darken(color, 0.45)
            }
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
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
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
            p.surface_raised,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn relative_luminance(c: Color32) -> f32 {
        fn channel(v: u8) -> f32 {
            let s = v as f32 / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
    }

    fn contrast_ratio(a: Color32, b: Color32) -> f32 {
        let la = relative_luminance(a);
        let lb = relative_luminance(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn dark_and_light_palettes_meet_wcag_aa_text_contrast() {
        for p in [RadarPalette::DARK, RadarPalette::LIGHT] {
            for surface in [p.bg_canvas, p.bg_elevated, p.surface_raised] {
                assert!(
                    contrast_ratio(p.text_primary, surface) >= 12.0,
                    "primary text contrast too low (dark={})",
                    p.dark_mode
                );
                assert!(
                    contrast_ratio(p.text_secondary, surface) >= 6.0,
                    "secondary text contrast too low (dark={})",
                    p.dark_mode
                );
                assert!(
                    contrast_ratio(p.text_muted, surface) >= 4.5,
                    "muted text contrast below WCAG AA 4.5:1 (dark={}): {:.2}",
                    p.dark_mode,
                    contrast_ratio(p.text_muted, surface)
                );
            }
        }
    }

    #[test]
    fn new_theme_primitives_render_cleanly_in_dark_and_light_modes() {
        let ctx = egui::Context::default();
        for dark in [true, false] {
            apply_theme_mode(&ctx, dark);
            let p: Palette = RadarPalette::for_mode(dark);
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let row = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(400.0, 44.0));
                    paint_selection_rail(ui, row, &p);

                    let bar = Rect::from_min_size(Pos2::new(10.0, 60.0), Vec2::new(80.0, 3.0));
                    paint_micro_bar(ui, bar, 0.65, p.accent_sky, p.track_bg);
                    paint_micro_bar(ui, bar, f32::NAN, p.rose, p.track_bg);

                    let spark = Rect::from_min_size(Pos2::new(10.0, 72.0), Vec2::new(120.0, 28.0));
                    paint_sparkline(ui, spark, &[4.0, 8.5, 6.0, 12.2, 9.8], 25.0, p.accent_sky, 48);
                    paint_sparkline(ui, spark, &[], 25.0, p.emerald, 40);
                    paint_sparkline(ui, spark, &[5.0], 25.0, p.amber, 40);

                    for tone in [
                        ActionTone::Danger,
                        ActionTone::Warning,
                        ActionTone::Neutral,
                        ActionTone::Success,
                        ActionTone::Accent,
                    ] {
                        let _ = ghost_action_button(ui, "Kill", tone, false, &p);
                        let _ = ghost_action_button(ui, "Kill", tone, true, &p);
                    }

                    let _ = host_meter_chip(ui, "RAM", "42%", 0.42, p.accent_sky, &p);
                    let icon_rect = Rect::from_min_size(Pos2::new(10.0, 150.0), Vec2::splat(18.0));
                    paint_theme_icon(ui, icon_rect, dark, p.text_primary);
                    paint_zero_wake_emblem(ui, Pos2::new(80.0, 210.0), 32.0, &p);
                });
            });
        }
    }
}
