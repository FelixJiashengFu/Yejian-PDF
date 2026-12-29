//! Ultra-crisp perceptual theme & clarity engine:
//! - Linear-light 4096-entry LUT stem mapping (razor-sharp dark/light CJK & math strokes)
//! - Smart Image-Preserving mode using PDFium `Image` object bounding boxes with soft feathered masks
//! - Unified true HSL `night_color` filter
//! - Clarity controls: `contrast` (0.7–1.5), `gamma` (0.7–1.4), `sharpen` (0.0–1.0 unsharp mask)
//! - Real separable 3-pass Gaussian blur (0–16 px) + dim (0–60%)
//! - Procedural renderer for all 24 built-in backgrounds + custom local image backgrounds
//! - Scene composition, thumbnail grid layout, and lossless PNG / JPEG / WebP encoding

use std::io::Cursor;
use std::sync::OnceLock;

use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, GrayImage, ImageBuffer, ImageFormat, Rgba, RgbaImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::error::{Result, YejianError};
use crate::presets::{
    AtmosphereKind, BackgroundPreset, PaperInkMode, Polarity, ResolvedPaperInk, TextureKind,
};
use crate::security::{RgbColor, normalize_hex_color};

/// Pixel-space rectangle `[x0, y0, x1, y1)` in top-left image coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PixelRect {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl PixelRect {
    pub const fn new(x0: u32, y0: u32, x1: u32, y1: u32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    pub const fn width(self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }

    pub const fn height(self) -> u32 {
        self.y1.saturating_sub(self.y0)
    }
}

/// Parameters controlling page recoloring, smart image preservation, and clarity enhancement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeRenderOptions {
    pub paper_ink: ResolvedPaperInk,
    /// Preserve embedded photos and the hue and saturation of colored vector graphics.
    #[serde(default = "default_true")]
    pub preserve_images: bool,
    /// When `true` alongside `preserve_images`, near-white low-chroma plot margins inside image
    /// boxes softly harmonize into dark/tinted paper while colored curves/bars stay intact.
    #[serde(default)]
    pub smart_diagram_adaptive: bool,
    /// Tonal contrast multiplier in `0.7..=1.5` (default `1.0`).
    #[serde(default = "default_one")]
    pub contrast: f32,
    /// Gamma curve adjustment in `0.7..=1.4` (default `1.0`).
    #[serde(default = "default_one")]
    pub gamma: f32,
    /// Edge-preserving unsharp mask strength in `0.0..=1.0` (default `0.0`).
    #[serde(default)]
    pub sharpen: f32,
}

const fn default_true() -> bool {
    true
}

const fn default_one() -> f32 {
    1.0
}

impl ThemeRenderOptions {
    fn needs_tone(&self) -> bool {
        (self.contrast - 1.0).abs() > 1e-4 || (self.gamma - 1.0).abs() > 1e-4
    }

    pub(crate) fn needs_image_mask(&self) -> bool {
        self.preserve_images && self.paper_ink.mode != PaperInkMode::Original
    }

    /// Renderers already own an RGBA buffer. Reuse it when no pixels need changing.
    pub(crate) fn apply_owned(
        &self,
        image: RgbaImage,
        rects: &[PixelRect],
        coverage: Option<GrayImage>,
    ) -> RgbaImage {
        if self.paper_ink.mode == PaperInkMode::Original && !self.needs_tone() {
            // Original + sharpen only needs the source once, too.
            if self.sharpen > 1e-3 {
                return apply_unsharp_mask(&image, self.sharpen);
            }
            return image;
        }
        apply_theme_with_coverage(&image, self, rects, coverage)
    }

    pub fn new(paper_ink: ResolvedPaperInk) -> Self {
        Self {
            paper_ink,
            preserve_images: true,
            smart_diagram_adaptive: false,
            contrast: 1.0,
            gamma: 1.0,
            sharpen: 0.0,
        }
    }

    pub fn clamped(&self) -> Self {
        Self {
            paper_ink: self.paper_ink.clone(),
            preserve_images: self.preserve_images,
            smart_diagram_adaptive: self.smart_diagram_adaptive,
            contrast: self.contrast.clamp(0.7, 1.5),
            gamma: self.gamma.clamp(0.7, 1.4),
            sharpen: self.sharpen.clamp(0.0, 1.0),
        }
    }
}

/// Output image encoding format (lossless PNG is always the default).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageOutputFormat {
    #[default]
    Png,
    Jpeg,
    Webp,
}

impl ImageOutputFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Webp => "webp",
        }
    }

    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }

    pub fn parse(input: &str) -> Option<Self> {
        match input.trim().to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "webp" => Some(Self::Webp),
            _ => None,
        }
    }
}

/// Encoded image payload ready for file saving or MCP base64 responses.
#[derive(Debug, Clone)]
pub struct EncodedImage {
    pub bytes: Vec<u8>,
    pub format: ImageOutputFormat,
    pub mime_type: &'static str,
    pub width: u32,
    pub height: u32,
}

// ============================================================================
// Linear-Light 4096-Entry LUT (Zero powf in Hot Loop)
// ============================================================================

struct ColorLuts {
    s2l: [f32; 256],
    l2s: [u8; 4096],
}

fn srgb_to_lin_exact(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn lin_to_srgb_exact(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn color_luts() -> &'static ColorLuts {
    static LUTS: OnceLock<ColorLuts> = OnceLock::new();
    LUTS.get_or_init(|| {
        let mut s2l = [0.0f32; 256];
        for (i, slot) in s2l.iter_mut().enumerate() {
            *slot = srgb_to_lin_exact(i as f32 / 255.0);
        }
        let mut l2s = [0u8; 4096];
        for (i, slot) in l2s.iter_mut().enumerate() {
            *slot = (lin_to_srgb_exact(i as f32 / 4095.0) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
        ColorLuts { s2l, l2s }
    })
}

fn build_tone_lut(contrast: f32, gamma: f32) -> [u8; 256] {
    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let x = (i as f32 / 255.0).powf(gamma);
        let y = ((x - 0.5) * contrast + 0.5).clamp(0.0, 1.0);
        *slot = (y * 255.0).round() as u8;
    }
    lut
}

// ============================================================================
// HSL Helpers (Unified Night Color Filter)
// ============================================================================

#[inline]
pub fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rn = f32::from(r) / 255.0;
    let gn = f32::from(g) / 255.0;
    let bn = f32::from(b) / 255.0;
    let max = rn.max(gn).max(bn);
    let min = rn.min(gn).min(bn);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - rn).abs() < 1e-6 {
        (gn - bn) / d + if gn < bn { 6.0 } else { 0.0 }
    } else if (max - gn).abs() < 1e-6 {
        (bn - rn) / d + 2.0
    } else {
        (rn - gn) / d + 4.0
    };
    (h / 6.0, s, l)
}

#[inline]
fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 0.5 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

#[inline]
pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    if s < 1e-6 {
        let v = (l * 255.0).round().clamp(0.0, 255.0) as u8;
        return [v, v, v];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let r = (hue_to_rgb(p, q, h + 1.0 / 3.0) * 255.0)
        .round()
        .clamp(0.0, 255.0) as u8;
    let g = (hue_to_rgb(p, q, h) * 255.0).round().clamp(0.0, 255.0) as u8;
    let b = (hue_to_rgb(p, q, h - 1.0 / 3.0) * 255.0)
        .round()
        .clamp(0.0, 255.0) as u8;
    [r, g, b]
}

// ============================================================================
// Feathered Image Mask Builder
// ============================================================================

const PARALLEL_PIXEL_THRESHOLD: usize = 262_144;

/// Build a soft-feathered 1-byte/pixel image mask (`0..=255`) from PDFium image bounding boxes.
fn build_feathered_image_mask(w: u32, h: u32, image_rects: &[PixelRect]) -> Vec<u8> {
    let w_u = w as usize;
    let h_u = h as usize;
    let len = w_u * h_u;
    let mut mask = vec![0u8; len];
    if image_rects.is_empty() || w == 0 || h == 0 {
        return mask;
    }

    let mut min_x = w;
    let mut max_x = 0u32;
    let mut min_y = h;
    let mut max_y = 0u32;

    for r in image_rects {
        let x0 = r.x0.min(w);
        let x1 = r.x1.min(w);
        let y0 = r.y0.min(h);
        let y1 = r.y1.min(h);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        min_x = min_x.min(x0);
        max_x = max_x.max(x1);
        min_y = min_y.min(y0);
        max_y = max_y.max(y1);
        for y in y0..y1 {
            let row = (y as usize) * w_u;
            mask[row + x0 as usize..row + x1 as usize].fill(255);
        }
    }

    if max_x <= min_x || max_y <= min_y {
        return mask;
    }

    // Separable 2px feather pass (horizontal + vertical) restricted to the expanded union bbox
    let radius = 2i32;
    let denom = (2 * radius + 1) as u32;
    let w_i = w as i32;
    let h_i = h as i32;

    let min_y_u = min_y as usize;
    let max_y_u = max_y as usize;
    let bx0 = min_x.saturating_sub(radius as u32) as usize;
    let bx1 = (max_x + radius as u32).min(w) as usize;
    let by0 = min_y.saturating_sub(radius as u32) as usize;
    let by1 = (max_y + radius as u32).min(h) as usize;

    let box_w = bx1 - bx0;
    let box_h = by1 - by0;
    let src_h = max_y_u - min_y_u;
    let parallel = box_w * box_h >= PARALLEL_PIXEL_THRESHOLD;

    // Horizontal pass over rows `min_y..max_y` and columns `bx0..bx1`
    let mut tmp = vec![0u8; src_h * box_w];
    let horiz_row = |(local_y, tmp_row): (usize, &mut [u8])| {
        let row = (min_y_u + local_y) * w_u;
        let mut acc: u32 = 0;
        let bx0_i = bx0 as i32;
        for dx in -radius..=radius {
            let sx = (bx0_i + dx).clamp(0, w_i - 1) as usize;
            acc += u32::from(mask[row + sx]);
        }
        for (i, dst) in tmp_row.iter_mut().enumerate() {
            *dst = (acc / denom) as u8;
            let x = bx0_i + i as i32;
            let add_x = (x + radius + 1).clamp(0, w_i - 1) as usize;
            let rem_x = (x - radius).clamp(0, w_i - 1) as usize;
            acc = acc + u32::from(mask[row + add_x]) - u32::from(mask[row + rem_x]);
        }
    };

    if parallel {
        tmp.par_chunks_mut(box_w).enumerate().for_each(horiz_row);
    } else {
        tmp.chunks_mut(box_w).enumerate().for_each(horiz_row);
    }

    // Row-major vertical pass over rows `by0..by1` and columns `bx0..bx1`
    let feather_vertical_strip = |strip_buf: &mut [u8], y_start: usize| {
        let rows = strip_buf.len() / w_u;
        let mut acc = vec![0u32; box_w];
        for dy in -radius..=radius {
            let sy = (y_start as i32 + dy).clamp(0, h_i - 1) as usize;
            if sy >= min_y_u && sy < max_y_u {
                let src_row = &tmp[(sy - min_y_u) * box_w..(sy - min_y_u + 1) * box_w];
                for (a, &v) in acc.iter_mut().zip(src_row) {
                    *a += u32::from(v);
                }
            }
        }
        for local_y in 0..rows {
            let y = y_start + local_y;
            let dst_row = &mut strip_buf[local_y * w_u + bx0..local_y * w_u + bx1];
            for (dst, &a) in dst_row.iter_mut().zip(&acc) {
                *dst = (a / denom) as u8;
            }
            if local_y + 1 < rows {
                let add_y = (y as i32 + radius + 1).clamp(0, h_i - 1) as usize;
                let rem_y = (y as i32 - radius).clamp(0, h_i - 1) as usize;
                if add_y != rem_y {
                    if add_y >= min_y_u && add_y < max_y_u {
                        let add_row =
                            &tmp[(add_y - min_y_u) * box_w..(add_y - min_y_u + 1) * box_w];
                        for (a, &v) in acc.iter_mut().zip(add_row) {
                            *a += u32::from(v);
                        }
                    }
                    if rem_y >= min_y_u && rem_y < max_y_u {
                        let rem_row =
                            &tmp[(rem_y - min_y_u) * box_w..(rem_y - min_y_u + 1) * box_w];
                        for (a, &v) in acc.iter_mut().zip(rem_row) {
                            *a -= u32::from(v);
                        }
                    }
                }
            }
        }
    };

    let mask_band = &mut mask[by0 * w_u..by1 * w_u];
    if parallel {
        let strip_rows = (box_h / (rayon::current_num_threads().max(1) * 2)).clamp(16, 128);
        mask_band
            .par_chunks_mut(strip_rows * w_u)
            .enumerate()
            .for_each(|(strip_idx, strip_buf)| {
                feather_vertical_strip(strip_buf, by0 + strip_idx * strip_rows);
            });
    } else {
        feather_vertical_strip(mask_band, by0);
    }

    mask
}

// ============================================================================
// Precomputed Theme LUTs & Specialized Row Kernels
// ============================================================================

fn build_duotone_lut(
    paper_lin: [f32; 3],
    ink_lin: [f32; 3],
    luts: &ColorLuts,
    blend_at: impl Fn(usize) -> f32,
) -> [[u8; 3]; 256] {
    let mut table = [[0u8; 3]; 256];
    let dr = ink_lin[0] - paper_lin[0];
    let dg = ink_lin[1] - paper_lin[1];
    let db = ink_lin[2] - paper_lin[2];
    for (idx, slot) in table.iter_mut().enumerate() {
        let t = blend_at(idx);
        let lr = (paper_lin[0] + dr * t).clamp(0.0, 1.0);
        let lg = (paper_lin[1] + dg * t).clamp(0.0, 1.0);
        let lb = (paper_lin[2] + db * t).clamp(0.0, 1.0);
        *slot = [
            luts.l2s[((lr * 4095.0).round() as usize).min(4095)],
            luts.l2s[((lg * 4095.0).round() as usize).min(4095)],
            luts.l2s[((lb * 4095.0).round() as usize).min(4095)],
        ];
    }
    table
}

fn night_color_gray_lut() -> &'static [u8; 256] {
    static LUT: OnceLock<[u8; 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0u8; 256];
        for (v, slot) in table.iter_mut().enumerate() {
            let ll = v as f32 / 255.0;
            let target_l = 0.085 + (1.0 - ll) * 0.82;
            *slot = (target_l * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        table
    })
}

#[inline(always)]
fn preserve_chromatic_duotone<const IS_DARK: bool>(
    r_u8: u8,
    g_u8: u8,
    b_u8: u8,
    base: [u8; 3],
) -> (u8, u8, u8) {
    let max_c = r_u8.max(g_u8).max(b_u8);
    let min_c = r_u8.min(g_u8).min(b_u8);
    let chroma = max_c - min_c;
    if chroma < 16 {
        return (base[0], base[1], base[2]);
    }
    let rf = f32::from(r_u8) / 255.0;
    let gf = f32::from(g_u8) / 255.0;
    let bf = f32::from(b_u8) / 255.0;
    let lum_srgb = 0.2126 * rf + 0.7152 * gf + 0.0722 * bf;
    let sat_weight = ((f32::from(chroma) - 16.0) / 46.0).clamp(0.0, 1.0);
    let target_lum = if IS_DARK {
        (0.20 + (1.0 - lum_srgb) * 0.72).clamp(0.22, 0.92)
    } else {
        lum_srgb
    };
    let dl = target_lum - lum_srgb;
    let cr = (rf + dl).clamp(0.0, 1.0) * 255.0;
    let cg = (gf + dl).clamp(0.0, 1.0) * 255.0;
    let cb = (bf + dl).clamp(0.0, 1.0) * 255.0;
    (
        (f32::from(base[0]) * (1.0 - sat_weight) + cr * sat_weight)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f32::from(base[1]) * (1.0 - sat_weight) + cg * sat_weight)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f32::from(base[2]) * (1.0 - sat_weight) + cb * sat_weight)
            .round()
            .clamp(0.0, 255.0) as u8,
    )
}

#[inline(always)]
fn run_rows_parallel_or_serial<F>(out_raw: &mut [u8], w: usize, h: usize, process_row: F)
where
    F: Fn((usize, &mut [u8])) + Sync + Send,
{
    let row_bytes = w * 4;
    if w * h >= PARALLEL_PIXEL_THRESHOLD {
        out_raw
            .par_chunks_mut(row_bytes)
            .enumerate()
            .for_each(process_row);
    } else {
        out_raw
            .chunks_mut(row_bytes)
            .enumerate()
            .for_each(process_row);
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn run_themed_rows<
    const NEEDS_TONE: bool,
    const USE_MASK: bool,
    const IS_DARK: bool,
    const SMART_DIAGRAM_ADAPTIVE: bool,
    F,
>(
    src_raw: &[u8],
    out_raw: &mut [u8],
    w: usize,
    h: usize,
    img_mask: &[u8],
    tone_lut: Option<&[u8; 256]>,
    paper: [u8; 3],
    theme_pixel: F,
) where
    F: Fn(u8, u8, u8) -> (u8, u8, u8) + Sync,
{
    let row_bytes = w * 4;
    let harm_r = 192 + (u32::from(paper[0]) >> 2);
    let harm_g = 192 + (u32::from(paper[1]) >> 2);
    let harm_b = 192 + (u32::from(paper[2]) >> 2);

    run_rows_parallel_or_serial(out_raw, w, h, |(y, out_row)| {
        let src_row = &src_raw[y * row_bytes..(y + 1) * row_bytes];
        let mask_row = if USE_MASK {
            &img_mask[y * w..(y + 1) * w]
        } else {
            &[]
        };

        #[allow(clippy::needless_range_loop)]
        for x in 0..w {
            let idx = x * 4;
            let a = src_row[idx + 3];
            if a == 0 {
                out_row[idx..idx + 4].copy_from_slice(&src_row[idx..idx + 4]);
                continue;
            }

            let orig_r = src_row[idx];
            let orig_g = src_row[idx + 1];
            let orig_b = src_row[idx + 2];
            let img_w_u8 = if USE_MASK { mask_row[x] } else { 0 };

            // Fast path: skip tone LUT & theme color math inside opaque mask pixels
            if USE_MASK && img_w_u8 == 255 {
                if IS_DARK {
                    let adapt_to_paper = if SMART_DIAGRAM_ADAPTIVE {
                        let max_c = orig_r.max(orig_g).max(orig_b);
                        let min_c = orig_r.min(orig_g).min(orig_b);
                        min_c > 234 && (max_c - min_c) < 14
                    } else {
                        false
                    };
                    if !adapt_to_paper {
                        out_row[idx] = ((u16::from(orig_r) * 230) >> 8) as u8;
                        out_row[idx + 1] = ((u16::from(orig_g) * 230) >> 8) as u8;
                        out_row[idx + 2] = ((u16::from(orig_b) * 230) >> 8) as u8;
                        out_row[idx + 3] = a;
                        continue;
                    }
                } else {
                    out_row[idx] = ((u32::from(orig_r) * harm_r) >> 8).min(255) as u8;
                    out_row[idx + 1] = ((u32::from(orig_g) * harm_g) >> 8).min(255) as u8;
                    out_row[idx + 2] = ((u32::from(orig_b) * harm_b) >> 8).min(255) as u8;
                    out_row[idx + 3] = a;
                    continue;
                }
            }

            let (r_u8, g_u8, b_u8) = if NEEDS_TONE {
                let lut = tone_lut.unwrap();
                (
                    lut[orig_r as usize],
                    lut[orig_g as usize],
                    lut[orig_b as usize],
                )
            } else {
                (orig_r, orig_g, orig_b)
            };

            let (tr, tg, tb) = theme_pixel(r_u8, g_u8, b_u8);

            if !USE_MASK || img_w_u8 == 0 || img_w_u8 == 255 {
                // `img_w_u8 == 255` only reaches here when `IS_DARK && SMART_DIAGRAM_ADAPTIVE`
                // selected `(tr, tg, tb)` for near-white low-chroma plot margins.
                out_row[idx] = tr;
                out_row[idx + 1] = tg;
                out_row[idx + 2] = tb;
                out_row[idx + 3] = a;
                continue;
            }

            let (ir, ig, ib) = if IS_DARK {
                let dr = ((u16::from(orig_r) * 230) >> 8) as u8;
                let dg = ((u16::from(orig_g) * 230) >> 8) as u8;
                let db = ((u16::from(orig_b) * 230) >> 8) as u8;
                if SMART_DIAGRAM_ADAPTIVE {
                    let max_c = orig_r.max(orig_g).max(orig_b);
                    let min_c = orig_r.min(orig_g).min(orig_b);
                    if min_c > 234 && (max_c - min_c) < 14 {
                        (tr, tg, tb)
                    } else {
                        (dr, dg, db)
                    }
                } else {
                    (dr, dg, db)
                }
            } else {
                (
                    ((u32::from(orig_r) * harm_r) >> 8).min(255) as u8,
                    ((u32::from(orig_g) * harm_g) >> 8).min(255) as u8,
                    ((u32::from(orig_b) * harm_b) >> 8).min(255) as u8,
                )
            };
            let fw = u16::from(img_w_u8);
            let inv = 255 - fw;
            out_row[idx] = ((u16::from(tr) * inv + u16::from(ir) * fw) / 255) as u8;
            out_row[idx + 1] = ((u16::from(tg) * inv + u16::from(ig) * fw) / 255) as u8;
            out_row[idx + 2] = ((u16::from(tb) * inv + u16::from(ib) * fw) / 255) as u8;
            out_row[idx + 3] = a;
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn dispatch_themed_rows<F>(
    src_raw: &[u8],
    out_raw: &mut [u8],
    w: usize,
    h: usize,
    img_mask: &[u8],
    tone_lut: Option<&[u8; 256]>,
    paper: [u8; 3],
    use_mask: bool,
    is_dark: bool,
    smart_diagram_adaptive: bool,
    theme_pixel: F,
) where
    F: Fn(u8, u8, u8) -> (u8, u8, u8) + Sync,
{
    match (
        tone_lut.is_some(),
        use_mask,
        is_dark,
        smart_diagram_adaptive,
    ) {
        (false, false, _, _) => run_themed_rows::<false, false, false, false, _>(
            src_raw,
            out_raw,
            w,
            h,
            img_mask,
            tone_lut,
            paper,
            theme_pixel,
        ),
        (true, false, _, _) => run_themed_rows::<true, false, false, false, _>(
            src_raw,
            out_raw,
            w,
            h,
            img_mask,
            tone_lut,
            paper,
            theme_pixel,
        ),
        (false, true, false, _) => run_themed_rows::<false, true, false, false, _>(
            src_raw,
            out_raw,
            w,
            h,
            img_mask,
            tone_lut,
            paper,
            theme_pixel,
        ),
        (true, true, false, _) => run_themed_rows::<true, true, false, false, _>(
            src_raw,
            out_raw,
            w,
            h,
            img_mask,
            tone_lut,
            paper,
            theme_pixel,
        ),
        (false, true, true, false) => run_themed_rows::<false, true, true, false, _>(
            src_raw,
            out_raw,
            w,
            h,
            img_mask,
            tone_lut,
            paper,
            theme_pixel,
        ),
        (true, true, true, false) => run_themed_rows::<true, true, true, false, _>(
            src_raw,
            out_raw,
            w,
            h,
            img_mask,
            tone_lut,
            paper,
            theme_pixel,
        ),
        (false, true, true, true) => run_themed_rows::<false, true, true, true, _>(
            src_raw,
            out_raw,
            w,
            h,
            img_mask,
            tone_lut,
            paper,
            theme_pixel,
        ),
        (true, true, true, true) => run_themed_rows::<true, true, true, true, _>(
            src_raw,
            out_raw,
            w,
            h,
            img_mask,
            tone_lut,
            paper,
            theme_pixel,
        ),
    }
}

// ============================================================================
// Core Theme & Clarity Processor
// ============================================================================

/// Apply Yejian paper-ink theme, smart image preservation, contrast/gamma, and optional
/// edge-preserving sharpening to a rendered RGBA PDF page.
pub fn apply_theme_to_image(
    src: &RgbaImage,
    options: &ThemeRenderOptions,
    image_rects: &[PixelRect],
) -> RgbaImage {
    apply_theme_with_coverage(src, options, image_rects, None)
}

fn apply_theme_with_coverage(
    src: &RgbaImage,
    options: &ThemeRenderOptions,
    image_rects: &[PixelRect],
    coverage: Option<GrayImage>,
) -> RgbaImage {
    let opts = options.clamped();
    let w = src.width();
    let h = src.height();
    if w == 0 || h == 0 {
        return src.clone();
    }

    let needs_tone = opts.needs_tone();
    let tone_lut = needs_tone.then(|| build_tone_lut(opts.contrast, opts.gamma));

    let mut out = if opts.paper_ink.mode == PaperInkMode::Original && !needs_tone {
        src.clone()
    } else if opts.paper_ink.mode == PaperInkMode::Original {
        let mut buf = ImageBuffer::new(w, h);
        let src_raw = src.as_raw();
        let out_raw = buf.as_mut();
        let w_u = w as usize;
        let h_u = h as usize;
        let row_bytes = w_u * 4;
        let lut = tone_lut.as_ref().unwrap();

        run_rows_parallel_or_serial(out_raw, w_u, h_u, |(y, out_row)| {
            let src_row = &src_raw[y * row_bytes..(y + 1) * row_bytes];
            for x in 0..w_u {
                let idx = x * 4;
                let a = src_row[idx + 3];
                if a == 0 {
                    out_row[idx..idx + 4].copy_from_slice(&src_row[idx..idx + 4]);
                } else {
                    out_row[idx] = lut[src_row[idx] as usize];
                    out_row[idx + 1] = lut[src_row[idx + 1] as usize];
                    out_row[idx + 2] = lut[src_row[idx + 2] as usize];
                    out_row[idx + 3] = a;
                }
            }
        });
        buf
    } else {
        let luts = color_luts();
        let paper = opts.paper_ink.paper.rgb.as_array();
        let ink = opts.paper_ink.ink.rgb.as_array();
        let paper_lin = [
            luts.s2l[paper[0] as usize],
            luts.s2l[paper[1] as usize],
            luts.s2l[paper[2] as usize],
        ];
        let ink_lin = [
            luts.s2l[ink[0] as usize],
            luts.s2l[ink[1] as usize],
            luts.s2l[ink[2] as usize],
        ];
        let paper_l = 0.2126 * paper_lin[0] + 0.7152 * paper_lin[1] + 0.0722 * paper_lin[2];
        let is_dark = paper_l < 0.22 || opts.paper_ink.polarity == Polarity::Dark;

        // The composited page no longer contains the original image alpha. Use
        // PDFium's coverage as-is: feathering a rectangle back over it would
        // bleed into text in transparent margins and across clipping paths.
        let img_mask = if opts.preserve_images && !image_rects.is_empty() {
            coverage
                .filter(|mask| mask.dimensions() == (w, h))
                .map_or_else(
                    || build_feathered_image_mask(w, h, image_rects),
                    GrayImage::into_raw,
                )
        } else {
            Vec::new()
        };
        let use_mask = !img_mask.is_empty();

        let mut buf = ImageBuffer::new(w, h);
        let src_raw = src.as_raw();
        let out_raw = buf.as_mut();
        let w_u = w as usize;
        let h_u = h as usize;
        let tone_ref = tone_lut.as_ref();

        match opts.paper_ink.mode {
            PaperInkMode::Original => unreachable!(),
            PaperInkMode::NightColor => {
                let gray_lut = night_color_gray_lut();
                dispatch_themed_rows(
                    src_raw,
                    out_raw,
                    w_u,
                    h_u,
                    &img_mask,
                    tone_ref,
                    paper,
                    use_mask,
                    is_dark,
                    opts.smart_diagram_adaptive,
                    |r_u8, g_u8, b_u8| {
                        if r_u8 == g_u8 && g_u8 == b_u8 {
                            let v = gray_lut[r_u8 as usize];
                            (v, v, v)
                        } else {
                            let (hh, ss, ll) = rgb_to_hsl(r_u8, g_u8, b_u8);
                            let target_l = 0.085 + (1.0 - ll) * 0.82;
                            let target_s = (ss * 0.88).min(1.0);
                            let [nr, ng, nb] = hsl_to_rgb(hh, target_s, target_l);
                            (nr, ng, nb)
                        }
                    },
                );
            }
            PaperInkMode::Duotone if is_dark => {
                let dark_lut =
                    build_duotone_lut(paper_lin, ink_lin, luts, |inv_idx| luts.s2l[inv_idx]);
                if opts.preserve_images {
                    dispatch_themed_rows(
                        src_raw,
                        out_raw,
                        w_u,
                        h_u,
                        &img_mask,
                        tone_ref,
                        paper,
                        use_mask,
                        true,
                        opts.smart_diagram_adaptive,
                        |r_u8, g_u8, b_u8| {
                            if r_u8 == g_u8 && g_u8 == b_u8 {
                                let base = dark_lut[255 - r_u8 as usize];
                                return (base[0], base[1], base[2]);
                            }
                            let lum_srgb = (0.2126 * f32::from(r_u8)
                                + 0.7152 * f32::from(g_u8)
                                + 0.0722 * f32::from(b_u8))
                                / 255.0;
                            let inv_idx =
                                ((1.0 - lum_srgb).clamp(0.0, 1.0) * 255.0).round() as usize;
                            let base = dark_lut[inv_idx.min(255)];
                            preserve_chromatic_duotone::<true>(r_u8, g_u8, b_u8, base)
                        },
                    );
                } else {
                    dispatch_themed_rows(
                        src_raw,
                        out_raw,
                        w_u,
                        h_u,
                        &img_mask,
                        tone_ref,
                        paper,
                        use_mask,
                        true,
                        opts.smart_diagram_adaptive,
                        |r_u8, g_u8, b_u8| {
                            let inv_idx = if r_u8 == g_u8 && g_u8 == b_u8 {
                                255 - r_u8 as usize
                            } else {
                                let lum_srgb = (0.2126 * f32::from(r_u8)
                                    + 0.7152 * f32::from(g_u8)
                                    + 0.0722 * f32::from(b_u8))
                                    / 255.0;
                                (((1.0 - lum_srgb).clamp(0.0, 1.0) * 255.0).round() as usize)
                                    .min(255)
                            };
                            let base = dark_lut[inv_idx];
                            (base[0], base[1], base[2])
                        },
                    );
                }
            }
            PaperInkMode::Duotone => {
                let light_gray_lut = build_duotone_lut(paper_lin, ink_lin, luts, |v| {
                    let s = luts.s2l[v];
                    let lum_lin = 0.2126 * s + 0.7152 * s + 0.0722 * s;
                    (1.0 - lum_lin).clamp(0.0, 1.0)
                });
                let dr = ink_lin[0] - paper_lin[0];
                let dg = ink_lin[1] - paper_lin[1];
                let db = ink_lin[2] - paper_lin[2];
                if opts.preserve_images {
                    dispatch_themed_rows(
                        src_raw,
                        out_raw,
                        w_u,
                        h_u,
                        &img_mask,
                        tone_ref,
                        paper,
                        use_mask,
                        false,
                        false,
                        |r_u8, g_u8, b_u8| {
                            if r_u8 == g_u8 && g_u8 == b_u8 {
                                let base = light_gray_lut[r_u8 as usize];
                                return (base[0], base[1], base[2]);
                            }
                            let lum_lin = 0.2126 * luts.s2l[r_u8 as usize]
                                + 0.7152 * luts.s2l[g_u8 as usize]
                                + 0.0722 * luts.s2l[b_u8 as usize];
                            let t = (1.0 - lum_lin).clamp(0.0, 1.0);
                            let lr = (paper_lin[0] + dr * t).clamp(0.0, 1.0);
                            let lg = (paper_lin[1] + dg * t).clamp(0.0, 1.0);
                            let lb = (paper_lin[2] + db * t).clamp(0.0, 1.0);
                            let base = [
                                luts.l2s[((lr * 4095.0).round() as usize).min(4095)],
                                luts.l2s[((lg * 4095.0).round() as usize).min(4095)],
                                luts.l2s[((lb * 4095.0).round() as usize).min(4095)],
                            ];
                            preserve_chromatic_duotone::<false>(r_u8, g_u8, b_u8, base)
                        },
                    );
                } else {
                    dispatch_themed_rows(
                        src_raw,
                        out_raw,
                        w_u,
                        h_u,
                        &img_mask,
                        tone_ref,
                        paper,
                        use_mask,
                        false,
                        false,
                        |r_u8, g_u8, b_u8| {
                            if r_u8 == g_u8 && g_u8 == b_u8 {
                                let base = light_gray_lut[r_u8 as usize];
                                return (base[0], base[1], base[2]);
                            }
                            let lum_lin = 0.2126 * luts.s2l[r_u8 as usize]
                                + 0.7152 * luts.s2l[g_u8 as usize]
                                + 0.0722 * luts.s2l[b_u8 as usize];
                            let t = (1.0 - lum_lin).clamp(0.0, 1.0);
                            let lr = (paper_lin[0] + dr * t).clamp(0.0, 1.0);
                            let lg = (paper_lin[1] + dg * t).clamp(0.0, 1.0);
                            let lb = (paper_lin[2] + db * t).clamp(0.0, 1.0);
                            (
                                luts.l2s[((lr * 4095.0).round() as usize).min(4095)],
                                luts.l2s[((lg * 4095.0).round() as usize).min(4095)],
                                luts.l2s[((lb * 4095.0).round() as usize).min(4095)],
                            )
                        },
                    );
                }
            }
        }

        buf
    };

    if opts.sharpen > 1e-3 {
        out = apply_unsharp_mask(&out, opts.sharpen);
    }

    out
}

/// Crisp, ringing-free edge-preserving unsharp mask (`amount` in `0.0..=1.0`).
/// Uses a tight separable `[1, 2, 1]/4` 3×3 Gaussian blur with delta threshold `2`
/// so paper surfaces remain completely noise-free while text edges gain crispness.
pub fn apply_unsharp_mask(src: &RgbaImage, amount: f32) -> RgbaImage {
    let amount = amount.clamp(0.0, 1.0);
    if amount <= 1e-4 || src.width() < 3 || src.height() < 3 {
        return src.clone();
    }

    let w = src.width() as usize;
    let h = src.height() as usize;
    let raw = src.as_raw();
    let row_bytes = w * 4;

    // Horizontal [1, 2, 1] / 4 pass
    let mut hblur = vec![0u8; raw.len()];
    hblur
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(y, dst_row)| {
            let src_row = &raw[y * row_bytes..(y + 1) * row_bytes];
            dst_row[0..4].copy_from_slice(&src_row[0..4]);
            dst_row[(w - 1) * 4..w * 4].copy_from_slice(&src_row[(w - 1) * 4..w * 4]);
            for x in 1..(w - 1) {
                let i = x * 4;
                for c in 0..3 {
                    let v = (u16::from(src_row[i - 4 + c])
                        + (u16::from(src_row[i + c]) << 1)
                        + u16::from(src_row[i + 4 + c])
                        + 2)
                        >> 2;
                    dst_row[i + c] = v as u8;
                }
                dst_row[i + 3] = src_row[i + 3];
            }
        });

    // Vertical [1, 2, 1] / 4 + thresholded unsharp blend
    let strength = amount * 1.15;
    let mut out = src.clone();
    let out_raw = out.as_mut();
    out_raw
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(y, dst_row)| {
            if y == 0 || y == h - 1 {
                return;
            }
            let src_row = &raw[y * row_bytes..(y + 1) * row_bytes];
            let prev_b = &hblur[(y - 1) * row_bytes..y * row_bytes];
            let curr_b = &hblur[y * row_bytes..(y + 1) * row_bytes];
            let next_b = &hblur[(y + 1) * row_bytes..(y + 2) * row_bytes];

            for x in 1..(w - 1) {
                let i = x * 4;
                for c in 0..3 {
                    let blur_v = (u16::from(prev_b[i + c])
                        + (u16::from(curr_b[i + c]) << 1)
                        + u16::from(next_b[i + c])
                        + 2)
                        >> 2;
                    let orig = i32::from(src_row[i + c]);
                    let diff = orig - i32::from(blur_v);
                    if diff.abs() >= 2 {
                        let sharp = (orig as f32 + diff as f32 * strength)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        dst_row[i + c] = sharp;
                    }
                }
            }
        });

    out
}

// ============================================================================
// Real Separable 3-Pass Gaussian Blur (O(W*H) Independent of Radius)
// ============================================================================

/// Compute 3 box radii approximating a Gaussian blur with standard deviation `sigma`.
fn gaussian_box_radii(sigma: f32) -> [usize; 3] {
    let n = 3.0f32;
    let w_ideal = ((12.0 * sigma * sigma / n) + 1.0).sqrt();
    let mut wl = w_ideal.floor() as usize;
    if wl.is_multiple_of(2) {
        wl = wl.saturating_sub(1);
    }
    let wl = wl.max(1);
    let wu = wl + 2;

    let m_ideal = (12.0 * sigma * sigma - n * (wl * wl) as f32 - 4.0 * n * wl as f32 - 3.0 * n)
        / (-4.0 * wl as f32 - 4.0);
    let m = m_ideal.round().clamp(0.0, n) as usize;

    let mut out = [0usize; 3];
    for (i, slot) in out.iter_mut().enumerate() {
        let width = if i < m { wl } else { wu };
        *slot = (width.saturating_sub(1)) / 2;
    }
    out
}

// For sigma <= 16 the widest of the three boxes has diameter 33.
const MAX_BLUR_PX: usize = 16;

// With odd diameter d the nearest integer is floor((sum + d/2) / d).
// Rounding the reciprocal up introduces less than (255*33 + 16) / 2^20
// error, below the smallest gap to the next integer (1/33). Thus the shift
// gives the exact quotient, and the product fits in u32 (less than 256*2^20).
#[derive(Clone, Copy)]
struct BoxAverage {
    half: u32,
    reciprocal: u32,
}

impl BoxAverage {
    const SHIFT: u32 = 20;

    fn new(radius: usize) -> Self {
        debug_assert!(radius <= MAX_BLUR_PX);
        let diameter = 2 * radius as u32 + 1;
        Self {
            half: radius as u32,
            reciprocal: (1_u32 << Self::SHIFT).div_ceil(diameter),
        }
    }

    #[inline]
    fn rounded(self, sum: u32) -> u8 {
        (((sum + self.half) * self.reciprocal) >> Self::SHIFT) as u8
    }
}

fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, radius: usize) {
    if radius == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let row_bytes = w * 4;
    let average = BoxAverage::new(radius);
    dst.par_chunks_mut(row_bytes)
        .zip(src.par_chunks(row_bytes))
        .for_each(|(out_row, in_row)| {
            // Start one pixel before x=0 so the same sliding update also
            // handles the left edge and rows narrower than the window.
            let mut acc = [0_u32; 4];
            let first = &in_row[..4];
            for c in 0..4 {
                acc[c] = u32::from(first[c]) * (radius as u32 + 1);
            }
            for x in 0..radius {
                let pos = x.min(w - 1) * 4;
                for c in 0..4 {
                    acc[c] += u32::from(in_row[pos + c]);
                }
            }
            let (pixels, _) = out_row.as_chunks_mut::<4>();
            for (x, out) in pixels.iter_mut().enumerate() {
                let right = (x + radius).min(w - 1) * 4;
                let left = x.saturating_sub(radius + 1) * 4;
                let new = &in_row[right..right + 4];
                let old = &in_row[left..left + 4];
                for c in 0..4 {
                    acc[c] = acc[c] + u32::from(new[c]) - u32::from(old[c]);
                    out[c] = average.rounded(acc[c]);
                }
            }
        });
}

fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize) {
    if w == 0 || h == 0 {
        return;
    }
    if radius == 0 {
        dst.copy_from_slice(src);
        return;
    }

    let row_bytes = w * 4;
    let band_rows = h.div_ceil(rayon::current_num_threads().max(1)).max(1);
    let band_bytes = band_rows * row_bytes;
    let average = BoxAverage::new(radius);
    let r_isize = radius as isize;
    let max_y = (h - 1) as isize;

    dst.par_chunks_mut(band_bytes)
        .enumerate()
        .for_each(|(band_idx, dst_band)| {
            let y_start = band_idx * band_rows;
            let rows_in_band = dst_band.len() / row_bytes;
            let mut acc = vec![0u32; row_bytes];

            for dy in -r_isize..=r_isize {
                let sy = (y_start as isize + dy).clamp(0, max_y) as usize;
                let src_row = &src[sy * row_bytes..(sy + 1) * row_bytes];
                for (a, &s) in acc.iter_mut().zip(src_row.iter()) {
                    *a += u32::from(s);
                }
            }

            for local_y in 0..rows_in_band {
                let y = y_start + local_y;
                let dst_row = &mut dst_band[local_y * row_bytes..(local_y + 1) * row_bytes];
                for (d, &a) in dst_row.iter_mut().zip(acc.iter()) {
                    *d = average.rounded(a);
                }

                if local_y + 1 < rows_in_band {
                    let add_y = (y + radius + 1).min(h - 1);
                    let sub_y = y.saturating_sub(radius);
                    let add_row = &src[add_y * row_bytes..(add_y + 1) * row_bytes];
                    let sub_row = &src[sub_y * row_bytes..(sub_y + 1) * row_bytes];
                    for ((a, &add_v), &sub_v) in
                        acc.iter_mut().zip(add_row.iter()).zip(sub_row.iter())
                    {
                        *a = *a + u32::from(add_v) - u32::from(sub_v);
                    }
                }
            }
        });
}

/// Apply real separable 3-pass Gaussian blur (`blur_px` clamped to `0.0..=16.0`).
pub fn apply_gaussian_blur(src: &RgbaImage, blur_px: f32) -> RgbaImage {
    let sigma = blur_px.clamp(0.0, MAX_BLUR_PX as f32);
    let w = src.width() as usize;
    let h = src.height() as usize;
    if sigma < 0.25 || w < 2 || h < 2 {
        return src.clone();
    }

    let radii = gaussian_box_radii(sigma);
    let mut a = src.as_raw().clone();
    let mut b = vec![0u8; a.len()];

    for r in radii {
        if r == 0 {
            continue;
        }
        box_blur_h(&a, &mut b, w, r);
        box_blur_v(&b, &mut a, w, h, r);
    }

    RgbaImage::from_raw(src.width(), src.height(), a).unwrap_or_else(|| src.clone())
}

/// Apply black dimming veil (`dim_percent` clamped to `0.0..=60.0`) directly onto an image.
pub fn apply_dim_overlay(img: &mut RgbaImage, dim_percent: f32) {
    let dim = dim_percent.clamp(0.0, 60.0);
    if dim <= 1e-3 {
        return;
    }
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w == 0 || h == 0 {
        return;
    }

    let keep = 1.0 - (dim / 100.0);
    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        *slot = (i as f32 * keep).round().clamp(0.0, 255.0) as u8;
    }

    let row_bytes = w * 4;
    let process_row = |row: &mut [u8]| {
        for px in row.as_chunks_mut::<4>().0 {
            px[0] = lut[usize::from(px[0])];
            px[1] = lut[usize::from(px[1])];
            px[2] = lut[usize::from(px[2])];
        }
    };

    if w * h >= 262_144 {
        img.as_mut().par_chunks_mut(row_bytes).for_each(process_row);
    } else {
        img.as_mut().chunks_mut(row_bytes).for_each(process_row);
    }
}

/// Estimate automatic UI polarity (`Light` or `Dark`) from an image's average luminance.
pub fn suggest_ui_polarity_for_image(img: &RgbaImage) -> Polarity {
    let raw = img.as_raw();
    if raw.len() < 4 {
        return Polarity::Light;
    }
    let step = ((raw.len() / 4) / 2048).max(1);
    let mut sum = 0.0f64;
    let mut count = 0u64;
    for i in (0..(raw.len() / 4)).step_by(step) {
        let p = i * 4;
        let lum = (0.299 * f64::from(raw[p])
            + 0.587 * f64::from(raw[p + 1])
            + 0.114 * f64::from(raw[p + 2]))
            / 255.0;
        sum += lum;
        count += 1;
    }
    if count > 0 && (sum / count as f64) < 0.5 {
        Polarity::Dark
    } else {
        Polarity::Light
    }
}

// ============================================================================
// Procedural Renderer for All 24 Reading Backgrounds + Custom Image Backgrounds
// ============================================================================

struct LcgRng(u32);

impl LcgRng {
    fn from_id(id: &str) -> Self {
        let seed = id.bytes().fold(7u32, |acc, b| {
            acc.wrapping_mul(31).wrapping_add(u32::from(b))
        });
        Self(seed)
    }

    fn next_f32(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 as f64 / 4_294_967_296.0) as f32
    }
}

#[inline]
fn blend_pixel(img: &mut RgbaImage, x: i32, y: i32, color: [u8; 3], alpha: f32) {
    if x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 || alpha <= 0.0 {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    let px = img.get_pixel_mut(x as u32, y as u32);
    px[0] = (f32::from(px[0]) * inv + f32::from(color[0]) * a)
        .round()
        .clamp(0.0, 255.0) as u8;
    px[1] = (f32::from(px[1]) * inv + f32::from(color[1]) * a)
        .round()
        .clamp(0.0, 255.0) as u8;
    px[2] = (f32::from(px[2]) * inv + f32::from(color[2]) * a)
        .round()
        .clamp(0.0, 255.0) as u8;
}

fn fill_rect_alpha(
    img: &mut RgbaImage,
    x0: f32,
    y0: f32,
    rw: f32,
    rh: f32,
    color: [u8; 3],
    alpha: f32,
) {
    let ix0 = x0.floor().max(0.0) as i32;
    let iy0 = y0.floor().max(0.0) as i32;
    let ix1 = (x0 + rw).ceil().min(img.width() as f32) as i32;
    let iy1 = (y0 + rh).ceil().min(img.height() as f32) as i32;
    for y in iy0..iy1 {
        for x in ix0..ix1 {
            blend_pixel(img, x, y, color, alpha);
        }
    }
}

fn fill_circle_aa(img: &mut RgbaImage, cx: f32, cy: f32, radius: f32, color: [u8; 3], alpha: f32) {
    let x0 = (cx - radius - 1.0).floor().max(0.0) as i32;
    let y0 = (cy - radius - 1.0).floor().max(0.0) as i32;
    let x1 = (cx + radius + 1.0).ceil().min(img.width() as f32 - 1.0) as i32;
    let y1 = (cy + radius + 1.0).ceil().min(img.height() as f32 - 1.0) as i32;
    for y in y0..=y1 {
        let dy = y as f32 + 0.5 - cy;
        for x in x0..=x1 {
            let dx = x as f32 + 0.5 - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            let cov = (radius + 0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(img, x, y, color, alpha * cov);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_line_aa(
    img: &mut RgbaImage,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    width: f32,
    color: [u8; 3],
    alpha: f32,
) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.001 {
        return;
    }
    let half_w = (width * 0.5).max(0.5);
    let pad = half_w + 1.0;
    let min_x = x0.min(x1).sub_clamped(pad).max(0.0) as i32;
    let max_x = (x0.max(x1) + pad).ceil().min(img.width() as f32 - 1.0) as i32;
    let min_y = y0.min(y1).sub_clamped(pad).max(0.0) as i32;
    let max_y = (y0.max(y1) + pad).ceil().min(img.height() as f32 - 1.0) as i32;
    let len_sq = dx * dx + dy * dy;

    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let t = (((px - x0) * dx + (py - y0) * dy) / len_sq).clamp(0.0, 1.0);
            let proj_x = x0 + t * dx;
            let proj_y = y0 + t * dy;
            let dist = ((px - proj_x).powi(2) + (py - proj_y).powi(2)).sqrt();
            let cov = (half_w + 0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(img, x, y, color, alpha * cov);
            }
        }
    }
}

trait SubClamped {
    fn sub_clamped(self, rhs: Self) -> Self;
}
impl SubClamped for f32 {
    fn sub_clamped(self, rhs: Self) -> Self {
        (self - rhs).floor()
    }
}

fn fill_triangle(
    img: &mut RgbaImage,
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    color: [u8; 3],
    alpha: f32,
) {
    let min_x = p0.0.min(p1.0).min(p2.0).floor().max(0.0) as i32;
    let max_x =
        p0.0.max(p1.0)
            .max(p2.0)
            .ceil()
            .min(img.width() as f32 - 1.0) as i32;
    let min_y = p0.1.min(p1.1).min(p2.1).floor().max(0.0) as i32;
    let max_y =
        p0.1.max(p1.1)
            .max(p2.1)
            .ceil()
            .min(img.height() as f32 - 1.0) as i32;

    let edge = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| -> f32 {
        (c.0 - a.0) * (b.1 - a.1) - (c.1 - a.1) * (b.0 - a.0)
    };
    let area = edge(p0, p1, p2);
    if area.abs() < 1e-4 {
        return;
    }

    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let w0 = edge(p1, p2, (px, py));
            let w1 = edge(p2, p0, (px, py));
            let w2 = edge(p0, p1, (px, py));
            if (area > 0.0 && w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0)
                || (area < 0.0 && w0 <= 0.0 && w1 <= 0.0 && w2 <= 0.0)
            {
                blend_pixel(img, x, y, color, alpha);
            }
        }
    }
}

fn parse_rgb_const(hex: &str) -> [u8; 3] {
    normalize_hex_color(hex)
        .map(|c| c.rgb.as_array())
        .unwrap_or([243, 239, 230])
}

fn sample_stops_rgba(stops: &[(f32, [f32; 4])], t: f32) -> [f32; 4] {
    let t = t.clamp(0.0, 1.0);
    if stops.len() == 1 || t <= stops[0].0 {
        return stops[0].1;
    }
    for win in stops.windows(2) {
        let (t0, c0) = win[0];
        let (t1, c1) = win[1];
        if t <= t1 {
            let local = if (t1 - t0).abs() < 1e-6 {
                0.0
            } else {
                (t - t0) / (t1 - t0)
            };
            return [
                c0[0] + (c1[0] - c0[0]) * local,
                c0[1] + (c1[1] - c0[1]) * local,
                c0[2] + (c1[2] - c0[2]) * local,
                c0[3] + (c1[3] - c0[3]) * local,
            ];
        }
    }
    stops[stops.len() - 1].1
}

fn overlay_radial_gradient(
    img: &mut RgbaImage,
    cx: f32,
    cy: f32,
    r0: f32,
    r1: f32,
    stops: &[(f32, [f32; 4])],
) {
    let w = img.width() as usize;
    let denom = (r1 - r0).max(1.0);
    let raw = img.as_mut();
    raw.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        let dy = y as f32 + 0.5 - cy;
        for x in 0..w {
            let dx = x as f32 + 0.5 - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            let t = ((dist - r0) / denom).clamp(0.0, 1.0);
            let c = sample_stops_rgba(stops, t);
            let a = c[3].clamp(0.0, 1.0);
            if a > 0.0 {
                let inv = 1.0 - a;
                let i = x * 4;
                row[i] = (f32::from(row[i]) * inv + c[0] * a)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                row[i + 1] = (f32::from(row[i + 1]) * inv + c[1] * a)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                row[i + 2] = (f32::from(row[i + 2]) * inv + c[2] * a)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    });
}

/// Procedurally render any of the 24 Yejian reading backgrounds at exact `(width, height)`,
/// including smooth gradients, textures, atmospheric glows/stars/rain, real Gaussian blur,
/// and dimming overlay.
pub fn render_background(
    width: u32,
    height: u32,
    bg: &BackgroundPreset,
    dim_percent: f32,
    blur_px: f32,
) -> RgbaImage {
    let w = width.max(1);
    let h = height.max(1);
    let mut img = RgbaImage::new(w, h);

    // 1. Base solid or linear gradient `(0,0) -> (0.85*W, H)`
    if let Some(stops_hex) = bg.gradient_stops {
        if stops_hex.len() >= 2 {
            let parsed: Vec<(f32, [f32; 4])> = stops_hex
                .iter()
                .enumerate()
                .map(|(i, hex)| {
                    let rgb = parse_rgb_const(hex);
                    let pos = i as f32 / (stops_hex.len() - 1) as f32;
                    (
                        pos,
                        [f32::from(rgb[0]), f32::from(rgb[1]), f32::from(rgb[2]), 1.0],
                    )
                })
                .collect();
            let gx = w as f32 * 0.85;
            let gy = h as f32;
            let denom = (gx * gx + gy * gy).max(1.0);
            let raw = img.as_mut();
            let row_bytes = (w as usize) * 4;
            raw.par_chunks_mut(row_bytes)
                .enumerate()
                .for_each(|(y, row)| {
                    let yf = y as f32;
                    for x in 0..(w as usize) {
                        let t = ((x as f32 * gx + yf * gy) / denom).clamp(0.0, 1.0);
                        let c = sample_stops_rgba(&parsed, t);
                        let i = x * 4;
                        row[i] = c[0].round().clamp(0.0, 255.0) as u8;
                        row[i + 1] = c[1].round().clamp(0.0, 255.0) as u8;
                        row[i + 2] = c[2].round().clamp(0.0, 255.0) as u8;
                        row[i + 3] = 255;
                    }
                });
        }
    } else {
        let base = parse_rgb_const(bg.base_color);
        for px in img.pixels_mut() {
            *px = Rgba([base[0], base[1], base[2], 255]);
        }
    }

    let mut rng = LcgRng::from_id(bg.id);
    let wf = w as f32;
    let hf = h as f32;

    // 2. Texture overlays (6 presets)
    if let Some(tex) = bg.texture_kind {
        match tex {
            TextureKind::Linen => {
                let col = [120u8, 105, 82];
                for x in (0..w).step_by(6) {
                    for y in 0..h {
                        blend_pixel(&mut img, x as i32, y as i32, col, 0.08);
                    }
                }
                for y in (0..h).step_by(6) {
                    for x in 0..w {
                        blend_pixel(&mut img, x as i32, y as i32, col, 0.08);
                    }
                }
            }
            TextureKind::PaperGrain | TextureKind::Charcoal => {
                let col = if bg.polarity == Polarity::Dark {
                    [255u8, 255, 255]
                } else {
                    [90u8, 75, 55]
                };
                for _ in 0..900 {
                    let x = rng.next_f32() * wf;
                    let y = rng.next_f32() * hf;
                    let r = 0.6 + rng.next_f32() * 1.4;
                    let alpha = 0.02 + rng.next_f32() * 0.04;
                    fill_rect_alpha(&mut img, x, y, r.max(1.0), r.max(1.0), col, alpha);
                }
            }
            TextureKind::Marble => {
                let col = [150u8, 158, 166];
                for _ in 0..10 {
                    let lw = 1.0 + rng.next_f32() * 2.0;
                    let mut x = rng.next_f32() * wf;
                    let mut y = 0.0f32;
                    for step in 1..=6 {
                        let nx = x + (rng.next_f32() - 0.45) * (wf * 0.24);
                        let ny = (hf / 6.0) * step as f32;
                        draw_line_aa(&mut img, x, y, nx, ny, lw, col, 0.22);
                        x = nx;
                        y = ny;
                    }
                }
            }
            TextureKind::WoodDesk => {
                let mut y = 0u32;
                while y < h {
                    let (col, alpha) = if y.is_multiple_of(20) {
                        ([18u8, 11, 7], 0.26)
                    } else {
                        ([92u8, 66, 48], 0.16)
                    };
                    let lw = 2.0 + rng.next_f32() * 3.0;
                    let y0 = y as f32;
                    let cy1 = y0 + (rng.next_f32() - 0.5) * 14.0;
                    let cy2 = y0 + (rng.next_f32() - 0.5) * 14.0;
                    let mut prev = (0.0f32, y0);
                    let segs = 12usize;
                    for s in 1..=segs {
                        let t = s as f32 / segs as f32;
                        let u = 1.0 - t;
                        let bx = wf * t;
                        let by = u * u * u * y0
                            + 3.0 * u * u * t * cy1
                            + 3.0 * u * t * t * cy2
                            + t * t * t * y0;
                        draw_line_aa(&mut img, prev.0, prev.1, bx, by, lw, col, alpha);
                        prev = (bx, by);
                    }
                    y += 10;
                }
            }
            TextureKind::Terrazzo => {
                let chips = [
                    [0xB8u8, 0xA9, 0x9A],
                    [0x8E, 0x9B, 0x97],
                    [0xC8, 0x8D, 0x74],
                    [0xA7, 0xB0, 0xB5],
                    [0xD6, 0xC8, 0xAF],
                ];
                for _ in 0..220 {
                    let cx = rng.next_f32() * wf;
                    let cy = rng.next_f32() * hf;
                    let size = 2.0 + rng.next_f32() * 6.0;
                    let chip_idx = (rng.next_f32() * chips.len() as f32) as usize % chips.len();
                    let p1 = (cx + size, cy + (rng.next_f32() - 0.5) * size);
                    let p2 = (cx + (rng.next_f32() - 0.5) * size, cy + size);
                    fill_triangle(&mut img, (cx, cy), p1, p2, chips[chip_idx], 0.42);
                }
            }
        }
    }

    // 3. Atmosphere overlays (6 presets)
    if let Some(atmo) = bg.atmosphere_kind {
        let max_dim = wf.max(hf);
        let min_dim = wf.min(hf);
        match atmo {
            AtmosphereKind::StarrySky => {
                overlay_radial_gradient(
                    &mut img,
                    wf * 0.32,
                    hf * 0.30,
                    20.0,
                    max_dim * 0.75,
                    &[
                        (0.0, [64.0, 108.0, 178.0, 0.24]),
                        (1.0, [12.0, 18.0, 32.0, 0.0]),
                    ],
                );
                for _ in 0..160 {
                    let x = rng.next_f32() * wf;
                    let y = rng.next_f32() * hf;
                    let radius = 0.6 + rng.next_f32() * 1.5;
                    let alpha = 0.25 + rng.next_f32() * 0.65;
                    fill_circle_aa(&mut img, x, y, radius, [235, 242, 255], alpha);
                }
            }
            AtmosphereKind::Candlelight => {
                overlay_radial_gradient(
                    &mut img,
                    wf * 0.5,
                    hf * 0.47,
                    10.0,
                    max_dim * 0.68,
                    &[
                        (0.0, [232.0, 152.0, 72.0, 0.32]),
                        (0.5, [130.0, 72.0, 34.0, 0.16]),
                        (1.0, [20.0, 14.0, 11.0, 0.55]),
                    ],
                );
            }
            AtmosphereKind::RainWindow => {
                for _ in 0..45 {
                    let bx = rng.next_f32() * wf;
                    let by = rng.next_f32() * hf;
                    let br = 8.0 + rng.next_f32() * 24.0;
                    let alpha = 0.04 + rng.next_f32() * 0.08;
                    fill_circle_aa(&mut img, bx, by, br, [150, 195, 225], alpha);
                }
                for _ in 0..55 {
                    let sx = rng.next_f32() * wf;
                    let sy = rng.next_f32() * hf;
                    let len = 18.0 + rng.next_f32() * 48.0;
                    draw_line_aa(
                        &mut img,
                        sx,
                        sy,
                        sx - 4.0,
                        sy + len,
                        1.1,
                        [195, 220, 240],
                        0.16,
                    );
                }
            }
            AtmosphereKind::Tundra => {
                let stops = [
                    (0.0f32, [54.0, 82.0, 74.0, 0.25]),
                    (0.55, [28.0, 42.0, 38.0, 0.10]),
                    (1.0, [12.0, 18.0, 16.0, 0.45]),
                ];
                let raw = img.as_mut();
                let row_bytes = (w as usize) * 4;
                raw.par_chunks_mut(row_bytes)
                    .enumerate()
                    .for_each(|(y, row)| {
                        let t = y as f32 / (hf - 1.0).max(1.0);
                        let c = sample_stops_rgba(&stops, t);
                        let a = c[3];
                        let inv = 1.0 - a;
                        for x in 0..(w as usize) {
                            let i = x * 4;
                            row[i] = (f32::from(row[i]) * inv + c[0] * a)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                            row[i + 1] = (f32::from(row[i + 1]) * inv + c[1] * a)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                            row[i + 2] = (f32::from(row[i + 2]) * inv + c[2] * a)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                        }
                    });
            }
            AtmosphereKind::Sunset => {
                overlay_radial_gradient(
                    &mut img,
                    wf * 0.5,
                    hf * 0.75,
                    15.0,
                    max_dim * 0.72,
                    &[
                        (0.0, [235.0, 132.0, 78.0, 0.42]),
                        (0.45, [148.0, 72.0, 86.0, 0.24]),
                        (1.0, [30.0, 22.0, 34.0, 0.0]),
                    ],
                );
            }
            AtmosphereKind::BlankSpace => {
                overlay_radial_gradient(
                    &mut img,
                    wf * 0.5,
                    hf * 0.47,
                    min_dim * 0.2,
                    max_dim * 0.8,
                    &[
                        (0.0, [255.0, 255.0, 255.0, 0.35]),
                        (1.0, [205.0, 200.0, 192.0, 0.22]),
                    ],
                );
            }
        }
    }

    // 4. Real separable Gaussian blur (0-16px)
    if blur_px >= 0.25 {
        img = apply_gaussian_blur(&img, blur_px);
    }

    // 5. Background dimming (0-60%)
    apply_dim_overlay(&mut img, dim_percent);

    img
}

/// Resize & center-crop (`cover` fit) a custom user image to `(width, height)`, then apply
/// real separable Gaussian blur (`0..=16` px) and dimming (`0..=60` %).
pub fn render_custom_background(
    width: u32,
    height: u32,
    src_img: &RgbaImage,
    dim_percent: f32,
    blur_px: f32,
) -> Result<RgbaImage> {
    let target_w = width.max(1);
    let target_h = height.max(1);
    let sw = src_img.width().max(1);
    let sh = src_img.height().max(1);

    // Compute cover-fit crop rectangle in source coordinates
    let src_aspect = sw as f64 / sh as f64;
    let dst_aspect = target_w as f64 / target_h as f64;
    let (crop_x, crop_y, crop_w, crop_h) = if src_aspect > dst_aspect {
        let cw = (sh as f64 * dst_aspect).round().max(1.0).min(sw as f64);
        let cx = ((sw as f64 - cw) * 0.5).max(0.0);
        (cx, 0.0, cw, sh as f64)
    } else {
        let ch = (sw as f64 / dst_aspect).round().max(1.0).min(sh as f64);
        let cy = ((sh as f64 - ch) * 0.5).max(0.0);
        (0.0, cy, sw as f64, ch)
    };

    let src_dyn = DynamicImage::ImageRgba8(src_img.clone());
    let mut dst_dyn = DynamicImage::new_rgba8(target_w, target_h);
    let mut resizer = Resizer::new();
    let resize_opts = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom))
        .crop(crop_x, crop_y, crop_w, crop_h);
    resizer
        .resize(&src_dyn, &mut dst_dyn, &resize_opts)
        .map_err(|e| YejianError::Image(format!("Custom background resize failed: {e}")))?;

    let mut out = dst_dyn.to_rgba8();
    if blur_px >= 0.25 {
        out = apply_gaussian_blur(&out, blur_px);
    }
    apply_dim_overlay(&mut out, dim_percent);
    Ok(out)
}

// ============================================================================
// Scene Composition, Soft Shadow, Thumbnail Grid, & Lossless Encoding
// ============================================================================

/// Draw a soft rectangular drop shadow into `scene` for a page placed at `(px, py, pw, ph)`.
#[allow(clippy::too_many_arguments)]
fn draw_soft_shadow(
    scene: &mut RgbaImage,
    px: u32,
    py: u32,
    pw: u32,
    ph: u32,
    radius: i32,
    offset_y: i32,
    max_alpha: f32,
) {
    let sw = scene.width() as i32;
    let sh = scene.height() as i32;
    let x0 = px as i32;
    let y0 = py as i32 + offset_y;
    let x1 = x0 + pw as i32;
    let y1 = y0 + ph as i32;

    let min_x = (x0 - radius).max(0);
    let max_x = (x1 + radius).min(sw);
    let min_y = (y0 - radius).max(0);
    let max_y = (y1 + radius).min(sh);
    let rf = radius.max(1) as f32;

    for y in min_y..max_y {
        let dy = if y < y0 {
            (y0 - y) as f32
        } else if y >= y1 {
            (y - y1 + 1) as f32
        } else {
            0.0
        };
        for x in min_x..max_x {
            // Skip interior of the actual page rect since page overwrites it
            if x >= px as i32 && x < (px + pw) as i32 && y >= py as i32 && y < (py + ph) as i32 {
                continue;
            }
            let dx = if x < x0 {
                (x0 - x) as f32
            } else if x >= x1 {
                (x - x1 + 1) as f32
            } else {
                0.0
            };
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < rf {
                let falloff = 1.0 - dist / rf;
                let a = max_alpha * falloff * falloff;
                blend_pixel(scene, x, y, [0, 0, 0], a);
            }
        }
    }
}

/// Blit `src` onto `dst` at `(ox, oy)` (opaque/alpha-composite).
fn blit_rgba(dst: &mut RgbaImage, src: &RgbaImage, ox: u32, oy: u32) {
    let max_w = src.width().min(dst.width().saturating_sub(ox));
    let max_h = src.height().min(dst.height().saturating_sub(oy));
    for y in 0..max_h {
        for x in 0..max_w {
            let p = src.get_pixel(x, y);
            if p[3] == 255 {
                dst.put_pixel(ox + x, oy + y, *p);
            } else if p[3] > 0 {
                blend_pixel(
                    dst,
                    (ox + x) as i32,
                    (oy + y) as i32,
                    [p[0], p[1], p[2]],
                    f32::from(p[3]) / 255.0,
                );
            }
        }
    }
}

/// Compose a themed PDF page centered on a Yejian reading background with a soft drop shadow.
pub fn compose_page_on_scene(
    page_img: &RgbaImage,
    bg: &BackgroundPreset,
    dim_percent: f32,
    blur_px: f32,
) -> RgbaImage {
    let pad_x = ((page_img.width() as f32 * 0.085).round() as u32).max(44);
    let pad_y = ((page_img.height() as f32 * 0.06).round() as u32).max(44);
    let scene_w = page_img.width() + pad_x * 2;
    let scene_h = page_img.height() + pad_y * 2;

    let mut scene = render_background(scene_w, scene_h, bg, dim_percent, blur_px);
    draw_soft_shadow(
        &mut scene,
        pad_x,
        pad_y,
        page_img.width(),
        page_img.height(),
        24,
        8,
        0.34,
    );
    blit_rgba(&mut scene, page_img, pad_x, pad_y);
    scene
}

/// Compose a multi-page thumbnail contact sheet on a reading background.
pub fn compose_thumbnail_grid(
    pages: &[(u32, RgbaImage)],
    columns: u32,
    bg: &BackgroundPreset,
) -> RgbaImage {
    let cols = columns.clamp(2, 4) as usize;
    if pages.is_empty() {
        return render_background(320, 200, bg, 0.0, 0.0);
    }

    let cell_w = pages.iter().map(|(_, im)| im.width()).max().unwrap_or(200);
    let cell_h = pages.iter().map(|(_, im)| im.height()).max().unwrap_or(280);
    let gap = 24u32;
    let pad = 32u32;
    let label_h = 26u32;
    let rows = pages.len().div_ceil(cols) as u32;

    let total_w = pad * 2 + (cols as u32) * cell_w + (cols as u32 - 1) * gap;
    let total_h = pad * 2 + rows * (cell_h + label_h) + rows.saturating_sub(1) * gap;

    let mut grid = render_background(total_w, total_h, bg, 0.0, 0.0);
    let label_rgb = if bg.polarity == Polarity::Dark {
        RgbColor::new(0xE2, 0xE5, 0xEC).as_array()
    } else {
        RgbColor::new(0x2C, 0x30, 0x38).as_array()
    };

    for (idx, (page_num, thumb)) in pages.iter().enumerate() {
        let col = (idx % cols) as u32;
        let row = (idx / cols) as u32;
        let x = pad + col * (cell_w + gap) + (cell_w - thumb.width()) / 2;
        let y = pad + row * (cell_h + label_h + gap);

        draw_soft_shadow(&mut grid, x, y, thumb.width(), thumb.height(), 10, 4, 0.28);
        blit_rgba(&mut grid, thumb, x, y);

        let label = format!("P.{page_num}");
        draw_mini_ascii_label(
            &mut grid,
            &label,
            x + thumb.width() / 2,
            y + thumb.height() + 8,
            label_rgb,
        );
    }

    grid
}

/// Crisp 5×7 bitmap font for thumbnail page badges (`0-9`, `P`, `.`) — zero external font deps.
fn draw_mini_ascii_label(
    img: &mut RgbaImage,
    text: &str,
    center_x: u32,
    top_y: u32,
    color: [u8; 3],
) {
    let scale = 2i32;
    let glyph_w = 6 * scale;
    let total_w = text.len() as i32 * glyph_w;
    let start_x = center_x as i32 - total_w / 2;

    for (ci, ch) in text.chars().enumerate() {
        let rows: [u8; 7] = match ch {
            'P' => [
                0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
            ],
            '.' => [
                0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100,
            ],
            '0' => [
                0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
            ],
            '1' => [
                0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
            ],
            '2' => [
                0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
            ],
            '3' => [
                0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
            ],
            '4' => [
                0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
            ],
            '5' => [
                0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
            ],
            '6' => [
                0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110,
            ],
            '7' => [
                0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
            ],
            '8' => [
                0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
            ],
            '9' => [
                0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110,
            ],
            _ => [0; 7],
        };
        let gx = start_x + ci as i32 * glyph_w;
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            blend_pixel(
                                img,
                                gx + rx * scale + sx,
                                top_y as i32 + ry as i32 * scale + sy,
                                color,
                                0.92,
                            );
                        }
                    }
                }
            }
        }
    }
}

/// Encode an `RgbaImage` as lossless PNG (default), high-quality JPEG, or lossless WebP.
/// Never silently downgrades PNG to lossy JPEG.
pub fn encode_image(img: &RgbaImage, format: ImageOutputFormat) -> Result<EncodedImage> {
    let mut bytes = Vec::new();
    let mut cursor = Cursor::new(&mut bytes);

    match format {
        ImageOutputFormat::Png => {
            let encoder = image::codecs::png::PngEncoder::new_with_quality(
                &mut cursor,
                image::codecs::png::CompressionType::Fast,
                image::codecs::png::FilterType::Adaptive,
            );
            image::ImageEncoder::write_image(
                encoder,
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| YejianError::Image(format!("PNG encode failed: {e}")))?;
        }
        ImageOutputFormat::Jpeg => {
            let rgb = DynamicImage::ImageRgba8(img.clone()).to_rgb8();
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cursor, 92);
            encoder
                .encode_image(&rgb)
                .map_err(|e| YejianError::Image(format!("JPEG encode failed: {e}")))?;
        }
        ImageOutputFormat::Webp => {
            DynamicImage::ImageRgba8(img.clone())
                .write_to(&mut cursor, ImageFormat::WebP)
                .map_err(|e| YejianError::Image(format!("WebP encode failed: {e}")))?;
        }
    }

    Ok(EncodedImage {
        bytes,
        format,
        mime_type: format.mime_type(),
        width: img.width(),
        height: img.height(),
    })
}

/// Width of the frosted backdrop copy that glass samples (upscaled bilinearly on the GPU).
pub const FROST_BACKDROP_WIDTH: u32 = 240;

/// Build the frosted copy of the scene backdrop that Liquid Glass samples: shrunk to
/// [`FROST_BACKDROP_WIDTH`], blurred (σ ≈ 3.2 px there, ~20 pt on screen) and saturated
/// ×1.35 like a CSS `backdrop-filter: blur() saturate()`.
pub fn make_frost_backdrop(src: &RgbaImage) -> RgbaImage {
    let (w, h) = src.dimensions();
    let tw = FROST_BACKDROP_WIDTH.min(w.max(1));
    let th = ((h as f32 / w.max(1) as f32) * tw as f32).round().max(1.0) as u32;
    let small = image::imageops::thumbnail(src, tw, th);
    let mut out = image::imageops::blur(&small, 3.2);
    for px in out.pixels_mut() {
        let [r, g, b, a] = px.0;
        let (rf, gf, bf) = (r as f32, g as f32, b as f32);
        let grey = 0.2126 * rf + 0.7152 * gf + 0.0722 * bf;
        let sat = |c: f32| (grey + (c - grey) * 1.35).clamp(0.0, 255.0) as u8;
        px.0 = [sat(rf), sat(gf), sat(bf), a.max(1)];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_average_matches_both_original_passes_for_every_channel_sum() {
        for radius in 0..=MAX_BLUR_PX {
            let average = BoxAverage::new(radius);
            let diameter = 2 * radius as u32 + 1;
            let inv = 1.0 / diameter as f32;
            for sum in 0..=255 * diameter {
                let horizontal = (sum as f32 * inv).round().clamp(0.0, 255.0) as u8;
                let vertical = ((sum + radius as u32) / diameter) as u8;
                let actual = average.rounded(sum);
                assert_eq!(actual, horizontal, "horizontal radius={radius} sum={sum}");
                assert_eq!(actual, vertical, "vertical radius={radius} sum={sum}");
            }
        }
    }

    #[test]
    fn owned_render_reuses_original_pixels_and_matches_all_filters() {
        let image = RgbaImage::from_fn(64, 40, |x, y| {
            image::Rgba([(3 * x) as u8, (5 * y) as u8, (x + y) as u8, (4 * x) as u8])
        });
        let rects = [PixelRect::new(7, 9, 42, 36)];
        let original = ThemeRenderOptions::new(
            crate::resolve_paper_ink(Some("original"), None, None).unwrap(),
        );
        let source = image.clone();
        let ptr = source.as_ptr();
        let returned = original.apply_owned(source, &rects, None);
        assert_eq!(returned.as_ptr(), ptr);
        assert_eq!(returned, image);
        for preset in crate::PAPER_INKS {
            let ink = crate::resolve_paper_ink(Some(preset.id), None, None).unwrap();
            for (contrast, gamma, sharpen) in [
                (1.0, 1.0, 0.0),
                (1.0, 1.0, 0.7),
                (1.0, 1.0, 0.001),
                (1.2, 0.8, 0.0),
                (0.9, 1.3, 0.3),
            ] {
                let opts = ThemeRenderOptions {
                    contrast,
                    gamma,
                    sharpen,
                    ..ThemeRenderOptions::new(ink.clone())
                };
                assert_eq!(
                    opts.apply_owned(image.clone(), &rects, None),
                    apply_theme_to_image(&image, &opts, &rects),
                    "theme {}: {contrast}, {gamma}, {sharpen}",
                    preset.id,
                );
            }
        }
    }

    #[test]
    fn build_duotone_lut_matches_reference_dark_and_light_tables() {
        let luts = color_luts();
        let cases = [
            // Dark theme paper/ink linear RGB
            ([0.015_f32, 0.018, 0.025], [0.78_f32, 0.75, 0.68]),
            // Light sepia paper/ink linear RGB
            ([0.89_f32, 0.82, 0.67], [0.04_f32, 0.03, 0.02]),
            // Extreme black/white endpoints
            ([0.0_f32, 0.0, 0.0], [1.0_f32, 1.0, 1.0]),
        ];

        for (paper_lin, ink_lin) in cases {
            let dr = ink_lin[0] - paper_lin[0];
            let dg = ink_lin[1] - paper_lin[1];
            let db = ink_lin[2] - paper_lin[2];

            // Reference dark LUT
            let mut expected_dark = [[0u8; 3]; 256];
            for (inv_idx, slot) in expected_dark.iter_mut().enumerate() {
                let t = luts.s2l[inv_idx];
                let lr = (paper_lin[0] + dr * t).clamp(0.0, 1.0);
                let lg = (paper_lin[1] + dg * t).clamp(0.0, 1.0);
                let lb = (paper_lin[2] + db * t).clamp(0.0, 1.0);
                *slot = [
                    luts.l2s[((lr * 4095.0).round() as usize).min(4095)],
                    luts.l2s[((lg * 4095.0).round() as usize).min(4095)],
                    luts.l2s[((lb * 4095.0).round() as usize).min(4095)],
                ];
            }
            let actual_dark =
                build_duotone_lut(paper_lin, ink_lin, luts, |inv_idx| luts.s2l[inv_idx]);
            assert_eq!(actual_dark, expected_dark);

            // Reference light gray LUT
            let mut expected_light = [[0u8; 3]; 256];
            for (v, slot) in expected_light.iter_mut().enumerate() {
                let s = luts.s2l[v];
                let lum_lin = 0.2126 * s + 0.7152 * s + 0.0722 * s;
                let t = (1.0 - lum_lin).clamp(0.0, 1.0);
                let lr = (paper_lin[0] + dr * t).clamp(0.0, 1.0);
                let lg = (paper_lin[1] + dg * t).clamp(0.0, 1.0);
                let lb = (paper_lin[2] + db * t).clamp(0.0, 1.0);
                *slot = [
                    luts.l2s[((lr * 4095.0).round() as usize).min(4095)],
                    luts.l2s[((lg * 4095.0).round() as usize).min(4095)],
                    luts.l2s[((lb * 4095.0).round() as usize).min(4095)],
                ];
            }
            let actual_light = build_duotone_lut(paper_lin, ink_lin, luts, |v| {
                let s = luts.s2l[v];
                let lum_lin = 0.2126 * s + 0.7152 * s + 0.0722 * s;
                (1.0 - lum_lin).clamp(0.0, 1.0)
            });
            assert_eq!(actual_light, expected_light);
        }
    }
}
