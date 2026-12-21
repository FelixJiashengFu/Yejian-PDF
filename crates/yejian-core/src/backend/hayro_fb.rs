//! Pure-Rust zero-dependency PDF fallback engine backed by `hayro 0.9.0`
//! (`embed-cmaps`, `embed-fonts`) + `lopdf 0.48.0` for metadata & encryption checks.
//!
//! Automatically activated whenever `libpdfium` is not found at runtime.

#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use hayro::RenderCache;
use hayro::hayro_interpret::{InterpreterSettings, TransformExt as _};
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf as HayroPdf};
use hayro::vello_cpu::kurbo::Affine;
use hayro::vello_cpu::{Pixmap, RenderContext, Resources};
use image::RgbaImage;
use self_cell::self_cell;

use crate::backend::{
    BackendKind, OutlineNode, PageLink, PageRotation, PageSizePt, PageTextData, PdfBackendImpl,
    PdfMetadata, RenderPageRequest, RenderTileRequest, RenderedBitmap, compute_render_dimensions,
    compute_tile_geometry, rotate_rgba_image,
};
use crate::error::{Result, YejianError};
use crate::theme::PixelRect;

#[cfg(test)]
thread_local! {
    static THREAD_LOPDF_LOAD_COUNT: Cell<usize> = const { Cell::new(0) };
}

/// Maximum number of `HayroDocument` render caches retained per thread.
const MAX_CACHED_DOCS_PER_THREAD: usize = 2;

/// Number of renders per cached document entry before resetting its `hayro::RenderCache`
/// and `vello_cpu::Resources` to bound memory growth from hayro's internal `GlyphCache`.
const MAX_RENDERS_BEFORE_RESET: u32 = 200;

static NEXT_DOC_ID: AtomicU64 = AtomicU64::new(1);

self_cell!(
    struct CachedHayroState {
        owner: Arc<HayroPdf>,
        #[not_covariant]
        dependent: RenderCache,
    }
);

struct ThreadCacheEntry {
    doc_id: u64,
    alive: Arc<AtomicBool>,
    state: CachedHayroState,
    resources: Resources,
    render_count: u32,
}

impl ThreadCacheEntry {
    fn new(doc_id: u64, alive: &Arc<AtomicBool>, pdf: &Arc<HayroPdf>) -> Self {
        Self {
            doc_id,
            alive: Arc::clone(alive),
            state: CachedHayroState::new(Arc::clone(pdf), |_| hayro::RenderCache::new()),
            resources: Resources::default(),
            render_count: 0,
        }
    }

    fn reset(&mut self, pdf: &Arc<HayroPdf>) {
        self.state = CachedHayroState::new(Arc::clone(pdf), |_| hayro::RenderCache::new());
        self.resources = Resources::default();
        self.render_count = 0;
    }
}

#[cfg(test)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct ThreadCacheStats {
    hits: usize,
    misses: usize,
    evictions: usize,
    resets: usize,
    pruned: usize,
}

struct ThreadRenderCache {
    /// Entries ordered from least-recently-used (index 0) to most-recently-used (last).
    entries: Vec<ThreadCacheEntry>,
    max_docs: usize,
    max_renders_before_reset: u32,
    #[cfg(test)]
    stats: ThreadCacheStats,
}

impl ThreadRenderCache {
    fn new() -> Self {
        Self {
            entries: Vec::with_capacity(MAX_CACHED_DOCS_PER_THREAD),
            max_docs: MAX_CACHED_DOCS_PER_THREAD,
            max_renders_before_reset: MAX_RENDERS_BEFORE_RESET,
            #[cfg(test)]
            stats: ThreadCacheStats::default(),
        }
    }

    fn prune_dead(&mut self) {
        #[cfg(test)]
        let before = self.entries.len();
        self.entries
            .retain(|entry| entry.alive.load(Ordering::Acquire));
        #[cfg(test)]
        {
            self.stats.pruned += before - self.entries.len();
        }
    }

    fn remove(&mut self, doc_id: u64) {
        self.entries.retain(|entry| entry.doc_id != doc_id);
    }

    fn get_or_insert_mut(
        &mut self,
        doc_id: u64,
        alive: &Arc<AtomicBool>,
        pdf: &Arc<HayroPdf>,
    ) -> &mut ThreadCacheEntry {
        self.prune_dead();

        if let Some(pos) = self.entries.iter().position(|entry| entry.doc_id == doc_id) {
            if pos + 1 != self.entries.len() {
                let entry = self.entries.remove(pos);
                self.entries.push(entry);
            }
            let entry = self
                .entries
                .last_mut()
                .expect("entry was just found in cache");
            if entry.render_count >= self.max_renders_before_reset {
                entry.reset(pdf);
                #[cfg(test)]
                {
                    self.stats.resets += 1;
                }
            } else {
                #[cfg(test)]
                {
                    self.stats.hits += 1;
                }
            }
            entry.render_count = entry.render_count.saturating_add(1);
            return entry;
        }

        #[cfg(test)]
        {
            self.stats.misses += 1;
        }

        let cap = self.max_docs.max(1);
        while self.entries.len() >= cap {
            self.entries.remove(0);
            #[cfg(test)]
            {
                self.stats.evictions += 1;
            }
        }

        let mut entry = ThreadCacheEntry::new(doc_id, alive, pdf);
        entry.render_count = 1;
        self.entries.push(entry);
        self.entries
            .last_mut()
            .expect("entry was just pushed to cache")
    }
}

thread_local! {
    static THREAD_RENDER_CACHE: RefCell<ThreadRenderCache> = RefCell::new(ThreadRenderCache::new());
}

/// Pure-Rust fallback document backed by `hayro 0.9.0`.
pub(crate) struct HayroDocument {
    doc_id: u64,
    alive: Arc<AtomicBool>,
    pdf: Arc<HayroPdf>,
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
        let doc_id = NEXT_DOC_ID.fetch_add(1, Ordering::Relaxed);

        Ok(Self {
            doc_id,
            alive: Arc::new(AtomicBool::new(true)),
            pdf: Arc::new(pdf),
            bytes: arc_bytes,
            password: password.map(ToOwned::to_owned),
            page_count,
            lopdf_doc: OnceLock::new(),
            #[cfg(test)]
            lopdf_load_count: AtomicUsize::new(0),
        })
    }

    fn with_render_cache<R>(&self, f: impl FnOnce(&mut ThreadCacheEntry) -> R) -> R {
        THREAD_RENDER_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            let entry = cache.get_or_insert_mut(self.doc_id, &self.alive, &self.pdf);
            f(entry)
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

impl Drop for HayroDocument {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        let _ = THREAD_RENDER_CACHE.try_with(|cache| {
            if let Ok(mut cache) = cache.try_borrow_mut() {
                cache.remove(self.doc_id);
            }
        });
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
            .copied()
            .map(u16::from_be_bytes)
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
        let page_idx = req
            .page
            .checked_sub(1)
            .filter(|&i| i < self.page_count)
            .ok_or(YejianError::PageOutOfRange {
                page: req.page,
                total_pages: self.page_count,
            })? as usize;

        let pixmap = self.with_render_cache(|entry| {
            entry.state.with_dependent(|pdf, cache| {
                let p = pdf
                    .pages()
                    .get(page_idx)
                    .ok_or(YejianError::PageOutOfRange {
                        page: req.page,
                        total_pages: self.page_count,
                    })?;
                let (w_pt, h_pt) = p.render_dimensions();
                let (scale, _unrot_w, _unrot_h) = compute_render_dimensions(w_pt, h_pt, req);

                let interp_settings = InterpreterSettings::default();
                let render_settings = hayro::RenderSettings::default();
                Ok::<_, YejianError>(hayro::render(
                    p,
                    cache,
                    &interp_settings,
                    &render_settings,
                    &hayro::PixmapSettings {
                        x_scale: scale,
                        y_scale: scale,
                        bg_color: hayro::vello_cpu::color::palette::css::WHITE,
                    },
                ))
            })
        })?;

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
        let page_idx = req
            .page
            .checked_sub(1)
            .filter(|&i| i < self.page_count)
            .ok_or(YejianError::PageOutOfRange {
                page: req.page,
                total_pages: self.page_count,
            })? as usize;

        let (pixmap, rot_full_w, rot_full_h) = self.with_render_cache(|entry| {
            let resources = &mut entry.resources;
            entry.state.with_dependent(|pdf, cache| {
                let p = pdf
                    .pages()
                    .get(page_idx)
                    .ok_or(YejianError::PageOutOfRange {
                        page: req.page,
                        total_pages: self.page_count,
                    })?;
                let (w_pt, h_pt) = p.render_dimensions();
                let geom = compute_tile_geometry(w_pt, h_pt, req);

                let tw_u16 = geom.uw.min(u32::from(u16::MAX)) as u16;
                let th_u16 = geom.uh.min(u32::from(u16::MAX)) as u16;
                let mut ctx = RenderContext::new(tw_u16, th_u16);
                let interp_settings = InterpreterSettings::default();
                let render_settings = hayro::RenderSettings::default();

                let transform = Affine::translate((-(geom.ux as f64), -(geom.uy as f64)))
                    * Affine::scale(f64::from(geom.scale))
                    * p.initial_transform(true).to_kurbo();

                hayro::render_into(
                    p,
                    cache,
                    &interp_settings,
                    &render_settings,
                    &mut ctx,
                    transform,
                );
                ctx.flush();

                let mut pixmap = Pixmap::new(ctx.width(), ctx.height());
                ctx.render_with(
                    &mut pixmap,
                    resources,
                    hayro::vello_cpu::RasterizerSettings {
                        target_init: hayro::vello_cpu::TargetInit::Clear(
                            hayro::vello_cpu::color::palette::css::WHITE,
                        ),
                        ..Default::default()
                    },
                );

                Ok::<_, YejianError>((pixmap, geom.rot_full_w, geom.rot_full_h))
            })
        })?;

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

    fn reset_thread_render_cache(max_docs: usize, max_renders_before_reset: u32) {
        THREAD_RENDER_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.entries.clear();
            cache.max_docs = max_docs;
            cache.max_renders_before_reset = max_renders_before_reset;
            cache.stats = ThreadCacheStats::default();
        });
    }

    fn thread_render_cache_stats() -> ThreadCacheStats {
        THREAD_RENDER_CACHE.with(|cache| cache.borrow().stats)
    }

    fn thread_render_cache_doc_ids() -> Vec<u64> {
        THREAD_RENDER_CACHE.with(|cache| {
            cache
                .borrow()
                .entries
                .iter()
                .map(|entry| entry.doc_id)
                .collect()
        })
    }

    fn render_page_uncached(doc: &HayroDocument, req: &RenderPageRequest) -> RenderedBitmap {
        let p = doc.pdf.pages().get((req.page - 1) as usize).unwrap();
        let (w_pt, h_pt) = p.render_dimensions();
        let (scale, _, _) = compute_render_dimensions(w_pt, h_pt, req);
        let cache = RenderCache::new();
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
        RenderedBitmap {
            width,
            height,
            full_width: width,
            full_height: height,
            image,
            image_rects: Vec::new(),
            backend: BackendKind::HayroFallback,
        }
    }

    fn render_tile_uncached(doc: &HayroDocument, req: &RenderTileRequest) -> RenderedBitmap {
        let p = doc.pdf.pages().get((req.page - 1) as usize).unwrap();
        let (w_pt, h_pt) = p.render_dimensions();
        let geom = compute_tile_geometry(w_pt, h_pt, req);
        let tw_u16 = geom.uw.min(u32::from(u16::MAX)) as u16;
        let th_u16 = geom.uh.min(u32::from(u16::MAX)) as u16;
        let mut ctx = RenderContext::new(tw_u16, th_u16);
        let cache = RenderCache::new();
        let interp_settings = InterpreterSettings::default();
        let render_settings = hayro::RenderSettings::default();
        let transform = Affine::translate((-(geom.ux as f64), -(geom.uy as f64)))
            * Affine::scale(f64::from(geom.scale))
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
            &mut Resources::default(),
            hayro::vello_cpu::RasterizerSettings {
                target_init: hayro::vello_cpu::TargetInit::Clear(
                    hayro::vello_cpu::color::palette::css::WHITE,
                ),
                ..Default::default()
            },
        );

        let image = rotate_rgba_image(pixmap_to_rgba(pixmap), req.rotation);
        RenderedBitmap {
            width: image.width(),
            height: image.height(),
            full_width: geom.rot_full_w,
            full_height: geom.rot_full_h,
            image,
            image_rects: Vec::new(),
            backend: BackendKind::HayroFallback,
        }
    }

    #[test]
    fn hayro_document_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<HayroDocument>();
    }

    #[test]
    fn render_page_and_tile_reuse_thread_local_cache_and_match_uncached_pixels() {
        reset_thread_render_cache(MAX_CACHED_DOCS_PER_THREAD, MAX_RENDERS_BEFORE_RESET);
        let doc = HayroDocument::open(sample_pdf_bytes(), None).unwrap();

        for rotation in [
            PageRotation::Deg0,
            PageRotation::Deg90,
            PageRotation::Deg180,
            PageRotation::Deg270,
        ] {
            let mut req = RenderPageRequest::at_scale(1, 1.25);
            req.rotation = rotation;
            let cached = doc.render_page(&req).unwrap();
            let baseline = render_page_uncached(&doc, &req);
            assert_eq!(cached.width, baseline.width);
            assert_eq!(cached.height, baseline.height);
            assert_eq!(cached.full_width, baseline.full_width);
            assert_eq!(cached.full_height, baseline.full_height);
            assert_eq!(cached.image.as_raw(), baseline.image.as_raw());
        }

        // Subsequent pages and tiles reuse the same document entry on this thread.
        for page in 2..=doc.page_count() {
            let req = RenderPageRequest::at_scale(page, 1.0);
            let cached = doc.render_page(&req).unwrap();
            let baseline = render_page_uncached(&doc, &req);
            assert_eq!(cached.image.as_raw(), baseline.image.as_raw());
        }

        for row in 0..2u32 {
            for col in 0..2u32 {
                let tile_req = RenderTileRequest {
                    page: 1,
                    scale: 2.0,
                    rotation: if (row + col) % 2 == 0 {
                        PageRotation::Deg0
                    } else {
                        PageRotation::Deg90
                    },
                    tile_x: col * 256,
                    tile_y: row * 256,
                    tile_width: 256,
                    tile_height: 256,
                    include_image_boxes: false,
                };
                let cached = doc.render_tile(&tile_req).unwrap();
                let baseline = render_tile_uncached(&doc, &tile_req);
                assert_eq!(cached.width, baseline.width);
                assert_eq!(cached.height, baseline.height);
                assert_eq!(cached.full_width, baseline.full_width);
                assert_eq!(cached.full_height, baseline.full_height);
                assert_eq!(cached.image.as_raw(), baseline.image.as_raw());
            }
        }

        // Out-of-range requests return PageOutOfRange without altering cache hit/miss counts.
        assert!(matches!(
            doc.render_page(&RenderPageRequest::at_scale(0, 1.0)),
            Err(YejianError::PageOutOfRange { page: 0, .. })
        ));
        assert!(matches!(
            doc.render_page(&RenderPageRequest::at_scale(doc.page_count() + 1, 1.0)),
            Err(YejianError::PageOutOfRange { .. })
        ));

        let stats = thread_render_cache_stats();
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.hits, 9);
        assert_eq!(stats.evictions, 0);
        assert_eq!(stats.resets, 0);
        assert_eq!(thread_render_cache_doc_ids(), vec![doc.doc_id]);
    }

    #[test]
    fn dropping_document_removes_local_entry_and_marks_other_threads_for_pruning() {
        reset_thread_render_cache(MAX_CACHED_DOCS_PER_THREAD, MAX_RENDERS_BEFORE_RESET);
        let bytes = sample_pdf_bytes();
        let doc = Arc::new(HayroDocument::open(bytes.clone(), None).unwrap());
        let doc_id = doc.doc_id;
        let other_doc = HayroDocument::open(bytes, None).unwrap();

        // Populate current thread's cache.
        let _ = doc
            .render_page(&RenderPageRequest::at_scale(1, 0.75))
            .unwrap();
        assert_eq!(thread_render_cache_doc_ids(), vec![doc_id]);

        // Populate a worker thread's cache with the same document, then drop the doc on this thread.
        let populated = Arc::new(Barrier::new(2));
        let dropped = Arc::new(Barrier::new(2));
        let worker_doc = Arc::clone(&doc);
        let worker_populated = Arc::clone(&populated);
        let worker_dropped = Arc::clone(&dropped);

        let handle = std::thread::spawn(move || {
            reset_thread_render_cache(MAX_CACHED_DOCS_PER_THREAD, MAX_RENDERS_BEFORE_RESET);
            let _ = worker_doc
                .render_page(&RenderPageRequest::at_scale(1, 0.75))
                .unwrap();
            assert_eq!(thread_render_cache_doc_ids(), vec![doc_id]);
            // Release our Arc before waiting so the main thread owns the final reference.
            drop(worker_doc);
            worker_populated.wait();
            worker_dropped.wait();

            // Before the next cache access, the dead entry is still sitting on this thread.
            assert_eq!(thread_render_cache_doc_ids(), vec![doc_id]);

            // Accessing the cache on this thread prunes the dead entry immediately.
            let _ = other_doc
                .render_page(&RenderPageRequest::at_scale(1, 0.75))
                .unwrap();
            assert_eq!(thread_render_cache_doc_ids(), vec![other_doc.doc_id]);
            let stats = thread_render_cache_stats();
            assert_eq!(stats.pruned, 1);
            assert_eq!(stats.evictions, 0);
        });

        populated.wait();
        // Drop the final HayroDocument reference on the main thread.
        drop(doc);
        // Entry on the dropping thread must be removed immediately.
        assert!(thread_render_cache_doc_ids().is_empty());

        dropped.wait();
        handle.join().unwrap();
    }

    #[test]
    fn lru_evicts_oldest_document_and_threshold_resets_cache() {
        let bytes = sample_pdf_bytes();
        let doc1 = HayroDocument::open(bytes.clone(), None).unwrap();
        let doc2 = HayroDocument::open(bytes.clone(), None).unwrap();
        let doc3 = HayroDocument::open(bytes, None).unwrap();

        reset_thread_render_cache(2, 3);
        let req = RenderPageRequest::at_scale(1, 0.5);

        // Cache: [doc1]
        let _ = doc1.render_page(&req).unwrap();
        // Cache: [doc1, doc2]
        let _ = doc2.render_page(&req).unwrap();
        // Touch doc1 so doc2 becomes LRU -> Cache: [doc2, doc1]
        let _ = doc1.render_page(&req).unwrap();
        assert_eq!(thread_render_cache_doc_ids(), vec![doc2.doc_id, doc1.doc_id]);

        // Rendering doc3 evicts doc2 (oldest) -> Cache: [doc1, doc3]
        let _ = doc3.render_page(&req).unwrap();
        assert_eq!(thread_render_cache_doc_ids(), vec![doc1.doc_id, doc3.doc_id]);
        assert_eq!(thread_render_cache_stats().evictions, 1);

        // doc1 currently has render_count == 2 (threshold is 3).
        // 3rd render hits (render_count -> 3).
        let _ = doc1.render_page(&req).unwrap();
        assert_eq!(thread_render_cache_stats().resets, 0);

        // 4th render sees render_count >= 3 -> resets RenderCache & Resources (render_count -> 1).
        let _ = doc1.render_page(&req).unwrap();
        assert_eq!(thread_render_cache_stats().resets, 1);

        // 5th render hits the fresh cache (render_count -> 2).
        let _ = doc1.render_page(&req).unwrap();
        assert_eq!(thread_render_cache_stats().resets, 1);

        // Restore defaults for any subsequent test on this thread.
        reset_thread_render_cache(MAX_CACHED_DOCS_PER_THREAD, MAX_RENDERS_BEFORE_RESET);
    }

    #[test]
    fn concurrent_worker_threads_render_independently() {
        let doc = Arc::new(HayroDocument::open(sample_pdf_bytes(), None).unwrap());
        let expected_pages: Vec<Vec<u8>> = (1..=doc.page_count())
            .map(|p| {
                render_page_uncached(&doc, &RenderPageRequest::at_scale(p, 0.75))
                    .image
                    .into_raw()
            })
            .collect();

        let threads = 4usize;
        let barrier = Arc::new(Barrier::new(threads));

        std::thread::scope(|scope| {
            for tid in 0..threads {
                let doc = Arc::clone(&doc);
                let barrier = Arc::clone(&barrier);
                let expected_pages = &expected_pages;
                scope.spawn(move || {
                    reset_thread_render_cache(MAX_CACHED_DOCS_PER_THREAD, MAX_RENDERS_BEFORE_RESET);
                    barrier.wait();
                    for round in 0..4 {
                        let page = ((tid + round) % 3) as u32 + 1;
                        let bmp = doc
                            .render_page(&RenderPageRequest::at_scale(page, 0.75))
                            .unwrap();
                        assert_eq!(bmp.image.as_raw(), &expected_pages[(page - 1) as usize]);
                    }
                    let stats = thread_render_cache_stats();
                    assert_eq!(stats.misses, 1);
                    assert_eq!(stats.hits, 3);
                });
            }
        });
    }

    #[test]
    #[ignore = "Release-mode performance benchmark on media/demo/nahan-luxun.pdf"]
    fn bench_thread_local_render_cache_speedup() {
        use std::time::Instant;

        let demo_path = repo_root().join("media/demo/nahan-luxun.pdf");
        let bytes = fs::read(&demo_path).expect("demo PDF should exist");
        let doc = HayroDocument::open(bytes, None).unwrap();

        // 1. Ten consecutive full-page renders (pages 5..=14 at 1200px width)
        let t0 = Instant::now();
        let mut uncached_pages = Vec::with_capacity(10);
        for page in 5..=14u32 {
            let mut req = RenderPageRequest::at_scale(page, 1.0);
            req.target_width = Some(1200);
            uncached_pages.push(render_page_uncached(&doc, &req));
        }
        let uncached_pages_ms = t0.elapsed().as_secs_f64() * 1000.0;

        reset_thread_render_cache(MAX_CACHED_DOCS_PER_THREAD, MAX_RENDERS_BEFORE_RESET);
        let t1 = Instant::now();
        let mut cached_pages = Vec::with_capacity(10);
        for page in 5..=14u32 {
            let mut req = RenderPageRequest::at_scale(page, 1.0);
            req.target_width = Some(1200);
            cached_pages.push(doc.render_page(&req).unwrap());
        }
        let cached_pages_ms = t1.elapsed().as_secs_f64() * 1000.0;

        for (u, c) in uncached_pages.iter().zip(cached_pages.iter()) {
            assert_eq!(u.image.as_raw(), c.image.as_raw());
        }

        // 2. 4x4 tiled render of page 6 at 4.0x scale
        let page_size = doc.page_size_pt(6).unwrap();
        let full_w = (page_size.width * 4.0).round() as u32;
        let full_h = (page_size.height * 4.0).round() as u32;
        let tile_w = full_w.div_ceil(4);
        let tile_h = full_h.div_ceil(4);

        let tile_reqs: Vec<RenderTileRequest> = (0..4u32)
            .flat_map(|row| {
                (0..4u32).map(move |col| RenderTileRequest {
                    page: 6,
                    scale: 4.0,
                    rotation: PageRotation::Deg0,
                    tile_x: col * tile_w,
                    tile_y: row * tile_h,
                    tile_width: tile_w,
                    tile_height: tile_h,
                    include_image_boxes: false,
                })
            })
            .collect();

        let t2 = Instant::now();
        let uncached_tiles: Vec<RenderedBitmap> = tile_reqs
            .iter()
            .map(|req| render_tile_uncached(&doc, req))
            .collect();
        let uncached_tiles_ms = t2.elapsed().as_secs_f64() * 1000.0;

        reset_thread_render_cache(MAX_CACHED_DOCS_PER_THREAD, MAX_RENDERS_BEFORE_RESET);
        let t3 = Instant::now();
        let cached_tiles: Vec<RenderedBitmap> = tile_reqs
            .iter()
            .map(|req| doc.render_tile(req).unwrap())
            .collect();
        let cached_tiles_ms = t3.elapsed().as_secs_f64() * 1000.0;

        for (u, c) in uncached_tiles.iter().zip(cached_tiles.iter()) {
            assert_eq!(u.image.as_raw(), c.image.as_raw());
        }

        let pages_speedup = uncached_pages_ms / cached_pages_ms;
        let tiles_speedup = uncached_tiles_ms / cached_tiles_ms;
        eprintln!(
            "10 full pages (5..=14 @ 1200px): uncached={uncached_pages_ms:.2}ms cached={cached_pages_ms:.2}ms ({pages_speedup:.2}x)"
        );
        eprintln!(
            "4x4 tiles (page 6 @ 4.0x): uncached={uncached_tiles_ms:.2}ms cached={cached_tiles_ms:.2}ms ({tiles_speedup:.2}x)"
        );

        assert!(
            cached_pages_ms < uncached_pages_ms,
            "expected cached multi-page render ({cached_pages_ms:.2}ms) to be faster than uncached ({uncached_pages_ms:.2}ms)"
        );
        assert!(
            cached_tiles_ms < uncached_tiles_ms,
            "expected cached 4x4 tile render ({cached_tiles_ms:.2}ms) to be faster than uncached ({uncached_tiles_ms:.2}ms)"
        );
    }
}
