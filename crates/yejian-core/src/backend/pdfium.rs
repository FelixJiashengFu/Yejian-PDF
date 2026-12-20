//! Primary PDF engine backed by `pdfium-render 0.9.7` + `libpdfium`.
//!
//! Features:
//! - Automatic runtime discovery (`YEJIAN_PDFIUM_PATH`, `YEJIAN_PDFIUM_LIB_DIR`, exe dir,
//!   exe dir `vendor/pdfium`, macOS `.app` `../Frameworks`, `~/.local/share/yejian-pdf/pdfium`,
//!   system).
//! - Always sets `use_lcd_text_rendering(false)` to avoid ClearType color fringing under dark themes.
//! - Exact physical-pixel rendering up to 16384px + verified >250% tiled rendering.
//! - Line-ordered text extraction + exact char/word bounding boxes, image object boxes (>16px),
//!   recursive outline tree, page links, rotation, and encrypted PDF detection (never bypassed).

#[cfg_attr(target_arch = "wasm32", allow(unused_imports))]
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use pdfium_render::prelude::*;

use crate::backend::{
    BackendKind, CharBox, LinkTarget, NormRect, OutlineNode, PageLink, PageRotation, PageSizePt,
    PageTextData, PdfBackendImpl, PdfMetadata, PdfRect, RenderPageRequest, RenderTileRequest,
    RenderedBitmap, TextRect, clip_rects_to_tile, compute_render_dimensions, rotate_pixel_rect,
    rotate_rgba_image,
};
use crate::error::{Result, YejianError};
use crate::theme::PixelRect;

/// Process-wide PDFium library handle guarded by a mutex so C calls remain strictly serialized
/// across multi-threaded desktop workers and async MCP tasks.
struct PdfiumRuntime {
    pdfium: Pdfium,
    library_path: PathBuf,
    call_lock: Mutex<()>,
}

static PDFIUM_RUNTIME: OnceLock<std::result::Result<PdfiumRuntime, String>> = OnceLock::new();

#[cfg(not(target_arch = "wasm32"))]
fn candidate_library_paths() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut direct_files: Vec<PathBuf> = Vec::new();

    // 1. Explicit environment overrides
    for env_key in ["YEJIAN_PDFIUM_PATH", "YEJIAN_PDFIUM_LIB_DIR"] {
        if let Ok(val) = std::env::var(env_key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if p.is_file() {
                    direct_files.push(p);
                } else {
                    dirs.push(p.clone());
                    dirs.push(p.join("lib"));
                    dirs.push(p.join("bin"));
                }
            }
        }
    }

    // 2. Executable directory & macOS .app Frameworks
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        dirs.push(exe_dir.to_path_buf());
        dirs.push(exe_dir.join("vendor").join("pdfium"));
        dirs.push(exe_dir.join("..").join("Frameworks"));
    }

    // 3. Compile-time workspace manifest ancestor fallback (test builds only)
    #[cfg(test)]
    {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        if let Some(ws_root) = manifest_dir.parent().and_then(std::path::Path::parent) {
            dirs.push(ws_root.join("vendor").join("pdfium"));
            dirs.push(ws_root.join("vendor").join("pdfium").join("lib"));
            dirs.push(ws_root.join("vendor").join("pdfium").join("bin"));
        }
    }

    // 4. User-local shared installation directories
    if let Some(base) = directories::BaseDirs::new() {
        let home = base.home_dir();
        dirs.push(
            home.join(".local")
                .join("share")
                .join("yejian-pdf")
                .join("pdfium"),
        );
        dirs.push(
            home.join(".local")
                .join("share")
                .join("yejian-pdf")
                .join("lib"),
        );
        let local_data = base.data_local_dir();
        dirs.push(local_data.join("yejian-pdf").join("pdfium"));
        dirs.push(local_data.join("yejian-pdf").join("lib"));
    }

    // Expand directories into platform-specific library paths and deduplicate
    let mut result: Vec<PathBuf> = Vec::new();
    for f in direct_files {
        if !result.contains(&f) {
            result.push(f);
        }
    }
    for dir in dirs {
        let lib = Pdfium::pdfium_platform_library_name_at_path(&dir);
        if !result.contains(&lib) {
            result.push(lib);
        }
    }
    result
}

/// In the browser there is no PDFium dynamic library to load; the pure-Rust Hayro engine
/// renders instead.
#[cfg(target_arch = "wasm32")]
fn init_pdfium_runtime() -> &'static std::result::Result<PdfiumRuntime, String> {
    PDFIUM_RUNTIME.get_or_init(|| Err("PDFium is not available in the browser build".to_string()))
}

#[cfg(not(target_arch = "wasm32"))]
fn init_pdfium_runtime() -> &'static std::result::Result<PdfiumRuntime, String> {
    PDFIUM_RUNTIME.get_or_init(|| {
        let candidates = candidate_library_paths();
        let mut errors = Vec::new();

        for path in &candidates {
            if !path.exists() {
                continue;
            }
            match Pdfium::bind_to_library(path) {
                Ok(bindings) => {
                    tracing::info!("Loaded PDFium library from {}", path.display());
                    return Ok(PdfiumRuntime {
                        pdfium: Pdfium::new(bindings),
                        library_path: path.clone(),
                        call_lock: Mutex::new(()),
                    });
                }
                Err(e) => {
                    errors.push(format!("{}: {e}", path.display()));
                }
            }
        }

        // Last resort: system library path
        match Pdfium::bind_to_system_library() {
            Ok(bindings) => {
                let sys_name = PathBuf::from(Pdfium::pdfium_platform_library_name());
                tracing::info!("Loaded system PDFium library ({})", sys_name.display());
                Ok(PdfiumRuntime {
                    pdfium: Pdfium::new(bindings),
                    library_path: sys_name,
                    call_lock: Mutex::new(()),
                })
            }
            Err(sys_err) => {
                errors.push(format!("system library: {sys_err}"));
                Err(errors.join("; "))
            }
        }
    })
}

/// Ensure PDFium is initialized and return the path of the loaded dynamic library.
pub fn ensure_pdfium_initialized() -> std::result::Result<PathBuf, String> {
    init_pdfium_runtime()
        .as_ref()
        .map(|rt| rt.library_path.clone())
        .map_err(Clone::clone)
}

/// Wrapper making `PdfDocument<'static>` `Send` under strict external lock discipline.
/// Every access and `Drop` acquires `PdfiumRuntime::call_lock`.
struct LockedPdfDocument(Option<PdfDocument<'static>>);

// SAFETY: All operations on the wrapped `PdfDocument<'static>`, including `Drop`,
// execute exclusively while holding the process-wide `PdfiumRuntime::call_lock`.
unsafe impl Send for LockedPdfDocument {}

impl Drop for LockedPdfDocument {
    fn drop(&mut self) {
        if let Ok(rt) = init_pdfium_runtime() {
            let _guard = rt.call_lock.lock().unwrap_or_else(|e| e.into_inner());
            let _ = self.0.take();
        } else {
            let _ = self.0.take();
        }
    }
}

/// Opened PDFium document implementation.
pub(crate) struct PdfiumDocument {
    doc: Mutex<LockedPdfDocument>,
    page_count: u32,
}

impl PdfiumDocument {
    pub(crate) fn open(bytes: Vec<u8>, password: Option<&str>) -> Result<Self> {
        let rt = init_pdfium_runtime()
            .as_ref()
            .map_err(|e| YejianError::Backend(format!("PDFium unavailable: {e}")))?;

        let _global = rt.call_lock.lock().unwrap_or_else(|e| e.into_inner());
        let doc = rt
            .pdfium
            .load_pdf_from_byte_vec(bytes, password)
            .map_err(|err| map_pdfium_load_error(err, password.is_some()))?;
        let page_count = doc.pages().len() as u32;

        Ok(Self {
            doc: Mutex::new(LockedPdfDocument(Some(doc))),
            page_count,
        })
    }

    fn with_doc<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&PdfDocument<'static>) -> Result<T>,
    {
        let rt = init_pdfium_runtime()
            .as_ref()
            .map_err(|e| YejianError::Backend(format!("PDFium unavailable: {e}")))?;
        let _global = rt.call_lock.lock().unwrap_or_else(|e| e.into_inner());
        let guard = self.doc.lock().unwrap_or_else(|e| e.into_inner());
        let doc = guard
            .0
            .as_ref()
            .ok_or_else(|| YejianError::Backend("Document handle closed".to_string()))?;
        f(doc)
    }
}

fn map_pdfium_load_error(err: PdfiumError, had_password: bool) -> YejianError {
    if matches!(
        err,
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError)
    ) {
        return if had_password {
            YejianError::InvalidPassword
        } else {
            YejianError::PasswordRequired
        };
    }
    let msg = err.to_string();
    if msg.to_ascii_lowercase().contains("password") {
        if had_password {
            YejianError::InvalidPassword
        } else {
            YejianError::PasswordRequired
        }
    } else {
        YejianError::InvalidPdf(format!("PDFium failed to open document: {msg}"))
    }
}

fn collect_image_boxes_unrotated(
    page: &PdfPage<'_>,
    rendered_w: u32,
    rendered_h: u32,
) -> Vec<PixelRect> {
    let w_pt = page.width().value.max(1.0);
    let h_pt = page.height().value.max(1.0);
    let sx = rendered_w as f32 / w_pt;
    let sy = rendered_h as f32 / h_pt;

    let mut rects = Vec::new();
    for obj in page.objects().iter() {
        if obj.object_type() == PdfPageObjectType::Image
            && let Ok(b) = obj.bounds()
        {
            let x0 = (b.left().value * sx).clamp(0.0, rendered_w as f32).floor() as u32;
            let x1 = (b.right().value * sx).clamp(0.0, rendered_w as f32).ceil() as u32;
            // PDF Y is bottom-up, raster image Y is top-down
            let y0 = ((h_pt - b.top().value) * sy)
                .clamp(0.0, rendered_h as f32)
                .floor() as u32;
            let y1 = ((h_pt - b.bottom().value) * sy)
                .clamp(0.0, rendered_h as f32)
                .ceil() as u32;
            // Filter out micro 1x1..16x16 colormap/pattern strips
            if x1 > x0 + 16 && y1 > y0 + 16 {
                rects.push(PixelRect::new(x0, y0, x1, y1));
            }
        }
    }
    rects
}

fn walk_bookmark_tree(
    first: Option<PdfBookmark<'_>>,
    level: usize,
    depth_guard: usize,
) -> Vec<OutlineNode> {
    if depth_guard == 0 {
        return Vec::new();
    }
    let mut nodes = Vec::new();
    let mut cursor = first;
    while let Some(bm) = cursor {
        let title = bm.title().unwrap_or_default().trim().to_string();
        let page = bm
            .destination()
            .and_then(|d| d.page_index().ok())
            .map(|idx| (idx as u32) + 1);
        let children = walk_bookmark_tree(bm.first_child(), level + 1, depth_guard - 1);
        if !title.is_empty() || !children.is_empty() {
            nodes.push(OutlineNode {
                title,
                page,
                level,
                children,
            });
        }
        cursor = bm.next_sibling();
    }
    nodes
}

impl PdfBackendImpl for PdfiumDocument {
    fn backend_kind(&self) -> BackendKind {
        BackendKind::Pdfium
    }

    fn page_count(&self) -> u32 {
        self.page_count
    }

    fn page_size_pt(&self, page: u32) -> Result<PageSizePt> {
        self.with_doc(|doc| {
            let p = doc
                .pages()
                .get((page - 1) as PdfPageIndex)
                .map_err(|e| YejianError::Backend(e.to_string()))?;
            Ok(PageSizePt {
                width: p.width().value,
                height: p.height().value,
            })
        })
    }

    fn metadata(&self) -> Result<PdfMetadata> {
        self.with_doc(|doc| {
            let meta = doc.metadata();
            let get = |tag: PdfDocumentMetadataTagType| -> Option<String> {
                meta.get(tag)
                    .map(|t| t.value().trim().to_string())
                    .filter(|s| !s.is_empty())
            };
            Ok(PdfMetadata {
                title: get(PdfDocumentMetadataTagType::Title),
                author: get(PdfDocumentMetadataTagType::Author),
                subject: get(PdfDocumentMetadataTagType::Subject),
                keywords: get(PdfDocumentMetadataTagType::Keywords),
                creator: get(PdfDocumentMetadataTagType::Creator),
                producer: get(PdfDocumentMetadataTagType::Producer),
                creation_date: get(PdfDocumentMetadataTagType::CreationDate),
                modification_date: get(PdfDocumentMetadataTagType::ModificationDate),
            })
        })
    }

    fn outline(&self) -> Result<Vec<OutlineNode>> {
        self.with_doc(|doc| Ok(walk_bookmark_tree(doc.bookmarks().root(), 0, 16)))
    }

    fn page_links(&self, page: u32) -> Result<Vec<PageLink>> {
        self.with_doc(|doc| {
            let p = doc
                .pages()
                .get((page - 1) as PdfPageIndex)
                .map_err(|e| YejianError::Backend(e.to_string()))?;
            let pw = p.width().value.max(1.0);
            let ph = p.height().value.max(1.0);
            let mut out = Vec::new();

            for link in p.links().iter() {
                let target = if let Some(uri) = link
                    .action()
                    .and_then(|a| a.as_uri_action().and_then(|u| u.uri().ok()))
                    .map(|u| u.trim().to_string())
                    .filter(|u| !u.is_empty())
                {
                    Some(LinkTarget::Uri(uri))
                } else if let Some(dest_idx) = link.destination().and_then(|d| d.page_index().ok())
                {
                    Some(LinkTarget::InternalPage((dest_idx as u32) + 1))
                } else {
                    None
                };

                if let (Some(target), Ok(r)) = (target, link.rect()) {
                    let rect_pt = PdfRect {
                        left: r.left().value,
                        bottom: r.bottom().value,
                        right: r.right().value,
                        top: r.top().value,
                    };
                    let rect_norm = NormRect::from_pdf_rect(rect_pt, pw, ph);
                    out.push(PageLink {
                        rect_norm,
                        rect_pt,
                        target,
                    });
                }
            }
            Ok(out)
        })
    }

    fn extract_page_text(&self, page: u32) -> Result<PageTextData> {
        self.with_doc(|doc| {
            let p = doc
                .pages()
                .get((page - 1) as PdfPageIndex)
                .map_err(|e| YejianError::Backend(e.to_string()))?;
            let pw = p.width().value.max(1.0);
            let ph = p.height().value.max(1.0);

            let text_obj = p.text().map_err(|e| YejianError::Backend(e.to_string()))?;
            let pdf_chars = text_obj.chars();

            let mut text = String::with_capacity(pdf_chars.len());
            let mut chars = Vec::with_capacity(pdf_chars.len());

            // Build line-ordered text and 1:1 aligned CharBox entries
            let mut prev_was_cr = false;
            for c in pdf_chars.iter() {
                let Some(raw_ch) = c.unicode_char() else {
                    continue;
                };
                let Some(ch) = normalize_pdf_char(raw_ch, &mut prev_was_cr) else {
                    continue;
                };

                let rect_pt = c
                    .tight_bounds()
                    .or_else(|_| c.loose_bounds())
                    .map(|r| PdfRect {
                        left: r.left().value,
                        bottom: r.bottom().value,
                        right: r.right().value,
                        top: r.top().value,
                    })
                    .unwrap_or(PdfRect {
                        left: 0.0,
                        bottom: 0.0,
                        right: 0.0,
                        top: 0.0,
                    });
                let rect_norm = NormRect::from_pdf_rect(rect_pt, pw, ph);

                let byte_offset = text.len();
                let char_index = chars.len();
                text.push(ch);
                chars.push(CharBox {
                    ch,
                    byte_offset,
                    char_index,
                    rect_norm,
                    rect_pt,
                });
            }

            let words = group_chars_into_words(&chars);
            Ok(PageTextData {
                page,
                text,
                chars,
                words,
            })
        })
    }

    fn extract_plain_text(&self, page: u32) -> Result<String> {
        self.with_doc(|doc| {
            let p = doc
                .pages()
                .get((page - 1) as PdfPageIndex)
                .map_err(|e| YejianError::Backend(e.to_string()))?;

            let text_obj = p.text().map_err(|e| YejianError::Backend(e.to_string()))?;
            let pdf_chars = text_obj.chars();

            let mut text = String::with_capacity(pdf_chars.len());
            let mut prev_was_cr = false;
            for c in pdf_chars.iter() {
                let Some(raw_ch) = c.unicode_char() else {
                    continue;
                };
                let Some(ch) = normalize_pdf_char(raw_ch, &mut prev_was_cr) else {
                    continue;
                };
                text.push(ch);
            }
            Ok(text)
        })
    }

    fn image_object_boxes(
        &self,
        page: u32,
        rendered_w: u32,
        rendered_h: u32,
        rotation: PageRotation,
    ) -> Result<Vec<PixelRect>> {
        self.with_doc(|doc| {
            let p = doc
                .pages()
                .get((page - 1) as PdfPageIndex)
                .map_err(|e| YejianError::Backend(e.to_string()))?;
            let (unrot_w, unrot_h) = if rotation.swaps_axes() {
                (rendered_h, rendered_w)
            } else {
                (rendered_w, rendered_h)
            };
            let rects = collect_image_boxes_unrotated(&p, unrot_w, unrot_h)
                .into_iter()
                .map(|r| rotate_pixel_rect(r, unrot_w, unrot_h, rotation))
                .collect();
            Ok(rects)
        })
    }

    fn render_page(&self, req: &RenderPageRequest) -> Result<RenderedBitmap> {
        self.with_doc(|doc| {
            let p = doc
                .pages()
                .get((req.page - 1) as PdfPageIndex)
                .map_err(|e| YejianError::Backend(e.to_string()))?;
            let w_pt = p.width().value;
            let h_pt = p.height().value;
            let (_scale, unrot_w, unrot_h) = compute_render_dimensions(w_pt, h_pt, req);

            let cfg = PdfRenderConfig::new()
                .set_fixed_size(unrot_w as Pixels, unrot_h as Pixels)
                .render_annotations(true)
                .render_form_data(true)
                .use_lcd_text_rendering(false)
                .set_text_smoothing(true)
                .set_image_smoothing(true)
                .set_path_smoothing(true)
                .set_clear_color(PdfColor::WHITE);

            let bmp = p
                .render_with_config(&cfg)
                .map_err(|e| YejianError::Backend(format!("PDFium page render failed: {e}")))?;
            let raw_img = bmp
                .as_image()
                .map_err(|e| YejianError::Backend(format!("PDFium bitmap decode failed: {e}")))?
                .to_rgba8();

            let actual_unrot_w = raw_img.width();
            let actual_unrot_h = raw_img.height();

            let image_rects = if req.include_image_boxes {
                collect_image_boxes_unrotated(&p, actual_unrot_w, actual_unrot_h)
                    .into_iter()
                    .map(|r| rotate_pixel_rect(r, actual_unrot_w, actual_unrot_h, req.rotation))
                    .collect()
            } else {
                Vec::new()
            };

            let image = rotate_rgba_image(raw_img, req.rotation);
            let width = image.width();
            let height = image.height();

            Ok(RenderedBitmap {
                width,
                height,
                full_width: width,
                full_height: height,
                image,
                image_rects,
                backend: BackendKind::Pdfium,
            })
        })
    }

    fn render_tile(&self, req: &RenderTileRequest) -> Result<RenderedBitmap> {
        self.with_doc(|doc| {
            let p = doc
                .pages()
                .get((req.page - 1) as PdfPageIndex)
                .map_err(|e| YejianError::Backend(e.to_string()))?;
            let w_pt = p.width().value.max(1.0);
            let h_pt = p.height().value.max(1.0);
            let scale = req.scale.max(0.25);

            let unrot_full_w = (w_pt * scale).round().max(1.0) as u32;
            let unrot_full_h = (h_pt * scale).round().max(1.0) as u32;
            let (rot_full_w, rot_full_h) = if req.rotation.swaps_axes() {
                (unrot_full_h, unrot_full_w)
            } else {
                (unrot_full_w, unrot_full_h)
            };

            let rx0 = req.tile_x.min(rot_full_w.saturating_sub(1));
            let ry0 = req.tile_y.min(rot_full_h.saturating_sub(1));
            let rw = req.tile_width.min(rot_full_w.saturating_sub(rx0)).max(1);
            let rh = req.tile_height.min(rot_full_h.saturating_sub(ry0)).max(1);
            let rx1 = rx0 + rw;
            let ry1 = ry0 + rh;

            // Map requested rotated tile back to unrotated page coordinates
            let (ux, uy, uw, uh) = match req.rotation {
                PageRotation::Deg0 => (rx0, ry0, rw, rh),
                PageRotation::Deg90 => (ry0, unrot_full_h.saturating_sub(rx1), rh, rw),
                PageRotation::Deg180 => (
                    unrot_full_w.saturating_sub(rx1),
                    unrot_full_h.saturating_sub(ry1),
                    rw,
                    rh,
                ),
                PageRotation::Deg270 => (unrot_full_w.saturating_sub(ry1), rx0, rh, rw),
            };

            // Verified pdfium-render 0.9.7 tiled rendering recipe:
            // set_fixed_size + clip + render_form_data(false) + use_lcd_text_rendering(false) + reset_matrix
            let tile_cfg = PdfRenderConfig::new()
                .set_fixed_size(uw as Pixels, uh as Pixels)
                .clip(0, 0, uw as Pixels, uh as Pixels)
                .render_annotations(true)
                .render_form_data(false)
                .use_lcd_text_rendering(false)
                .set_text_smoothing(true)
                .set_image_smoothing(true)
                .set_path_smoothing(true)
                .set_clear_color(PdfColor::WHITE)
                .reset_matrix(PdfMatrix::new(
                    scale,
                    0.0,
                    0.0,
                    scale,
                    -(ux as f32),
                    -(uy as f32),
                ))
                .map_err(|e| YejianError::Backend(format!("PDFium tile matrix error: {e}")))?;

            let tile_bmp = p
                .render_with_config(&tile_cfg)
                .map_err(|e| YejianError::Backend(format!("PDFium tile render failed: {e}")))?;
            let raw_tile = tile_bmp
                .as_image()
                .map_err(|e| YejianError::Backend(format!("PDFium tile decode failed: {e}")))?
                .to_rgba8();

            let image = rotate_rgba_image(raw_tile, req.rotation);

            let image_rects = if req.include_image_boxes {
                let page_rects: Vec<PixelRect> =
                    collect_image_boxes_unrotated(&p, unrot_full_w, unrot_full_h)
                        .into_iter()
                        .map(|r| rotate_pixel_rect(r, unrot_full_w, unrot_full_h, req.rotation))
                        .collect();
                clip_rects_to_tile(&page_rects, rx0, ry0, image.width(), image.height())
            } else {
                Vec::new()
            };

            Ok(RenderedBitmap {
                width: image.width(),
                height: image.height(),
                full_width: rot_full_w,
                full_height: rot_full_h,
                image,
                image_rects,
                backend: BackendKind::Pdfium,
            })
        })
    }
}

/// Group consecutive non-whitespace characters on the same visual line into word `TextRect`s.
fn group_chars_into_words(chars: &[CharBox]) -> Vec<TextRect> {
    let mut words = Vec::new();
    let mut current: Option<(String, usize, usize, NormRect, PdfRect)> = None;

    for c in chars {
        if c.ch.is_whitespace() {
            if let Some((text, start_char, end_char, rect_norm, rect_pt)) = current.take() {
                words.push(TextRect {
                    text,
                    start_char,
                    end_char,
                    rect_norm,
                    rect_pt,
                });
            }
            continue;
        }

        let same_line = current.as_ref().is_some_and(|(_, _, _, rn, _)| {
            let cy_prev = rn.y + rn.height * 0.5;
            let cy_curr = c.rect_norm.y + c.rect_norm.height * 0.5;
            let max_h = rn.height.max(c.rect_norm.height).max(0.008);
            (cy_prev - cy_curr).abs() <= max_h * 0.8
        });

        if same_line && let Some((ref mut txt, _, ref mut end_c, ref mut rn, ref mut rp)) = current
        {
            txt.push(c.ch);
            *end_c = c.char_index + 1;
            *rn = rn.union(c.rect_norm);
            *rp = rp.union(c.rect_pt);
        } else {
            if let Some((text, start_char, end_char, rect_norm, rect_pt)) = current.take() {
                words.push(TextRect {
                    text,
                    start_char,
                    end_char,
                    rect_norm,
                    rect_pt,
                });
            }
            let mut s = String::new();
            s.push(c.ch);
            current = Some((s, c.char_index, c.char_index + 1, c.rect_norm, c.rect_pt));
        }
    }

    if let Some((text, start_char, end_char, rect_norm, rect_pt)) = current {
        words.push(TextRect {
            text,
            start_char,
            end_char,
            rect_norm,
            rect_pt,
        });
    }

    words
}

/// Normalize a single PDFium Unicode character by stripping NUL (`\0`) and
/// collapsing `\r\n` and standalone `\r` into `\n`.
#[inline]
fn normalize_pdf_char(raw_ch: char, prev_was_cr: &mut bool) -> Option<char> {
    if raw_ch == '\0' {
        return None;
    }
    if raw_ch == '\n' && *prev_was_cr {
        *prev_was_cr = false;
        return None;
    }
    if raw_ch == '\r' {
        *prev_was_cr = true;
        Some('\n')
    } else {
        *prev_was_cr = false;
        Some(raw_ch)
    }
}

#[cfg(test)]
mod tests {
    #[cfg(not(target_arch = "wasm32"))]
    use super::candidate_library_paths;
    use super::normalize_pdf_char;
    #[cfg(not(target_arch = "wasm32"))]
    use std::path::PathBuf;

    #[cfg(not(target_arch = "wasm32"))]
    struct CwdGuard(PathBuf);

    #[cfg(not(target_arch = "wasm32"))]
    impl Drop for CwdGuard {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.0);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn candidate_library_paths_excludes_cwd_and_ancestors() {
        let original_cwd = std::env::current_dir().expect("current_dir should succeed");
        let _guard = CwdGuard(original_cwd);

        let temp = tempfile::tempdir().expect("tempdir should succeed");
        let ancestor = temp.path().join("ancestor");
        let workdir = ancestor.join("untrusted");
        std::fs::create_dir_all(ancestor.join("vendor").join("pdfium")).unwrap();
        std::fs::create_dir_all(workdir.join("vendor").join("pdfium")).unwrap();

        std::env::set_current_dir(&workdir).expect("set_current_dir should succeed");
        let current_cwd = std::env::current_dir().expect("current_dir after chdir should succeed");
        let current_ancestor = current_cwd
            .parent()
            .expect("workdir should have a parent directory");

        let candidates = candidate_library_paths();
        for candidate in &candidates {
            assert!(
                !candidate.starts_with(&current_cwd)
                    && !candidate.starts_with(current_ancestor)
                    && !candidate.starts_with(temp.path()),
                "unexpected CWD/ancestor candidate path: {}",
                candidate.display()
            );
        }
    }

    fn normalize_str(input: &str) -> String {
        let mut out = String::with_capacity(input.len());
        let mut prev_was_cr = false;
        for raw_ch in input.chars() {
            if let Some(ch) = normalize_pdf_char(raw_ch, &mut prev_was_cr) {
                out.push(ch);
            }
        }
        out
    }

    #[test]
    fn normalize_pdf_char_handles_crlf_cr_and_nul() {
        assert_eq!(normalize_str("hello\r\nworld"), "hello\nworld");
        assert_eq!(normalize_str("line1\rline2\r"), "line1\nline2\n");
        assert_eq!(normalize_str("a\0b\0\r\n\0c"), "ab\nc");
        assert_eq!(normalize_str("a\r\0\nb"), "a\nb");
        assert_eq!(normalize_str("a\r\r\nb"), "a\n\nb");
        assert_eq!(normalize_str("页间\r\nPDF\0阅读器"), "页间\nPDF阅读器");
    }
}
