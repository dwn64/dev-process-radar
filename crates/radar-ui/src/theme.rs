//! Visual design system for **Dev Process Radar** — inspired by **Linear** & **OrbStack**.
//!
//! Pure neutral Carbon Dark & Studio Paper Light palettes (zero muddy blue cast),
//! restrained semantic accents, borderless soft-tinted tags, hover-revealed ghost actions,
//! minimalist 14px vector navigation icons, and precision telemetry sparklines.

use egui::{
    epaint::{Mesh, PathShape, Vertex, WHITE_UV},
    Align2, Color32, CornerRadius, FontFamily, FontId, Margin, Pos2, Rect, Response, RichText,
    Sense, Shadow, Shape, Stroke, StrokeKind, TextStyle, Ui, Vec2, Visuals,
};
use radar_core::{
    ContainerRuntime, ContainerState, DevCategory, ProcessInfo, Protocol, TrustStatus,
};

/// Convenient alias for [`RadarPalette`] used across UI components.
pub type Palette = RadarPalette;

/// Minimalist vector icon identifiers for sidebar navigation and chrome controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavIcon {
    Processes,
    Ports,
    Wsl,
}

/// Complete semantic color palette for a theme mode (Carbon Dark or Studio Paper Light).
#[derive(Debug, Clone, Copy)]
pub struct RadarPalette {
    pub dark_mode: bool,

    // Layered neutral surfaces (pure graphite/paper — no saturated blue cast)
    pub bg_sidebar: Color32,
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

    // Hairlines & borders
    pub border: Color32,
    pub border_strong: Color32,
    pub border_subtle: Color32,
    pub row_separator: Color32,
    pub border_focus: Color32,
    pub selection_rail: Color32,

    // Typography (WCAG AA+ across all surfaces)
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,

    // Restrained semantic accents
    pub accent_sky: Color32,
    pub accent_indigo: Color32,
    pub emerald: Color32,
    pub amber: Color32,
    pub rose: Color32,
    pub teal: Color32,
    pub violet: Color32,
}

impl RadarPalette {
    /// Pure neutral Carbon Dark palette (Linear / Raycast / OrbStack inspired).
    pub const DARK: Self = Self {
        dark_mode: true,

        bg_sidebar: Color32::from_rgb(0x11, 0x11, 0x14),      // #111114
        bg_canvas: Color32::from_rgb(0x15, 0x15, 0x18),       // #151518
        bg_elevated: Color32::from_rgb(0x1B, 0x1B, 0x1F),     // #1B1B1F
        bg_header: Color32::from_rgb(0x15, 0x15, 0x18),       // #151518
        surface_raised: Color32::from_rgb(0x21, 0x21, 0x26),  // #212126
        bg_recessed: Color32::from_rgb(0x10, 0x10, 0x13),     // #101013
        bg_row_stripe: Color32::from_rgb(0x17, 0x17, 0x1B),   // #17171B
        bg_row_hover: Color32::from_rgb(0x1E, 0x1E, 0x23),    // #1E1E23
        bg_row_selected: Color32::from_rgb(0x1C, 0x25, 0x35), // #1C2535
        bg_chip: Color32::from_rgb(0x1E, 0x1E, 0x23),         // #1E1E23
        bg_chip_active: Color32::from_rgb(0x22, 0x2D, 0x40),  // #222D40
        track_bg: Color32::from_rgb(0x29, 0x29, 0x30),        // #292930

        border: Color32::from_rgb(0x2E, 0x2E, 0x36),          // #2E2E36
        border_strong: Color32::from_rgb(0x38, 0x38, 0x42),   // #383842
        border_subtle: Color32::from_rgb(0x23, 0x23, 0x29),   // #232329
        row_separator: Color32::from_rgb(0x1D, 0x1D, 0x22),   // #1D1D22
        border_focus: Color32::from_rgb(0x5E, 0x9E, 0xFF),    // #5E9EFF
        selection_rail: Color32::from_rgb(0x5E, 0x9E, 0xFF),  // #5E9EFF

        text_primary: Color32::from_rgb(0xF3, 0xF3, 0xF6),    // #F3F3F6
        text_secondary: Color32::from_rgb(0xA4, 0xA5, 0xB2),  // #A4A5B2
        text_muted: Color32::from_rgb(0x8C, 0x8E, 0x9C),      // #8C8E9C (>= 4.8:1 on #212126)

        accent_sky: Color32::from_rgb(0x5E, 0x9E, 0xFF),      // #5E9EFF
        accent_indigo: Color32::from_rgb(0x88, 0x92, 0xF8),   // #8892F8
        emerald: Color32::from_rgb(0x34, 0xC7, 0x7B),         // #34C77B
        amber: Color32::from_rgb(0xE8, 0xA8, 0x38),           // #E8A838
        rose: Color32::from_rgb(0xE8, 0x56, 0x6A),            // #E8566A
        teal: Color32::from_rgb(0x3A, 0xC4, 0xAF),            // #3AC4AF
        violet: Color32::from_rgb(0xA2, 0x8B, 0xFA),          // #A28BFA
    };

    /// Clean Studio Paper light palette — pure white canvas with neutral stone sidebar.
    pub const LIGHT: Self = Self {
        dark_mode: false,

        bg_sidebar: Color32::from_rgb(0xF4, 0xF4, 0xF6),      // #F4F4F6
        bg_canvas: Color32::from_rgb(0xFF, 0xFF, 0xFF),       // #FFFFFF
        bg_elevated: Color32::from_rgb(0xFA, 0xFA, 0xFB),     // #FAFAFB
        bg_header: Color32::from_rgb(0xFF, 0xFF, 0xFF),       // #FFFFFF
        surface_raised: Color32::from_rgb(0xF2, 0xF3, 0xF6),  // #F2F3F6
        bg_recessed: Color32::from_rgb(0xF4, 0xF5, 0xF7),     // #F4F5F7
        bg_row_stripe: Color32::from_rgb(0xFA, 0xFA, 0xFC),   // #FAFAFC
        bg_row_hover: Color32::from_rgb(0xF4, 0xF5, 0xF8),    // #F4F5F8
        bg_row_selected: Color32::from_rgb(0xEB, 0xF3, 0xFF), // #EBF3FF
        bg_chip: Color32::from_rgb(0xF2, 0xF3, 0xF6),         // #F2F3F6
        bg_chip_active: Color32::from_rgb(0xE3, 0xEE, 0xFF),  // #E3EEFF
        track_bg: Color32::from_rgb(0xE4, 0xE6, 0xEC),        // #E4E6EC

        border: Color32::from_rgb(0xD8, 0xDA, 0xE2),          // #D8DAE2
        border_strong: Color32::from_rgb(0xC8, 0xCB, 0xD6),   // #C8CBD6
        border_subtle: Color32::from_rgb(0xE9, 0xEA, 0xEF),   // #E9EAEF
        row_separator: Color32::from_rgb(0xF0, 0xF1, 0xF5),   // #F0F1F5
        border_focus: Color32::from_rgb(0x25, 0x6F, 0xE8),    // #256FE8
        selection_rail: Color32::from_rgb(0x25, 0x6F, 0xE8),  // #256FE8

        text_primary: Color32::from_rgb(0x14, 0x15, 0x19),    // #141519
        text_secondary: Color32::from_rgb(0x4E, 0x51, 0x5D),  // #4E515D
        text_muted: Color32::from_rgb(0x60, 0x64, 0x72),      // #606472 (>= 5.1:1 on #F2F3F6)

        accent_sky: Color32::from_rgb(0x25, 0x6F, 0xE8),      // #256FE8
        accent_indigo: Color32::from_rgb(0x4F, 0x46, 0xE5),   // #4F46E5
        emerald: Color32::from_rgb(0x0E, 0x8F, 0x56),         // #0E8F56
        amber: Color32::from_rgb(0xC4, 0x72, 0x0A),           // #C4720A
        rose: Color32::from_rgb(0xD4, 0x26, 0x45),            // #D42645
        teal: Color32::from_rgb(0x0F, 0x8A, 0x7E),            // #0F8A7E
        violet: Color32::from_rgb(0x73, 0x3C, 0xDF),          // #733CDF
    };

    pub const fn for_mode(dark_mode: bool) -> Self {
        if dark_mode {
            Self::DARK
        } else {
            Self::LIGHT
        }
    }

    /// Blend `accent` over `bg_elevated` by `alpha` (`0.0..=1.0`).
    pub fn tint(&self, accent: Color32, alpha: f32) -> Color32 {
        blend(self.bg_elevated, accent, alpha)
    }

    /// Refined soft-tinted pill colors `(fill, subtle_border, legible_fg)` for a semantic accent.
    pub fn pill_colors(&self, accent: Color32) -> (Color32, Color32, Color32) {
        if self.dark_mode {
            (
                blend(self.bg_canvas, accent, 0.14),
                blend(self.bg_canvas, accent, 0.26),
                lighten(accent, 0.16),
            )
        } else {
            (
                blend(self.bg_canvas, accent, 0.10),
                blend(self.bg_canvas, accent, 0.22),
                darken(accent, 0.14),
            )
        }
    }

    /// Restrained semantic color for a [`DevCategory`] runtime tag / indicator dot.
    pub fn category_color(&self, category: DevCategory) -> Color32 {
        if self.dark_mode {
            match category {
                DevCategory::NodeJs => Color32::from_rgb(0x3D, 0xCC, 0x86),
                DevCategory::Python => Color32::from_rgb(0xE8, 0xB8, 0x44),
                DevCategory::Rust => Color32::from_rgb(0xEB, 0x8E, 0x4B),
                DevCategory::Go => Color32::from_rgb(0x45, 0xC6, 0xDF),
                DevCategory::Java => Color32::from_rgb(0xE8, 0x71, 0x71),
                DevCategory::Ruby => Color32::from_rgb(0xE8, 0x6F, 0x85),
                DevCategory::Php => Color32::from_rgb(0x9E, 0x8C, 0xF5),
                DevCategory::DotNet => Color32::from_rgb(0xB3, 0x8A, 0xF7),
                DevCategory::Database => Color32::from_rgb(0x84, 0x90, 0xF5),
                DevCategory::Container => Color32::from_rgb(0x5E, 0x9E, 0xFF),
                DevCategory::Wsl => Color32::from_rgb(0x3A, 0xC4, 0xAF),
                DevCategory::WebServer => Color32::from_rgb(0x34, 0xC7, 0x7B),
                DevCategory::BuildTool => Color32::from_rgb(0xE8, 0xA8, 0x38),
                DevCategory::Editor => Color32::from_rgb(0x6D, 0xA4, 0xF8),
                DevCategory::Terminal => Color32::from_rgb(0x9A, 0x9C, 0xAA),
                DevCategory::System => Color32::from_rgb(0x84, 0x86, 0x94),
                DevCategory::Other => Color32::from_rgb(0x9A, 0x9C, 0xAA),
            }
        } else {
            match category {
                DevCategory::NodeJs => Color32::from_rgb(0x0E, 0x8F, 0x56),
                DevCategory::Python => Color32::from_rgb(0xB0, 0x64, 0x0A),
                DevCategory::Rust => Color32::from_rgb(0xBF, 0x49, 0x15),
                DevCategory::Go => Color32::from_rgb(0x0D, 0x78, 0x94),
                DevCategory::Java => Color32::from_rgb(0xB8, 0x25, 0x25),
                DevCategory::Ruby => Color32::from_rgb(0xB8, 0x1D, 0x42),
                DevCategory::Php => Color32::from_rgb(0x69, 0x33, 0xCC),
                DevCategory::DotNet => Color32::from_rgb(0x79, 0x2B, 0xC9),
                DevCategory::Database => Color32::from_rgb(0x43, 0x3C, 0xC7),
                DevCategory::Container => Color32::from_rgb(0x25, 0x6F, 0xE8),
                DevCategory::Wsl => Color32::from_rgb(0x0F, 0x8A, 0x7E),
                DevCategory::WebServer => Color32::from_rgb(0x0C, 0x7D, 0x4E),
                DevCategory::BuildTool => Color32::from_rgb(0xA6, 0x63, 0x09),
                DevCategory::Editor => Color32::from_rgb(0x24, 0x5A, 0xCC),
                DevCategory::Terminal => Color32::from_rgb(0x4E, 0x51, 0x5D),
                DevCategory::System => Color32::from_rgb(0x60, 0x64, 0x72),
                DevCategory::Other => Color32::from_rgb(0x4E, 0x51, 0x5D),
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

    /// Memory telemetry color (calm neutral below 512 MB, amber >= 512 MB, coral >= 1.5 GB).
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

    /// CPU telemetry color (calm below 15%, amber >= 15%, coral >= 40%).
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

/// Semantic tone for hover-revealed [`ghost_action_button`] controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionTone {
    Danger,
    Warning,
    Neutral,
    Success,
    Accent,
}

impl ActionTone {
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

/// Apply Dev Process Radar's typography, spacing, and Carbon Dark / Studio Paper Light visuals.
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
        offset: [0, 12],
        blur: 32,
        spread: 0,
        color: Color32::from_black_alpha(if dark_mode { 140 } else { 24 }),
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(if dark_mode { 100 } else { 18 }),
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
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border_subtle);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = p.bg_row_hover;
    visuals.widgets.hovered.weak_bg_fill = p.bg_row_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.border_strong);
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

    visuals.striped = false;
    visuals.text_cursor.stroke = Stroke::new(1.5_f32, p.accent_sky);
    visuals.text_cursor.blink = false;

    ctx.set_visuals(visuals);

    ctx.style_mut(|style| {
        style.animation_time = 0.0;
        style.scroll_animation = egui::style::ScrollAnimation::none();
        style.spacing.item_spacing = Vec2::new(10.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);
        style.spacing.window_margin = Margin::same(16);
        style.spacing.scroll = egui::style::ScrollStyle::solid();
        style.spacing.scroll.bar_width = 7.0;
        style.spacing.scroll.bar_inner_margin = 4.0;
        style.spacing.scroll.bar_outer_margin = 2.0;
        style.spacing.scroll.handle_min_length = 24.0;
        style.interaction.tooltip_delay = 0.35;

        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(18.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Body,
            FontId::new(14.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(13.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(12.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(13.5, FontFamily::Monospace),
        );
    });
}

/// Scroll source configuration disabling kinetic drag-fling smoothing for static precision.
pub(crate) fn static_scroll_source() -> egui::scroll_area::ScrollSource {
    egui::scroll_area::ScrollSource {
        scroll_bar: true,
        drag: false,
        mouse_wheel: true,
    }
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

pub(crate) fn darken(c: Color32, amount: f32) -> Color32 {
    let k = (1.0 - amount).clamp(0.0, 1.0);
    Color32::from_rgb(
        (c.r() as f32 * k).round() as u8,
        (c.g() as f32 * k).round() as u8,
        (c.b() as f32 * k).round() as u8,
    )
}

pub(crate) fn lighten(c: Color32, amount: f32) -> Color32 {
    blend(c, Color32::WHITE, amount)
}

/// Paint a crisp 2.5px rounded left accent rail on a selected row.
pub fn paint_selection_rail(ui: &Ui, row_rect: Rect, palette: &RadarPalette) {
    let v_inset = if row_rect.height() >= 14.0 { 5.0 } else { 1.0 };
    let rail_rect = Rect::from_min_max(
        Pos2::new(row_rect.left() + 1.0, row_rect.top() + v_inset),
        Pos2::new(row_rect.left() + 3.5, row_rect.bottom() - v_inset),
    );
    if rail_rect.height() <= 0.0 || !ui.is_rect_visible(rail_rect) {
        return;
    }
    ui.painter()
        .rect_filled(rail_rect, CornerRadius::same(2), palette.selection_rail);
}

/// Paint a minimalist 14px vector navigation icon for the sidebar.
pub fn paint_nav_icon(ui: &Ui, rect: Rect, icon: NavIcon, color: Color32) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.5;
    let stroke = Stroke::new(1.35_f32, color);

    match icon {
        NavIcon::Processes => {
            // Minimalist terminal/activity pulse frame
            let box_r = Rect::from_center_size(c, Vec2::new(s * 1.65, s * 1.35));
            painter.rect_stroke(box_r, CornerRadius::same(2), stroke, StrokeKind::Inside);
            // Crisp activity pulse inside
            let pts = vec![
                Pos2::new(box_r.left() + 2.5, c.y + 0.5),
                Pos2::new(c.x - 1.8, c.y + 0.5),
                Pos2::new(c.x - 0.5, c.y - 2.6),
                Pos2::new(c.x + 1.1, c.y + 2.4),
                Pos2::new(c.x + 2.3, c.y + 0.5),
                Pos2::new(box_r.right() - 2.5, c.y + 0.5),
            ];
            painter.add(Shape::line(pts, Stroke::new(1.25_f32, color)));
        }
        NavIcon::Ports => {
            // Minimalist socket/network ring + radiating plug nodes
            let r = s * 0.42;
            painter.circle_stroke(c, r, stroke);
            painter.circle_filled(c, 1.3, color);
            for angle in [0.0_f32, std::f32::consts::FRAC_PI_2, std::f32::consts::PI, 3.0 * std::f32::consts::FRAC_PI_2] {
                let (sn, cs) = angle.sin_cos();
                let p0 = Pos2::new(c.x + cs * (r + 0.6), c.y + sn * (r + 0.6));
                let p1 = Pos2::new(c.x + cs * (s * 0.86), c.y + sn * (s * 0.86));
                painter.line_segment([p0, p1], Stroke::new(1.3_f32, color));
            }
        }
        NavIcon::Wsl => {
            // Minimalist isometric container cube
            let rx = s * 0.72;
            let ry = s * 0.42;
            let top = Pos2::new(c.x, c.y - s * 0.78);
            let right = Pos2::new(c.x + rx, c.y - ry * 0.5);
            let bot_r = Pos2::new(c.x + rx, c.y + ry * 0.9);
            let bot = Pos2::new(c.x, c.y + s * 0.78);
            let bot_l = Pos2::new(c.x - rx, c.y + ry * 0.9);
            let left = Pos2::new(c.x - rx, c.y - ry * 0.5);
            let mid = Pos2::new(c.x, c.y + ry * 0.12);

            let hex = vec![top, right, bot_r, bot, bot_l, left];
            painter.add(Shape::closed_line(hex, stroke));
            painter.line_segment([left, mid], Stroke::new(1.15_f32, color));
            painter.line_segment([right, mid], Stroke::new(1.15_f32, color));
            painter.line_segment([mid, bot], Stroke::new(1.15_f32, color));
        }
    }
}

/// Paint a slim rounded micro progress bar (`2.5px`–`3.5px` tall) for inline RAM/CPU cells
/// and sidebar host telemetry meters.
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
            Stroke::new(1.0_f32, stroke.linear_multiply(0.30)),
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

    // Subtle fading translucent area gradient under the polyline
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
            mesh.indices
                .extend_from_slice(&[idx, idx + 1, idx + 2, idx, idx + 2, idx + 3]);
        }
        painter.add(Shape::mesh(mesh));
    }

    painter.add(Shape::line(points.clone(), Stroke::new(1.5_f32, stroke)));

    if let Some(&last) = points.last() {
        painter.circle_filled(last, 3.8, stroke.linear_multiply(0.24));
        painter.circle_filled(last, 1.9, stroke);
    }
}

/// Hover-revealed ghost action button: completely invisible at rest when `emphasized == false`
/// (eliminating noisy button borders across every table row), cleanly revealed on row hover/selection.
pub fn ghost_action_button(
    ui: &mut Ui,
    label: &str,
    tone: ActionTone,
    emphasized: bool,
    palette: &RadarPalette,
) -> Response {
    let font = FontId::new(12.5, FontFamily::Proportional);
    let measure = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), palette.text_primary);
    let desired = Vec2::new((measure.size().x + 20.0).max(50.0), 30.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let pressed = response.is_pointer_button_down_on();
        let accent = tone.accent(palette);

        if hovered || pressed {
            let (fill, border, fg) = match tone {
                ActionTone::Neutral => (
                    if pressed {
                        palette.bg_chip_active
                    } else {
                        palette.surface_raised
                    },
                    palette.border_strong,
                    palette.text_primary,
                ),
                _ => {
                    if palette.dark_mode {
                        (
                            blend(palette.bg_elevated, accent, if pressed { 0.30 } else { 0.20 }),
                            blend(palette.bg_elevated, accent, 0.55),
                            lighten(accent, 0.22),
                        )
                    } else {
                        (
                            blend(palette.bg_canvas, accent, if pressed { 0.20 } else { 0.13 }),
                            blend(palette.bg_canvas, accent, 0.45),
                            darken(accent, 0.18),
                        )
                    }
                }
            };
            let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
            ui.painter().rect(
                rect,
                CornerRadius::same(7),
                fill,
                Stroke::new(1.0_f32, border),
                StrokeKind::Inside,
            );
            ui.painter()
                .galley(rect.center() - galley.size() * 0.5, galley, fg);
        } else if emphasized {
            let (fill, border, fg) = match tone {
                ActionTone::Neutral => (
                    palette.surface_raised,
                    palette.border_subtle,
                    palette.text_primary,
                ),
                _ => {
                    if palette.dark_mode {
                        (
                            blend(palette.bg_canvas, accent, 0.12),
                            blend(palette.bg_canvas, accent, 0.28),
                            lighten(accent, 0.14),
                        )
                    } else {
                        (
                            blend(palette.bg_canvas, accent, 0.08),
                            blend(palette.bg_canvas, accent, 0.24),
                            darken(accent, 0.14),
                        )
                    }
                }
            };
            let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
            ui.painter().rect(
                rect,
                CornerRadius::same(7),
                fill,
                Stroke::new(1.0_f32, border),
                StrokeKind::Inside,
            );
            ui.painter()
                .galley(rect.center() - galley.size() * 0.5, galley, fg);
        }
        // When `!emphasized && !hovered`: paint nothing — serene, clutter-free resting table!
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Card-level action button: calm neutral pill at rest (so cards have discoverable actions
/// without empty right-margin gaps) that shifts to its semantic `tone` when `emphasized`
/// (card hovered/selected) or hovered directly.
pub fn card_action_button(
    ui: &mut Ui,
    label: &str,
    tone: ActionTone,
    emphasized: bool,
    palette: &RadarPalette,
) -> Response {
    let font = FontId::new(12.5, FontFamily::Proportional);
    let measure = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), palette.text_primary);
    let desired = Vec2::new((measure.size().x + 22.0).max(52.0), 30.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let pressed = response.is_pointer_button_down_on();
        let accent = tone.accent(palette);

        let (fill, border, fg) = if hovered || pressed || emphasized {
            match tone {
                ActionTone::Neutral => (
                    if pressed {
                        palette.bg_chip_active
                    } else if hovered {
                        palette.bg_row_hover
                    } else {
                        palette.surface_raised
                    },
                    palette.border_strong,
                    palette.text_primary,
                ),
                _ => {
                    let active_strength = hovered || pressed;
                    if palette.dark_mode {
                        (
                            blend(
                                palette.bg_elevated,
                                accent,
                                if pressed {
                                    0.30
                                } else if active_strength {
                                    0.22
                                } else {
                                    0.14
                                },
                            ),
                            blend(
                                palette.bg_elevated,
                                accent,
                                if active_strength { 0.55 } else { 0.32 },
                            ),
                            lighten(accent, if active_strength { 0.22 } else { 0.14 }),
                        )
                    } else {
                        (
                            blend(
                                palette.bg_canvas,
                                accent,
                                if pressed {
                                    0.20
                                } else if active_strength {
                                    0.14
                                } else {
                                    0.08
                                },
                            ),
                            blend(
                                palette.bg_canvas,
                                accent,
                                if active_strength { 0.45 } else { 0.26 },
                            ),
                            darken(accent, if active_strength { 0.18 } else { 0.14 }),
                        )
                    }
                }
            }
        } else {
            (
                palette.surface_raised,
                palette.border_subtle,
                palette.text_secondary,
            )
        };

        let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
        ui.painter().rect(
            rect,
            CornerRadius::same(7),
            fill,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg);
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Subtle three-dot (`⋯`) action menu trigger replacing exposed destructive row/card buttons.
pub fn more_actions_button(
    ui: &mut Ui,
    emphasized: bool,
    menu_open: bool,
    p: &RadarPalette,
) -> Response {
    let desired = Vec2::splat(26.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let pressed = response.is_pointer_button_down_on();
        let active = menu_open || pressed;

        let (fill, border, dot_color) = if active {
            (
                p.bg_chip_active,
                blend(p.border, p.accent_sky, 0.55),
                p.text_primary,
            )
        } else if hovered {
            (p.bg_row_hover, p.border_strong, p.text_primary)
        } else if emphasized {
            (p.surface_raised, p.border_subtle, p.text_secondary)
        } else {
            (Color32::TRANSPARENT, Color32::TRANSPARENT, p.text_muted)
        };

        if fill != Color32::TRANSPARENT || border != Color32::TRANSPARENT {
            ui.painter().rect(
                rect,
                CornerRadius::same(6),
                fill,
                Stroke::new(1.0_f32, border),
                StrokeKind::Inside,
            );
        }

        let c = rect.center();
        for dx in [-4.5_f32, 0.0, 4.5] {
            ui.painter()
                .circle_filled(Pos2::new(c.x + dx, c.y), 1.35, dot_color);
        }
    }

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("更多操作（或右键点击行）")
}

/// Subtle always-visible quiet text/ghost button (used for Inspector `Copy` / `Open` header links).
pub fn inline_ghost_link(
    ui: &mut Ui,
    label: &str,
    accent: Option<Color32>,
    p: &RadarPalette,
) -> Response {
    let font = FontId::new(12.0, FontFamily::Proportional);
    let measure = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), p.text_secondary);
    let desired = Vec2::new(measure.size().x + 12.0, 24.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fg = if hovered {
            accent.unwrap_or(p.text_primary)
        } else {
            p.text_muted
        };
        if hovered {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(5), p.bg_row_hover);
        }
        let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg);
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Compact host telemetry chip (retained as public theme primitive).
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
    let bar_h = 3.0_f32;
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
        painter.rect(
            rect,
            CornerRadius::same(6),
            palette.bg_recessed,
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
        let core_r = r * 0.42;
        painter.circle_stroke(center, core_r, Stroke::new(1.35_f32, color));

        let inner_ray = r * 0.72;
        let outer_ray = r * 1.0;
        for i in 0..8 {
            let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
            let (sin, cos) = angle.sin_cos();
            let p0 = Pos2::new(center.x + cos * inner_ray, center.y + sin * inner_ray);
            let p1 = Pos2::new(center.x + cos * outer_ray, center.y + sin * outer_ray);
            painter.line_segment([p0, p1], Stroke::new(1.3_f32, color));
        }
    } else {
        paint_crescent_moon(painter, center, r * 0.90, color, true);
    }
}

/// Paint a serene layered Zero-Wake dormant emblem for the WSL Stopped state.
pub fn paint_zero_wake_emblem(ui: &Ui, center: Pos2, radius: f32, palette: &RadarPalette) {
    let bounds = Rect::from_center_size(center, Vec2::splat(radius * 2.2));
    if radius < 4.0 || !ui.is_rect_visible(bounds) {
        return;
    }
    let painter = ui.painter();
    let accent = palette.teal;
    let base = palette.bg_canvas;

    let outer_fill = blend(base, accent, if palette.dark_mode { 0.06 } else { 0.04 });
    let outer_ring = blend(base, accent, if palette.dark_mode { 0.20 } else { 0.18 });
    painter.circle_filled(center, radius, outer_fill);
    painter.circle_stroke(center, radius, Stroke::new(1.0_f32, outer_ring));

    let mid_r = radius * 0.70;
    let mid_fill = blend(base, accent, if palette.dark_mode { 0.10 } else { 0.07 });
    let mid_ring = blend(base, accent, if palette.dark_mode { 0.30 } else { 0.25 });
    painter.circle_filled(center, mid_r, mid_fill);
    painter.circle_stroke(center, mid_r, Stroke::new(1.0_f32, mid_ring));

    let core_r = radius * 0.42;
    let core_fill = palette.bg_elevated;
    let core_stroke = blend(base, accent, if palette.dark_mode { 0.55 } else { 0.48 });
    painter.circle_filled(center, core_r, core_fill);
    painter.circle_stroke(center, core_r, Stroke::new(1.25_f32, core_stroke));

    let glyph_col = if palette.dark_mode {
        lighten(accent, 0.16)
    } else {
        darken(accent, 0.10)
    };
    paint_crescent_moon(painter, center, core_r * 0.55, glyph_col, true);

    let blip_angle = -0.66_f32;
    let blip_pos = Pos2::new(
        center.x + mid_r * blip_angle.cos(),
        center.y + mid_r * blip_angle.sin(),
    );
    painter.circle_filled(blip_pos, 4.2, palette.emerald.linear_multiply(0.24));
    painter.circle_filled(blip_pos, 2.1, palette.emerald);
}

fn paint_crescent_moon(
    painter: &egui::Painter,
    center: Pos2,
    r: f32,
    color: Color32,
    soft_fill: bool,
) {
    let theta = -std::f32::consts::FRAC_PI_4;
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
        let fill_col = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 36);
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

    let mut outline = Vec::with_capacity(STEPS * 2);
    outline.extend_from_slice(&outer_pts);
    for p in inner_pts.iter().skip(1).take(STEPS.saturating_sub(1)).rev() {
        outline.push(*p);
    }
    painter.add(Shape::Path(PathShape::closed_line(
        outline,
        Stroke::new(1.3_f32, color),
    )));
}

/// Render a refined **borderless** soft-tinted badge pill (zero harsh outline clutter!).
pub fn badge_pill(ui: &mut Ui, text: &str, accent: Color32, p: &RadarPalette, mono: bool) {
    let (bg, _, fg) = p.pill_colors(accent);
    let font = if mono {
        FontId::new(11.5, FontFamily::Monospace)
    } else {
        FontId::new(11.5, FontFamily::Proportional)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, fg);
    let desired = Vec2::new((galley.size().x + 14.0).ceil(), 22.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());

    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, CornerRadius::same(5), bg);
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg);
    }
}

/// Render a quiet inline dot + muted runtime/status label (even calmer than a pill).
pub fn runtime_tag(ui: &mut Ui, label: &str, accent: Color32, p: &RadarPalette) {
    let (bg, _, fg) = p.pill_colors(accent);
    let font = FontId::new(11.5, FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, fg);
    let dot_space = 12.0_f32;
    let desired = Vec2::new((galley.size().x + dot_space + 12.0).ceil(), 22.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());

    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, CornerRadius::same(5), bg);
        let dot_pos = Pos2::new(rect.left() + 8.0, rect.center().y);
        ui.painter().circle_filled(dot_pos, 2.6, accent);
        ui.painter().galley(
            Pos2::new(rect.left() + 15.0, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
    }
}

/// Render a clickable soft-tinted pill (borderless at rest, crisp accent border on hover).
pub fn clickable_pill(
    ui: &mut Ui,
    text: &str,
    accent: Color32,
    p: &RadarPalette,
    mono: bool,
) -> Response {
    let (bg, border, fg) = p.pill_colors(accent);
    let font = if mono {
        FontId::new(12.5, FontFamily::Monospace)
    } else {
        FontId::new(12.5, FontFamily::Proportional)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, fg);
    let desired = Vec2::new((galley.size().x + 16.0).ceil(), 26.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fill = if hovered {
            blend(bg, accent, 0.20)
        } else {
            bg
        };
        let stroke = if hovered {
            Stroke::new(1.0_f32, border)
        } else {
            Stroke::NONE
        };
        ui.painter()
            .rect(rect, CornerRadius::same(6), fill, stroke, StrokeKind::Inside);
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg);
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Render a styled solid or tinted action button (primary CTA in Inspector/modals).
pub fn action_button(
    ui: &mut Ui,
    label: &str,
    accent: Color32,
    filled: bool,
    p: &RadarPalette,
) -> Response {
    let font = FontId::new(13.0, FontFamily::Proportional);
    let text_color = if filled {
        Color32::WHITE
    } else if p.dark_mode {
        lighten(accent, 0.16)
    } else {
        darken(accent, 0.14)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, text_color);
    let desired = Vec2::new((galley.size().x + 24.0).max(56.0), 34.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let (fill, stroke) = if filled {
            let f = if response.is_pointer_button_down_on() {
                darken(accent, 0.10)
            } else if response.hovered() {
                blend(accent, Color32::WHITE, 0.10)
            } else {
                accent
            };
            (f, Stroke::NONE)
        } else {
            let f = if response.hovered() {
                blend(p.bg_elevated, accent, if p.dark_mode { 0.22 } else { 0.14 })
            } else {
                blend(p.bg_elevated, accent, if p.dark_mode { 0.12 } else { 0.08 })
            };
            let s = if response.hovered() {
                Stroke::new(1.0_f32, accent)
            } else {
                Stroke::NONE
            };
            (f, s)
        };

        ui.painter()
            .rect(rect, CornerRadius::same(7), fill, stroke, StrokeKind::Inside);
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, text_color);
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Render a calm neutral secondary button (`Check Status`, `Retry Connection`, etc.).
pub fn subtle_button(ui: &mut Ui, label: &str, active: bool, p: &RadarPalette) -> Response {
    let fg = if active {
        p.accent_sky
    } else {
        p.text_primary
    };
    let font = FontId::new(13.0, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let desired = Vec2::new((galley.size().x + 26.0).ceil(), 32.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let fill = if active {
            p.bg_chip_active
        } else if response.hovered() {
            p.bg_row_hover
        } else {
            p.surface_raised
        };
        let border = if active {
            blend(p.border, p.accent_sky, 0.55)
        } else if response.hovered() {
            p.border_strong
        } else {
            p.border_subtle
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(7),
            fill,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg);
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Render a subtle keyboard shortcut keycap (`Ctrl+K`, `Esc`, `/`).
pub fn keycap(ui: &mut Ui, label: &str, p: &RadarPalette) {
    let font = FontId::new(11.0, FontFamily::Monospace);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, p.text_muted);
    let desired = Vec2::new((galley.size().x + 11.0).ceil(), 20.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());

    if ui.is_rect_visible(rect) {
        let fill = if p.dark_mode {
            p.surface_raised
        } else {
            p.bg_elevated
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(5),
            fill,
            Stroke::new(1.0_f32, p.border_subtle),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, p.text_muted);
    }
}

/// Paint a native OS executable icon when available, or a clean minimalist pure-vector glyph
/// (never synthetic letter monograms).
pub fn paint_process_icon(
    ui: &mut Ui,
    icon: Option<&egui::TextureHandle>,
    category: DevCategory,
    has_ports: bool,
    size: f32,
    p: &RadarPalette,
) -> Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return rect;
    }

    if let Some(tex) = icon {
        let tex_sz = tex.size_vec2();
        let tw = tex_sz.x.max(1.0);
        let th = tex_sz.y.max(1.0);
        let scale = (rect.width() / tw).min(rect.height() / th);
        let img_rect = Rect::from_center_size(rect.center(), Vec2::new(tw * scale, th * scale));
        ui.painter().image(
            tex.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        return rect;
    }

    let painter = ui.painter();
    if size >= 24.0 {
        let radius = ((size * 0.25).round() as u8).clamp(5, 8);
        painter.rect(
            rect,
            CornerRadius::same(radius),
            p.bg_recessed,
            Stroke::new(1.0_f32, p.border_subtle),
            StrokeKind::Inside,
        );
    }

    let base_col = p.category_color(category);
    let fg = if p.dark_mode {
        lighten(base_col, 0.16)
    } else {
        darken(base_col, 0.16)
    };
    let c = rect.center();
    let r = if size >= 24.0 {
        size * 0.26
    } else {
        size * 0.36
    };
    let sw = if size >= 24.0 { 1.35_f32 } else { 1.15_f32 };
    let stroke = Stroke::new(sw, fg);

    match category {
        DevCategory::Terminal => {
            let box_r = Rect::from_center_size(c, Vec2::new(r * 2.1, r * 1.65));
            painter.rect_stroke(box_r, CornerRadius::same(2), stroke, StrokeKind::Inside);
            painter.add(Shape::line(
                vec![
                    Pos2::new(c.x - r * 0.55, c.y - r * 0.28),
                    Pos2::new(c.x - r * 0.12, c.y + 0.05),
                    Pos2::new(c.x - r * 0.55, c.y + r * 0.38),
                ],
                stroke,
            ));
            painter.line_segment(
                [
                    Pos2::new(c.x + r * 0.05, c.y + r * 0.36),
                    Pos2::new(c.x + r * 0.55, c.y + r * 0.36),
                ],
                stroke,
            );
        }
        DevCategory::Database => {
            let w = r * 1.65;
            let cap_r = Rect::from_center_size(
                Pos2::new(c.x, c.y - r * 0.52),
                Vec2::new(w, r * 0.56),
            );
            painter.rect_stroke(cap_r, CornerRadius::same(3), stroke, StrokeKind::Inside);
            let lx = c.x - w * 0.5;
            let rx = c.x + w * 0.5;
            painter.line_segment(
                [Pos2::new(lx, c.y - r * 0.52), Pos2::new(lx, c.y + r * 0.62)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(rx, c.y - r * 0.52), Pos2::new(rx, c.y + r * 0.62)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(lx, c.y + r * 0.12), Pos2::new(rx, c.y + r * 0.12)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(lx, c.y + r * 0.62), Pos2::new(rx, c.y + r * 0.62)],
                stroke,
            );
        }
        DevCategory::Container | DevCategory::Wsl => {
            let top = Pos2::new(c.x, c.y - r * 0.96);
            let right = Pos2::new(c.x + r * 0.86, c.y - r * 0.44);
            let bot_r = Pos2::new(c.x + r * 0.86, c.y + r * 0.44);
            let bot = Pos2::new(c.x, c.y + r * 0.96);
            let bot_l = Pos2::new(c.x - r * 0.86, c.y + r * 0.44);
            let left = Pos2::new(c.x - r * 0.86, c.y - r * 0.44);
            painter.add(Shape::closed_line(
                vec![top, right, bot_r, bot, bot_l, left],
                stroke,
            ));
            let thin = Stroke::new((sw - 0.15).max(1.0), fg);
            painter.line_segment([left, c], thin);
            painter.line_segment([right, c], thin);
            painter.line_segment([c, bot], thin);
        }
        DevCategory::WebServer => {
            let rad = r * 0.92;
            painter.circle_stroke(c, rad, stroke);
            painter.line_segment(
                [Pos2::new(c.x - rad, c.y), Pos2::new(c.x + rad, c.y)],
                Stroke::new((sw - 0.2).max(1.0), fg),
            );
            painter.line_segment(
                [Pos2::new(c.x, c.y - rad), Pos2::new(c.x, c.y + rad)],
                Stroke::new((sw - 0.2).max(1.0), fg),
            );
        }
        DevCategory::Editor => {
            let box_r = Rect::from_center_size(c, Vec2::new(r * 2.0, r * 1.65));
            painter.rect_stroke(box_r, CornerRadius::same(2), stroke, StrokeKind::Inside);
            let split_x = box_r.left() + box_r.width() * 0.34;
            painter.line_segment(
                [
                    Pos2::new(split_x, box_r.top()),
                    Pos2::new(split_x, box_r.bottom()),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(split_x + r * 0.28, c.y - r * 0.22),
                    Pos2::new(box_r.right() - r * 0.28, c.y - r * 0.22),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(split_x + r * 0.28, c.y + r * 0.24),
                    Pos2::new(box_r.right() - r * 0.44, c.y + r * 0.24),
                ],
                stroke,
            );
        }
        DevCategory::BuildTool => {
            let w = r * 0.96;
            let h = r * 0.48;
            let top_y = c.y - r * 0.26;
            painter.add(Shape::closed_line(
                vec![
                    Pos2::new(c.x, top_y - h),
                    Pos2::new(c.x + w, top_y),
                    Pos2::new(c.x, top_y + h),
                    Pos2::new(c.x - w, top_y),
                ],
                stroke,
            ));
            painter.add(Shape::line(
                vec![
                    Pos2::new(c.x - w, c.y + r * 0.30),
                    Pos2::new(c.x, c.y + r * 0.78),
                    Pos2::new(c.x + w, c.y + r * 0.30),
                ],
                stroke,
            ));
        }
        DevCategory::NodeJs
        | DevCategory::Python
        | DevCategory::Rust
        | DevCategory::Go
        | DevCategory::Java
        | DevCategory::Ruby
        | DevCategory::Php
        | DevCategory::DotNet => {
            if has_ports {
                let top_r = Rect::from_center_size(
                    Pos2::new(c.x, c.y - r * 0.42),
                    Vec2::new(r * 1.95, r * 0.62),
                );
                let bot_r = Rect::from_center_size(
                    Pos2::new(c.x, c.y + r * 0.42),
                    Vec2::new(r * 1.95, r * 0.62),
                );
                painter.rect_stroke(top_r, CornerRadius::same(2), stroke, StrokeKind::Inside);
                painter.rect_stroke(bot_r, CornerRadius::same(2), stroke, StrokeKind::Inside);
                painter.circle_filled(Pos2::new(top_r.left() + r * 0.35, top_r.center().y), 1.3, fg);
                painter.circle_filled(Pos2::new(bot_r.left() + r * 0.35, bot_r.center().y), 1.3, fg);
            } else {
                painter.add(Shape::line(
                    vec![
                        Pos2::new(c.x - r * 0.48, c.y - r * 0.42),
                        Pos2::new(c.x - r * 0.88, c.y),
                        Pos2::new(c.x - r * 0.48, c.y + r * 0.42),
                    ],
                    stroke,
                ));
                painter.add(Shape::line(
                    vec![
                        Pos2::new(c.x + r * 0.48, c.y - r * 0.42),
                        Pos2::new(c.x + r * 0.88, c.y),
                        Pos2::new(c.x + r * 0.48, c.y + r * 0.42),
                    ],
                    stroke,
                ));
                painter.line_segment(
                    [
                        Pos2::new(c.x + r * 0.20, c.y - r * 0.56),
                        Pos2::new(c.x - r * 0.20, c.y + r * 0.56),
                    ],
                    stroke,
                );
            }
        }
        DevCategory::System | DevCategory::Other => {
            let box_r = Rect::from_center_size(c, Vec2::new(r * 1.95, r * 1.60));
            painter.rect_stroke(box_r, CornerRadius::same(2), stroke, StrokeKind::Inside);
            let bar_y = box_r.top() + box_r.height() * 0.32;
            painter.line_segment(
                [Pos2::new(box_r.left(), bar_y), Pos2::new(box_r.right(), bar_y)],
                Stroke::new((sw - 0.15).max(1.0), fg),
            );
        }
    }

    rect
}

/// Legacy rounded icon slot wrapper (delegates cleanly to vector [`paint_process_icon`]).
#[allow(dead_code)]
pub fn paint_app_avatar_tile(
    ui: &mut Ui,
    category: DevCategory,
    _title_hint: &str,
    size: f32,
    p: &RadarPalette,
) -> Rect {
    paint_process_icon(ui, None, category, false, size, p)
}

/// Produce an immediately scannable `(friendly_title, plain_english_purpose)` pair for a process
/// (without raw CLI flags, paths, or PID noise).
pub fn human_purpose_and_title(proc: &ProcessInfo) -> (String, String) {
    let lower_name = proc.name.to_ascii_lowercase();
    let lower_cmd = proc
        .cmdline
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let project = proc
        .dev
        .project_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let titled = |role: &str| -> (String, String) {
        if let Some(proj) = project {
            (proj.to_string(), role.to_string())
        } else {
            (role.to_string(), proc.dev.category.display_name().to_string())
        }
    };

    if lower_cmd.contains("next") && lower_cmd.contains("dev") {
        return titled("Next.js 开发服务");
    }
    if lower_cmd.contains("vite") {
        return titled("Vite 开发服务");
    }
    if lower_cmd.contains("uvicorn") {
        return titled("FastAPI / Uvicorn 服务");
    }
    if lower_cmd.contains("pytest") {
        let title = project.map_or_else(|| "Pytest".to_string(), |p| format!("{p} 测试"));
        return (title, "Pytest 测试监控".to_string());
    }
    if lower_cmd.contains("celery") {
        return titled("Celery 后台任务");
    }
    if lower_cmd.contains("tsx") {
        return titled("TypeScript 服务");
    }
    if lower_name.contains("postgres") {
        return ("PostgreSQL".to_string(), "本地数据库".to_string());
    }
    if lower_name.contains("redis") {
        let title = if proc.origin.is_wsl() {
            "Redis (WSL)"
        } else {
            "Redis"
        };
        return (title.to_string(), "内存缓存".to_string());
    }
    if lower_name.contains("rust-analyzer") {
        let sub = match project {
            Some(proj) => format!("Rust 语言服务 · {proj}"),
            None => "Rust 语言服务".to_string(),
        };
        return ("Rust Analyzer".to_string(), sub);
    }
    if lower_cmd.contains("gradledaemon") || lower_cmd.contains("gradle") {
        let sub = match project {
            Some(proj) => format!("Java 构建缓存 · {proj}"),
            None => "Java 构建缓存".to_string(),
        };
        return ("Gradle Daemon".to_string(), sub);
    }
    if lower_name.starts_with("bun") {
        return titled("Bun 热重载服务");
    }
    if lower_cmd.contains("rails") {
        return titled("Ruby on Rails 服务");
    }
    if lower_name.contains("ngrok") {
        let sub = match project {
            Some(proj) => format!("本地 HTTP 隧道 · {proj}"),
            None => "本地 HTTP 隧道".to_string(),
        };
        return ("ngrok Tunnel".to_string(), sub);
    }
    if lower_name == "code.exe" || lower_name == "code" {
        let sub = match project {
            Some(proj) => format!("代码编辑器 · {proj}"),
            None => "代码编辑器".to_string(),
        };
        return ("VS Code".to_string(), sub);
    }
    if lower_name.contains("cursor") && proc.dev.category == DevCategory::Editor {
        let sub = match project {
            Some(proj) => format!("AI 代码编辑器 · {proj}"),
            None => "AI 代码编辑器".to_string(),
        };
        return ("Cursor".to_string(), sub);
    }
    if lower_name.contains("windowsterminal") || lower_name == "wt.exe" {
        return ("Windows Terminal".to_string(), "终端".to_string());
    }
    if lower_name.contains("com.docker.backend") || lower_name == "dockerd" {
        return ("Docker Desktop".to_string(), "容器引擎".to_string());
    }
    if lower_name.starts_with("vmmem") {
        return ("WSL2 Linux VM".to_string(), "WSL2 虚拟机内存".to_string());
    }
    if lower_name.starts_with("radar-api") {
        return titled("Rust API 服务");
    }
    if lower_name.starts_with("gateway") || proc.dev.category == DevCategory::Go {
        return titled("Go 服务");
    }
    if lower_name == "chrome.exe" || lower_name == "msedge.exe" {
        let app = if lower_name == "chrome.exe" {
            "Google Chrome"
        } else {
            "Microsoft Edge"
        };
        return (app.to_string(), "浏览器".to_string());
    }
    if matches!(lower_name.as_str(), "nginx" | "nginx.exe") {
        return ("Nginx".to_string(), "反向代理 / Web 服务".to_string());
    }
    if matches!(lower_name.as_str(), "caddy" | "caddy.exe") {
        return ("Caddy".to_string(), "Web 服务".to_string());
    }
    if matches!(lower_name.as_str(), "traefik" | "traefik.exe") {
        return ("Traefik".to_string(), "边缘路由代理".to_string());
    }
    if matches!(lower_name.as_str(), "haproxy" | "haproxy.exe") {
        return ("HAProxy".to_string(), "负载均衡代理".to_string());
    }

    let badge = if proc.dev.badge.is_empty() {
        proc.dev.category.display_name()
    } else {
        proc.dev.badge.as_str()
    };
    let compact = compact_dev_title(badge, proc.display_title()).to_string();
    let role = if !proc.ports.is_empty() {
        format!("{badge} 服务")
    } else if let Some(proj) = project {
        format!("{badge} · {proj}")
    } else if let Some(desc) = proc.description.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        desc.to_string()
    } else {
        proc.dev.category.display_name().to_string()
    };
    let is_dev_runtime_or_build = matches!(
        proc.dev.category,
        DevCategory::NodeJs
            | DevCategory::Python
            | DevCategory::Rust
            | DevCategory::Go
            | DevCategory::Java
            | DevCategory::Ruby
            | DevCategory::Php
            | DevCategory::DotNet
            | DevCategory::BuildTool
    );
    if is_dev_runtime_or_build {
        if let Some(proj) = project {
            if !compact.eq_ignore_ascii_case(proj) {
                return (proj.to_string(), format!("{badge} · {compact}"));
            }
        }
    }
    (compact, role)
}

/// Paint a crisp 15×13 native sidebar panel toggle icon.
pub fn paint_sidebar_toggle_icon(ui: &Ui, rect: Rect, open: bool, color: Color32) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let box_r = Rect::from_center_size(rect.center(), Vec2::new(15.0, 13.0));
    painter.rect_stroke(box_r, CornerRadius::same(2), Stroke::new(1.3_f32, color), StrokeKind::Inside);
    let split_x = box_r.left() + 5.0;
    if open {
        let rail = Rect::from_min_max(
            Pos2::new(box_r.left() + 1.5, box_r.top() + 1.5),
            Pos2::new(split_x, box_r.bottom() - 1.5),
        );
        painter.rect_filled(rail, CornerRadius::same(1), color);
    } else {
        painter.line_segment(
            [Pos2::new(split_x, box_r.top() + 1.5), Pos2::new(split_x, box_r.bottom() - 1.5)],
            Stroke::new(1.2_f32, color),
        );
    }
}

/// Clean borderless monospace port text with subtle hover highlight (flush-left text so columns & KV rows align pixel-for-pixel).
pub fn clickable_inline_port(
    ui: &mut Ui,
    text: &str,
    color: Color32,
    p: &RadarPalette,
) -> Response {
    let font = FontId::new(12.8, FontFamily::Monospace);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let desired = Vec2::new(galley.size().x.ceil(), 22.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        if hovered {
            let hover_fill = blend(p.bg_elevated, color, if p.dark_mode { 0.16 } else { 0.11 });
            ui.painter()
                .rect_filled(rect.expand2(Vec2::new(4.0, 0.0)), CornerRadius::same(4), hover_fill);
        }
        let fg = if hovered {
            if p.dark_mode { lighten(color, 0.16) } else { darken(color, 0.12) }
        } else {
            color
        };
        let draw_g = if hovered {
            ui.painter()
                .layout_no_wrap(text.to_string(), FontId::new(12.8, FontFamily::Monospace), fg)
        } else {
            galley
        };
        ui.painter().galley(
            Pos2::new(rect.left(), rect.center().y - draw_g.size().y * 0.5),
            draw_g,
            fg,
        );
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Paint a crisp minimalist search magnifier icon.
pub fn paint_search_icon(ui: &mut Ui, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let r = size * 0.28;
    let c = Pos2::new(rect.left() + size * 0.40, rect.top() + size * 0.40);
    painter.circle_stroke(c, r, Stroke::new(1.4_f32, color));
    let start = Pos2::new(c.x + r * 0.72, c.y + r * 0.72);
    let end = Pos2::new(rect.right() - size * 0.14, rect.bottom() - size * 0.14);
    painter.line_segment([start, end], Stroke::new(1.5_f32, color));
}

/// Paint a small solid status indicator dot (with optional soft halo).
pub fn paint_status_dot(ui: &mut Ui, color: Color32, halo: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let center = rect.center();
    if halo {
        painter.circle_filled(center, 4.4, color.linear_multiply(0.24));
    }
    painter.circle_filled(center, 2.6, color);
}

/// Paint a small collapse/expand chevron (`expanded`: downward, collapsed: rightward).
pub fn paint_tree_chevron(ui: &mut Ui, expanded: bool, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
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

/// Strip redundant leading `"{badge} · "` prefix from `dev.title` when the runtime tag is shown.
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

/// Paint a serene centered empty state.
pub fn empty_state(ui: &mut Ui, title: &str, subtitle: &str, p: &RadarPalette) {
    ui.add_space(72.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(title)
                .size(17.5)
                .strong()
                .color(p.text_primary),
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new(subtitle)
                .size(13.5)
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
        .inner_margin(Margin::same(14))
}

/// Helper for rendering a compact metric tile.
pub fn metric_tile(
    ui: &mut Ui,
    label: &str,
    value: &str,
    value_color: Color32,
    p: &RadarPalette,
    width: f32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 46.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            CornerRadius::same(7),
            p.surface_raised,
            Stroke::new(1.0_f32, p.border_subtle),
            StrokeKind::Inside,
        );
        ui.painter().text(
            Pos2::new(rect.left() + 10.0, rect.top() + 7.0),
            Align2::LEFT_TOP,
            label,
            FontId::new(10.0, FontFamily::Proportional),
            p.text_muted,
        );
        ui.painter().text(
            Pos2::new(rect.left() + 10.0, rect.bottom() - 7.0),
            Align2::LEFT_BOTTOM,
            value,
            FontId::new(12.8, FontFamily::Monospace),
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
            Pos2::new(c.x - 3.0, c.y - 1.5),
            Pos2::new(c.x + 3.0, c.y - 1.5),
            Pos2::new(c.x, c.y + 2.3),
        ]
    } else {
        vec![
            Pos2::new(c.x - 3.0, c.y + 1.8),
            Pos2::new(c.x + 3.0, c.y + 1.8),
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
            for surface in [p.bg_sidebar, p.bg_canvas, p.bg_elevated, p.surface_raised] {
                assert!(
                    contrast_ratio(p.text_primary, surface) >= 12.0,
                    "primary text contrast too low (dark={}): {:.2}",
                    p.dark_mode,
                    contrast_ratio(p.text_primary, surface)
                );
                assert!(
                    contrast_ratio(p.text_secondary, surface) >= 6.0,
                    "secondary text contrast too low (dark={}): {:.2}",
                    p.dark_mode,
                    contrast_ratio(p.text_secondary, surface)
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
                    let icon_rect = Rect::from_min_size(Pos2::new(10.0, 150.0), Vec2::splat(16.0));
                    paint_theme_icon(ui, icon_rect, dark, p.text_primary);
                    paint_nav_icon(ui, icon_rect, NavIcon::Processes, p.text_primary);
                    paint_nav_icon(ui, icon_rect, NavIcon::Ports, p.text_primary);
                    paint_nav_icon(ui, icon_rect, NavIcon::Wsl, p.text_primary);
                    runtime_tag(ui, "Node", p.emerald, &p);
                    paint_zero_wake_emblem(ui, Pos2::new(80.0, 210.0), 32.0, &p);
                });
            });
        }
    }

    #[test]
    fn theme_disables_all_animations_cursor_blink_and_floating_scrollbars() {
        let ctx = egui::Context::default();
        for dark in [true, false] {
            apply_theme_mode(&ctx, dark);
            let style = ctx.style();
            assert_eq!(style.animation_time, 0.0);
            assert!(!style.spacing.scroll.floating);
            assert!(!style.visuals.text_cursor.blink);
        }
    }
}
