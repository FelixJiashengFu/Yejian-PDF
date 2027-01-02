//! Liquid Glass widgets for Yejian PDF, one interaction each, after the kit's components:
//! `card` (GlassCard: hold), `icon_button` / `chip` / `button` (GlassButton: press),
//! `capsule` (GlassButtonGroup: share), `segmented` (GlassTabs: travel), `switch` (Switch: flip)
//! and `slider` (RangeSlider: slide). Glass buttons keep at least 8 pt between them.

use std::ops::RangeInclusive;

use eframe::egui::{
    self, Color32, CornerRadius, FontId, InnerResponse, Margin, Rect, Response, Sense, Shape, Ui,
    Vec2, pos2, vec2,
};

use crate::glass::{Glass, Surface, mix, press_light, spring, springs};
use crate::icons::{IconKind, paint_icon};
use crate::style::YejianPalette;

/// Paint `add` on top of `glass`. The glass is laid beneath the content through a placeholder
/// shape, so it always fits what was drawn.
pub fn card<R>(
    ui: &mut Ui,
    glass: Glass,
    margin: impl Into<Margin>,
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    let idx = ui.painter().add(Shape::Noop);
    let inner = egui::Frame::new().inner_margin(margin).show(ui, add);
    let rect = inner.response.rect;
    ui.painter().set(idx, glass.shape(ui.ctx(), rect));
    inner
}

/// An inner glass section inside a glass panel: a thin layer of clear lens glass.
pub fn section<R>(
    ui: &mut Ui,
    palette: &YejianPalette,
    margin: impl Into<Margin>,
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    let glass = palette
        .glass(Surface::Lens)
        .radius(14.0)
        .elevation(0.0)
        .opacity(if palette.is_dark { 0.42 } else { 0.62 });
    card(ui, glass, margin, add)
}

/// A glass capsule holding a row of controls (GlassButtonGroup: the controls share one glass).
pub fn capsule<R>(
    ui: &mut Ui,
    palette: &YejianPalette,
    frost: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    let idx = ui.painter().add(Shape::Noop);
    let inner = egui::Frame::new()
        .inner_margin(Margin::symmetric(4, 3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            add(ui)
        });
    let rect = inner.response.rect;
    let glass = palette
        .glass(Surface::Float)
        .radius(rect.height() * 0.5)
        .frost(frost)
        .elevation(0.75);
    ui.painter().set(idx, glass.shape(ui.ctx(), rect));
    inner
}

/// Hover / press wobble shared by glass buttons: (scale x, scale y, shown 0..1).
fn wobble(ui: &Ui, resp: &Response, visible: bool) -> (f32, f32, f32) {
    let ctx = ui.ctx();
    let id = resp.id;
    let hovered = resp.hovered();
    let pressed = resp.is_pointer_button_down_on();
    let target = if pressed {
        0.96
    } else if hovered {
        1.022
    } else {
        1.0
    };
    let (px, py) = if pressed {
        (springs::PRESS, springs::PRESS)
    } else {
        (springs::HOVER_X, springs::HOVER_Y)
    };
    let sx = spring(ctx, id.with("glass_sx"), target, px);
    let sy = spring(ctx, id.with("glass_sy"), target, py);
    let shown = spring(
        ctx,
        id.with("glass_shown"),
        if visible || hovered || pressed {
            1.0
        } else {
            0.0
        },
        springs::SLIDE,
    )
    .clamp(0.0, 1.0);
    (sx, sy, shown)
}

fn scaled(rect: Rect, sx: f32, sy: f32) -> Rect {
    Rect::from_center_size(rect.center(), vec2(rect.width() * sx, rect.height() * sy))
}

/// Paint a two-color WCAG 2.2 focus ring (C40 / G195) when `resp.has_focus()` is true.
pub fn focus_ring(ui: &Ui, resp: &Response, rect: Rect, radius: f32, palette: &YejianPalette) {
    if !resp.has_focus() {
        return;
    }
    let halo = if palette.is_dark {
        Color32::from_rgb(8, 22, 26)
    } else {
        Color32::from_rgb(255, 255, 255)
    };
    let painter = ui.painter();
    painter.rect_stroke(
        rect.expand(0.5),
        radius + 0.5,
        egui::Stroke::new(1.5, halo),
        egui::StrokeKind::Outside,
    );
    painter.rect_stroke(
        rect.expand(2.0),
        radius + 2.0,
        egui::Stroke::new(2.0, palette.accent),
        egui::StrokeKind::Outside,
    );
}

fn label_button(ui: &Ui, resp: &Response, label: &str, selected: bool, p: &YejianPalette) {
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, label)
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    focus_ring(ui, resp, resp.rect, resp.rect.height() * 0.5, p);
}

/// Round icon button. A glass lens grows under it on hover (wobbling like a drop), stays while
/// `active`, squeezes on press and lights from where it was pressed.
pub fn icon_button(
    ui: &mut Ui,
    icon: IconKind,
    tooltip: &str,
    active: bool,
    palette: &YejianPalette,
    size: f32,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    if ui.is_rect_visible(rect) {
        let (sx, sy, shown) = wobble(ui, &resp, active);
        let (light, at) = press_light(ui.ctx(), &resp);
        if shown > 0.01 {
            let grow = 0.78 + 0.22 * shown;
            let lens = scaled(rect.shrink(1.0), sx * grow, sy * grow);
            let glass = palette
                .glass(Surface::Lens)
                .radius(lens.height() * 0.5)
                .opacity(shown * if active { 1.0 } else { 0.6 })
                .elevation(if active { 0.7 } else { 0.0 })
                .hover(if resp.hovered() { 1.0 } else { 0.0 })
                .lit(light, at);
            ui.painter().add(glass.shape(ui.ctx(), lens));
        }
        let fg = if active {
            palette.accent
        } else if resp.hovered() {
            palette.text_primary
        } else {
            palette.text_secondary
        };
        let icon_rect = Rect::from_center_size(
            rect.center(),
            Vec2::splat(size * 0.5 * (1.0 + (sx - 1.0) * 0.6)),
        );
        paint_icon(ui.painter(), icon_rect, icon, fg);
    }
    label_button(ui, &resp, tooltip, active, palette);
    resp.on_hover_text(tooltip)
}

/// Capsule chip / pill with optional icon. `active` turns it into tinted accent glass.
pub fn chip(
    ui: &mut Ui,
    icon: Option<IconKind>,
    label: &str,
    active: bool,
    palette: &YejianPalette,
    height: f32,
) -> Response {
    chip_labeled(ui, icon, label, label, active, palette, height)
}

/// Capsule chip / pill with a distinct programmatic accessibility label (useful for symbol-only
/// chips such as `"↔"`). `active` turns it into tinted accent glass.
pub fn chip_labeled(
    ui: &mut Ui,
    icon: Option<IconKind>,
    label: &str,
    accessible_label: &str,
    active: bool,
    palette: &YejianPalette,
    height: f32,
) -> Response {
    let font = FontId::proportional((height * 0.46).clamp(11.0, 13.5));
    let fg = if active {
        palette.accent_fg
    } else {
        palette.text_primary
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let icon_w = if icon.is_some() {
        height * 0.5 + 5.0
    } else {
        0.0
    };
    let pad = (height * 0.45).clamp(9.0, 14.0);
    let width = pad * 2.0 + icon_w + galley.size().x;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let (sx, sy, _) = wobble(ui, &resp, true);
        let (light, at) = press_light(ui.ctx(), &resp);
        let body = scaled(rect, sx, sy);
        let mut glass = palette
            .glass(Surface::Lens)
            .radius(body.height() * 0.5)
            .hover(if resp.hovered() { 1.0 } else { 0.0 })
            .lit(light, at);
        if active {
            glass = glass.tint(palette.accent).elevation(0.8);
        } else {
            glass = glass
                .opacity(if resp.hovered() { 0.85 } else { 0.55 })
                .elevation(0.0);
        }
        ui.painter().add(glass.shape(ui.ctx(), body));
        let mut x = body.center().x - (icon_w + galley.size().x) * 0.5;
        if let Some(icon) = icon {
            let ir = Rect::from_center_size(
                pos2(x + height * 0.25, body.center().y),
                Vec2::splat(height * 0.5),
            );
            paint_icon(ui.painter(), ir, icon, fg);
            x += icon_w;
        }
        ui.painter()
            .galley(pos2(x, body.center().y - galley.size().y * 0.5), galley, fg);
    }
    label_button(ui, &resp, accessible_label, active, palette);
    resp
}

/// Selectable capsule: a raised clear lens when selected, a faint lens on hover otherwise.
pub fn lens_chip(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    palette: &YejianPalette,
    height: f32,
) -> Response {
    let font = FontId::proportional((height * 0.46).clamp(11.0, 13.5));
    let fg = if selected {
        palette.text_primary
    } else {
        palette.text_secondary
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let pad = (height * 0.45).clamp(9.0, 14.0);
    let (rect, resp) =
        ui.allocate_exact_size(vec2(galley.size().x + pad * 2.0, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let (sx, sy, shown) = wobble(ui, &resp, selected);
        let (light, at) = press_light(ui.ctx(), &resp);
        if shown > 0.01 {
            let body = scaled(rect, sx, sy);
            let glass = palette
                .glass(Surface::Lens)
                .radius(body.height() * 0.5)
                .opacity(shown * if selected { 1.0 } else { 0.5 })
                .elevation(if selected { 0.7 } else { 0.0 })
                .lit(light, at);
            ui.painter().add(glass.shape(ui.ctx(), body));
        }
        let c = if resp.hovered() {
            palette.text_primary
        } else {
            fg
        };
        ui.painter().galley(
            pos2(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            c,
        );
    }
    label_button(ui, &resp, label, selected, palette);
    resp
}

/// Selectable capsule with a compact format badge pill beside the label.
pub fn lens_chip_with_badge(
    ui: &mut Ui,
    label: &str,
    badge: &str,
    selected: bool,
    palette: &YejianPalette,
    height: f32,
) -> Response {
    let font = FontId::proportional((height * 0.46).clamp(11.0, 13.5));
    let fg = if selected {
        palette.text_primary
    } else {
        palette.text_secondary
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let badge_galley = ui.painter().layout_no_wrap(
        badge.to_string(),
        FontId::proportional(9.0),
        palette.accent,
    );
    let pad = (height * 0.38).clamp(8.0, 12.0);
    let gap = 6.0;
    let badge_w = badge_galley.size().x + 8.0;
    let badge_h = 15.0;
    let total_w = pad + galley.size().x + gap + badge_w + pad;
    let (rect, resp) = ui.allocate_exact_size(vec2(total_w, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let (sx, sy, shown) = wobble(ui, &resp, selected);
        let (light, at) = press_light(ui.ctx(), &resp);
        if shown > 0.01 {
            let body = scaled(rect, sx, sy);
            let glass = palette
                .glass(Surface::Lens)
                .radius(body.height() * 0.5)
                .opacity(shown * if selected { 1.0 } else { 0.5 })
                .elevation(if selected { 0.7 } else { 0.0 })
                .lit(light, at);
            ui.painter().add(glass.shape(ui.ctx(), body));
        }
        let c = if resp.hovered() {
            palette.text_primary
        } else {
            fg
        };
        let label_x = rect.left() + pad;
        let label_w = galley.size().x;
        ui.painter().galley(
            pos2(label_x, rect.center().y - galley.size().y * 0.5),
            galley,
            c,
        );
        let badge_rect = Rect::from_center_size(
            pos2(label_x + label_w + gap + badge_w * 0.5, rect.center().y),
            vec2(badge_w, badge_h),
        );
        ui.painter()
            .rect_filled(badge_rect, 4.5, palette.accent.gamma_multiply(0.13));
        ui.painter().galley(
            badge_rect.center() - badge_galley.size() * 0.5,
            badge_galley,
            palette.accent,
        );
    }
    let accessible = format!("{label} ({badge})");
    label_button(ui, &resp, &accessible, selected, palette);
    resp
}

pub(crate) const BUTTON_HEIGHT: f32 = 30.0;

/// Text button on glass. `primary` is tinted accent glass, otherwise clear glass.
pub fn button(ui: &mut Ui, label: &str, primary: bool, palette: &YejianPalette) -> Response {
    chip(ui, None, label, primary, palette, BUTTON_HEIGHT)
}

/// Coral-tinted icon button for destructive actions, with accessible name, role, and focus ring.
pub fn danger_icon_button(
    ui: &mut Ui,
    icon: IconKind,
    tooltip: &str,
    palette: &YejianPalette,
    size: f32,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let enabled = ui.is_enabled();
    if ui.is_rect_visible(rect) {
        let hovered = enabled && resp.hovered();
        if hovered {
            ui.painter().rect_filled(
                rect.shrink(1.0),
                CornerRadius::same((size * 0.5).round() as u8),
                palette.danger.gamma_multiply(0.18),
            );
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let fg = if !enabled {
            palette.text_muted.gamma_multiply(0.45)
        } else if hovered {
            palette.danger
        } else {
            palette.danger.gamma_multiply(0.88)
        };
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(size * 0.5));
        paint_icon(ui.painter(), icon_rect, icon, fg);
        focus_ring(ui, &resp, rect, size * 0.5, palette);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tooltip));
    resp.on_hover_text(tooltip)
}

/// Coral-tinted confirmation button for destructive actions, with accessible name, role, and focus ring.
pub fn danger_button(ui: &mut Ui, label: &str, palette: &YejianPalette) -> Response {
    let font = FontId::proportional(13.0);
    let fg = Color32::from_rgb(255, 240, 238);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let size = vec2(galley.size().x + 28.0, 32.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let base = if palette.is_dark {
            Color32::from_rgb(168, 28, 34)
        } else {
            Color32::from_rgb(204, 44, 42)
        };
        let fill = if resp.is_pointer_button_down_on() {
            base.gamma_multiply(0.85)
        } else if resp.hovered() {
            Color32::from_rgb(
                base.r().saturating_add(18),
                base.g().saturating_add(8),
                base.b().saturating_add(8),
            )
        } else {
            base
        };
        ui.painter().rect_filled(rect, CornerRadius::same(10), fill);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(10),
            egui::Stroke::new(1.0, palette.danger.gamma_multiply(0.55)),
            egui::StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg);
        focus_ring(ui, &resp, rect, 10.0, palette);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Selectable custom-painted swatch or radio button with accessible name/state and a two-color
/// focus ring. `paint` draws the swatch interior inside the allocated `rect`.
#[allow(clippy::too_many_arguments)]
pub fn swatch_button(
    ui: &mut Ui,
    size: Vec2,
    radius: f32,
    role: egui::Role,
    label: &str,
    selected: bool,
    palette: &YejianPalette,
    paint: impl FnOnce(&mut Ui, Rect, &Response),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(role, ui.is_enabled(), selected, label));
    if ui.is_rect_visible(rect) {
        paint(ui, rect, &resp);
        focus_ring(ui, &resp, rect, radius, palette);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Minimum WCAG 2.2 SC 2.5.8 target size for disclosure buttons and aligned leaf spacers.
pub const DISCLOSURE_SIZE: f32 = 24.0;

/// Selectable navigation or search result row with accessible name/state, hover/active fill,
/// pointing-hand cursor, and a two-color focus ring that stays visible even when `active`.
pub fn nav_row(
    ui: &mut Ui,
    size: Vec2,
    label: &str,
    active: bool,
    palette: &YejianPalette,
    paint: impl FnOnce(&mut Ui, Rect, &Response),
) -> Response {
    let size = vec2(size.x.max(1.0), size.y.max(30.0));
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), active, label)
    });
    if ui.is_rect_visible(rect) {
        if active {
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(8),
                palette.accent.gamma_multiply(0.12),
            );
        } else if resp.hovered() || resp.has_focus() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), palette.card_hover);
        }
        paint(ui, rect, &resp);
        focus_ring(ui, &resp, rect, 8.0, palette);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Expand/collapse disclosure button with a 24x24 px minimum hit target (WCAG 2.2 SC 2.5.8),
/// compact centered chevron glyph, hover fill, AccessKit expanded state, and two-color focus ring.
pub fn disclosure_button(
    ui: &mut Ui,
    expanded: bool,
    label: &str,
    palette: &YejianPalette,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(DISCLOSURE_SIZE), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    ui.ctx().accesskit_node_builder(resp.id, |b| {
        b.set_expanded(expanded);
    });
    if ui.is_rect_visible(rect) {
        if resp.hovered() || resp.has_focus() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), palette.card_hover);
        }
        let fg = if resp.hovered() || resp.has_focus() {
            palette.text_primary
        } else {
            palette.text_muted
        };
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(11.0));
        paint_icon(
            ui.painter(),
            icon_rect,
            if expanded {
                IconKind::ChevronDown
            } else {
                IconKind::ChevronRight
            },
            fg,
        );
        focus_ring(ui, &resp, rect, 6.0, palette);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Single-line or multi-line [`egui::TextEdit`] with a programmatic AccessKit label and a
/// two-color focus ring. Shared with `yejian-web`.
pub fn labeled_text_edit(
    ui: &mut Ui,
    edit: egui::TextEdit<'_>,
    label: &str,
    palette: &YejianPalette,
) -> Response {
    let resp = ui.add(edit);
    ui.ctx().accesskit_node_builder(resp.id, |b| {
        b.set_label(label);
    });
    if ui.is_rect_visible(resp.rect) {
        let radius = f32::from(ui.visuals().widgets.active.corner_radius.nw).max(4.0);
        focus_ring(ui, &resp, resp.rect, radius, palette);
    }
    resp
}

/// Progress bar with a WCAG 1.4.11 track rim (`palette.widget_rim()`) and a programmatic
/// `Role::ProgressIndicator` label. Shared with `yejian-web`.
pub fn progress_bar(
    ui: &mut Ui,
    size: Vec2,
    fraction: f32,
    fill: Color32,
    label: &str,
    palette: &YejianPalette,
) -> Response {
    let fraction = fraction.clamp(0.0, 1.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let radius = rect.height() * 0.5;
        let painter = ui.painter();
        painter.rect_filled(rect, radius, palette.divider);
        let filled = Rect::from_min_size(rect.min, vec2(rect.width() * fraction, rect.height()));
        if filled.is_positive() {
            painter.rect_filled(filled, radius, fill);
        }
        painter.rect_stroke(
            rect,
            radius,
            egui::Stroke::new(1.0, palette.widget_rim()),
            egui::StrokeKind::Outside,
        );
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, label));
    resp
}

/// One option of a [`segmented`] control.
#[derive(Clone, Copy)]
pub struct Seg<'a> {
    pub icon: Option<IconKind>,
    pub label: &'a str,
    pub badge: Option<&'a str>,
}

impl<'a> Seg<'a> {
    pub fn text(label: &'a str) -> Self {
        Self {
            icon: None,
            label,
            badge: None,
        }
    }

    pub fn icon(icon: IconKind, label: &'a str) -> Self {
        Self {
            icon: Some(icon),
            label,
            badge: None,
        }
    }

    pub fn badge(mut self, b: &'a str) -> Self {
        self.badge = Some(b);
        self
    }
}

/// Segmented control (GlassTabs: travel). A glass lens slides between options on a spring,
/// stretching as it travels. An index past the end selects nothing. Returns the option clicked
/// this frame.
pub fn segmented(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    items: &[Seg<'_>],
    selected: usize,
    palette: &YejianPalette,
    height: f32,
    fill_width: bool,
) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    let id = ui.make_persistent_id(id_salt);
    let ctx = ui.ctx().clone();
    let inset = 3.0;
    let font = FontId::proportional((height * 0.44).clamp(11.0, 13.5));
    let badge_font = FontId::proportional((height * 0.32).clamp(9.0, 10.5));
    let icon_s = (height * 0.46).round();

    let natural: Vec<f32> = items
        .iter()
        .map(|it| {
            let g = ui
                .painter()
                .layout_no_wrap(it.label.to_string(), font.clone(), Color32::WHITE);
            let mut w = g.size().x + 22.0;
            if it.icon.is_some() {
                w += icon_s + 5.0;
            }
            if let Some(b) = it.badge {
                let bg =
                    ui.painter()
                        .layout_no_wrap(b.to_string(), badge_font.clone(), Color32::WHITE);
                w += bg.size().x + 4.0;
            }
            w
        })
        .collect();
    let natural_total: f32 = natural.iter().sum::<f32>() + inset * 2.0;
    let total_w = if fill_width {
        ui.available_width().max(natural_total)
    } else {
        natural_total
    };
    let (outer, _) = ui.allocate_exact_size(vec2(total_w, height), Sense::hover());
    if !ui.is_rect_visible(outer) {
        return None;
    }

    // Widths: natural, or shared out evenly when filling the row.
    let widths: Vec<f32> = if fill_width {
        let free = total_w - inset * 2.0;
        let even = free / items.len() as f32;
        if natural.iter().all(|w| *w <= even) {
            vec![even; items.len()]
        } else {
            let extra = (free - natural.iter().sum::<f32>()) / items.len() as f32;
            natural.iter().map(|w| w + extra).collect()
        }
    } else {
        natural
    };
    let mut rects = Vec::with_capacity(items.len());
    let mut x = outer.left() + inset;
    for w in &widths {
        rects.push(Rect::from_min_size(
            pos2(x, outer.top() + inset),
            vec2(*w, height - inset * 2.0),
        ));
        x += w;
    }

    // Well.
    ui.painter().add(
        palette
            .glass(Surface::Well)
            .radius(height * 0.5)
            .shape(&ctx, outer),
    );

    let mut clicked = None;
    let mut responses = Vec::with_capacity(items.len());
    for (i, r) in rects.iter().enumerate() {
        let resp = ui.interact(*r, id.with(("seg", i)), Sense::click());
        if resp.clicked() && i != selected {
            clicked = Some(i);
        }
        responses.push(resp);
    }
    let shown_sel = clicked.unwrap_or(selected);

    // Hover hint under a non-selected option.
    for (i, resp) in responses.iter().enumerate() {
        let h = spring(
            &ctx,
            resp.id.with("seg_hover"),
            if resp.hovered() && i != shown_sel {
                1.0
            } else {
                0.0
            },
            springs::SLIDE,
        )
        .clamp(0.0, 1.0);
        if h > 0.01 {
            let r = rects[i];
            ui.painter().add(
                palette
                    .glass(Surface::Lens)
                    .radius(r.height() * 0.5)
                    .opacity(0.28 * h)
                    .elevation(0.0)
                    .shape(&ctx, r),
            );
        }
    }

    // The lens: travels on SPRINGS.slide, stretches with its speed, squeezes when pressed.
    if let Some(&target) = rects.get(shown_sel) {
        let lx = spring(&ctx, id.with("lens_x"), target.left(), springs::SLIDE);
        let lw = spring(&ctx, id.with("lens_w"), target.width(), springs::SLIDE);
        let travel = ((lx - target.left()).abs() / target.width().max(1.0)).min(1.0);
        let pressed = responses[shown_sel].is_pointer_button_down_on();
        let squeeze = spring(
            &ctx,
            id.with("lens_press"),
            if pressed { 1.0 } else { 0.0 },
            springs::PRESS,
        );
        let lens = Rect::from_min_size(pos2(lx, target.top()), vec2(lw, target.height()))
            .expand2(vec2(4.0 * travel, -1.5 * travel - 1.0 * squeeze));
        let (light, at) = press_light(&ctx, &responses[shown_sel]);
        ui.painter().add(
            palette
                .glass(Surface::Lens)
                .radius(lens.height() * 0.5)
                .elevation(0.7)
                .lit(light, at)
                .shape(&ctx, lens),
        );
    }

    // Labels.
    for (i, it) in items.iter().enumerate() {
        let r = rects[i];
        let active = i == shown_sel;
        label_button(ui, &responses[i], it.label, active, palette);
        let fg = if active {
            palette.accent
        } else if responses[i].hovered() {
            palette.text_primary
        } else {
            palette.text_secondary
        };
        let g = ui
            .painter()
            .layout_no_wrap(it.label.to_string(), font.clone(), fg);
        let bg = it.badge.map(|b| {
            ui.painter()
                .layout_no_wrap(b.to_string(), badge_font.clone(), palette.text_muted)
        });
        let mut content_w = g.size().x;
        if it.icon.is_some() {
            content_w += icon_s + 5.0;
        }
        if let Some(b) = &bg {
            content_w += b.size().x + 4.0;
        }
        let mut x = r.center().x - content_w * 0.5;
        if let Some(icon) = it.icon {
            paint_icon(
                ui.painter(),
                Rect::from_center_size(pos2(x + icon_s * 0.5, r.center().y), Vec2::splat(icon_s)),
                icon,
                fg,
            );
            x += icon_s + 5.0;
        }
        ui.painter()
            .galley(pos2(x, r.center().y - g.size().y * 0.5), g.clone(), fg);
        x += g.size().x + 4.0;
        if let Some(b) = bg {
            ui.painter().galley(
                pos2(x, r.center().y - b.size().y * 0.5 + 1.0),
                b,
                palette.text_muted,
            );
        }
        if responses[i].hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    clicked
}

/// Glass switch (Switch: flip). The thumb is a glass lens that swells while held.
/// Prefer [`switch_labeled`] or [`switch_row`] so assistive technology receives a programmatic name.
pub fn switch(ui: &mut Ui, on: &mut bool, palette: &YejianPalette) -> Response {
    switch_labeled(ui, on, "", palette)
}

/// Glass switch with an explicit programmatic accessibility label.
pub fn switch_labeled(
    ui: &mut Ui,
    on: &mut bool,
    label: &str,
    palette: &YejianPalette,
) -> Response {
    let size = vec2(44.0, 26.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), *on, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let ctx = ui.ctx().clone();
        let t = spring(
            &ctx,
            resp.id.with("switch_t"),
            if *on { 1.0 } else { 0.0 },
            springs::SLIDE,
        );
        let held = spring(
            &ctx,
            resp.id.with("switch_held"),
            if resp.is_pointer_button_down_on() {
                1.0
            } else {
                0.0
            },
            springs::PRESS,
        );
        let track = mix(palette.track, palette.accent, t.clamp(0.0, 1.0));
        ui.painter()
            .rect_filled(rect, CornerRadius::same((size.y * 0.5) as u8), track);
        ui.painter().add(
            palette
                .glass(Surface::Well)
                .radius(size.y * 0.5)
                .opacity(0.9)
                .shape(&ctx, rect),
        );
        let th = size.y - 4.0;
        let tw = th + 6.0 + 8.0 * held;
        let x0 = rect.left() + 2.0;
        let x1 = rect.right() - 2.0 - tw;
        let x = x0 + (x1 - x0) * t;
        let thumb = Rect::from_min_size(pos2(x, rect.top() + 2.0), vec2(tw, th)).expand(2.5 * held);
        let (light, at) = press_light(&ctx, &resp);
        let glass = Glass::new(Surface::Lens, false)
            .radius(thumb.height() * 0.5)
            .elevation(0.9)
            .opacity(1.0 - 0.35 * held.clamp(0.0, 1.0))
            .lit(light, at);
        ui.painter().add(glass.shape(&ctx, thumb));
        focus_ring(ui, &resp, rect, size.y * 0.5, palette);
    }
    resp
}

/// Labelled switch row: label on the left, switch on the right.
pub fn switch_row(
    ui: &mut Ui,
    on: &mut bool,
    label: impl Into<egui::WidgetText>,
    palette: &YejianPalette,
) -> Response {
    let widget_text: egui::WidgetText = label.into();
    let name = widget_text.text().to_owned();
    let mut out = None;
    ui.horizontal(|ui| {
        ui.add(egui::Label::new(widget_text).wrap());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            out = Some(switch_labeled(ui, on, &name, palette));
        });
    });
    out.expect("switch row always shows its switch")
}

/// Glass range slider (RangeSlider: slide). The thumb is a glass capsule that follows the
/// pointer on SPRINGS.drag and swells while hovered or dragged.
/// Prefer [`slider_labeled`] so assistive technology receives a programmatic name.
pub fn slider(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    palette: &YejianPalette,
) -> Response {
    slider_labeled(ui, value, range, "", palette)
}

/// Glass range slider with an explicit programmatic accessibility label.
pub fn slider_labeled(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    label: &str,
    palette: &YejianPalette,
) -> Response {
    let height = 24.0;
    let width = ui.available_width().max(80.0);
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, height), Sense::click_and_drag());
    let (lo, hi) = (*range.start(), *range.end());
    let span = (hi - lo).max(1e-6);
    let thumb_w = 30.0;
    let thumb_h = 20.0;
    let x0 = rect.left() + thumb_w * 0.5;
    let x1 = rect.right() - thumb_w * 0.5;

    if (resp.dragged() || resp.clicked() || resp.drag_started())
        && let Some(p) = resp.interact_pointer_pos()
    {
        let t = ((p.x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0);
        let nv = lo + t * span;
        if (nv - *value).abs() > f32::EPSILON {
            *value = nv;
            resp.mark_changed();
        }
    }
    if resp.has_focus() {
        let step = span / 100.0;
        let delta = ui.input(|i| {
            let mut d = 0.0;
            if i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::ArrowUp) {
                d += step;
            }
            if i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowDown) {
                d -= step;
            }
            d
        });
        if delta != 0.0 {
            *value = (*value + delta).clamp(lo, hi);
            resp.mark_changed();
        }
    }

    resp.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(*value), label));
    ui.ctx().accesskit_node_builder(resp.id, |b| {
        b.set_min_numeric_value(f64::from(lo));
        b.set_max_numeric_value(f64::from(hi));
        b.set_numeric_value(f64::from(*value));
    });

    if ui.is_rect_visible(rect) {
        let ctx = ui.ctx().clone();
        let t = ((*value - lo) / span).clamp(0.0, 1.0);
        let cx = spring(
            &ctx,
            resp.id.with("slider_x"),
            x0 + (x1 - x0) * t,
            springs::DRAG,
        );
        let active = resp.hovered() || resp.dragged() || resp.has_focus();
        let swell = spring(
            &ctx,
            resp.id.with("slider_swell"),
            if resp.dragged() {
                1.0
            } else if active {
                0.5
            } else {
                0.0
            },
            springs::HOVER_Y,
        );
        let track_h = 6.0;
        let track = Rect::from_center_size(rect.center(), vec2(rect.width() - 4.0, track_h));
        ui.painter()
            .rect_filled(track, CornerRadius::same(3), palette.track);
        let fill = Rect::from_min_max(track.min, pos2(cx.max(track.left() + track_h), track.max.y));
        ui.painter()
            .rect_filled(fill, CornerRadius::same(3), palette.accent);
        let thumb = Rect::from_center_size(
            pos2(cx, rect.center().y),
            vec2(thumb_w + 8.0 * swell, thumb_h + 4.0 * swell),
        );
        let (light, at) = press_light(&ctx, &resp);
        let glass = Glass::new(Surface::Lens, false)
            .radius(thumb.height() * 0.5)
            .elevation(0.9)
            .opacity(1.0 - 0.3 * swell.clamp(0.0, 1.0))
            .lit(light, at);
        ui.painter().add(glass.shape(&ctx, thumb));
        focus_ring(ui, &resp, rect, height * 0.5, palette);
        if active {
            ctx.set_cursor_icon(egui::CursorIcon::Grab);
        }
    }
    resp
}

/// Thin hairline divider used inside glass groups.
pub fn vdivider(ui: &mut Ui, palette: &YejianPalette, height: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(1.0, height), Sense::hover());
    ui.painter()
        .rect_filled(r, CornerRadius::ZERO, palette.divider);
}

/// A full-width hairline separator.
pub fn hdivider(ui: &mut Ui, palette: &YejianPalette) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(r, CornerRadius::ZERO, palette.divider);
}

/// Small round close button used in panel and HUD headers.
pub fn close_button(ui: &mut Ui, tooltip: &str, palette: &YejianPalette) -> Response {
    icon_button(ui, IconKind::Close, tooltip, false, palette, 26.0)
}

/// The dimmed backdrop laid behind a modal glass dialog.
pub fn scrim(palette: &YejianPalette) -> Color32 {
    Color32::from_black_alpha(if palette.is_dark { 120 } else { 56 })
}

/// Paint a glass surface over `rect` on a painter whose clip is widened so the shadow shows.
pub fn paint_resting_glass(ui: &Ui, glass: Glass, rect: Rect) {
    let wide = ui.ctx().content_rect().expand(80.0);
    ui.painter()
        .clone()
        .with_clip_rect(wide)
        .add(glass.shape(ui.ctx(), rect));
}

/// Centered frosted-glass recovery card shown inside a page slot when rendering fails after
/// exhausting automatic retries. Returns `true` if the user clicked the Retry button.
pub fn page_render_error_card(
    ui: &mut Ui,
    page_rect: Rect,
    page: u32,
    attempts: u8,
    error: &str,
    palette: &YejianPalette,
) -> bool {
    let mut retry_clicked = false;

    // Subtle page number watermark at the bottom-right corner of the page slot.
    ui.painter().text(
        pos2(page_rect.right() - 18.0, page_rect.bottom() - 16.0),
        egui::Align2::RIGHT_BOTTOM,
        format!("{page}"),
        FontId::proportional(11.5),
        palette.text_muted.gamma_multiply(0.7),
    );

    let card_w = (page_rect.width() - 32.0).clamp(180.0, 340.0);
    let card_h = (page_rect.height() - 24.0).clamp(160.0, 240.0);
    let card_bounds = Rect::from_center_size(page_rect.center(), vec2(card_w, card_h));

    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(card_bounds)
            .id_salt(("yejian_page_render_error_card", page)),
        |ui| {
            ui.centered_and_justified(|ui| {
                card(
                    ui,
                    palette
                        .glass(Surface::Panel)
                        .radius(18.0)
                        .frost(false)
                        .cover(0.92),
                    Margin::same(22),
                    |ui| {
                        ui.set_width((card_w - 44.0).max(136.0));
                        ui.vertical_centered(|ui| {
                            // Amber warning badge
                            let (badge_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                            let warm = palette.accent_warm;
                            ui.painter().circle_filled(
                                badge_rect.center(),
                                22.0,
                                warm.gamma_multiply(0.14),
                            );
                            ui.painter().circle_stroke(
                                badge_rect.center(),
                                22.0,
                                egui::Stroke::new(1.0, warm.gamma_multiply(0.28)),
                            );
                            paint_icon(ui.painter(), badge_rect.shrink(11.0), IconKind::Warning, warm);

                            ui.add_space(12.0);
                            ui.label(
                                egui::RichText::new(crate::trf!(
                                    "无法渲染第 {} 页",
                                    "Could not render page {}",
                                    page
                                ))
                                .font(crate::style::kai(18.0))
                                .color(palette.text_primary),
                            );
                            ui.add_space(4.0);
                            let sub = ui.add(
                                egui::Label::new(
                                    egui::RichText::new(crate::trf!(
                                        "尝试 {} 次后仍无法绘制此页。",
                                        "This page could not be drawn after {} attempts.",
                                        attempts
                                    ))
                                    .size(13.0)
                                    .color(palette.text_secondary),
                                )
                                .wrap(),
                            );
                            if !error.is_empty() {
                                sub.on_hover_text(error);
                            }
                            ui.add_space(16.0);

                            // Vermilion primary Retry button matching Yejian's seal accent.
                            let label = crate::i18n::tr("重试", "Retry");
                            let font = FontId::proportional(13.5);
                            let fg = crate::style::YEJIAN_SEAL_INK;
                            let galley =
                                ui.painter().layout_no_wrap(label.to_string(), font, fg);
                            let icon_sz = 14.0;
                            let gap = 7.0;
                            let pad_x = 18.0;
                            let btn_h = 34.0;
                            let btn_w = pad_x * 2.0 + icon_sz + gap + galley.size().x;
                            let (btn_rect, resp) =
                                ui.allocate_exact_size(vec2(btn_w, btn_h), Sense::click());
                            if ui.is_rect_visible(btn_rect) {
                                let (sx, sy, _) = wobble(ui, &resp, true);
                                let (light, at) = press_light(ui.ctx(), &resp);
                                let body = scaled(btn_rect, sx, sy);
                                let glass = palette
                                    .glass(Surface::Lens)
                                    .radius(10.0)
                                    .tint(crate::style::YEJIAN_SEAL_BG)
                                    .elevation(0.85)
                                    .hover(if resp.hovered() { 1.0 } else { 0.0 })
                                    .lit(light, at);
                                ui.painter().add(glass.shape(ui.ctx(), body));
                                let total_w = icon_sz + gap + galley.size().x;
                                let x0 = body.center().x - total_w * 0.5;
                                let ir = Rect::from_center_size(
                                    pos2(x0 + icon_sz * 0.5, body.center().y),
                                    Vec2::splat(icon_sz),
                                );
                                paint_icon(ui.painter(), ir, IconKind::RotateCw, fg);
                                ui.painter().galley(
                                    pos2(
                                        x0 + icon_sz + gap,
                                        body.center().y - galley.size().y * 0.5,
                                    ),
                                    galley,
                                    fg,
                                );
                            }
                            label_button(ui, &resp, label, true, palette);
                            if resp.clicked() {
                                retry_clicked = true;
                            }
                        });
                    },
                );
            });
        },
    );

    retry_clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_frame(
        ctx: &egui::Context,
        viewport: Rect,
        ui_fn: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            },
            ui_fn,
        );
        out.textures_delta.clear();
        out
    }

    fn has_accent_focus_ring(shapes: &[egui::epaint::ClippedShape], palette: &YejianPalette) -> bool {
        fn visit(shape: &egui::Shape, accent: Color32) -> bool {
            match shape {
                egui::Shape::Rect(r) => {
                    r.stroke.color == accent && (r.stroke.width - 2.0).abs() < 0.01
                }
                egui::Shape::Vec(v) => v.iter().any(|s| visit(s, accent)),
                _ => false,
            }
        }
        shapes.iter().any(|cs| visit(&cs.shape, palette.accent))
    }

    fn accesskit_nodes(
        output: &egui::FullOutput,
    ) -> Vec<(
        egui::accesskit::Role,
        Option<String>,
        Option<egui::accesskit::Toggled>,
    )> {
        let Some(update) = output.platform_output.accesskit_update.as_ref() else {
            return Vec::new();
        };
        update
            .nodes
            .iter()
            .map(|(_, node)| (node.role(), node.label().map(str::to_owned), node.toggled()))
            .collect()
    }

    #[test]
    fn danger_buttons_expose_accesskit_names_and_focus_rings() {
        for is_dark in [false, true] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let palette = YejianPalette::for_polarity(is_dark);
            let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 200.0));

            let mut icon_id = None;
            let mut btn_id = None;
            let output = run_frame(&ctx, viewport, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let r1 =
                        danger_icon_button(ui, IconKind::Trash, "Clear page icon", &palette, 30.0);
                    let r2 = danger_button(ui, "Clear page", &palette);
                    icon_id = Some(r1.id);
                    btn_id = Some(r2.id);
                });
            });
            let nodes = accesskit_nodes(&output);
            assert!(
                nodes.iter().any(|(r, l, _)| {
                    *r == egui::accesskit::Role::Button && l.as_deref() == Some("Clear page icon")
                }),
                "danger_icon_button should expose localized Button label"
            );
            assert!(
                nodes.iter().any(|(r, l, _)| {
                    *r == egui::accesskit::Role::Button && l.as_deref() == Some("Clear page")
                }),
                "danger_button should expose localized Button label"
            );
            assert!(!has_accent_focus_ring(&output.shapes, &palette));

            for target in [icon_id.unwrap(), btn_id.unwrap()] {
                ctx.memory_mut(|m| m.request_focus(target));
                let focused = run_frame(&ctx, viewport, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        danger_icon_button(ui, IconKind::Trash, "Clear page icon", &palette, 30.0);
                        danger_button(ui, "Clear page", &palette);
                    });
                });
                assert!(
                    has_accent_focus_ring(&focused.shapes, &palette),
                    "focused danger control should paint two-color focus ring (is_dark={is_dark})"
                );
            }
        }
    }

    #[test]
    fn swatch_button_paints_focus_ring_when_selected_and_unselected() {
        for is_dark in [false, true] {
            for selected in [false, true] {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let palette = YejianPalette::for_polarity(is_dark);
                let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(200.0, 120.0));
                let mut id = None;
                let out = run_frame(&ctx, viewport, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let resp = swatch_button(
                            ui,
                            vec2(31.0, 36.0),
                            8.0,
                            egui::Role::RadioButton,
                            "Ink Black",
                            selected,
                            &palette,
                            |_, _, _| {},
                        );
                        id = Some(resp.id);
                    });
                });
                let expected_toggle = if selected {
                    Some(egui::accesskit::Toggled::True)
                } else {
                    Some(egui::accesskit::Toggled::False)
                };
                let nodes = accesskit_nodes(&out);
                assert!(nodes.iter().any(|(r, l, t)| {
                    *r == egui::accesskit::Role::RadioButton
                        && l.as_deref() == Some("Ink Black")
                        && *t == expected_toggle
                }));

                ctx.memory_mut(|m| m.request_focus(id.unwrap()));
                let focused = run_frame(&ctx, viewport, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        swatch_button(
                            ui,
                            vec2(31.0, 36.0),
                            8.0,
                            egui::Role::RadioButton,
                            "Ink Black",
                            selected,
                            &palette,
                            |_, _, _| {},
                        );
                    });
                });
                assert!(
                    has_accent_focus_ring(&focused.shapes, &palette),
                    "swatch_button must paint focus ring (is_dark={is_dark}, selected={selected})"
                );
            }
        }
    }

    #[test]
    fn labeled_text_edit_preserves_password_role_and_sets_label_and_focus_ring() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let palette = YejianPalette::for_polarity(false);
        let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 200.0));
        let mut page_buf = String::from("12");
        let mut pass_buf = String::new();
        let mut pass_id = None;

        let out = run_frame(&ctx, viewport, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                labeled_text_edit(
                    ui,
                    egui::TextEdit::singleline(&mut page_buf),
                    "Jump to page number",
                    &palette,
                );
                let r = labeled_text_edit(
                    ui,
                    egui::TextEdit::singleline(&mut pass_buf).password(true),
                    "PDF password",
                    &palette,
                );
                pass_id = Some(r.id);
            });
        });
        let nodes = accesskit_nodes(&out);
        assert!(
            nodes.iter().any(|(r, l, _)| {
                *r == egui::accesskit::Role::TextInput && l.as_deref() == Some("Jump to page number")
            }),
            "page-jump TextEdit should have TextInput role and programmatic label"
        );
        assert!(
            nodes.iter().any(|(r, l, _)| {
                *r == egui::accesskit::Role::PasswordInput && l.as_deref() == Some("PDF password")
            }),
            "password TextEdit should preserve PasswordInput role and programmatic label"
        );

        ctx.memory_mut(|m| m.request_focus(pass_id.unwrap()));
        let focused = run_frame(&ctx, viewport, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                labeled_text_edit(
                    ui,
                    egui::TextEdit::singleline(&mut page_buf),
                    "Jump to page number",
                    &palette,
                );
                labeled_text_edit(
                    ui,
                    egui::TextEdit::singleline(&mut pass_buf).password(true),
                    "PDF password",
                    &palette,
                );
            });
        });
        assert!(has_accent_focus_ring(&focused.shapes, &palette));
    }

    #[test]
    fn chip_labeled_exposes_distinct_accessible_name() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let palette = YejianPalette::for_polarity(false);
        let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(200.0, 100.0));
        let out = run_frame(&ctx, viewport, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                chip_labeled(
                    ui,
                    None,
                    "↔",
                    "Swap departure & arrival",
                    false,
                    &palette,
                    24.0,
                );
            });
        });
        let nodes = accesskit_nodes(&out);
        assert!(nodes.iter().any(|(r, l, _)| {
            *r == egui::accesskit::Role::Button && l.as_deref() == Some("Swap departure & arrival")
        }));
    }

    #[test]
    fn progress_bar_paints_widget_rim_and_exposes_accesskit_label() {
        for is_dark in [false, true] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let palette = YejianPalette::for_polarity(is_dark);
            let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(240.0, 80.0));
            let out = run_frame(&ctx, viewport, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    progress_bar(
                        ui,
                        vec2(140.0, 7.0),
                        0.65,
                        palette.accent,
                        "Fullness 65",
                        &palette,
                    );
                });
            });
            let nodes = accesskit_nodes(&out);
            assert!(
                nodes.iter().any(|(r, l, _)| {
                    *r == egui::accesskit::Role::ProgressIndicator
                        && l.as_deref() == Some("Fullness 65")
                }),
                "progress_bar should expose ProgressIndicator role and label (is_dark={is_dark})"
            );
            let expected_rim = palette.widget_rim();
            let has_rim = out.shapes.iter().any(|cs| match &cs.shape {
                egui::Shape::Rect(r) => {
                    r.stroke.color == expected_rim && (r.stroke.width - 1.0).abs() < 0.01
                }
                _ => false,
            });
            assert!(
                has_rim,
                "progress_bar should stroke its track with palette.widget_rim() (is_dark={is_dark})"
            );
        }
    }

    #[test]
    fn nav_row_exposes_button_role_selection_state_min_height_and_focus_ring() {
        for is_dark in [false, true] {
            for active in [false, true] {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let palette = YejianPalette::for_polarity(is_dark);
                let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(260.0, 120.0));
                let mut id = None;
                let mut allocated = Rect::NOTHING;

                let out = run_frame(&ctx, viewport, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let resp = nav_row(
                            ui,
                            vec2(200.0, 20.0),
                            "Chapter 1, page 4",
                            active,
                            &palette,
                            |_, _, _| {},
                        );
                        id = Some(resp.id);
                        allocated = resp.rect;
                    });
                });
                assert!(
                    allocated.height() >= 30.0,
                    "nav_row must allocate at least 30 px height, got {}",
                    allocated.height()
                );
                let expected_toggle = if active {
                    Some(egui::accesskit::Toggled::True)
                } else {
                    Some(egui::accesskit::Toggled::False)
                };
                let nodes = accesskit_nodes(&out);
                assert!(
                    nodes.iter().any(|(r, l, t)| {
                        *r == egui::accesskit::Role::Button
                            && l.as_deref() == Some("Chapter 1, page 4")
                            && *t == expected_toggle
                    }),
                    "nav_row should expose Role::Button, label, and selection state (active={active})"
                );
                assert!(!has_accent_focus_ring(&out.shapes, &palette));

                ctx.memory_mut(|m| m.request_focus(id.unwrap()));
                let focused = run_frame(&ctx, viewport, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        nav_row(
                            ui,
                            vec2(200.0, 32.0),
                            "Chapter 1, page 4",
                            active,
                            &palette,
                            |_, _, _| {},
                        );
                    });
                });
                assert!(
                    has_accent_focus_ring(&focused.shapes, &palette),
                    "focused nav_row must paint focus ring (is_dark={is_dark}, active={active})"
                );
            }
        }
    }

    #[test]
    fn disclosure_button_exposes_24px_target_expanded_state_and_focus_ring() {
        for is_dark in [false, true] {
            for expanded in [false, true] {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let palette = YejianPalette::for_polarity(is_dark);
                let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(200.0, 100.0));
                let mut id = None;
                let mut allocated = Rect::NOTHING;
                let label = if expanded {
                    "Collapse Chapter 1"
                } else {
                    "Expand Chapter 1"
                };

                let out = run_frame(&ctx, viewport, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let resp = disclosure_button(ui, expanded, label, &palette);
                        id = Some(resp.id);
                        allocated = resp.rect;
                    });
                });
                assert!(
                    allocated.width() >= 24.0 && allocated.height() >= 24.0,
                    "disclosure_button must allocate at least 24x24 px, got {:?}",
                    allocated.size()
                );
                let update = out
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("accesskit update");
                assert!(
                    update.nodes.iter().any(|(_, node)| {
                        node.role() == egui::accesskit::Role::Button
                            && node.label() == Some(label)
                            && node.is_expanded() == Some(expanded)
                    }),
                    "disclosure_button should expose Button role, label, and expanded={expanded}"
                );
                assert!(!has_accent_focus_ring(&out.shapes, &palette));

                ctx.memory_mut(|m| m.request_focus(id.unwrap()));
                let focused = run_frame(&ctx, viewport, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        disclosure_button(ui, expanded, label, &palette);
                    });
                });
                assert!(
                    has_accent_focus_ring(&focused.shapes, &palette),
                    "focused disclosure_button must paint focus ring (is_dark={is_dark}, expanded={expanded})"
                );
            }
        }
    }

    #[test]
    fn inset_scroll_area_keeps_nav_row_and_disclosure_focus_rings_unclipped() {
        let ctx = egui::Context::default();
        let palette = YejianPalette::for_polarity(true);
        let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(260.0, 140.0));
        let mut disc_id = None;
        let mut row_id = None;

        run_frame(&ctx, viewport, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(4, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                disc_id = Some(
                                    disclosure_button(ui, true, "Collapse Intro", &palette).id,
                                );
                                let row_w = (ui.available_width() - 4.0).max(80.0);
                                row_id = Some(
                                    nav_row(
                                        ui,
                                        vec2(row_w, 30.0),
                                        "Intro, page 1",
                                        true,
                                        &palette,
                                        |_, _, _| {},
                                    )
                                    .id,
                                );
                            });
                        });
                });
            });
        });

        for target in [disc_id.unwrap(), row_id.unwrap()] {
            ctx.memory_mut(|m| m.request_focus(target));
            let focused = run_frame(&ctx, viewport, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(Margin::symmetric(4, 4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    disclosure_button(ui, true, "Collapse Intro", &palette);
                                    let row_w = (ui.available_width() - 4.0).max(80.0);
                                    nav_row(
                                        ui,
                                        vec2(row_w, 30.0),
                                        "Intro, page 1",
                                        true,
                                        &palette,
                                        |_, _, _| {},
                                    );
                                });
                            });
                    });
                });
            });
            let accent_rect = focused.shapes.iter().find_map(|cs| {
                if let egui::Shape::Rect(r) = &cs.shape
                    && r.stroke.color == palette.accent
                    && (r.stroke.width - 2.0).abs() < 0.01
                {
                    Some((r.rect.expand(r.stroke.width), cs.clip_rect))
                } else {
                    None
                }
            });
            let (ring_outer, clip) = accent_rect.expect("accent focus ring shape");
            assert!(
                clip.contains_rect(ring_outer),
                "focus ring {ring_outer:?} should fit inside scroll clip_rect {clip:?}"
            );
        }
    }
}
