//! Pure-Rust zero-dependency PDF fallback engine backed by `hayro 0.9.0`
//! (`embed-cmaps`, `embed-fonts`) + `lopdf 0.48.0` for metadata & encryption checks.
//!
//! Automatically activated whenever `libpdfium` is not found at runtime.

#[cfg(test)]
use std::cell::Cell;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use hayro::hayro_interpret::{InterpreterSettings, TransformExt as _};
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf as HayroPdf};
use hayro::vello_cpu::kurbo::Affine;
use hayro::vello_cpu::{Pixmap, RenderContext};
use image::RgbaImage;

use crate::backend::{
    BackendKind, OutlineNode, PageLink, PageRotation, PageSizePt, PageTextData, PdfBackendImpl,
    PdfMetadata, RenderPageRequest, RenderTileRequest, RenderedBitmap, compute_render_dimensions,
    rotate_rgba_image,
};
use crate::error::{Result, YejianError};
use crate::theme::PixelRect;

#[cfg(test)]
thread_local! {
    static THREAD_LOPDF_LOAD_COUNT: Cell<usize> = const { Cell::new(0) };
}

/// Pure-Rust fallback document backed by `hayro 0.9.0`.
pub(crate) struct HayroDocument {
    pdf: HayroPdf,
    bytes: Arc<Vec<u8>>,
    password: Option<String>,
    page_count: u32,
    lopdf_doc: OnceLock<Option<lopdf::Document>>,
    #[cfg(test)]
    lopdf_load_count: AtomicUsize,
}

impl HayroDocument {
    pub(crate) fn open(bytes: Vec<u8>, password: Option<&str>) -> Result<Self> {
        let arc_bytes = Arc::new(bytes);
        let pdf = HayroPdf::new_with_password(Arc::clone(&arc_bytes), password.unwrap_or(""))
            .map_err(|e| match e {
                LoadPdfError::Decryption(DecryptionError::PasswordProtected) => {
                    if password.is_some() {
                        YejianError::InvalidPassword
                    } else {
                        YejianError::PasswordRequired
                    }
                }
                LoadPdfError::Decryption(other) => YejianError::Backend(format!(
                    "Hayro failed to decrypt PDF ({other:?}); install libpdfium via scripts/fetch-pdfium.{{sh,ps1}}"
                )),
                LoadPdfError::Invalid => {
                    YejianError::InvalidPdf("Hayro failed to parse PDF (invalid document)".to_string())
                }
            })?;
        let page_count = pdf.pages().len() as u32;

        Ok(Self {
            pdf,
            bytes: arc_bytes,
            password: password.map(ToOwned::to_owned),
            page_count,
            lopdf_doc: OnceLock::new(),
            #[cfg(test)]
            lopdf_load_count: AtomicUsize::new(0),
        })
    }

    /// Lazily parses and decrypts `self.bytes` into a `lopdf::Document` at most once.
    fn lopdf_document(&self) -> Option<&lopdf::Document> {
        self.lopdf_doc
            .get_or_init(|| {
                #[cfg(test)]
                {
                    self.lopdf_load_count.fetch_add(1, Ordering::Relaxed);
                    THREAD_LOPDF_LOAD_COUNT.with(|c| c.set(c.get() + 1));
                }
                lopdf::Document::load_mem(&self.bytes)
                    .ok()
                    .and_then(|mut doc| {
                        if doc.is_encrypted() {
                            let pwd = self.password.as_deref().unwrap_or("");
                            doc.decrypt(pwd).ok()?;
                        }
                        Some(doc)
                    })
            })
            .as_ref()
    }
}

fn pixmap_to_rgba(pixmap: Pixmap) -> RgbaImage {
    let w = u32::from(pixmap.width());
    let h = u32::from(pixmap.height());
    let mut raw = Vec::with_capacity(pixmap.data().len() * 4);
    for px in pixmap.data() {
        let a = px.a;
        if a == 255 || a == 0 {
            raw.extend_from_slice(&[px.r, px.g, px.b, a]);
        } else {
            let af = f32::from(a) / 255.0;
            raw.push((f32::from(px.r) / af).round().clamp(0.0, 255.0) as u8);
            raw.push((f32::from(px.g) / af).round().clamp(0.0, 255.0) as u8);
            raw.push((f32::from(px.b) / af).round().clamp(0.0, 255.0) as u8);
            raw.push(a);
        }
    }
    RgbaImage::from_raw(w, h, raw).unwrap_or_else(|| RgbaImage::new(w.max(1), h.max(1)))
}

fn decode_pdf_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[hi, lo]| u16::from_be_bytes([hi, lo]))
            .collect();
        let s = String::from_utf16_lossy(&u16s).trim().to_string();
        (!s.is_empty()).then_some(s)
    } else {
        let s = String::from_utf8_lossy(bytes).trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

impl PdfBackendImpl for HayroDocument {
    fn backend_kind(&self) -> BackendKind {
        BackendKind::HayroFallback
    }

    fn page_count(&self) -> u32 {
        self.page_count
    }

    fn page_size_pt(&self, page: u32) -> Result<PageSizePt> {
        let pages = self.pdf.pages();
        let p = pages
            .get((page - 1) as usize)
            .ok_or(YejianError::PageOutOfRange {
                page,
                total_pages: self.page_count,
            })?;
        let (width, height) = p.render_dimensions();
        Ok(PageSizePt { width, height })
    }

    fn metadata(&self) -> Result<PdfMetadata> {
        let meta = self.pdf.metadata();
        let fmt_dt = |dt: &hayro::hayro_syntax::object::DateTime| -> String {
            format!(
                "D:{:04}{:02}{:02}{:02}{:02}{:02}",
                dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second
            )
        };
        Ok(PdfMetadata {
            title: meta.title.as_deref().and_then(decode_pdf_bytes),
            author: meta.author.as_deref().and_then(decode_pdf_bytes),
            subject: meta.subject.as_deref().and_then(decode_pdf_bytes),
            keywords: meta.keywords.as_deref().and_then(decode_pdf_bytes),
            creator: meta.creator.as_deref().and_then(decode_pdf_bytes),
            producer: meta.producer.as_deref().and_then(decode_pdf_bytes),
            creation_date: meta.creation_date.as_ref().map(fmt_dt),
            modification_date: meta.modification_date.as_ref().map(fmt_dt),
        })
    }

    fn outline(&self) -> Result<Vec<OutlineNode>> {
        // Hayro is a pure rasterizer; full outline extraction requires PDFium.
        Ok(Vec::new())
    }

    fn page_links(&self, _page: u32) -> Result<Vec<PageLink>> {
        Ok(Vec::new())
    }

    fn extract_page_text(&self, page: u32) -> Result<PageTextData> {
        let text = self.extract_plain_text(page)?;
        Ok(PageTextData {
            page,
            text,
            chars: Vec::new(),
            words: Vec::new(),
        })
    }

    fn extract_plain_text(&self, page: u32) -> Result<String> {
        // Basic text fallback via lazily cached lopdf::Document when PDFium is absent
        let text = self
            .lopdf_document()
            .and_then(|doc| doc.extract_text(&[page]).ok())
            .unwrap_or_default();
        Ok(text)
    }

    fn image_object_boxes(
        &self,
        _page: u32,
        _rendered_w: u32,
        _rendered_h: u32,
        _rotation: PageRotation,
    ) -> Result<Vec<PixelRect>> {
        Ok(Vec::new())
    }

    fn render_page(&self, req: &RenderPageRequest) -> Result<RenderedBitmap> {
        let pages = self.pdf.pages();
        let p = pages
            .get((req.page - 1) as usize)
            .ok_or(YejianError::PageOutOfRange {
                page: req.page,
                total_pages: self.page_count,
            })?;
        let (w_pt, h_pt) = p.render_dimensions();
        let (scale, _unrot_w, _unrot_h) = compute_render_dimensions(w_pt, h_pt, req);

        let cache = hayro::RenderCache::new();
        let interp_settings = InterpreterSettings::default();
        let render_settings = hayro::RenderSettings::default();
        let pixmap = hayro::render(
            p,
            &cache,
            &interp_settings,
            &render_settings,
            &hayro::PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: hayro::vello_cpu::color::palette::css::WHITE,
            },
        );

        let image = rotate_rgba_image(pixmap_to_rgba(pixmap), req.rotation);
        let width = image.width();
        let height = image.height();

        Ok(RenderedBitmap {
            width,
            height,
            full_width: width,
            full_height: height,
            image,
            image_rects: Vec::new(),
            backend: BackendKind::HayroFallback,
        })
    }

    fn render_tile(&self, req: &RenderTileRequest) -> Result<RenderedBitmap> {
        let pages = self.pdf.pages();
        let p = pages
            .get((req.page - 1) as usize)
            .ok_or(YejianError::PageOutOfRange {
                page: req.page,
                total_pages: self.page_count,
            })?;
        let (w_pt, h_pt) = p.render_dimensions();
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

        let tw_u16 = uw.min(u32::from(u16::MAX)) as u16;
        let th_u16 = uh.min(u32::from(u16::MAX)) as u16;
        let mut ctx = RenderContext::new(tw_u16, th_u16);
        let cache = hayro::RenderCache::new();
        let interp_settings = InterpreterSettings::default();
        let render_settings = hayro::RenderSettings::default();

        let transform = Affine::translate((-(ux as f64), -(uy as f64)))
            * Affine::scale(f64::from(scale))
            * p.initial_transform(true).to_kurbo();

        hayro::render_into(
            p,
            &cache,
            &interp_settings,
            &render_settings,
            &mut ctx,
            transform,
        );
        ctx.flush();

        let mut pixmap = Pixmap::new(ctx.width(), ctx.height());
        ctx.render_with(
            &mut pixmap,
            &mut hayro::vello_cpu::Resources::default(),
            hayro::vello_cpu::RasterizerSettings {
                target_init: hayro::vello_cpu::TargetInit::Clear(
                    hayro::vello_cpu::color::palette::css::WHITE,
                ),
                ..Default::default()
            },
        );

        let image = rotate_rgba_image(pixmap_to_rgba(pixmap), req.rotation);
        Ok(RenderedBitmap {
            width: image.width(),
            height: image.height(),
            full_width: rot_full_w,
            full_height: rot_full_h,
            image,
            image_rects: Vec::new(),
            backend: BackendKind::HayroFallback,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Barrier;

    use super::*;
    use crate::backend::PdfEngine;
    use crate::search::{SearchOptions, search_document};

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf()
    }

    fn sample_pdf_bytes() -> Vec<u8> {
        fs::read(repo_root().join("mcp/assets/sample-yejian.pdf")).unwrap()
    }

    fn encrypt_pdf_bytes(bytes: &[u8], user_password: &str) -> Vec<u8> {
        let mut doc = lopdf::Document::load_mem(bytes).unwrap();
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
        let state = lopdf::encryption::EncryptionState::try_from(
            lopdf::encryption::EncryptionVersion::V2 {
                document: &doc,
                owner_password: "owner-password",
                user_password,
                key_length: 128,
                permissions: lopdf::encryption::Permissions::PRINTABLE,
            },
        )
        .unwrap();
        doc.encrypt(&state).unwrap();
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    fn expected_lopdf_text(bytes: &[u8], password: Option<&str>, page: u32) -> String {
        lopdf::Document::load_mem(bytes)
            .ok()
            .and_then(|mut doc| {
                if doc.is_encrypted() {
                    doc.decrypt(password.unwrap_or("")).ok()?;
                }
                doc.extract_text(&[page]).ok()
            })
            .unwrap_or_default()
    }

    fn reset_thread_lopdf_loads() {
        THREAD_LOPDF_LOAD_COUNT.with(|c| c.set(0));
    }

    fn thread_lopdf_loads() -> usize {
        THREAD_LOPDF_LOAD_COUNT.with(Cell::get)
    }

    #[test]
    fn render_only_session_skips_lopdf_parsing() {
        let doc = HayroDocument::open(sample_pdf_bytes(), None).unwrap();
        assert_eq!(doc.lopdf_load_count.load(Ordering::Relaxed), 0);
        assert!(doc.lopdf_doc.get().is_none());

        let _ = doc.page_size_pt(1).unwrap();
        let _ = doc.metadata().unwrap();
        let _ = doc
            .render_page(&RenderPageRequest::at_scale(1, 1.0))
            .unwrap();

        assert_eq!(doc.lopdf_load_count.load(Ordering::Relaxed), 0);
        assert!(doc.lopdf_doc.get().is_none());
    }

    #[test]
    fn extract_page_text_parses_lopdf_once_and_matches_direct_extraction() {
        let bytes = sample_pdf_bytes();
        let doc = HayroDocument::open(bytes.clone(), None).unwrap();

        for page in 1..=doc.page_count() {
            let extracted = doc.extract_page_text(page).unwrap();
            assert_eq!(extracted.page, page);
            assert_eq!(extracted.text, expected_lopdf_text(&bytes, None, page));
            assert!(extracted.chars.is_empty());
            assert!(extracted.words.is_empty());
        }

        // Repeated extraction across pages must reuse the single cached lopdf::Document.
        for page in 1..=doc.page_count() {
            let extracted = doc.extract_page_text(page).unwrap();
            assert_eq!(extracted.text, expected_lopdf_text(&bytes, None, page));
        }
        assert_eq!(doc.lopdf_load_count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn encrypted_pdf_decrypts_lopdf_once_and_matches_direct_extraction() {
        let password = "yejian-user-pass";
        let enc_bytes = encrypt_pdf_bytes(&sample_pdf_bytes(), password);
        let doc = HayroDocument::open(enc_bytes.clone(), Some(password)).unwrap();
        assert_eq!(doc.lopdf_load_count.load(Ordering::Relaxed), 0);

        for page in 1..=doc.page_count() {
            let extracted = doc.extract_page_text(page).unwrap();
            assert_eq!(extracted.page, page);
            assert_eq!(
                extracted.text,
                expected_lopdf_text(&enc_bytes, Some(password), page)
            );
            assert!(extracted.chars.is_empty());
            assert!(extracted.words.is_empty());
        }

        assert_eq!(doc.lopdf_load_count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn concurrent_extract_page_text_initializes_once_without_races() {
        let bytes = sample_pdf_bytes();
        let expected: Vec<String> = (1..=3)
            .map(|p| expected_lopdf_text(&bytes, None, p))
            .collect();
        let doc = Arc::new(HayroDocument::open(bytes, None).unwrap());

        let threads = 8usize;
        let barrier = Arc::new(Barrier::new(threads));

        std::thread::scope(|scope| {
            for tid in 0..threads {
                let doc = Arc::clone(&doc);
                let barrier = Arc::clone(&barrier);
                let expected = &expected;
                scope.spawn(move || {
                    barrier.wait();
                    for round in 0..3 {
                        let page = ((tid + round) % 3) as u32 + 1;
                        let data = doc.extract_page_text(page).unwrap();
                        assert_eq!(data.page, page);
                        assert_eq!(data.text, expected[(page - 1) as usize]);
                        assert!(data.chars.is_empty());
                        assert!(data.words.is_empty());
                    }
                });
            }
        });

        assert_eq!(doc.lopdf_load_count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn search_document_on_hayro_only_parses_lopdf_once_across_all_pages() {
        let engine = PdfEngine::hayro_only();
        let sample_doc = engine
            .open_bytes(sample_pdf_bytes(), "sample-yejian.pdf", None)
            .unwrap();

        reset_thread_lopdf_loads();
        let sample_res = search_document(&sample_doc, &SearchOptions::literal("yejian")).unwrap();
        assert_eq!(sample_res.searched_from, 1);
        assert_eq!(sample_res.searched_to, 3);
        assert_eq!(thread_lopdf_loads(), 1);

        let demo_path = repo_root().join("media/demo/nahan-luxun.pdf");
        if demo_path.exists() {
            let demo_doc = engine.open_file(&demo_path, None).unwrap();
            reset_thread_lopdf_loads();

            let mut opts = SearchOptions::literal("希望");
            opts.start_page = Some(1);
            opts.end_page = Some(20);
            let res = search_document(&demo_doc, &opts).unwrap();

            assert_eq!(res.searched_from, 1);
            assert_eq!(res.searched_to, 20);
            assert_eq!(res.total_matches, 3);
            assert_eq!(thread_lopdf_loads(), 1);
        }
    }
}
