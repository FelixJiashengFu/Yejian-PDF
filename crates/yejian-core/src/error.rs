//! Structured error types for `yejian-core`.

use thiserror::Error;

/// Convenience result alias for all `yejian-core` operations.
pub type Result<T> = std::result::Result<T, YejianError>;

/// Structured classification for non-PDF import failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImportErrorKind {
    UnsupportedFormat,
    EmptyFile,
    BinaryTextFile,
    InvalidArchive,
    ArchiveEntryLimit,
    ArchiveSizeLimit,
    MissingArchiveStructure,
    MalformedXml,
    EmptyBook,
    EmptyComic,
    InvalidImage,
    OversizedImage,
    PdfGenerationFailed,
}

impl ImportErrorKind {
    /// Exhaustive list of all import error kinds.
    pub const ALL: [Self; 13] = [
        Self::UnsupportedFormat,
        Self::EmptyFile,
        Self::BinaryTextFile,
        Self::InvalidArchive,
        Self::ArchiveEntryLimit,
        Self::ArchiveSizeLimit,
        Self::MissingArchiveStructure,
        Self::MalformedXml,
        Self::EmptyBook,
        Self::EmptyComic,
        Self::InvalidImage,
        Self::OversizedImage,
        Self::PdfGenerationFailed,
    ];

    /// Stable machine-readable reason code for MCP and structured diagnostics.
    pub const fn code(self) -> &'static str {
        match self {
            Self::UnsupportedFormat => "UNSUPPORTED_FORMAT",
            Self::EmptyFile => "EMPTY_FILE",
            Self::BinaryTextFile => "BINARY_TEXT_FILE",
            Self::InvalidArchive => "INVALID_ARCHIVE",
            Self::ArchiveEntryLimit => "ARCHIVE_ENTRY_LIMIT",
            Self::ArchiveSizeLimit => "ARCHIVE_SIZE_LIMIT",
            Self::MissingArchiveStructure => "MISSING_ARCHIVE_STRUCTURE",
            Self::MalformedXml => "MALFORMED_XML",
            Self::EmptyBook => "EMPTY_BOOK",
            Self::EmptyComic => "EMPTY_COMIC",
            Self::InvalidImage => "INVALID_IMAGE",
            Self::OversizedImage => "OVERSIZED_IMAGE",
            Self::PdfGenerationFailed => "PDF_GENERATION_FAILED",
        }
    }

    /// Readable English summary for CLI, logs, and default `Display` output.
    pub const fn summary_en(self) -> &'static str {
        match self {
            Self::UnsupportedFormat => "Unsupported file format",
            Self::EmptyFile => "The file is empty",
            Self::BinaryTextFile => "The text file contains binary data",
            Self::InvalidArchive => "Invalid or corrupted archive",
            Self::ArchiveEntryLimit => "Archive contains too many files",
            Self::ArchiveSizeLimit => "Archive exceeds the unpacked size limit",
            Self::MissingArchiveStructure => "Archive is missing required document structure",
            Self::MalformedXml => "Document contains malformed XML",
            Self::EmptyBook => "The book has no readable chapters",
            Self::EmptyComic => "The comic archive contains no readable images",
            Self::InvalidImage => "Invalid or corrupted image data",
            Self::OversizedImage => "Image dimensions exceed the safety limit",
            Self::PdfGenerationFailed => "Failed to generate PDF from imported document",
        }
    }
}

impl std::fmt::Display for ImportErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.summary_en())
    }
}

fn format_import_error(kind: ImportErrorKind, detail: Option<&str>) -> String {
    match detail.map(str::trim).filter(|d| !d.is_empty()) {
        Some(detail) => format!("{kind}: {detail}"),
        None => kind.summary_en().to_owned(),
    }
}

/// Unified error type returned by `yejian-core` APIs.
#[derive(Debug, Error)]
pub enum YejianError {
    #[error("Password required to open encrypted PDF / 该 PDF 已加密，需要提供密码才能打开")]
    PasswordRequired,

    #[error("Incorrect PDF password / PDF 密码错误，请重试")]
    InvalidPassword,

    #[error("Invalid PDF data: {0}")]
    InvalidPdf(String),

    #[error("{}", format_import_error(*kind, detail.as_deref()))]
    Import {
        kind: ImportErrorKind,
        detail: Option<String>,
    },

    #[error(
        "This book is protected by DRM and only opens in its store's app / 这本书有 DRM 加密，只能在购买它的应用里打开"
    )]
    ProtectedBook,

    #[error("PDF exceeds maximum allowed size ({actual_bytes} > {max_bytes} bytes)")]
    FileTooLarge { actual_bytes: u64, max_bytes: u64 },

    #[error("Page {page} out of range (1..={total_pages}) / 页码超出范围")]
    PageOutOfRange { page: u32, total_pages: u32 },

    #[error("Unknown reading background \"{input}\". Available 24 presets or \"none\": {valid}")]
    UnknownBackground { input: String, valid: String },

    #[error("Unknown paper_ink \"{input}\". Available 15 presets or \"custom\": {valid}")]
    UnknownPaperInk { input: String, valid: String },

    #[error(
        "Invalid hex color \"{0}\". Expected #RGB or #RRGGBB / 无效的颜色值，请使用 #RGB 或 #RRGGBB"
    )]
    InvalidColor(String),

    #[error(
        "Access denied: \"{path}\" is outside YEJIAN_ALLOWED_DIRS / 访问被拒绝：路径不在允许目录范围内"
    )]
    PathDenied { path: String },

    #[error("Invalid path: {0}")]
    InvalidPath(String),

    #[error("Blocked URL ({reason}): {url}")]
    SsrfBlocked { url: String, reason: String },

    #[error("Invalid URL \"{url}\": {reason}")]
    InvalidUrl { url: String, reason: String },

    #[error("Invalid regular expression \"{pattern}\": {reason}")]
    InvalidRegex { pattern: String, reason: String },

    #[error("Invalid page range specification \"{spec}\": {reason}")]
    InvalidPageRange { spec: String, reason: String },

    #[error("PDF backend error: {0}")]
    Backend(String),

    #[error("PDF toolkit error: {0}")]
    Toolkit(String),

    #[error("Operation cancelled")]
    Cancelled,

    #[error("Image processing error: {0}")]
    Image(String),

    #[error("Storage error: {0}")]
    Storage(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

impl YejianError {
    /// Construct a structured import error without extra technical detail.
    pub fn import(kind: ImportErrorKind) -> Self {
        Self::Import { kind, detail: None }
    }

    /// Construct a structured import error with optional technical diagnostic context.
    pub fn import_with_detail(kind: ImportErrorKind, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        let detail = if detail.trim().is_empty() {
            None
        } else {
            Some(detail)
        };
        Self::Import { kind, detail }
    }
}
