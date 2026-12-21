//! Pure-Rust zero-dependency PDF fallback engine backed by `hayro 0.9.0`
//! (`embed-cmaps`, `embed-fonts`) + `lopdf 0.48.0` for metadata & encryption checks.
//!
//! Automatically activated whenever `libpdfium` is not found at runtime.

#[cfg(test)]
use std::cell::Cell;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use hayro::hayro_interpret::{InterpreterSettings, TransformExt as _};
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf as HayroPdf};
use hayro::vello_cpu::kurbo::Affine;
use hayro::vello_cpu::{Pixmap, RenderContext};
use image::RgbaImage;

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
        for pair in entries.chunks_exact(2) {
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
                lopdf::Object::String(bytes, _) => decode_pdf_bytes(bytes),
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
        let geom = compute_tile_geometry(w_pt, h_pt, req);

        let tw_u16 = geom.uw.min(u32::from(u16::MAX)) as u16;
        let th_u16 = geom.uh.min(u32::from(u16::MAX)) as u16;
        let mut ctx = RenderContext::new(tw_u16, th_u16);
        let cache = hayro::RenderCache::new();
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
            full_width: geom.rot_full_w,
            full_height: geom.rot_full_h,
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
