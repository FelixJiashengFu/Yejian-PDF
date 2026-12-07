//! Crisp custom vector icons rendered via `egui::Painter` — zero broken OS emoji glyphs.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};

use crate::style::{YEJIAN_SEAL_BG, YEJIAN_SEAL_BORDER, YEJIAN_SEAL_INK, YejianPalette};

/// All vector icons used across Yejian PDF's toolbars, drawers, and modals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    OpenFolder,
    Sidebar,
    Thumbnails,
    Outline,
    Bookmark,
    BookmarkFilled,
    Search,
    Appearance,
    Fullscreen,
    ExitFullscreen,
    SinglePage,
    ContinuousScroll,
    DualPage,
    RotateCw,
    FocusRuler,
    Timer,
    Toolkit,
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    Plus,
    Minus,
    FitWidth,
    FitPage,
    Close,
    Trash,
    Lock,
    Sparkles,
    Hand,
    TextSelect,
}

/// Paint the iconic Yejian vermilion seal square (`页`).
pub fn draw_yejian_seal(painter: &egui::Painter, rect: Rect) {
    let radius = (rect.width() * 0.22).clamp(3.0, 8.0);
    painter.rect_filled(
        rect,
        CornerRadius::same(radius.round() as u8),
        YEJIAN_SEAL_BG,
    );
    painter.rect_stroke(
        rect.shrink(0.5),
        CornerRadius::same(radius.round() as u8),
        Stroke::new(1.0, YEJIAN_SEAL_BORDER),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center() + vec2(0.0, -0.5),
        Align2::CENTER_CENTER,
        "页",
        FontId::proportional(rect.height() * 0.62),
        YEJIAN_SEAL_INK,
    );
}

/// Paint a crisp 1:1 vector icon centered inside `rect`.
pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: IconKind, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let u = s / 16.0; // normalized 16x16 coordinate unit
    let stroke = Stroke::new((1.45 * (s / 16.0)).clamp(1.15, 2.0), color);
    let thin = Stroke::new((1.2 * (s / 16.0)).clamp(1.0, 1.7), color);
    let pt = |x: f32, y: f32| pos2(c.x + (x - 8.0) * u, c.y + (y - 8.0) * u);

    match icon {
        IconKind::OpenFolder => {
            let pts = vec![
                pt(2.0, 4.0),
                pt(6.2, 4.0),
                pt(7.6, 5.6),
                pt(14.0, 5.6),
                pt(14.0, 12.6),
                pt(2.0, 12.6),
                pt(2.0, 4.0),
            ];
            painter.add(egui::Shape::line(pts, stroke));
        }
        IconKind::Sidebar => {
            let outer = Rect::from_min_max(pt(2.0, 3.0), pt(14.0, 13.0));
            painter.rect_stroke(outer, CornerRadius::same(2), stroke, StrokeKind::Middle);
            painter.line_segment([pt(6.2, 3.0), pt(6.2, 13.0)], stroke);
            painter.line_segment([pt(3.6, 6.0), pt(4.8, 6.0)], thin);
            painter.line_segment([pt(3.6, 8.2), pt(4.8, 8.2)], thin);
        }
        IconKind::Thumbnails => {
            let cells = [
                (2.4, 2.6, 7.0, 7.0),
                (9.0, 2.6, 13.6, 7.0),
                (2.4, 9.0, 7.0, 13.4),
                (9.0, 9.0, 13.6, 13.4),
            ];
            for (x0, y0, x1, y1) in cells {
                painter.rect_stroke(
                    Rect::from_min_max(pt(x0, y0), pt(x1, y1)),
                    CornerRadius::same(1),
                    thin,
                    StrokeKind::Middle,
                );
            }
        }
        IconKind::Outline => {
            for &(y, x0, x1) in &[(4.2, 2.2, 13.8), (8.0, 4.4, 13.8), (11.8, 4.4, 11.8)] {
                painter.line_segment([pt(x0, y), pt(x1, y)], stroke);
            }
            painter.circle_filled(pt(2.6, 8.0), 1.0 * u, color);
            painter.circle_filled(pt(2.6, 11.8), 1.0 * u, color);
        }
        IconKind::Bookmark => {
            let pts = vec![
                pt(4.2, 2.4),
                pt(11.8, 2.4),
                pt(11.8, 13.8),
                pt(8.0, 10.6),
                pt(4.2, 13.8),
                pt(4.2, 2.4),
            ];
            painter.add(egui::Shape::line(pts, stroke));
        }
        IconKind::BookmarkFilled => {
            let pts = vec![
                pt(4.2, 2.4),
                pt(11.8, 2.4),
                pt(11.8, 13.8),
                pt(8.0, 10.6),
                pt(4.2, 13.8),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        IconKind::Search => {
            painter.circle_stroke(pt(7.0, 7.0), 4.2 * u, stroke);
            painter.line_segment([pt(10.2, 10.2), pt(13.8, 13.8)], stroke);
        }
        IconKind::Appearance => {
            // Minimalist split-page / contrast emblem matching Yejian's 外观 icon
            let outer = Rect::from_min_max(pt(2.4, 2.4), pt(13.6, 13.6));
            painter.rect_stroke(outer, CornerRadius::same(3), stroke, StrokeKind::Middle);
            let half = Rect::from_min_max(pt(8.0, 2.8), pt(13.2, 13.2));
            painter.rect_filled(half, CornerRadius::same(2), color.linear_multiply(0.28));
            painter.line_segment([pt(8.0, 2.4), pt(8.0, 13.6)], thin);
        }
        IconKind::Fullscreen => {
            let segs = [
                (pt(2.4, 5.8), pt(2.4, 2.4), pt(5.8, 2.4)),
                (pt(10.2, 2.4), pt(13.6, 2.4), pt(13.6, 5.8)),
                (pt(13.6, 10.2), pt(13.6, 13.6), pt(10.2, 13.6)),
                (pt(5.8, 13.6), pt(2.4, 13.6), pt(2.4, 10.2)),
            ];
            for (a, b, d) in segs {
                painter.add(egui::Shape::line(vec![a, b, d], stroke));
            }
        }
        IconKind::ExitFullscreen => {
            let segs = [
                (pt(2.4, 5.6), pt(5.6, 5.6), pt(5.6, 2.4)),
                (pt(10.4, 2.4), pt(10.4, 5.6), pt(13.6, 5.6)),
                (pt(13.6, 10.4), pt(10.4, 10.4), pt(10.4, 13.6)),
                (pt(5.6, 13.6), pt(5.6, 10.4), pt(2.4, 10.4)),
            ];
            for (a, b, d) in segs {
                painter.add(egui::Shape::line(vec![a, b, d], stroke));
            }
        }
        IconKind::SinglePage => {
            let r = Rect::from_min_max(pt(3.8, 2.2), pt(12.2, 13.8));
            painter.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Middle);
            painter.line_segment([pt(5.8, 6.0), pt(10.2, 6.0)], thin);
            painter.line_segment([pt(5.8, 9.0), pt(10.2, 9.0)], thin);
        }
        IconKind::ContinuousScroll => {
            let top = Rect::from_min_max(pt(4.0, 1.8), pt(12.0, 7.2));
            let bot = Rect::from_min_max(pt(4.0, 8.8), pt(12.0, 14.2));
            painter.rect_stroke(top, CornerRadius::same(1), thin, StrokeKind::Middle);
            painter.rect_stroke(bot, CornerRadius::same(1), thin, StrokeKind::Middle);
        }
        IconKind::DualPage => {
            let left = Rect::from_min_max(pt(2.0, 3.0), pt(8.0, 13.0));
            let right = Rect::from_min_max(pt(8.0, 3.0), pt(14.0, 13.0));
            painter.rect_stroke(left, CornerRadius::same(1), stroke, StrokeKind::Middle);
            painter.rect_stroke(right, CornerRadius::same(1), stroke, StrokeKind::Middle);
            painter.line_segment([pt(3.8, 6.2), pt(6.4, 6.2)], thin);
            painter.line_segment([pt(9.6, 6.2), pt(12.2, 6.2)], thin);
        }
        IconKind::RotateCw => {
            let mut arc = Vec::with_capacity(14);
            for k in 0..=12 {
                let ang = -std::f32::consts::FRAC_PI_2
                    + (k as f32 / 12.0) * (std::f32::consts::TAU * 0.78);
                arc.push(pos2(c.x + ang.cos() * 4.8 * u, c.y + ang.sin() * 4.8 * u));
            }
            painter.add(egui::Shape::line(arc, stroke));
            // Arrow head near top
            painter.add(egui::Shape::line(
                vec![pt(8.0, 1.4), pt(10.6, 3.3), pt(7.8, 5.2)],
                thin,
            ));
        }
        IconKind::FocusRuler => {
            painter.line_segment([pt(2.0, 5.4), pt(14.0, 5.4)], stroke);
            painter.line_segment([pt(2.0, 10.6), pt(14.0, 10.6)], stroke);
            let band = Rect::from_min_max(pt(2.0, 5.6), pt(14.0, 10.4));
            painter.rect_filled(band, CornerRadius::ZERO, color.linear_multiply(0.22));
        }
        IconKind::Timer => {
            painter.circle_stroke(pt(8.0, 8.6), 5.0 * u, stroke);
            painter.line_segment([pt(6.2, 2.2), pt(9.8, 2.2)], stroke);
            painter.line_segment([pt(8.0, 8.6), pt(8.0, 5.6)], stroke);
            painter.line_segment([pt(8.0, 8.6), pt(10.6, 9.8)], thin);
        }
        IconKind::Toolkit => {
            // Layered pages / tool stack
            let top = vec![
                pt(8.0, 2.2),
                pt(14.0, 5.4),
                pt(8.0, 8.6),
                pt(2.0, 5.4),
                pt(8.0, 2.2),
            ];
            painter.add(egui::Shape::line(top, stroke));
            painter.add(egui::Shape::line(
                vec![pt(2.2, 8.4), pt(8.0, 11.4), pt(13.8, 8.4)],
                thin,
            ));
            painter.add(egui::Shape::line(
                vec![pt(2.2, 11.0), pt(8.0, 14.0), pt(13.8, 11.0)],
                thin,
            ));
        }
        IconKind::ChevronLeft => {
            painter.add(egui::Shape::line(
                vec![pt(10.0, 3.6), pt(5.6, 8.0), pt(10.0, 12.4)],
                stroke,
            ));
        }
        IconKind::ChevronRight => {
            painter.add(egui::Shape::line(
                vec![pt(6.0, 3.6), pt(10.4, 8.0), pt(6.0, 12.4)],
                stroke,
            ));
        }
        IconKind::ChevronDown => {
            painter.add(egui::Shape::line(
                vec![pt(3.8, 6.0), pt(8.0, 10.2), pt(12.2, 6.0)],
                stroke,
            ));
        }
        IconKind::Plus => {
            painter.line_segment([pt(8.0, 3.2), pt(8.0, 12.8)], stroke);
            painter.line_segment([pt(3.2, 8.0), pt(12.8, 8.0)], stroke);
        }
        IconKind::Minus => {
            painter.line_segment([pt(3.4, 8.0), pt(12.6, 8.0)], stroke);
        }
        IconKind::FitWidth => {
            painter.line_segment([pt(2.6, 8.0), pt(13.4, 8.0)], stroke);
            painter.add(egui::Shape::line(
                vec![pt(5.2, 5.4), pt(2.4, 8.0), pt(5.2, 10.6)],
                thin,
            ));
            painter.add(egui::Shape::line(
                vec![pt(10.8, 5.4), pt(13.6, 8.0), pt(10.8, 10.6)],
                thin,
            ));
        }
        IconKind::FitPage => {
            let r = Rect::from_min_max(pt(3.4, 2.4), pt(12.6, 13.6));
            painter.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Middle);
            painter.line_segment([pt(8.0, 4.8), pt(8.0, 11.2)], thin);
            painter.line_segment([pt(5.4, 8.0), pt(10.6, 8.0)], thin);
        }
        IconKind::Close => {
            painter.line_segment([pt(4.0, 4.0), pt(12.0, 12.0)], stroke);
            painter.line_segment([pt(12.0, 4.0), pt(4.0, 12.0)], stroke);
        }
        IconKind::Trash => {
            painter.line_segment([pt(3.0, 4.4), pt(13.0, 4.4)], stroke);
            painter.line_segment([pt(6.2, 2.6), pt(9.8, 2.6)], stroke);
            painter.add(egui::Shape::line(
                vec![pt(4.4, 4.4), pt(5.0, 13.4), pt(11.0, 13.4), pt(11.6, 4.4)],
                stroke,
            ));
        }
        IconKind::Lock => {
            let body = Rect::from_min_max(pt(3.4, 7.2), pt(12.6, 13.8));
            painter.rect_stroke(body, CornerRadius::same(2), stroke, StrokeKind::Middle);
            painter.add(egui::Shape::line(
                vec![
                    pt(5.4, 7.2),
                    pt(5.4, 4.4),
                    pt(8.0, 2.6),
                    pt(10.6, 4.4),
                    pt(10.6, 7.2),
                ],
                stroke,
            ));
        }
        IconKind::Sparkles => {
            let star = vec![
                pt(8.0, 2.0),
                pt(9.5, 6.5),
                pt(14.0, 8.0),
                pt(9.5, 9.5),
                pt(8.0, 14.0),
                pt(6.5, 9.5),
                pt(2.0, 8.0),
                pt(6.5, 6.5),
                pt(8.0, 2.0),
            ];
            painter.add(egui::Shape::line(star, thin));
        }
        IconKind::Hand => {
            let palm = Rect::from_min_max(pt(4.6, 7.2), pt(11.6, 13.4));
            painter.rect_stroke(palm, CornerRadius::same(2), thin, StrokeKind::Middle);
            for &x in &[5.4, 7.2, 9.0, 10.8] {
                painter.line_segment([pt(x, 7.2), pt(x, 3.6)], thin);
            }
        }
        IconKind::TextSelect => {
            painter.line_segment([pt(5.2, 2.6), pt(10.8, 2.6)], stroke);
            painter.line_segment([pt(8.0, 2.6), pt(8.0, 13.4)], stroke);
            painter.line_segment([pt(5.2, 13.4), pt(10.8, 13.4)], stroke);
        }
    }
}

/// Crisp icon-only toolbar button with subtle hover and active state.
pub fn icon_button(
    ui: &mut Ui,
    icon: IconKind,
    tooltip: &str,
    active: bool,
    palette: &YejianPalette,
) -> Response {
    let size = Vec2::splat(30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let bg = if active {
            palette.card_active
        } else if resp.hovered() {
            palette.card_hover
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
        }
        if active {
            ui.painter().rect_stroke(
                rect.shrink(0.5),
                CornerRadius::same(8),
                Stroke::new(1.0, palette.border_subtle),
                StrokeKind::Inside,
            );
        }
        let fg = if active || resp.hovered() {
            palette.text_primary
        } else {
            palette.text_secondary
        };
        paint_icon(ui.painter(), rect.shrink(6.5), icon, fg);
    }
    resp.on_hover_text(tooltip)
}

/// Refined rounded pill button with icon + label (used for Yejian's signature `外观` pill).
pub fn pill_button(
    ui: &mut Ui,
    icon: IconKind,
    label: &str,
    active: bool,
    palette: &YejianPalette,
) -> Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::proportional(13.0),
        if active {
            palette.accent_pill_fg
        } else {
            palette.text_primary
        },
    );
    let width = 12.0 + 15.0 + 6.0 + galley.size().x + 12.0;
    let size = vec2(width.max(66.0), 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());

    if ui.is_rect_visible(rect) {
        let (bg, fg, stroke) = if active {
            (palette.accent_pill_bg, palette.accent_pill_fg, Stroke::NONE)
        } else if resp.hovered() {
            (
                palette.card_hover,
                palette.text_primary,
                Stroke::new(1.0, palette.border_strong),
            )
        } else {
            (
                palette.card_bg,
                palette.text_primary,
                Stroke::new(1.0, palette.border_subtle),
            )
        };
        ui.painter().rect_filled(rect, CornerRadius::same(15), bg);
        if stroke != Stroke::NONE {
            ui.painter().rect_stroke(
                rect.shrink(0.5),
                CornerRadius::same(15),
                stroke,
                StrokeKind::Inside,
            );
        }

        let icon_rect =
            Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), Vec2::splat(14.0));
        paint_icon(ui.painter(), icon_rect, icon, fg);

        let text_pos = pos2(
            icon_rect.right() + 5.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, fg);
    }

    resp
}
