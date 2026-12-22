//! Structured error types for `yejian-core`.

use thiserror::Error;

/// Convenience result alias for all `yejian-core` operations.
pub type Result<T> = std::result::Result<T, YejianError>;

/// Unified error type returned by `yejian-core` APIs.
#[derive(Debug, Error)]
pub enum YejianError {
    #[error("Password required to open encrypted PDF / 该 PDF 已加密，需要提供密码才能打开")]
    PasswordRequired,

    #[error("Incorrect PDF password / PDF 密码错误，请重试")]
    InvalidPassword,

    #[error("Invalid PDF data: {0}")]
    InvalidPdf(String),

    #[error("{0} / 文件可能已损坏、为空，或者格式不受支持")]
    Import(String),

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

    #[error("Image processing error: {0}")]
    Image(String),

    #[error("Storage error: {0}")]
    Storage(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Json(#[from] serde_json::Error),
}
