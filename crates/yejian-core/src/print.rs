//! Shared print rendering, annotation compositing, page-layout math, and
//! print-ready PDF assembly for `yejian-desktop` and `yejian-web`.
//!
//! All rasterization respects the reader's active rotation, page-range selection,
//! color mode, and optional highlights / handwritten ink. For unmodified original
//! PDF pages without annotations or rotation, [`build_print_pdf`] preserves the
//! original vector PDF streams via `lopdf`; otherwise it emits lossless pages at
//! exact rotated point dimensions via `krilla`.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use image::RgbaImage;
use krilla::geom::{Rect, Size};
use krilla::image::Image as KrillaImage;
use krilla::metadata::Metadata;
use krilla::page::PageSettings;
use serde::{Deserialize, Serialize};

use crate::backend::{NormRect, PageRotation, PageSizePt, RenderPageRequest, YejianDocument};
use crate::error::{Result, YejianError};
use crate::security::normalize_hex_color;
use crate::storage::{DocumentAnnotations, HighlightEntry, InkStroke, InkTool};
use crate::theme::ThemeRenderOptions;
use crate::toolkit::parse_page_ranges;

/// Maximum rendered pixel edge for desktop printing (sharp up to ~300–400 DPI on A4/Letter).
pub const DESKTOP_MAX_PRINT_DIM: u32 = 4800;

/// Maximum rendered pixel edge for browser/WASM printing (keeps peak WASM memory bounded).
pub const WEB_MAX_PRINT_DIM: u32 = 2400;

/// Default maximum rendered pixel edge for live modal preview thumbnails.
pub const PREVIEW_MAX_PRINT_DIM: u32 = 960;

/// Sentinel message embedded when a print job is cancelled cooperatively.
pub const PRINT_CANCELLED_MARKER: &str = "Print cancelled";

/// Return `true` if `err` represents cooperative cancellation of a print job.
pub fn is_print_cancelled(err: &YejianError) -> bool {
    matches!(err, YejianError::Toolkit(msg) if msg.contains(PRINT_CANCELLED_MARKER))
}

fn cancelled_error() -> YejianError {
    YejianError::Toolkit(format!("{PRINT_CANCELLED_MARKER} / 打印已取消"))
}

/// Which pages to send to the printer or export as a print-ready PDF.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrintPageRange {
    /// Every page in document order (`1..=total_pages`).
    All,
    /// Only the active 1-based page.
    Current(u32),
    /// User-supplied page range expression (e.g. `"1-3, 5, 8-10"`).
    Custom(String),
}

/// Color rendering mode applied to printed pages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PrintColorMode {
    /// Clean original PDF colors on white paper (default; saves ink).
    #[default]
    Original,
    /// Exact Rec.601 integer grayscale on white paper.
    Grayscale,
    /// Current reader paper/ink theme (including image preservation settings).
    CurrentTheme,
}

/// Page scaling policy when placing a PDF page onto physical paper.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PrintScaleMode {
    /// Scale proportionally to fill the printable area without clipping.
    #[default]
    FitToPage,
    /// Preserve exact PDF physical dimensions (1 pt = 1/72 inch), centered.
    ActualSize,
}

/// User-selected options for a print job or print-ready PDF export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintOptions {
    pub page_range: PrintPageRange,
    pub color_mode: PrintColorMode,
    pub scale_mode: PrintScaleMode,
    pub auto_orientation: bool,
    pub include_annotations: bool,
    pub rotation: PageRotation,
}

impl Default for PrintOptions {
    fn default() -> Self {
        Self {
            page_range: PrintPageRange::All,
            color_mode: PrintColorMode::Original,
            scale_mode: PrintScaleMode::FitToPage,
            auto_orientation: true,
            include_annotations: true,
            rotation: PageRotation::Deg0,
        }
    }
}

/// A single rasterized page prepared for printing or PDF assembly.
#[derive(Debug, Clone)]
pub struct RenderedPrintPage {
    /// 1-based document page number.
    pub page: u32,
    /// Rotated page dimensions in PDF points (1 pt = 1/72 inch).
    pub page_size_pt: PageSizePt,
    /// Unpremultiplied RGBA8 bitmap with optional theme and annotations composited.
    pub image: RgbaImage,
}

/// Placement of a page onto a physical print sheet (in printer device units).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrintDestRect {
    pub dst_x: f32,
    pub dst_y: f32,
    pub dst_w: f32,
    pub dst_h: f32,
    /// When `true`, the caller should rotate the source bitmap 90° clockwise before blitting.
    pub rotated_90: bool,
}

/// Resolve a [`PrintPageRange`] into an ordered list of 1-based page numbers.
pub fn resolve_print_pages(range: &PrintPageRange, total_pages: u32) -> Result<Vec<u32>> {
    if total_pages == 0 {
        return Err(YejianError::InvalidPageRange {
            spec: String::new(),
            reason: "Document has 0 pages".to_string(),
        });
    }
    match range {
        PrintPageRange::All => Ok((1..=total_pages).collect()),
        PrintPageRange::Current(page) => {
            if *page == 0 || *page > total_pages {
                return Err(YejianError::PageOutOfRange {
                    page: *page,
                    total_pages,
                });
            }
            Ok(vec![*page])
        }
        PrintPageRange::Custom(spec) => parse_page_ranges(spec, total_pages),
    }
}

/// Compute the placement rectangle of a PDF page on a printable paper area.
///
/// - `page_w_pt` / `page_h_pt`: rotated PDF page size in points (1 pt = 1/72 inch).
/// - `area_w` / `area_h`: printable area dimensions in device pixels.
/// - `dpi_x` / `dpi_y`: printer device resolution in pixels per inch.
#[allow(clippy::too_many_arguments)]
pub fn compute_print_dest_rect(
    page_w_pt: f32,
    page_h_pt: f32,
    area_w: f32,
    area_h: f32,
    dpi_x: f32,
    dpi_y: f32,
    scale_mode: PrintScaleMode,
    auto_orientation: bool,
) -> PrintDestRect {
    let pw = page_w_pt.max(1.0);
    let ph = page_h_pt.max(1.0);
    let aw = area_w.max(1.0);
    let ah = area_h.max(1.0);
    let dx = dpi_x.max(1.0);
    let dy = dpi_y.max(1.0);

    // Physical size of the page on this printer in device pixels.
    let phys_w = (pw / 72.0) * dx;
    let phys_h = (ph / 72.0) * dy;

    let page_landscape = pw > ph;
    let area_landscape = aw > ah;
    let rotated_90 =
        scale_mode == PrintScaleMode::FitToPage && auto_orientation && (page_landscape != area_landscape);

    let (eff_w, eff_h) = if rotated_90 {
        // When rotated 90° clockwise, the page's height maps to horizontal paper axis.
        ((ph / 72.0) * dx, (pw / 72.0) * dy)
    } else {
        (phys_w, phys_h)
    };

    let (dst_w, dst_h) = match scale_mode {
        PrintScaleMode::FitToPage => {
            let k = (aw / eff_w).min(ah / eff_h);
            (eff_w * k, eff_h * k)
        }
        PrintScaleMode::ActualSize => (eff_w, eff_h),
    };

    let dst_x = (aw - dst_w) * 0.5;
    let dst_y = (ah - dst_h) * 0.5;

    PrintDestRect {
        dst_x,
        dst_y,
        dst_w,
        dst_h,
        rotated_90,
    }
}

/// Render a single page ready for printing, including optional color conversion,
/// rotation, text highlights, and handwritten ink strokes.
#[allow(clippy::too_many_arguments)]
pub fn render_print_page(
    doc: &YejianDocument,
    page: u32,
    dpi: u32,
    max_dim: u32,
    color_mode: PrintColorMode,
    theme: Option<&ThemeRenderOptions>,
    annotations: Option<&DocumentAnnotations>,
    include_annotations: bool,
    rotation: PageRotation,
) -> Result<RenderedPrintPage> {
    let base_size = doc.page_size_pt(page)?;
    let page_size_pt = base_size.rotated(rotation);
    let clamped_dpi = dpi.clamp(36, 600) as f32;
    let scale = clamped_dpi / 72.0;
    let capped_max = max_dim.max(64);

    let req = RenderPageRequest::at_scale(page, scale)
        .with_rotation(rotation)
        .with_max_dimension(capped_max);

    let mut image = match color_mode {
        PrintColorMode::Original => doc.render_page(&req)?.image,
        PrintColorMode::Grayscale => {
            let mut img = doc.render_page(&req)?.image;
            apply_grayscale_inplace(&mut img);
            img
        }
        PrintColorMode::CurrentTheme => {
            if let Some(opts) = theme {
                doc.render_page_themed(&req, opts)?.image
            } else {
                doc.render_page(&req)?.image
            }
        }
    };

    // Determine whether highlights should use multiply (light paper) or alpha-over (dark paper).
    let dark_paper = match color_mode {
        PrintColorMode::CurrentTheme => theme.is_some_and(|t| t.paper_ink.paper.rgb.luma_rec601() < 0.5),
        PrintColorMode::Original | PrintColorMode::Grayscale => false,
    };

    if include_annotations && let Some(ann) = annotations {
        composite_annotations(
            &mut image,
            page,
            rotation,
            dark_paper,
            color_mode == PrintColorMode::Grayscale,
            &ann.highlights,
            &ann.ink,
        );
    }

    Ok(RenderedPrintPage {
        page,
        page_size_pt,
        image,
    })
}

/// Convert an RGBA8 image to Rec.601 grayscale in-place using exact integer rounding.
pub fn apply_grayscale_inplace(img: &mut RgbaImage) {
    for px in img.pixels_mut() {
        let luma = ((77 * u32::from(px[0]) + 150 * u32::from(px[1]) + 29 * u32::from(px[2]) + 128)
            >> 8) as u8;
        px[0] = luma;
        px[1] = luma;
        px[2] = luma;
    }
}

fn to_gray(rgb: [u8; 3]) -> [u8; 3] {
    let luma = ((77 * u32::from(rgb[0]) + 150 * u32::from(rgb[1]) + 29 * u32::from(rgb[2]) + 128)
        >> 8) as u8;
    [luma, luma, luma]
}

fn parse_rgb(hex: &str, grayscale: bool) -> [u8; 3] {
    let rgb = normalize_hex_color(hex)
        .map(|c| c.rgb.as_array())
        .unwrap_or([0x1F, 0x23, 0x28]);
    if grayscale { to_gray(rgb) } else { rgb }
}

/// Transform a normalized unrotated point `(x, y)` in `0..=1` into rotated pixel coordinates.
fn norm_to_px(x: f32, y: f32, rotation: PageRotation, w: f32, h: f32) -> (f32, f32) {
    let (rx, ry) = match rotation {
        PageRotation::Deg0 => (x, y),
        PageRotation::Deg90 => (1.0 - y, x),
        PageRotation::Deg180 => (1.0 - x, 1.0 - y),
        PageRotation::Deg270 => (y, 1.0 - x),
    };
    (rx * w, ry * h)
}

/// Nominal reference width in pixels used for ink stroke scaling (matches `ink.rs`).
fn ref_page_width_px(rotation: PageRotation, w: f32, h: f32) -> f32 {
    if rotation.swaps_axes() { h } else { w }
}

/// Blend a highlight rectangle onto `img`.
/// - Light paper: multiply blend keeps dark text crisp under yellow/green/blue markers.
/// - Dark paper: translucent alpha-over preserves legibility on dark surfaces.
fn composite_highlight_rect(img: &mut RgbaImage, rect: NormRect, rgb: [u8; 3], dark_paper: bool) {
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return;
    }
    let x0 = (rect.x * w as f32).floor().clamp(0.0, w as f32) as u32;
    let y0 = (rect.y * h as f32).floor().clamp(0.0, h as f32) as u32;
    let x1 = ((rect.x + rect.width) * w as f32).ceil().clamp(0.0, w as f32) as u32;
    let y1 = ((rect.y + rect.height) * h as f32).ceil().clamp(0.0, h as f32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let strength = if dark_paper { 0.34_f32 } else { 0.44_f32 };
    let inv = 1.0 - strength;
    let sr = f32::from(rgb[0]);
    let sg = f32::from(rgb[1]);
    let sb = f32::from(rgb[2]);

    for y in y0..y1 {
        for x in x0..x1 {
            let px = img.get_pixel_mut(x, y);
            if dark_paper {
                px[0] = (f32::from(px[0]) * inv + sr * strength).round().clamp(0.0, 255.0) as u8;
                px[1] = (f32::from(px[1]) * inv + sg * strength).round().clamp(0.0, 255.0) as u8;
                px[2] = (f32::from(px[2]) * inv + sb * strength).round().clamp(0.0, 255.0) as u8;
            } else {
                // Multiply tint blended with strength so highlights stay luminous over white paper.
                let mr = f32::from(px[0]) * (sr / 255.0);
                let mg = f32::from(px[1]) * (sg / 255.0);
                let mb = f32::from(px[2]) * (sb / 255.0);
                px[0] = (f32::from(px[0]) * inv + mr * strength).round().clamp(0.0, 255.0) as u8;
                px[1] = (f32::from(px[1]) * inv + mg * strength).round().clamp(0.0, 255.0) as u8;
                px[2] = (f32::from(px[2]) * inv + mb * strength).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Closest point distance and linear interpolation parameter `t` from `(px, py)` to segment `a -> b`.
#[inline]
fn segment_dist_and_t(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> (f32, f32) {
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    let t = if len_sq <= f32::EPSILON {
        0.0
    } else {
        (((px - ax) * dx + (py - ay) * dy) / len_sq).clamp(0.0, 1.0)
    };
    let cx = ax + t * dx;
    let cy = ay + t * dy;
    let dist = ((px - cx) * (px - cx) + (py - cy) * (py - cy)).sqrt();
    (dist, t)
}

#[inline]
fn blend_pixel_over(img: &mut RgbaImage, x: u32, y: u32, rgb: [u8; 3], alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    let px = img.get_pixel_mut(x, y);
    px[0] = (f32::from(px[0]) * inv + f32::from(rgb[0]) * a)
        .round()
        .clamp(0.0, 255.0) as u8;
    px[1] = (f32::from(px[1]) * inv + f32::from(rgb[1]) * a)
        .round()
        .clamp(0.0, 255.0) as u8;
    px[2] = (f32::from(px[2]) * inv + f32::from(rgb[2]) * a)
        .round()
        .clamp(0.0, 255.0) as u8;
}

/// Rasterize one anti-aliased ink stroke onto `img`.
///
/// Mirrors `yejian-desktop/src/ink.rs`:
/// - Pen width follows pressure: `base * (0.45 + 1.1 * p.clamp(0.0, 1.0))`
/// - Highlighter strokes render with translucent alpha `92/255` and round caps.
/// - Per-stroke coverage buffer avoids double-darkening translucent highlighter overlaps.
fn composite_ink_stroke(
    img: &mut RgbaImage,
    stroke: &InkStroke,
    rotation: PageRotation,
    grayscale: bool,
) {
    if stroke.points.is_empty() {
        return;
    }
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return;
    }
    let wf = w as f32;
    let hf = h as f32;
    let base = (stroke.width * ref_page_width_px(rotation, wf, hf)).max(0.6);
    let rgb = parse_rgb(&stroke.color, grayscale);
    let max_alpha = match stroke.tool {
        InkTool::Pen => 1.0_f32,
        InkTool::Highlighter => 92.0 / 255.0,
    };

    let pts: Vec<(f32, f32, f32)> = stroke
        .points
        .iter()
        .map(|&[x, y, p]| {
            let (sx, sy) = norm_to_px(x, y, rotation, wf, hf);
            let r = match stroke.tool {
                InkTool::Highlighter => base * 0.5,
                InkTool::Pen => base * (0.45 + 1.1 * p.clamp(0.0, 1.0)) * 0.5,
            };
            (sx, sy, r.max(0.35))
        })
        .collect();

    if stroke.tool == InkTool::Highlighter {
        // Track per-stroke coverage across the stroke's bounding box so overlapping
        // round-capped segments never double-blend inside a single highlighter stroke.
        let (mut min_x, mut min_y, mut max_x, mut max_y) =
            (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        for &(x, y, r) in &pts {
            min_x = min_x.min(x - r - 1.0);
            min_y = min_y.min(y - r - 1.0);
            max_x = max_x.max(x + r + 1.0);
            max_y = max_y.max(y + r + 1.0);
        }
        let bx0 = min_x.floor().clamp(0.0, wf) as u32;
        let by0 = min_y.floor().clamp(0.0, hf) as u32;
        let bx1 = max_x.ceil().clamp(0.0, wf) as u32;
        let by1 = max_y.ceil().clamp(0.0, hf) as u32;
        if bx1 <= bx0 || by1 <= by0 {
            return;
        }
        let bw = (bx1 - bx0) as usize;
        let bh = (by1 - by0) as usize;
        let mut cov = vec![0.0_f32; bw * bh];

        if pts.len() == 1 {
            let (ax, ay, r) = pts[0];
            for y in by0..by1 {
                for x in bx0..bx1 {
                    let dx = (x as f32 + 0.5) - ax;
                    let dy = (y as f32 + 0.5) - ay;
                    let d = (dx * dx + dy * dy).sqrt();
                    let c = (r + 0.5 - d).clamp(0.0, 1.0);
                    let idx = (y - by0) as usize * bw + (x - bx0) as usize;
                    cov[idx] = cov[idx].max(c);
                }
            }
        } else {
            for seg in pts.windows(2) {
                let (ax, ay, ar) = seg[0];
                let (bx, by, _) = seg[1];
                let sx0 = (ax.min(bx) - ar - 1.0).floor().clamp(bx0 as f32, bx1 as f32) as u32;
                let sy0 = (ay.min(by) - ar - 1.0).floor().clamp(by0 as f32, by1 as f32) as u32;
                let sx1 = (ax.max(bx) + ar + 1.0).ceil().clamp(bx0 as f32, bx1 as f32) as u32;
                let sy1 = (ay.max(by) + ar + 1.0).ceil().clamp(by0 as f32, by1 as f32) as u32;
                for y in sy0..sy1 {
                    for x in sx0..sx1 {
                        let (d, _) = segment_dist_and_t(x as f32 + 0.5, y as f32 + 0.5, ax, ay, bx, by);
                        let c = (ar + 0.5 - d).clamp(0.0, 1.0);
                        if c > 0.0 {
                            let idx = (y - by0) as usize * bw + (x - bx0) as usize;
                            cov[idx] = cov[idx].max(c);
                        }
                    }
                }
            }
        }

        for dy in 0..bh {
            for dx in 0..bw {
                let c = cov[dy * bw + dx];
                if c > 0.0 {
                    blend_pixel_over(img, bx0 + dx as u32, by0 + dy as u32, rgb, c * max_alpha);
                }
            }
        }
        return;
    }

    // Opaque tapered pen stroke.
    if pts.len() == 1 {
        let (ax, ay, r) = pts[0];
        let x0 = (ax - r - 1.0).floor().clamp(0.0, wf) as u32;
        let y0 = (ay - r - 1.0).floor().clamp(0.0, hf) as u32;
        let x1 = (ax + r + 1.0).ceil().clamp(0.0, wf) as u32;
        let y1 = (ay + r + 1.0).ceil().clamp(0.0, hf) as u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let dx = (x as f32 + 0.5) - ax;
                let dy = (y as f32 + 0.5) - ay;
                let d = (dx * dx + dy * dy).sqrt();
                let c = (r + 0.5 - d).clamp(0.0, 1.0);
                if c > 0.0 {
                    blend_pixel_over(img, x, y, rgb, c);
                }
            }
        }
        return;
    }

    for seg in pts.windows(2) {
        let (ax, ay, ar) = seg[0];
        let (bx, by, br) = seg[1];
        let max_r = ar.max(br);
        let x0 = (ax.min(bx) - max_r - 1.0).floor().clamp(0.0, wf) as u32;
        let y0 = (ay.min(by) - max_r - 1.0).floor().clamp(0.0, hf) as u32;
        let x1 = (ax.max(bx) + max_r + 1.0).ceil().clamp(0.0, wf) as u32;
        let y1 = (ay.max(by) + max_r + 1.0).ceil().clamp(0.0, hf) as u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let (d, t) = segment_dist_and_t(x as f32 + 0.5, y as f32 + 0.5, ax, ay, bx, by);
                let r = ar + (br - ar) * t;
                let c = (r + 0.5 - d).clamp(0.0, 1.0);
                if c > 0.0 {
                    blend_pixel_over(img, x, y, rgb, c);
                }
            }
        }
    }
}

/// Composite highlights and handwritten ink for `page` onto `img`.
///
/// Layer order matches the interactive reader:
/// 1. Text highlights (multiply on light paper, translucent alpha-over on dark paper)
/// 2. Handwritten highlighter strokes
/// 3. Handwritten pen strokes
pub fn composite_annotations(
    img: &mut RgbaImage,
    page: u32,
    rotation: PageRotation,
    dark_paper: bool,
    grayscale: bool,
    highlights: &[HighlightEntry],
    ink: &[InkStroke],
) {
    for hl in highlights {
        if hl.page != page {
            continue;
        }
        let rgb = parse_rgb(hl.color.hex(), grayscale);
        for rect in &hl.rects {
            composite_highlight_rect(img, rect.rotated(rotation), rgb, dark_paper);
        }
    }

    for stroke in ink {
        if stroke.page == page && stroke.tool == InkTool::Highlighter {
            composite_ink_stroke(img, stroke, rotation, grayscale);
        }
    }
    for stroke in ink {
        if stroke.page == page && stroke.tool == InkTool::Pen {
            composite_ink_stroke(img, stroke, rotation, grayscale);
        }
    }
}

/// Return `true` when `pages` have any highlight or ink annotation that must be composited.
pub fn pages_have_annotations(pages: &[u32], annotations: Option<&DocumentAnnotations>) -> bool {
    let Some(ann) = annotations else {
        return false;
    };
    if ann.highlights.is_empty() && ann.ink.is_empty() {
        return false;
    }
    pages.iter().any(|&p| {
        ann.highlights.iter().any(|h| h.page == p && !h.rects.is_empty())
            || ann.ink.iter().any(|s| s.page == p && !s.points.is_empty())
    })
}

/// Return `true` if `options` can use the fast lossless vector extraction path via `lopdf`.
pub fn can_use_vector_passthrough(
    pages: &[u32],
    options: &PrintOptions,
    annotations: Option<&DocumentAnnotations>,
) -> bool {
    options.color_mode == PrintColorMode::Original
        && options.rotation == PageRotation::Deg0
        && (!options.include_annotations || !pages_have_annotations(pages, annotations))
}

/// Assemble a print-ready PDF from already-rasterized pages using `krilla`.
pub fn build_print_pdf_from_pages(
    pages: &[RenderedPrintPage],
    title: Option<&str>,
) -> Result<Vec<u8>> {
    if pages.is_empty() {
        return Err(YejianError::Toolkit("No pages to print".to_string()));
    }
    let mut doc = krilla::Document::new();
    let mut meta = Metadata::new().creator("Yejian PDF".to_owned());
    if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
        meta = meta.title(t.to_owned());
    }
    doc.set_metadata(meta);

    for p in pages {
        let w = p.page_size_pt.width.max(1.0);
        let h = p.page_size_pt.height.max(1.0);
        let settings = PageSettings::from_wh(w, h)
            .ok_or_else(|| YejianError::Toolkit(format!("Invalid PDF page size {w} x {h} pt")))?;
        let mut page = doc.start_page_with(settings);
        let mut surface = page.surface();
        let krilla_img = KrillaImage::from_rgba8(
            p.image.clone().into_raw(),
            p.image.width(),
            p.image.height(),
        );
        if let Some(rect) = Rect::from_xywh(0.0, 0.0, w, h)
            && let Some(size) = Size::from_wh(rect.width(), rect.height())
        {
            surface.draw_image(krilla_img, size);
        }
        surface.finish();
        page.finish();
    }

    doc.finish()
        .map_err(|e| YejianError::Toolkit(format!("Failed to assemble print PDF: {e:?}")))
}

/// Build a print-ready PDF for `doc` with the requested [`PrintOptions`].
///
/// Uses lossless vector page extraction via `lopdf` whenever `options` keep the
/// original colors, unrotated orientation, and have no highlights or ink to burn
/// into the selected pages (and unencrypted source PDF bytes/path are available).
/// Otherwise renders each selected page via [`render_print_page`] and embeds it
/// losslessly at exact rotated `PageSizePt` dimensions using `krilla`.
#[allow(clippy::too_many_arguments)]
pub fn build_print_pdf(
    doc: &YejianDocument,
    source_pdf_bytes: Option<&[u8]>,
    source_pdf_path: Option<&Path>,
    options: &PrintOptions,
    dpi: u32,
    max_dim: u32,
    theme: Option<&ThemeRenderOptions>,
    annotations: Option<&DocumentAnnotations>,
    title: Option<&str>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<Vec<u8>> {
    if cancel.load(Ordering::Relaxed) {
        return Err(cancelled_error());
    }
    let pages = resolve_print_pages(&options.page_range, doc.page_count())?;
    let total = pages.len();
    on_progress(0, total);

    // Fast path: preserve original vector PDF streams when unmodified.
    if can_use_vector_passthrough(&pages, options, annotations) {
        let extracted = if let Some(bytes) = source_pdf_bytes {
            crate::toolkit::extract_pages_to_vec(bytes, &pages).ok()
        } else {
            #[cfg(not(target_arch = "wasm32"))]
            {
                source_pdf_path
                    .and_then(|p| std::fs::read(p).ok())
                    .and_then(|bytes| crate::toolkit::extract_pages_to_vec(&bytes, &pages).ok())
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = source_pdf_path;
                None
            }
        };
        if let Some(pdf_bytes) = extracted {
            on_progress(total, total);
            return Ok(pdf_bytes);
        }
    }

    let mut rendered = Vec::with_capacity(total);
    for (idx, &page) in pages.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled_error());
        }
        let rp = render_print_page(
            doc,
            page,
            dpi,
            max_dim,
            options.color_mode,
            theme,
            annotations,
            options.include_annotations,
            options.rotation,
        )?;
        rendered.push(rp);
        on_progress(idx + 1, total);
    }

    if cancel.load(Ordering::Relaxed) {
        return Err(cancelled_error());
    }
    build_print_pdf_from_pages(&rendered, title)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::PdfEngine;
    use crate::storage::{HighlightColor, HighlightEntry, InkStroke, InkTool};
    use image::Rgba;

    fn make_blank_pdf(pages: usize, w: f32, h: f32) -> Vec<u8> {
        let mut doc = krilla::Document::new();
        let settings = PageSettings::from_wh(w, h).unwrap();
        for _ in 0..pages {
            let mut page = doc.start_page_with(settings.clone());
            let surface = page.surface();
            surface.finish();
            page.finish();
        }
        doc.finish().unwrap()
    }

    #[test]
    fn resolve_print_pages_handles_all_current_and_custom() {
        assert_eq!(resolve_print_pages(&PrintPageRange::All, 5).unwrap(), vec![1, 2, 3, 4, 5]);
        assert_eq!(resolve_print_pages(&PrintPageRange::Current(3), 5).unwrap(), vec![3]);
        assert!(resolve_print_pages(&PrintPageRange::Current(0), 5).is_err());
        assert!(resolve_print_pages(&PrintPageRange::Current(6), 5).is_err());
        assert_eq!(
            resolve_print_pages(&PrintPageRange::Custom("1-2, 5, 4".into()), 5).unwrap(),
            vec![1, 2, 5, 4]
        );
        assert!(resolve_print_pages(&PrintPageRange::Custom("1-9".into()), 5).is_err());
        assert!(resolve_print_pages(&PrintPageRange::All, 0).is_err());
    }

    #[test]
    fn apply_grayscale_uses_exact_rec601_rounding() {
        let mut img = RgbaImage::from_pixel(2, 1, Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 0, Rgba([0, 255, 0, 255]));
        apply_grayscale_inplace(&mut img);
        // (77 * 255 + 128) >> 8 = 77
        assert_eq!(*img.get_pixel(0, 0), Rgba([77, 77, 77, 255]));
        // (150 * 255 + 128) >> 8 = 149
        assert_eq!(*img.get_pixel(1, 0), Rgba([149, 149, 149, 255]));
    }

    #[test]
    fn composite_annotations_draws_highlight_and_ink() {
        let mut img = RgbaImage::from_pixel(100, 100, Rgba([255, 255, 255, 255]));
        let hl = HighlightEntry {
            id: "h1".into(),
            doc_key: "doc".into(),
            page: 1,
            color: HighlightColor::Yellow,
            quote: "hello".into(),
            note: None,
            rects: vec![NormRect {
                x: 0.1,
                y: 0.1,
                width: 0.3,
                height: 0.1,
            }],
            created_at: String::new(),
            updated_at: String::new(),
        };
        let stroke = InkStroke::new(
            1,
            InkTool::Pen,
            "#C8463A",
            0.03,
            vec![[0.2, 0.6, 0.5], [0.8, 0.6, 0.5]],
        );
        let highlighter = InkStroke::new(
            1,
            InkTool::Highlighter,
            "#7FD8B4",
            0.08,
            vec![[0.2, 0.4, 0.5], [0.8, 0.4, 0.5]],
        );
        composite_annotations(
            &mut img,
            1,
            PageRotation::Deg0,
            false,
            false,
            &[hl],
            &[stroke, highlighter],
        );

        // Highlight region should be warm yellow (blue channel lowered)
        let hl_px = *img.get_pixel(25, 15);
        assert!(hl_px[0] > 230 && hl_px[1] > 220 && hl_px[2] < 200, "hl_px={hl_px:?}");
        // Highlighter stroke region should be tinted mint
        let mk_px = *img.get_pixel(50, 40);
        assert!(mk_px[1] > mk_px[0] && mk_px[2] < 255, "mk_px={mk_px:?}");
        // Pen stroke region should be opaque vermilion
        let pen_px = *img.get_pixel(50, 60);
        assert_eq!(pen_px, Rgba([0xC8, 0x46, 0x3A, 255]));
        // Untouched corner stays white
        assert_eq!(*img.get_pixel(95, 95), Rgba([255, 255, 255, 255]));
    }

    #[test]
    fn compute_print_dest_rect_handles_fit_actual_and_auto_rotate() {
        // Portrait A4 (595x842) onto landscape sheet (3000x2000 @ 300 dpi): auto-rotate kicks in.
        let r = compute_print_dest_rect(
            595.0,
            842.0,
            3000.0,
            2000.0,
            300.0,
            300.0,
            PrintScaleMode::FitToPage,
            true,
        );
        assert!(r.rotated_90);
        assert!((r.dst_h - 2000.0).abs() < 1.0);
        assert!(r.dst_w <= 3000.0 && r.dst_x > 0.0);

        // Same orientation without rotation
        let r_no_rot = compute_print_dest_rect(
            595.0,
            842.0,
            3000.0,
            2000.0,
            300.0,
            300.0,
            PrintScaleMode::FitToPage,
            false,
        );
        assert!(!r_no_rot.rotated_90);
        assert!((r_no_rot.dst_h - 2000.0).abs() < 1.0);

        // Actual size: 72 pt = 1 inch = 300 px at 300 DPI, centered on 600x600 area.
        let r_actual = compute_print_dest_rect(
            72.0,
            144.0,
            600.0,
            600.0,
            300.0,
            300.0,
            PrintScaleMode::ActualSize,
            true,
        );
        assert!(!r_actual.rotated_90);
        assert!((r_actual.dst_w - 300.0).abs() < 0.01);
        assert!((r_actual.dst_h - 600.0).abs() < 0.01);
        assert!((r_actual.dst_x - 150.0).abs() < 0.01);
        assert!((r_actual.dst_y - 0.0).abs() < 0.01);
    }

    #[test]
    fn build_print_pdf_round_trips_and_supports_cancellation() {
        let pdf_bytes = make_blank_pdf(3, 400.0, 600.0);
        let engine = PdfEngine::hayro_only();
        let doc = engine.open_bytes(pdf_bytes.clone(), "test.pdf", None).unwrap();

        let opts = PrintOptions {
            page_range: PrintPageRange::Custom("1,3".into()),
            color_mode: PrintColorMode::Original,
            rotation: PageRotation::Deg0,
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut progress = Vec::new();
        // Vector passthrough path
        let out_vec = build_print_pdf(
            &doc,
            Some(&pdf_bytes),
            None,
            &opts,
            144,
            1200,
            None,
            None,
            Some("Test Print"),
            &cancel,
            |cur, total| progress.push((cur, total)),
        )
        .unwrap();
        let reopened = engine.open_bytes(out_vec, "out.pdf", None).unwrap();
        assert_eq!(reopened.page_count(), 2);
        assert_eq!(progress.last().copied(), Some((2, 2)));

        // Rasterized krilla path (grayscale + 90° rotation)
        let opts_raster = PrintOptions {
            page_range: PrintPageRange::Current(2),
            color_mode: PrintColorMode::Grayscale,
            rotation: PageRotation::Deg90,
            ..Default::default()
        };
        let out_raster = build_print_pdf(
            &doc,
            Some(&pdf_bytes),
            None,
            &opts_raster,
            72,
            800,
            None,
            None,
            Some("Test Raster"),
            &cancel,
            |_, _| {},
        )
        .unwrap();
        let reopened_r = engine.open_bytes(out_raster, "out_r.pdf", None).unwrap();
        assert_eq!(reopened_r.page_count(), 1);
        let sz = reopened_r.page_size_pt(1).unwrap();
        assert!((sz.width - 600.0).abs() < 1.0);
        assert!((sz.height - 400.0).abs() < 1.0);

        // Cooperative cancellation
        let cancelled = AtomicBool::new(true);
        let err = build_print_pdf(
            &doc,
            None,
            None,
            &opts_raster,
            72,
            800,
            None,
            None,
            None,
            &cancelled,
            |_, _| {},
        )
        .unwrap_err();
        assert!(is_print_cancelled(&err), "unexpected error: {err:?}");
    }
}
