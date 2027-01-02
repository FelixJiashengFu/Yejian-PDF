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
use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::util::x_y_advances;
use hayro::hayro_interpret::{
    BlendMode, CacheKey, ClipPath, Context, Device, DrawMode, DrawProps, FillRule,
    Image as HayroImage, ImageDrawProps, InterpreterCache, InterpreterSettings, MaskType, Paint,
    RectExt as _, SoftMask, TransformExt as _, interpret_page,
};
use hayro::hayro_syntax::page::Page as HayroPage;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf as HayroPdf};
use hayro::vello_cpu::color::palette::css::{BLACK, TRANSPARENT, WHITE};
use hayro::vello_cpu::color::{AlphaColor, Srgb};
use hayro::vello_cpu::kurbo::{Affine, BezPath, Rect, Shape, Stroke};
use hayro::vello_cpu::peniko::{Extend, Fill, ImageQuality, ImageSampler};
use hayro::vello_cpu::{
    Image as VelloImage, ImageSource, Mask, PixelMetadata, Pixmap, RasterizerSettings,
    RenderContext, Resources, TargetInit,
};
use image::{GrayImage, RgbaImage};
use self_cell::self_cell;

use crate::backend::{
    BackendKind, OutlineNode, PageLink, PageRotation, PageSizePt, PageTextData, PdfBackendImpl,
    PdfMetadata, Raster, RenderPageRequest, RenderTileRequest, RenderedBitmap, clip_rects_to_tile,
    compute_render_dimensions, compute_tile_geometry, rotate_pixel_rect, rotate_rgba_image,
};
use crate::error::{Result, YejianError};
use crate::theme::PixelRect;

#[cfg(test)]
thread_local! {
    static THREAD_LOPDF_LOAD_COUNT: Cell<usize> = const { Cell::new(0) };
    static THREAD_COVERAGE_PASS_COUNT: Cell<usize> = const { Cell::new(0) };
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

/// Minimum pixel extent (width and height) for an embedded raster image to be
/// treated as a figure/photo rather than a micro-image (colormap strip, pattern).
const MIN_IMAGE_BOX_PX: u32 = 16;

/// Bound per-strip RGBA scratch memory during coverage mask rasterization
/// (2M pixels ~= 8 MB RGBA scratch) so large pages stay within tablet WASM limits.
const MASK_STRIP_PIXELS: u32 = 2 * 1024 * 1024;

/// Maximum per-axis dimension for an intermediate alpha mask pixmap uploaded to `vello_cpu`.
const MAX_ALPHA_PIXMAP_DIM: u32 = 4096;

fn convert_fill_rule(fill: FillRule) -> Fill {
    match fill {
        FillRule::NonZero => Fill::NonZero,
        FillRule::EvenOdd => Fill::EvenOdd,
    }
}

fn rotate_gray_image(img: GrayImage, rotation: PageRotation) -> GrayImage {
    match rotation {
        PageRotation::Deg0 => img,
        PageRotation::Deg90 => image::imageops::rotate90(&img),
        PageRotation::Deg180 => image::imageops::rotate180(&img),
        PageRotation::Deg270 => image::imageops::rotate270(&img),
    }
}

fn rect_is_non_empty(r: Rect) -> bool {
    r.x1 > r.x0 && r.y1 > r.y0
}

fn clipped_raster_pixel_rect(
    local_w: u32,
    local_h: u32,
    transform: Affine,
    clip_bounds: Rect,
    page_w: u32,
    page_h: u32,
) -> Option<PixelRect> {
    if local_w == 0 || local_h == 0 || page_w == 0 || page_h == 0 {
        return None;
    }
    let local = Rect::new(0.0, 0.0, f64::from(local_w), f64::from(local_h));
    let bbox = transform.transform_rect_bbox(local);
    let clipped = bbox.intersect(clip_bounds);
    if !rect_is_non_empty(clipped) {
        return None;
    }
    let x0 = clipped.x0.floor().clamp(0.0, f64::from(page_w)) as u32;
    let y0 = clipped.y0.floor().clamp(0.0, f64::from(page_h)) as u32;
    let x1 = clipped.x1.ceil().clamp(0.0, f64::from(page_w)) as u32;
    let y1 = clipped.y1.ceil().clamp(0.0, f64::from(page_h)) as u32;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let rect = PixelRect::new(x0, y0, x1, y1);
    (rect.width() > MIN_IMAGE_BOX_PX && rect.height() > MIN_IMAGE_BOX_PX).then_some(rect)
}

/// Lightweight `hayro_interpret::Device` that collects embedded raster image
/// bounding boxes (>16px) clipped by active PDF clip paths without decoding pixels.
struct ImageBoxCollector {
    unrot_w: u32,
    unrot_h: u32,
    clip_stack: Vec<Rect>,
    rects: Vec<PixelRect>,
}

impl ImageBoxCollector {
    fn new(unrot_w: u32, unrot_h: u32) -> Self {
        let target = Rect::new(0.0, 0.0, f64::from(unrot_w), f64::from(unrot_h));
        Self {
            unrot_w,
            unrot_h,
            clip_stack: vec![target],
            rects: Vec::new(),
        }
    }

    fn current_clip(&self) -> Rect {
        self.clip_stack
            .last()
            .copied()
            .unwrap_or_else(|| Rect::new(0.0, 0.0, f64::from(self.unrot_w), f64::from(self.unrot_h)))
    }
}

impl<'a> Device<'a> for ImageBoxCollector {
    fn draw_path(&mut self, _path: &BezPath, _props: DrawProps<'a>, _draw_mode: &DrawMode) {}

    fn draw_rect(&mut self, _rect: &Rect, _props: DrawProps<'a>, _draw_mode: &DrawMode) {}

    fn push_clip_path(&mut self, clip_path: &ClipPath) {
        let next = self.current_clip().intersect(clip_path.path.bounding_box());
        self.clip_stack.push(next);
    }

    fn push_clip_rect(&mut self, rect: &Rect) {
        let next = self.current_clip().intersect(*rect);
        self.clip_stack.push(next);
    }

    fn pop_clip(&mut self) {
        if self.clip_stack.len() > 1 {
            self.clip_stack.pop();
        }
    }

    fn push_transparency_group(
        &mut self,
        _opacity: f32,
        _mask: Option<SoftMask<'a>>,
        _blend_mode: BlendMode,
    ) {
    }

    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(
        &mut self,
        _glyph_run: &GlyphRun<'_, 'a>,
        _props: DrawProps<'a>,
        _draw_mode: &DrawMode,
    ) {
    }

    fn draw_image(&mut self, image: HayroImage<'a, '_>, props: ImageDrawProps<'a>) {
        if !matches!(image, HayroImage::Raster(_)) {
            return;
        }
        if let Some(rect) = clipped_raster_pixel_rect(
            image.width(),
            image.height(),
            props.transform,
            self.current_clip(),
            self.unrot_w,
            self.unrot_h,
        ) {
            self.rects.push(rect);
        }
    }
}

fn collect_image_boxes_unrotated<'a>(
    page: &'a HayroPage<'a>,
    transform: Affine,
    unrot_w: u32,
    unrot_h: u32,
    interp_cache: &InterpreterCache<'a>,
) -> Vec<PixelRect> {
    if unrot_w == 0 || unrot_h == 0 {
        return Vec::new();
    }
    let target = Rect::new(0.0, 0.0, f64::from(unrot_w), f64::from(unrot_h));
    let mut state = Context::new(
        transform,
        target,
        interp_cache,
        page.xref(),
        InterpreterSettings::default(),
    );
    let mut collector = ImageBoxCollector::new(unrot_w, unrot_h);

    let crop_box = page.intersected_crop_box().to_kurbo();
    let mapped_crop = transform
        .transform_rect_bbox(crop_box)
        .inflate(1.0 / 256.0, 1.0 / 256.0);
    let pushed_crop = !mapped_crop.contains_rect(target);
    if pushed_crop {
        collector.push_clip_rect(&mapped_crop);
    }

    interpret_page(page, &mut state, &mut collector);

    if pushed_crop {
        collector.pop_clip();
    }
    collector.rects
}

/// Minimal `Device` used to rasterize PDF Graphics State `SoftMask` Form XObjects
/// when an image or transparency group carries a soft mask.
struct SoftMaskDevice<'r> {
    ctx: &'r mut RenderContext,
}

impl SoftMaskDevice<'_> {
    fn paint_color(paint: &Paint<'_>) -> Option<AlphaColor<Srgb>> {
        match paint {
            Paint::Color(c) => Some(AlphaColor::<Srgb>::new(c.to_rgba().components())),
            Paint::Pattern(_) => Some(WHITE),
        }
    }

    fn apply_stroke(ctx: &mut RenderContext, stroke_props: &hayro::hayro_interpret::StrokeProps) {
        let mut stroke = Stroke::new(f64::from(stroke_props.line_width))
            .with_caps(stroke_props.line_cap)
            .with_join(stroke_props.line_join)
            .with_miter_limit(f64::from(stroke_props.miter_limit));
        if !stroke_props.dash_array.is_empty() {
            stroke = stroke.with_dashes(
                f64::from(stroke_props.dash_offset),
                stroke_props.dash_array.iter().copied().map(f64::from),
            );
        }
        ctx.set_stroke(stroke);
    }
}

impl<'a> Device<'a> for SoftMaskDevice<'_> {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, draw_mode: &DrawMode) {
        let Some(color) = Self::paint_color(&props.paint) else {
            return;
        };
        self.ctx.set_transform(props.transform);
        self.ctx.set_paint(color);
        match draw_mode {
            DrawMode::Fill(rule) => {
                self.ctx.set_fill_rule(convert_fill_rule(*rule));
                self.ctx.fill_path(path);
            }
            DrawMode::Stroke(stroke) => {
                Self::apply_stroke(self.ctx, stroke);
                self.ctx.stroke_path(path);
            }
            DrawMode::FillAndStroke(rule, stroke) => {
                self.ctx.set_fill_rule(convert_fill_rule(*rule));
                self.ctx.fill_path(path);
                Self::apply_stroke(self.ctx, stroke);
                self.ctx.stroke_path(path);
            }
            DrawMode::Invisible => {}
        }
    }

    fn draw_rect(&mut self, rect: &Rect, props: DrawProps<'a>, draw_mode: &DrawMode) {
        let Some(color) = Self::paint_color(&props.paint) else {
            return;
        };
        self.ctx.set_transform(props.transform);
        self.ctx.set_paint(color);
        match draw_mode {
            DrawMode::Fill(rule) => {
                self.ctx.set_fill_rule(convert_fill_rule(*rule));
                self.ctx.fill_rect(rect);
            }
            DrawMode::Stroke(stroke) => {
                Self::apply_stroke(self.ctx, stroke);
                self.ctx.stroke_rect(rect);
            }
            DrawMode::FillAndStroke(rule, stroke) => {
                self.ctx.set_fill_rule(convert_fill_rule(*rule));
                self.ctx.fill_rect(rect);
                Self::apply_stroke(self.ctx, stroke);
                self.ctx.stroke_rect(rect);
            }
            DrawMode::Invisible => {}
        }
    }

    fn push_clip_path(&mut self, clip_path: &ClipPath) {
        let old = *self.ctx.transform();
        self.ctx.set_fill_rule(convert_fill_rule(clip_path.fill));
        self.ctx.set_transform(Affine::IDENTITY);
        self.ctx.push_clip_path(&clip_path.path);
        self.ctx.set_transform(old);
    }

    fn push_clip_rect(&mut self, rect: &Rect) {
        let old = *self.ctx.transform();
        self.ctx.set_fill_rule(Fill::NonZero);
        self.ctx.set_transform(Affine::IDENTITY);
        self.ctx.push_clip_rect(rect);
        self.ctx.set_transform(old);
    }

    fn pop_clip(&mut self) {
        self.ctx.pop_clip();
    }

    fn push_transparency_group(
        &mut self,
        opacity: f32,
        _mask: Option<SoftMask<'a>>,
        _blend_mode: BlendMode,
    ) {
        self.ctx
            .push_layer(None, None, Some(opacity), None, None);
    }

    fn pop_transparency_group(&mut self) {
        self.ctx.pop_layer();
    }

    fn draw_glyph_run(
        &mut self,
        _glyph_run: &GlyphRun<'_, 'a>,
        _props: DrawProps<'a>,
        _draw_mode: &DrawMode,
    ) {
    }

    fn draw_image(&mut self, image: HayroImage<'a, '_>, props: ImageDrawProps<'a>) {
        if let HayroImage::Raster(r) = image {
            let local = Rect::new(0.0, 0.0, f64::from(r.width()), f64::from(r.height()));
            self.ctx.set_transform(props.transform);
            self.ctx.set_paint(WHITE);
            self.ctx.fill_rect(&local);
        }
    }
}

fn rasterize_soft_mask(
    mask: &SoftMask<'_>,
    width: u16,
    height: u16,
    resources: &mut Resources,
) -> Mask {
    let mut ctx = RenderContext::new(width, height);
    let bg_color = mask.background_color().to_rgba();
    let apply_bg = bg_color.to_rgba8() != BLACK.to_rgba8().to_u8_array();

    if apply_bg {
        ctx.set_paint(AlphaColor::<Srgb>::new(bg_color.components()));
        ctx.fill_rect(&Rect::new(0.0, 0.0, f64::from(width), f64::from(height)));
        ctx.push_layer(None, None, None, None, None);
    }

    {
        let mut device = SoftMaskDevice { ctx: &mut ctx };
        mask.interpret(&mut device);
    }

    if apply_bg {
        ctx.pop_layer();
    }

    ctx.flush();
    let mut pix = Pixmap::new(width, height);
    ctx.render_with(
        &mut pix,
        resources,
        RasterizerSettings {
            target_init: TargetInit::Clear(TRANSPARENT),
            ..Default::default()
        },
    );

    let mut rendered_mask = match mask.mask_type() {
        MaskType::Luminosity => Mask::new_luminance(&pix),
        MaskType::Alpha => Mask::new_alpha(&pix),
    };

    if let Some(transfer_function) = mask.transfer_function() {
        let mut map = Vec::with_capacity(
            usize::from(rendered_mask.width()) * usize::from(rendered_mask.height()),
        );
        for y in 0..rendered_mask.height() {
            for x in 0..rendered_mask.width() {
                map.push(rendered_mask.sample(x, y));
            }
        }
        transfer_function.apply_to(&mut map);
        rendered_mask = Mask::from_parts(map, rendered_mask.width(), rendered_mask.height());
    }

    rendered_mask
}

/// `hayro_interpret::Device` that renders only embedded raster image alpha
/// coverage onto a transparent `vello_cpu::RenderContext`, preserving PDF
/// transforms, clip paths, Form XObjects, and image soft masks.
struct ImageCoverageDevice<'r> {
    ctx: &'r mut RenderContext,
    resources: &'r mut Resources,
    strip_target: Rect,
    /// Full-page bounds expressed in the current strip's coordinate frame.
    page_clip_stack: Vec<Rect>,
    soft_mask_cache: HashMap<u128, Mask>,
}

impl<'r> ImageCoverageDevice<'r> {
    fn new(
        ctx: &'r mut RenderContext,
        resources: &'r mut Resources,
        page_in_strip: Rect,
    ) -> Self {
        let strip_target = Rect::new(
            0.0,
            0.0,
            f64::from(ctx.width()),
            f64::from(ctx.height()),
        );
        Self {
            ctx,
            resources,
            strip_target,
            page_clip_stack: vec![page_in_strip],
            soft_mask_cache: HashMap::new(),
        }
    }

    fn current_page_clip(&self) -> Rect {
        self.page_clip_stack
            .last()
            .copied()
            .unwrap_or(self.strip_target)
    }

    fn resolve_soft_mask(&mut self, mask: &SoftMask<'_>) -> Mask {
        let key = mask.cache_key();
        if let Some(cached) = self.soft_mask_cache.get(&key) {
            return cached.clone();
        }
        let rendered = rasterize_soft_mask(
            mask,
            self.ctx.width(),
            self.ctx.height(),
            self.resources,
        );
        self.soft_mask_cache.insert(key, rendered.clone());
        rendered
    }

    fn apply_soft_mask(&mut self, mask: Option<&SoftMask<'_>>) {
        if let Some(mask) = mask {
            let rendered = self.resolve_soft_mask(mask);
            self.ctx.set_mask(rendered);
        } else {
            self.ctx.reset_mask();
        }
    }

    fn draw_alpha_luma(
        &mut self,
        luma: hayro::hayro_interpret::LumaData,
        transform: Affine,
        target_w: u32,
        target_h: u32,
    ) {
        let src_w = luma.width;
        let src_h = luma.height;
        if src_w == 0 || src_h == 0 || luma.data.len() < (src_w as usize).saturating_mul(src_h as usize)
        {
            return;
        }

        // Bound intermediate alpha pixmap size for memory safety and u16 vello_cpu limits.
        let max_w = target_w.clamp(1, MAX_ALPHA_PIXMAP_DIM);
        let max_h = target_h.clamp(1, MAX_ALPHA_PIXMAP_DIM);
        let (pix_w, pix_h, alpha_bytes, extra_scale) = if src_w > max_w || src_h > max_h {
            let nw = src_w.min(max_w).max(1);
            let nh = src_h.min(max_h).max(1);
            if let Some(gray) = GrayImage::from_raw(src_w, src_h, luma.data) {
                let resized =
                    image::imageops::resize(&gray, nw, nh, image::imageops::FilterType::Triangle);
                (
                    nw,
                    nh,
                    resized.into_raw(),
                    Affine::scale_non_uniform(
                        f64::from(src_w) / f64::from(nw),
                        f64::from(src_h) / f64::from(nh),
                    ),
                )
            } else {
                return;
            }
        } else {
            (src_w, src_h, luma.data, Affine::IDENTITY)
        };

        let Ok(w_u16) = u16::try_from(pix_w) else {
            return;
        };
        let Ok(h_u16) = u16::try_from(pix_h) else {
            return;
        };

        // Premultiplied white with alpha `a` is `[a, a, a, a]`.
        let mut rgba = Vec::with_capacity(alpha_bytes.len() * 4);
        for &a in &alpha_bytes {
            rgba.extend_from_slice(&[a, a, a, a]);
        }

        let pixmap = Pixmap::from_parts(
            rgba,
            w_u16,
            h_u16,
            PixelMetadata {
                may_have_transparency: true,
                ..Default::default()
            },
        );
        let quality = if luma.interpolate {
            ImageQuality::Medium
        } else {
            ImageQuality::Low
        };
        let img = VelloImage {
            image: ImageSource::Pixmap(Arc::new(pixmap)),
            sampler: ImageSampler {
                x_extend: Extend::Pad,
                y_extend: Extend::Pad,
                quality,
                alpha: 1.0,
            },
        };
        self.ctx.set_transform(transform * extra_scale);
        self.ctx.set_paint_transform(Affine::IDENTITY);
        self.ctx.set_paint(img);
        self.ctx
            .fill_rect(&Rect::new(0.0, 0.0, f64::from(w_u16), f64::from(h_u16)));
    }
}

impl<'a> Device<'a> for ImageCoverageDevice<'_> {
    fn draw_path(&mut self, _path: &BezPath, _props: DrawProps<'a>, _draw_mode: &DrawMode) {}

    fn draw_rect(&mut self, _rect: &Rect, _props: DrawProps<'a>, _draw_mode: &DrawMode) {}

    fn draw_glyph_run(
        &mut self,
        _glyph_run: &GlyphRun<'_, 'a>,
        _props: DrawProps<'a>,
        _draw_mode: &DrawMode,
    ) {
    }

    fn push_clip_path(&mut self, clip_path: &ClipPath) {
        let next = self
            .current_page_clip()
            .intersect(clip_path.path.bounding_box());
        self.page_clip_stack.push(next);

        let old = *self.ctx.transform();
        self.ctx.set_fill_rule(convert_fill_rule(clip_path.fill));
        self.ctx.set_transform(Affine::IDENTITY);
        self.ctx.push_clip_path(&clip_path.path);
        self.ctx.set_transform(old);
    }

    fn push_clip_rect(&mut self, rect: &Rect) {
        let next = self.current_page_clip().intersect(*rect);
        self.page_clip_stack.push(next);

        let old = *self.ctx.transform();
        self.ctx.set_fill_rule(Fill::NonZero);
        self.ctx.set_transform(Affine::IDENTITY);
        self.ctx.push_clip_rect(rect);
        self.ctx.set_transform(old);
    }

    fn pop_clip(&mut self) {
        if self.page_clip_stack.len() > 1 {
            self.page_clip_stack.pop();
        }
        self.ctx.pop_clip();
    }

    fn push_transparency_group(
        &mut self,
        opacity: f32,
        mask: Option<SoftMask<'a>>,
        _blend_mode: BlendMode,
    ) {
        let resolved_mask = mask.map(|m| self.resolve_soft_mask(&m));
        self.ctx
            .push_layer(None, None, Some(opacity), resolved_mask, None);
    }

    fn pop_transparency_group(&mut self) {
        self.ctx.pop_layer();
    }

    fn draw_image(&mut self, image: HayroImage<'a, '_>, props: ImageDrawProps<'a>) {
        let HayroImage::Raster(r) = image else {
            return;
        };
        let img_w = r.width();
        let img_h = r.height();
        if img_w == 0 || img_h == 0 {
            return;
        }

        let local = Rect::new(0.0, 0.0, f64::from(img_w), f64::from(img_h));
        let bbox = props.transform.transform_rect_bbox(local);

        // Enforce the same >16px full-page clipped threshold as ImageBoxCollector.
        let full_clipped = bbox.intersect(self.current_page_clip());
        if !rect_is_non_empty(full_clipped) {
            return;
        }
        let clipped_w = full_clipped.x1.ceil() - full_clipped.x0.floor();
        let clipped_h = full_clipped.y1.ceil() - full_clipped.y0.floor();
        if clipped_w <= f64::from(MIN_IMAGE_BOX_PX) || clipped_h <= f64::from(MIN_IMAGE_BOX_PX) {
            return;
        }

        // Skip decoding if the image does not intersect the current strip.
        if !bbox.overlaps(self.strip_target) {
            return;
        }

        self.apply_soft_mask(props.soft_mask.as_ref());
        self.ctx.set_aliasing_threshold(Some(1));

        let (x_adv, y_adv) = x_y_advances(&props.transform);
        let target_w = (x_adv.length() * f64::from(img_w)).ceil().max(1.0) as u32;
        let target_h = (y_adv.length() * f64::from(img_h)).ceil().max(1.0) as u32;

        let mut base_transform = props.transform;
        r.with_rgba(
            |decoded_img, alpha| {
                let (sx, sy) = decoded_img.scale_factors();
                base_transform *= Affine::scale_non_uniform(f64::from(sx), f64::from(sy));
                let decoded_w = decoded_img.width();
                let decoded_h = decoded_img.height();

                if let Some(luma) = alpha {
                    let alpha_scale = Affine::scale_non_uniform(
                        f64::from(decoded_w.max(1)) / f64::from(luma.width.max(1)),
                        f64::from(decoded_h.max(1)) / f64::from(luma.height.max(1)),
                    );
                    self.draw_alpha_luma(luma, base_transform * alpha_scale, target_w, target_h);
                } else {
                    self.ctx.set_transform(base_transform);
                    self.ctx.set_paint_transform(Affine::IDENTITY);
                    self.ctx.set_paint(WHITE);
                    self.ctx.fill_rect(&Rect::new(
                        0.0,
                        0.0,
                        f64::from(decoded_w),
                        f64::from(decoded_h),
                    ));
                }
            },
            Some((target_w, target_h)),
        );

        self.ctx.set_aliasing_threshold(None);
        self.ctx.reset_mask();
    }
}

#[allow(clippy::too_many_arguments)]
fn render_image_coverage<'a>(
    page: &'a HayroPage<'a>,
    full_page_transform: Affine,
    unrot_full_w: u32,
    unrot_full_h: u32,
    ux: u32,
    uy: u32,
    uw: u32,
    uh: u32,
    rotation: PageRotation,
    interp_cache: &InterpreterCache<'a>,
    resources: &mut Resources,
) -> std::result::Result<GrayImage, String> {
    #[cfg(test)]
    THREAD_COVERAGE_PASS_COUNT.with(|c| c.set(c.get() + 1));

    if uw == 0 || uh == 0 {
        return Err("Coverage region has zero width or height".to_string());
    }
    let uw_u16 = u16::try_from(uw)
        .map_err(|_| format!("Coverage strip width {uw} exceeds u16::MAX"))?;

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut mask = GrayImage::new(uw, uh);
        let max_strip_rows = (MASK_STRIP_PIXELS / uw).clamp(1, u32::from(u16::MAX));
        let rows = max_strip_rows.min(uh);
        let crop_box = page.intersected_crop_box().to_kurbo();
        let interp_settings = InterpreterSettings::default();

        let mut y = 0u32;
        while y < uh {
            let h = rows.min(uh - y);
            let h_u16 = h as u16;
            let strip_transform =
                Affine::translate((-(f64::from(ux)), -(f64::from(uy + y)))) * full_page_transform;
            let strip_target = Rect::new(0.0, 0.0, f64::from(uw), f64::from(h));
            let page_in_strip = Rect::new(
                -(f64::from(ux)),
                -(f64::from(uy + y)),
                f64::from(unrot_full_w) - f64::from(ux),
                f64::from(unrot_full_h) - f64::from(uy + y),
            );

            let mut ctx = RenderContext::new(uw_u16, h_u16);
            let mut state = Context::new(
                strip_transform,
                strip_target,
                interp_cache,
                page.xref(),
                interp_settings.clone(),
            );
            let mut device = ImageCoverageDevice::new(&mut ctx, resources, page_in_strip);

            let [a, b, c, d, _, _] = strip_transform.as_coeffs();
            let axis_aligned = (b == 0.0 && c == 0.0) || (a == 0.0 && d == 0.0);
            let mapped_crop = strip_transform
                .transform_rect_bbox(crop_box)
                .inflate(1.0 / 256.0, 1.0 / 256.0);
            let clip_crop = !axis_aligned || !mapped_crop.contains_rect(strip_target);

            if clip_crop {
                device.ctx.set_transform(strip_transform);
                device.ctx.push_clip_rect(&crop_box);
                device.page_clip_stack.push(
                    device.current_page_clip().intersect(mapped_crop),
                );
            }

            interpret_page(page, &mut state, &mut device);

            if clip_crop {
                device.pop_clip();
            }

            ctx.flush();
            let mut pixmap = Pixmap::new(uw_u16, h_u16);
            ctx.render_with(
                &mut pixmap,
                resources,
                RasterizerSettings {
                    target_init: TargetInit::Clear(TRANSPARENT),
                    ..Default::default()
                },
            );

            let start = (y as usize) * (uw as usize);
            for (out, px) in mask.as_mut()[start..].iter_mut().zip(pixmap.data()) {
                *out = px.a;
            }

            y += h;
        }

        rotate_gray_image(mask, rotation)
    }));

    result.map_err(|_| "Hayro coverage pass panicked on malformed page content".to_string())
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
        page: u32,
        rendered_w: u32,
        rendered_h: u32,
        rotation: PageRotation,
    ) -> Result<Vec<PixelRect>> {
        let page_idx = page
            .checked_sub(1)
            .filter(|&i| i < self.page_count)
            .ok_or(YejianError::PageOutOfRange {
                page,
                total_pages: self.page_count,
            })? as usize;

        let pages = self.pdf.pages();
        let p = pages.get(page_idx).ok_or(YejianError::PageOutOfRange {
            page,
            total_pages: self.page_count,
        })?;
        let (unrot_w, unrot_h) = if rotation.swaps_axes() {
            (rendered_h, rendered_w)
        } else {
            (rendered_w, rendered_h)
        };
        let (w_pt, h_pt) = p.render_dimensions();
        let sx = f64::from(unrot_w) / f64::from(w_pt.max(1.0));
        let sy = f64::from(unrot_h) / f64::from(h_pt.max(1.0));
        let transform = Affine::scale_non_uniform(sx, sy) * p.initial_transform(true).to_kurbo();
        let interp_cache = InterpreterCache::new();
        let rects = collect_image_boxes_unrotated(p, transform, unrot_w, unrot_h, &interp_cache)
            .into_iter()
            .map(|r| rotate_pixel_rect(r, unrot_w, unrot_h, rotation))
            .collect();
        Ok(rects)
    }

    fn render_page(&self, req: &RenderPageRequest) -> Result<RenderedBitmap> {
        self.raster_page(req, false).map(|(bitmap, _)| bitmap)
    }

    fn render_tile(&self, req: &RenderTileRequest) -> Result<RenderedBitmap> {
        self.raster_tile(req, false).map(|(bitmap, _)| bitmap)
    }

    fn raster_page(&self, req: &RenderPageRequest, want_coverage: bool) -> Result<Raster> {
        let page_idx = req
            .page
            .checked_sub(1)
            .filter(|&i| i < self.page_count)
            .ok_or(YejianError::PageOutOfRange {
                page: req.page,
                total_pages: self.page_count,
            })? as usize;

        let (pixmap, image_rects, coverage) = self.with_render_cache(|entry| {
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
                let (scale, _unrot_w, _unrot_h) = compute_render_dimensions(w_pt, h_pt, req);

                let interp_settings = InterpreterSettings::default();
                let render_settings = hayro::RenderSettings::default();
                let pixmap = hayro::render(
                    p,
                    cache,
                    &interp_settings,
                    &render_settings,
                    &hayro::PixmapSettings {
                        x_scale: scale,
                        y_scale: scale,
                        bg_color: WHITE,
                    },
                );

                let unrot_w = u32::from(pixmap.width());
                let unrot_h = u32::from(pixmap.height());
                let full_transform =
                    Affine::scale(f64::from(scale)) * p.initial_transform(true).to_kurbo();
                let interp_cache = InterpreterCache::new();

                let image_rects = if req.include_image_boxes {
                    collect_image_boxes_unrotated(p, full_transform, unrot_w, unrot_h, &interp_cache)
                        .into_iter()
                        .map(|r| rotate_pixel_rect(r, unrot_w, unrot_h, req.rotation))
                        .collect()
                } else {
                    Vec::new()
                };

                let coverage = if want_coverage && !image_rects.is_empty() {
                    render_image_coverage(
                        p,
                        full_transform,
                        unrot_w,
                        unrot_h,
                        0,
                        0,
                        unrot_w,
                        unrot_h,
                        req.rotation,
                        &interp_cache,
                        resources,
                    )
                    .inspect_err(|error| {
                        tracing::warn!(
                            "Using clipped image bounds after Hayro mask failure: {error}"
                        );
                    })
                    .ok()
                } else {
                    None
                };

                Ok::<_, YejianError>((pixmap, image_rects, coverage))
            })
        })?;

        let image = rotate_rgba_image(pixmap_to_rgba(pixmap), req.rotation);
        let width = image.width();
        let height = image.height();

        Ok((
            RenderedBitmap {
                width,
                height,
                full_width: width,
                full_height: height,
                image,
                image_rects,
                backend: BackendKind::HayroFallback,
            },
            coverage,
        ))
    }

    fn raster_tile(&self, req: &RenderTileRequest, want_coverage: bool) -> Result<Raster> {
        let page_idx = req
            .page
            .checked_sub(1)
            .filter(|&i| i < self.page_count)
            .ok_or(YejianError::PageOutOfRange {
                page: req.page,
                total_pages: self.page_count,
            })? as usize;

        let (pixmap, rot_full_w, rot_full_h, image_rects, coverage) =
            self.with_render_cache(|entry| {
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

                    let full_transform =
                        Affine::scale(f64::from(geom.scale)) * p.initial_transform(true).to_kurbo();
                    let transform =
                        Affine::translate((-(geom.ux as f64), -(geom.uy as f64))) * full_transform;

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
                        RasterizerSettings {
                            target_init: TargetInit::Clear(WHITE),
                            ..Default::default()
                        },
                    );

                    let tile_unrot_w = u32::from(pixmap.width());
                    let tile_unrot_h = u32::from(pixmap.height());
                    let (rot_tile_w, rot_tile_h) = if req.rotation.swaps_axes() {
                        (tile_unrot_h, tile_unrot_w)
                    } else {
                        (tile_unrot_w, tile_unrot_h)
                    };

                    let interp_cache = InterpreterCache::new();
                    let image_rects = if req.include_image_boxes {
                        let page_rects: Vec<_> = collect_image_boxes_unrotated(
                            p,
                            full_transform,
                            geom.unrot_full_w,
                            geom.unrot_full_h,
                            &interp_cache,
                        )
                        .into_iter()
                        .map(|r| {
                            rotate_pixel_rect(
                                r,
                                geom.unrot_full_w,
                                geom.unrot_full_h,
                                req.rotation,
                            )
                        })
                        .collect();
                        clip_rects_to_tile(&page_rects, geom.rx0, geom.ry0, rot_tile_w, rot_tile_h)
                    } else {
                        Vec::new()
                    };

                    let coverage = if want_coverage && !image_rects.is_empty() {
                        render_image_coverage(
                            p,
                            full_transform,
                            geom.unrot_full_w,
                            geom.unrot_full_h,
                            geom.ux,
                            geom.uy,
                            tile_unrot_w,
                            tile_unrot_h,
                            req.rotation,
                            &interp_cache,
                            resources,
                        )
                        .inspect_err(|error| {
                            tracing::warn!(
                                "Using clipped image bounds after Hayro mask failure: {error}"
                            );
                        })
                        .ok()
                    } else {
                        None
                    };

                    Ok::<_, YejianError>((
                        pixmap,
                        geom.rot_full_w,
                        geom.rot_full_h,
                        image_rects,
                        coverage,
                    ))
                })
            })?;

        let image = rotate_rgba_image(pixmap_to_rgba(pixmap), req.rotation);
        Ok((
            RenderedBitmap {
                width: image.width(),
                height: image.height(),
                full_width: rot_full_w,
                full_height: rot_full_h,
                image,
                image_rects,
                backend: BackendKind::HayroFallback,
            },
            coverage,
        ))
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

    fn reset_thread_coverage_passes() {
        THREAD_COVERAGE_PASS_COUNT.with(|c| c.set(0));
    }

    fn thread_coverage_passes() -> usize {
        THREAD_COVERAGE_PASS_COUNT.with(Cell::get)
    }

    /// Build a 1-page PDF (`240 x 170 pt`) with a clipped photo, an SMask cutout
    /// photo, and overlapping text labels on the clipped/transparent margins.
    fn build_photo_and_labels_pdf(include_form_xobject: bool) -> Vec<u8> {
        let mut pdf = lopdf::Document::with_version("1.5");
        let pages = pdf.new_object_id();
        let font = pdf.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        });
        let gray = pdf.add_object(lopdf::Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => 8,
                "Height" => 8, "BitsPerComponent" => 8, "ColorSpace" => "DeviceGray",
            },
            [255, 255, 0, 0, 0, 0, 0, 0].repeat(8),
        ));
        let mut image = dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 8,
            "Height" => 8, "BitsPerComponent" => 8, "ColorSpace" => "DeviceRGB",
        };
        let pixels = [224u8, 79, 18].repeat(64);
        let photo = pdf.add_object(lopdf::Stream::new(image.clone(), pixels.clone()));
        image.set("SMask", gray);
        let cutout = pdf.add_object(lopdf::Stream::new(image, pixels));

        let mut xobjects = dictionary! {
            "Photo" => photo,
            "Cutout" => cutout,
        };
        let mut ops = String::from(
            "q 20 95 50 60 re W* n 200 0 0 60 20 95 cm /Photo Do Q\n\
             q 200 0 0 60 20 15 cm /Cutout Do Q\n\
             BT /F1 16 Tf 87 119 Td (Milk Tea 123) Tj 0 -80 Td (Milk Tea 123) Tj ET\n",
        );

        if include_form_xobject {
            let green_pixels = [34u8, 177, 76].repeat(64);
            let form_img = pdf.add_object(lopdf::Stream::new(
                dictionary! {
                    "Type" => "XObject", "Subtype" => "Image", "Width" => 8,
                    "Height" => 8, "BitsPerComponent" => 8, "ColorSpace" => "DeviceRGB",
                },
                green_pixels,
            ));
            let form = pdf.add_object(lopdf::Stream::new(
                dictionary! {
                    "Type" => "XObject", "Subtype" => "Form",
                    "BBox" => vec![0.into(), 0.into(), 30.into(), 30.into()],
                    "Resources" => dictionary! { "XObject" => dictionary! { "Inner" => form_img } },
                },
                b"q 30 0 0 30 0 0 cm /Inner Do Q".to_vec(),
            ));
            xobjects.set("NestedForm", form);
            ops.push_str("q 1 0 0 1 195 130 cm /NestedForm Do Q\n");
        }

        let content = pdf.add_object(lopdf::Stream::new(dictionary! {}, ops.into_bytes()));
        let page = pdf.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => content,
            "Resources" => dictionary! {
                "Font" => dictionary! { "F1" => font },
                "XObject" => xobjects,
            },
            "MediaBox" => vec![0.into(), 0.into(), 240.into(), 170.into()],
        });
        pdf.objects.insert(
            pages,
            dictionary! {
                "Type" => "Pages", "Count" => 1, "Kids" => vec![page.into()],
            }
            .into(),
        );
        let root = pdf.add_object(dictionary! {
            "Type" => "Catalog", "Pages" => pages,
        });
        pdf.trailer.set("Root", root);
        save_lopdf(&mut pdf)
    }

    /// Build a 1-page PDF containing a white-background raster chart with a colored plot line.
    fn build_white_chart_pdf() -> Vec<u8> {
        let mut pdf = lopdf::Document::with_version("1.5");
        let pages = pdf.new_object_id();
        let w = 64usize;
        let h = 64usize;
        let mut rgb = vec![252u8; w * h * 3];
        // Draw a vivid red horizontal plot band across the middle rows (y = 26..38).
        for y in 26..38 {
            for x in 8..56 {
                let idx = (y * w + x) * 3;
                rgb[idx] = 220;
                rgb[idx + 1] = 35;
                rgb[idx + 2] = 35;
            }
        }
        let chart = pdf.add_object(lopdf::Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image",
                "Width" => w as i64, "Height" => h as i64,
                "BitsPerComponent" => 8, "ColorSpace" => "DeviceRGB",
            },
            rgb,
        ));
        let content = pdf.add_object(lopdf::Stream::new(
            dictionary! {},
            b"q 160 0 0 160 20 20 cm /Chart Do Q".to_vec(),
        ));
        let page = pdf.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => content,
            "Resources" => dictionary! { "XObject" => dictionary! { "Chart" => chart } },
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
        });
        pdf.objects.insert(
            pages,
            dictionary! {
                "Type" => "Pages", "Count" => 1, "Kids" => vec![page.into()],
            }
            .into(),
        );
        let root = pdf.add_object(dictionary! {
            "Type" => "Catalog", "Pages" => pages,
        });
        pdf.trailer.set("Root", root);
        save_lopdf(&mut pdf)
    }

    /// Build a 1-page text-only PDF with no raster images.
    fn build_text_only_pdf() -> Vec<u8> {
        let mut pdf = lopdf::Document::with_version("1.5");
        let pages = pdf.new_object_id();
        let font = pdf.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        });
        let content = pdf.add_object(lopdf::Stream::new(
            dictionary! {},
            b"BT /F1 16 Tf 20 120 Td (Pure text page without images) Tj ET".to_vec(),
        ));
        let page = pdf.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => content,
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
            "MediaBox" => vec![0.into(), 0.into(), 240.into(), 170.into()],
        });
        pdf.objects.insert(
            pages,
            dictionary! {
                "Type" => "Pages", "Count" => 1, "Kids" => vec![page.into()],
            }
            .into(),
        );
        let root = pdf.add_object(dictionary! {
            "Type" => "Catalog", "Pages" => pages,
        });
        pdf.trailer.set("Root", root);
        save_lopdf(&mut pdf)
    }

    #[test]
    fn night_color_preserves_embedded_photo_pixels_and_emits_image_rects() {
        let engine = PdfEngine::hayro_only();
        let doc = engine
            .open_bytes(build_photo_and_labels_pdf(false), "photo.pdf", None)
            .unwrap();
        let req = RenderPageRequest::at_scale(1, 2.0);
        let raw = doc.render_page(&req).unwrap();
        assert!(!raw.image_rects.is_empty());

        let night_opts = crate::theme::ThemeRenderOptions::new(
            crate::resolve_paper_ink(Some("night_color"), None, None).unwrap(),
        );
        assert!(night_opts.preserve_images);

        let preserved = doc.render_page_themed(&req, &night_opts).unwrap();
        assert!(!preserved.image_rects.is_empty());

        let mut unpreserved_opts = night_opts.clone();
        unpreserved_opts.preserve_images = false;
        let inverted = doc.render_page_themed(&req, &unpreserved_opts).unwrap();

        // Inside the clipped orange photo at (80, 90): uninverted under preserve_images = true
        // (dark themes apply mild dimming ~0.9x while keeping natural hue/polarity).
        let protected = crate::theme::apply_theme_to_image(&raw.image, &night_opts, &raw.image_rects);
        let photo_px = preserved.image.get_pixel(80, 90);
        let inverted_px = inverted.image.get_pixel(80, 90);
        assert_eq!(
            photo_px,
            protected.get_pixel(80, 90),
            "embedded photo pixels must match protected NightColor rendering"
        );
        assert_ne!(photo_px, inverted_px, "disabling preserve_images must invert the photo");
        assert!(photo_px[0] > 180 && photo_px[1] < 100 && photo_px[2] < 40);

        // Paper margin outside images must invert to dark paper.
        let paper_px = preserved.image.get_pixel(5, 5);
        assert!(paper_px[0] < 50 && paper_px[1] < 50 && paper_px[2] < 50);
    }

    #[test]
    fn adaptive_diagrams_darkens_white_chart_background_and_preserves_colored_lines() {
        let engine = PdfEngine::hayro_only();
        let doc = engine
            .open_bytes(build_white_chart_pdf(), "chart.pdf", None)
            .unwrap();
        let req = RenderPageRequest::at_scale(1, 2.0);

        let mut adaptive_opts = crate::theme::ThemeRenderOptions::new(
            crate::resolve_paper_ink(Some("night_color"), None, None).unwrap(),
        );
        adaptive_opts.preserve_images = true;
        adaptive_opts.smart_diagram_adaptive = true;

        let mut plain_opts = adaptive_opts.clone();
        plain_opts.smart_diagram_adaptive = false;

        let adaptive = doc.render_page_themed(&req, &adaptive_opts).unwrap();
        let plain = doc.render_page_themed(&req, &plain_opts).unwrap();
        assert!(!adaptive.image_rects.is_empty());

        // Chart occupies (40..360, 40..360) at scale 2.0.
        // Near-white chart background pixel at (60, 60): softened/darkened when adaptive is on.
        let bg_adaptive = adaptive.image.get_pixel(60, 60);
        let bg_plain = plain.image.get_pixel(60, 60);
        assert!(
            bg_plain[0] > 210 && bg_plain[1] > 210 && bg_plain[2] > 210,
            "without adaptive diagrams, white chart background stays bright: {bg_plain:?}"
        );
        assert!(
            bg_adaptive[0] < 120 && bg_adaptive[1] < 120 && bg_adaptive[2] < 120,
            "with adaptive diagrams, near-white chart background must darken: {bg_adaptive:?}"
        );

        // Red plot line at center (200, 200): stays vivid red in both modes.
        let line_adaptive = adaptive.image.get_pixel(200, 200);
        assert!(
            line_adaptive[0] > 180
                && line_adaptive[0] > line_adaptive[1] + 100
                && line_adaptive[0] > line_adaptive[2] + 100,
            "colored plot line must stay intact under adaptive diagrams: {line_adaptive:?}"
        );
    }

    #[test]
    fn clipped_photo_smask_cutout_and_form_xobject_respect_bounds_and_masks() {
        let engine = PdfEngine::hayro_only();
        let doc = engine
            .open_bytes(build_photo_and_labels_pdf(true), "photo-form.pdf", None)
            .unwrap();

        // Check clipped image box coordinates before and after 90-degree rotation.
        let boxes_0 = doc
            .image_object_boxes(1, 480, 340, PageRotation::Deg0)
            .unwrap();
        assert_eq!(boxes_0.len(), 3, "clipped photo + SMask cutout + Form XObject image");
        assert_eq!(boxes_0[0], PixelRect::new(40, 30, 140, 150));

        let boxes_90 = doc
            .image_object_boxes(1, 340, 480, PageRotation::Deg90)
            .unwrap();
        assert_eq!(boxes_90[0], PixelRect::new(190, 40, 310, 140));

        let req = RenderPageRequest::at_scale(1, 2.0);
        let raw = doc.render_page(&req).unwrap();

        for id in ["pure_black", "night_color", "parchment"] {
            let opts = crate::theme::ThemeRenderOptions::new(
                crate::resolve_paper_ink(Some(id), None, None).unwrap(),
            );
            let result = doc.render_page_themed(&req, &opts).unwrap();
            let normal_paper = crate::theme::apply_theme_to_image(&raw.image, &opts, &[]);
            let protected =
                crate::theme::apply_theme_to_image(&raw.image, &opts, &raw.image_rects);

            // Opaque regions of both clipped photo (y=90) and SMask cutout (y=250) are preserved.
            for y in [90u32, 250u32] {
                assert_eq!(result.image.get_pixel(80, y), protected.get_pixel(80, y));
                assert_ne!(result.image.get_pixel(80, y), normal_paper.get_pixel(80, y));

                // Overlapping text/paper in clipped and transparent SMask margins (left of Form XObject at x=390) has zero bleed.
                let mut ink = 0usize;
                for row in y - 24..y + 24 {
                    for x in 168..385 {
                        ink += usize::from(raw.image.get_pixel(x, row)[0] < 100);
                        assert_eq!(
                            result.image.get_pixel(x, row),
                            normal_paper.get_pixel(x, row),
                            "{id}: Hayro image mask leaked onto label at ({x}, {row})"
                        );
                    }
                }
                assert!(ink > 100);
            }

            // Form XObject green image at PDF (195..225, 130..160) -> pixel (390..450, 20..80).
            assert_eq!(
                result.image.get_pixel(420, 50),
                protected.get_pixel(420, 50),
                "{id}: Form XObject image must be protected"
            );
        }
    }

    #[test]
    fn raster_tile_clips_image_rects_and_rotates_coverage_for_all_rotations() {
        let bytes = build_photo_and_labels_pdf(false);
        let raw_doc = HayroDocument::open(bytes.clone(), None).unwrap();
        let doc = PdfEngine::hayro_only()
            .open_bytes(bytes, "photo-tiles.pdf", None)
            .unwrap();
        let opts = crate::theme::ThemeRenderOptions::new(
            crate::resolve_paper_ink(Some("pure_black"), None, None).unwrap(),
        );

        for (rotation, tile_x, tile_y) in [
            (PageRotation::Deg0, 37u32, 29u32),
            (PageRotation::Deg90, 37u32, 29u32),
            (PageRotation::Deg180, 180u32, 29u32),
            (PageRotation::Deg270, 37u32, 180u32),
        ] {
            let tile_req =
                RenderTileRequest::new(1, 2.0, tile_x, tile_y, 259, 279).with_rotation(rotation);
            let (tile_raw, coverage) = raw_doc.raster_tile(&tile_req, true).unwrap();
            assert!(!tile_raw.image_rects.is_empty(), "{rotation:?}: expected clipped rects");
            for r in &tile_raw.image_rects {
                assert!(r.x1 <= tile_raw.width && r.y1 <= tile_raw.height);
            }
            let mask = coverage.expect("expected rotated coverage mask for tile");
            assert_eq!(
                mask.dimensions(),
                (tile_raw.width, tile_raw.height),
                "{rotation:?}: coverage mask dimensions must match tile dimensions"
            );
            assert!(
                mask.as_raw().contains(&255),
                "{rotation:?}: coverage mask must contain opaque image pixels"
            );
            assert!(
                mask.as_raw().contains(&0),
                "{rotation:?}: coverage mask must contain transparent background pixels"
            );

            // End-to-end themed tile must match cropped themed full page.
            let full = doc
                .render_page_themed(
                    &RenderPageRequest::at_scale(1, 2.0).with_rotation(rotation),
                    &opts,
                )
                .unwrap();
            let tile = doc.render_tile_themed(&tile_req, &opts).unwrap();
            let crop = image::imageops::crop_imm(&full.image, tile_x, tile_y, 259, 279).to_image();
            let delta: u64 = crop
                .as_raw()
                .iter()
                .zip(tile.image.as_raw())
                .map(|(a, b)| u64::from(a.abs_diff(*b)))
                .sum();
            assert!(delta < crop.as_raw().len() as u64, "{rotation:?}: delta={delta}");
        }
    }

    #[test]
    fn text_only_page_skips_coverage_pass_and_emits_empty_rects() {
        let doc = HayroDocument::open(build_text_only_pdf(), None).unwrap();
        reset_thread_coverage_passes();

        let (page_bmp, page_cov) = doc
            .raster_page(&RenderPageRequest::at_scale(1, 2.0), true)
            .unwrap();
        assert!(page_bmp.image_rects.is_empty());
        assert!(page_cov.is_none());

        let (tile_bmp, tile_cov) = doc
            .raster_tile(&RenderTileRequest::new(1, 2.0, 0, 0, 200, 200), true)
            .unwrap();
        assert!(tile_bmp.image_rects.is_empty());
        assert!(tile_cov.is_none());

        assert_eq!(
            thread_coverage_passes(),
            0,
            "pages with no raster images must skip the Hayro coverage pass"
        );
    }

    #[test]
    fn coverage_failure_returns_error_so_caller_falls_back_to_image_rects() {
        let doc = HayroDocument::open(build_photo_and_labels_pdf(false), None).unwrap();
        let page = doc.pdf.pages().first().unwrap();
        let interp_cache = InterpreterCache::new();
        let mut resources = Resources::default();
        let err = render_image_coverage(
            page,
            Affine::IDENTITY,
            100,
            100,
            0,
            0,
            u32::from(u16::MAX) + 1,
            100,
            PageRotation::Deg0,
            &interp_cache,
            &mut resources,
        );
        assert!(err.is_err(), "oversized strip width must return Err for graceful fallback");
    }
}
