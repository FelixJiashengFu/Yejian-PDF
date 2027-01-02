//! Crisp custom vector icons rendered via `egui::Painter` — zero broken OS emoji glyphs.

use eframe::egui::{
    self, Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2,
    vec2,
};

use eframe::emath::GuiRounding as _;

use crate::style::{YEJIAN_SEAL_INK, YejianPalette};

/// Ends of the seal gradient, as in `assets/icon.svg`.
const SEAL_TOP: Color32 = Color32::from_rgb(210, 80, 63);
const SEAL_LOW: Color32 = Color32::from_rgb(178, 58, 45);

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
    Focus,
    MoreHoriz,
    Timer,
    Airplane,
    Sound,
    Muted,
    Toolkit,
    Print,
    Download,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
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
    Star,
    Pen,
    Highlighter,
    Eraser,
    Undo,
    DockCorner,
    Warning,
    Redo,
    Alert,
}

/// Paint the vermilion seal of the app icon: the same red, corners, inner line and 页.
pub fn draw_yejian_seal(painter: &egui::Painter, rect: Rect) {
    let side = rect.width().min(rect.height());
    let rect = Rect::from_center_size(rect.center(), Vec2::splat(side))
        .round_to_pixels(painter.pixels_per_point());
    let radius = side * 0.21;
    let lerp = |a: Color32, b: Color32, t: f32| {
        let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t) as u8;
        Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
    };
    painter.add(
        egui::epaint::Shadow {
            offset: [0, (side * 0.05).round().max(1.0) as i8],
            blur: (side * 0.16).round().clamp(2.0, 24.0) as u8,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(98, 24, 16, 80),
        }
        .as_shape(rect, radius),
    );
    painter.rect_filled(rect, radius, lerp(SEAL_TOP, SEAL_LOW, 0.5));
    // The gradient is a fan inside the antialiased edge drawn above.
    let inner = rect.shrink(0.5);
    let r = (radius - 0.5).max(0.0);
    let mut mesh = egui::Mesh::default();
    let mut point = |p: Pos2| {
        let t = ((p.y - rect.top()) / side).clamp(0.0, 1.0);
        mesh.colored_vertex(p, lerp(SEAL_TOP, SEAL_LOW, t));
    };
    point(inner.center());
    for (corner, from) in [
        (inner.right_bottom() - Vec2::splat(r), 0.0_f32),
        (pos2(inner.left() + r, inner.bottom() - r), 90.0),
        (inner.left_top() + Vec2::splat(r), 180.0),
        (pos2(inner.right() - r, inner.top() + r), 270.0),
    ] {
        for step in 0..=8 {
            let angle = (from + step as f32 * 11.25).to_radians();
            point(corner + r * Vec2::angled(angle));
        }
    }
    for k in 1..=36 {
        mesh.add_triangle(0, k, k % 36 + 1);
    }
    painter.add(mesh);
    let inset = (side * 0.075).max(1.5);
    painter.rect_stroke(
        rect.shrink(inset),
        (radius - inset).max(1.0),
        Stroke::new((side * 0.026).max(0.6), YEJIAN_SEAL_INK.gamma_multiply(0.5)),
        StrokeKind::Inside,
    );
    // Two passes a hair apart give the strokes the weight they have in the icon.
    for dx in [-0.009, 0.009] {
        paint_glyph_centered(
            painter,
            rect.center() + vec2(dx * side, 0.0),
            "页",
            crate::style::kai(side * 0.68),
            YEJIAN_SEAL_INK,
        );
    }
}

/// Paint a single glyph so that its inked bounds, not its line box, are centred on `center`.
pub fn paint_glyph_centered(
    painter: &egui::Painter,
    center: Pos2,
    text: &str,
    font: egui::FontId,
    color: Color32,
) {
    let galley = painter.layout_no_wrap(text.to_owned(), font, color);
    let ink = galley
        .rows
        .iter()
        .flat_map(|r| r.row.glyphs.iter().map(move |g| (r.pos, g)))
        .fold(Rect::NOTHING, |acc, (row_pos, g)| {
            let min = row_pos + g.pos.to_vec2() + g.uv_rect.offset;
            acc.union(Rect::from_min_size(min, g.uv_rect.size))
        });
    let ink = if ink.is_positive() {
        ink
    } else {
        Rect::from_min_size(Pos2::ZERO, galley.size())
    };
    painter.galley(center - ink.center().to_vec2(), galley, color);
}

/// 页间 in Kaishu, optionally followed by its name in script on the same baseline.
/// Returns the clickable response for the whole lockup.
pub fn brand_lockup(ui: &mut Ui, palette: &YejianPalette, subtitle: bool, size: f32) -> Response {
    let mut word = egui::text::LayoutJob::default();
    // The two characters read as one name when they stand closer than running text.
    word.append(
        "页间",
        0.0,
        egui::TextFormat {
            font_id: crate::style::kai(size),
            color: palette.text_primary,
            extra_letter_spacing: -0.09 * size,
            ..Default::default()
        },
    );
    let title = ui.painter().layout_job(word);
    let sub = subtitle.then(|| {
        ui.painter().layout_no_wrap(
            "Yejian".into(),
            crate::style::script(size * 1.08),
            palette.text_secondary,
        )
    });
    let gap = (size * 0.28).round();
    let width = title.size().x + sub.as_ref().map_or(0.0, |s| gap + s.size().x);
    let (rect, resp) = ui.allocate_exact_size(vec2(width.ceil(), size * 1.65), Sense::click());
    let baseline = rect.center().y + size * 0.34;
    let ascent = |g: &std::sync::Arc<egui::Galley>| {
        g.rows
            .first()
            .and_then(|r| r.row.glyphs.first().map(|gl| gl.pos.y))
            .unwrap_or(g.size().y * 0.8)
    };
    let title_w = title.size().x;
    let ta = ascent(&title);
    ui.painter().galley(
        pos2(rect.left(), baseline - ta),
        title,
        palette.text_primary,
    );
    if let Some(s) = sub {
        let sa = ascent(&s);
        ui.painter().galley(
            pos2(rect.left() + title_w + gap, baseline - sa),
            s,
            palette.text_muted,
        );
    }
    let label = if subtitle {
        crate::i18n::tr("页间 Yejian", "Yejian")
    } else {
        crate::i18n::tr("页间", "Yejian")
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    crate::glass_ui::focus_ring(ui, &resp, rect, 8.0, palette);
    resp
}

/// File name, format and page count, shared by the desktop and browser brand capsules.
pub fn document_label(
    ui: &mut Ui,
    palette: &YejianPalette,
    title: &str,
    format: yejian_core::SourceFormat,
    pages: u32,
) {
    ui.spacing_mut().item_spacing.x = 7.0;
    ui.label(
        egui::RichText::new(title)
            .font(crate::style::kai(14.5))
            .color(palette.text_primary),
    );
    let badge = ui.painter().layout_no_wrap(
        format.label().into(),
        egui::FontId::proportional(9.0),
        palette.accent,
    );
    let (rect, _) = ui.allocate_exact_size(vec2(badge.size().x + 10.0, 15.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 4.5, palette.accent.gamma_multiply(0.13));
    ui.painter()
        .galley(rect.center() - badge.size() * 0.5, badge, palette.accent);
    ui.label(
        egui::RichText::new(crate::trf!("{} 页", "{} pages", pages))
            .size(11.5)
            .color(palette.text_muted),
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
        IconKind::Focus => {
            // Four corner viewfinder brackets + center focus dot (center_focus_strong).
            let corners = [
                (pt(2.4, 5.6), pt(2.4, 2.4), pt(5.6, 2.4)),
                (pt(10.4, 2.4), pt(13.6, 2.4), pt(13.6, 5.6)),
                (pt(13.6, 10.4), pt(13.6, 13.6), pt(10.4, 13.6)),
                (pt(5.6, 13.6), pt(2.4, 13.6), pt(2.4, 10.4)),
            ];
            for (a, b, d) in corners {
                painter.add(egui::Shape::line(vec![a, b, d], stroke));
            }
            painter.circle_stroke(pt(8.0, 8.0), 2.5 * u, thin);
            painter.circle_filled(pt(8.0, 8.0), 1.0 * u, color);
        }
        IconKind::MoreHoriz => {
            for x in [3.8, 8.0, 12.2] {
                painter.circle_filled(pt(x, 8.0), 1.35 * u, color);
            }
        }
        IconKind::Timer => {
            painter.circle_stroke(pt(8.0, 8.6), 5.0 * u, stroke);
            painter.line_segment([pt(6.2, 2.2), pt(9.8, 2.2)], stroke);
            painter.line_segment([pt(8.0, 8.6), pt(8.0, 5.6)], stroke);
            painter.line_segment([pt(8.0, 8.6), pt(10.6, 9.8)], thin);
        }
        IconKind::Airplane => {
            // Fuselage, swept wings, and horizontal stabilizers, on a 45° heading.
            painter.add(egui::Shape::convex_polygon(
                vec![
                    pt(2.7, 12.2),
                    pt(11.8, 2.3),
                    pt(13.7, 1.8),
                    pt(14.2, 2.3),
                    pt(13.7, 4.2),
                    pt(3.8, 13.3),
                ],
                color,
                Stroke::NONE,
            ));
            for swap in [false, true] {
                let q = |x, y| {
                    if swap {
                        pt(16.0 - y, 16.0 - x)
                    } else {
                        pt(x, y)
                    }
                };
                painter.add(egui::Shape::convex_polygon(
                    vec![q(1.1, 5.8), q(2.5, 4.5), q(10.8, 5.2), q(7.6, 8.4)],
                    color,
                    Stroke::NONE,
                ));
                painter.add(egui::Shape::convex_polygon(
                    vec![q(1.6, 10.2), q(2.5, 9.4), q(5.9, 10.5), q(3.2, 12.9)],
                    color,
                    Stroke::NONE,
                ));
            }
        }
        IconKind::Sound | IconKind::Muted => {
            painter.add(egui::Shape::line(
                vec![
                    pt(7.2, 2.8),
                    pt(3.9, 5.9),
                    pt(1.6, 5.9),
                    pt(1.6, 10.1),
                    pt(3.9, 10.1),
                    pt(7.2, 13.2),
                    pt(7.2, 2.8),
                ],
                thin,
            ));
            if icon == IconKind::Muted {
                painter.line_segment([pt(10.3, 6.0), pt(14.3, 10.0)], stroke);
                painter.line_segment([pt(10.3, 10.0), pt(14.3, 6.0)], stroke);
            } else {
                for r in [3.8, 6.8] {
                    painter.add(egui::Shape::line(
                        (0..=12)
                            .map(|i| {
                                let a = (i as f32 - 6.0) * 0.13;
                                pt(7.2 + r * a.cos(), 8.0 + r * a.sin())
                            })
                            .collect(),
                        thin,
                    ));
                }
            }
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
        IconKind::Print => {
            // Top paper sheet feeding into the printer body.
            let top_sheet = Rect::from_min_max(pt(4.6, 2.2), pt(11.4, 5.4));
            painter.rect_stroke(top_sheet, CornerRadius::same(1), thin, StrokeKind::Middle);
            // Main printer housing.
            let body = Rect::from_min_max(pt(2.2, 5.4), pt(13.8, 10.6));
            painter.rect_stroke(body, CornerRadius::same(2), stroke, StrokeKind::Middle);
            // Small status LED on upper-right corner.
            painter.circle_filled(pt(11.6, 7.6), 0.9 * u, color);
            // Lower printed sheet emerging from the slot.
            let out_sheet = Rect::from_min_max(pt(4.6, 9.2), pt(11.4, 13.8));
            painter.rect_filled(out_sheet, CornerRadius::same(1), Color32::TRANSPARENT);
            painter.rect_stroke(out_sheet, CornerRadius::same(1), thin, StrokeKind::Middle);
            painter.line_segment([pt(6.0, 11.1), pt(10.0, 11.1)], thin);
            painter.line_segment([pt(6.0, 12.6), pt(8.8, 12.6)], thin);
        }
        IconKind::Download => {
            painter.line_segment([pt(8.0, 2.6), pt(8.0, 10.2)], stroke);
            painter.add(egui::Shape::line(
                vec![pt(5.0, 7.6), pt(8.0, 10.6), pt(11.0, 7.6)],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![pt(2.8, 10.8), pt(2.8, 13.2), pt(13.2, 13.2), pt(13.2, 10.8)],
                stroke,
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
        IconKind::ChevronUp => {
            painter.add(egui::Shape::line(
                vec![pt(3.8, 10.0), pt(8.0, 5.8), pt(12.2, 10.0)],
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
            // Four corner brackets framing a small page: "fit the whole page".
            // Snapped to one pixel centre so both halves stay mirror images.
            let cc = c.round_to_pixel_center(painter.pixels_per_point());
            let outer = vec2(6.0 * u, 6.4 * u).round();
            let arm = (2.6 * u).round();
            for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let p = cc + vec2(sx * outer.x, sy * outer.y);
                painter.add(egui::Shape::line(
                    vec![p - vec2(0.0, sy * arm), p, p - vec2(sx * arm, 0.0)],
                    thin,
                ));
            }
            let page = Rect::from_center_size(cc, vec2(4.4 * u, 5.6 * u).round() * 1.0);
            painter.rect_stroke(page, CornerRadius::same(1), thin, StrokeKind::Middle);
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
        IconKind::Star => {
            let mut pts = Vec::with_capacity(11);
            for k in 0..10 {
                let ang = -std::f32::consts::FRAC_PI_2 + k as f32 * std::f32::consts::PI / 5.0;
                let rad = if k % 2 == 0 { 6.2 } else { 2.6 };
                pts.push(pos2(
                    c.x + ang.cos() * rad * u,
                    c.y + 0.5 * u + ang.sin() * rad * u,
                ));
            }
            pts.push(pts[0]);
            painter.add(egui::Shape::line(pts, thin));
        }
        IconKind::Pen => {
            // A brush-pen: barrel at 45°, fine nib at the lower left.
            painter.add(egui::Shape::line(
                vec![
                    pt(11.4, 2.6),
                    pt(13.4, 4.6),
                    pt(5.6, 12.4),
                    pt(3.0, 13.0),
                    pt(3.6, 10.4),
                    pt(11.4, 2.6),
                ],
                thin,
            ));
            painter.line_segment([pt(9.8, 4.2), pt(11.8, 6.2)], thin);
        }
        IconKind::Highlighter => {
            painter.add(egui::Shape::line(
                vec![
                    pt(10.4, 2.4),
                    pt(13.6, 5.6),
                    pt(8.2, 11.0),
                    pt(5.0, 7.8),
                    pt(10.4, 2.4),
                ],
                thin,
            ));
            painter.add(egui::Shape::line(
                vec![pt(5.0, 7.8), pt(3.4, 11.8), pt(4.2, 12.6), pt(8.2, 11.0)],
                thin,
            ));
            painter.line_segment([pt(2.4, 14.0), pt(13.6, 14.0)], stroke);
        }
        IconKind::Eraser => {
            painter.add(egui::Shape::line(
                vec![
                    pt(9.2, 2.8),
                    pt(13.8, 7.4),
                    pt(7.6, 13.6),
                    pt(4.6, 13.6),
                    pt(2.2, 11.2),
                    pt(9.2, 2.8),
                ],
                thin,
            ));
            painter.line_segment([pt(5.6, 6.8), pt(10.2, 11.4)], thin);
            painter.line_segment([pt(7.6, 13.6), pt(13.8, 13.6)], thin);
        }
        IconKind::Undo => {
            // Arrow pointing left that loops back down: ↶
            let mut curve = vec![pt(3.6, 6.4)];
            for k in 0..=12 {
                let t = k as f32 / 12.0;
                let ang = -std::f32::consts::FRAC_PI_2 + t * std::f32::consts::PI;
                curve.push(pt(9.4 + ang.cos() * 3.6, 10.0 + ang.sin() * 3.6));
            }
            curve.push(pt(5.6, 13.6));
            painter.add(egui::Shape::line(curve, thin));
            painter.add(egui::Shape::line(
                vec![pt(6.2, 3.8), pt(3.6, 6.4), pt(6.2, 9.0)],
                thin,
            ));
        }
        IconKind::DockCorner => {
            // Viewport frame with a docked HUD block in one corner and a corner guide opposite.
            let frame = Rect::from_min_max(pt(2.4, 2.8), pt(13.6, 13.2));
            painter.rect_stroke(frame, CornerRadius::same(2), thin, StrokeKind::Middle);
            let docked = Rect::from_min_max(pt(8.2, 4.4), pt(12.0, 7.6));
            painter.rect_filled(docked, CornerRadius::same(1), color);
            painter.add(egui::Shape::line(
                vec![pt(4.2, 9.2), pt(4.2, 11.4), pt(6.4, 11.4)],
                thin,
            ));
        }
        IconKind::Warning => {
            // Rounded equilateral warning triangle with an exclamation mark inside.
            painter.add(egui::Shape::closed_line(
                vec![pt(8.0, 2.2), pt(14.0, 13.0), pt(2.0, 13.0)],
                stroke,
            ));
            painter.line_segment([pt(8.0, 6.0), pt(8.0, 9.6)], stroke);
            painter.circle_filled(pt(8.0, 11.4), 0.95 * u, color);
        }
        IconKind::Redo => {
            // Arrow pointing right that loops back down: ↷ (horizontal mirror of Undo)
            let mut curve = vec![pt(12.4, 6.4)];
            for k in 0..=12 {
                let t = k as f32 / 12.0;
                let ang = -std::f32::consts::FRAC_PI_2 - t * std::f32::consts::PI;
                curve.push(pt(6.6 + ang.cos() * 3.6, 10.0 + ang.sin() * 3.6));
            }
            curve.push(pt(10.4, 13.6));
            painter.add(egui::Shape::line(curve, thin));
            painter.add(egui::Shape::line(
                vec![pt(9.8, 3.8), pt(12.4, 6.4), pt(9.8, 9.0)],
                thin,
            ));
        }
        IconKind::Alert => {
            // Rounded warning circle with exclamation mark
            painter.circle_stroke(pt(8.0, 8.0), 5.8 * u, thin);
            painter.line_segment([pt(8.0, 4.8), pt(8.0, 8.8)], stroke);
            painter.circle_filled(pt(8.0, 11.1), 0.85 * u, color);
        }
    }
}

/// Icon-only toolbar button: a glass lens that grows on hover and stays while active.
pub fn icon_button(
    ui: &mut Ui,
    icon: IconKind,
    tooltip: &str,
    active: bool,
    palette: &YejianPalette,
) -> Response {
    crate::glass_ui::icon_button(ui, icon, tooltip, active, palette, 32.0)
}

/// Capsule pill with icon + label (Yejian's signature `外观` pill); tinted glass when active.
pub fn pill_button(
    ui: &mut Ui,
    icon: IconKind,
    label: &str,
    active: bool,
    palette: &YejianPalette,
) -> Response {
    crate::glass_ui::chip(ui, Some(icon), label, active, palette, 32.0)
}

/// The project's GitHub page, for the "Star" button.
pub const REPO_URL: &str = "https://github.com/FelixJiashengFu/Yejian-PDF";

/// A small glass chip that opens the GitHub repository so readers can star it.
pub fn github_star_button(ui: &mut Ui, palette: &YejianPalette) -> Response {
    let resp = crate::glass_ui::chip(
        ui,
        Some(IconKind::Star),
        crate::i18n::tr("点个星", "Star"),
        false,
        palette,
        28.0,
    )
    .on_hover_text(crate::i18n::tr(
        "喜欢页间？去 GitHub 给项目点个 Star ★",
        "Enjoying Yejian? Give it a star on GitHub ★",
    ));
    if resp.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(REPO_URL));
    }
    resp
}
