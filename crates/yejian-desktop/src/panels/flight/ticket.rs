//! Boarding pass with a detachable-looking seat selector. Keep text live and selectable by
//! assistive technology, even when the artwork changes with the light/dark theme.
use super::{BoardingPassSpec, Panorama, paint_dashed_line};
use crate::{
    i18n::{is_en, tr},
    style::YejianPalette,
};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use yejian_core::derive_gate_code;

pub(super) fn paint_boarding_pass(
    ui: &mut Ui,
    spec: BoardingPassSpec<'_>,
    p: &YejianPalette,
) -> bool {
    let w = ui.available_width();
    let narrow = w < 560.0;
    let h = if narrow {
        (w / 3.0 + 44.0).clamp(144.0, 200.0)
    } else {
        (w * 0.215).max(142.0)
    };
    let (ticket, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let gate = derive_gate_code(spec.from.iata, spec.seat);
    let dest = if spec.mystery { "???" } else { spec.to.iata };
    let from = if is_en() {
        spec.from.city_en
    } else {
        spec.from.city_zh
    };
    let to = if spec.mystery {
        tr("盲盒", "Mystery")
    } else if is_en() {
        spec.to.city_en
    } else {
        spec.to.city_zh
    };
    let distance = if spec.mystery {
        "??? km".to_owned()
    } else {
        format!("{:.0} km", spec.distance_km)
    };
    let cabin = if is_en() {
        spec.cabin.label_en()
    } else {
        spec.cabin.label_zh()
    };
    let tag = if is_en() {
        spec.tag.label_en()
    } else {
        spec.tag.label_zh()
    };
    let title = spec.doc_title.unwrap_or(tr("自由阅读", "Free reading"));
    let label = crate::trf!(
        "{}   {from} → {to}   ·   {cabin} {}   ·   登机口 {gate}   ·   {title}   ·   点击选座",
        "{}   {from} → {to}   ·   {cabin} {}   ·   Gate {gate}   ·   {title}   ·   Choose a seat",
        spec.flight_number,
        spec.seat
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label));
    if !ui.is_rect_visible(ticket) {
        return false;
    }
    let mut photo = ticket;
    if narrow {
        photo.max.y -= 40.0;
    } else {
        photo.max.x -= 128.0;
    }
    let brush = ui.painter_at(ticket);
    let paper = if p.is_dark {
        Color32::from_rgb(33, 53, 59)
    } else {
        Color32::from_rgb(250, 246, 235)
    };
    brush.rect_filled(ticket, 15.0, paper);
    let scene = if p.is_dark {
        Panorama::Aurora
    } else {
        Panorama::Dawn
    };
    let corners = if narrow {
        CornerRadius {
            nw: 15,
            ne: 15,
            sw: 0,
            se: 0,
        }
    } else {
        CornerRadius {
            nw: 15,
            ne: 0,
            sw: 15,
            se: 0,
        }
    };
    scene.paint(ui, photo, corners, Color32::WHITE);
    let white = Color32::from_rgb(255, 251, 241);
    let gold = Color32::from_rgb(255, 222, 161);
    let x = photo.left() + if narrow { 13.0 } else { 23.0 };
    let cy = photo.center().y;
    let k = (photo.width() / 610.0).clamp(0.55, 1.05);
    let route = format!("{}  →  {dest}", spec.from.iata);
    let mono = |size| FontId::monospace(size);
    let face = |size| FontId::proportional(size);
    let line = |y, text: &str, font, color| {
        brush.text(pos2(x, y), Align2::LEFT_CENTER, text, font, color);
    };
    line(
        photo.top() + 0.16 * photo.height(),
        &format!("{}   /   {}", tr("登机牌", "PASS"), spec.flight_number),
        mono((12.0 * k).max(10.0)),
        gold,
    );
    line(cy - photo.height() * 0.105, &route, mono(34.0 * k), white);
    if w >= 425.0 {
        let y = cy + photo.height() * 0.085;
        let city_font = face(13.0 * k.max(0.86));
        line(y, from, city_font.clone(), white);
        brush.text(
            pos2(x + 209.0 * k, y),
            Align2::CENTER_CENTER,
            to,
            city_font,
            white,
        );
    }
    let info = if w < 425.0 {
        format!("{} min", spec.duration_mins)
    } else {
        format!("{} min   /   {distance}", spec.duration_mins)
    };
    line(
        photo.bottom() - photo.height() * 0.225,
        &info,
        mono((13.0 * k).max(10.0)),
        gold,
    );
    if !narrow {
        let note = format!("{tag}   ·   {title}");
        let g = brush.layout(note, face(11.5), white, f32::INFINITY);
        let clip = Rect::from_min_size(
            pos2(x, photo.bottom() - 28.0),
            vec2(photo.width() * 0.37, 27.0),
        );
        let text = if g.size().x > clip.width() {
            let mut job = egui::text::LayoutJob::simple_singleline(
                format!("{tag}   ·   {title}"),
                face(11.5),
                white,
            );
            job.wrap.max_width = clip.width();
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            brush.layout_job(job)
        } else {
            g
        };
        brush.with_clip_rect(clip).galley(
            pos2(x, clip.center().y - text.size().y * 0.5 - 2.0),
            text,
            white,
        );
    }
    let perf = Stroke::new(1.0, p.text_muted.gamma_multiply(0.65));
    if narrow {
        let y = ticket.bottom() - 20.0;
        brush.text(
            pos2(x, y),
            Align2::LEFT_CENTER,
            format!("{}  ·  {}  ·  {cabin}", spec.seat, gate),
            face(12.0),
            p.text_primary,
        );
        brush.text(
            pos2(ticket.right() - 14.0, y),
            Align2::RIGHT_CENTER,
            tr("选座  ›", "Seat  ›"),
            face(12.0),
            p.accent,
        );
    } else {
        let sx = photo.right() + 64.0;
        let stub = |y, text: &str, font, color| {
            brush.text(
                pos2(sx, ticket.top() + y * h),
                Align2::CENTER_CENTER,
                text,
                font,
                color,
            );
        };
        paint_dashed_line(
            &brush,
            photo.right_top(),
            photo.right_bottom(),
            3.5,
            3.0,
            perf,
        );
        for point in [photo.right_top(), photo.right_bottom()] {
            brush.circle_filled(
                point,
                5.0,
                if p.is_dark {
                    Color32::from_rgb(31, 45, 51)
                } else {
                    Color32::from_rgb(247, 249, 244)
                },
            );
        }
        stub(
            0.14,
            tr("座 位  /  SEAT", "S E A T"),
            mono(10.5),
            p.text_secondary,
        );
        stub(0.33, spec.seat, mono(31.0), p.accent);
        stub(0.50, cabin, face(12.0), p.text_primary);
        stub(0.64, &format!("GATE  {gate}"), mono(11.5), p.text_secondary);
        // Decorative bars vary with flight and seat. They contain no document identifiers.
        let mut seed = spec
            .flight_number
            .bytes()
            .chain(spec.seat.bytes())
            .fold(97u32, |hash, b| {
                hash.wrapping_mul(31).wrapping_add(b as u32)
            });
        let mut at = sx - 43.0;
        while at < sx + 42.0 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let bw = 0.8 + 0.65 * ((seed >> 29) & 3) as f32;
            brush.rect_filled(
                Rect::from_min_size(pos2(at, ticket.bottom() - h * 0.245), vec2(bw, h * 0.136)),
                0.0,
                p.text_primary.gamma_multiply(0.85),
            );
            at += bw + 0.9 + 0.5 * ((seed >> 27) & 3) as f32;
        }
    }
    let active = resp.hovered() || resp.has_focus();
    brush.rect_stroke(
        ticket,
        15.0,
        if active {
            Stroke::new(1.6, p.accent)
        } else {
            Stroke::new(1.0, p.border_subtle)
        },
        StrokeKind::Inside,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
        .clicked()
}
