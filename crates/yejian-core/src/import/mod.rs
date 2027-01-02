//! Opens books, documents and pictures that are not PDFs.
//!
//! Each file is set as a vector PDF in memory and then read by the same engine as any PDF.
//! Text stays text, drawings stay drawings, and pictures keep all their pixels, so zoom,
//! search, notes, the outline and the toolbox need no second code path. The original file is
//! never changed and nothing is fetched from the network.

mod archive;
mod fonts;
mod markup;
mod math;
mod picture;
#[cfg(test)]
mod tests;
mod typeset;

use std::path::Path;

use fonts::FontBook;
pub use fonts::KAI as KAI_FONT;

use serde::{Deserialize, Serialize};

use crate::error::{ImportErrorKind, Result, YejianError};

/// What a file is, by content first and by name second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SourceFormat {
    Pdf,
    Epub,
    Docx,
    FictionBook,
    Markdown,
    Html,
    Text,
    Code,
    Csv,
    Svg,
    Image,
    Comic,
}

const PICTURES: &[&str] = &[
    "png", "jpg", "jpeg", "jfif", "webp", "gif", "bmp", "tif", "tiff",
];
const CODE: &[&str] = &[
    "rs", "py", "js", "mjs", "ts", "tsx", "jsx", "c", "h", "cpp", "hpp", "cc", "cs", "java", "kt",
    "go", "swift", "rb", "php", "lua", "r", "m", "jl", "sql", "sh", "bash", "zsh", "ps1", "bat",
    "css", "scss", "json", "jsonl", "yaml", "yml", "toml", "ini", "cfg", "xml", "tex", "bib",
    "log", "diff", "patch", "vue", "f90", "asm",
];

/// Extensions for the file picker, by group: Chinese name, English name, extensions.
pub const OPEN_GROUPS: &[(&str, &str, &[&str])] = &[
    ("PDF 文档", "PDF", &["pdf"]),
    ("电子书", "Books", &["epub", "fb2", "txt"]),
    (
        "文稿",
        "Documents",
        &[
            "docx", "md", "markdown", "html", "htm", "xhtml", "csv", "tsv",
        ],
    ),
    (
        "图片与漫画",
        "Pictures and comics",
        &[
            "png", "jpg", "jpeg", "jfif", "webp", "gif", "bmp", "tif", "tiff", "svg", "cbz",
        ],
    ),
    ("代码与配置", "Source code", CODE),
];

fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn is_picture_name(name: &str) -> bool {
    let ext = extension(name);
    PICTURES.contains(&ext.as_str()) || ext == "svg"
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(4096)];
    let text = String::from_utf8_lossy(head);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    text.starts_with("<svg")
        || (text.starts_with("<?xml") || text.starts_with("<!")) && text.contains("<svg")
}

/// True when the reader opens files with this name.
pub fn is_supported_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| SourceFormat::from_name(n).is_some())
}

impl SourceFormat {
    pub fn from_name(name: &str) -> Option<Self> {
        let ext = extension(name);
        Some(match ext.as_str() {
            "pdf" => Self::Pdf,
            "epub" => Self::Epub,
            "docx" | "docm" => Self::Docx,
            "fb2" => Self::FictionBook,
            "md" | "markdown" | "mdown" => Self::Markdown,
            "html" | "htm" | "xhtml" => Self::Html,
            "txt" | "text" => Self::Text,
            "csv" | "tsv" => Self::Csv,
            "svg" => Self::Svg,
            "cbz" => Self::Comic,
            e if PICTURES.contains(&e) => Self::Image,
            e if CODE.contains(&e) => Self::Code,
            _ => return None,
        })
    }

    pub fn detect(name: &str, bytes: &[u8]) -> Option<Self> {
        let named = Self::from_name(name);
        if crate::security::validate_pdf_magic_header(bytes).is_ok() {
            // Source code may mention the PDF signature. Binary formats cannot start with it.
            if !matches!(
                named,
                Some(Self::Code | Self::Text | Self::Markdown | Self::Html)
            ) || bytes.starts_with(b"%PDF-")
            {
                return Some(Self::Pdf);
            }
        }
        if image::guess_format(bytes).is_ok_and(|f| {
            use image::ImageFormat as F;
            matches!(f, F::Png | F::Jpeg | F::Gif | F::WebP | F::Bmp | F::Tiff)
        }) && !matches!(named, Some(Self::Code | Self::Text | Self::Markdown))
        {
            return Some(Self::Image);
        }
        if bytes.starts_with(b"PK") {
            let Ok(parts) = archive::Parts::open(bytes) else {
                return named;
            };
            return if parts.has("META-INF/container.xml") {
                Some(Self::Epub)
            } else if parts.has("word/document.xml") {
                Some(Self::Docx)
            } else if named == Some(Self::Comic) {
                Some(Self::Comic)
            } else {
                named.filter(|f| matches!(f, Self::Pdf | Self::Epub | Self::Docx))
            };
        }
        named
    }

    /// Short badge text.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Epub => "EPUB",
            Self::Docx => "WORD",
            Self::FictionBook => "FB2",
            Self::Markdown => "MD",
            Self::Html => "HTML",
            Self::Text => "TXT",
            Self::Code => "CODE",
            Self::Csv => "CSV",
            Self::Svg => "SVG",
            Self::Image => "IMG",
            Self::Comic => "CBZ",
        }
    }

    /// Formats that hold books and documents, as opposed to source code and data files.
    pub const fn is_document(self) -> bool {
        !matches!(self, Self::Code | Self::Csv | Self::Text)
    }
}

/// UTF-8 and UTF-16 with a byte order mark, then a guess for older encodings.
fn decode_text(bytes: &[u8]) -> String {
    if let Some((encoding, skip)) = encoding_rs::Encoding::for_bom(bytes) {
        return encoding
            .decode_without_bom_handling(&bytes[skip..])
            .0
            .into_owned();
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    // XML and HTML name their encoding.
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
    for key in ["encoding=", "charset="] {
        if let Some(at) = head.find(key) {
            let label: String = head[at + key.len()..]
                .trim_start_matches(['"', '\''])
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                .collect();
            if let Some(encoding) = encoding_rs::Encoding::for_label(label.as_bytes())
                && encoding != encoding_rs::UTF_8
            {
                return encoding.decode(bytes).0.into_owned();
            }
        }
    }
    let mut guess = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Allow);
    guess.feed(bytes, true);
    guess
        .guess(None, chardetng::Utf8Detection::Allow)
        .decode(bytes)
        .0
        .into_owned()
}

fn text_of(bytes: &[u8]) -> Result<String> {
    let wide = bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]);
    if !wide && bytes[..bytes.len().min(8192)].contains(&0) {
        return Err(YejianError::import(ImportErrorKind::BinaryTextFile));
    }
    let text = decode_text(bytes);
    if text.trim().is_empty() {
        return Err(YejianError::import(ImportErrorKind::EmptyFile));
    }
    Ok(text)
}

/// Outcome of setting a file as a PDF.
pub struct Imported {
    pub pdf: Vec<u8>,
    /// Characters that no available font could draw.
    pub missing_glyphs: usize,
    /// Unresolved local image references skipped during Markdown or HTML import.
    pub skipped_local_images: usize,
}

/// Set a non-PDF file as a PDF.
///
/// `folder` is where a Markdown or HTML file lives. Its pictures are read from there and
/// from below, and nowhere else.
pub fn to_pdf(
    bytes: &[u8],
    name: &str,
    format: SourceFormat,
    folder: Option<&Path>,
) -> Result<Imported> {
    let stem = Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned());
    let done = |pdf| Imported {
        pdf,
        missing_glyphs: 0,
        skipped_local_images: 0,
    };
    let beside = |src: &str| -> Option<Vec<u8>> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (src, folder);
            None
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let src = src.split(['?', '#']).next()?;
            if src.contains("://") || src.starts_with("//") || !is_picture_name(src) {
                return None;
            }
            let root = folder?.canonicalize().ok()?;
            let path = root.join(markup::percent_decode(src)).canonicalize().ok()?;
            let small = path.metadata().ok()?.len() <= 256 << 20;
            (path.starts_with(&root) && small)
                .then(|| std::fs::read(path).ok())
                .flatten()
        }
    };
    let mut book = match format {
        SourceFormat::Pdf => return Ok(done(bytes.to_vec())),
        SourceFormat::Image | SourceFormat::Svg => {
            let picture = match format {
                SourceFormat::Svg => picture::Picture::svg(bytes)?,
                _ => picture::Picture::load(bytes)?,
            };
            return typeset::pictures_to_pdf(&[(None, picture)], false, stem.as_deref()).map(done);
        }
        SourceFormat::Comic => {
            let pages = archive::comic(bytes)?;
            return typeset::pictures_to_pdf(&pages, true, stem.as_deref()).map(done);
        }
        SourceFormat::Epub => archive::epub(bytes)?,
        SourceFormat::Docx => archive::docx(bytes)?,
        SourceFormat::FictionBook => {
            use base64::Engine as _;
            let text = text_of(bytes)?;
            let (pictures, [title, author]) = archive::fiction_book_parts(&text);
            let mut book = markup::fiction_book(&text, &|src| {
                let data = pictures.get(src.trim_start_matches('#'))?;
                base64::engine::general_purpose::STANDARD.decode(data).ok()
            });
            book.title = title;
            book.author = author;
            book
        }
        SourceFormat::Markdown => markup::markdown(&text_of(bytes)?, &beside),
        SourceFormat::Html => markup::html(&text_of(bytes)?, &beside),
        SourceFormat::Text => markup::plain(&text_of(bytes)?),
        SourceFormat::Code => markup::code(&text_of(bytes)?),
        SourceFormat::Csv => markup::csv(&text_of(bytes)?, extension(name) == "tsv"),
    };
    if book.title.as_ref().is_none_or(|t| t.trim().is_empty()) {
        book.title = stem;
    }
    let mut fonts = FontBook::shared()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    fonts.missing.clear();
    let pdf = typeset::book_to_pdf(&book, &mut fonts)?;
    Ok(Imported {
        pdf,
        missing_glyphs: fonts.missing.len(),
        skipped_local_images: book.skipped_local_images,
    })
}
