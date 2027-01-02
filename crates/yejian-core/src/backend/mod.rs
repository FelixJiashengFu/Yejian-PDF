//! Pluggable PDF rendering & inspection backend (`Pdfium` primary + pure-Rust `Hayro` fallback).

pub mod hayro_fb;
pub mod pdfium;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::{GrayImage, RgbaImage};
use serde::{Deserialize, Serialize};

use crate::error::{Result, YejianError};
use crate::import::SourceFormat;
use crate::security::validate_pdf_magic_header;
use crate::storage::make_doc_key;
use crate::theme::{PixelRect, ThemeRenderOptions};

/// Default maximum rendered image dimension in pixels (16384px — no 2000px cap).
pub const DEFAULT_MAX_RENDER_DIMENSION: u32 = 16_384;

/// Active PDF rendering backend identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendKind {
    Pdfium,
    HayroFallback,
}

impl BackendKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pdfium => "pdfium",
            Self::HayroFallback => "hayro-fallback",
        }
    }
}

/// Clockwise page view rotation in 90-degree increments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PageRotation {
    #[default]
    Deg0 = 0,
    Deg90 = 90,
    Deg180 = 180,
    Deg270 = 270,
}

impl PageRotation {
    pub const fn degrees(self) -> u16 {
        match self {
            Self::Deg0 => 0,
            Self::Deg90 => 90,
            Self::Deg180 => 180,
            Self::Deg270 => 270,
        }
    }

    pub fn from_degrees(deg: i32) -> Self {
        match deg.rem_euclid(360) {
            45..=134 => Self::Deg90,
            135..=224 => Self::Deg180,
            225..=314 => Self::Deg270,
            _ => Self::Deg0,
        }
    }

    pub const fn rotate_cw(self) -> Self {
        match self {
            Self::Deg0 => Self::Deg90,
            Self::Deg90 => Self::Deg180,
            Self::Deg180 => Self::Deg270,
            Self::Deg270 => Self::Deg0,
        }
    }

    pub const fn swaps_axes(self) -> bool {
        matches!(self, Self::Deg90 | Self::Deg270)
    }
}

/// Page dimensions in PDF points (1 pt = 1/72 inch).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSizePt {
    pub width: f32,
    pub height: f32,
}

impl PageSizePt {
    pub const fn rotated(self, rotation: PageRotation) -> Self {
        if rotation.swaps_axes() {
            Self {
                width: self.height,
                height: self.width,
            }
        } else {
            self
        }
    }
}

/// PDF document metadata dictionary fields.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keywords: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creation_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modification_date: Option<String>,
}

/// Recursive Table-of-Contents / Document Outline node (`page` is 1-based).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineNode {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    pub level: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<OutlineNode>,
}

/// Flattened TOC entry (compatible with v1.1.0 MCP `yejian_pdf_info` outline array).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlatOutlineItem {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    pub level: usize,
}

/// Flatten a recursive outline tree in depth-first pre-order, capped at `max_items`.
pub fn flatten_outline(nodes: &[OutlineNode], max_items: usize) -> Vec<FlatOutlineItem> {
    fn walk(nodes: &[OutlineNode], out: &mut Vec<FlatOutlineItem>, max_items: usize) {
        for node in nodes {
            if out.len() >= max_items {
                return;
            }
            out.push(FlatOutlineItem {
                title: node.title.clone(),
                page: node.page,
                level: node.level,
            });
            walk(&node.children, out, max_items);
        }
    }
    let mut out = Vec::new();
    walk(nodes, &mut out, max_items);
    out
}

/// Top-left normalized bounding box (`0.0..=1.0` relative to unrotated page dimensions).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl NormRect {
    pub fn from_pdf_rect(r: PdfRect, page_w: f32, page_h: f32) -> Self {
        let pw = page_w.max(1.0);
        let ph = page_h.max(1.0);
        let x0 = (r.left / pw).clamp(0.0, 1.0);
        let x1 = (r.right / pw).clamp(0.0, 1.0);
        let y0 = ((ph - r.top) / ph).clamp(0.0, 1.0);
        let y1 = ((ph - r.bottom) / ph).clamp(0.0, 1.0);
        Self {
            x: x0.min(x1),
            y: y0.min(y1),
            width: (x1 - x0).abs(),
            height: (y1 - y0).abs(),
        }
    }

    pub fn union(self, other: Self) -> Self {
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = (self.x + self.width).max(other.x + other.width);
        let y1 = (self.y + self.height).max(other.y + other.height);
        Self {
            x: x0,
            y: y0,
            width: (x1 - x0).max(0.0),
            height: (y1 - y0).max(0.0),
        }
    }

    /// Transform a top-left normalized rect under clockwise view rotation.
    pub fn rotated(self, rotation: PageRotation) -> Self {
        let x0 = self.x;
        let y0 = self.y;
        let x1 = self.x + self.width;
        let y1 = self.y + self.height;
        match rotation {
            PageRotation::Deg0 => self,
            PageRotation::Deg90 => Self {
                x: (1.0 - y1).clamp(0.0, 1.0),
                y: x0.clamp(0.0, 1.0),
                width: self.height,
                height: self.width,
            },
            PageRotation::Deg180 => Self {
                x: (1.0 - x1).clamp(0.0, 1.0),
                y: (1.0 - y1).clamp(0.0, 1.0),
                width: self.width,
                height: self.height,
            },
            PageRotation::Deg270 => Self {
                x: y0.clamp(0.0, 1.0),
                y: (1.0 - x1).clamp(0.0, 1.0),
                width: self.height,
                height: self.width,
            },
        }
    }
}

/// PDF user-space bounding box in points (bottom-left origin).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfRect {
    pub left: f32,
    pub bottom: f32,
    pub right: f32,
    pub top: f32,
}

impl PdfRect {
    pub fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            bottom: self.bottom.min(other.bottom),
            right: self.right.max(other.right),
            top: self.top.max(other.top),
        }
    }
}

/// Target of a clickable PDF hyperlink annotation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum LinkTarget {
    /// 1-based destination page inside this PDF.
    InternalPage(u32),
    /// External URI (e.g. `https://...` or `mailto:...`).
    Uri(String),
}

/// Clickable hyperlink on a PDF page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageLink {
    pub rect_norm: NormRect,
    pub rect_pt: PdfRect,
    pub target: LinkTarget,
}

/// Single extracted character with exact byte span in `PageTextData.text` and tight bounds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharBox {
    pub ch: char,
    /// UTF-8 byte offset in [`PageTextData::text`].
    pub byte_offset: usize,
    /// Character index in [`PageTextData::chars`].
    pub char_index: usize,
    pub rect_norm: NormRect,
    pub rect_pt: PdfRect,
}

/// Word or contiguous text run bounding box for fast selection and highlight rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextRect {
    pub text: String,
    pub start_char: usize,
    pub end_char: usize,
    pub rect_norm: NormRect,
    pub rect_pt: PdfRect,
}

/// Extracted text plus character and word bounding boxes for one PDF page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageTextData {
    pub page: u32,
    pub text: String,
    pub chars: Vec<CharBox>,
    pub words: Vec<TextRect>,
}

/// Request parameters for full-page physical-pixel rasterization.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderPageRequest {
    /// 1-based page number.
    pub page: u32,
    /// Scale factor relative to 72 DPI PDF points (e.g., `2.0` = 144 DPI / Retina 100%, `3.0` = 216 DPI).
    /// Ignored if `target_width` is explicitly set.
    pub scale: f32,
    /// Exact desired physical pixel width (taking precedence over `scale` when `Some`).
    pub target_width: Option<u32>,
    /// Clockwise view rotation (`0`, `90`, `180`, `270`).
    pub rotation: PageRotation,
    /// Safety ceiling on the longest side in pixels (default `16384`, never capped at `2000`).
    pub max_dimension: u32,
    /// Whether to also collect raster `Image` object bounding boxes (>16px) for Smart Image Preservation.
    pub include_image_boxes: bool,
}

impl RenderPageRequest {
    pub fn at_scale(page: u32, scale: f32) -> Self {
        Self {
            page,
            scale: scale.max(0.1),
            target_width: None,
            rotation: PageRotation::Deg0,
            max_dimension: DEFAULT_MAX_RENDER_DIMENSION,
            include_image_boxes: true,
        }
    }

    pub fn at_width(page: u32, target_width: u32) -> Self {
        Self {
            page,
            scale: 1.0,
            target_width: Some(target_width.max(1)),
            rotation: PageRotation::Deg0,
            max_dimension: DEFAULT_MAX_RENDER_DIMENSION,
            include_image_boxes: true,
        }
    }

    pub fn with_rotation(mut self, rotation: PageRotation) -> Self {
        self.rotation = rotation;
        self
    }

    pub fn with_max_dimension(mut self, max_dim: u32) -> Self {
        self.max_dimension = max_dim.max(64);
        self
    }

    pub fn with_image_boxes(mut self, include: bool) -> Self {
        self.include_image_boxes = include;
        self
    }
}

/// Request parameters for viewport-driven high-zoom tiled rendering (>250% / 432+ DPI).
#[derive(Debug, Clone, PartialEq)]
pub struct RenderTileRequest {
    /// 1-based page number.
    pub page: u32,
    /// Virtual scale factor relative to 72 DPI PDF points (e.g. `6.0` = 432 DPI).
    pub scale: f32,
    /// Top-left X offset of the tile inside the rotated virtual page bitmap (pixels).
    pub tile_x: u32,
    /// Top-left Y offset of the tile inside the rotated virtual page bitmap (pixels).
    pub tile_y: u32,
    /// Tile width in physical pixels (e.g. `1024`).
    pub tile_width: u32,
    /// Tile height in physical pixels (e.g. `1024`).
    pub tile_height: u32,
    /// Clockwise view rotation (`0`, `90`, `180`, `270`).
    pub rotation: PageRotation,
    /// Collect tile-clipped raster image boxes for Smart Image Preservation.
    pub include_image_boxes: bool,
}

impl RenderTileRequest {
    pub fn new(
        page: u32,
        scale: f32,
        tile_x: u32,
        tile_y: u32,
        tile_width: u32,
        tile_height: u32,
    ) -> Self {
        Self {
            page,
            scale: scale.max(0.25),
            tile_x,
            tile_y,
            tile_width: tile_width.max(1),
            tile_height: tile_height.max(1),
            rotation: PageRotation::Deg0,
            include_image_boxes: true,
        }
    }

    pub fn with_rotation(mut self, rotation: PageRotation) -> Self {
        self.rotation = rotation;
        self
    }
}

/// Result of rasterizing a full page or tile.
#[derive(Debug, Clone)]
pub struct RenderedBitmap {
    /// Width of `image` in pixels.
    pub width: u32,
    /// Height of `image` in pixels.
    pub height: u32,
    /// Full virtual rotated page width at the effective scale.
    pub full_width: u32,
    /// Full virtual rotated page height at the effective scale.
    pub full_height: u32,
    /// Unpremultiplied RGBA8 bitmap (white paper background).
    pub image: RgbaImage,
    /// Detected embedded raster image bounding boxes (>16px) in `image` pixel coordinates.
    pub image_rects: Vec<PixelRect>,
    /// Backend that rendered this bitmap.
    pub backend: BackendKind,
}

/// Keep optional per-pixel image coverage local to a render. It must never
/// survive in the bitmap cache or hold the PDFium lock during theme processing.
pub(crate) type Raster = (RenderedBitmap, Option<GrayImage>);

/// Trait implemented by concrete PDF document backends (`Pdfium` and `HayroFallback`).
pub(crate) trait PdfBackendImpl: Send + Sync {
    fn backend_kind(&self) -> BackendKind;
    fn page_count(&self) -> u32;
    fn page_size_pt(&self, page: u32) -> Result<PageSizePt>;
    fn metadata(&self) -> Result<PdfMetadata>;
    fn outline(&self) -> Result<Vec<OutlineNode>>;
    fn page_links(&self, page: u32) -> Result<Vec<PageLink>>;
    fn extract_page_text(&self, page: u32) -> Result<PageTextData>;
    fn extract_plain_text(&self, page: u32) -> Result<String>;
    fn image_object_boxes(
        &self,
        page: u32,
        rendered_w: u32,
        rendered_h: u32,
        rotation: PageRotation,
    ) -> Result<Vec<PixelRect>>;
    fn render_page(&self, req: &RenderPageRequest) -> Result<RenderedBitmap>;
    fn render_tile(&self, req: &RenderTileRequest) -> Result<RenderedBitmap>;

    fn raster_page(&self, req: &RenderPageRequest, _coverage: bool) -> Result<Raster> {
        Ok((self.render_page(req)?, None))
    }

    fn raster_tile(&self, req: &RenderTileRequest, _coverage: bool) -> Result<Raster> {
        Ok((self.render_tile(req)?, None))
    }

    /// Read-only view of the underlying PDF byte buffer when the backend retains it.
    fn pdf_bytes(&self) -> Option<&[u8]> {
        None
    }
}

/// Pluggable PDF engine factory that auto-discovers `libpdfium` and gracefully falls back
/// to pure-Rust `hayro` if PDFium is unavailable.
#[derive(Debug, Clone)]
pub struct PdfEngine {
    kind: BackendKind,
    pdfium_library_path: Option<PathBuf>,
}

impl PdfEngine {
    /// Initialize the engine automatically: uses `Pdfium` if `libpdfium` is found in any
    /// standard path, otherwise falls back cleanly to pure-Rust `Hayro`.
    pub fn auto() -> Self {
        match pdfium::ensure_pdfium_initialized() {
            Ok(path) => Self {
                kind: BackendKind::Pdfium,
                pdfium_library_path: Some(path),
            },
            Err(reason) => {
                tracing::warn!(
                    "libpdfium unavailable ({reason}); activating pure-Rust hayro-fallback engine"
                );
                Self {
                    kind: BackendKind::HayroFallback,
                    pdfium_library_path: None,
                }
            }
        }
    }

    /// Require PDFium explicitly (returns an error if `libpdfium` cannot be loaded).
    pub fn pdfium_only() -> Result<Self> {
        let path = pdfium::ensure_pdfium_initialized()
            .map_err(|e| YejianError::Backend(format!("PDFium initialization failed: {e}")))?;
        Ok(Self {
            kind: BackendKind::Pdfium,
            pdfium_library_path: Some(path),
        })
    }

    /// Force the pure-Rust zero-dependency `hayro` fallback backend.
    pub fn hayro_only() -> Self {
        Self {
            kind: BackendKind::HayroFallback,
            pdfium_library_path: None,
        }
    }

    /// Active backend kind (`"pdfium"` or `"hayro-fallback"`).
    pub const fn backend_kind(&self) -> BackendKind {
        self.kind
    }

    /// Name string of the active backend (`"pdfium"` or `"hayro-fallback"`).
    pub const fn backend_name(&self) -> &'static str {
        self.kind.as_str()
    }

    /// Resolved `libpdfium` library path when running on the PDFium backend.
    pub fn pdfium_library_path(&self) -> Option<&Path> {
        self.pdfium_library_path.as_deref()
    }

    /// Open a local file from disk. Formats other than PDF are set as a PDF first.
    pub fn open_file(&self, path: &Path, password: Option<&str>) -> Result<YejianDocument> {
        let bytes = fs::read(path)?;
        let file_name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document.pdf".to_string());
        self.open_in(Arc::new(bytes), file_name, password, path.parent())
    }

    /// Open a document from in-memory bytes. Pictures beside a Markdown file are not read.
    pub fn open_bytes(
        &self,
        bytes: Vec<u8>,
        file_name: impl Into<String>,
        password: Option<&str>,
    ) -> Result<YejianDocument> {
        self.open_in(Arc::new(bytes), file_name.into(), password, None)
    }

    /// Open bytes that were read from `folder`. A Markdown or HTML file may show pictures from
    /// that folder and below it, and from nowhere else.
    pub fn open_bytes_in(
        &self,
        bytes: Vec<u8>,
        file_name: impl Into<String>,
        password: Option<&str>,
        folder: &Path,
    ) -> Result<YejianDocument> {
        self.open_in(Arc::new(bytes), file_name.into(), password, Some(folder))
    }

    /// Open a shared in-memory file. The browser can retain the original bytes for
    /// password retries without a second copy of the entire document.
    pub fn open_shared_bytes(
        &self,
        bytes: Arc<Vec<u8>>,
        file_name: impl Into<String>,
        password: Option<&str>,
    ) -> Result<YejianDocument> {
        self.open_in(bytes, file_name.into(), password, None)
    }

    fn open_in(
        &self,
        bytes: Arc<Vec<u8>>,
        file_name: String,
        password: Option<&str>,
        folder: Option<&Path>,
    ) -> Result<YejianDocument> {
        let file_size_bytes = bytes.len() as u64;
        let format = match SourceFormat::detect(&file_name, &bytes) {
            Some(format) => format,
            None if Path::new(&file_name).extension().is_some() => {
                let ext = Path::new(&file_name)
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| format!(".{e}"));
                return Err(match ext {
                    Some(ext) => {
                        YejianError::import_with_detail(crate::ImportErrorKind::UnsupportedFormat, ext)
                    }
                    None => YejianError::import(crate::ImportErrorKind::UnsupportedFormat),
                });
            }
            None => SourceFormat::Pdf,
        };
        let mut missing_glyphs = 0;
        let mut skipped_local_images = 0;
        let bytes = if format == SourceFormat::Pdf {
            validate_pdf_magic_header(&bytes)?;
            bytes
        } else {
            let made = crate::import::to_pdf(&bytes, &file_name, format, folder)?;
            missing_glyphs = made.missing_glyphs;
            skipped_local_images = made.skipped_local_images;
            Arc::new(made.pdf)
        };
        let doc_key = make_doc_key(&file_name, file_size_bytes);

        let converted_pdf_bytes = (self.kind == BackendKind::Pdfium && format != SourceFormat::Pdf)
            .then(|| Arc::clone(&bytes));

        let inner: Arc<dyn PdfBackendImpl> = match self.kind {
            BackendKind::Pdfium => Arc::new(pdfium::PdfiumDocument::open(Arc::unwrap_or_clone(bytes), password)?),
            BackendKind::HayroFallback => Arc::new(hayro_fb::HayroDocument::open(bytes, password)?),
        };

        Ok(YejianDocument {
            file_name,
            file_size_bytes,
            doc_key,
            format,
            missing_glyphs,
            skipped_local_images,
            instance: next_instance(),
            converted_pdf_bytes,
            inner,
        })
    }
}

/// Thread-safe (`Send + Sync + 'static`), high-level opened PDF document handle shared across
/// `yejian-desktop` render workers and `yejian-mcp` async handlers.
#[derive(Clone)]
pub struct YejianDocument {
    file_name: String,
    file_size_bytes: u64,
    doc_key: String,
    format: SourceFormat,
    missing_glyphs: usize,
    skipped_local_images: usize,
    /// Tells apart two opens in this process, even when name and size are equal.
    instance: u64,
    /// Retained converted PDF bytes when a non-PDF file is opened under PDFium.
    converted_pdf_bytes: Option<Arc<Vec<u8>>>,
    inner: Arc<dyn PdfBackendImpl>,
}

fn next_instance() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl std::fmt::Debug for YejianDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YejianDocument")
            .field("file_name", &self.file_name)
            .field("file_size_bytes", &self.file_size_bytes)
            .field("doc_key", &self.doc_key)
            .field("backend", &self.inner.backend_kind())
            .field("page_count", &self.inner.page_count())
            .finish()
    }
}

impl YejianDocument {
    pub fn backend_kind(&self) -> BackendKind {
        self.inner.backend_kind()
    }

    pub fn backend_name(&self) -> &'static str {
        self.inner.backend_kind().as_str()
    }

    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    /// File name without the extension, for places that show the format separately.
    pub fn title(&self) -> String {
        Path::new(&self.file_name)
            .file_stem()
            .map_or_else(|| self.file_name.clone(), |s| s.to_string_lossy().into_owned())
    }

    pub fn file_size_bytes(&self) -> u64 {
        self.file_size_bytes
    }

    /// Unique per open in this process. Clones share it, so it is safe as a key for rendered
    /// pages; `doc_key` is not, because two files can share a name and a size.
    pub fn instance_id(&self) -> u64 {
        self.instance
    }

    pub fn doc_key(&self) -> &str {
        &self.doc_key
    }

    /// Format of the file on disk. Everything after opening works on a PDF.
    pub fn source_format(&self) -> SourceFormat {
        self.format
    }

    /// Read-only view of the in-memory PDF bytes when available (always available on Hayro,
    /// and retained for non-PDF imports on PDFium without duplicating native PDF buffers).
    pub fn pdf_bytes(&self) -> Option<&[u8]> {
        self.inner
            .pdf_bytes()
            .or_else(|| self.converted_pdf_bytes.as_deref().map(Vec::as_slice))
    }

    /// Distinct characters that no available font could draw while importing.
    pub fn missing_glyphs(&self) -> usize {
        self.missing_glyphs
    }

    /// Local image references that could not be resolved while importing Markdown or HTML.
    pub fn skipped_local_images(&self) -> usize {
        self.skipped_local_images
    }

    pub fn page_count(&self) -> u32 {
        self.inner.page_count()
    }

    pub fn page_size_pt(&self, page: u32) -> Result<PageSizePt> {
        self.validate_page(page)?;
        self.inner.page_size_pt(page)
    }

    pub fn metadata(&self) -> Result<PdfMetadata> {
        self.inner.metadata()
    }

    pub fn outline(&self) -> Result<Vec<OutlineNode>> {
        self.inner.outline()
    }

    pub fn page_links(&self, page: u32) -> Result<Vec<PageLink>> {
        self.validate_page(page)?;
        self.inner.page_links(page)
    }

    pub fn extract_page_text(&self, page: u32) -> Result<PageTextData> {
        self.validate_page(page)?;
        self.inner.extract_page_text(page)
    }

    pub fn extract_plain_text(&self, page: u32) -> Result<String> {
        self.validate_page(page)?;
        self.inner.extract_plain_text(page)
    }

    pub fn image_object_boxes(
        &self,
        page: u32,
        rendered_w: u32,
        rendered_h: u32,
        rotation: PageRotation,
    ) -> Result<Vec<PixelRect>> {
        self.validate_page(page)?;
        self.inner
            .image_object_boxes(page, rendered_w, rendered_h, rotation)
    }

    pub fn render_page(&self, req: &RenderPageRequest) -> Result<RenderedBitmap> {
        self.validate_page(req.page)?;
        self.inner.render_page(req)
    }

    pub fn render_tile(&self, req: &RenderTileRequest) -> Result<RenderedBitmap> {
        self.validate_page(req.page)?;
        self.inner.render_tile(req)
    }

    /// Render a page and immediately apply Yejian paper-ink theming + Smart Image Preservation.
    pub fn render_page_themed(
        &self,
        req: &RenderPageRequest,
        theme: &ThemeRenderOptions,
    ) -> Result<RenderedBitmap> {
        self.validate_page(req.page)?;
        let (mut rendered, coverage) = self.inner.raster_page(req, theme.needs_image_mask())?;
        rendered.image = theme.apply_owned(rendered.image, &rendered.image_rects, coverage);
        Ok(rendered)
    }

    /// Render a high-zoom tile and apply Yejian paper-ink theming + tile-clipped Smart Image Preservation.
    pub fn render_tile_themed(
        &self,
        req: &RenderTileRequest,
        theme: &ThemeRenderOptions,
    ) -> Result<RenderedBitmap> {
        self.validate_page(req.page)?;
        let (mut rendered, coverage) = self.inner.raster_tile(req, theme.needs_image_mask())?;
        rendered.image = theme.apply_owned(rendered.image, &rendered.image_rects, coverage);
        Ok(rendered)
    }

    fn validate_page(&self, page: u32) -> Result<()> {
        let total = self.page_count();
        if page == 0 || page > total {
            return Err(YejianError::PageOutOfRange {
                page,
                total_pages: total,
            });
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn from_backend_for_test(
        file_name: impl Into<String>,
        file_size_bytes: u64,
        inner: Arc<dyn PdfBackendImpl>,
    ) -> Self {
        let file_name = file_name.into();
        let doc_key = make_doc_key(&file_name, file_size_bytes);
        Self {
            file_name,
            file_size_bytes,
            doc_key,
            format: SourceFormat::Pdf,
            missing_glyphs: 0,
            skipped_local_images: 0,
            instance: next_instance(),
            converted_pdf_bytes: None,
            inner,
        }
    }
}

/// Rotate an `RgbaImage` clockwise by `rotation`.
pub(crate) fn rotate_rgba_image(img: RgbaImage, rotation: PageRotation) -> RgbaImage {
    match rotation {
        PageRotation::Deg0 => img,
        PageRotation::Deg90 => image::imageops::rotate90(&img),
        PageRotation::Deg180 => image::imageops::rotate180(&img),
        PageRotation::Deg270 => image::imageops::rotate270(&img),
    }
}

/// Transform a pixel rect from unrotated `(w, h)` image space into rotated image space.
pub(crate) fn rotate_pixel_rect(
    r: PixelRect,
    unrotated_w: u32,
    unrotated_h: u32,
    rotation: PageRotation,
) -> PixelRect {
    match rotation {
        PageRotation::Deg0 => r,
        PageRotation::Deg90 => PixelRect::new(
            unrotated_h.saturating_sub(r.y1),
            r.x0,
            unrotated_h.saturating_sub(r.y0),
            r.x1,
        ),
        PageRotation::Deg180 => PixelRect::new(
            unrotated_w.saturating_sub(r.x1),
            unrotated_h.saturating_sub(r.y1),
            unrotated_w.saturating_sub(r.x0),
            unrotated_h.saturating_sub(r.y0),
        ),
        PageRotation::Deg270 => PixelRect::new(
            r.y0,
            unrotated_w.saturating_sub(r.x1),
            r.y1,
            unrotated_w.saturating_sub(r.x0),
        ),
    }
}

/// Clip page-space image rects into tile-local pixel coordinates `(0..tile_w, 0..tile_h)`.
pub(crate) fn clip_rects_to_tile(
    page_rects: &[PixelRect],
    tile_x: u32,
    tile_y: u32,
    tile_w: u32,
    tile_h: u32,
) -> Vec<PixelRect> {
    let tx1 = tile_x.saturating_add(tile_w);
    let ty1 = tile_y.saturating_add(tile_h);
    let mut out = Vec::new();
    for &r in page_rects {
        let cx0 = r.x0.max(tile_x);
        let cy0 = r.y0.max(tile_y);
        let cx1 = r.x1.min(tx1);
        let cy1 = r.y1.min(ty1);
        if cx1 > cx0 && cy1 > cy0 {
            out.push(PixelRect::new(
                cx0 - tile_x,
                cy0 - tile_y,
                cx1 - tile_x,
                cy1 - tile_y,
            ));
        }
    }
    out
}

/// Compute effective scale and unrotated pixel dimensions respecting `target_width` and `max_dimension`.
pub(crate) fn compute_render_dimensions(
    w_pt: f32,
    h_pt: f32,
    req: &RenderPageRequest,
) -> (f32, u32, u32) {
    let w_pt = w_pt.max(1.0);
    let h_pt = h_pt.max(1.0);
    let rotated_base_w = if req.rotation.swaps_axes() {
        h_pt
    } else {
        w_pt
    };
    let mut scale = match req.target_width {
        Some(tw) => tw as f32 / rotated_base_w,
        None => req.scale,
    }
    .max(0.1);

    let max_dim = req.max_dimension.max(64) as f32;
    let longest = w_pt.max(h_pt) * scale;
    if longest > max_dim {
        scale *= max_dim / longest;
    }

    let unrot_w = (w_pt * scale).round().max(1.0) as u32;
    let unrot_h = (h_pt * scale).round().max(1.0) as u32;
    (scale, unrot_w, unrot_h)
}

/// Clamped tile dimensions and inverse-rotated unrotated-page coordinates for tiled rendering.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TileGeometry {
    pub(crate) scale: f32,
    pub(crate) unrot_full_w: u32,
    pub(crate) unrot_full_h: u32,
    pub(crate) rot_full_w: u32,
    pub(crate) rot_full_h: u32,
    pub(crate) rx0: u32,
    pub(crate) ry0: u32,
    pub(crate) ux: u32,
    pub(crate) uy: u32,
    pub(crate) uw: u32,
    pub(crate) uh: u32,
}

/// Compute clamped tile bounds and map the requested rotated tile into unrotated page pixels.
pub(crate) fn compute_tile_geometry(w_pt: f32, h_pt: f32, req: &RenderTileRequest) -> TileGeometry {
    let w_pt = w_pt.max(1.0);
    let h_pt = h_pt.max(1.0);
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

    TileGeometry {
        scale,
        unrot_full_w,
        unrot_full_h,
        rot_full_w,
        rot_full_h,
        rx0,
        ry0,
        ux,
        uy,
        uw,
        uh,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_tile_geometry_maps_all_four_rotations() {
        // Non-square page: 100pt x 200pt at scale 2.0 => unrotated 200x400.
        let w_pt = 100.0;
        let h_pt = 200.0;

        let req_deg0 =
            RenderTileRequest::new(1, 2.0, 20, 30, 50, 60).with_rotation(PageRotation::Deg0);
        let g0 = compute_tile_geometry(w_pt, h_pt, &req_deg0);
        assert_eq!(
            g0,
            TileGeometry {
                scale: 2.0,
                unrot_full_w: 200,
                unrot_full_h: 400,
                rot_full_w: 200,
                rot_full_h: 400,
                rx0: 20,
                ry0: 30,
                ux: 20,
                uy: 30,
                uw: 50,
                uh: 60,
            }
        );

        let req_deg90 =
            RenderTileRequest::new(1, 2.0, 20, 30, 50, 60).with_rotation(PageRotation::Deg90);
        let g90 = compute_tile_geometry(w_pt, h_pt, &req_deg90);
        assert_eq!(
            g90,
            TileGeometry {
                scale: 2.0,
                unrot_full_w: 200,
                unrot_full_h: 400,
                rot_full_w: 400,
                rot_full_h: 200,
                rx0: 20,
                ry0: 30,
                ux: 30,
                uy: 330,
                uw: 60,
                uh: 50,
            }
        );

        let req_deg180 =
            RenderTileRequest::new(1, 2.0, 20, 30, 50, 60).with_rotation(PageRotation::Deg180);
        let g180 = compute_tile_geometry(w_pt, h_pt, &req_deg180);
        assert_eq!(
            g180,
            TileGeometry {
                scale: 2.0,
                unrot_full_w: 200,
                unrot_full_h: 400,
                rot_full_w: 200,
                rot_full_h: 400,
                rx0: 20,
                ry0: 30,
                ux: 130,
                uy: 310,
                uw: 50,
                uh: 60,
            }
        );

        let req_deg270 =
            RenderTileRequest::new(1, 2.0, 20, 30, 50, 60).with_rotation(PageRotation::Deg270);
        let g270 = compute_tile_geometry(w_pt, h_pt, &req_deg270);
        assert_eq!(
            g270,
            TileGeometry {
                scale: 2.0,
                unrot_full_w: 200,
                unrot_full_h: 400,
                rot_full_w: 400,
                rot_full_h: 200,
                rx0: 20,
                ry0: 30,
                ux: 110,
                uy: 20,
                uw: 60,
                uh: 50,
            }
        );

        // Verify round-trip: rotating the unrotated tile rect reproduces the rotated tile rect.
        for (rot, g) in [
            (PageRotation::Deg0, g0),
            (PageRotation::Deg90, g90),
            (PageRotation::Deg180, g180),
            (PageRotation::Deg270, g270),
        ] {
            let unrot_rect = PixelRect::new(g.ux, g.uy, g.ux + g.uw, g.uy + g.uh);
            let rotated = rotate_pixel_rect(unrot_rect, g.unrot_full_w, g.unrot_full_h, rot);
            assert_eq!(rotated, PixelRect::new(20, 30, 70, 90), "rot={rot:?}");
        }
    }

    #[test]
    fn compute_tile_geometry_clamps_out_of_bounds_and_zero_sized_tiles() {
        let req_oob = RenderTileRequest {
            page: 1,
            scale: 1.0,
            tile_x: 500,
            tile_y: 600,
            tile_width: 200,
            tile_height: 200,
            rotation: PageRotation::Deg90,
            include_image_boxes: true,
        };
        // 100x200 at scale 1.0 rotated 90 => rot_full = 200x100
        let g = compute_tile_geometry(100.0, 200.0, &req_oob);
        assert_eq!(g.rot_full_w, 200);
        assert_eq!(g.rot_full_h, 100);
        assert_eq!(g.rx0, 199);
        assert_eq!(g.ry0, 99);
        assert_eq!((g.uw, g.uh), (1, 1));
        assert_eq!((g.ux, g.uy), (99, 0));

        // Tile starting inside page but extending past right/bottom edge
        let req_partial = RenderTileRequest::new(1, 1.0, 80, 170, 50, 50);
        let gp = compute_tile_geometry(100.0, 200.0, &req_partial);
        assert_eq!((gp.rx0, gp.ry0, gp.uw, gp.uh), (80, 170, 20, 30));

        // Zero-sized tile request directly constructed bypassing RenderTileRequest::new
        let req_zero = RenderTileRequest {
            page: 1,
            scale: 1.0,
            tile_x: 10,
            tile_y: 20,
            tile_width: 0,
            tile_height: 0,
            rotation: PageRotation::Deg0,
            include_image_boxes: false,
        };
        let gz = compute_tile_geometry(100.0, 200.0, &req_zero);
        assert_eq!((gz.ux, gz.uy, gz.uw, gz.uh), (10, 20, 1, 1));
    }

    #[test]
    fn compute_tile_geometry_clamps_sub_minimum_scale_and_degenerate_page_size() {
        let req_tiny_scale = RenderTileRequest {
            page: 1,
            scale: 0.05,
            tile_x: 0,
            tile_y: 0,
            tile_width: 100,
            tile_height: 100,
            rotation: PageRotation::Deg0,
            include_image_boxes: false,
        };
        let g = compute_tile_geometry(100.0, 200.0, &req_tiny_scale);
        assert_eq!(g.scale, 0.25);
        assert_eq!((g.unrot_full_w, g.unrot_full_h), (25, 50));
        assert_eq!((g.rot_full_w, g.rot_full_h), (25, 50));
        assert_eq!((g.uw, g.uh), (25, 50));

        // Degenerate page dimensions (< 1.0) clamp to 1.0 pt -> at scale 0.25 rounds to 0 -> clamped to 1px
        let g_degen = compute_tile_geometry(0.0, -5.0, &req_tiny_scale);
        assert_eq!(g_degen.scale, 0.25);
        assert_eq!((g_degen.unrot_full_w, g_degen.unrot_full_h), (1, 1));
        assert_eq!((g_degen.rot_full_w, g_degen.rot_full_h), (1, 1));
        assert_eq!((g_degen.rx0, g_degen.ry0), (0, 0));
        assert_eq!(
            (g_degen.ux, g_degen.uy, g_degen.uw, g_degen.uh),
            (0, 0, 1, 1)
        );
    }

    #[test]
    fn yejian_document_exposes_converted_pdf_bytes_for_imported_formats() {
        let engine = PdfEngine::hayro_only();
        let md_doc = engine
            .open_bytes(b"# Hello\n\nConverted markdown body.".to_vec(), "notes.md", None)
            .expect("open markdown");
        assert_eq!(md_doc.source_format(), SourceFormat::Markdown);
        let pdf_bytes = md_doc.pdf_bytes().expect("hayro exposes converted pdf bytes");
        assert!(pdf_bytes.starts_with(b"%PDF-"));

        // Re-opening the exported bytes as a native PDF succeeds cleanly.
        let reopened = engine
            .open_bytes(pdf_bytes.to_vec(), "notes.pdf", None)
            .expect("reopen exported pdf");
        assert_eq!(reopened.source_format(), SourceFormat::Pdf);
        assert_eq!(reopened.page_count(), md_doc.page_count());

        // When PDFium is available, verify imported formats retain PDF bytes while native PDFs do not.
        if let Ok(pdfium_engine) = PdfEngine::pdfium_only() {
            let imported = pdfium_engine
                .open_bytes(b"# PDFium import\n\nBody text.".to_vec(), "guide.md", None)
                .expect("open markdown on pdfium");
            assert_eq!(imported.source_format(), SourceFormat::Markdown);
            let exported = imported
                .pdf_bytes()
                .expect("pdfium retains converted pdf bytes for non-PDF inputs");
            assert!(exported.starts_with(b"%PDF-"));

            let native_pdf = pdfium_engine
                .open_bytes(exported.to_vec(), "guide.pdf", None)
                .expect("open native pdf on pdfium");
            assert_eq!(native_pdf.source_format(), SourceFormat::Pdf);
            assert!(
                native_pdf.pdf_bytes().is_none(),
                "native PDF on PDFium must not retain a duplicate Vec<u8>"
            );
        }
    }
}
