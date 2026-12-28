//! Handwriting on pages: pen and highlighter strokes from a mouse, pen tablet, touchscreen or
//! Apple Pencil, with an eraser, undo and a small floating toolbar.
//!
//! Shared by the desktop app and the web reader. Strokes are stored in the page's unrotated
//! normalized frame (see [`yejian_core::InkStroke`]), so they stay on the same words at any
//! zoom level or rotation.

use std::collections::HashMap;

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, pos2, vec2};
use yejian_core::{InkStroke, InkTool, PageRotation};

use crate::glass_ui;
use crate::i18n::tr;
use crate::icons::IconKind;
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
    /// Not drawing with the mouse. A web reader may still allow Apple Pencil input.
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
    /// When `Some((page, stroke_count))`, the Clear Page confirmation dialog is open.
    pub confirm_clear_page: Option<(u32, usize)>,
}

impl Default for InkState {
    fn default() -> Self {
        Self {
            mode: InkMode::Off,
            brush: 0,
            size: 1,
            live: None,
            brush_chosen: false,
            confirm_clear_page: None,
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
    /// Undo the most recent handwriting command on the current page.
    Undo,
    /// Redo the most recently undone handwriting command on the current page.
    Redo,
    /// Ask for confirmation before clearing the current page.
    RequestClearPage,
    /// Remove every stroke on the given page (emitted only after confirmation).
    ClearPage(u32),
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

/// Derived per-stroke metadata cached in [`InkPageIndex`] so rendering and hit-testing
/// avoid reparsing hex colors or scanning unrelated pages.
#[derive(Debug, Clone, Copy)]
pub struct IndexedStroke {
    /// Index into the source `&[InkStroke]` slice.
    pub index: usize,
    /// Pre-parsed RGB color from `InkStroke::color`.
    pub color: Color32,
    /// Normalized unrotated bounding box `[min_x, min_y, max_x, max_y]`.
    /// `None` when the stroke has no points.
    pub bounds_norm: Option<[f32; 4]>,
}

/// Per-page stroke lists separated by tool so [`paint_page_strokes`] renders
/// `InkTool::Highlighter` before `InkTool::Pen` without scanning the whole document.
#[derive(Debug, Clone, Default)]
pub struct PageStrokeBucket {
    pub highlighters: Vec<IndexedStroke>,
    pub pens: Vec<IndexedStroke>,
}

/// Lightweight per-document index grouping strokes by page, separating highlighters
/// from pen strokes, and caching parsed colors and normalized bounding boxes.
#[derive(Debug, Clone, Default)]
pub struct InkPageIndex {
    pages: HashMap<u32, PageStrokeBucket>,
    stroke_count: usize,
    valid: bool,
}

impl InkPageIndex {
    /// Build a populated index for `strokes`.
    #[cfg(test)]
    pub fn from_strokes(strokes: &[InkStroke]) -> Self {
        let mut index = Self::default();
        index.rebuild(strokes);
        index
    }

    /// Mark the index stale so the next frame rebuilds it from the current stroke slice.
    pub fn invalidate(&mut self) {
        self.valid = false;
        self.pages.clear();
        self.stroke_count = 0;
    }

    /// Rebuild the page index in a single pass over `strokes`.
    pub fn rebuild(&mut self, strokes: &[InkStroke]) {
        self.pages.clear();
        for (index, stroke) in strokes.iter().enumerate() {
            let entry = IndexedStroke {
                index,
                color: hex_to_color32(&stroke.color),
                bounds_norm: compute_norm_bounds(&stroke.points),
            };
            let bucket = self.pages.entry(stroke.page).or_default();
            match stroke.tool {
                InkTool::Highlighter => bucket.highlighters.push(entry),
                InkTool::Pen => bucket.pens.push(entry),
            }
        }
        self.stroke_count = strokes.len();
        self.valid = true;
    }

    /// Ensure the index is up to date for `strokes`, rebuilding only when invalidated
    /// or when the slice length changed.
    pub fn ensure_synced(&mut self, strokes: &[InkStroke]) {
        if !self.valid || self.stroke_count != strokes.len() {
            self.rebuild(strokes);
        }
    }

    /// Look up the indexed strokes for `page`.
    pub fn page_bucket(&self, page: u32) -> Option<&PageStrokeBucket> {
        self.pages.get(&page)
    }
}

fn compute_norm_bounds(points: &[[f32; 3]]) -> Option<[f32; 4]> {
    let first = *points.first()?;
    let mut min_x = first[0];
    let mut min_y = first[1];
    let mut max_x = first[0];
    let mut max_y = first[1];
    for p in &points[1..] {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    Some([min_x, min_y, max_x, max_y])
}

/// Project a normalized unrotated AABB `[min_x, min_y, max_x, max_y]` into screen space
/// under `rotation`.
fn norm_bounds_to_screen_rect(bounds: [f32; 4], rotation: PageRotation, page_rect: Rect) -> Rect {
    let [min_x, min_y, max_x, max_y] = bounds;
    let (rx0, rx1, ry0, ry1) = match rotation {
        PageRotation::Deg0 => (min_x, max_x, min_y, max_y),
        PageRotation::Deg90 => (1.0 - max_y, 1.0 - min_y, min_x, max_x),
        PageRotation::Deg180 => (1.0 - max_x, 1.0 - min_x, 1.0 - max_y, 1.0 - min_y),
        PageRotation::Deg270 => (min_y, max_y, 1.0 - max_x, 1.0 - min_x),
    };
    Rect::from_min_max(
        pos2(
            page_rect.left() + rx0 * page_rect.width(),
            page_rect.top() + ry0 * page_rect.height(),
        ),
        pos2(
            page_rect.left() + rx1 * page_rect.width(),
            page_rect.top() + ry1 * page_rect.height(),
        ),
    )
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
    if points.len() == 1 {
        let p0 = to_screen([points[0][0], points[0][1]], rotation, page_rect);
        match tool {
            InkTool::Highlighter => {
                let c = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 92);
                painter.circle_filled(p0, base * 0.5, c);
            }
            InkTool::Pen => {
                let w0 = base * (0.45 + 1.1 * points[0][2].clamp(0.0, 1.0));
                painter.circle_filled(p0, w0 * 0.5, color);
            }
        }
        return;
    }

    let screen: Vec<Pos2> = points
        .iter()
        .map(|p| to_screen([p[0], p[1]], rotation, page_rect))
        .collect();
    match tool {
        InkTool::Highlighter => {
            let c = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 92);
            painter.add(egui::Shape::line(screen, Stroke::new(base, c)));
        }
        InkTool::Pen => {
            // Width follows pressure: 0.5 (mouse) draws the nominal width.
            let w = |p: f32| base * (0.45 + 1.1 * p.clamp(0.0, 1.0));
            let quant_step = (base * 0.08).max(0.25);
            let quantize = |wi: f32| (wi / quant_step).round() as i32;

            let first_w = (w(points[0][2]) + w(points[1][2])) * 0.5;
            let first_q = quantize(first_w);
            let mut uniform = true;
            let mut sum_w = first_w;
            for i in 2..points.len() {
                let wi = (w(points[i - 1][2]) + w(points[i][2])) * 0.5;
                if quantize(wi) != first_q {
                    uniform = false;
                    break;
                }
                sum_w += wi;
            }

            let start_pos = screen[0];
            let end_pos = screen[screen.len() - 1];
            let start_r = w(points[0][2]) * 0.5;
            let end_r = w(points[points.len() - 1][2]) * 0.5;

            if uniform {
                let mean_w = sum_w / (points.len() - 1) as f32;
                painter.add(egui::Shape::line(screen, Stroke::new(mean_w, color)));
                painter.circle_filled(start_pos, start_r, color);
                painter.circle_filled(end_pos, end_r, color);
                return;
            }

            // Variable-pressure stylus stroke: group consecutive segments with matching
            // quantized widths into contiguous polylines to preserve taper with O(runs) shapes.
            painter.circle_filled(start_pos, start_r, color);
            let mut run_start = 0usize;
            let mut run_q = first_q;
            let mut run_w_sum = first_w;
            let mut run_seg_count = 1usize;
            let mut prev_run_w: Option<f32> = None;

            for i in 2..points.len() {
                let wi = (w(points[i - 1][2]) + w(points[i][2])) * 0.5;
                let qi = quantize(wi);
                if qi == run_q {
                    run_w_sum += wi;
                    run_seg_count += 1;
                } else {
                    let run_end = i - 1;
                    let run_w = run_w_sum / run_seg_count as f32;
                    if let Some(prev_w) = prev_run_w {
                        painter.circle_filled(screen[run_start], prev_w.max(run_w) * 0.5, color);
                    }
                    painter.add(egui::Shape::line(
                        screen[run_start..=run_end].to_vec(),
                        Stroke::new(run_w, color),
                    ));
                    prev_run_w = Some(run_w);
                    run_start = run_end;
                    run_q = qi;
                    run_w_sum = wi;
                    run_seg_count = 1;
                }
            }

            let last_run_w = run_w_sum / run_seg_count as f32;
            if let Some(prev_w) = prev_run_w {
                painter.circle_filled(screen[run_start], prev_w.max(last_run_w) * 0.5, color);
            }
            painter.add(egui::Shape::line(
                screen[run_start..].to_vec(),
                Stroke::new(last_run_w, color),
            ));
            painter.circle_filled(end_pos, end_r, color);
        }
    }
}

/// Paint every stored stroke for `page` using the precomputed `index`.
pub fn paint_page_strokes(
    painter: &egui::Painter,
    strokes: &[InkStroke],
    index: &InkPageIndex,
    page: u32,
    rotation: PageRotation,
    page_rect: Rect,
) {
    let Some(bucket) = index.page_bucket(page) else {
        return;
    };
    // Markers first, so pen lines sit on top of them.
    for entry in bucket.highlighters.iter().chain(bucket.pens.iter()) {
        let Some(s) = strokes.get(entry.index) else {
            continue;
        };
        paint_points(
            painter,
            s.tool,
            entry.color,
            s.width,
            &s.points,
            rotation,
            page_rect,
        );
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

/// Drive drawing or erasing on one page. The caller filters gestures that must not draw.
#[allow(clippy::too_many_arguments)]
pub fn handle_page_input(
    ui: &egui::Ui,
    resp: &Response,
    state: &mut InkState,
    page: u32,
    page_rect: Rect,
    rotation: PageRotation,
    strokes: &[InkStroke],
    index: &InkPageIndex,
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

    // A fine outline previews the actual footprint before committing a mark.
    // A light outer ring keeps the eraser visible on dark or photographic paper.
    const ERASER_RADIUS: f32 = 9.0;
    if on_page
        && !multi
        && let Some(p) = pos
    {
        let painter = ui.painter().with_clip_rect(page_rect);
        if erase {
            painter.circle_stroke(
                p,
                ERASER_RADIUS + 1.0,
                Stroke::new(1.5, Color32::from_white_alpha(190)),
            );
            painter.circle_stroke(
                p,
                ERASER_RADIUS,
                Stroke::new(1.0, Color32::from_black_alpha(165)),
            );
        } else if !down && !released {
            let (brush, width) = state.brush();
            let radius = (width * page_ref_width(rotation, page_rect) * 0.5).max(1.0);
            let color = hex_to_color32(brush.color);
            painter.circle_filled(p, radius, color.gamma_multiply(0.45));
            painter.circle_stroke(p, radius, Stroke::new(0.8, color));
        }
    }

    if erase {
        if on_page
            && !multi
            && (pressed || down)
            && let Some(p) = pos
        {
            let hit = strokes_near(strokes, index, page, p, ERASER_RADIUS, rotation, page_rect);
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
    index: &InkPageIndex,
    page: u32,
    p: Pos2,
    radius: f32,
    rotation: PageRotation,
    page_rect: Rect,
) -> Vec<String> {
    let Some(bucket) = index.page_bucket(page) else {
        return Vec::new();
    };
    let ref_w = page_ref_width(rotation, page_rect);
    let mut hits: Vec<(usize, String)> = Vec::new();
    for entry in bucket.highlighters.iter().chain(bucket.pens.iter()) {
        let Some(bounds_norm) = entry.bounds_norm else {
            continue;
        };
        let Some(s) = strokes.get(entry.index) else {
            continue;
        };
        if s.points.is_empty() {
            continue;
        }
        let half = s.width * ref_w * 0.5;
        let r = radius + half;
        let screen_bounds = norm_bounds_to_screen_rect(bounds_norm, rotation, page_rect);
        if !screen_bounds.expand(r + 1e-4).contains(p) {
            continue;
        }
        let r_sq = r * r;
        let near = if s.points.len() == 1 {
            let a = to_screen([s.points[0][0], s.points[0][1]], rotation, page_rect);
            a.distance_sq(p) <= r_sq
        } else {
            let mut prev = to_screen([s.points[0][0], s.points[0][1]], rotation, page_rect);
            let mut found = false;
            for q in &s.points[1..] {
                let cur = to_screen([q[0], q[1]], rotation, page_rect);
                if dist_sq_to_segment(p, prev, cur) <= r_sq {
                    found = true;
                    break;
                }
                prev = cur;
            }
            found
        };
        if near {
            hits.push((entry.index, s.id.clone()));
        }
    }
    if hits.len() > 1 {
        hits.sort_unstable_by_key(|(idx, _)| *idx);
    }
    hits.into_iter().map(|(_, id)| id).collect()
}

fn dist_sq_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    let t = if len_sq > 0.0 {
        ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance_sq(a + ab * t)
}

// ------------------------------------------------------------------ toolbar

/// The floating ink toolbar: brushes, eraser, size, undo/redo, clear page (with divider gap), close.
pub fn toolbar(
    ui: &mut egui::Ui,
    state: &mut InkState,
    palette: &YejianPalette,
    can_undo: bool,
    can_redo: bool,
    page_stroke_count: usize,
) -> Vec<InkEvent> {
    let mut out = Vec::new();
    let compact = ui.ctx().content_rect().width() < 596.0;
    let brushes = |ui: &mut egui::Ui, state: &mut InkState| {
        ui.spacing_mut().item_spacing.x = 4.0;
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
        glass_ui::vdivider(ui, palette, 20.0);
        if glass_ui::icon_button(
            ui,
            IconKind::Eraser,
            tr("划过笔迹即可擦除", "Drag across a stroke to erase it"),
            state.mode == InkMode::Erase,
            palette,
            32.0,
        )
        .clicked()
        {
            state.mode = if state.mode == InkMode::Erase {
                InkMode::Draw
            } else {
                InkMode::Erase
            };
        }
    };
    let mut tools = |ui: &mut egui::Ui, state: &mut InkState| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let sizes = [tr("细", "S"), tr("中", "M"), tr("粗", "L")].map(glass_ui::Seg::text);
        if let Some(i) = glass_ui::segmented(
            ui,
            "yejian_ink_size",
            &sizes,
            state.size.min(2),
            palette,
            30.0,
            false,
        ) {
            state.size = i;
            state.mode = InkMode::Draw;
        }
        glass_ui::vdivider(ui, palette, 18.0);

        // Grouped Undo and Redo buttons (scoped to the active page).
        let undo_tip = crate::trf!(
            "撤销本页操作 ({})",
            "Undo on this page ({})",
            crate::i18n::shortcut("Z")
        );
        if ui
            .add_enabled_ui(can_undo, |ui| {
                glass_ui::icon_button(ui, IconKind::Undo, &undo_tip, false, palette, 30.0)
            })
            .inner
            .clicked()
        {
            out.push(InkEvent::Undo);
        }
        let redo_tip = crate::trf!(
            "重做本页操作 ({})",
            "Redo on this page ({})",
            crate::i18n::shift_shortcut("Z")
        );
        if ui
            .add_enabled_ui(can_redo, |ui| {
                glass_ui::icon_button(ui, IconKind::Redo, &redo_tip, false, palette, 30.0)
            })
            .inner
            .clicked()
        {
            out.push(InkEvent::Redo);
        }

        // Wider divider gap separating Undo/Redo from destructive Clear Page.
        ui.add_space(6.0);
        glass_ui::vdivider(ui, palette, 18.0);
        ui.add_space(6.0);

        if ui
            .add_enabled_ui(page_stroke_count > 0, |ui| {
                glass_ui::danger_icon_button(
                    ui,
                    IconKind::Trash,
                    tr("清除本页手写…", "Clear handwriting on this page…"),
                    palette,
                    30.0,
                )
            })
            .inner
            .clicked()
        {
            out.push(InkEvent::RequestClearPage);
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
    };
    if compact {
        ui.horizontal(|ui| brushes(ui, state));
        ui.horizontal(|ui| tools(ui, state));
    } else {
        ui.horizontal(|ui| {
            brushes(ui, state);
            ui.add_space(4.0);
            tools(ui, state);
        });
    }
    out
}

/// Centered frosted confirmation dialog shown before clearing handwriting on a page.
/// Returns `Some(page)` if the user confirms clearing, `None` otherwise.
pub fn show_clear_page_dialog(
    ctx: &egui::Context,
    state: &mut InkState,
    palette: &YejianPalette,
) -> Option<u32> {
    let (page, count) = state.confirm_clear_page?;
    let screen = ctx.content_rect();

    let mut confirmed = false;
    let mut cancelled = false;
    let modal_resp = egui::Modal::new(egui::Id::unique("yejian_clear_page_dialog"))
        .frame(egui::Frame::NONE)
        .backdrop_color(glass_ui::scrim(palette))
        .show(ctx, |ui| {
            crate::style::floating_glass(ui, palette, 18.0, egui::Margin::same(20), |ui| {
                ui.set_width((screen.width() - 48.0).clamp(260.0, 352.0));
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let (badge, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(36.0), Sense::hover());
                    ui.painter().rect_filled(
                        badge,
                        CornerRadius::same(10),
                        palette.danger.gamma_multiply(0.16),
                    );
                    ui.painter().rect_stroke(
                        badge,
                        CornerRadius::same(10),
                        Stroke::new(1.0, palette.danger.gamma_multiply(0.35)),
                        egui::StrokeKind::Inside,
                    );
                    crate::icons::paint_icon(
                        ui.painter(),
                        Rect::from_center_size(badge.center(), egui::Vec2::splat(18.0)),
                        IconKind::Eraser,
                        palette.danger,
                    );

                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(crate::trf!(
                                "清除第 {} 页的手写笔记？",
                                "Clear handwriting on page {}?",
                                page
                            ))
                            .size(15.0)
                            .strong()
                            .color(palette.text_primary),
                        );
                        ui.add_space(4.0);
                        let body = if count == 1 {
                            crate::trf!(
                                "将移除本页的 1 条手写笔迹。你仍可通过撤销恢复它。",
                                "1 handwritten stroke will be removed. You can restore it with Undo."
                            )
                        } else {
                            crate::trf!(
                                "将移除本页的 {} 条手写笔迹。你仍可通过撤销恢复它们。",
                                "{} handwritten strokes will be removed. You can restore them with Undo.",
                                count
                            )
                        };
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(body)
                                    .size(12.5)
                                    .color(palette.text_secondary),
                            )
                            .wrap(),
                        );
                    });
                });

                ui.add_space(16.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 32.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        if glass_ui::danger_button(
                            ui,
                            tr("清除本页", "Clear page"),
                            palette,
                        )
                        .clicked()
                        {
                            confirmed = true;
                        }
                        if glass_ui::button(ui, tr("取消", "Cancel"), false, palette).clicked() {
                            cancelled = true;
                        }
                    },
                );
            });
        });

    if confirmed {
        state.confirm_clear_page = None;
        Some(page)
    } else {
        if cancelled || modal_resp.should_close() {
            state.confirm_clear_page = None;
        }
        None
    }
}

fn brush_swatch(
    ui: &mut egui::Ui,
    b: &InkBrush,
    selected: bool,
    palette: &YejianPalette,
) -> Response {
    glass_ui::swatch_button(
        ui,
        vec2(31.0, 36.0),
        8.0,
        egui::Role::RadioButton,
        tr(b.name_zh, b.name_en),
        selected,
        palette,
        |ui, rect, resp| {
            let c = hex_to_color32(b.color);
            let painter = ui.painter();
            let lift = if selected {
                3.0
            } else if resp.hovered() {
                1.5
            } else {
                0.0
            };
            if selected || resp.hovered() {
                painter.rect_filled(
                    rect,
                    8,
                    if selected {
                        palette.accent.gamma_multiply(0.14)
                    } else {
                        palette.card_hover
                    },
                );
            }
            // Pens have a fine nib, highlighters a bevelled edge. The colored barrel
            // remains visible even when the swatch nearly matches the paper.
            let center = rect.center() - vec2(0.0, lift);
            let p = |x, y| center + vec2(x, y);
            let marker = b.tool == InkTool::Highlighter;
            let half = if marker { 7.0 } else { 5.2 };
            let edge = Stroke::new(0.8, palette.border_strong.gamma_multiply(0.6));
            let tip = if marker {
                vec![p(-4.8, -10.0), p(4.8, -13.0), p(4.8, -4.0), p(-4.8, -4.0)]
            } else {
                vec![p(0.0, -13.0), p(half, -4.0), p(-half, -4.0)]
            };
            painter.add(egui::Shape::convex_polygon(tip, c, edge));
            let barrel = Rect::from_min_max(p(-half, -4.0), p(half, 11.0));
            painter.rect_filled(barrel, CornerRadius::same(2), c);
            painter.rect_stroke(barrel, 2, edge, egui::StrokeKind::Inside);
            painter.line_segment(
                [p(-half + 2.0, -2.0), p(-half + 2.0, 9.0)],
                Stroke::new(1.3, Color32::from_white_alpha(90)),
            );
            painter.line_segment(
                [p(-half, -3.0), p(half, -3.0)],
                Stroke::new(1.6, Color32::from_white_alpha(150)),
            );
            if marker {
                crate::icons::paint_icon(
                    painter,
                    Rect::from_center_size(p(0.0, 4.0), vec2(10.0, 10.0)),
                    IconKind::Highlighter,
                    Color32::from_black_alpha(125),
                );
            }
            if selected {
                painter.rect_filled(
                    Rect::from_center_size(
                        rect.center_bottom() - vec2(0.0, 3.0),
                        vec2(14.0, 2.5),
                    ),
                    2,
                    palette.accent,
                );
            }
        },
    )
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
        let strokes = [a.clone(), b, c];
        let index = InkPageIndex::from_strokes(&strokes);
        let hit = strokes_near(
            &strokes,
            &index,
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

    #[test]
    fn clear_page_dialog_uses_modal_layer_and_closes_on_escape() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let palette = YejianPalette::for_polarity(false);
        let viewport = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let mut state = InkState {
            confirm_clear_page: Some((2, 3)),
            ..Default::default()
        };

        // Frame 1 performs egui::Area's initial sizing pass; frame 2 paints the centered modal.
        let mut sizing = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            },
            |ui| {
                assert_eq!(show_clear_page_dialog(ui.ctx(), &mut state, &palette), None);
            },
        );
        sizing.textures_delta.clear();

        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            },
            |ui| {
                assert_eq!(show_clear_page_dialog(ui.ctx(), &mut state, &palette), None);
            },
        );
        output.textures_delta.clear();
        assert!(
            ctx.memory(|m| m.top_modal_layer()).is_some(),
            "show_clear_page_dialog must register an egui::Modal layer to trap focus"
        );
        assert_eq!(state.confirm_clear_page, Some((2, 3)));

        let update = output
            .platform_output
            .accesskit_update
            .expect("AccessKit tree update expected");
        let button_labels: Vec<_> = update
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == egui::accesskit::Role::Button)
            .filter_map(|(_, n)| n.label())
            .collect();
        assert!(
            button_labels.contains(&tr("清除本页", "Clear page")),
            "modal should expose localized Clear page button, got {button_labels:?}"
        );
        assert!(
            button_labels.contains(&tr("取消", "Cancel")),
            "modal should expose localized Cancel button, got {button_labels:?}"
        );

        // Pressing Escape closes the modal cleanly.
        let esc_input = egui::RawInput {
            screen_rect: Some(viewport),
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut esc_out = ctx.run_ui(esc_input, |ui| {
            assert_eq!(show_clear_page_dialog(ui.ctx(), &mut state, &palette), None);
        });
        esc_out.textures_delta.clear();
        assert_eq!(
            state.confirm_clear_page, None,
            "Escape should dismiss clear-page modal"
        );
    }

    fn collect_shapes(draw: impl FnOnce(&egui::Painter)) -> Vec<egui::Shape> {
        let ctx = egui::Context::default();
        let mut draw = Some(draw);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter();
            if let Some(f) = draw.take() {
                f(painter);
            }
        });
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .filter(|cs| !matches!(cs.shape, egui::Shape::Noop))
            .map(|cs| cs.shape)
            .collect()
    }

    fn strokes_near_reference(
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
                pts.windows(2).any(|w| {
                    let ab = w[1] - w[0];
                    let t = if ab.length_sq() > 0.0 {
                        ((p - w[0]).dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    p.distance(w[0] + ab * t) <= r
                })
            };
            if near {
                out.push(s.id.clone());
            }
        }
        out
    }

    #[test]
    fn uniform_pressure_pen_stroke_batches_into_single_polyline_and_two_caps() {
        let page = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 1100.0));
        let pts: Vec<[f32; 3]> = (0..100)
            .map(|i| [0.1 + 0.007 * i as f32, 0.2 + 0.003 * i as f32, 0.5])
            .collect();
        let shapes = collect_shapes(|painter| {
            paint_points(
                painter,
                InkTool::Pen,
                Color32::from_rgb(31, 35, 40),
                0.0026,
                &pts,
                PageRotation::Deg0,
                page,
            );
        });
        assert_eq!(
            shapes.len(),
            3,
            "uniform-pressure pen stroke should emit 1 polyline + 2 caps, not 2N-1 shapes"
        );
        let paths = shapes
            .iter()
            .filter(|s| matches!(s, egui::Shape::Path(_)))
            .count();
        let circles = shapes
            .iter()
            .filter(|s| matches!(s, egui::Shape::Circle(_)))
            .count();
        assert_eq!(paths, 1);
        assert_eq!(circles, 2);
    }

    #[test]
    fn variable_pressure_pen_stroke_groups_quantized_runs_and_avoids_per_point_shapes() {
        let page = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 1100.0));
        // Smooth Apple Pencil ramp from 0.1 -> 1.0 across 100 points.
        let pts: Vec<[f32; 3]> = (0..100)
            .map(|i| {
                let t = i as f32 / 99.0;
                [
                    0.1 + 0.7 * t,
                    0.3 + 0.1 * (t * std::f32::consts::TAU).sin(),
                    0.1 + 0.9 * t,
                ]
            })
            .collect();
        let shapes = collect_shapes(|painter| {
            paint_points(
                painter,
                InkTool::Pen,
                Color32::from_rgb(200, 70, 58),
                0.0044,
                &pts,
                PageRotation::Deg0,
                page,
            );
        });
        let paths = shapes
            .iter()
            .filter(|s| matches!(s, egui::Shape::Path(_)))
            .count();
        let circles = shapes
            .iter()
            .filter(|s| matches!(s, egui::Shape::Circle(_)))
            .count();
        assert!(
            paths > 1,
            "variable-pressure stroke should emit multiple width runs to preserve taper"
        );
        assert!(
            shapes.len() < 40,
            "variable-pressure 100-point stroke should emit far fewer than 2N-1=199 shapes (got {})",
            shapes.len()
        );
        assert_eq!(
            circles,
            paths + 1,
            "expected start, end, and run-transition caps"
        );
    }

    #[test]
    fn single_point_and_empty_strokes_render_safely() {
        let page = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 800.0));
        let empty = collect_shapes(|painter| {
            paint_points(
                painter,
                InkTool::Pen,
                Color32::BLACK,
                0.003,
                &[],
                PageRotation::Deg0,
                page,
            );
            paint_points(
                painter,
                InkTool::Highlighter,
                Color32::YELLOW,
                0.016,
                &[],
                PageRotation::Deg0,
                page,
            );
        });
        assert!(empty.is_empty());

        let single_pen = collect_shapes(|painter| {
            paint_points(
                painter,
                InkTool::Pen,
                Color32::BLACK,
                0.003,
                &[[0.5, 0.5, 0.5]],
                PageRotation::Deg0,
                page,
            );
        });
        assert_eq!(single_pen.len(), 1);
        assert!(matches!(single_pen[0], egui::Shape::Circle(_)));

        let single_hl = collect_shapes(|painter| {
            paint_points(
                painter,
                InkTool::Highlighter,
                Color32::from_rgb(245, 213, 71),
                0.016,
                &[[0.5, 0.5, 0.5]],
                PageRotation::Deg0,
                page,
            );
        });
        assert_eq!(single_hl.len(), 1);
        assert!(matches!(single_hl[0], egui::Shape::Circle(_)));
    }

    #[test]
    fn page_indexed_painting_draws_highlighters_before_pens_and_skips_other_pages() {
        let page = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 800.0));
        // Deliberately insert Pen before Highlighter on page 1, plus a stroke on page 2.
        let pen = InkStroke::new(
            1,
            InkTool::Pen,
            "#1F2328",
            0.0026,
            vec![[0.1, 0.2, 0.5], [0.4, 0.2, 0.5]],
        );
        let hl = InkStroke::new(
            1,
            InkTool::Highlighter,
            "#F5D547",
            0.016,
            vec![[0.1, 0.2, 0.5], [0.4, 0.2, 0.5]],
        );
        let other_page = InkStroke::new(
            2,
            InkTool::Pen,
            "#C8463A",
            0.0026,
            vec![[0.2, 0.3, 0.5], [0.8, 0.3, 0.5]],
        );
        let strokes = [pen, hl, other_page];
        let index = InkPageIndex::from_strokes(&strokes);

        let shapes = collect_shapes(|painter| {
            paint_page_strokes(painter, &strokes, &index, 1, PageRotation::Deg0, page);
        });

        // 1 highlighter polyline + 1 pen polyline + 2 pen caps = 4 shapes.
        assert_eq!(shapes.len(), 4);
        // First shape must be the semi-transparent highlighter polyline (alpha 92).
        match &shapes[0] {
            egui::Shape::Path(path) => {
                assert_eq!(
                    path.stroke.color,
                    egui::epaint::ColorMode::Solid(Color32::from_rgba_unmultiplied(
                        0xF5, 0xD5, 0x47, 92
                    ))
                );
            }
            other => panic!("expected highlighter path first, got {other:?}"),
        }
        // Remaining shapes must belong to the pen stroke (opaque #1F2328).
        let pen_color = Color32::from_rgb(0x1F, 0x23, 0x28);
        for shape in &shapes[1..] {
            match shape {
                egui::Shape::Path(path) => {
                    assert_eq!(path.stroke.color, egui::epaint::ColorMode::Solid(pen_color));
                }
                egui::Shape::Circle(circle) => assert_eq!(circle.fill, pen_color),
                other => panic!("unexpected pen shape: {other:?}"),
            }
        }
    }

    #[test]
    fn strokes_near_matches_reference_across_all_rotations() {
        let page_rect = Rect::from_min_size(pos2(40.0, 80.0), vec2(520.0, 740.0));
        let mut strokes = vec![
            InkStroke::new(
                1,
                InkTool::Pen,
                "#1F2328",
                0.003,
                vec![[0.1, 0.15, 0.5], [0.35, 0.25, 0.7], [0.6, 0.2, 0.4]],
            ),
            InkStroke::new(
                1,
                InkTool::Highlighter,
                "#F5D547",
                0.016,
                vec![[0.2, 0.7, 0.5], [0.8, 0.75, 0.5]],
            ),
            InkStroke::new(1, InkTool::Pen, "#C8463A", 0.004, vec![[0.85, 0.15, 0.5]]),
            InkStroke::new(1, InkTool::Pen, "#2F5DA8", 0.003, vec![]),
            InkStroke::new(
                2,
                InkTool::Pen,
                "#1F2328",
                0.003,
                vec![[0.1, 0.15, 0.5], [0.6, 0.2, 0.5]],
            ),
        ];
        // Overlapping highlighter + pen to verify ordering parity when multiple strokes hit.
        strokes.push(InkStroke::new(
            1,
            InkTool::Pen,
            "#2F5DA8",
            0.003,
            vec![[0.25, 0.71, 0.5], [0.75, 0.74, 0.5]],
        ));
        let index = InkPageIndex::from_strokes(&strokes);

        for rot in [
            PageRotation::Deg0,
            PageRotation::Deg90,
            PageRotation::Deg180,
            PageRotation::Deg270,
        ] {
            for gx in 0..=10 {
                for gy in 0..=10 {
                    let probe = pos2(
                        page_rect.left() + (gx as f32 / 10.0) * page_rect.width(),
                        page_rect.top() + (gy as f32 / 10.0) * page_rect.height(),
                    );
                    let expected = strokes_near_reference(&strokes, 1, probe, 9.0, rot, page_rect);
                    let actual = strokes_near(&strokes, &index, 1, probe, 9.0, rot, page_rect);
                    assert_eq!(
                        actual, expected,
                        "mismatch at rotation={rot:?}, probe={probe:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn page_index_invalidates_and_resyncs_on_mutations() {
        let mut strokes = vec![InkStroke::new(
            1,
            InkTool::Pen,
            "#1F2328",
            0.003,
            vec![[0.1, 0.1, 0.5], [0.2, 0.2, 0.5]],
        )];
        let mut index = InkPageIndex::default();
        index.ensure_synced(&strokes);
        assert_eq!(index.page_bucket(1).map(|b| b.pens.len()), Some(1));

        // Same-length replacement (e.g., undo/redo or color/page swap) requires invalidate().
        strokes[0] = InkStroke::new(
            2,
            InkTool::Highlighter,
            "#F5D547",
            0.016,
            vec![[0.3, 0.3, 0.5], [0.4, 0.4, 0.5]],
        );
        index.invalidate();
        index.ensure_synced(&strokes);
        assert!(index.page_bucket(1).is_none());
        assert_eq!(index.page_bucket(2).map(|b| b.highlighters.len()), Some(1));
    }

    #[test]
    fn benchmark_500_strokes_20_pages_shape_count_and_hit_test() {
        use std::time::Instant;

        let page_rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 1100.0));
        let mut strokes = Vec::with_capacity(500);
        let mut baseline_page1_shapes = 0usize;

        for i in 0..500usize {
            let page = (i % 20) as u32 + 1;
            let row = (i / 20) as f32;
            let y = 0.04 + (row / 26.0) * 0.9;
            let pts: Vec<[f32; 3]> = (0..40)
                .map(|j| {
                    [
                        0.05 + (j as f32 / 39.0) * 0.9,
                        y + (j % 2) as f32 * 0.002,
                        0.5,
                    ]
                })
                .collect();
            if page == 1 {
                // Baseline paint_points emitted 2N - 1 shapes per N-point pen stroke.
                baseline_page1_shapes += 2 * pts.len() - 1;
            }
            strokes.push(InkStroke::new(page, InkTool::Pen, "#1F2328", 0.0026, pts));
        }

        let index = InkPageIndex::from_strokes(&strokes);
        let shapes = collect_shapes(|painter| {
            paint_page_strokes(painter, &strokes, &index, 1, PageRotation::Deg0, page_rect);
        });

        // 25 strokes on page 1 * 3 shapes each = 75 vs 25 * 79 = 1975 baseline shapes (>26x reduction).
        assert_eq!(baseline_page1_shapes, 25 * (2 * 40 - 1));
        assert_eq!(
            shapes.len(),
            25 * 3,
            "regression: per-point pen shape emission returned (got {} vs baseline {})",
            shapes.len(),
            baseline_page1_shapes
        );

        let probes = [
            pos2(120.0, 80.0),
            pos2(400.0, 550.0),
            pos2(680.0, 990.0),
            pos2(10.0, 10.0),
        ];

        let t_ref = Instant::now();
        let mut ref_hits = 0usize;
        for _ in 0..50 {
            for &probe in &probes {
                ref_hits +=
                    strokes_near_reference(&strokes, 1, probe, 9.0, PageRotation::Deg0, page_rect)
                        .len();
            }
        }
        let ref_elapsed = t_ref.elapsed();

        let t_opt = Instant::now();
        let mut opt_hits = 0usize;
        for _ in 0..50 {
            for &probe in &probes {
                opt_hits += strokes_near(
                    &strokes,
                    &index,
                    1,
                    probe,
                    9.0,
                    PageRotation::Deg0,
                    page_rect,
                )
                .len();
            }
        }
        let opt_elapsed = t_opt.elapsed();

        assert_eq!(opt_hits, ref_hits);
        eprintln!(
            "ink benchmark (500 strokes / 20 pages): shapes {baseline_page1_shapes} -> {}, \
             200 hit-tests {ref_elapsed:?} -> {opt_elapsed:?}",
            shapes.len()
        );
    }
}
