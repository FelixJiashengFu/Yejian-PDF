//! Compile-time embedded assets for single-binary zero-dependency execution:
//! - Self-contained HiDPI MCP App Reader UI (`mcp/ui/reader.html`)
//! - Built-in sample PDF (`mcp/assets/sample-yejian.pdf`)

use std::fs;
use std::path::Path;

/// Canonical MCP App resource URI for the interactive Yejian PDF reader UI.
pub const APP_UI_URI: &str = "ui://yejian-pdf/reader.html";

/// Canonical MCP App HTML MIME type per SEP-1865 (`@modelcontextprotocol/ext-apps`).
pub const APP_UI_MIME_TYPE: &str = "text/html;profile=mcp-app";

/// Embedded self-contained interactive HiDPI Reader HTML (`mcp/ui/reader.html`).
pub const EMBEDDED_READER_HTML: &str = include_str!("../../../mcp/ui/reader.html");

/// Embedded built-in sample PDF (`mcp/assets/sample-yejian.pdf`) so `use_sample: true`
/// works from any working directory without external files.
pub const EMBEDDED_SAMPLE_PDF: &[u8] = include_bytes!("../../../mcp/assets/sample-yejian.pdf");

/// Default file name reported for the embedded sample PDF.
pub const SAMPLE_PDF_FILE_NAME: &str = "sample-yejian.pdf";

/// Load the Reader UI HTML: respects optional runtime override path (`YEJIAN_APP_HTML` / `--app-html`),
/// falling back seamlessly to the compile-time embedded `mcp/ui/reader.html`.
pub fn load_reader_html(override_path: Option<&Path>) -> (String, &'static str) {
    if let Some(path) = override_path
        && let Ok(content) = fs::read_to_string(path)
        && !content.trim().is_empty()
    {
        return (content, "override-file");
    }
    (EMBEDDED_READER_HTML.to_string(), "embedded")
}
