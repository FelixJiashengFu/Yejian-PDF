//! Handwriting on pages: pen and highlighter strokes from a mouse, pen tablet, touchscreen or
//! Apple Pencil, with an eraser, undo and a small floating toolbar.
//!
//! Shared by the desktop app and the web reader. Strokes are stored in the page's unrotated
//! normalized frame (see [`yejian_core::InkStroke`]), so they stay on the same words at any
//! zoom level or rotation.

use eframe::egui::{
    self, Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, Vec2, pos2, vec2,
};
use yejian_core::{InkStroke, InkTool, PageRotation};

use crate::glass_ui;
use crate::i18n::tr;
use crate::icons::{IconKind, paint_icon};
use crate::style::{YejianPalette, hex_to_color32};

/// A brush in the ink toolbar.
pub struct InkBrush {
    pub name_zh: &'static str,
    pub name_en: &'static str,
    pub tool: InkTool,
    pub color: &'static str,
    /// Nominal width as a fraction of the page width.
    pub width: f32,
}

pub const BRUSHES: [InkBrush; 6] = [
    InkBrush {
        name_zh: "墨黑",
        name_en: "Ink black",
        tool: InkTool::Pen,
        color: "#1F2328",
        width: 0.0026,
    },
    InkBrush {
        name_zh: "朱红",
        name_en: "Vermilion",
        tool: InkTool::Pen,
        color: "#C8463A",
        width: 0.0026,
    },
    InkBrush {
        name_zh: "靛蓝",
        name_en: "Indigo",
        tool: InkTool::Pen,
        color: "#2F5DA8",
        width: 0.0026,
    },
    InkBrush {
        name_zh: "月白",
        name_en: "Moon white",
        tool: InkTool::Pen,
        color: "#ECEFF4",
        width: 0.0026,
    },
    InkBrush {
        name_zh: "荧光黄",
        name_en: "Yellow marker",
        tool: InkTool::Highlighter,
        color: "#F5D547",
        width: 0.016,
    },
    InkBrush {
        name_zh: "薄荷绿",
        name_en: "Mint marker",
        tool: InkTool::Highlighter,
        color: "#7FD8B4",
        width: 0.016,
    },
];

/// Stroke size multipliers for the S / M / L buttons.
pub const SIZES: [f32; 3] = [0.65, 1.0, 1.7];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InkMode {
    /// Not drawing (on the web, an Apple Pencil still writes; see [`InkState::pencil_writes`]).
    #[default]
    Off,
    Draw,
    Erase,
}

/// A stroke being drawn right now.
#[derive(Debug, Clone)]
pub struct LiveStroke {
    pub page: u32,
    pub points: Vec<[f32; 3]>,
}

/// Per-reader handwriting state.
#[derive(Debug, Clone)]
pub struct InkState {
    pub mode: InkMode,
    pub brush: usize,
    pub size: usize,
    pub live: Option<LiveStroke>,
    /// The reader picked a brush; stop choosing one to suit the paper.
    pub brush_chosen: bool,
}

impl Default for InkState {
    fn default() -> Self {
        Self {
            mode: InkMode::Off,
            brush: 0,
            size: 1,
            live: None,
            brush_chosen: false,
        }
    }
}

impl InkState {
    pub fn active(&self) -> bool {
        self.mode != InkMode::Off
    }

    /// Enter or leave handwriting. Until the reader picks a brush, the default suits the
    /// paper: ink black on light paper, moon white on dark paper.
    pub fn toggle(&mut self, dark_paper: bool) {
        self.mode = if self.active() {
            InkMode::Off
        } else {
            InkMode::Draw
        };
        self.live = None;
        if self.active() && !self.brush_chosen {
            self.brush = if dark_paper { 3 } else { 0 };
        }
    }

    /// Brush and width that a new stroke would use.
    pub fn brush(&self) -> (&'static InkBrush, f32) {
        let b = &BRUSHES[self.brush.min(BRUSHES.len() - 1)];
        (b, b.width * SIZES[self.size.min(SIZES.len() - 1)])
    }
}

/// What the page input handler or the toolbar asks the host to do.
#[derive(Debug, Clone)]
pub enum InkEvent {
    /// A stroke was finished; save it.
    Finished(InkStroke),
    /// Delete these strokes (eraser).
    Erase(Vec<String>),
    /// Remove the most recent stroke.
    Undo,
    /// Remove every stroke on the current page.
    ClearPage,
    /// Leave handwriting mode.
    Close,
}

// ------------------------------------------------------------------ geometry

/// Normalized unrotated page point → screen position on `page_rect` (shown with `rotation`).
pub fn to_screen(p: [f32; 2], rotation: PageRotation, page_rect: Rect) -> Pos2 {
    let [x, y] = p;
    let (rx, ry) = match rotation {
        PageRotation::Deg0 => (x, y),
        PageRotation::Deg90 => (1.0 - y, x),
        PageRotation::Deg180 => (1.0 - x, 1.0 - y),
        PageRotation::Deg270 => (y, 1.0 - x),
    };
    pos2(
        page_rect.left() + rx * page_rect.width(),
        page_rect.top() + ry * page_rect.height(),
    )
}

/// Screen position → normalized unrotated page point (inverse of [`to_screen`]).
pub fn to_norm(pos: Pos2, rotation: PageRotation, page_rect: Rect) -> [f32; 2] {
    let rx = ((pos.x - page_rect.left()) / page_rect.width().max(1.0)).clamp(0.0, 1.0);
    let ry = ((pos.y - page_rect.top()) / page_rect.height().max(1.0)).clamp(0.0, 1.0);
    match rotation {
        PageRotation::Deg0 => [rx, ry],
        PageRotation::Deg90 => [ry, 1.0 - rx],
        PageRotation::Deg180 => [1.0 - rx, 1.0 - ry],
        PageRotation::Deg270 => [1.0 - ry, rx],
    }
}

/// Width of the page's long-axis reference used to turn a stroke width into points: strokes
/// keep their size relative to the page whether it is rotated or not.
fn page_ref_width(rotation: PageRotation, page_rect: Rect) -> f32 {
    if rotation.swaps_axes() {
        page_rect.height()
    } else {
        page_rect.width()
    }
}

// ------------------------------------------------------------------ painting

/// Paint a stroke's points.
pub fn paint_points(
    painter: &egui::Painter,
    tool: InkTool,
    color: Color32,
    width: f32,
    points: &[[f32; 3]],
    rotation: PageRotation,
    page_rect: Rect,
) {
    if points.is_empty() {
        return;
    }
    let base = (width * page_ref_width(rotation, page_rect)).max(0.6);
    let screen: Vec<Pos2> = points
        .iter()
        .map(|p| to_screen([p[0], p[1]], rotation, page_rect))
        .collect();
    match tool {
        InkTool::Highlighter => {
            let c = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 92);
            if screen.len() == 1 {
                painter.circle_filled(screen[0], base * 0.5, c);
            } else {
                painter.add(egui::Shape::line(screen, Stroke::new(base, c)));
            }
        }
        InkTool::Pen => {
            // Width follows pressure: 0.5 (mouse) draws the nominal width.
            let w = |p: f32| base * (0.45 + 1.1 * p.clamp(0.0, 1.0));
            if screen.len() == 1 {
                painter.circle_filled(screen[0], w(points[0][2]) * 0.5, color);
                return;
            }
            for i in 1..screen.len() {
                let wi = (w(points[i - 1][2]) + w(points[i][2])) * 0.5;
                painter.line_segment([screen[i - 1], screen[i]], Stroke::new(wi, color));
                painter.circle_filled(screen[i], wi * 0.5, color);
            }
            painter.circle_filled(screen[0], w(points[0][2]) * 0.5, color);
        }
    }
}

/// Paint every stored stroke for `page`.
pub fn paint_page_strokes(
    painter: &egui::Painter,
    strokes: &[InkStroke],
    page: u32,
    rotation: PageRotation,
    page_rect: Rect,
) {
    // Markers first, so pen lines sit on top of them.
    for pass in [InkTool::Highlighter, InkTool::Pen] {
        for s in strokes.iter().filter(|s| s.page == page && s.tool == pass) {
            paint_points(
                painter,
                s.tool,
                hex_to_color32(&s.color),
                s.width,
                &s.points,
                rotation,
                page_rect,
            );
        }
    }
}

// ------------------------------------------------------------------ input

/// Pressure of the latest touch or pen contact this frame (0.5 when nothing reports one).
pub fn current_pressure(ctx: &egui::Context) -> f32 {
    ctx.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::Touch { force: Some(f), .. } if *f > 0.0 => Some(f.clamp(0.05, 1.0)),
            _ => None,
        })
    })
    .unwrap_or(0.5)
}

/// Drive drawing or erasing on one page. `resp` must sense drags over the page.
/// `allow` is false while a gesture should not draw (e.g. a finger on iPad when only the
/// Apple Pencil writes).
#[allow(clippy::too_many_arguments)]
pub fn handle_page_input(
    ui: &egui::Ui,
    resp: &Response,
    state: &mut InkState,
    page: u32,
    page_rect: Rect,
    rotation: PageRotation,
    strokes: &[InkStroke],
    erase: bool,
) -> Vec<InkEvent> {
    let mut out = Vec::new();
    // Raw pointer state rather than egui's drag tracking: egui hit-tests a press against the
    // previous frame's widgets, so on the frame an Apple Pencil first touches the page (and
    // the page only then starts sensing drags) a drag would never start.
    let (pos, pressed, down, released) = ui.ctx().input(|i| {
        (
            i.pointer.interact_pos(),
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.primary_released(),
        )
    });
    let over = resp.contains_pointer();
    let on_page = over && pos.is_some_and(|p| page_rect.contains(p));
    // Two fingers mean pan / zoom, never ink.
    let multi = ui.ctx().input(|i| i.multi_touch().is_some());

    if erase {
        if on_page
            && !multi
            && (pressed || down)
            && let Some(p) = pos
        {
            let hit = strokes_near(strokes, page, p, 9.0, rotation, page_rect);
            if !hit.is_empty() {
                out.push(InkEvent::Erase(hit));
            }
        }
        if on_page {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Cell);
        }
        return out;
    }

    if on_page {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    if multi {
        state.live = None;
        return out;
    }
    let pressure = current_pressure(ui.ctx());
    if pressed
        && on_page
        && let Some(p) = pos
    {
        let [x, y] = to_norm(p, rotation, page_rect);
        state.live = Some(LiveStroke {
            page,
            points: vec![[x, y, pressure]],
        });
    }
    if (down || released)
        && let Some(live) = state.live.as_mut()
        && live.page == page
    {
        // Every pointer position since the last frame, not just the latest: fast
        // handwriting would otherwise turn into straight segments.
        let mut moves: Vec<Pos2> = ui.ctx().input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::PointerMoved(p) => Some(*p),
                    egui::Event::Touch {
                        phase: egui::TouchPhase::Move,
                        pos,
                        ..
                    } => Some(*pos),
                    _ => None,
                })
                .collect()
        });
        if moves.is_empty()
            && let Some(p) = pos
        {
            moves.push(p);
        }
        for p in moves {
            let last = live.points.last().copied().unwrap_or([0.0, 0.0, 0.5]);
            let last_screen = to_screen([last[0], last[1]], rotation, page_rect);
            if last_screen.distance(p) >= 1.0 {
                let [x, y] = to_norm(p, rotation, page_rect);
                live.points.push([x, y, pressure]);
            }
        }
    }
    if released
        && state.live.as_ref().is_some_and(|l| l.page == page)
        && let Some(live) = state.live.take()
    {
        let (brush, width) = state.brush();
        out.push(InkEvent::Finished(InkStroke::new(
            page,
            brush.tool,
            brush.color,
            width,
            live.points,
        )));
    }

    // The stroke in progress.
    if let Some(live) = &state.live
        && live.page == page
    {
        let (brush, width) = state.brush();
        paint_points(
            ui.painter(),
            brush.tool,
            hex_to_color32(brush.color),
            width,
            &live.points,
            rotation,
            page_rect,
        );
    }
    out
}

/// Ids of strokes on `page` passing within `radius` points of `p`.
fn strokes_near(
    strokes: &[InkStroke],
    page: u32,
    p: Pos2,
    radius: f32,
    rotation: PageRotation,
    page_rect: Rect,
) -> Vec<String> {
    let mut out = Vec::new();
    for s in strokes.iter().filter(|s| s.page == page) {
        let half = s.width * page_ref_width(rotation, page_rect) * 0.5;
        let r = radius + half;
        let pts: Vec<Pos2> = s
            .points
            .iter()
            .map(|q| to_screen([q[0], q[1]], rotation, page_rect))
            .collect();
        let near = if pts.len() == 1 {
            pts[0].distance(p) <= r
        } else {
            pts.windows(2).any(|w| dist_to_segment(p, w[0], w[1]) <= r)
        };
        if near {
            out.push(s.id.clone());
        }
    }
    out
}

fn dist_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = if ab.length_sq() > 0.0 {
        ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(a + ab * t)
}

// ------------------------------------------------------------------ toolbar

/// The floating ink toolbar: brushes, eraser, size, undo, clear page, close.
pub fn toolbar(ui: &mut egui::Ui, state: &mut InkState, palette: &YejianPalette) -> Vec<InkEvent> {
    let mut out = Vec::new();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (i, b) in BRUSHES.iter().enumerate() {
            let selected = state.mode == InkMode::Draw && state.brush == i;
            if brush_swatch(ui, b, selected, palette)
                .on_hover_text(tr(b.name_zh, b.name_en))
                .clicked()
            {
                state.brush = i;
                state.brush_chosen = true;
                state.mode = InkMode::Draw;
            }
        }
        glass_ui::vdivider(ui, palette, 18.0);
        if glass_ui::icon_button(
            ui,
            IconKind::Eraser,
            tr(
                "橡皮擦：划过笔迹即可擦除",
                "Eraser: drag across a stroke to remove it",
            ),
            state.mode == InkMode::Erase,
            palette,
            30.0,
        )
        .clicked()
        {
            state.mode = if state.mode == InkMode::Erase {
                InkMode::Draw
            } else {
                InkMode::Erase
            };
        }
        let sizes = [
            (tr("细", "S"), 0usize),
            (tr("中", "M"), 1),
            (tr("粗", "L"), 2),
        ];
        let segs: Vec<glass_ui::Seg<'_>> =
            sizes.iter().map(|(l, _)| glass_ui::Seg::text(l)).collect();
        if let Some(i) = glass_ui::segmented(
            ui,
            "yejian_ink_size",
            &segs,
            state.size.min(2),
            palette,
            28.0,
            false,
        ) {
            state.size = sizes[i].1;
        }
        glass_ui::vdivider(ui, palette, 18.0);
        if glass_ui::icon_button(
            ui,
            IconKind::Undo,
            tr("撤销上一笔 (⌘Z)", "Undo last stroke (⌘Z)"),
            false,
            palette,
            30.0,
        )
        .clicked()
        {
            out.push(InkEvent::Undo);
        }
        if glass_ui::icon_button(
            ui,
            IconKind::Trash,
            tr("清除本页手写", "Clear handwriting on this page"),
            false,
            palette,
            30.0,
        )
        .clicked()
        {
            out.push(InkEvent::ClearPage);
        }
        if glass_ui::icon_button(
            ui,
            IconKind::Close,
            tr("结束手写 (Esc)", "Done writing (Esc)"),
            false,
            palette,
            30.0,
        )
        .clicked()
        {
            out.push(InkEvent::Close);
        }
    });
    out
}

fn brush_swatch(
    ui: &mut egui::Ui,
    b: &InkBrush,
    selected: bool,
    palette: &YejianPalette,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let c = hex_to_color32(b.color);
    let center = rect.center();
    let lift = if resp.hovered() { 1.0 } else { 0.0 };
    if selected {
        ui.painter()
            .circle_stroke(center, 12.5, Stroke::new(2.0, palette.accent));
    }
    match b.tool {
        InkTool::Pen => {
            ui.painter().circle_filled(center, 8.0 + lift, c);
            ui.painter()
                .circle_stroke(center, 8.0 + lift, Stroke::new(1.0, palette.border_strong));
        }
        InkTool::Highlighter => {
            let r = Rect::from_center_size(center, vec2(16.0 + lift, 10.0 + lift));
            ui.painter()
                .rect_filled(r, CornerRadius::same(3), c.gamma_multiply(0.85));
            paint_icon(
                ui.painter(),
                Rect::from_center_size(center, Vec2::splat(12.0)),
                IconKind::Highlighter,
                Color32::from_black_alpha(140),
            );
        }
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_and_page_coordinates_round_trip_under_rotation() {
        let page = Rect::from_min_size(pos2(100.0, 50.0), vec2(400.0, 600.0));
        for rot in [
            PageRotation::Deg0,
            PageRotation::Deg90,
            PageRotation::Deg180,
            PageRotation::Deg270,
        ] {
            let p = [0.2, 0.7];
            let back = to_norm(to_screen(p, rot, page), rot, page);
            assert!(
                (back[0] - p[0]).abs() < 1e-5 && (back[1] - p[1]).abs() < 1e-5,
                "{rot:?}"
            );
        }
        // Top-left of the unrotated page ends up top-right after a quarter turn clockwise.
        assert_eq!(
            to_screen([0.0, 0.0], PageRotation::Deg90, page),
            pos2(500.0, 50.0)
        );
    }

    #[test]
    fn eraser_hits_only_nearby_strokes_on_the_same_page() {
        let page = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 1000.0));
        let a = InkStroke::new(
            1,
            InkTool::Pen,
            "#000000",
            0.002,
            vec![[0.1, 0.1, 0.5], [0.5, 0.1, 0.5]],
        );
        let b = InkStroke::new(1, InkTool::Pen, "#000000", 0.002, vec![[0.1, 0.9, 0.5]]);
        let c = InkStroke::new(2, InkTool::Pen, "#000000", 0.002, vec![[0.3, 0.1, 0.5]]);
        let hit = strokes_near(
            &[a.clone(), b, c],
            1,
            pos2(300.0, 104.0),
            9.0,
            PageRotation::Deg0,
            page,
        );
        assert_eq!(hit, vec![a.id]);
    }

    #[test]
    fn new_strokes_round_their_coordinates() {
        let s = InkStroke::new(
            0,
            InkTool::Highlighter,
            "#F5D547",
            0.016,
            vec![[0.123456, 0.987654, 0.33333]],
        );
        assert_eq!(s.page, 1);
        assert_eq!(s.points[0], [0.1235, 0.9877, 0.33]);
    }
}
