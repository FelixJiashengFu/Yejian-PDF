//! Yejian PDF serene visual design system: adaptive light/dark UI palettes,
//! vermilion seal brand identity, and zero-copy CJK system font setup.

#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, Stroke, TextStyle, Visuals};
use yejian_core::{Polarity, UiTone};

use crate::glass::{Glass, Surface};

#[path = "style/art.rs"]
pub mod art;

/// Iconic Yejian vermilion seal color (`页` stamp).
pub const YEJIAN_SEAL_BG: Color32 = Color32::from_rgb(194, 70, 56);
pub const YEJIAN_SEAL_BORDER: Color32 = Color32::from_rgb(218, 96, 80);
pub const YEJIAN_SEAL_INK: Color32 = Color32::from_rgb(252, 246, 240);

/// Complete adaptive palette derived from active background polarity & user `UiTone`.
///
/// Surfaces are Liquid Glass: fills are translucent so the frosted backdrop and the glass
/// light show through. Text and tokens follow the kit's light/dark tokens
/// (`#1d1d1f` / `#f5f5f7` text, `#6e6e75` / `#8d8d95` muted).
#[derive(Debug, Clone, Copy)]
pub struct YejianPalette {
    pub is_dark: bool,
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
    pub accent_warm: Color32,
    /// Interactive accent: deep jade, tuned for glass (switches, slider fills, tinted glass).
    pub accent: Color32,
    /// Text on tinted accent glass.
    pub accent_fg: Color32,
    /// Off-state track of switches and sliders (`track` token).
    pub track: Color32,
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
        let u = Color32::from_rgba_unmultiplied;
        if is_dark {
            Self {
                is_dark: true,
                pill_bg: u(24, 38, 43, 214),
                card_bg: u(255, 255, 255, 14),
                card_hover: u(255, 255, 255, 26),
                card_active: u(255, 255, 255, 38),
                input_bg: u(0, 0, 0, 70),
                border_subtle: u(255, 255, 255, 24),
                border_strong: u(245, 245, 247, 150),
                divider: u(255, 255, 255, 20),
                text_primary: Color32::from_rgb(245, 245, 247),
                text_secondary: Color32::from_rgb(191, 205, 208),
                text_muted: Color32::from_rgb(162, 180, 184),
                accent_warm: Color32::from_rgb(232, 184, 112),
                accent: Color32::from_rgb(110, 218, 199),
                accent_fg: Color32::from_rgb(8, 44, 45),
                track: Color32::from_rgb(62, 76, 81),
                page_shadow: u(0, 0, 0, 120),
                search_fill: u(235, 180, 48, 86),
                search_active_fill: u(246, 152, 42, 130),
                search_active_stroke: Color32::from_rgb(255, 188, 72),
                selection_fill: u(85, 198, 185, 92),
                ruler_dim: u(4, 6, 10, 72),
                ruler_line: u(110, 218, 199, 140),
                badge_bg: u(255, 255, 255, 22),
                danger: Color32::from_rgb(255, 108, 98),
                success: Color32::from_rgb(98, 210, 146),
            }
        } else {
            Self {
                is_dark: false,
                pill_bg: u(252, 252, 253, 214),
                card_bg: u(255, 255, 255, 110),
                card_hover: u(255, 255, 255, 170),
                card_active: u(255, 255, 255, 225),
                input_bg: u(255, 255, 255, 150),
                border_subtle: u(0, 0, 0, 20),
                border_strong: u(26, 44, 46, 150),
                divider: u(0, 0, 0, 18),
                text_primary: Color32::from_rgb(26, 44, 46),
                text_secondary: Color32::from_rgb(65, 84, 88),
                text_muted: Color32::from_rgb(87, 105, 109),
                accent_warm: Color32::from_rgb(148, 87, 24),
                accent: Color32::from_rgb(14, 102, 97),
                accent_fg: Color32::from_rgb(255, 250, 246),
                track: Color32::from_rgb(193, 207, 205),
                page_shadow: u(12, 36, 36, 44),
                search_fill: u(244, 190, 48, 96),
                search_active_fill: u(238, 138, 32, 135),
                search_active_stroke: Color32::from_rgb(214, 108, 18),
                selection_fill: u(22, 150, 138, 70),
                ruler_dim: u(26, 22, 18, 46),
                ruler_line: u(14, 102, 97, 140),
                badge_bg: u(0, 0, 0, 14),
                danger: Color32::from_rgb(214, 52, 48),
                success: Color32::from_rgb(40, 150, 92),
            }
        }
    }

    /// Glass of the given kind in this palette's polarity.
    pub fn glass(&self, surface: Surface) -> Glass {
        Glass::new(surface, self.is_dark)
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

/// Bundled Kaishu face for Chinese (subset of AR PL UKai, Arphic Public License).
static KAI_FONT: &[u8] = include_bytes!("../assets/fonts/YejianKai.ttf");
/// Latin companion of the Kaishu face (subset of LXGW WenKai Medium, SIL OFL).
static KAI_LATIN_FONT: &[u8] = include_bytes!("../assets/fonts/YejianKaiLatin.ttf");
/// Bundled script face (subset of Great Vibes, SIL OFL) for the optional English subtitle.
static SCRIPT_FONT: &[u8] = include_bytes!("../assets/fonts/YejianScript.ttf");

const KAI_FAMILY: &str = "yejian-kai";
const SCRIPT_FAMILY: &str = "yejian-script";

/// Kaishu text (seal, 页间, file name). Missing glyphs fall back to the system font.
pub fn kai(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name(KAI_FAMILY.into()))
}

/// Script Latin text for the brand subtitle.
pub fn script(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name(SCRIPT_FAMILY.into()))
}

fn install_brand_fonts(ctx: &egui::Context) {
    use egui::epaint::text::{FontData, FontInsert, FontPriority, InsertFontFamily};
    // Order matters: each insert goes to the front, so the Latin companion is added first
    // and the Chinese Kaishu face ends up ahead of it in the family's chain.
    for (name, bytes, family) in [
        ("yejian-kai-latin", KAI_LATIN_FONT, KAI_FAMILY),
        ("yejian-kai", KAI_FONT, KAI_FAMILY),
        ("yejian-script", SCRIPT_FONT, SCRIPT_FAMILY),
    ] {
        ctx.add_font(FontInsert {
            name: name.to_string(),
            data: FontData::from_static(bytes),
            families: vec![InsertFontFamily {
                family: egui::FontFamily::Name(family.into()),
                priority: FontPriority::Highest,
            }],
        });
    }
    // A browser has no system fonts to fall back on, so the Kaishu face also covers Chinese
    // in ordinary interface text there.
    #[cfg(target_arch = "wasm32")]
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        for (name, bytes) in [
            ("yejian-kai-ui", KAI_FONT),
            ("yejian-kai-latin-ui", KAI_LATIN_FONT),
        ] {
            ctx.add_font(FontInsert {
                name: format!("{name}-{family:?}"),
                data: FontData::from_static(bytes),
                families: vec![InsertFontFamily {
                    family: family.clone(),
                    priority: FontPriority::Lowest,
                }],
            });
        }
    }
}

/// Install zero-copy mmap CJK system font provider (`zh-Hans` -> `PingFang SC` on macOS,
/// `Microsoft YaHei` on Windows, `Noto Sans CJK SC` on Linux) and clean typography sizing.
pub fn configure_fonts_and_base_style(ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    ctx.set_font_providers(vec![Arc::new(
        egui_system_font_provider::SystemFontProvider::new().with_locale(Some("zh-Hans")),
    )]);
    install_brand_fonts(ctx);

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
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 26.0;
        style.spacing.menu_margin = Margin::same(8);
        style.spacing.window_margin = Margin::same(14);
        style.spacing.slider_width = 160.0;
        style.spacing.scroll = egui::style::ScrollStyle::floating();
        style.interaction.tooltip_delay = 0.35;
    });
}

/// Apply the current adaptive Yejian visual palette to `egui::Context`.
///
/// Standard egui widgets (buttons, text fields, menus, tooltips, scrollbars) follow the glass
/// language too: capsule radii, translucent fills, hairline rims and soft deep shadows.
pub fn apply_palette_to_context(ctx: &egui::Context, p: &YejianPalette) {
    let mut visuals = if p.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    let u = Color32::from_rgba_unmultiplied;
    let popup_fill = if p.is_dark {
        u(24, 38, 43, 246)
    } else {
        u(251, 251, 248, 248)
    };
    let rim = if p.is_dark {
        u(255, 255, 255, 30)
    } else {
        u(0, 0, 0, 22)
    };

    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.window_fill = popup_fill;
    visuals.extreme_bg_color = p.input_bg;
    visuals.faint_bg_color = p.card_bg;
    visuals.override_text_color = Some(p.text_primary);
    visuals.window_stroke = Stroke::new(1.0, rim);
    visuals.window_corner_radius = CornerRadius::same(18);
    visuals.menu_corner_radius = CornerRadius::same(14);
    visuals.window_shadow = egui::Shadow {
        offset: [0, 14],
        blur: 40,
        spread: 0,
        color: Color32::from_black_alpha(if p.is_dark { 130 } else { 46 }),
    };
    visuals.popup_shadow = egui::Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(if p.is_dark { 120 } else { 40 }),
    };
    visuals.slider_trailing_fill = true;

    let radius = CornerRadius::same(10);
    let w = &mut visuals.widgets;
    w.noninteractive.bg_fill = p.card_bg;
    w.noninteractive.weak_bg_fill = p.card_bg;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.divider);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text_primary);
    w.noninteractive.corner_radius = radius;

    w.inactive.bg_fill = p.card_bg;
    w.inactive.weak_bg_fill = p.card_bg;
    w.inactive.bg_stroke = Stroke::new(1.0, rim);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    w.inactive.corner_radius = radius;
    w.inactive.expansion = 0.0;

    w.hovered.bg_fill = p.card_hover;
    w.hovered.weak_bg_fill = p.card_hover;
    w.hovered.bg_stroke = Stroke::new(1.0, rim);
    w.hovered.fg_stroke = Stroke::new(1.2, p.text_primary);
    w.hovered.corner_radius = radius;
    w.hovered.expansion = 0.5;

    w.active.bg_fill = p.card_active;
    w.active.weak_bg_fill = p.card_active;
    w.active.bg_stroke = Stroke::new(1.0, rim);
    w.active.fg_stroke = Stroke::new(1.2, p.text_primary);
    w.active.corner_radius = radius;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.card_active;
    w.open.weak_bg_fill = p.card_active;
    w.open.bg_stroke = Stroke::new(1.0, rim);
    w.open.corner_radius = radius;

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(
        p.accent.r(),
        p.accent.g(),
        p.accent.b(),
        if p.is_dark { 110 } else { 70 },
    );
    visuals.selection.stroke = Stroke::new(1.0, p.accent);
    visuals.hyperlink_color = p.accent;
    visuals.text_cursor.stroke = Stroke::new(2.0, p.accent);

    ctx.set_visuals(visuals);
}

/// Convert `#RRGGBB` hex string to `egui::Color32` (with safe fallback).
pub fn hex_to_color32(hex: &str) -> Color32 {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() == 6
        && trimmed.is_ascii()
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

/// Reusable floating Liquid Glass container (bottom pill, search bar, HUDs, toasts).
pub fn floating_glass<R>(
    ui: &mut egui::Ui,
    p: &YejianPalette,
    corner_radius: f32,
    pad: Margin,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    crate::glass_ui::card(
        ui,
        p.glass(Surface::Float)
            .radius(corner_radius)
            .frost(true)
            .cover(0.96),
        pad,
        add,
    )
}
