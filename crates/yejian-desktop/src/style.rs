//! Yejian PDF serene visual design system: adaptive light/dark UI palettes,
//! vermilion seal brand identity, and zero-copy CJK system font setup.

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, Stroke, TextStyle, Visuals};
use yejian_core::{Polarity, UiTone};

/// Iconic Yejian vermilion seal color (`页` stamp).
pub const YEJIAN_SEAL_BG: Color32 = Color32::from_rgb(194, 70, 56);
pub const YEJIAN_SEAL_BORDER: Color32 = Color32::from_rgb(218, 96, 80);
pub const YEJIAN_SEAL_INK: Color32 = Color32::from_rgb(252, 246, 240);

/// Complete adaptive palette derived from active background polarity & user `UiTone`.
#[derive(Debug, Clone, Copy)]
pub struct YejianPalette {
    pub is_dark: bool,
    pub chrome_bg: Color32,
    pub panel_bg: Color32,
    pub pill_bg: Color32,
    pub card_bg: Color32,
    pub card_hover: Color32,
    pub card_active: Color32,
    pub input_bg: Color32,
    pub border_subtle: Color32,
    pub border_strong: Color32,
    pub divider: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent_pill_bg: Color32,
    pub accent_pill_fg: Color32,
    pub accent_warm: Color32,
    pub page_shadow: Color32,
    pub search_fill: Color32,
    pub search_active_fill: Color32,
    pub search_active_stroke: Color32,
    pub selection_fill: Color32,
    pub ruler_dim: Color32,
    pub ruler_line: Color32,
    pub badge_bg: Color32,
    pub danger: Color32,
    pub success: Color32,
}

impl YejianPalette {
    pub fn for_polarity(is_dark: bool) -> Self {
        if is_dark {
            Self {
                is_dark: true,
                chrome_bg: Color32::from_rgba_unmultiplied(15, 17, 22, 232),
                panel_bg: Color32::from_rgba_unmultiplied(19, 21, 27, 246),
                pill_bg: Color32::from_rgba_unmultiplied(17, 19, 25, 238),
                card_bg: Color32::from_rgb(28, 31, 39),
                card_hover: Color32::from_rgb(37, 41, 52),
                card_active: Color32::from_rgb(45, 50, 64),
                input_bg: Color32::from_rgb(24, 27, 34),
                border_subtle: Color32::from_rgba_unmultiplied(255, 255, 255, 28),
                border_strong: Color32::from_rgba_unmultiplied(238, 240, 246, 200),
                divider: Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                text_primary: Color32::from_rgb(236, 238, 244),
                text_secondary: Color32::from_rgb(166, 172, 186),
                text_muted: Color32::from_rgb(112, 118, 134),
                accent_pill_bg: Color32::from_rgb(240, 238, 233),
                accent_pill_fg: Color32::from_rgb(20, 22, 28),
                accent_warm: Color32::from_rgb(220, 174, 102),
                page_shadow: Color32::from_rgba_unmultiplied(0, 0, 0, 115),
                search_fill: Color32::from_rgba_unmultiplied(235, 180, 48, 86),
                search_active_fill: Color32::from_rgba_unmultiplied(246, 152, 42, 130),
                search_active_stroke: Color32::from_rgb(255, 188, 72),
                selection_fill: Color32::from_rgba_unmultiplied(92, 158, 245, 92),
                ruler_dim: Color32::from_rgba_unmultiplied(4, 6, 10, 72),
                ruler_line: Color32::from_rgba_unmultiplied(232, 186, 114, 128),
                badge_bg: Color32::from_rgb(42, 46, 58),
                danger: Color32::from_rgb(228, 98, 92),
                success: Color32::from_rgb(106, 198, 146),
            }
        } else {
            Self {
                is_dark: false,
                chrome_bg: Color32::from_rgba_unmultiplied(247, 245, 240, 236),
                panel_bg: Color32::from_rgba_unmultiplied(250, 248, 244, 248),
                pill_bg: Color32::from_rgba_unmultiplied(252, 250, 246, 242),
                card_bg: Color32::from_rgb(241, 238, 231),
                card_hover: Color32::from_rgb(233, 229, 220),
                card_active: Color32::from_rgb(226, 221, 211),
                input_bg: Color32::from_rgb(255, 254, 252),
                border_subtle: Color32::from_rgba_unmultiplied(36, 30, 24, 28),
                border_strong: Color32::from_rgb(42, 38, 34),
                divider: Color32::from_rgba_unmultiplied(36, 30, 24, 24),
                text_primary: Color32::from_rgb(32, 30, 28),
                text_secondary: Color32::from_rgb(102, 96, 88),
                text_muted: Color32::from_rgb(148, 142, 134),
                accent_pill_bg: Color32::from_rgb(34, 32, 30),
                accent_pill_fg: Color32::from_rgb(248, 246, 242),
                accent_warm: Color32::from_rgb(186, 114, 46),
                page_shadow: Color32::from_rgba_unmultiplied(24, 20, 14, 42),
                search_fill: Color32::from_rgba_unmultiplied(244, 190, 48, 96),
                search_active_fill: Color32::from_rgba_unmultiplied(238, 138, 32, 135),
                search_active_stroke: Color32::from_rgb(214, 108, 18),
                selection_fill: Color32::from_rgba_unmultiplied(54, 126, 232, 74),
                ruler_dim: Color32::from_rgba_unmultiplied(26, 22, 18, 46),
                ruler_line: Color32::from_rgba_unmultiplied(194, 70, 56, 128),
                badge_bg: Color32::from_rgb(232, 228, 220),
                danger: Color32::from_rgb(198, 56, 52),
                success: Color32::from_rgb(46, 142, 92),
            }
        }
    }
}

/// Resolve whether the UI chrome should render in dark or light tone.
pub fn resolve_ui_is_dark(tone: UiTone, bg_polarity: Polarity) -> bool {
    match tone {
        UiTone::Auto => bg_polarity == Polarity::Dark,
        UiTone::Dark => true,
        UiTone::Light => false,
    }
}

/// Install zero-copy mmap CJK system font provider (`zh-Hans` -> `PingFang SC` on macOS,
/// `Microsoft YaHei` on Windows, `Noto Sans CJK SC` on Linux) and clean typography sizing.
pub fn configure_fonts_and_base_style(ctx: &egui::Context) {
    ctx.set_font_providers(vec![Arc::new(
        egui_system_font_provider::SystemFontProvider::new().with_locale(Some("zh-Hans")),
    )]);

    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(11.5)),
            (TextStyle::Body, FontId::proportional(13.5)),
            (TextStyle::Button, FontId::proportional(13.0)),
            (TextStyle::Heading, FontId::proportional(18.5)),
            (TextStyle::Monospace, FontId::monospace(12.5)),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.slider_width = 160.0;
        style.spacing.scroll = egui::style::ScrollStyle::floating();
        style.interaction.tooltip_delay = 0.35;
    });
}

/// Apply the current adaptive Yejian visual palette to `egui::Context`.
pub fn apply_palette_to_context(ctx: &egui::Context, p: &YejianPalette) {
    let mut visuals = if p.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = p.panel_bg;
    visuals.window_fill = p.panel_bg;
    visuals.extreme_bg_color = p.input_bg;
    visuals.faint_bg_color = p.card_bg;
    visuals.override_text_color = Some(p.text_primary);
    visuals.window_stroke = Stroke::new(1.0, p.border_subtle);
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(10);

    visuals.widgets.noninteractive.bg_fill = p.card_bg;
    visuals.widgets.noninteractive.weak_bg_fill = p.card_bg;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(7);

    visuals.widgets.inactive.bg_fill = p.card_bg;
    visuals.widgets.inactive.weak_bg_fill = p.card_bg;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border_subtle);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(7);

    visuals.widgets.hovered.bg_fill = p.card_hover;
    visuals.widgets.hovered.weak_bg_fill = p.card_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.2, p.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(7);

    visuals.widgets.active.bg_fill = p.card_active;
    visuals.widgets.active.weak_bg_fill = p.card_active;
    visuals.widgets.active.bg_stroke = Stroke::new(1.2, p.border_strong);
    visuals.widgets.active.fg_stroke = Stroke::new(1.2, p.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(7);

    visuals.selection.bg_fill = YEJIAN_SEAL_BG;
    visuals.selection.stroke = Stroke::new(1.0, YEJIAN_SEAL_INK);

    ctx.set_visuals(visuals);
}

/// Convert `#RRGGBB` hex string to `egui::Color32` (with safe fallback).
pub fn hex_to_color32(hex: &str) -> Color32 {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() == 6
        && let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&trimmed[0..2], 16),
            u8::from_str_radix(&trimmed[2..4], 16),
            u8::from_str_radix(&trimmed[4..6], 16),
        )
    {
        return Color32::from_rgb(r, g, b);
    }
    Color32::from_rgb(240, 236, 228)
}

/// Convert `egui::Color32` to uppercase `#RRGGBB`.
pub fn color32_to_hex(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

/// Reusable elevated translucent floating container frame (bottom pill, search bar, focus HUD).
pub fn floating_card_frame(p: &YejianPalette, corner_radius: u8, pad: Margin) -> egui::Frame {
    egui::Frame::new()
        .fill(p.pill_bg)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(corner_radius))
        .inner_margin(pad)
        .shadow(egui::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_rgba_premultiplied(0, 0, 0, if p.is_dark { 110 } else { 32 }),
        })
}
