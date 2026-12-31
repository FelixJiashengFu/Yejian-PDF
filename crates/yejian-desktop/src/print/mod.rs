//! Cross-platform native desktop printing backends.
//!
//! - **Windows**: native `PrintDlgW` dialog + GDI `StretchDIBits` (`windows.rs`).
//! - **macOS**: native `PDFKit` `NSPrintOperation` panel on the main thread (`macos.rs`).
//! - **Linux**: CUPS `lp` / `lpr` stdin submission with `lpstat` discovery (`linux.rs`).

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

/// Final outcome of a native print operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativePrintOutcome {
    Completed { pages: usize },
    Cancelled,
    Error(String),
}

/// Discover available system printers.
///
/// Windows and macOS present native OS print dialogs that handle printer selection
/// themselves, so this returns an empty list on those platforms. On Linux, it queries
/// CUPS via `lpstat`.
#[allow(dead_code)]
pub fn list_system_printers() -> (Vec<String>, Option<String>) {
    #[cfg(target_os = "linux")]
    {
        linux::list_cups_printers()
    }
    #[cfg(not(target_os = "linux"))]
    {
        (Vec::new(), None)
    }
}

/// Sanitize a document title for OS print spoolers (strips control characters, caps length).
#[allow(dead_code)]
pub fn sanitize_job_title(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Yejian PDF Document".to_string()
    } else {
        trimmed.to_string()
    }
}
