//! Pure-Rust zero-dependency PDF fallback engine backed by `hayro 0.9.0`
//! (`embed-cmaps`, `embed-fonts`) + `lopdf 0.48.0` for metadata & encryption checks.
//!
//! Automatically activated whenever `libpdfium` is not found at runtime.

#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use hayro::RenderCache;
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context as InterpretContext, Device, DrawMode, DrawProps, Image,
    ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt as _,
    interpret_page,
};
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf as HayroPdf};
use hayro::kurbo::{Affine, BezPath, Rect as KurboRect, Shape as _};
use hayro::vello_cpu::{Pixmap, RenderContext, Resources};
use image::RgbaImage;
use self_cell::self_cell;

use crate::backend::{
    BackendKind, CharBox, NormRect, OutlineNode, PageLink, PageRotation, PageSizePt, PageTextData,
    PdfBackendImpl, PdfMetadata, PdfRect, RenderPageRequest, RenderTileRequest, RenderedBitmap,
    compute_render_dimensions, compute_tile_geometry, group_chars_into_words, normalize_pdf_char,
    rotate_rgba_image,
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
    pub(crate) fn open(bytes: impl Into<Arc<Vec<u8>>>, password: Option<&str>) -> Result<Self> {
        let arc_bytes = bytes.into();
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
    fn extract_lopdf_plain_text(&self, page: u32) -> String {
        self.lopdf_document()
            .and_then(|doc| doc.extract_text(&[page]).ok())
            .unwrap_or_default()
    }

    fn extract_text_impl(&self, page: u32, collect_geometry: bool) -> Result<PageTextData> {
        let page_idx = page
            .checked_sub(1)
            .filter(|&i| i < self.page_count)
            .ok_or(YejianError::PageOutOfRange {
                page,
                total_pages: self.page_count,
            })? as usize;

        let p = self
            .pdf
            .pages()
            .get(page_idx)
            .ok_or(YejianError::PageOutOfRange {
                page,
                total_pages: self.page_count,
            })?;
        let (pw, ph) = p.render_dimensions();
        let initial_transform = p.initial_transform(true).to_kurbo();
        let bbox = KurboRect::new(0.0, 0.0, f64::from(pw.max(1.0)), f64::from(ph.max(1.0)));
        let interp_cache = InterpreterCache::new();
        let interp_settings = InterpreterSettings::default();
        let mut ctx = InterpretContext::new(
            initial_transform,
            bbox,
            &interp_cache,
            p.xref(),
            interp_settings,
        );
        let mut device = HayroTextDevice::new(pw, ph, collect_geometry);
        interpret_page(p, &mut ctx, &mut device);
        let data = device.finish(page);

        if data.text.is_empty() {
            let fallback_text = self.extract_lopdf_plain_text(page);
            return Ok(PageTextData {
                page,
                text: fallback_text,
                chars: Vec::new(),
                words: Vec::new(),
            });
        }
        Ok(data)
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

const MAX_OUTLINE_DEPTH: usize = 16;
const MAX_OUTLINE_NODES: usize = 10_000;
const MAX_DEST_TREE_DEPTH: usize = 32;

fn resolve_object<'a>(
    doc: &'a lopdf::Document,
    mut obj: &'a lopdf::Object,
) -> Option<&'a lopdf::Object> {
    for _ in 0..8 {
        match obj {
            lopdf::Object::Reference(id) => {
                obj = doc.get_object(*id).ok()?;
            }
            _ => return Some(obj),
        }
    }
    None
}

fn resolve_dict<'a>(
    doc: &'a lopdf::Document,
    obj: &'a lopdf::Object,
) -> Option<&'a lopdf::Dictionary> {
    match resolve_object(doc, obj)? {
        lopdf::Object::Dictionary(d) => Some(d),
        _ => None,
    }
}

fn collect_name_tree_dests<'a>(
    doc: &'a lopdf::Document,
    node_obj: &'a lopdf::Object,
    out: &mut HashMap<Vec<u8>, &'a lopdf::Object>,
    visited: &mut HashSet<lopdf::ObjectId>,
    depth: usize,
) {
    if depth >= MAX_DEST_TREE_DEPTH {
        return;
    }
    if let lopdf::Object::Reference(id) = node_obj
        && !visited.insert(*id)
    {
        return;
    }
    let Some(dict) = resolve_dict(doc, node_obj) else {
        return;
    };
    if let Ok(names_obj) = dict.get(b"Names")
        && let Some(lopdf::Object::Array(entries)) = resolve_object(doc, names_obj)
    {
        for pair in entries.as_chunks::<2>().0 {
            if let Some(lopdf::Object::String(key, _)) = resolve_object(doc, &pair[0]) {
                out.insert(key.clone(), &pair[1]);
            }
        }
    }
    if let Ok(kids_obj) = dict.get(b"Kids")
        && let Some(lopdf::Object::Array(kids)) = resolve_object(doc, kids_obj)
    {
        for kid in kids {
            collect_name_tree_dests(doc, kid, out, visited, depth + 1);
        }
    }
}

fn build_named_dests(doc: &lopdf::Document) -> HashMap<Vec<u8>, &lopdf::Object> {
    let mut map = HashMap::new();
    let Ok(catalog) = doc.catalog() else {
        return map;
    };
    // PDF 1.1 legacy /Catalog /Dests dictionary
    if let Ok(dests_obj) = catalog.get(b"Dests")
        && let Some(dests_dict) = resolve_dict(doc, dests_obj)
    {
        for (k, v) in dests_dict.iter() {
            map.insert(k.clone(), v);
        }
    }
    // Standard PDF 1.2+ /Catalog /Names /Dests name tree
    if let Ok(names_obj) = catalog.get(b"Names")
        && let Some(names_dict) = resolve_dict(doc, names_obj)
        && let Ok(dests_obj) = names_dict.get(b"Dests")
    {
        let mut visited = HashSet::new();
        collect_name_tree_dests(doc, dests_obj, &mut map, &mut visited, 0);
    }
    map
}

fn resolve_dest_array_page(
    arr: &[lopdf::Object],
    page_id_to_num: &HashMap<lopdf::ObjectId, u32>,
    page_count: u32,
) -> Option<u32> {
    match arr.first()? {
        lopdf::Object::Reference(page_id) => page_id_to_num.get(page_id).copied(),
        lopdf::Object::Integer(idx) => {
            let p = u32::try_from(*idx).ok()?.checked_add(1)?;
            (p >= 1 && p <= page_count).then_some(p)
        }
        _ => None,
    }
}

fn resolve_dest_page(
    doc: &lopdf::Document,
    dest_obj: &lopdf::Object,
    page_id_to_num: &HashMap<lopdf::ObjectId, u32>,
    named_dests: &HashMap<Vec<u8>, &lopdf::Object>,
    page_count: u32,
    depth: usize,
) -> Option<u32> {
    if depth >= 4 {
        return None;
    }
    match resolve_object(doc, dest_obj)? {
        lopdf::Object::Array(arr) => resolve_dest_array_page(arr, page_id_to_num, page_count),
        lopdf::Object::Dictionary(dict) => {
            let d = dict.get(b"D").ok()?;
            resolve_dest_page(doc, d, page_id_to_num, named_dests, page_count, depth + 1)
        }
        lopdf::Object::String(name, _) | lopdf::Object::Name(name) => {
            let target = named_dests.get(name)?;
            resolve_dest_page(
                doc,
                target,
                page_id_to_num,
                named_dests,
                page_count,
                depth + 1,
            )
        }
        _ => None,
    }
}

fn resolve_outline_item_page(
    doc: &lopdf::Document,
    dict: &lopdf::Dictionary,
    page_id_to_num: &HashMap<lopdf::ObjectId, u32>,
    named_dests: &HashMap<Vec<u8>, &lopdf::Object>,
    page_count: u32,
) -> Option<u32> {
    if let Ok(dest_obj) = dict.get(b"Dest")
        && let Some(p) = resolve_dest_page(doc, dest_obj, page_id_to_num, named_dests, page_count, 0)
    {
        return Some(p);
    }
    if let Ok(action_obj) = dict.get(b"A")
        && let Some(action_dict) = resolve_dict(doc, action_obj)
        && let Ok(subtype_obj) = action_dict.get(b"S")
        && matches!(
            resolve_object(doc, subtype_obj),
            Some(lopdf::Object::Name(name)) if name.as_slice() == b"GoTo"
        )
        && let Ok(dest_obj) = action_dict.get(b"D")
    {
        return resolve_dest_page(doc, dest_obj, page_id_to_num, named_dests, page_count, 0);
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn walk_lopdf_outline(
    doc: &lopdf::Document,
    first_obj: &lopdf::Object,
    level: usize,
    page_id_to_num: &HashMap<lopdf::ObjectId, u32>,
    named_dests: &HashMap<Vec<u8>, &lopdf::Object>,
    page_count: u32,
    visited: &mut HashSet<lopdf::ObjectId>,
    total_nodes: &mut usize,
) -> Vec<OutlineNode> {
    if level >= MAX_OUTLINE_DEPTH || *total_nodes >= MAX_OUTLINE_NODES {
        return Vec::new();
    }
    let mut nodes = Vec::new();
    let mut cursor: Option<&lopdf::Object> = Some(first_obj);

    while let Some(obj) = cursor {
        if *total_nodes >= MAX_OUTLINE_NODES {
            break;
        }
        if let lopdf::Object::Reference(id) = obj
            && !visited.insert(*id)
        {
            break;
        }
        let Some(dict) = resolve_dict(doc, obj) else {
            break;
        };

        let title = dict
            .get(b"Title")
            .ok()
            .and_then(|t| resolve_object(doc, t))
            .and_then(|t| match t {
                lopdf::Object::String(bytes, _) => crate::toolkit::decode_pdf_bytes(bytes),
                _ => None,
            })
            .unwrap_or_default();

        let page = resolve_outline_item_page(doc, dict, page_id_to_num, named_dests, page_count);

        let children = dict
            .get(b"First")
            .ok()
            .map(|first| {
                walk_lopdf_outline(
                    doc,
                    first,
                    level + 1,
                    page_id_to_num,
                    named_dests,
                    page_count,
                    visited,
                    total_nodes,
                )
            })
            .unwrap_or_default();

        if !title.is_empty() || !children.is_empty() {
            *total_nodes += 1;
            nodes.push(OutlineNode {
                title,
                page,
                level,
                children,
            });
        }

        cursor = dict.get(b"Next").ok();
    }

    nodes
}

struct HayroTextDevice {
    page_w: f32,
    page_h: f32,
    collect_geometry: bool,
    text: String,
    chars: Vec<CharBox>,
    prev_was_cr: bool,
    last_char_was_whitespace: bool,
    /// Previous non-whitespace glyph advance bounds in top-left y-down page points `(x0, y0, x1, y1)`.
    prev_bbox: Option<(f32, f32, f32, f32)>,
    prev_em: f32,
    /// Signature of the immediately preceding `DrawMode::Fill` glyph run so that
    /// `TextRenderingMode::FillStroke` / `FillAndStrokeAndClip` does not emit duplicate characters.
    last_fill_run_sig: Option<(usize, [u64; 6])>,
}

impl HayroTextDevice {
    fn new(page_w: f32, page_h: f32, collect_geometry: bool) -> Self {
        Self {
            page_w: page_w.max(1.0),
            page_h: page_h.max(1.0),
            collect_geometry,
            text: String::new(),
            chars: Vec::new(),
            prev_was_cr: false,
            last_char_was_whitespace: true,
            prev_bbox: None,
            prev_em: 12.0,
            last_fill_run_sig: None,
        }
    }

    fn y_down_to_pdf_rect(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> PdfRect {
        let left = x0.clamp(0.0, self.page_w);
        let right = x1.clamp(0.0, self.page_w);
        let top = (self.page_h - y0).clamp(0.0, self.page_h);
        let bottom = (self.page_h - y1).clamp(0.0, self.page_h);
        PdfRect {
            left: left.min(right),
            bottom: bottom.min(top),
            right: left.max(right),
            top: bottom.max(top),
        }
    }

    fn push_char(&mut self, ch: char, rect_pt: Option<PdfRect>) {
        let byte_offset = self.text.len();
        self.text.push(ch);
        if self.collect_geometry {
            let rect_pt = rect_pt.unwrap_or(PdfRect {
                left: 0.0,
                bottom: 0.0,
                right: 0.0,
                top: 0.0,
            });
            let rect_norm = NormRect::from_pdf_rect(rect_pt, self.page_w, self.page_h);
            let char_index = self.chars.len();
            self.chars.push(CharBox {
                ch,
                byte_offset,
                char_index,
                rect_norm,
                rect_pt,
            });
        }
        self.last_char_was_whitespace = ch.is_whitespace();
    }

    fn maybe_insert_separator(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, em: f32, mode: WritingMode) {
        let Some((px0, py0, px1, py1)) = self.prev_bbox else {
            return;
        };
        if self.last_char_was_whitespace || self.text.is_empty() {
            return;
        }
        let ref_em = em.max(self.prev_em).max(4.0);
        match mode {
            WritingMode::Horizontal => {
                let prev_cy = (py0 + py1) * 0.5;
                let curr_cy = (y0 + y1) * 0.5;
                if (curr_cy - prev_cy).abs() > ref_em * 0.6 {
                    let rect = self.collect_geometry.then(|| self.y_down_to_pdf_rect(px1, py0, px1, py0));
                    self.push_char('\n', rect);
                } else {
                    let gap = x0 - px1;
                    if gap > ref_em * 0.22 {
                        let rect = self
                            .collect_geometry
                            .then(|| self.y_down_to_pdf_rect(px1, py0.min(y0), x0, py1.max(y1)));
                        self.push_char(' ', rect);
                    } else if x0 < px0 - ref_em * 0.5 {
                        let rect = self.collect_geometry.then(|| self.y_down_to_pdf_rect(px1, py0, px1, py0));
                        self.push_char('\n', rect);
                    }
                }
            }
            WritingMode::Vertical => {
                let prev_cx = (px0 + px1) * 0.5;
                let curr_cx = (x0 + x1) * 0.5;
                if (curr_cx - prev_cx).abs() > ref_em * 0.6 {
                    let rect = self.collect_geometry.then(|| self.y_down_to_pdf_rect(px0, py1, px0, py1));
                    self.push_char('\n', rect);
                } else {
                    let gap = y0 - py1;
                    if gap > ref_em * 0.22 {
                        let rect = self
                            .collect_geometry
                            .then(|| self.y_down_to_pdf_rect(px0.min(x0), py1, px1.max(x1), y0));
                        self.push_char(' ', rect);
                    } else if y0 < py0 - ref_em * 0.5 {
                        let rect = self.collect_geometry.then(|| self.y_down_to_pdf_rect(px0, py1, px0, py1));
                        self.push_char('\n', rect);
                    }
                }
            }
        }
    }

    fn finish(self, page: u32) -> PageTextData {
        let words = if self.collect_geometry {
            group_chars_into_words(&self.chars)
        } else {
            Vec::new()
        };
        PageTextData {
            page,
            text: self.text,
            chars: self.chars,
            words,
        }
    }
}

fn glyph_run_signature(glyph_run: &GlyphRun<'_, '_>, props_transform: Affine) -> Option<(usize, [u64; 6])> {
    let first = glyph_run.glyphs().first()?;
    let coeffs = (props_transform * first.transform()).as_coeffs();
    Some((
        glyph_run.glyphs().len(),
        coeffs.map(f64::to_bits),
    ))
}

impl<'a> Device<'a> for HayroTextDevice {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_clip_rect(&mut self, _: &KurboRect) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
    fn draw_rect(&mut self, _: &KurboRect, _: DrawProps<'a>, _: &DrawMode) {}

    fn draw_glyph_run(
        &mut self,
        glyph_run: &GlyphRun<'_, 'a>,
        props: DrawProps<'a>,
        draw_mode: &DrawMode,
    ) {
        let sig = glyph_run_signature(glyph_run, props.transform);
        match draw_mode {
            DrawMode::Fill(_) => {
                self.last_fill_run_sig = sig;
            }
            DrawMode::Stroke(_) => {
                if self.last_fill_run_sig.is_some() && self.last_fill_run_sig == sig {
                    self.last_fill_run_sig = None;
                    return;
                }
                self.last_fill_run_sig = None;
            }
            DrawMode::Invisible | DrawMode::FillAndStroke(_, _) => {
                self.last_fill_run_sig = None;
            }
        }

        let mode = glyph_run.writing_mode();
        for pg in glyph_run.glyphs() {
            let Some(unicode) = pg.as_unicode() else {
                continue;
            };
            let total_transform = props.transform * pg.transform();
            let [a, b, c, d, _, _] = total_transform.as_coeffs();
            let em = ((c * c + d * d).sqrt().max((a * a + b * b).sqrt()) * 1000.0) as f32;
            let em = if em.is_finite() && em > 0.5 { em } else { 12.0 };

            let adv = match &**pg {
                Glyph::Outline(outline_glyph) => outline_glyph.advance_width(),
                Glyph::Type3(type3_glyph) => type3_glyph.advance_width(),
            };
            let adv = f64::from(adv.unwrap_or(500.0)).max(100.0);
            let adv_bbox = total_transform.transform_rect_bbox(KurboRect::new(0.0, -200.0, adv, 800.0));
            if !adv_bbox.x0.is_finite()
                || !adv_bbox.y0.is_finite()
                || !adv_bbox.x1.is_finite()
                || !adv_bbox.y1.is_finite()
            {
                continue;
            }
            let ax0 = adv_bbox.x0 as f32;
            let ay0 = adv_bbox.y0 as f32;
            let ax1 = adv_bbox.x1 as f32;
            let ay1 = adv_bbox.y1 as f32;

            let mut normalized_chars = Vec::with_capacity(4);
            match unicode {
                BfString::Char(raw_ch) => {
                    if let Some(ch) = normalize_pdf_char(raw_ch, &mut self.prev_was_cr) {
                        normalized_chars.push(ch);
                    }
                }
                BfString::String(s) => {
                    for raw_ch in s.chars() {
                        if let Some(ch) = normalize_pdf_char(raw_ch, &mut self.prev_was_cr) {
                            normalized_chars.push(ch);
                        }
                    }
                }
            }
            if normalized_chars.is_empty() {
                continue;
            }

            let all_ws = normalized_chars.iter().all(|c| c.is_whitespace());
            if !all_ws {
                self.maybe_insert_separator(ax0, ay0, ax1, ay1, em, mode);
            }

            let geom_bbox = if self.collect_geometry {
                let tight = match &**pg {
                    Glyph::Outline(outline_glyph) => {
                        let outline = outline_glyph.outline();
                        let b = (total_transform * outline).bounding_box();
                        if b.x0.is_finite()
                            && b.y0.is_finite()
                            && b.x1.is_finite()
                            && b.y1.is_finite()
                            && (b.width() > 1e-4 || b.height() > 1e-4)
                        {
                            Some(b)
                        } else {
                            None
                        }
                    }
                    Glyph::Type3(_) => None,
                }
                .unwrap_or(adv_bbox);
                Some((
                    tight.x0 as f32,
                    tight.y0 as f32,
                    tight.x1 as f32,
                    tight.y1 as f32,
                ))
            } else {
                None
            };

            let count = normalized_chars.len();
            for (idx, ch) in normalized_chars.into_iter().enumerate() {
                let rect_pt = geom_bbox.map(|(x0, y0, x1, y1)| {
                    let (cx0, cy0, cx1, cy1) = if count == 1 {
                        (x0, y0, x1, y1)
                    } else {
                        let t0 = idx as f32 / count as f32;
                        let t1 = (idx + 1) as f32 / count as f32;
                        match mode {
                            WritingMode::Horizontal => (
                                x0 + (x1 - x0) * t0,
                                y0,
                                x0 + (x1 - x0) * t1,
                                y1,
                            ),
                            WritingMode::Vertical => (
                                x0,
                                y0 + (y1 - y0) * t0,
                                x1,
                                y0 + (y1 - y0) * t1,
                            ),
                        }
                    };
                    self.y_down_to_pdf_rect(cx0, cy0, cx1, cy1)
                });
                self.push_char(ch, rect_pt);
            }

            if !all_ws {
                self.prev_bbox = Some((ax0, ay0, ax1, ay1));
                self.prev_em = em;
            }
        }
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
            title: meta
                .title
                .as_deref()
                .and_then(crate::toolkit::decode_pdf_bytes),
            author: meta
                .author
                .as_deref()
                .and_then(crate::toolkit::decode_pdf_bytes),
            subject: meta
                .subject
                .as_deref()
                .and_then(crate::toolkit::decode_pdf_bytes),
            keywords: meta
                .keywords
                .as_deref()
                .and_then(crate::toolkit::decode_pdf_bytes),
            creator: meta
                .creator
                .as_deref()
                .and_then(crate::toolkit::decode_pdf_bytes),
            producer: meta
                .producer
                .as_deref()
                .and_then(crate::toolkit::decode_pdf_bytes),
            creation_date: meta.creation_date.as_ref().map(fmt_dt),
            modification_date: meta.modification_date.as_ref().map(fmt_dt),
        })
    }

    fn outline(&self) -> Result<Vec<OutlineNode>> {
        let Some(doc) = self.lopdf_document() else {
            return Ok(Vec::new());
        };
        let Ok(catalog) = doc.catalog() else {
            return Ok(Vec::new());
        };
        let Ok(outlines_obj) = catalog.get(b"Outlines") else {
            return Ok(Vec::new());
        };
        let mut visited = HashSet::new();
        if let lopdf::Object::Reference(root_id) = outlines_obj {
            visited.insert(*root_id);
        }
        let Some(outlines_dict) = resolve_dict(doc, outlines_obj) else {
            return Ok(Vec::new());
        };
        let Ok(first_obj) = outlines_dict.get(b"First") else {
            return Ok(Vec::new());
        };
        let page_id_to_num: HashMap<lopdf::ObjectId, u32> = doc
            .get_pages()
            .into_iter()
            .map(|(page_num, obj_id)| (obj_id, page_num))
            .collect();
        let named_dests = build_named_dests(doc);
        let mut total_nodes = 0usize;
        Ok(walk_lopdf_outline(
            doc,
            first_obj,
            0,
            &page_id_to_num,
            &named_dests,
            self.page_count,
            &mut visited,
            &mut total_nodes,
        ))
    }

    fn page_links(&self, _page: u32) -> Result<Vec<PageLink>> {
        Ok(Vec::new())
    }

    fn extract_page_text(&self, page: u32) -> Result<PageTextData> {
        self.extract_text_impl(page, true)
    }

    fn extract_plain_text(&self, page: u32) -> Result<String> {
        Ok(self.extract_text_impl(page, false)?.text)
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
    use lopdf::dictionary;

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
            let plain = doc.extract_plain_text(page).unwrap();
            let extracted = doc.extract_page_text(page).unwrap();
            assert_eq!(extracted.page, page);
            assert!(!extracted.text.is_empty());
            assert_eq!(plain, extracted.text);
            assert_eq!(extracted.chars.len(), extracted.text.chars().count());
            assert!(!extracted.words.is_empty());

            // Fallback lopdf helper still matches direct lopdf extraction and caches once.
            assert_eq!(
                doc.extract_lopdf_plain_text(page),
                expected_lopdf_text(&bytes, None, page)
            );
        }

        // Repeated lopdf fallback calls across pages must reuse the single cached lopdf::Document.
        for page in 1..=doc.page_count() {
            assert_eq!(
                doc.extract_lopdf_plain_text(page),
                expected_lopdf_text(&bytes, None, page)
            );
        }
        assert_eq!(doc.lopdf_load_count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn encrypted_pdf_decrypts_lopdf_once_and_matches_direct_extraction() {
        let password = "yejian-user-pass";
        let plain_doc = HayroDocument::open(sample_pdf_bytes(), None).unwrap();
        let enc_bytes = encrypt_pdf_bytes(&sample_pdf_bytes(), password);
        let doc = HayroDocument::open(enc_bytes.clone(), Some(password)).unwrap();
        assert_eq!(doc.lopdf_load_count.load(Ordering::Relaxed), 0);

        for page in 1..=doc.page_count() {
            let plain = doc.extract_plain_text(page).unwrap();
            let extracted = doc.extract_page_text(page).unwrap();
            assert_eq!(extracted.page, page);
            assert_eq!(plain, extracted.text);
            assert_eq!(extracted.text, plain_doc.extract_page_text(page).unwrap().text);
            assert_eq!(extracted.chars.len(), extracted.text.chars().count());
            assert!(!extracted.words.is_empty());

            assert_eq!(
                doc.extract_lopdf_plain_text(page),
                expected_lopdf_text(&enc_bytes, Some(password), page)
            );
        }

        assert_eq!(doc.lopdf_load_count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn concurrent_extract_page_text_initializes_once_without_races() {
        let bytes = sample_pdf_bytes();
        let expected_lopdf: Vec<String> = (1..=3)
            .map(|p| expected_lopdf_text(&bytes, None, p))
            .collect();
        let doc = Arc::new(HayroDocument::open(bytes, None).unwrap());
        let expected_hayro: Vec<String> = (1..=3)
            .map(|p| doc.extract_page_text(p).unwrap().text)
            .collect();

        let threads = 8usize;
        let barrier = Arc::new(Barrier::new(threads));

        std::thread::scope(|scope| {
            for tid in 0..threads {
                let doc = Arc::clone(&doc);
                let barrier = Arc::clone(&barrier);
                let expected_lopdf = &expected_lopdf;
                let expected_hayro = &expected_hayro;
                scope.spawn(move || {
                    barrier.wait();
                    for round in 0..3 {
                        let page = ((tid + round) % 3) as u32 + 1;
                        let plain = doc.extract_plain_text(page).unwrap();
                        assert_eq!(plain, expected_hayro[(page - 1) as usize]);

                        let data = doc.extract_page_text(page).unwrap();
                        assert_eq!(data.page, page);
                        assert_eq!(data.text, expected_hayro[(page - 1) as usize]);
                        assert_eq!(data.chars.len(), data.text.chars().count());
                        assert!(!data.words.is_empty());

                        assert_eq!(
                            doc.extract_lopdf_plain_text(page),
                            expected_lopdf[(page - 1) as usize]
                        );
                    }
                });
            }
        });

        assert_eq!(doc.lopdf_load_count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn extract_page_text_returns_aligned_chars_words_and_valid_norm_rects() {
        let doc = HayroDocument::open(sample_pdf_bytes(), None).unwrap();

        assert!(matches!(
            doc.extract_page_text(0),
            Err(YejianError::PageOutOfRange { page: 0, .. })
        ));
        assert!(matches!(
            doc.extract_page_text(doc.page_count() + 1),
            Err(YejianError::PageOutOfRange { .. })
        ));

        for page in 1..=doc.page_count() {
            let plain = doc.extract_plain_text(page).unwrap();
            let data = doc.extract_page_text(page).unwrap();
            assert_eq!(data.page, page);
            assert!(!data.text.is_empty(), "page {page} should extract text");
            assert_eq!(plain, data.text, "plain text must match full text on page {page}");
            if page == 1 {
                assert!(
                    data.text.contains("Yejian PDF 2.0"),
                    "expected clean word spacing without intra-word splits: {:?}",
                    data.text
                );
                assert!(
                    data.text.contains("15 paper-ink themes"),
                    "expected '15' without spurious space: {:?}",
                    data.text
                );
            }
            assert_eq!(data.chars.len(), data.text.chars().count());
            assert!(!data.words.is_empty(), "page {page} should extract words");

            for (idx, c) in data.chars.iter().enumerate() {
                assert_eq!(c.char_index, idx);
                assert!(
                    data.text[c.byte_offset..].starts_with(c.ch),
                    "char {idx} ({:?}) misaligned at byte_offset {}",
                    c.ch,
                    c.byte_offset
                );
                let r = c.rect_norm;
                assert!((0.0..=1.0).contains(&r.x), "x out of range: {r:?}");
                assert!((0.0..=1.0).contains(&r.y), "y out of range: {r:?}");
                assert!((0.0..=1.0).contains(&r.width), "width out of range: {r:?}");
                assert!((0.0..=1.0).contains(&r.height), "height out of range: {r:?}");
                assert!(r.x + r.width <= 1.0001, "x+width > 1: {r:?}");
                assert!(r.y + r.height <= 1.0001, "y+height > 1: {r:?}");
            }

            let non_ws_with_area = data
                .chars
                .iter()
                .filter(|c| !c.ch.is_whitespace() && c.rect_norm.width > 0.0 && c.rect_norm.height > 0.0)
                .count();
            assert!(non_ws_with_area > 0, "page {page} should have non-zero glyph bounds");

            for w in &data.words {
                assert!(!w.text.is_empty());
                assert!(w.start_char < w.end_char && w.end_char <= data.chars.len());
                assert!((0.0..=1.0).contains(&w.rect_norm.x));
                assert!((0.0..=1.0).contains(&w.rect_norm.y));
            }
        }
    }

    #[test]
    fn reader_search_on_hayro_produces_non_empty_highlights() {
        use crate::search::ReaderSearch;

        let engine = PdfEngine::hayro_only();
        let sample_doc = engine
            .open_bytes(sample_pdf_bytes(), "sample-yejian.pdf", None)
            .unwrap();

        let mut opts = SearchOptions::literal("yejian");
        opts.include_rects = true;
        let mut search = ReaderSearch::new(&sample_doc, &opts).unwrap();
        let mut hits = Vec::new();
        while !search.finished() {
            search.advance(&mut hits).unwrap();
        }
        assert!(!hits.is_empty(), "expected hits for 'yejian' in sample PDF");
        for hit in &hits {
            assert!(
                !hit.highlights.is_empty(),
                "expected non-empty highlights for hit on page {}: {:?}",
                hit.page,
                hit.snippet
            );
            for rect in &hit.highlights {
                let r = rect.rect_norm;
                assert!(r.width > 0.0 && r.height > 0.0, "degenerate highlight rect: {r:?}");
                assert!((0.0..=1.0).contains(&r.x) && (0.0..=1.0).contains(&r.y));
                assert!(r.x + r.width <= 1.0001 && r.y + r.height <= 1.0001);
            }
        }

        let demo_path = repo_root().join("media/demo/nahan-luxun.pdf");
        if demo_path.exists() {
            let demo_doc = engine.open_file(&demo_path, None).unwrap();
            let mut cjk_opts = SearchOptions::literal("希望");
            cjk_opts.start_page = Some(1);
            cjk_opts.end_page = Some(20);
            cjk_opts.include_rects = true;
            let mut cjk_search = ReaderSearch::new(&demo_doc, &cjk_opts).unwrap();
            let mut cjk_hits = Vec::new();
            while !cjk_search.finished() {
                cjk_search.advance(&mut cjk_hits).unwrap();
            }
            assert_eq!(cjk_hits.len(), 3);
            for hit in &cjk_hits {
                assert!(
                    !hit.highlights.is_empty(),
                    "expected non-empty CJK highlights on page {}",
                    hit.page
                );
            }
        }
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
        assert!(thread_lopdf_loads() <= 1);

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
            assert!(thread_lopdf_loads() <= 1);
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

    fn utf16be_pdf_string(s: &str) -> lopdf::Object {
        let mut bytes = vec![0xFE, 0xFF];
        for unit in s.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        lopdf::Object::String(bytes, lopdf::StringFormat::Hexadecimal)
    }

    fn save_lopdf(doc: &mut lopdf::Document) -> Vec<u8> {
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    fn base_three_page_doc() -> (lopdf::Document, Vec<lopdf::ObjectId>) {
        let doc = lopdf::Document::load_mem(&sample_pdf_bytes()).unwrap();
        let pages: Vec<lopdf::ObjectId> = doc.get_pages().into_values().collect();
        assert!(pages.len() >= 3);
        (doc, pages)
    }

    #[test]
    fn outline_returns_empty_when_pdf_has_no_outlines() {
        let (mut doc, _) = base_three_page_doc();
        let catalog_id = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
        doc.get_dictionary_mut(catalog_id).unwrap().remove(b"Outlines");
        let bytes = save_lopdf(&mut doc);

        let hayro = HayroDocument::open(bytes, None).unwrap();
        assert!(hayro.outline().unwrap().is_empty());
    }

    #[test]
    fn outline_extracts_nested_utf16_goto_and_named_dests() {
        let (mut doc, pages) = base_three_page_doc();

        // Build /Catalog /Names /Dests with both direct array and /D dictionary targets under /Kids
        let dest_array_obj = lopdf::Object::Array(vec![
            lopdf::Object::Reference(pages[2]),
            lopdf::Object::Name(b"Fit".to_vec()),
        ]);
        let dest_dict_id = doc.add_object(lopdf::dictionary! {
            "D" => lopdf::Object::Array(vec![
                lopdf::Object::Reference(pages[1]),
                lopdf::Object::Name(b"XYZ".to_vec()),
                lopdf::Object::Integer(0),
                lopdf::Object::Integer(700),
                lopdf::Object::Null,
            ]),
        });
        let dest_leaf_id = doc.add_object(lopdf::dictionary! {
            "Names" => lopdf::Object::Array(vec![
                lopdf::Object::String(b"sec-named-arr".to_vec(), lopdf::StringFormat::Literal),
                dest_array_obj,
                lopdf::Object::String(b"sec-named-dict".to_vec(), lopdf::StringFormat::Literal),
                lopdf::Object::Reference(dest_dict_id),
            ]),
        });
        let dests_tree_id = doc.add_object(lopdf::dictionary! {
            "Kids" => lopdf::Object::Array(vec![lopdf::Object::Reference(dest_leaf_id)]),
        });
        let names_id = doc.add_object(lopdf::dictionary! {
            "Dests" => lopdf::Object::Reference(dests_tree_id),
        });

        // Build outline items:
        // 1. "第一章 序言" (UTF-16BE, explicit /Dest -> page 1)
        //    1.1 "Section 1.1" (/A /GoTo -> page 2)
        //    1.2 "Named Dict" (/Dest string -> page 2)
        // 2. "Chapter 2" (/A /GoTo named string -> page 3)
        let item_1_2 = doc.add_object(lopdf::dictionary! {
            "Title" => lopdf::Object::String(b"Named Dict".to_vec(), lopdf::StringFormat::Literal),
            "Dest" => lopdf::Object::String(b"sec-named-dict".to_vec(), lopdf::StringFormat::Literal),
        });
        let item_1_1 = doc.add_object(lopdf::dictionary! {
            "Title" => lopdf::Object::String(b"Section 1.1".to_vec(), lopdf::StringFormat::Literal),
            "A" => lopdf::dictionary! {
                "S" => lopdf::Object::Name(b"GoTo".to_vec()),
                "D" => lopdf::Object::Array(vec![
                    lopdf::Object::Reference(pages[1]),
                    lopdf::Object::Name(b"Fit".to_vec()),
                ]),
            },
            "Next" => lopdf::Object::Reference(item_1_2),
        });
        let item_2 = doc.add_object(lopdf::dictionary! {
            "Title" => lopdf::Object::String(b"Chapter 2".to_vec(), lopdf::StringFormat::Literal),
            "A" => lopdf::dictionary! {
                "S" => lopdf::Object::Name(b"GoTo".to_vec()),
                "D" => lopdf::Object::String(b"sec-named-arr".to_vec(), lopdf::StringFormat::Literal),
            },
        });
        let item_1 = doc.add_object(lopdf::dictionary! {
            "Title" => utf16be_pdf_string("第一章 序言"),
            "Dest" => lopdf::Object::Array(vec![
                lopdf::Object::Reference(pages[0]),
                lopdf::Object::Name(b"Fit".to_vec()),
            ]),
            "First" => lopdf::Object::Reference(item_1_1),
            "Last" => lopdf::Object::Reference(item_1_2),
            "Next" => lopdf::Object::Reference(item_2),
        });
        let outlines_id = doc.add_object(lopdf::dictionary! {
            "Type" => lopdf::Object::Name(b"Outlines".to_vec()),
            "First" => lopdf::Object::Reference(item_1),
            "Last" => lopdf::Object::Reference(item_2),
        });

        let catalog_id = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
        let catalog = doc.get_dictionary_mut(catalog_id).unwrap();
        catalog.set("Names", lopdf::Object::Reference(names_id));
        catalog.set("Outlines", lopdf::Object::Reference(outlines_id));

        let hayro = HayroDocument::open(save_lopdf(&mut doc), None).unwrap();
        let outline = hayro.outline().unwrap();

        assert_eq!(outline.len(), 2);
        assert_eq!(outline[0].title, "第一章 序言");
        assert_eq!(outline[0].page, Some(1));
        assert_eq!(outline[0].level, 0);
        assert_eq!(outline[0].children.len(), 2);

        assert_eq!(outline[0].children[0].title, "Section 1.1");
        assert_eq!(outline[0].children[0].page, Some(2));
        assert_eq!(outline[0].children[0].level, 1);

        assert_eq!(outline[0].children[1].title, "Named Dict");
        assert_eq!(outline[0].children[1].page, Some(2));
        assert_eq!(outline[0].children[1].level, 1);

        assert_eq!(outline[1].title, "Chapter 2");
        assert_eq!(outline[1].page, Some(3));
        assert_eq!(outline[1].level, 0);
        assert!(outline[1].children.is_empty());
    }

    #[test]
    fn outline_guards_against_cyclic_first_and_next_pointers() {
        let (mut doc, pages) = base_three_page_doc();

        let item_a = doc.add_object(lopdf::dictionary! {
            "Title" => lopdf::Object::String(b"Node A".to_vec(), lopdf::StringFormat::Literal),
            "Dest" => lopdf::Object::Array(vec![lopdf::Object::Reference(pages[0])]),
        });
        let item_b = doc.add_object(lopdf::dictionary! {
            "Title" => lopdf::Object::String(b"Node B".to_vec(), lopdf::StringFormat::Literal),
            "Dest" => lopdf::Object::Array(vec![lopdf::Object::Reference(pages[1])]),
            "Next" => lopdf::Object::Reference(item_a), // sibling cycle back to A
            "First" => lopdf::Object::Reference(item_a), // child cycle back to A
        });
        doc.get_dictionary_mut(item_a)
            .unwrap()
            .set("Next", lopdf::Object::Reference(item_b));
        doc.get_dictionary_mut(item_a)
            .unwrap()
            .set("First", lopdf::Object::Reference(item_a)); // self-child cycle

        let outlines_id = doc.add_object(lopdf::dictionary! {
            "Type" => lopdf::Object::Name(b"Outlines".to_vec()),
            "First" => lopdf::Object::Reference(item_a),
        });
        let catalog_id = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
        doc.get_dictionary_mut(catalog_id)
            .unwrap()
            .set("Outlines", lopdf::Object::Reference(outlines_id));

        let hayro = HayroDocument::open(save_lopdf(&mut doc), None).unwrap();
        let outline = hayro.outline().unwrap();
        assert_eq!(outline.len(), 2);
        assert_eq!(outline[0].title, "Node A");
        assert!(outline[0].children.is_empty());
        assert_eq!(outline[1].title, "Node B");
        assert!(outline[1].children.is_empty());
    }
}
