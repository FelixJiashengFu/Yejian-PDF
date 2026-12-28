//! Comprehensive unit & integration test suite for `yejian-core`.

use std::fs;
use std::path::PathBuf;

use image::{Rgba, RgbaImage};
use tempfile::TempDir;
use yejian_core::*;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn sample_pdf_path() -> PathBuf {
    repo_root()
        .join("mcp")
        .join("assets")
        .join("sample-yejian.pdf")
}

// ============================================================================
// 1. Presets & Product Metadata Parity
// ============================================================================

#[test]
fn presets_exact_24_x_15_parity() {
    assert_eq!(BACKGROUNDS.len(), 24);
    assert_eq!(PAPER_INKS.len(), 15);
    assert_eq!(PRESET_COMBINATIONS_COUNT, 360);

    // 4 groups × 6 each
    assert_eq!(
        filter_backgrounds(Some(BackgroundGroup::Solid), None).len(),
        6
    );
    assert_eq!(
        filter_backgrounds(Some(BackgroundGroup::Gradient), None).len(),
        6
    );
    assert_eq!(
        filter_backgrounds(Some(BackgroundGroup::Texture), None).len(),
        6
    );
    assert_eq!(
        filter_backgrounds(Some(BackgroundGroup::Atmosphere), None).len(),
        6
    );

    // Paper-ink mode distribution: 1 original, 1 night_color, 13 duotone
    assert_eq!(
        PAPER_INKS
            .iter()
            .filter(|p| p.mode == PaperInkMode::Original)
            .count(),
        1
    );
    assert_eq!(
        PAPER_INKS
            .iter()
            .filter(|p| p.mode == PaperInkMode::NightColor)
            .count(),
        1
    );
    assert_eq!(
        PAPER_INKS
            .iter()
            .filter(|p| p.mode == PaperInkMode::Duotone)
            .count(),
        13
    );

    // Background resolver parity
    assert_eq!(resolve_background(None).unwrap().unwrap().id, "rice_paper");
    assert!(resolve_background(Some("")).unwrap().is_none());
    assert!(resolve_background(Some("NONE")).unwrap().is_none());
    assert_eq!(
        resolve_background(Some("星空")).unwrap().unwrap().id,
        "starry_sky"
    );
    assert_eq!(
        resolve_background(Some("Distant Mountain"))
            .unwrap()
            .unwrap()
            .id,
        "distant_mountain"
    );
    assert_eq!(
        resolve_background(Some("wood-desk")).unwrap().unwrap().id,
        "wood_desk"
    );
    assert!(resolve_background(Some("not_a_background")).is_err());

    // Paper-ink resolver parity
    assert_eq!(resolve_paper_ink(None, None, None).unwrap().id, "original");
    assert_eq!(
        resolve_paper_ink(Some("夜间彩色"), None, None)
            .unwrap()
            .mode,
        PaperInkMode::NightColor
    );
    assert_eq!(
        resolve_paper_ink(Some("Eye Care"), None, None).unwrap().id,
        "eye_care"
    );
    let custom = resolve_paper_ink(Some("custom"), Some("#abc"), Some("123456")).unwrap();
    assert!(custom.is_custom);
    assert_eq!(custom.paper.hex, "#AABBCC");
    assert_eq!(custom.ink.hex, "#123456");
    assert_eq!(custom.polarity, Polarity::Light);
    assert!(resolve_paper_ink(Some("nonexistent"), None, None).is_err());

    // Recommendations
    assert_eq!(recommend_themes(None).len(), 6);
    let night_recs = recommend_themes(Some("夜间"));
    assert!(night_recs.iter().any(|r| r.background_id == "starry_sky"));
}

#[test]
fn product_metadata_and_release_checksums() {
    assert_eq!(RELEASE_ASSETS.len(), 5);
    assert_eq!(
        RELEASE_ASSETS[0].sha256,
        "cfb274eff896809e6ea36e5c4220ff1edfdc857d5b9600d6bd89221f30d02f74"
    );
    assert_eq!(
        RELEASE_ASSETS[1].sha256,
        "c52eb557ed163938ba976731db411008604e18c97345403331b70e10a1c6a5f6"
    );
    assert!(KEYBOARD_SHORTCUTS.len() >= 9);

    let root = repo_root();
    let doc = read_product_doc(DocKey::Checksums, Some(&root));
    assert_eq!(doc.source, "repository");
    assert!(doc.content.contains("Yejian-PDF-1.1.0-mac-universal.dmg"));

    let fallback = read_product_doc(DocKey::Readme, None);
    assert_eq!(fallback.source, "embedded");
    assert_eq!(
        fallback.content,
        fs::read_to_string(root.join("README.md")).unwrap()
    );

    let srt = root
        .join("media")
        .join("Yejian-PDF-1.1.0-introduction-zh-CN.srt");
    if srt.exists() {
        let ver = verify_release_asset(&srt).unwrap();
        assert_eq!(ver.file_name, "Yejian-PDF-1.1.0-introduction-zh-CN.srt");
        assert_eq!(ver.actual_sha256.len(), 64);
        assert!(verify_file_sha256(&srt, &ver.actual_sha256).unwrap());
    }
}

// ============================================================================
// 2. Theme Engine, Smart Image Preservation, Blur, Sharpen & 24 Backgrounds
// ============================================================================

#[test]
fn theme_smart_image_preservation_and_clarity_controls() {
    // Construct a synthetic 120x80 page:
    // - White background (255,255,255)
    // - Black text block at x=10..30, y=10..30
    // - Colorful RGB figure inside image rect [60, 10, 110, 70]
    let mut img = RgbaImage::from_pixel(120, 80, Rgba([255, 255, 255, 255]));
    for y in 10..30 {
        for x in 10..30 {
            img.put_pixel(x, y, Rgba([0, 0, 0, 255]));
        }
    }
    for y in 10..70 {
        for x in 60..110 {
            img.put_pixel(x, y, Rgba([220, 40, 45, 255]));
        }
    }
    let rects = vec![PixelRect::new(60, 10, 110, 70)];
    let night = resolve_paper_ink(Some("night"), None, None).unwrap();

    // Classic duotone recolors the red image into monochrome slate
    let mut classic_opts = ThemeRenderOptions::new(night.clone());
    classic_opts.preserve_images = false;
    let classic = apply_theme_to_image(&img, &classic_opts, &rects);
    let classic_fig = classic.get_pixel(85, 40);
    let classic_chroma = classic_fig[0].max(classic_fig[1]).max(classic_fig[2])
        - classic_fig[0].min(classic_fig[1]).min(classic_fig[2]);
    assert!(
        classic_chroma < 20,
        "classic duotone should be nearly monochrome"
    );

    // Smart image-preserving dark mode keeps the figure vividly red while dark-theming paper & text!
    let mut smart_opts = ThemeRenderOptions::new(night.clone());
    smart_opts.contrast = 1.15;
    smart_opts.gamma = 0.95;
    smart_opts.sharpen = 0.4;
    let smart = apply_theme_to_image(&img, &smart_opts, &rects);

    let bg_px = smart.get_pixel(2, 2);
    assert!(
        bg_px[0] < 40 && bg_px[1] < 40 && bg_px[2] < 50,
        "paper should be dark: {bg_px:?}"
    );
    let txt_px = smart.get_pixel(20, 20);
    assert!(
        txt_px[0] > 180 && txt_px[1] > 180 && txt_px[2] > 180,
        "ink should be light: {txt_px:?}"
    );
    let smart_fig = smart.get_pixel(85, 40);
    assert!(
        smart_fig[0] > 170 && smart_fig[1] < 60 && smart_fig[2] < 60,
        "embedded red figure must preserve vivid hue in smart dark mode: {smart_fig:?}"
    );

    // Night Color preserves hue via true HSL lightness inversion (red stays reddish, NOT cyan!)
    let night_color = resolve_paper_ink(Some("night_color"), None, None).unwrap();
    let mut nc_opts = ThemeRenderOptions::new(night_color);
    nc_opts.preserve_images = false;
    let nc = apply_theme_to_image(&img, &nc_opts, &[]);
    let nc_fig = nc.get_pixel(85, 40);
    assert!(
        nc_fig[0] > nc_fig[1] + 40 && nc_fig[0] > nc_fig[2] + 40,
        "HSL night_color must preserve red hue (no 180° RGB invert): {nc_fig:?}"
    );
}

#[test]
fn theme_optimized_matches_scalar_reference_exact_rgba() {
    fn srgb_to_lin(v: f32) -> f32 {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }

    fn lin_to_srgb(v: f32) -> f32 {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.0031308 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    }

    fn ref_feathered_mask(w: u32, h: u32, image_rects: &[PixelRect]) -> Vec<u8> {
        let len = (w as usize) * (h as usize);
        let mut mask = vec![0u8; len];
        if image_rects.is_empty() || w == 0 || h == 0 {
            return mask;
        }
        for r in image_rects {
            let x0 = r.x0.min(w);
            let x1 = r.x1.min(w);
            let y0 = r.y0.min(h);
            let y1 = r.y1.min(h);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            for y in y0..y1 {
                let row = (y as usize) * (w as usize);
                mask[row + x0 as usize..row + x1 as usize].fill(255);
            }
        }
        let radius = 2i32;
        let denom = (2 * radius + 1) as u32;
        let w_i = w as i32;
        let h_i = h as i32;
        let mut tmp = vec![0u8; len];
        for y in 0..h_i {
            let row = (y as usize) * (w as usize);
            let mut acc: u32 = 0;
            for dx in -radius..=radius {
                let sx = dx.clamp(0, w_i - 1) as usize;
                acc += u32::from(mask[row + sx]);
            }
            for x in 0..w_i {
                tmp[row + x as usize] = (acc / denom) as u8;
                let add_x = (x + radius + 1).clamp(0, w_i - 1) as usize;
                let rem_x = (x - radius).clamp(0, w_i - 1) as usize;
                acc = acc + u32::from(mask[row + add_x]) - u32::from(mask[row + rem_x]);
            }
        }
        for x in 0..w_i {
            let xu = x as usize;
            let mut acc: u32 = 0;
            for dy in -radius..=radius {
                let sy = dy.clamp(0, h_i - 1) as usize;
                acc += u32::from(tmp[sy * (w as usize) + xu]);
            }
            for y in 0..h_i {
                mask[(y as usize) * (w as usize) + xu] = (acc / denom) as u8;
                let add_y = (y + radius + 1).clamp(0, h_i - 1) as usize;
                let rem_y = (y - radius).clamp(0, h_i - 1) as usize;
                acc = acc + u32::from(tmp[add_y * (w as usize) + xu])
                    - u32::from(tmp[rem_y * (w as usize) + xu]);
            }
        }
        mask
    }

    fn ref_apply_theme(
        src: &RgbaImage,
        options: &ThemeRenderOptions,
        image_rects: &[PixelRect],
    ) -> RgbaImage {
        let opts = options.clamped();
        let w = src.width();
        let h = src.height();
        if w == 0 || h == 0 {
            return src.clone();
        }
        let mut s2l = [0.0f32; 256];
        for (i, slot) in s2l.iter_mut().enumerate() {
            *slot = srgb_to_lin(i as f32 / 255.0);
        }
        let mut l2s = [0u8; 4096];
        for (i, slot) in l2s.iter_mut().enumerate() {
            *slot = (lin_to_srgb(i as f32 / 4095.0) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
        let needs_tone = (opts.contrast - 1.0).abs() > 1e-4 || (opts.gamma - 1.0).abs() > 1e-4;
        let mut tone_lut = [0u8; 256];
        for (i, slot) in tone_lut.iter_mut().enumerate() {
            let x = (i as f32 / 255.0).powf(opts.gamma);
            let y = ((x - 0.5) * opts.contrast + 0.5).clamp(0.0, 1.0);
            *slot = (y * 255.0).round() as u8;
        }
        let paper = opts.paper_ink.paper.rgb.as_array();
        let ink = opts.paper_ink.ink.rgb.as_array();
        let paper_lin = [
            s2l[paper[0] as usize],
            s2l[paper[1] as usize],
            s2l[paper[2] as usize],
        ];
        let ink_lin = [
            s2l[ink[0] as usize],
            s2l[ink[1] as usize],
            s2l[ink[2] as usize],
        ];
        let paper_l = 0.2126 * paper_lin[0] + 0.7152 * paper_lin[1] + 0.0722 * paper_lin[2];
        let is_dark = paper_l < 0.22 || opts.paper_ink.polarity == Polarity::Dark;
        let use_mask = opts.preserve_images
            && opts.paper_ink.mode != PaperInkMode::Original
            && !image_rects.is_empty();
        let img_mask = if use_mask {
            ref_feathered_mask(w, h, image_rects)
        } else {
            Vec::new()
        };

        if opts.paper_ink.mode == PaperInkMode::Original && !needs_tone {
            return src.clone();
        }
        let mut out = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let p = src.get_pixel(x, y);
                let a = p[3];
                if a == 0 {
                    out.put_pixel(x, y, *p);
                    continue;
                }
                let (orig_r, orig_g, orig_b) = (p[0], p[1], p[2]);
                let r_u8 = if needs_tone {
                    tone_lut[orig_r as usize]
                } else {
                    orig_r
                };
                let g_u8 = if needs_tone {
                    tone_lut[orig_g as usize]
                } else {
                    orig_g
                };
                let b_u8 = if needs_tone {
                    tone_lut[orig_b as usize]
                } else {
                    orig_b
                };

                if opts.paper_ink.mode == PaperInkMode::Original {
                    out.put_pixel(x, y, Rgba([r_u8, g_u8, b_u8, a]));
                    continue;
                }

                let (tr, tg, tb) = match opts.paper_ink.mode {
                    PaperInkMode::Original => (r_u8, g_u8, b_u8),
                    PaperInkMode::NightColor => {
                        let (hh, ss, ll) = theme::rgb_to_hsl(r_u8, g_u8, b_u8);
                        let target_l = 0.085 + (1.0 - ll) * 0.82;
                        let target_s = (ss * 0.88).min(1.0);
                        let [nr, ng, nb] = theme::hsl_to_rgb(hh, target_s, target_l);
                        (nr, ng, nb)
                    }
                    PaperInkMode::Duotone => {
                        let t = if is_dark {
                            let lum_srgb = (0.2126 * f32::from(r_u8)
                                + 0.7152 * f32::from(g_u8)
                                + 0.0722 * f32::from(b_u8))
                                / 255.0;
                            let inv_idx =
                                ((1.0 - lum_srgb).clamp(0.0, 1.0) * 255.0).round() as usize;
                            s2l[inv_idx.min(255)]
                        } else {
                            let lum_lin = 0.2126 * s2l[r_u8 as usize]
                                + 0.7152 * s2l[g_u8 as usize]
                                + 0.0722 * s2l[b_u8 as usize];
                            (1.0 - lum_lin).clamp(0.0, 1.0)
                        };
                        let lr = (paper_lin[0] + (ink_lin[0] - paper_lin[0]) * t).clamp(0.0, 1.0);
                        let lg = (paper_lin[1] + (ink_lin[1] - paper_lin[1]) * t).clamp(0.0, 1.0);
                        let lb = (paper_lin[2] + (ink_lin[2] - paper_lin[2]) * t).clamp(0.0, 1.0);
                        let base_r = l2s[((lr * 4095.0).round() as usize).min(4095)];
                        let base_g = l2s[((lg * 4095.0).round() as usize).min(4095)];
                        let base_b = l2s[((lb * 4095.0).round() as usize).min(4095)];
                        if opts.preserve_images {
                            let max_c = r_u8.max(g_u8).max(b_u8);
                            let min_c = r_u8.min(g_u8).min(b_u8);
                            let chroma = max_c - min_c;
                            if chroma < 16 {
                                (base_r, base_g, base_b)
                            } else {
                                let rf = f32::from(r_u8) / 255.0;
                                let gf = f32::from(g_u8) / 255.0;
                                let bf = f32::from(b_u8) / 255.0;
                                let lum_srgb = 0.2126 * rf + 0.7152 * gf + 0.0722 * bf;
                                let sat_weight =
                                    ((f32::from(chroma) - 16.0) / 46.0).clamp(0.0, 1.0);
                                let target_lum = if is_dark {
                                    (0.20 + (1.0 - lum_srgb) * 0.72).clamp(0.22, 0.92)
                                } else {
                                    lum_srgb
                                };
                                let dl = target_lum - lum_srgb;
                                let cr = (rf + dl).clamp(0.0, 1.0) * 255.0;
                                let cg = (gf + dl).clamp(0.0, 1.0) * 255.0;
                                let cb = (bf + dl).clamp(0.0, 1.0) * 255.0;
                                (
                                    (f32::from(base_r) * (1.0 - sat_weight) + cr * sat_weight)
                                        .round()
                                        .clamp(0.0, 255.0)
                                        as u8,
                                    (f32::from(base_g) * (1.0 - sat_weight) + cg * sat_weight)
                                        .round()
                                        .clamp(0.0, 255.0)
                                        as u8,
                                    (f32::from(base_b) * (1.0 - sat_weight) + cb * sat_weight)
                                        .round()
                                        .clamp(0.0, 255.0)
                                        as u8,
                                )
                            }
                        } else {
                            (base_r, base_g, base_b)
                        }
                    }
                };

                let img_w_u8 = if use_mask {
                    img_mask[(y as usize) * (w as usize) + (x as usize)]
                } else {
                    0
                };
                let (or, og, ob) = if img_w_u8 == 0 {
                    (tr, tg, tb)
                } else {
                    let (ir, ig, ib) = if is_dark {
                        let dr = ((u16::from(orig_r) * 230) >> 8) as u8;
                        let dg = ((u16::from(orig_g) * 230) >> 8) as u8;
                        let db = ((u16::from(orig_b) * 230) >> 8) as u8;
                        if opts.smart_diagram_adaptive {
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
                        let hr = ((u32::from(orig_r) * (192 + (u32::from(paper[0]) >> 2))) >> 8)
                            .min(255) as u8;
                        let hg = ((u32::from(orig_g) * (192 + (u32::from(paper[1]) >> 2))) >> 8)
                            .min(255) as u8;
                        let hb = ((u32::from(orig_b) * (192 + (u32::from(paper[2]) >> 2))) >> 8)
                            .min(255) as u8;
                        (hr, hg, hb)
                    };
                    if img_w_u8 == 255 {
                        (ir, ig, ib)
                    } else {
                        let fw = u16::from(img_w_u8);
                        let inv = 255 - fw;
                        (
                            ((u16::from(tr) * inv + u16::from(ir) * fw) / 255) as u8,
                            ((u16::from(tg) * inv + u16::from(ig) * fw) / 255) as u8,
                            ((u16::from(tb) * inv + u16::from(ib) * fw) / 255) as u8,
                        )
                    }
                };
                out.put_pixel(x, y, Rgba([or, og, ob, a]));
            }
        }
        out
    }

    // Build a 64x64 test image covering all 256 grayscale values, low/high chroma,
    // near-white diagram margins, semi-transparent, and alpha == 0 pixels.
    let mut img = RgbaImage::new(64, 64);
    for y in 0..64u32 {
        for x in 0..64u32 {
            let idx = (y * 64 + x) as usize;
            let px = if idx < 256 {
                let v = idx as u8;
                Rgba([v, v, v, 255])
            } else if idx.is_multiple_of(17) {
                // Transparent pixel with non-zero RGB payload
                Rgba([(x * 3) as u8, (y * 5) as u8, 123, 0])
            } else if idx.is_multiple_of(13) {
                // Near-white low-chroma pixel for smart_diagram_adaptive
                let base = 236 + (idx % 18) as u8;
                Rgba([base, base.saturating_sub(4), base.saturating_sub(8), 255])
            } else if idx.is_multiple_of(11) {
                // Low-chroma pixel (chroma < 16)
                let base = ((x * 4) % 240) as u8;
                Rgba([base, base.saturating_add(5), base.saturating_add(10), 200])
            } else {
                // Diverse chromatic pixels
                let r = ((x * 7 + y * 3) & 255) as u8;
                let g = ((x * 13 + y * 11 + 40) & 255) as u8;
                let b = ((x * 5 + y * 17 + 90) & 255) as u8;
                Rgba([r, g, b, 255])
            };
            img.put_pixel(x, y, px);
        }
    }

    let rect_sets: Vec<Vec<PixelRect>> = vec![
        vec![],
        // Out-of-bounds and degenerate rects
        vec![
            PixelRect::new(100, 100, 120, 120),
            PixelRect::new(10, 10, 10, 20),
            PixelRect::new(20, 10, 10, 20),
        ],
        // Border-touching and overlapping interior rects
        vec![
            PixelRect::new(0, 0, 12, 10),
            PixelRect::new(54, 56, 64, 64),
            PixelRect::new(18, 18, 42, 46),
            PixelRect::new(36, 30, 50, 52),
        ],
    ];

    let theme_ids = ["original", "night_color", "black_gold", "eye_care"];
    let tone_pairs = [(1.0f32, 1.0f32), (1.25f32, 0.85f32)];

    for theme_id in theme_ids {
        let paper_ink = resolve_paper_ink(Some(theme_id), None, None).unwrap();
        for &(contrast, gamma) in &tone_pairs {
            for &preserve_images in &[false, true] {
                for &smart_diagram_adaptive in &[false, true] {
                    let opts = ThemeRenderOptions {
                        paper_ink: paper_ink.clone(),
                        preserve_images,
                        smart_diagram_adaptive,
                        contrast,
                        gamma,
                        sharpen: 0.0,
                    };
                    for rects in &rect_sets {
                        let actual = apply_theme_to_image(&img, &opts, rects);
                        let expected = ref_apply_theme(&img, &opts, rects);
                        assert_eq!(
                            actual.as_raw(),
                            expected.as_raw(),
                            "mismatch for theme={theme_id} contrast={contrast} gamma={gamma} \
                             preserve={preserve_images} adaptive={smart_diagram_adaptive} rects={rects:?}"
                        );
                    }
                }
            }
        }
    }

    // Exercise 1x1 and 2x3 border clamping edge cases
    for (tw, th) in [(1u32, 1u32), (2u32, 3u32)] {
        let tiny = RgbaImage::from_fn(tw, th, |x, y| {
            Rgba([(x * 80 + 40) as u8, (y * 60 + 20) as u8, 200, 255])
        });
        let rects = vec![PixelRect::new(0, 0, tw, th)];
        let opts =
            ThemeRenderOptions::new(resolve_paper_ink(Some("black_gold"), None, None).unwrap());
        assert_eq!(
            apply_theme_to_image(&tiny, &opts, &rects).as_raw(),
            ref_apply_theme(&tiny, &opts, &rects).as_raw()
        );
    }

    // Exercise parallel rayon paths (>= 262_144 pixels) for both pixel loop and mask feathering
    let large = RgbaImage::from_fn(600, 500, |x, y| {
        if (x + y) % 5 == 0 {
            let v = ((x + y) & 255) as u8;
            Rgba([v, v, v, 255])
        } else if (x * 3 + y) % 29 == 0 {
            Rgba([245, 242, 240, 255])
        } else {
            Rgba([((x * 3) & 255) as u8, ((y * 5) & 255) as u8, 140, 255])
        }
    });
    let large_rects = vec![PixelRect::new(10, 10, 590, 490)];
    for theme_id in ["black_gold", "eye_care", "night_color"] {
        let mut opts =
            ThemeRenderOptions::new(resolve_paper_ink(Some(theme_id), None, None).unwrap());
        opts.smart_diagram_adaptive = true;
        opts.contrast = 1.15;
        let actual = apply_theme_to_image(&large, &opts, &large_rects);
        let expected = ref_apply_theme(&large, &opts, &large_rects);
        assert_eq!(
            actual.as_raw(),
            expected.as_raw(),
            "parallel mismatch for theme={theme_id}"
        );
    }
}

#[test]
fn real_gaussian_blur_and_all_24_backgrounds() {
    // Step edge image: left half black, right half white
    let mut edge = RgbaImage::new(64, 32);
    for y in 0..32 {
        for x in 0..64 {
            let v = if x < 32 { 0 } else { 255 };
            edge.put_pixel(x, y, Rgba([v, v, v, 255]));
        }
    }
    let blurred = apply_gaussian_blur(&edge, 6.0);
    let mid_left = blurred.get_pixel(30, 16)[0];
    let mid_right = blurred.get_pixel(33, 16)[0];
    assert!(
        mid_left > 20 && mid_left < 180 && mid_right > 100 && mid_right < 245,
        "real Gaussian blur must produce smooth transition across edge: left={mid_left}, right={mid_right}"
    );

    // Vertical step edge: top half black, bottom half white (exercises box_blur_v)
    let mut v_edge = RgbaImage::new(37, 63);
    for y in 0..63 {
        for x in 0..37 {
            let v = if y < 31 { 0 } else { 255 };
            v_edge.put_pixel(x, y, Rgba([v, v, v, 210]));
        }
    }
    let v_blurred = apply_gaussian_blur(&v_edge, 6.0);
    let top_near = v_blurred.get_pixel(18, 29)[0];
    let bot_near = v_blurred.get_pixel(18, 33)[0];
    assert!(
        top_near > 20 && top_near < 180 && bot_near > 100 && bot_near < 245,
        "vertical Gaussian blur must smooth across vertical step edge: top={top_near}, bot={bot_near}"
    );
    assert_eq!(
        v_blurred.get_pixel(18, 29)[3],
        210,
        "constant alpha must be preserved across Gaussian blur"
    );

    // Render all 24 backgrounds cleanly
    for bg in BACKGROUNDS {
        let rendered = render_background(160, 120, bg, 10.0, 2.0);
        assert_eq!(rendered.dimensions(), (160, 120));
    }

    // Custom image background cover-resize + blur + dim
    let custom = render_custom_background(200, 120, &edge, 20.0, 4.0).unwrap();
    assert_eq!(custom.dimensions(), (200, 120));
    let _pol = suggest_ui_polarity_for_image(&custom);
}

// ============================================================================
// 3. PDFium Backend, Hayro Fallback, 6x Tiled Zoom, Outline, Links & Search
// ============================================================================

#[test]
fn pdfium_sample_pdf_render_text_search_and_html_export() {
    let engine =
        PdfEngine::pdfium_only().expect("fetch PDFium with the platform script before testing");
    assert_eq!(engine.backend_kind(), BackendKind::Pdfium);
    assert_eq!(engine.backend_name(), "pdfium");

    let doc = engine.open_file(&sample_pdf_path(), None).unwrap();
    assert_eq!(doc.page_count(), 3);
    let sz = doc.page_size_pt(1).unwrap();
    assert!(sz.width > 100.0 && sz.height > 100.0);

    // Render HiDPI 2x + rotation 90°
    let bmp_0 = doc
        .render_page(&RenderPageRequest::at_scale(1, 2.0))
        .unwrap();
    assert_eq!(bmp_0.backend, BackendKind::Pdfium);
    assert!(bmp_0.width > 900);

    let bmp_90 = doc
        .render_page(&RenderPageRequest::at_scale(1, 2.0).with_rotation(PageRotation::Deg90))
        .unwrap();
    assert_eq!(bmp_90.width, bmp_0.height);
    assert_eq!(bmp_90.height, bmp_0.width);

    // Lossless PNG encode
    let png = encode_image(&bmp_0.image, ImageOutputFormat::Png).unwrap();
    assert_eq!(png.mime_type, "image/png");
    assert_eq!(&png.bytes[0..8], b"\x89PNG\r\n\x1a\n");

    // Text extraction + exact char/word bboxes
    let p1_text = doc.extract_page_text(1).unwrap();
    assert!(!p1_text.text.trim().is_empty());
    assert!(!p1_text.chars.is_empty());
    assert!(!p1_text.words.is_empty());

    // Literal & regex search with highlight rects
    let search_res = search_document(&doc, &SearchOptions::literal("yejian")).unwrap();
    assert!(search_res.total_matches >= 1);
    let first_hit = &search_res.matches[0];
    assert!(!first_hit.snippets.is_empty());
    assert!(!first_hit.highlights.is_empty());
    for h in &first_hit.highlights {
        assert!(h.rect_norm.width > 0.0 && h.rect_norm.height > 0.0);
        assert!(h.rect_norm.x >= 0.0 && h.rect_norm.x <= 1.0);
    }

    let regex_res = search_document(&doc, &SearchOptions::regex_query(r"Yejian\s+PDF")).unwrap();
    assert!(regex_res.is_regex);
    assert!(regex_res.total_matches >= 1);

    assert!(matches!(
        search_document(&doc, &SearchOptions::regex_query("[unclosed")),
        Err(YejianError::InvalidRegex { .. })
    ));

    // Offline interactive HTML export: lossless PNG, zero external URLs, no max-width clamp
    let exported = export_interactive_reader_html(&doc, &HtmlExportOptions::default()).unwrap();
    assert_eq!(exported.pages_exported, 3);
    assert!(exported.html.contains("data:image/png;base64,"));
    assert!(!exported.html.contains("<script src="));
    assert!(!exported.html.contains("<link href="));
    assert!(!exported.html.contains("max-width: 100%"));
    assert!(exported.html.contains("starry_sky"));
    assert!(exported.html.contains("night_color"));
}

#[test]
fn pdfium_sample_tiled_6x_outline_links_images_and_smart_theme() {
    let engine = PdfEngine::pdfium_only().unwrap();
    let doc = engine.open_file(&sample_pdf_path(), None).unwrap();

    // Outline / TOC tree
    let outline = doc.outline().unwrap();
    let flat = flatten_outline(&outline, 10);
    let destinations: Vec<_> = flat.iter().filter_map(|item| item.page).collect();
    assert_eq!(destinations, [1, 2, 3]);

    assert!(
        doc.page_links(1)
            .unwrap()
            .iter()
            .any(|link| { link.target == LinkTarget::InternalPage(3) })
    );

    // High-res page render exceeding old 2000px cap (4x = ~2381x3163)
    let hi = doc
        .render_page(&RenderPageRequest::at_scale(1, 4.0))
        .unwrap();
    assert!(
        hi.width > 2200 && hi.height > 3000,
        "must NOT clamp at 2000px: got {}x{}",
        hi.width,
        hi.height
    );

    // 6x (432 DPI) tiled zoom render (1024x1024 viewport tile)
    let tile_req = RenderTileRequest::new(1, 6.0, 300, 500, 1024, 1024);
    let tile = doc.render_tile(&tile_req).unwrap();
    assert_eq!((tile.width, tile.height), (1024, 1024));
    assert!(tile.full_width > 3400 && tile.full_height > 4600);
    // Verify tile actually contains non-white rendered text/ink pixels
    let ink_pixels = tile
        .image
        .pixels()
        .filter(|p| p[0] < 200 || p[1] < 200 || p[2] < 200)
        .count();
    assert!(
        ink_pixels > 500,
        "6x tile must contain crisp rendered text, ink_pixels={ink_pixels}"
    );

    // Rotated 90° tiled render
    let tile_90 = doc
        .render_tile(
            &RenderTileRequest::new(1, 6.0, 200, 200, 512, 512).with_rotation(PageRotation::Deg90),
        )
        .unwrap();
    assert_eq!((tile_90.width, tile_90.height), (512, 512));
    assert_eq!(tile_90.full_width, tile.full_height);
    assert_eq!(tile_90.full_height, tile.full_width);

    // Compare paper and the first color patch inside the detected raster strip.
    let bmp = doc
        .render_page(&RenderPageRequest::at_scale(3, 2.0))
        .unwrap();
    assert_eq!(bmp.image_rects.len(), 1);
    let image_rect = bmp.image_rects[0];
    let red_x = image_rect.x0 + image_rect.width() / 8;
    let red_y = image_rect.y0 + image_rect.height() / 2;
    let night = resolve_paper_ink(Some("night"), None, None).unwrap();
    let themed = apply_theme_to_image(
        &bmp.image,
        &ThemeRenderOptions::new(night),
        &bmp.image_rects,
    );
    assert!(themed.get_pixel(4, 4)[0] < 45);
    let preserved_red = themed.get_pixel(red_x, red_y);
    assert!(preserved_red[0] > 165 && preserved_red[1] < 70 && preserved_red[2] < 75);

    let res = search_document(&doc, &SearchOptions::regex_query(r"color\s+chart")).unwrap();
    assert!(res.total_matches >= 1);
    assert!(!res.matches[0].highlights.is_empty());
}

#[test]
fn hayro_pure_rust_fallback_rendering_and_tiling() {
    let engine = PdfEngine::hayro_only();
    assert_eq!(engine.backend_kind(), BackendKind::HayroFallback);
    assert_eq!(engine.backend_name(), "hayro-fallback");

    let doc = engine.open_file(&sample_pdf_path(), None).unwrap();
    assert_eq!(doc.page_count(), 3);

    let page_bmp = doc
        .render_page(&RenderPageRequest::at_scale(1, 2.0))
        .unwrap();
    assert_eq!(page_bmp.backend, BackendKind::HayroFallback);
    assert!(page_bmp.width > 900);
    let non_white = page_bmp
        .image
        .pixels()
        .filter(|p| p[0] < 240 || p[1] < 240 || p[2] < 240)
        .count();
    assert!(non_white > 100);

    // Hayro tiled render at 4x
    let tile = doc
        .render_tile(&RenderTileRequest::new(1, 4.0, 100, 100, 512, 512))
        .unwrap();
    assert_eq!((tile.width, tile.height), (512, 512));
    assert_eq!(tile.backend, BackendKind::HayroFallback);
}

#[test]
fn hayro_text_extraction_encrypted_and_concurrent_search() {
    let engine = PdfEngine::hayro_only();
    let sample_bytes = fs::read(sample_pdf_path()).unwrap();
    let doc = engine
        .open_bytes(sample_bytes.clone(), "sample-yejian.pdf", None)
        .unwrap();

    let expected_pages: Vec<String> = (1..=doc.page_count())
        .map(|page| {
            let data = doc.extract_page_text(page).unwrap();
            assert_eq!(data.page, page);
            assert!(data.chars.is_empty());
            assert!(data.words.is_empty());
            data.text
        })
        .collect();

    // Concurrent extract_page_text across threads on a fresh Hayro YejianDocument
    let concurrent_doc = engine
        .open_bytes(sample_bytes.clone(), "sample-yejian.pdf", None)
        .unwrap();
    let threads = 8usize;
    let barrier = std::sync::Barrier::new(threads);
    std::thread::scope(|scope| {
        for tid in 0..threads {
            let doc = concurrent_doc.clone();
            let barrier = &barrier;
            let expected_pages = &expected_pages;
            scope.spawn(move || {
                barrier.wait();
                for offset in 0..expected_pages.len() {
                    let page = ((tid + offset) % expected_pages.len()) as u32 + 1;
                    let data = doc.extract_page_text(page).unwrap();
                    assert_eq!(data.page, page);
                    assert_eq!(data.text, expected_pages[(page - 1) as usize]);
                    assert!(data.chars.is_empty());
                    assert!(data.words.is_empty());
                }
            });
        }
    });

    // Password-protected PDF text extraction via Hayro produces identical text
    let mut lopdf_doc = lopdf::Document::load_mem(&sample_bytes).unwrap();
    if !lopdf_doc.trailer.has(b"ID") {
        let id_bytes = b"0123456789abcdef".to_vec();
        lopdf_doc.trailer.set(
            "ID",
            lopdf::Object::Array(vec![
                lopdf::Object::String(id_bytes.clone(), lopdf::StringFormat::Hexadecimal),
                lopdf::Object::String(id_bytes, lopdf::StringFormat::Hexadecimal),
            ]),
        );
    }
    let state =
        lopdf::encryption::EncryptionState::try_from(lopdf::encryption::EncryptionVersion::V2 {
            document: &lopdf_doc,
            owner_password: "owner-password",
            user_password: "yejian-user-pass",
            key_length: 128,
            permissions: lopdf::encryption::Permissions::PRINTABLE,
        })
        .unwrap();
    lopdf_doc.encrypt(&state).unwrap();
    let mut enc_bytes = Vec::new();
    lopdf_doc.save_to(&mut enc_bytes).unwrap();

    let enc_doc = engine
        .open_bytes(
            enc_bytes.clone(),
            "encrypted-sample.pdf",
            Some("yejian-user-pass"),
        )
        .unwrap();
    for page in 1..=enc_doc.page_count() {
        let expected_enc_text = lopdf::Document::load_mem(&enc_bytes)
            .ok()
            .and_then(|mut doc| {
                if doc.is_encrypted() {
                    doc.decrypt("yejian-user-pass").ok()?;
                }
                doc.extract_text(&[page]).ok()
            })
            .unwrap_or_default();
        let data = enc_doc.extract_page_text(page).unwrap();
        assert_eq!(data.page, page);
        assert_eq!(data.text, expected_enc_text);
        assert!(data.chars.is_empty());
        assert!(data.words.is_empty());
    }

    // Multi-page search on nahan-luxun.pdf preserves all 3 matches on pages 1..=20
    let demo_path = repo_root().join("media/demo/nahan-luxun.pdf");
    if demo_path.exists() {
        let demo_doc = engine.open_file(&demo_path, None).unwrap();
        let mut opts = SearchOptions::literal("希望");
        opts.start_page = Some(1);
        opts.end_page = Some(20);
        let res = search_document(&demo_doc, &opts).unwrap();
        assert_eq!((res.searched_from, res.searched_to), (1, 20));
        assert_eq!(res.total_matches, 3);
    }
}

// ============================================================================
// 4. lopdf Toolkit (Extract, Split, Merge, Rotate, Inspect Fonts, Checksums)
// ============================================================================

#[test]
fn toolkit_extract_split_merge_rotate_and_inspect() {
    assert_eq!(
        parse_page_ranges("1-3,5,8-10", 10).unwrap(),
        vec![1, 2, 3, 5, 8, 9, 10]
    );
    assert_eq!(parse_page_ranges("3-1", 5).unwrap(), vec![3, 2, 1]);
    assert!(parse_page_ranges("0-2", 5).is_err());
    assert!(parse_page_ranges("1-6", 5).is_err());

    let tmp = TempDir::new().unwrap();
    let sample = sample_pdf_path();
    let pdfium = PdfEngine::pdfium_only().unwrap();

    // Extract pages 1 and 3
    let extracted_path = tmp.path().join("extracted.pdf");
    let ext = extract_pages(&sample, &extracted_path, "1,3").unwrap();
    assert_eq!(ext.page_count, 2);
    assert!(verify_file_sha256(&extracted_path, &ext.sha256).unwrap());
    assert_eq!(
        pdfium
            .open_file(&extracted_path, None)
            .unwrap()
            .page_count(),
        2
    );

    // Split into single pages
    let split_dir = tmp.path().join("split");
    let parts = split_pdf(&sample, &split_dir, SplitMode::SinglePages).unwrap();
    assert_eq!(parts.len(), 3);
    assert!(parts.iter().all(|p| p.page_count == 1));

    // Merge sample (3p) + extracted (2p) = 5p with bookmarks
    let merged_path = tmp.path().join("merged.pdf");
    let merged = merge_pdfs(
        &[sample.as_path(), extracted_path.as_path()],
        &merged_path,
        true,
    )
    .unwrap();
    assert_eq!(merged.page_count, 5);
    let merged_doc = pdfium.open_file(&merged_path, None).unwrap();
    assert_eq!(merged_doc.page_count(), 5);
    assert!(merged_doc.outline().unwrap().len() >= 2);

    // Rotate page 1 by 90° and verify
    let rotated_path = tmp.path().join("rotated.pdf");
    let rot = rotate_pages_and_save(&sample, &rotated_path, Some("1"), 90).unwrap();
    assert_eq!(rot.page_count, 3);
    let rot_doc = pdfium.open_file(&rotated_path, None).unwrap();
    let orig_sz = pdfium
        .open_file(&sample, None)
        .unwrap()
        .page_size_pt(1)
        .unwrap();
    let rot_sz = rot_doc.page_size_pt(1).unwrap();
    assert!((rot_sz.width - orig_sz.height).abs() < 1.0);

    // Inspect fonts & metadata
    let details = inspect_pdf_details(&sample).unwrap();
    assert!(!details.is_encrypted);
    assert!(!details.fonts.is_empty());
    assert_eq!(details.sha256.len(), 64);
}

// ============================================================================
// 5. Storage: Reading Memory v1.1.0 Compat, Annotations, Markdown Export & Stats
// ============================================================================

#[test]
fn reading_memory_v110_compatibility_and_atomic_persistence() {
    let tmp = TempDir::new().unwrap();
    let legacy_json = r##"{
  "version": 1,
  "preferences": {
    "background": "starry_sky",
    "paperInk": "night",
    "zoom": 120,
    "dimPercent": 15,
    "blurPx": 4,
    "customPaperColor": "#FAF3E0",
    "customInkColor": "#2B2118",
    "updatedAt": "2026-12-06T00:00:00.000Z"
  },
  "documents": {
    "thesis.pdf::1048576": {
      "docKey": "thesis.pdf::1048576",
      "fileName": "thesis.pdf",
      "fileSizeBytes": 1048576,
      "lastPage": 12,
      "totalPages": 48,
      "scrollRatio": 0.45,
      "zoom": 125,
      "background": "starry_sky",
      "paperInk": "night",
      "note": "Chapter 3 methodology",
      "updatedAt": "2026-12-06T00:00:00.000Z"
    }
  }
}"##;
    fs::write(tmp.path().join("reading-memory.json"), legacy_json).unwrap();

    let store = ReadingMemoryStore::new(tmp.path());
    let prefs = store.get_preferences();
    assert_eq!(prefs.background, "starry_sky");
    assert_eq!(prefs.paper_ink, "night");
    assert_eq!(prefs.zoom, 120);

    let loaded = store.get_document("thesis.pdf::1048576").unwrap();
    assert_eq!(loaded.last_page, 12);
    assert_eq!(loaded.file_name, "thesis.pdf");
    assert_eq!(loaded.file_size_bytes, 1_048_576);
    assert_eq!(loaded.note.as_deref(), Some("Chapter 3 methodology"));

    // Update & save second document, verify descending sort and clamping
    store
        .save_document(
            "paper.pdf::2048",
            DocumentMemoryPatch {
                last_page: Some(5),
                scroll_ratio: Some(1.5), // clamped to 1.0
                preserve_images: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    let paper = store.get_document("paper.pdf::2048").unwrap();
    assert_eq!(paper.scroll_ratio, Some(1.0));
    assert_eq!(paper.preserve_images, Some(true));

    let list = store.list_documents();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].doc_key, "paper.pdf::2048");

    assert!(store.delete_document("thesis.pdf::1048576").unwrap());
    assert!(store.get_document("thesis.pdf::1048576").is_none());
}

#[test]
fn concurrent_reading_memory_updates_keep_each_document() {
    let temp = TempDir::new().unwrap();
    let writers = 12;
    let start = std::sync::Barrier::new(writers);
    std::thread::scope(|scope| {
        for index in 0..writers {
            let store = ReadingMemoryStore::new(temp.path());
            let start = &start;
            scope.spawn(move || {
                start.wait();
                let key = make_doc_key(&format!("paper-{index}.pdf"), 100);
                let document = store
                    .save_document(
                        &key,
                        DocumentMemoryPatch {
                            zoom: Some(320),
                            scroll_ratio: Some(0.4),
                            ..Default::default()
                        },
                    )
                    .unwrap();
                assert_eq!(document.zoom, Some(320));
                assert_eq!(document.scroll_ratio, Some(0.4));
            });
        }
    });
    assert_eq!(
        ReadingMemoryStore::new(temp.path()).list_documents().len(),
        writers
    );
}

#[test]
fn annotations_bookmarks_highlights_markdown_and_stats() {
    let tmp = TempDir::new().unwrap();
    let ann_store = AnnotationStore::new(tmp.path());
    let doc_key = make_doc_key("quantum.pdf", 4096);

    let bm = ann_store.add_bookmark(&doc_key, 3, "Key Theorem").unwrap();
    let hl = ann_store
        .add_highlight(
            &doc_key,
            3,
            HighlightColor::Green,
            "Quantum error correction threshold",
            Some("Check Fig. 2 bounds".into()),
            vec![NormRect {
                x: 0.1,
                y: 0.2,
                width: 0.5,
                height: 0.03,
            }],
        )
        .unwrap();
    let note = ann_store
        .add_note(&doc_key, 5, "Compare with surface code baseline", None)
        .unwrap();

    let md = ann_store.export_notes_markdown(&doc_key, "quantum.pdf");
    assert!(md.contains("Key Theorem"));
    assert!(md.contains("Quantum error correction threshold"));
    assert!(md.contains("Check Fig. 2 bounds"));
    assert!(md.contains("Compare with surface code baseline"));
    assert!(md.contains("#6BD39B"));

    assert!(ann_store.remove_bookmark(&doc_key, &bm.id).unwrap());
    assert!(ann_store.remove_highlight(&doc_key, &hl.id).unwrap());
    assert!(ann_store.remove_note(&doc_key, &note.id).unwrap());

    // Stats store
    let stats_store = ReadingStatsStore::new(tmp.path());
    stats_store
        .record_session(NewReadingSession {
            doc_key: doc_key.clone(),
            file_name: "quantum.pdf".into(),
            file_path: Some("/tmp/quantum.pdf".into()),
            total_pages: 20,
            started_at: now_iso8601(),
            ended_at: now_iso8601(),
            duration_secs: 600,
            start_page: 1,
            end_page: 5,
            visited_pages: vec![1, 2, 3, 4, 5],
        })
        .unwrap();
    let summary = stats_store.summary(10);
    assert_eq!(summary.total_books, 1);
    assert_eq!(summary.total_reading_secs, 600);
    assert_eq!(summary.total_pages_read, 5);
    assert!((summary.avg_pages_per_hour - 30.0).abs() < 0.01);
}

#[test]
fn json_stores_fallback_version_normalization_formatting_and_noop_skip() {
    let tmp = TempDir::new().unwrap();

    // Missing and corrupt JSON fall back to default state
    let mem = ReadingMemoryStore::new(tmp.path());
    let ann = AnnotationStore::new(tmp.path());
    let stats = ReadingStatsStore::new(tmp.path());
    let flight = FlightLogStore::new(tmp.path());

    fs::write(mem.storage_path(), "{corrupt json").unwrap();
    assert_eq!(mem.load_state().version, 1);
    assert!(mem.load_state().documents.is_empty());

    fs::write(ann.storage_path(), "{corrupt json").unwrap();
    assert!(ann.get_document_annotations("doc::1").bookmarks.is_empty());

    // Version normalization to 1 on load_state
    fs::write(mem.storage_path(), r#"{"version":99}"#).unwrap();
    assert_eq!(mem.load_state().version, 1);
    fs::write(flight.storage_path(), r#"{"version":42,"records":[]}"#).unwrap();
    assert_eq!(flight.load_state().version, 1);

    // No-op removals must skip disk writes (no JSON file created)
    let noop_dir = TempDir::new().unwrap();
    let noop_ann = AnnotationStore::new(noop_dir.path());
    let noop_mem = ReadingMemoryStore::new(noop_dir.path());
    let noop_flight = FlightLogStore::new(noop_dir.path());

    assert!(!noop_ann.remove_bookmark("doc::1", "missing").unwrap());
    assert!(!noop_ann.remove_highlight("doc::1", "missing").unwrap());
    assert!(!noop_ann.remove_note("doc::1", "missing").unwrap());
    assert!(
        !noop_ann
            .apply_batch(&[AnnotationMutation::RemoveInk {
                doc_key: "doc::1".to_string(),
                ids: vec!["missing".to_string()],
            }])
            .unwrap()
    );
    assert!(!noop_ann.storage_path().exists());

    assert!(!noop_mem.delete_document("doc::1").unwrap());
    assert!(!noop_mem.storage_path().exists());

    assert!(!noop_flight.remove_record("missing").unwrap());
    assert!(!noop_flight.storage_path().exists());

    // Locked save_state writes pretty JSON with trailing newline and sidecar .lock file
    let state = FlightLogState {
        last_seat: "2A".to_string(),
        ..Default::default()
    };
    flight.save_state(&state).unwrap();
    let raw = fs::read_to_string(flight.storage_path()).unwrap();
    assert!(raw.ends_with('\n'));
    assert!(raw.contains("\n  \"lastSeat\": \"2A\""));
    assert!(flight.storage_path().with_extension("lock").exists());

    // Corrupt stats file falls back cleanly
    fs::write(stats.storage_path(), "not-json").unwrap();
    assert_eq!(stats.summary(5).total_books, 0);
}

// ============================================================================
// 6. Security Guards (Symlink Containment, SSRF, Redirects, %PDF-, Auth)
// ============================================================================

#[test]
fn security_symlink_containment_ssrf_pdf_magic_and_constant_time_auth() {
    let tmp = TempDir::new().unwrap();
    let allowed = tmp.path().join("allowed");
    let secret = tmp.path().join("secret");
    fs::create_dir_all(&allowed).unwrap();
    fs::create_dir_all(&secret).unwrap();

    let inside_file = allowed.join("ok.pdf");
    let secret_file = secret.join("private.pdf");
    fs::write(&inside_file, b"%PDF-1.7\n").unwrap();
    fs::write(&secret_file, b"%PDF-1.7\n").unwrap();

    // Valid inside file and not-yet-created output inside allowed dir
    assert!(
        resolve_safe_local_path(inside_file.to_str().unwrap(), std::slice::from_ref(&allowed))
            .is_ok()
    );
    let new_out = allowed.join("sub").join("out.png");
    assert!(
        resolve_safe_local_path(new_out.to_str().unwrap(), std::slice::from_ref(&allowed)).is_ok()
    );

    // Traversal attack rejected
    let traversal = allowed.join("..").join("secret").join("private.pdf");
    assert!(matches!(
        resolve_safe_local_path(traversal.to_str().unwrap(), std::slice::from_ref(&allowed)),
        Err(YejianError::PathDenied { .. })
    ));

    // Symlink escape rejected
    #[cfg(unix)]
    {
        let link_path = allowed.join("escape-link.pdf");
        std::os::unix::fs::symlink(&secret_file, &link_path).unwrap();
        assert!(matches!(
            resolve_safe_local_path(link_path.to_str().unwrap(), std::slice::from_ref(&allowed)),
            Err(YejianError::PathDenied { .. })
        ));
    }

    // IPv4 & IPv6 private/reserved IP detection
    assert!(is_private_or_reserved_ip_str("127.0.0.1"));
    assert!(is_private_or_reserved_ip_str("169.254.169.254"));
    assert!(is_private_or_reserved_ip_str("10.0.0.5"));
    assert!(is_private_or_reserved_ip_str("100.64.1.1"));
    assert!(is_private_or_reserved_ip_str("172.16.0.1"));
    assert!(is_private_or_reserved_ip_str("192.168.1.20"));
    assert!(is_private_or_reserved_ip_str("::1"));
    assert!(is_private_or_reserved_ip_str("::ffff:127.0.0.1"));
    assert!(is_private_or_reserved_ip_str("fc00::1"));
    assert!(is_private_or_reserved_ip_str("fe80::1%en0"));
    assert!(!is_private_or_reserved_ip_str("93.184.216.34"));
    assert!(!is_private_or_reserved_ip_str(
        "2606:2800:220:1:248:1893:25c8:1946"
    ));
    assert!(!is_private_or_reserved_ip_str("2001:4860:4860::8888"));

    // Transition and reserved IPv6 ranges must be blocked
    for blocked_ipv6 in [
        "64:ff9b::7f00:1",  // NAT64 well-known 64:ff9b::/96
        "64:ff9b:1::1",     // NAT64 local-use 64:ff9b:1::/48
        "fec0::1",          // Site-local fec0::/10
        "2002:7f00:0001::", // 6to4 2002::/16
        "2001::1",          // Teredo 2001:0000::/32
        "2001:db8::1",      // Documentation 2001:db8::/32
        "2001:2::1",        // Benchmarking 2001:0002::/48
        "100::1",           // Discard-only 100::/64
    ] {
        let parsed_ip: std::net::Ipv6Addr = blocked_ipv6.parse().unwrap();
        assert!(
            security::is_private_ipv6(parsed_ip),
            "is_private_ipv6 must reject {blocked_ipv6}"
        );
        assert!(
            is_private_or_reserved_ip_str(blocked_ipv6),
            "is_private_or_reserved_ip_str must reject {blocked_ipv6}"
        );
        let url = format!("http://[{blocked_ipv6}]:1/canary.pdf");
        let err = validate_remote_pdf_url(&url, false)
            .expect_err(&format!("validate_remote_pdf_url must reject {url}"));
        assert!(
            matches!(err, YejianError::SsrfBlocked { ref reason, .. } if reason.contains("Blocked private/reserved IP")),
            "expected SsrfBlocked with 'Blocked private/reserved IP' for {url}, got: {err:?}"
        );
    }

    // Remote URL SSRF rules
    assert!(validate_remote_pdf_url("file:///etc/passwd", false).is_err());
    assert!(validate_remote_pdf_url("https://user:pass@example.com/a.pdf", false).is_err());
    assert!(validate_remote_pdf_url("http://localhost:8080/a.pdf", false).is_err());
    assert!(validate_remote_pdf_url("http://127.0.0.1:8080/a.pdf", false).is_err());
    assert!(validate_remote_pdf_url("http://169.254.169.254/latest/meta-data", false).is_err());
    assert!(validate_remote_pdf_url("http://[::1]/a.pdf", false).is_err());

    let allowed_private = validate_remote_pdf_url("http://127.0.0.1:3333/a.pdf", true).unwrap();
    assert_eq!(allowed_private.hostname, "127.0.0.1");

    // Redirect hop validation: private target blocked & hop >= 5 blocked
    let base = url::Url::parse("https://93.184.216.34/doc.pdf").unwrap();
    assert!(validate_redirect_hop(&base, "http://127.0.0.1/secret", 0, false).is_err());
    assert!(validate_redirect_hop(&base, "https://93.184.216.34/next.pdf", 5, false).is_err());
    assert!(validate_redirect_hop(&base, "https://93.184.216.34/next.pdf", 0, false).is_ok());

    // %PDF- magic header
    assert!(validate_pdf_magic_header(b"%PDF-1.7\n...").is_ok());
    assert!(validate_pdf_magic_header(b"\x00\x00junk%PDF-1.4\n").is_ok());
    assert!(validate_pdf_magic_header(b"<html>not a pdf</html>").is_err());

    // Constant-time string comparison
    assert!(timing_safe_equal_strings(
        "secret-token-123",
        "secret-token-123"
    ));
    assert!(!timing_safe_equal_strings(
        "secret-token-123",
        "secret-token-124"
    ));
    assert!(!timing_safe_equal_strings("short", "much-longer-token"));
}

// ============================================================================
// 7. Encrypted PDF Detection (Never Bypass), Scene/Thumbnail Grid & Auto Engine
// ============================================================================

#[test]
fn encrypted_pdf_requires_password_and_unlocks_only_with_valid_secret() {
    let tmp = TempDir::new().unwrap();
    let enc_path = tmp.path().join("encrypted.pdf");

    let mut doc = lopdf::Document::load(sample_pdf_path()).unwrap();
    // Ensure /ID exists in trailer as required by standard PDF encryption handlers
    if !doc.trailer.has(b"ID") {
        let id_bytes = b"0123456789abcdef".to_vec();
        doc.trailer.set(
            "ID",
            lopdf::Object::Array(vec![
                lopdf::Object::String(id_bytes.clone(), lopdf::StringFormat::Hexadecimal),
                lopdf::Object::String(id_bytes, lopdf::StringFormat::Hexadecimal),
            ]),
        );
    }
    let state =
        lopdf::encryption::EncryptionState::try_from(lopdf::encryption::EncryptionVersion::V2 {
            document: &doc,
            owner_password: "owner-password",
            user_password: "yejian-user-pass",
            key_length: 128,
            permissions: lopdf::encryption::Permissions::PRINTABLE,
        })
        .unwrap();
    doc.encrypt(&state).unwrap();
    doc.save(&enc_path).unwrap();

    // Detailed inspection detects encryption
    let info = inspect_pdf_details(&enc_path).unwrap();
    assert!(info.is_encrypted);

    // PDFium requires password and rejects wrong password (never bypasses)
    let pdfium = PdfEngine::pdfium_only().unwrap();
    assert!(matches!(
        pdfium.open_file(&enc_path, None),
        Err(YejianError::PasswordRequired)
    ));
    assert!(matches!(
        pdfium.open_file(&enc_path, Some("wrong-password")),
        Err(YejianError::InvalidPassword)
    ));
    let opened = pdfium
        .open_file(&enc_path, Some("yejian-user-pass"))
        .unwrap();
    assert_eq!(opened.page_count(), 3);
    let unlocked_bmp = opened
        .render_page(&RenderPageRequest::at_scale(1, 2.0))
        .unwrap();
    assert!(unlocked_bmp.width > 900);
    let unlocked_text = opened.extract_page_text(1).unwrap();
    assert!(!unlocked_text.text.trim().is_empty());

    // Hayro fallback also requires password, rejects wrong password, and unlocks only with valid password
    let hayro = PdfEngine::hayro_only();
    assert!(matches!(
        hayro.open_file(&enc_path, None),
        Err(YejianError::PasswordRequired)
    ));
    assert!(matches!(
        hayro.open_file(&enc_path, Some("wrong-password")),
        Err(YejianError::InvalidPassword)
    ));
    let hayro_opened = hayro
        .open_file(&enc_path, Some("yejian-user-pass"))
        .unwrap();
    assert_eq!(hayro_opened.page_count(), 3);
    let hayro_bmp = hayro_opened
        .render_page(&RenderPageRequest::at_scale(1, 1.5))
        .unwrap();
    assert!(hayro_bmp.width > 500);
}

#[test]
fn auto_engine_scene_composition_thumbnail_grid_and_image_codecs() {
    let engine = PdfEngine::auto();
    assert_eq!(engine.backend_kind(), BackendKind::Pdfium);
    assert!(engine.pdfium_library_path().is_some());

    let doc = engine.open_file(&sample_pdf_path(), None).unwrap();
    let p1 = doc
        .render_page(&RenderPageRequest::at_width(1, 320))
        .unwrap();
    let p2 = doc
        .render_page(&RenderPageRequest::at_width(2, 320))
        .unwrap();

    // Scene composition with starry_sky + blur + dim
    let starry = resolve_background(Some("starry_sky")).unwrap().unwrap();
    let scene = compose_page_on_scene(&p1.image, starry, 15.0, 3.0);
    assert!(scene.width() > p1.width + 80);
    assert!(scene.height() > p1.height + 80);

    // Thumbnail contact sheet grid
    let grid = compose_thumbnail_grid(&[(1, p1.image.clone()), (2, p2.image.clone())], 2, starry);
    assert!(grid.width() >= p1.width * 2);

    // PNG / JPEG / WebP encoding
    let png = encode_image(&p1.image, ImageOutputFormat::Png).unwrap();
    let jpg = encode_image(&p1.image, ImageOutputFormat::Jpeg).unwrap();
    let webp = encode_image(&p1.image, ImageOutputFormat::Webp).unwrap();
    assert_eq!(&png.bytes[0..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&jpg.bytes[0..2], b"\xFF\xD8");
    assert_eq!(&webp.bytes[0..4], b"RIFF");
}

// ============================================================================
// 8. Exhaustive Parity, Tile-vs-Full Alignment, Clarity, Toolkit & Edge Cases
// ============================================================================

#[test]
fn all_24_backgrounds_and_15_paper_inks_resolve_zh_en_and_render_cleanly() {
    for bg in BACKGROUNDS {
        assert_eq!(resolve_background(Some(bg.id)).unwrap().unwrap().id, bg.id);
        assert_eq!(
            resolve_background(Some(bg.name_zh)).unwrap().unwrap().id,
            bg.id
        );
        assert_eq!(
            resolve_background(Some(bg.name_en)).unwrap().unwrap().id,
            bg.id
        );
    }

    // Synthetic crisp glyph + color figure image for testing all 15 paper-ink themes
    let mut page = RgbaImage::from_pixel(64, 64, Rgba([255, 255, 255, 255]));
    for y in 8..24 {
        for x in 8..24 {
            page.put_pixel(x, y, Rgba([10, 10, 10, 255]));
        }
    }
    for y in 30..58 {
        for x in 30..58 {
            // Near-white margin at border, vivid blue plot curve inside
            let c = if (36..52).contains(&x) && (36..52).contains(&y) {
                Rgba([30, 90, 220, 255])
            } else {
                Rgba([250, 250, 250, 255])
            };
            page.put_pixel(x, y, c);
        }
    }
    let rects = vec![PixelRect::new(30, 30, 58, 58)];

    for ink in PAPER_INKS {
        let r_id = resolve_paper_ink(Some(ink.id), None, None).unwrap();
        let r_zh = resolve_paper_ink(Some(ink.name_zh), None, None).unwrap();
        let r_en = resolve_paper_ink(Some(ink.name_en), None, None).unwrap();
        assert_eq!(r_id.id, ink.id);
        assert_eq!(r_zh.id, ink.id);
        assert_eq!(r_en.id, ink.id);

        let themed = apply_theme_to_image(&page, &ThemeRenderOptions::new(r_id), &rects);
        assert_eq!(themed.dimensions(), (64, 64));
    }

    // Smart diagram adaptive mode: harmonizes near-white plot margin inside dark theme
    // while preserving the vivid blue curve inside the same image rect.
    let night = resolve_paper_ink(Some("night"), None, None).unwrap();
    let mut adaptive = ThemeRenderOptions::new(night);
    adaptive.smart_diagram_adaptive = true;
    let out_adapt = apply_theme_to_image(&page, &adaptive, &rects);
    let margin_px = out_adapt.get_pixel(33, 33);
    let curve_px = out_adapt.get_pixel(44, 44);
    assert!(
        margin_px[0] < 60 && margin_px[1] < 60 && margin_px[2] < 70,
        "adaptive mode should harmonize near-white plot margin to dark paper: {margin_px:?}"
    );
    assert!(
        curve_px[2] > 160 && curve_px[0] < 60,
        "adaptive mode must preserve vivid blue plot curve: {curve_px:?}"
    );

    // Contrast, gamma, and unsharp mask measurably affect tonal & edge response
    let orig = resolve_paper_ink(Some("original"), None, None).unwrap();
    let mut mid_img = RgbaImage::from_pixel(32, 32, Rgba([180, 180, 180, 255]));
    for y in 8..24 {
        for x in 8..24 {
            mid_img.put_pixel(x, y, Rgba([80, 80, 80, 255]));
        }
    }
    let mut hi_contrast = ThemeRenderOptions::new(orig.clone());
    hi_contrast.contrast = 1.4;
    let contrasted = apply_theme_to_image(&mid_img, &hi_contrast, &[]);
    assert!(contrasted.get_pixel(2, 2)[0] > 180);
    assert!(contrasted.get_pixel(16, 16)[0] < 80);

    let mut gamma_dark = ThemeRenderOptions::new(orig);
    gamma_dark.gamma = 1.35;
    let gamma_out = apply_theme_to_image(&mid_img, &gamma_dark, &[]);
    assert!(gamma_out.get_pixel(2, 2)[0] < 180);

    // Unsharp mask boosts edge contrast without disturbing flat areas
    let sharpened = apply_unsharp_mask(&mid_img, 0.8);
    assert_eq!(
        sharpened.get_pixel(1, 1)[0],
        180,
        "flat area should remain untouched"
    );
    assert!(
        sharpened.get_pixel(7, 16)[0] > 180 && sharpened.get_pixel(8, 16)[0] < 80,
        "edge pixels should gain crisp local contrast"
    );

    // Uniform solid image must remain invariant under Gaussian blur (no brightness drift)
    let solid = RgbaImage::from_pixel(48, 48, Rgba([196, 112, 64, 255]));
    let blurred_solid = apply_gaussian_blur(&solid, 10.0);
    for px in blurred_solid.pixels() {
        assert!((i16::from(px[0]) - 196).abs() <= 1, "drift in R: {px:?}");
        assert!((i16::from(px[1]) - 112).abs() <= 1, "drift in G: {px:?}");
        assert!((i16::from(px[2]) - 64).abs() <= 1, "drift in B: {px:?}");
    }

    // Dim overlay dims by exact percentage and preserves non-255 alpha
    let mut dim_img = RgbaImage::from_pixel(17, 19, Rgba([200, 100, 50, 173]));
    apply_dim_overlay(&mut dim_img, 50.0);
    assert_eq!(*dim_img.get_pixel(8, 8), Rgba([100, 50, 25, 173]));
}

#[test]
fn gaussian_blur_and_dim_overlay_match_reference_and_edge_cases() {
    fn ref_gaussian_box_radii(sigma: f32) -> [usize; 3] {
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

    fn ref_box_blur_h(src: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
        if radius == 0 || w == 0 || h == 0 {
            return src.to_vec();
        }
        let mut dst = vec![0u8; src.len()];
        let diam = (2 * radius + 1) as f32;
        let r = radius as isize;
        let max_x = (w - 1) as isize;
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0u32; 4];
                for dx in -r..=r {
                    let sx = (x as isize + dx).clamp(0, max_x) as usize;
                    let idx = (y * w + sx) * 4;
                    for c in 0..4 {
                        acc[c] += u32::from(src[idx + c]);
                    }
                }
                let out_idx = (y * w + x) * 4;
                for c in 0..4 {
                    dst[out_idx + c] = (acc[c] as f32 / diam).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        dst
    }

    fn ref_box_blur_v(src: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
        if radius == 0 || w == 0 || h == 0 {
            return src.to_vec();
        }
        let mut dst = vec![0u8; src.len()];
        let diam = (2 * radius + 1) as f32;
        let r = radius as isize;
        let max_y = (h - 1) as isize;
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0u32; 4];
                for dy in -r..=r {
                    let sy = (y as isize + dy).clamp(0, max_y) as usize;
                    let idx = (sy * w + x) * 4;
                    for c in 0..4 {
                        acc[c] += u32::from(src[idx + c]);
                    }
                }
                let out_idx = (y * w + x) * 4;
                for c in 0..4 {
                    dst[out_idx + c] = (acc[c] as f32 / diam).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        dst
    }

    fn ref_gaussian_blur(src: &RgbaImage, blur_px: f32) -> RgbaImage {
        let sigma = blur_px.clamp(0.0, 16.0);
        let w = src.width() as usize;
        let h = src.height() as usize;
        if sigma < 0.25 || w < 2 || h < 2 {
            return src.clone();
        }
        let mut buf = src.as_raw().clone();
        for r in ref_gaussian_box_radii(sigma) {
            if r == 0 {
                continue;
            }
            let h_pass = ref_box_blur_h(&buf, w, h, r);
            buf = ref_box_blur_v(&h_pass, w, h, r);
        }
        RgbaImage::from_raw(src.width(), src.height(), buf).unwrap()
    }

    fn ref_dim_overlay(src: &RgbaImage, dim_percent: f32) -> RgbaImage {
        let mut out = src.clone();
        let dim = dim_percent.clamp(0.0, 60.0);
        if dim <= 1e-3 {
            return out;
        }
        let keep = 1.0 - (dim / 100.0);
        for px in out.pixels_mut() {
            px[0] = (f32::from(px[0]) * keep).round().clamp(0.0, 255.0) as u8;
            px[1] = (f32::from(px[1]) * keep).round().clamp(0.0, 255.0) as u8;
            px[2] = (f32::from(px[2]) * keep).round().clamp(0.0, 255.0) as u8;
        }
        out
    }

    fn make_gradient(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            let r = ((x * 7 + y * 13) % 256) as u8;
            let g = ((x * 19 + y * 5 + 37) % 256) as u8;
            let b = ((x * 3 + y * 29 + 111) % 256) as u8;
            let a = ((x * 11 + y * 17 + 64) % 256) as u8;
            Rgba([r, g, b, a])
        })
    }

    // 1. Edge-case dimensions: 0x0, 1x1, h < thread_count, h <= radius, odd dimensions
    let empty = RgbaImage::new(0, 0);
    assert_eq!(apply_gaussian_blur(&empty, 12.0).dimensions(), (0, 0));
    let mut empty_dim = RgbaImage::new(0, 0);
    apply_dim_overlay(&mut empty_dim, 25.0);
    assert_eq!(empty_dim.dimensions(), (0, 0));

    let single = RgbaImage::from_pixel(1, 1, Rgba([123, 45, 67, 89]));
    assert_eq!(apply_gaussian_blur(&single, 12.0), single);

    let blur_cases = [
        (37u32, 53u32, 12.0f32),
        (2, 2, 16.0),   // both dimensions smaller than the window
        (2, 65, 12.0),  // repeated left and right edge pixels across bands
        (29, 5, 12.0),  // h <= radius
        (17, 2, 6.0),   // h < thread_count
        (65, 33, 2.5),  // odd dimensions
        (41, 43, 20.0), // clamped to 16.0
    ];
    for (w, h, blur_px) in blur_cases {
        let img = make_gradient(w, h);
        let actual = apply_gaussian_blur(&img, blur_px);
        let expected = ref_gaussian_blur(&img, blur_px);
        assert_eq!(actual.dimensions(), expected.dimensions());
        for (i, (&a, &e)) in actual
            .as_raw()
            .iter()
            .zip(expected.as_raw().iter())
            .enumerate()
        {
            assert_eq!(a, e, "blur drift for {w}x{h} blur={blur_px} at byte {i}");
        }
    }

    // 2. Dim overlay exact 0-drift parity + alpha preservation across small (sequential)
    //    and large (>= 262_144 px, parallel) buffers and clamping boundaries.
    let dim_cases = [
        (37u32, 53u32, 0.0f32),
        (37, 53, -10.0),
        (37, 53, 12.5),
        (37, 53, 37.3),
        (37, 53, 80.0),   // clamped to 60.0
        (640, 480, 20.0), // >= 262_144 px (parallel row path)
    ];
    for (w, h, dim_pct) in dim_cases {
        let img = make_gradient(w, h);
        let expected = ref_dim_overlay(&img, dim_pct);
        let mut actual = img.clone();
        apply_dim_overlay(&mut actual, dim_pct);
        assert_eq!(
            actual.as_raw(),
            expected.as_raw(),
            "dim overlay must have zero pixel drift for {w}x{h} dim={dim_pct}"
        );
        for (orig_px, dimmed_px) in img.pixels().zip(actual.pixels()) {
            assert_eq!(
                dimmed_px[3], orig_px[3],
                "dim overlay must preserve alpha channel"
            );
        }
    }
}

#[cfg(not(debug_assertions))]
#[test]
fn blur_and_dim_1080p_night_voyage_release_perf() {
    use std::hint::black_box;
    use std::time::Instant;

    let bg = resolve_background(Some("night_voyage"))
        .expect("resolve_background")
        .expect("night_voyage preset");
    let base = render_background(1920, 1080, bg, 0.0, 0.0);

    // Warm up Rayon pool
    let mut warm = apply_gaussian_blur(&base, 12.0);
    apply_dim_overlay(&mut warm, 20.0);
    black_box(&warm);

    let mut blur_times = Vec::with_capacity(5);
    let mut dim_times = Vec::with_capacity(5);
    for _ in 0..5 {
        let t_blur = Instant::now();
        let mut blurred = apply_gaussian_blur(&base, 12.0);
        blur_times.push(t_blur.elapsed().as_secs_f64() * 1000.0);
        black_box(&blurred);

        let t_dim = Instant::now();
        apply_dim_overlay(&mut blurred, 20.0);
        dim_times.push(t_dim.elapsed().as_secs_f64() * 1000.0);
        black_box(&blurred);
    }

    blur_times.sort_by(|a, b| a.total_cmp(b));
    dim_times.sort_by(|a, b| a.total_cmp(b));
    // Other work on a shared machine only ever adds time, so judge the fastest sample.
    let blur_best_ms = blur_times[0];
    let dim_best_ms = dim_times[0];

    assert!(
        blur_best_ms <= 100.0,
        "1080p night_voyage Gaussian blur took {blur_best_ms:.2} ms exceeded 100 ms budget (samples: {blur_times:?})"
    );
    assert!(
        dim_best_ms <= 4.0,
        "1080p night_voyage dim overlay took {dim_best_ms:.2} ms exceeded 4 ms budget (samples: {dim_times:?})"
    );
}

#[test]
fn tiled_render_matches_full_page_crop_across_all_rotations_pdfium_and_hayro() {
    fn assert_tile_matches_full(doc: &YejianDocument, scale: f32) {
        let rotations = [
            PageRotation::Deg0,
            PageRotation::Deg90,
            PageRotation::Deg180,
            PageRotation::Deg270,
        ];
        for rot in rotations {
            let full = doc
                .render_page(&RenderPageRequest::at_scale(1, scale).with_rotation(rot))
                .unwrap();
            let tx = full.width / 5;
            let ty = full.height / 6;
            let tw = (full.width / 2).min(420);
            let th = (full.height / 2).min(420);
            let tile = doc
                .render_tile(&RenderTileRequest::new(1, scale, tx, ty, tw, th).with_rotation(rot))
                .unwrap();
            assert_eq!((tile.width, tile.height), (tw, th));
            assert_eq!(
                (tile.full_width, tile.full_height),
                (full.width, full.height)
            );

            // Compare mean absolute channel difference between tile and cropped full render
            let mut sum_diff: u64 = 0;
            let mut count: u64 = 0;
            for y in 0..th {
                for x in 0..tw {
                    let a = full.image.get_pixel(tx + x, ty + y);
                    let b = tile.image.get_pixel(x, y);
                    sum_diff += u64::from(a[0].abs_diff(b[0]))
                        + u64::from(a[1].abs_diff(b[1]))
                        + u64::from(a[2].abs_diff(b[2]));
                    count += 3;
                }
            }
            let mad = sum_diff as f64 / count as f64;
            assert!(
                mad < 4.0,
                "backend={} rot={:?}: tile deviated from full-page crop (MAD={mad:.2})",
                doc.backend_name(),
                rot
            );
        }
    }

    let pdfium = PdfEngine::pdfium_only().unwrap();
    let sample_p = pdfium.open_file(&sample_pdf_path(), None).unwrap();
    assert_tile_matches_full(&sample_p, 2.0);

    // Also test render_page_themed and render_tile_themed convenience helpers
    let night = resolve_paper_ink(Some("night"), None, None).unwrap();
    let themed_page = sample_p
        .render_page_themed(
            &RenderPageRequest::at_scale(1, 2.0),
            &ThemeRenderOptions::new(night.clone()),
        )
        .unwrap();
    assert!(themed_page.image.get_pixel(4, 4)[0] < 45);
    let themed_tile = sample_p
        .render_tile_themed(
            &RenderTileRequest::new(1, 4.0, 50, 50, 256, 256),
            &ThemeRenderOptions::new(night),
        )
        .unwrap();
    assert_eq!((themed_tile.width, themed_tile.height), (256, 256));
    assert!(themed_tile.image.get_pixel(2, 2)[0] < 45);

    // Pure-Rust Hayro fallback across all 4 rotations + metadata & text fallback
    let hayro = PdfEngine::hayro_only();
    let sample_h = hayro.open_file(&sample_pdf_path(), None).unwrap();
    assert_tile_matches_full(&sample_h, 2.0);
    let _meta = sample_h.metadata().unwrap();
    let hayro_text = sample_h.extract_page_text(1).unwrap();
    assert_eq!(hayro_text.page, 1);

    // The fallback also draws the embedded raster strip in color.
    let color_page = sample_h
        .render_page(&RenderPageRequest::at_scale(3, 2.0))
        .unwrap();
    assert_eq!((color_page.width, color_page.height), (1190, 1684));
    let red = color_page.image.get_pixel(200, 1190);
    assert!(red[0] > red[1] + 100);
}

#[test]
fn search_edge_cases_toolkit_variants_storage_updates_and_html_xss_guard() {
    let pdfium = PdfEngine::pdfium_only().unwrap();
    let doc = pdfium.open_file(&sample_pdf_path(), None).unwrap();

    // PageOutOfRange enforcement
    assert!(matches!(
        doc.page_size_pt(0),
        Err(YejianError::PageOutOfRange {
            page: 0,
            total_pages: 3
        })
    ));
    assert!(matches!(
        doc.page_size_pt(99),
        Err(YejianError::PageOutOfRange {
            page: 99,
            total_pages: 3
        })
    ));

    // Case-sensitive search, page range scoping, max_matches cap, and standalone search_page_text
    let mut cs_opts = SearchOptions::literal("YEJIAN");
    cs_opts.case_sensitive = true;
    let cs_upper = search_document(&doc, &cs_opts).unwrap();
    let mut ci_opts = SearchOptions::literal("YEJIAN");
    ci_opts.case_sensitive = false;
    let ci_res = search_document(&doc, &ci_opts).unwrap();
    assert!(ci_res.total_matches >= cs_upper.total_matches);
    assert!(ci_res.total_matches >= 1);

    let mut ranged = SearchOptions::literal("Yejian");
    ranged.start_page = Some(1);
    ranged.end_page = Some(1);
    ranged.max_matches = 1;
    let ranged_res = search_document(&doc, &ranged).unwrap();
    assert_eq!((ranged_res.searched_from, ranged_res.searched_to), (1, 1));
    assert!(ranged_res.total_matches <= 1);

    let p1 = doc.extract_page_text(1).unwrap();
    assert!(
        search_page_text(&p1, &SearchOptions::literal("Yejian"))
            .unwrap()
            .is_some()
    );

    // Toolkit: non-ascending / duplicate extraction + EveryNPages + Ranges split modes
    let tmp = TempDir::new().unwrap();
    let reordered = tmp.path().join("reordered.pdf");
    let re_sum = extract_pages(&sample_pdf_path(), &reordered, "3,1,3").unwrap();
    assert_eq!(re_sum.page_count, 3);
    assert_eq!(pdfium.open_file(&reordered, None).unwrap().page_count(), 3);

    let chunks_dir = tmp.path().join("chunks");
    let chunks = split_pdf(&sample_pdf_path(), &chunks_dir, SplitMode::EveryNPages(2)).unwrap();
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[0].page_count, 2);
    assert_eq!(chunks[1].page_count, 1);

    let ranges_dir = tmp.path().join("ranges");
    let range_parts = split_pdf(
        &sample_pdf_path(),
        &ranges_dir,
        SplitMode::Ranges(vec!["1-2".into(), "2-3".into()]),
    )
    .unwrap();
    assert_eq!(range_parts.len(), 2);
    assert_eq!(range_parts[0].page_count, 2);
    assert_eq!(range_parts[1].page_count, 2);

    // Storage: save_preferences, apply_batch (UpdateHighlightNote), update_note, multi-session BookReadingStats
    let mem = ReadingMemoryStore::new(tmp.path());
    let saved_prefs = mem
        .save_preferences(GlobalPreferencesPatch {
            background: Some("aurora".into()),
            paper_ink: Some("ocean_night".into()),
            zoom: Some(999),         // clamped to 500
            dim_percent: Some(80.0), // clamped to 60.0
            blur_px: Some(32.0),     // clamped to 16.0
            preserve_images: Some(true),
            contrast: Some(1.2),
            gamma: Some(0.95),
            sharpen: Some(0.35),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(saved_prefs.zoom, 500);
    assert_eq!(saved_prefs.dim_percent, 60.0);
    assert_eq!(saved_prefs.blur_px, 16.0);
    assert_eq!(mem.get_preferences().background, "aurora");

    let anns = AnnotationStore::new(tmp.path());
    let dk = make_doc_key("notes.pdf", 1234);
    let hl = anns
        .add_highlight(&dk, 1, HighlightColor::Blue, "Original quote", None, vec![])
        .unwrap();
    assert!(
        anns.apply_batch(&[AnnotationMutation::UpdateHighlightNote {
            doc_key: dk.clone(),
            highlight_id: hl.id.clone(),
            note: Some("Updated insight".into()),
        }])
        .unwrap()
    );
    let updated_hl = anns
        .get_document_annotations(&dk)
        .highlights
        .into_iter()
        .find(|h| h.id == hl.id)
        .unwrap();
    assert_eq!(updated_hl.note.as_deref(), Some("Updated insight"));

    let note = anns.add_note(&dk, 2, "Draft note", None).unwrap();
    let updated_note = anns
        .update_note(&dk, &note.id, "Finalized note")
        .unwrap()
        .unwrap();
    assert_eq!(updated_note.content, "Finalized note");

    let stats = ReadingStatsStore::new(tmp.path());
    stats
        .record_session(NewReadingSession {
            doc_key: dk.clone(),
            file_name: "notes.pdf".into(),
            file_path: None,
            total_pages: 10,
            started_at: now_iso8601(),
            ended_at: now_iso8601(),
            duration_secs: 120,
            start_page: 1,
            end_page: 3,
            visited_pages: vec![1, 2, 3],
        })
        .unwrap();
    stats
        .record_session(NewReadingSession {
            doc_key: dk.clone(),
            file_name: "notes.pdf".into(),
            file_path: None,
            total_pages: 10,
            started_at: now_iso8601(),
            ended_at: now_iso8601(),
            duration_secs: 180,
            start_page: 3,
            end_page: 5,
            visited_pages: vec![3, 4, 5],
        })
        .unwrap();
    let book = stats.get_book_stats(&dk).unwrap();
    assert_eq!(book.session_count, 2);
    assert_eq!(book.pages_visited, vec![1, 2, 3, 4, 5]);
    assert!((book.progress_ratio() - 0.5).abs() < 1e-5);
    assert!((book.avg_secs_per_page() - 60.0).abs() < 1e-5);

    // Security extra edge cases: parse_allowed_dirs, invalid hex color, NUL byte in path
    let dirs = parse_allowed_dirs(" /tmp/a , /tmp/b ");
    assert_eq!(dirs.len(), 2);
    assert!(matches!(
        normalize_hex_color("not-a-color"),
        Err(YejianError::InvalidColor(_))
    ));
    assert!(matches!(
        resolve_safe_local_path("/tmp/bad\0.pdf", &[]),
        Err(YejianError::InvalidPath(_))
    ));

    // Offline HTML export safely escapes </script> and HTML tags in document filename
    let raw_bytes = fs::read(sample_pdf_path()).unwrap();
    let xss_doc = pdfium
        .open_bytes(raw_bytes, "</script><img src=x onerror=alert(1)>.pdf", None)
        .unwrap();
    let html_res = export_interactive_reader_html(&xss_doc, &HtmlExportOptions::default()).unwrap();
    assert!(!html_res.html.contains("</script><img"));
    assert!(html_res.html.contains("function escHtml"));
}

#[test]
fn split_pdf_single_load_checksums_pdfium_and_metadata_regression() {
    let tmp = TempDir::new().unwrap();
    let sample = sample_pdf_path();
    let pdfium = PdfEngine::pdfium_only().unwrap();
    let source_details = inspect_pdf_details(&sample).unwrap();

    let verify_chunks = |chunks: &[ToolkitOutputSummary], expected_counts: &[u32]| {
        assert_eq!(chunks.len(), expected_counts.len());
        for (idx, (chunk, &expected_pages)) in chunks.iter().zip(expected_counts).enumerate() {
            assert_eq!(chunk.page_count, expected_pages);
            assert_eq!(
                chunk.size_bytes,
                fs::metadata(&chunk.output_path).unwrap().len()
            );
            assert!(
                verify_file_sha256(&chunk.output_path, &chunk.sha256).unwrap(),
                "SHA-256 mismatch for chunk {}",
                idx + 1
            );

            let file_name = chunk.output_path.file_name().unwrap().to_string_lossy();
            assert!(
                file_name.ends_with(&format!("_part{:03}.pdf", idx + 1)),
                "unexpected chunk filename: {file_name}"
            );

            let opened = pdfium.open_file(&chunk.output_path, None).unwrap();
            assert_eq!(opened.page_count(), expected_pages);

            let details = inspect_pdf_details(&chunk.output_path).unwrap();
            assert_eq!(details.page_count, expected_pages);
            assert_eq!(details.pdf_version, source_details.pdf_version);
            assert_eq!(details.metadata, source_details.metadata);
            assert_eq!(details.sha256, chunk.sha256);
        }
    };

    // SinglePages
    let single_dir = tmp.path().join("single");
    let single_parts = split_pdf(&sample, &single_dir, SplitMode::SinglePages).unwrap();
    verify_chunks(&single_parts, &[1, 1, 1]);

    // EveryNPages
    let every_n_dir = tmp.path().join("every_n");
    let every_n_parts = split_pdf(&sample, &every_n_dir, SplitMode::EveryNPages(2)).unwrap();
    verify_chunks(&every_n_parts, &[2, 1]);

    // Ranges including strictly ascending, overlapping, reversed, and duplicate pages
    let ranges_dir = tmp.path().join("ranges");
    let range_parts = split_pdf(
        &sample,
        &ranges_dir,
        SplitMode::Ranges(vec![
            "1-2".into(),
            "3,1,3".into(),
            "3-1".into(),
            "2,2".into(),
        ]),
    )
    .unwrap();
    verify_chunks(&range_parts, &[2, 3, 3, 2]);
}

fn build_pdf_with_text_pages(pages_lines: &[&[&[u8]]]) -> Vec<u8> {
    use lopdf::content::{Content, Operation};
    use lopdf::{Dictionary, Document, Object, Stream, StringFormat, dictionary};

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! {
            "F1" => font_id,
        },
    });

    let mut page_ids = Vec::with_capacity(pages_lines.len());
    for lines in pages_lines {
        let mut ops = vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![50.into(), 750.into()]),
            Operation::new("TL", vec![16.into()]),
        ];
        for line in *lines {
            ops.push(Operation::new(
                "Tj",
                vec![Object::String(line.to_vec(), StringFormat::Literal)],
            ));
            ops.push(Operation::new("T*", vec![]));
        }
        ops.push(Operation::new("ET", vec![]));

        let content = Content { operations: ops };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "Resources" => resources_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        });
        page_ids.push(page_id.into());
    }

    let pages = Dictionary::from_iter(vec![
        ("Type", "Pages".into()),
        ("Kids", Object::Array(page_ids)),
        ("Count", Object::Integer(pages_lines.len() as i64)),
    ]);
    doc.objects.insert(pages_id, Object::Dictionary(pages));

    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

#[test]
fn plain_text_exact_parity_across_pdfium_and_hayro() {
    let pdfium = PdfEngine::pdfium_only().unwrap();
    let hayro = PdfEngine::hayro_only();

    // 1. Sample multi-page PDF on both PDFium and Hayro backends
    for engine in [&pdfium, &hayro] {
        let doc = engine.open_file(&sample_pdf_path(), None).unwrap();
        for page in 1..=doc.page_count() {
            let plain = doc.extract_plain_text(page).unwrap();
            let full = doc.extract_page_text(page).unwrap();
            assert_eq!(
                plain,
                full.text,
                "extract_plain_text must match extract_page_text.text on {} page {page}",
                engine.backend_name()
            );
        }
        // Page validation errors preserved
        assert!(matches!(
            doc.extract_plain_text(0),
            Err(YejianError::PageOutOfRange { page: 0, .. })
        ));
        assert!(matches!(
            doc.extract_plain_text(doc.page_count() + 1),
            Err(YejianError::PageOutOfRange { .. })
        ));
    }

    // 2. Generated PDF with multi-line text, \r\n, \r, and \0 bytes
    let special_pdf = build_pdf_with_text_pages(&[
        &[b"First line with\r\nCRLF", b"Second\rCR line", b"Null\0Byte\0Test"],
        &[b"Plain page two", b"Another line for normalization check"],
    ]);
    for engine in [&pdfium, &hayro] {
        let doc = engine
            .open_bytes(special_pdf.clone(), "special-norm.pdf", None)
            .unwrap();
        for page in 1..=doc.page_count() {
            let plain = doc.extract_plain_text(page).unwrap();
            let full = doc.extract_page_text(page).unwrap();
            assert_eq!(
                plain,
                full.text,
                "normalized text mismatch on {} page {page}",
                engine.backend_name()
            );
            if engine.backend_kind() == BackendKind::Pdfium {
                assert!(
                    !plain.contains('\0') && !plain.contains('\r'),
                    "PDFium plain text must strip NUL and CR: {plain:?}"
                );
            }
        }
    }
}

#[test]
fn two_phase_search_exact_equivalence_with_search_page_text() {
    let pdfium = PdfEngine::pdfium_only().unwrap();
    let doc = pdfium.open_file(&sample_pdf_path(), None).unwrap();

    let mut case_sensitive_opts = SearchOptions::literal("Yejian");
    case_sensitive_opts.case_sensitive = true;

    let mut no_rects_opts = SearchOptions::literal("yejian");
    no_rects_opts.include_rects = false;

    let mut regex_no_rects = SearchOptions::regex_query(r"Yejian\s+PDF");
    regex_no_rects.include_rects = false;

    let mut clamped_opts = SearchOptions::literal("e");
    clamped_opts.max_matches = 4;

    let cases = vec![
        ("literal_ci_rects", SearchOptions::literal("yejian")),
        ("literal_cs_rects", case_sensitive_opts),
        ("literal_ci_no_rects", no_rects_opts),
        ("regex_rects", SearchOptions::regex_query(r"Yejian\s+PDF")),
        ("regex_no_rects", regex_no_rects),
        ("clamped_max_matches", clamped_opts),
    ];

    let all_pages: Vec<PageTextData> = (1..=doc.page_count())
        .map(|p| doc.extract_page_text(p).unwrap())
        .collect();

    for (label, opts) in cases {
        let doc_res = search_document(&doc, &opts).unwrap();
        let re = yejian_core::search::compile_search_regex(&opts).unwrap();
        let max_matches = opts.max_matches.clamp(1, 500);

        let mut expected_total = 0usize;
        let mut expected_matches = Vec::new();
        for page_data in &all_pages {
            if expected_total >= max_matches {
                break;
            }
            let remaining = max_matches - expected_total;
            if let Some(m) = yejian_core::search::search_page_text_with_regex(
                page_data,
                &re,
                opts.include_rects,
                remaining,
            ) {
                expected_total += m.count;
                expected_matches.push(m);
            }
        }

        assert_eq!(
            doc_res.total_matches, expected_total,
            "total_matches mismatch for case {label}"
        );
        assert_eq!(
            doc_res.matches, expected_matches,
            "matches mismatch for case {label}"
        );

        // For unclamped single-page comparisons, also check search_page_text directly
        if max_matches >= 30 {
            let direct_expected: Vec<PageSearchMatch> = all_pages
                .iter()
                .filter_map(|pd| search_page_text(pd, &opts).unwrap())
                .collect();
            if expected_total < max_matches {
                assert_eq!(
                    doc_res.matches, direct_expected,
                    "direct search_page_text mismatch for case {label}"
                );
            }
        }
    }
}

#[test]
fn page_range_and_reading_stats_limits_enforced() {
    // Valid ranges (ascending, reverse, boundary) remain accepted
    assert_eq!(
        parse_page_ranges("1-3,5,8-10", 10).unwrap(),
        vec![1, 2, 3, 5, 8, 9, 10]
    );
    assert_eq!(parse_page_ranges("3-1", 5).unwrap(), vec![3, 2, 1]);
    assert_eq!(
        parse_page_ranges_with_limit("1-5,10-8", 10, 8).unwrap(),
        vec![1, 2, 3, 4, 5, 10, 9, 8]
    );

    // Oversized single range is rejected
    assert!(matches!(
        parse_page_ranges("1-100000", 100_000),
        Err(YejianError::InvalidPageRange { .. })
    ));

    // Overflow-prone range (start = 1, end = u32::MAX) is rejected without panicking
    assert!(matches!(
        parse_page_ranges(&format!("1-{}", u32::MAX), u32::MAX),
        Err(YejianError::InvalidPageRange { .. })
    ));
    assert!(matches!(
        parse_page_ranges(&format!("{}-1", u32::MAX), u32::MAX),
        Err(YejianError::InvalidPageRange { .. })
    ));

    // Repeated ranges expanding past MAX_EXPANDED_PAGES are rejected
    let repeated = std::iter::repeat_n("1-100", 1000)
        .collect::<Vec<_>>()
        .join(",");
    assert!(matches!(
        parse_page_ranges(&repeated, 100),
        Err(YejianError::InvalidPageRange { .. })
    ));

    // Excessive comma-separated segments (> MAX_PAGE_RANGE_SEGMENTS) are rejected
    let too_many_segments = std::iter::repeat_n("1", MAX_PAGE_RANGE_SEGMENTS + 1)
        .collect::<Vec<_>>()
        .join(",");
    assert!(matches!(
        parse_page_ranges(&too_many_segments, 10),
        Err(YejianError::InvalidPageRange { .. })
    ));

    // Custom limit rejects both range and single-page overflows
    assert!(matches!(
        parse_page_ranges_with_limit("1-11", 20, 10),
        Err(YejianError::InvalidPageRange { .. })
    ));
    assert!(matches!(
        parse_page_ranges_with_limit("1-10,11", 20, 10),
        Err(YejianError::InvalidPageRange { .. })
    ));
    assert!(matches!(
        parse_page_ranges_with_limit("1", 10, 0),
        Err(YejianError::InvalidPageRange { .. })
    ));

    // split_pdf rejects SplitMode::Ranges exceeding MAX_SPLIT_RANGES
    let tmp = TempDir::new().unwrap();
    let sample = sample_pdf_path();
    let split_dir = tmp.path().join("split-too-many");
    let too_many_ranges: Vec<String> = (0..=MAX_SPLIT_RANGES).map(|_| "1".to_string()).collect();
    assert!(matches!(
        split_pdf(&sample, &split_dir, SplitMode::Ranges(too_many_ranges)),
        Err(YejianError::InvalidPageRange { .. })
    ));

    // ReadingStatsStore::record_session caps persisted pages_visited at MAX_TRACKED_VISITED_PAGES
    let stats = ReadingStatsStore::new(tmp.path());
    let doc_key = "huge-book.pdf::999999".to_string();
    for batch in 0..12u32 {
        let start = batch * 1000 + 1;
        let end = start + 999;
        stats
            .record_session(NewReadingSession {
                doc_key: doc_key.clone(),
                file_name: "huge-book.pdf".into(),
                file_path: None,
                total_pages: 20_000,
                started_at: now_iso8601(),
                ended_at: now_iso8601(),
                duration_secs: 60,
                start_page: start,
                end_page: end,
                visited_pages: (start..=end).collect(),
            })
            .unwrap();
    }
    let book = stats.get_book_stats(&doc_key).unwrap();
    assert_eq!(book.pages_visited.len(), MAX_TRACKED_VISITED_PAGES);
}

#[cfg(unix)]
#[test]
fn dangling_symlinks_and_loops_blocked_by_resolve_safe_local_path() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new().unwrap();
    let allowed = tmp.path().join("allowed");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&allowed).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let allowed_slice = std::slice::from_ref(&allowed);

    // 1. Dangling absolute file symlink escaping allowed_dirs
    let abs_escape = allowed.join("dangling-abs.pdf");
    symlink(outside.join("new-abs.pdf"), &abs_escape).unwrap();
    assert!(matches!(
        resolve_safe_local_path(abs_escape.to_str().unwrap(), allowed_slice),
        Err(YejianError::PathDenied { .. })
    ));

    // 2. Dangling relative file symlink escaping allowed_dirs
    let rel_escape = allowed.join("dangling-rel.pdf");
    symlink("../outside/new-rel.pdf", &rel_escape).unwrap();
    assert!(matches!(
        resolve_safe_local_path(rel_escape.to_str().unwrap(), allowed_slice),
        Err(YejianError::PathDenied { .. })
    ));

    // 3. Dangling intermediate directory symlink escaping allowed_dirs
    let dir_escape = allowed.join("dangling-dir");
    symlink(outside.join("missing-dir"), &dir_escape).unwrap();
    let nested_under_dir_escape = dir_escape.join("sub").join("out.pdf");
    assert!(matches!(
        resolve_safe_local_path(nested_under_dir_escape.to_str().unwrap(), allowed_slice),
        Err(YejianError::PathDenied { .. })
    ));

    // 4. Symlink chain ending outside allowed_dirs
    let chain_b = allowed.join("chain-b.pdf");
    let chain_a = allowed.join("chain-a.pdf");
    symlink("../outside/chained.pdf", &chain_b).unwrap();
    symlink(&chain_b, &chain_a).unwrap();
    assert!(matches!(
        resolve_safe_local_path(chain_a.to_str().unwrap(), allowed_slice),
        Err(YejianError::PathDenied { .. })
    ));

    // 5. Symlink + `..` traversal escaping allowed_dirs
    let sub_link = allowed.join("sub-link");
    symlink(outside.join("sub"), &sub_link).unwrap();
    let dotdot_escape = sub_link.join("..").join("escaped.pdf");
    assert!(matches!(
        resolve_safe_local_path(dotdot_escape.to_str().unwrap(), allowed_slice),
        Err(YejianError::PathDenied { .. })
    ));

    // 6. Self-referential and mutual symlink loops rejected cleanly with InvalidPath
    let self_loop = allowed.join("self-loop.pdf");
    symlink(&self_loop, &self_loop).unwrap();
    assert!(matches!(
        resolve_safe_local_path(self_loop.to_str().unwrap(), allowed_slice),
        Err(YejianError::InvalidPath(_))
    ));

    let loop_a = allowed.join("loop-a.pdf");
    let loop_b = allowed.join("loop-b.pdf");
    symlink(&loop_b, &loop_a).unwrap();
    symlink(&loop_a, &loop_b).unwrap();
    assert!(matches!(
        resolve_safe_local_path(loop_a.to_str().unwrap(), allowed_slice),
        Err(YejianError::InvalidPath(_))
    ));

    // 7. Valid dangling symlink whose target stays inside allowed_dirs is permitted
    let internal_dangling = allowed.join("internal-link.pdf");
    symlink("nested/created.pdf", &internal_dangling).unwrap();
    let resolved = resolve_safe_local_path(internal_dangling.to_str().unwrap(), allowed_slice)
        .expect("dangling symlink staying inside allowed_dirs should be allowed");
    assert!(resolved.ends_with(std::path::Path::new("nested").join("created.pdf")));
}

#[cfg(unix)]
#[test]
fn toolkit_writes_do_not_follow_dangling_symlinks_outside_allowed_dirs() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new().unwrap();
    let allowed = tmp.path().join("allowed");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&allowed).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let sample = allowed.join("sample.pdf");
    fs::copy(sample_pdf_path(), &sample).unwrap();

    // 1. Direct extract_pages against a dangling symlink replaces the symlink atomically
    //    without creating any file at the external target.
    let extract_outside = outside.join("extract-canary.pdf");
    let extract_link = allowed.join("extract-link.pdf");
    symlink(&extract_outside, &extract_link).unwrap();
    extract_pages(&sample, &extract_link, "1").unwrap();
    assert!(
        !extract_outside.exists(),
        "extract_pages must not create a file at the external symlink target"
    );
    assert!(
        !fs::symlink_metadata(&extract_link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "atomic rename should replace the symlink with a regular file"
    );

    // 2. Direct merge_pdfs against a dangling symlink never writes to the external target.
    let merge_outside = outside.join("merge-canary.pdf");
    let merge_link = allowed.join("merge-link.pdf");
    symlink(&merge_outside, &merge_link).unwrap();
    merge_pdfs(&[sample.as_path(), sample.as_path()], &merge_link, false).unwrap();
    assert!(
        !merge_outside.exists(),
        "merge_pdfs must not create a file at the external symlink target"
    );

    // 3. Direct rotate_pages_and_save against a dangling symlink never writes to the external target.
    let rotate_outside = outside.join("rotate-canary.pdf");
    let rotate_link = allowed.join("rotate-link.pdf");
    symlink(&rotate_outside, &rotate_link).unwrap();
    rotate_pages_and_save(&sample, &rotate_link, Some("1"), 90).unwrap();
    assert!(
        !rotate_outside.exists(),
        "rotate_pages_and_save must not create a file at the external symlink target"
    );

    // 4. split_pdf rejects a pre-existing dangling symlink matching `<stem>_part001.pdf`
    //    escaping output_dir with PathDenied and creates no external file.
    let split_dir = allowed.join("split-out");
    fs::create_dir_all(&split_dir).unwrap();
    let split_outside = outside.join("split-canary.pdf");
    let part1_link = split_dir.join("sample_part001.pdf");
    symlink(&split_outside, &part1_link).unwrap();
    let err = split_pdf(&sample, &split_dir, SplitMode::SinglePages)
        .expect_err("split_pdf must reject part filename symlink escaping output_dir");
    assert!(
        matches!(err, YejianError::PathDenied { .. }),
        "expected PathDenied, got: {err:?}"
    );
    assert!(
        !split_outside.exists(),
        "split_pdf must not create a file at the external symlink target"
    );
}