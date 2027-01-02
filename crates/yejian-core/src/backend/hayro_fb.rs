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
use hayro::hayro_interpret::{InterpreterSettings, TransformExt as _};
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf as HayroPdf};
use hayro::vello_cpu::kurbo::Affine;
use hayro::vello_cpu::{Pixmap, RenderContext, Resources};
use image::RgbaImage;
use self_cell::self_cell;

use crate::backend::{
    BackendKind, LinkTarget, NormRect, OutlineNode, PageLink, PageRotation, PageSizePt,
    PageTextData, PdfBackendImpl, PdfMetadata, PdfRect, RenderPageRequest, RenderTileRequest,
    RenderedBitmap, compute_render_dimensions, compute_tile_geometry, rotate_rgba_image,
};
use crate::error::{Result, YejianError};
use crate::security::sanitize_pdf_link_uri;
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

/// Cached page-object-ID maps and named-destination table built once per document.
struct CachedDestIndex {
    page_id_to_num: HashMap<lopdf::ObjectId, u32>,
    page_num_to_id: HashMap<u32, lopdf::ObjectId>,
    named_dests: HashMap<Vec<u8>, lopdf::Object>,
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
    dest_index: OnceLock<CachedDestIndex>,
    #[cfg(test)]
    lopdf_load_count: AtomicUsize,
    #[cfg(test)]
    dest_index_build_count: AtomicUsize,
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
            dest_index: OnceLock::new(),
            #[cfg(test)]
            lopdf_load_count: AtomicUsize::new(0),
            #[cfg(test)]
            dest_index_build_count: AtomicUsize::new(0),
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

    /// Lazily builds the page-ID lookup maps and named-destination table at most once.
    fn dest_index(&self, doc: &lopdf::Document) -> &CachedDestIndex {
        self.dest_index.get_or_init(|| {
            #[cfg(test)]
            {
                self.dest_index_build_count.fetch_add(1, Ordering::Relaxed);
            }
            let pages = doc.get_pages();
            let mut page_id_to_num = HashMap::with_capacity(pages.len());
            let mut page_num_to_id = HashMap::with_capacity(pages.len());
            for (page_num, obj_id) in pages {
                page_id_to_num.insert(obj_id, page_num);
                page_num_to_id.insert(page_num, obj_id);
            }
            let named_dests = build_named_dests(doc);
            CachedDestIndex {
                page_id_to_num,
                page_num_to_id,
                named_dests,
            }
        })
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

fn collect_name_tree_dests(
    doc: &lopdf::Document,
    node_obj: &lopdf::Object,
    out: &mut HashMap<Vec<u8>, lopdf::Object>,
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
                out.insert(key.clone(), pair[1].clone());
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

fn build_named_dests(doc: &lopdf::Document) -> HashMap<Vec<u8>, lopdf::Object> {
    let mut map = HashMap::new();
    let Ok(catalog) = doc.catalog() else {
        return map;
    };
    // PDF 1.1 legacy /Catalog /Dests dictionary
    if let Ok(dests_obj) = catalog.get(b"Dests")
        && let Some(dests_dict) = resolve_dict(doc, dests_obj)
    {
        for (k, v) in dests_dict.iter() {
            map.insert(k.clone(), v.clone());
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
    named_dests: &HashMap<Vec<u8>, lopdf::Object>,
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
    named_dests: &HashMap<Vec<u8>, lopdf::Object>,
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

fn parse_pdf_number(doc: &lopdf::Document, obj: &lopdf::Object) -> Option<f32> {
    match resolve_object(doc, obj)? {
        lopdf::Object::Integer(i) => Some(*i as f32),
        lopdf::Object::Real(r) if r.is_finite() => Some(*r as f32),
        _ => None,
    }
}

fn parse_pdf_rect(doc: &lopdf::Document, obj: &lopdf::Object) -> Option<PdfRect> {
    let lopdf::Object::Array(arr) = resolve_object(doc, obj)? else {
        return None;
    };
    if arr.len() != 4 {
        return None;
    }
    let x0 = parse_pdf_number(doc, &arr[0])?;
    let y0 = parse_pdf_number(doc, &arr[1])?;
    let x1 = parse_pdf_number(doc, &arr[2])?;
    let y1 = parse_pdf_number(doc, &arr[3])?;
    Some(PdfRect {
        left: x0.min(x1),
        bottom: y0.min(y1),
        right: x0.max(x1),
        top: y0.max(y1),
    })
}

fn intersect_pdf_rects(a: PdfRect, b: PdfRect) -> Option<PdfRect> {
    let left = a.left.max(b.left);
    let bottom = a.bottom.max(b.bottom);
    let right = a.right.min(b.right);
    let top = a.top.min(b.top);
    (right > left && top > bottom).then_some(PdfRect {
        left,
        bottom,
        right,
        top,
    })
}

fn rotation_from_pdf_degrees(deg: i64) -> PageRotation {
    match deg.rem_euclid(360) {
        90 => PageRotation::Deg90,
        180 => PageRotation::Deg180,
        270 => PageRotation::Deg270,
        _ => PageRotation::Deg0,
    }
}

/// Resolve a page's visible box (`/CropBox` intersected with `/MediaBox`) and intrinsic `/Rotate`,
/// walking `/Parent` nodes for inherited attributes per ISO 32000-1 §7.7.3.4.
fn resolve_page_box_and_rotation(
    doc: &lopdf::Document,
    page_id: lopdf::ObjectId,
    fallback_size: PageSizePt,
) -> (PdfRect, PageRotation) {
    let mut media_box: Option<PdfRect> = None;
    let mut crop_box: Option<PdfRect> = None;
    let mut rotate: Option<PageRotation> = None;

    let mut visited = HashSet::new();
    let mut current = Some(page_id);
    for _ in 0..32 {
        let Some(id) = current else { break };
        if !visited.insert(id) {
            break;
        }
        let Ok(dict) = doc.get_dictionary(id) else {
            break;
        };
        if crop_box.is_none()
            && let Ok(obj) = dict.get(b"CropBox")
        {
            crop_box = parse_pdf_rect(doc, obj);
        }
        if media_box.is_none()
            && let Ok(obj) = dict.get(b"MediaBox")
        {
            media_box = parse_pdf_rect(doc, obj);
        }
        if rotate.is_none()
            && let Ok(obj) = dict.get(b"Rotate")
            && let Some(lopdf::Object::Integer(deg)) = resolve_object(doc, obj)
        {
            rotate = Some(rotation_from_pdf_degrees(*deg));
        }
        if crop_box.is_some() && media_box.is_some() && rotate.is_some() {
            break;
        }
        current = dict
            .get(b"Parent")
            .ok()
            .and_then(|p| p.as_reference().ok());
    }

    let visible_box = match (crop_box, media_box) {
        (Some(crop), Some(media)) => intersect_pdf_rects(crop, media).unwrap_or(media),
        (Some(crop), None) => crop,
        (None, Some(media)) => media,
        (None, None) => PdfRect {
            left: 0.0,
            bottom: 0.0,
            right: fallback_size.width.max(1.0),
            top: fallback_size.height.max(1.0),
        },
    };
    (visible_box, rotate.unwrap_or(PageRotation::Deg0))
}

fn resolve_link_target(
    doc: &lopdf::Document,
    annot: &lopdf::Dictionary,
    index: &CachedDestIndex,
    page_count: u32,
) -> Option<LinkTarget> {
    if let Ok(action_obj) = annot.get(b"A") {
        let action_dict = resolve_dict(doc, action_obj)?;
        let subtype = action_dict
            .get(b"S")
            .ok()
            .and_then(|s| resolve_object(doc, s));
        return match subtype {
            Some(lopdf::Object::Name(name)) if name.as_slice() == b"URI" => {
                let uri_obj = action_dict.get(b"URI").ok()?;
                let lopdf::Object::String(bytes, _) = resolve_object(doc, uri_obj)? else {
                    return None;
                };
                let raw_uri = crate::toolkit::decode_pdf_bytes(bytes)?;
                sanitize_pdf_link_uri(&raw_uri).map(LinkTarget::Uri)
            }
            Some(lopdf::Object::Name(name)) if name.as_slice() == b"GoTo" => {
                let dest_obj = action_dict.get(b"D").ok()?;
                resolve_dest_page(
                    doc,
                    dest_obj,
                    &index.page_id_to_num,
                    &index.named_dests,
                    page_count,
                    0,
                )
                .map(LinkTarget::InternalPage)
            }
            _ => None,
        };
    }

    if let Ok(dest_obj) = annot.get(b"Dest") {
        return resolve_dest_page(
            doc,
            dest_obj,
            &index.page_id_to_num,
            &index.named_dests,
            page_count,
            0,
        )
        .map(LinkTarget::InternalPage);
    }

    None
}

#[allow(clippy::too_many_arguments)]
fn walk_lopdf_outline(
    doc: &lopdf::Document,
    first_obj: &lopdf::Object,
    level: usize,
    page_id_to_num: &HashMap<lopdf::ObjectId, u32>,
    named_dests: &HashMap<Vec<u8>, lopdf::Object>,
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
        let index = self.dest_index(doc);
        let mut total_nodes = 0usize;
        Ok(walk_lopdf_outline(
            doc,
            first_obj,
            0,
            &index.page_id_to_num,
            &index.named_dests,
            self.page_count,
            &mut visited,
            &mut total_nodes,
        ))
    }

    fn page_links(&self, page: u32) -> Result<Vec<PageLink>> {
        if page == 0 || page > self.page_count {
            return Err(YejianError::PageOutOfRange {
                page,
                total_pages: self.page_count,
            });
        }
        let Some(doc) = self.lopdf_document() else {
            return Ok(Vec::new());
        };
        let index = self.dest_index(doc);
        let Some(&page_id) = index.page_num_to_id.get(&page) else {
            return Ok(Vec::new());
        };
        let Ok(page_dict) = doc.get_dictionary(page_id) else {
            return Ok(Vec::new());
        };
        let Ok(annots_obj) = page_dict.get(b"Annots") else {
            return Ok(Vec::new());
        };
        let Some(lopdf::Object::Array(annots)) = resolve_object(doc, annots_obj) else {
            return Ok(Vec::new());
        };

        let fallback_size = self.page_size_pt(page).unwrap_or(PageSizePt {
            width: 612.0,
            height: 792.0,
        });
        let (visible_box, intrinsic_rotation) =
            resolve_page_box_and_rotation(doc, page_id, fallback_size);
        let box_w = (visible_box.right - visible_box.left).max(1.0);
        let box_h = (visible_box.top - visible_box.bottom).max(1.0);

        let mut out = Vec::new();
        for annot_obj in annots {
            let Some(annot) = resolve_dict(doc, annot_obj) else {
                continue;
            };
            let is_link = annot
                .get(b"Subtype")
                .ok()
                .and_then(|o| resolve_object(doc, o))
                .is_some_and(|o| matches!(o, lopdf::Object::Name(n) if n.as_slice() == b"Link"));
            if !is_link {
                continue;
            }
            let Some(rect_pt) = annot
                .get(b"Rect")
                .ok()
                .and_then(|o| parse_pdf_rect(doc, o))
            else {
                continue;
            };
            if rect_pt.right <= rect_pt.left || rect_pt.top <= rect_pt.bottom {
                continue;
            }
            let Some(target) = resolve_link_target(doc, annot, index, self.page_count) else {
                continue;
            };
            let shifted = PdfRect {
                left: rect_pt.left - visible_box.left,
                bottom: rect_pt.bottom - visible_box.bottom,
                right: rect_pt.right - visible_box.left,
                top: rect_pt.top - visible_box.bottom,
            };
            let rect_norm =
                NormRect::from_pdf_rect(shifted, box_w, box_h).rotated(intrinsic_rotation);
            if rect_norm.width <= 0.0 || rect_norm.height <= 0.0 {
                continue;
            }
            out.push(PageLink {
                rect_norm,
                rect_pt,
                target,
            });
        }
        Ok(out)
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

    fn approx_eq(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn page_links_extracts_sample_pdf_internal_link() {
        let hayro = HayroDocument::open(sample_pdf_bytes(), None).unwrap();
        let links = hayro.page_links(1).unwrap();
        assert!(
            links
                .iter()
                .any(|link| link.target == LinkTarget::InternalPage(3)),
            "expected sample PDF page 1 to contain an internal link to page 3, got {links:?}"
        );
    }

    #[test]
    fn page_links_extracts_goto_named_dest_and_sanitized_uri_and_caches_index() {
        let (mut doc, pages) = base_three_page_doc();

        // /Catalog /Names /Dests with named destination -> page 3
        let dest_leaf_id = doc.add_object(lopdf::dictionary! {
            "Names" => lopdf::Object::Array(vec![
                lopdf::Object::String(b"target-p3".to_vec(), lopdf::StringFormat::Literal),
                lopdf::Object::Array(vec![
                    lopdf::Object::Reference(pages[2]),
                    lopdf::Object::Name(b"Fit".to_vec()),
                ]),
            ]),
        });
        let names_id = doc.add_object(lopdf::dictionary! {
            "Dests" => lopdf::Object::Reference(dest_leaf_id),
        });
        // Legacy PDF 1.1 /Catalog /Dests -> page 2
        let legacy_dests_id = doc.add_object(lopdf::dictionary! {
            "legacy-p2" => lopdf::Object::Array(vec![
                lopdf::Object::Reference(pages[1]),
                lopdf::Object::Name(b"Fit".to_vec()),
            ]),
        });
        let catalog_id = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
        {
            let catalog = doc.get_dictionary_mut(catalog_id).unwrap();
            catalog.set("Names", lopdf::Object::Reference(names_id));
            catalog.set("Dests", lopdf::Object::Reference(legacy_dests_id));
        }

        let rect = |l: i64, b: i64, r: i64, t: i64| {
            lopdf::Object::Array(vec![l.into(), b.into(), r.into(), t.into()])
        };

        let a_goto = doc.add_object(lopdf::dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => rect(50, 700, 150, 720),
            "A" => lopdf::dictionary! {
                "S" => "GoTo",
                "D" => lopdf::Object::Array(vec![
                    lopdf::Object::Reference(pages[1]),
                    lopdf::Object::Name(b"Fit".to_vec()),
                ]),
            },
        });
        let a_named_dest = doc.add_object(lopdf::dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => rect(50, 660, 150, 680),
            "Dest" => lopdf::Object::String(b"target-p3".to_vec(), lopdf::StringFormat::Literal),
        });
        let a_legacy_named = doc.add_object(lopdf::dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => rect(50, 620, 150, 640),
            "A" => lopdf::dictionary! {
                "S" => "GoTo",
                "D" => lopdf::Object::Name(b"legacy-p2".to_vec()),
            },
        });
        let a_https = doc.add_object(lopdf::dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => rect(50, 580, 200, 600),
            "A" => lopdf::dictionary! {
                "S" => "URI",
                "URI" => lopdf::Object::String(b"https://example.com/docs".to_vec(), lopdf::StringFormat::Literal),
            },
        });
        let a_mailto = doc.add_object(lopdf::dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => rect(50, 540, 200, 560),
            "A" => lopdf::dictionary! {
                "S" => "URI",
                "URI" => lopdf::Object::String(b"mailto:reader@example.com".to_vec(), lopdf::StringFormat::Literal),
            },
        });
        // Disallowed URI schemes and unsupported actions must be dropped.
        let a_js_uri = doc.add_object(lopdf::dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => rect(50, 500, 200, 520),
            "A" => lopdf::dictionary! {
                "S" => "URI",
                "URI" => lopdf::Object::String(b"javascript:alert(1)".to_vec(), lopdf::StringFormat::Literal),
            },
        });
        let a_file_uri = doc.add_object(lopdf::dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => rect(50, 460, 200, 480),
            "A" => lopdf::dictionary! {
                "S" => "URI",
                "URI" => lopdf::Object::String(b"file:///etc/passwd".to_vec(), lopdf::StringFormat::Literal),
            },
        });
        let a_data_uri = doc.add_object(lopdf::dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => rect(50, 420, 200, 440),
            "A" => lopdf::dictionary! {
                "S" => "URI",
                "URI" => lopdf::Object::String(b"data:text/html,<h1>x</h1>".to_vec(), lopdf::StringFormat::Literal),
            },
        });
        let a_js_action = doc.add_object(lopdf::dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => rect(50, 380, 200, 400),
            "A" => lopdf::dictionary! {
                "S" => "JavaScript",
                "JS" => lopdf::Object::String(b"app.alert(1)".to_vec(), lopdf::StringFormat::Literal),
            },
        });
        let a_gotor = doc.add_object(lopdf::dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => rect(50, 340, 200, 360),
            "A" => lopdf::dictionary! {
                "S" => "GoToR",
                "F" => lopdf::Object::String(b"other.pdf".to_vec(), lopdf::StringFormat::Literal),
            },
        });
        let a_non_link = doc.add_object(lopdf::dictionary! {
            "Type" => "Annot",
            "Subtype" => "Text",
            "Rect" => rect(50, 300, 200, 320),
        });

        doc.get_dictionary_mut(pages[0]).unwrap().set(
            "Annots",
            lopdf::Object::Array(vec![
                lopdf::Object::Reference(a_goto),
                lopdf::Object::Reference(a_named_dest),
                lopdf::Object::Reference(a_legacy_named),
                lopdf::Object::Reference(a_https),
                lopdf::Object::Reference(a_mailto),
                lopdf::Object::Reference(a_js_uri),
                lopdf::Object::Reference(a_file_uri),
                lopdf::Object::Reference(a_data_uri),
                lopdf::Object::Reference(a_js_action),
                lopdf::Object::Reference(a_gotor),
                lopdf::Object::Reference(a_non_link),
            ]),
        );

        let hayro = HayroDocument::open(save_lopdf(&mut doc), None).unwrap();
        let links = hayro.page_links(1).unwrap();
        let targets: Vec<LinkTarget> = links.into_iter().map(|l| l.target).collect();
        assert_eq!(
            targets,
            vec![
                LinkTarget::InternalPage(2),
                LinkTarget::InternalPage(3),
                LinkTarget::InternalPage(2),
                LinkTarget::Uri("https://example.com/docs".into()),
                LinkTarget::Uri("mailto:reader@example.com".into()),
            ]
        );

        // Calling page_links and outline again must reuse the single cached lopdf & dest_index.
        let _ = hayro.page_links(2).unwrap();
        let _ = hayro.outline().unwrap();
        assert_eq!(hayro.lopdf_load_count.load(Ordering::Relaxed), 1);
        assert_eq!(hayro.dest_index_build_count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn page_links_normalizes_standard_cropped_and_rotated_pages() {
        let (mut doc, pages) = base_three_page_doc();

        // Page 1: standard [0, 0, 400, 800], link at [100, 600, 200, 700]
        // Expected unrotated NormRect: x=0.25, y=(800-700)/800=0.125, w=0.25, h=0.125
        let link1 = doc.add_object(lopdf::dictionary! {
            "Subtype" => "Link",
            "Rect" => lopdf::Object::Array(vec![100.into(), 600.into(), 200.into(), 700.into()]),
            "A" => lopdf::dictionary! {
                "S" => "URI",
                "URI" => lopdf::Object::String(b"https://example.com/p1".to_vec(), lopdf::StringFormat::Literal),
            },
        });
        {
            let p1 = doc.get_dictionary_mut(pages[0]).unwrap();
            p1.set("MediaBox", lopdf::Object::Array(vec![0.into(), 0.into(), 400.into(), 800.into()]));
            p1.remove(b"CropBox");
            p1.remove(b"Rotate");
            p1.set("Annots", lopdf::Object::Array(vec![lopdf::Object::Reference(link1)]));
        }

        // Page 2: MediaBox [0, 0, 600, 800], CropBox [100, 100, 500, 700] (400x600),
        // link at [100, 600, 200, 700] -> local [0, 500, 100, 600] -> top-left x=0.0, y=0.0, w=0.25, h=1/6
        let link2 = doc.add_object(lopdf::dictionary! {
            "Subtype" => "Link",
            "Rect" => lopdf::Object::Array(vec![100.into(), 600.into(), 200.into(), 700.into()]),
            "A" => lopdf::dictionary! {
                "S" => "URI",
                "URI" => lopdf::Object::String(b"https://example.com/p2".to_vec(), lopdf::StringFormat::Literal),
            },
        });
        {
            let p2 = doc.get_dictionary_mut(pages[1]).unwrap();
            p2.set("MediaBox", lopdf::Object::Array(vec![0.into(), 0.into(), 600.into(), 800.into()]));
            p2.set("CropBox", lopdf::Object::Array(vec![100.into(), 100.into(), 500.into(), 700.into()]));
            p2.remove(b"Rotate");
            p2.set("Annots", lopdf::Object::Array(vec![lopdf::Object::Reference(link2)]));
        }

        // Page 3: same CropBox [100, 100, 500, 700] with intrinsic /Rotate 90 (clockwise).
        // Unrotated top-left (x=0..0.25, y=0..1/6) rotates 90° CW to top-right:
        // x = 1 - 1/6 = 5/6, y = 0.0, w = 1/6, h = 0.25.
        let link3 = doc.add_object(lopdf::dictionary! {
            "Subtype" => "Link",
            "Rect" => lopdf::Object::Array(vec![100.into(), 600.into(), 200.into(), 700.into()]),
            "A" => lopdf::dictionary! {
                "S" => "URI",
                "URI" => lopdf::Object::String(b"https://example.com/p3".to_vec(), lopdf::StringFormat::Literal),
            },
        });
        {
            let p3 = doc.get_dictionary_mut(pages[2]).unwrap();
            p3.set("MediaBox", lopdf::Object::Array(vec![0.into(), 0.into(), 600.into(), 800.into()]));
            p3.set("CropBox", lopdf::Object::Array(vec![100.into(), 100.into(), 500.into(), 700.into()]));
            p3.set("Rotate", lopdf::Object::Integer(90));
            p3.set("Annots", lopdf::Object::Array(vec![lopdf::Object::Reference(link3)]));
        }

        let hayro = HayroDocument::open(save_lopdf(&mut doc), None).unwrap();

        let l1 = &hayro.page_links(1).unwrap()[0].rect_norm;
        assert!(approx_eq(l1.x, 0.25) && approx_eq(l1.y, 0.125));
        assert!(approx_eq(l1.width, 0.25) && approx_eq(l1.height, 0.125));

        let l2 = &hayro.page_links(2).unwrap()[0].rect_norm;
        assert!(approx_eq(l2.x, 0.0) && approx_eq(l2.y, 0.0));
        assert!(approx_eq(l2.width, 0.25) && approx_eq(l2.height, 1.0 / 6.0));

        let l3 = &hayro.page_links(3).unwrap()[0].rect_norm;
        assert!(approx_eq(l3.x, 5.0 / 6.0) && approx_eq(l3.y, 0.0));
        assert!(approx_eq(l3.width, 1.0 / 6.0) && approx_eq(l3.height, 0.25));
    }

    #[test]
    fn page_links_rejects_out_of_range_page() {
        let hayro = HayroDocument::open(sample_pdf_bytes(), None).unwrap();
        assert!(matches!(
            hayro.page_links(0),
            Err(YejianError::PageOutOfRange { page: 0, .. })
        ));
        assert!(matches!(
            hayro.page_links(99),
            Err(YejianError::PageOutOfRange { page: 99, .. })
        ));
    }
}
