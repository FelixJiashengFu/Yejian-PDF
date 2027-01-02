//! Interface language (简体中文 / English).
//!
//! The language is a process-wide setting read on every frame, so a switch in the appearance
//! panel takes effect on the next repaint without threading a parameter through every panel.
//! Strings stay next to the code that shows them: `tr("中文", "English")` for plain text and
//! `trf!("第 {} 页", "Page {}", n)` for formatted text.

#[cfg(not(test))]
use std::sync::atomic::{AtomicU8, Ordering};

use yejian_core::{BACKGROUNDS, ImportErrorKind, PAPER_INKS};

/// Interface language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Zh,
    En,
}

impl Lang {
    /// Stable id stored in `reading-memory.json`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
        }
    }

    pub fn parse(input: &str) -> Option<Self> {
        match input.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "zh-hans" | "cn" | "chinese" | "中文" => Some(Self::Zh),
            "en" | "en-us" | "en-gb" | "english" => Some(Self::En),
            _ => None,
        }
    }

    /// Best guess from the operating system's locale, used on first launch only.
    pub fn from_system() -> Self {
        let locale = std::env::var("YEJIAN_LANG")
            .ok()
            .or_else(|| std::env::var("LANG").ok())
            .unwrap_or_default();
        if locale.is_empty() {
            return Self::Zh;
        }
        Self::parse(&locale)
            .or_else(|| {
                let lower = locale.to_ascii_lowercase();
                if lower.starts_with("en") {
                    Some(Self::En)
                } else {
                    None
                }
            })
            .unwrap_or(Self::Zh)
    }
}

#[cfg(not(test))]
static CURRENT: AtomicU8 = AtomicU8::new(0);

#[cfg(not(test))]
pub fn set_lang(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

#[cfg(not(test))]
pub fn lang() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == Lang::En as u8 {
        Lang::En
    } else {
        Lang::Zh
    }
}

// Each parallel UI test owns an independent reader. A language switch in
// another test must not reflow this reader between pointer-down and release.
#[cfg(test)]
thread_local! {
    static TEST_LANGUAGE: std::cell::Cell<Lang> = const { std::cell::Cell::new(Lang::Zh) };
}

#[cfg(test)]
pub fn set_lang(lang: Lang) {
    TEST_LANGUAGE.set(lang);
}

#[cfg(test)]
pub fn lang() -> Lang {
    TEST_LANGUAGE.get()
}

#[inline]
pub fn is_en() -> bool {
    lang() == Lang::En
}

/// Pick the string for the current interface language.
#[inline]
pub fn tr(zh: &'static str, en: &'static str) -> &'static str {
    if is_en() { en } else { zh }
}

/// `format!` in the current interface language.
#[macro_export]
macro_rules! trf {
    ($zh:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::is_en() {
            format!($en $(, $arg)*)
        } else {
            format!($zh $(, $arg)*)
        }
    };
}

/// Core errors carry both languages as `English / 中文`. Show one of them.
pub fn one_language(message: &str) -> &str {
    match message.split_once(" / ") {
        Some((en, zh)) if zh.chars().any(|c| c >= '\u{4e00}') => {
            if is_en() {
                en
            } else {
                zh
            }
        }
        _ => message,
    }
}

/// Characters that no font could draw, after a book was opened.
pub fn missing_glyphs(count: usize) -> String {
    missing_glyphs_for_lang(count, lang())
}

fn missing_glyphs_for_lang(count: usize, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("{count} 个字没有可用的字体，页面上会留空"),
        Lang::En => format!("No font for {count} characters; they are blank on the page"),
    }
}

/// Localized import error message with recovery guidance for the current interface language.
pub fn import_error(kind: ImportErrorKind) -> &'static str {
    import_error_for_lang(kind, lang())
}

/// Localized import error message with recovery guidance for a specific interface language.
pub fn import_error_for_lang(kind: ImportErrorKind, lang: Lang) -> &'static str {
    match (kind, lang) {
        (ImportErrorKind::UnsupportedFormat, Lang::Zh) => {
            "暂不支持此文件格式，请改用 PDF、EPUB、DOCX、Markdown、HTML、图片或常见文本文件。"
        }
        (ImportErrorKind::UnsupportedFormat, Lang::En) => {
            "This file format is not supported. Try a PDF, EPUB, DOCX, Markdown, HTML, image, or plain text file."
        }
        (ImportErrorKind::EmptyFile, Lang::Zh) => {
            "文件内容为空，请确认文件已正确保存后再重新打开。"
        }
        (ImportErrorKind::EmptyFile, Lang::En) => {
            "This file is empty. Check that it was saved with content and try again."
        }
        (ImportErrorKind::BinaryTextFile, Lang::Zh) => {
            "该文本文件包含无法阅读的二进制数据，请确认文件扩展名是否正确。"
        }
        (ImportErrorKind::BinaryTextFile, Lang::En) => {
            "This text file contains unreadable binary data. Check that the file extension matches its actual format."
        }
        (ImportErrorKind::InvalidArchive, Lang::Zh) => {
            "压缩包已损坏或格式无效，请重新下载或重新导出该文件。"
        }
        (ImportErrorKind::InvalidArchive, Lang::En) => {
            "This archive is corrupted or invalid. Re-download or re-export the file and try again."
        }
        (ImportErrorKind::ArchiveEntryLimit, Lang::Zh) => {
            "压缩包内包含的文件过多，超出安全限制，请拆分后再打开。"
        }
        (ImportErrorKind::ArchiveEntryLimit, Lang::En) => {
            "This archive contains too many files to open safely. Split it into smaller archives and try again."
        }
        (ImportErrorKind::ArchiveSizeLimit, Lang::Zh) => {
            "压缩包解压后的体积超过 1 GB 安全限制，请压缩图片或拆分文件后再试。"
        }
        (ImportErrorKind::ArchiveSizeLimit, Lang::En) => {
            "This archive exceeds the 1 GB unpacked size limit. Compress its images or split it into smaller files."
        }
        (ImportErrorKind::MissingArchiveStructure, Lang::Zh) => {
            "文档内部结构不完整，请用原应用重新导出为标准 EPUB 或 DOCX 文件。"
        }
        (ImportErrorKind::MissingArchiveStructure, Lang::En) => {
            "This document is missing required internal structure. Re-export it as a standard EPUB or DOCX file."
        }
        (ImportErrorKind::MalformedXml, Lang::Zh) => {
            "文档内部的 XML 内容格式损坏，请使用原应用修复或重新导出后再试。"
        }
        (ImportErrorKind::MalformedXml, Lang::En) => {
            "This document contains malformed XML. Repair or re-export it from the original app and try again."
        }
        (ImportErrorKind::EmptyBook, Lang::Zh) => {
            "电子书中没有可阅读的章节内容，请检查原文件是否完整。"
        }
        (ImportErrorKind::EmptyBook, Lang::En) => {
            "This book has no readable chapters. Check that the source file is complete."
        }
        (ImportErrorKind::EmptyComic, Lang::Zh) => {
            "漫画压缩包中没有可显示的图片，请确认包内包含 PNG、JPEG 或 WebP 等图片文件。"
        }
        (ImportErrorKind::EmptyComic, Lang::En) => {
            "This comic archive contains no readable images. Make sure it includes PNG, JPEG, or WebP files."
        }
        (ImportErrorKind::InvalidImage, Lang::Zh) => {
            "图片数据已损坏或无法解码，请确认图片完整或转换为 PNG、JPEG 格式后重试。"
        }
        (ImportErrorKind::InvalidImage, Lang::En) => {
            "This image is corrupted or cannot be decoded. Check the file or convert it to PNG or JPEG and try again."
        }
        (ImportErrorKind::OversizedImage, Lang::Zh) => {
            "图片尺寸或像素数过大，超出安全限制，请缩小分辨率后再打开。"
        }
        (ImportErrorKind::OversizedImage, Lang::En) => {
            "This image exceeds the maximum supported dimensions. Resize it to a smaller resolution and try again."
        }
        (ImportErrorKind::PdfGenerationFailed, Lang::Zh) => {
            "排版生成可读文档时失败，请检查文件是否包含异常内容，或转换为 PDF 后打开。"
        }
        (ImportErrorKind::PdfGenerationFailed, Lang::En) => {
            "Failed to lay out this file for reading. Check for unusual content or convert it to PDF first."
        }
    }
}

/// Structured classification for desktop PDF toolbox errors.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolkitErrorKind {
    InvalidPageRange,
    EmptyInput,
    FileNotFound,
    PermissionDenied,
    EncryptedPdf,
    UnreadablePdf,
    OutputWriteFailed,
    Import(ImportErrorKind),
    ProtectedBook,
    PathDenied,
    ImageEncodeFailed,
    Unexpected,
}

#[allow(dead_code)]
impl ToolkitErrorKind {
    /// Representative non-import error kinds for exhaustive localization tests.
    pub const CORE_VARIANTS: [Self; 11] = [
        Self::InvalidPageRange,
        Self::EmptyInput,
        Self::FileNotFound,
        Self::PermissionDenied,
        Self::EncryptedPdf,
        Self::UnreadablePdf,
        Self::OutputWriteFailed,
        Self::ProtectedBook,
        Self::PathDenied,
        Self::ImageEncodeFailed,
        Self::Unexpected,
    ];
}

/// Localized PDF toolbox error message with recovery guidance for the current interface language.
#[allow(dead_code)]
pub fn toolkit_error(kind: ToolkitErrorKind) -> &'static str {
    toolkit_error_for_lang(kind, lang())
}

/// Localized PDF toolbox error message with recovery guidance for a specific interface language.
#[allow(dead_code)]
pub fn toolkit_error_for_lang(kind: ToolkitErrorKind, lang: Lang) -> &'static str {
    match (kind, lang) {
        (ToolkitErrorKind::InvalidPageRange, Lang::Zh) => {
            "页码范围无效或超出文档总页数，请检查后使用如 1-3, 5 的格式重试。"
        }
        (ToolkitErrorKind::InvalidPageRange, Lang::En) => {
            "Invalid or out-of-range page selection. Check the page count and use a format like 1-3, 5."
        }
        (ToolkitErrorKind::EmptyInput, Lang::Zh) => {
            "未选择有效的输入文件，或文档不包含可处理的页面，请重新添加文件。"
        }
        (ToolkitErrorKind::EmptyInput, Lang::En) => {
            "No valid input files or pages to process. Add at least one non-empty PDF and try again."
        }
        (ToolkitErrorKind::FileNotFound, Lang::Zh) => {
            "找不到指定的源文件，文件可能已被移动或删除，请重新选择文件。"
        }
        (ToolkitErrorKind::FileNotFound, Lang::En) => {
            "The source file could not be found. It may have been moved or deleted—choose the file again."
        }
        (ToolkitErrorKind::PermissionDenied, Lang::Zh) => {
            "没有读写该文件或输出目录的权限，请检查系统权限或改选其他目录保存。"
        }
        (ToolkitErrorKind::PermissionDenied, Lang::En) => {
            "Permission denied when reading the input or writing to the output folder. Choose another folder or check permissions."
        }
        (ToolkitErrorKind::EncryptedPdf, Lang::Zh) => {
            "该 PDF 已加密，工具箱暂无法直接处理受密码保护的文档，请先解除密码后再试。"
        }
        (ToolkitErrorKind::EncryptedPdf, Lang::En) => {
            "This PDF is password-protected and cannot be processed directly. Remove the password and try again."
        }
        (ToolkitErrorKind::UnreadablePdf, Lang::Zh) => {
            "无法解析该 PDF 文件，文件可能已损坏或格式不受支持，请检查原文件后重试。"
        }
        (ToolkitErrorKind::UnreadablePdf, Lang::En) => {
            "Could not read this PDF. The file may be corrupted or unsupported—check the source file and try again."
        }
        (ToolkitErrorKind::OutputWriteFailed, Lang::Zh) => {
            "无法写入输出文件或创建目标目录，请检查磁盘空间或更换保存位置。"
        }
        (ToolkitErrorKind::OutputWriteFailed, Lang::En) => {
            "Could not create the output folder or write the file. Check available disk space or pick a different folder."
        }
        (ToolkitErrorKind::Import(import_kind), lang) => import_error_for_lang(import_kind, lang),
        (ToolkitErrorKind::ProtectedBook, Lang::Zh) => {
            "这本书受 DRM 保护，无法在 PDF 工具箱中处理。"
        }
        (ToolkitErrorKind::ProtectedBook, Lang::En) => {
            "This book is protected by DRM and cannot be processed in the PDF toolbox."
        }
        (ToolkitErrorKind::PathDenied, Lang::Zh) => {
            "目标路径不在允许访问的目录范围内，请改选其他本地文件夹。"
        }
        (ToolkitErrorKind::PathDenied, Lang::En) => {
            "The selected path is not allowed. Choose a different local folder and try again."
        }
        (ToolkitErrorKind::ImageEncodeFailed, Lang::Zh) => {
            "渲染或编码页面图片时失败，请尝试降低导出分辨率或更换图片格式。"
        }
        (ToolkitErrorKind::ImageEncodeFailed, Lang::En) => {
            "Failed to render or encode page images. Try a lower DPI or a different image format."
        }
        (ToolkitErrorKind::Unexpected, Lang::Zh) => {
            "工具箱处理时发生意外错误，请确认源文件与输出目录正常后重试。"
        }
        (ToolkitErrorKind::Unexpected, Lang::En) => {
            "An unexpected toolbox error occurred. Check the source file and output folder, then try again."
        }
    }
}

/// Web notice when browser sandboxing prevented sibling local images from loading.
/// Used by `yejian-web`, which shares this module via `#[path]`.
#[allow(dead_code)]
pub fn skipped_local_images_web(count: usize) -> String {
    skipped_local_images_web_for_lang(count, lang())
}

#[allow(dead_code)]
pub fn skipped_local_images_web_for_lang(count: usize, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!(
            "已跳过 {count} 张本地图片：浏览器沙箱无法读取同目录文件，请改用内嵌图片或桌面版查看。"
        ),
        Lang::En => {
            if count == 1 {
                "Skipped 1 local image: browser sandboxing blocks sibling files. Use embedded images or the desktop app to view it.".to_string()
            } else {
                format!(
                    "Skipped {count} local images: browser sandboxing blocks sibling files. Use embedded images or the desktop app to view them."
                )
            }
        }
    }
}

/// Combines Web post-open warnings (`missing_glyphs` and `skipped_local_images`) cleanly.
/// Used by `yejian-web`, which shares this module via `#[path]`.
#[allow(dead_code)]
pub fn open_warnings_web(missing_glyphs: usize, skipped_local_images: usize) -> Option<String> {
    open_warnings_web_for_lang(missing_glyphs, skipped_local_images, lang())
}

#[allow(dead_code)]
pub fn open_warnings_web_for_lang(
    missing_glyphs: usize,
    skipped_local_images: usize,
    lang: Lang,
) -> Option<String> {
    match (missing_glyphs > 0, skipped_local_images > 0) {
        (false, false) => None,
        (true, false) => Some(missing_glyphs_for_lang(missing_glyphs, lang)),
        (false, true) => Some(skipped_local_images_web_for_lang(skipped_local_images, lang)),
        (true, true) => {
            let skipped = skipped_local_images_web_for_lang(skipped_local_images, lang);
            let missing = missing_glyphs_for_lang(missing_glyphs, lang);
            Some(match lang {
                Lang::Zh => format!("{skipped} {missing}"),
                Lang::En => format!("{skipped} {missing}."),
            })
        }
    }
}

/// Localized name of a background preset, by id.
pub fn background_name(id: &str, zh: &str) -> String {
    if is_en()
        && let Some(p) = BACKGROUNDS.iter().find(|b| b.id == id)
    {
        return p.name_en.to_string();
    }
    zh.to_string()
}

/// Localized name of a paper-ink preset, by id.
pub fn paper_ink_name(id: &str, zh: &str) -> String {
    if is_en() {
        if let Some(p) = PAPER_INKS.iter().find(|p| p.id == id) {
            return p.name_en.to_string();
        }
        if id == "custom" {
            return "Custom".to_string();
        }
    }
    zh.to_string()
}

/// Format a primary-modifier shortcut (`⌘K` on macOS, `Ctrl+K` on Windows/Linux).
pub fn shortcut(key: &str) -> String {
    format_shortcut(cfg!(target_os = "macos"), false, key)
}

/// Format a Shift + primary-modifier shortcut (`⇧⌘Z` on macOS, `Ctrl+Shift+Z` on Windows/Linux).
pub fn shift_shortcut(key: &str) -> String {
    format_shortcut(cfg!(target_os = "macos"), true, key)
}

fn format_shortcut(is_macos: bool, shift: bool, key: &str) -> String {
    match (is_macos, shift) {
        (true, false) => format!("⌘{key}"),
        (true, true) => format!("⇧⌘{key}"),
        (false, false) => format!("Ctrl+{key}"),
        (false, true) => format!("Ctrl+Shift+{key}"),
    }
}

/// Localized label of a highlight color.
pub fn highlight_label(color: yejian_core::HighlightColor) -> &'static str {
    if is_en() {
        color.label_en()
    } else {
        color.label_zh()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_reader_tests_can_render_different_languages_concurrently() {
        let ready = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let ready = &ready;
            for language in [Lang::Zh, Lang::En] {
                scope.spawn(move || {
                    set_lang(language);
                    ready.wait();
                    assert_eq!(lang(), language);
                });
            }
        });
    }

    #[test]
    fn parse_and_switch() {
        assert_eq!(Lang::parse("EN"), Some(Lang::En));
        assert_eq!(Lang::parse("zh-Hans"), Some(Lang::Zh));
        assert_eq!(Lang::parse("fr"), None);
        set_lang(Lang::En);
        assert_eq!(tr("页", "Page"), "Page");
        assert_eq!(trf!("第 {} 页", "Page {}", 3), "Page 3");
        set_lang(Lang::Zh);
        assert_eq!(tr("页", "Page"), "页");
        assert_eq!(background_name("sea_salt", "海盐"), "海盐");
        assert_eq!(one_language("Wrong / 错误"), "错误");
        assert_eq!(one_language("/a / b"), "/a / b");
    }

    #[test]
    fn shortcut_formatting_for_macos_and_non_macos() {
        assert_eq!(format_shortcut(true, false, "O"), "⌘O");
        assert_eq!(format_shortcut(true, false, "F"), "⌘F");
        assert_eq!(format_shortcut(true, false, "K"), "⌘K");
        assert_eq!(format_shortcut(true, true, "Z"), "⇧⌘Z");

        assert_eq!(format_shortcut(false, false, "O"), "Ctrl+O");
        assert_eq!(format_shortcut(false, false, "F"), "Ctrl+F");
        assert_eq!(format_shortcut(false, false, "K"), "Ctrl+K");
        assert_eq!(format_shortcut(false, true, "Z"), "Ctrl+Shift+Z");

        if cfg!(target_os = "macos") {
            assert_eq!(shortcut("D"), "⌘D");
            assert_eq!(shift_shortcut("Z"), "⇧⌘Z");
        } else {
            assert_eq!(shortcut("D"), "Ctrl+D");
            assert_eq!(shift_shortcut("Z"), "Ctrl+Shift+Z");
        }
    }

    #[test]
    fn import_errors_are_distinct_and_localized_for_every_variant() {
        use std::collections::HashSet;

        let mut zh_messages = HashSet::new();
        let mut en_messages = HashSet::new();

        for kind in ImportErrorKind::ALL {
            let zh = import_error_for_lang(kind, Lang::Zh);
            let en = import_error_for_lang(kind, Lang::En);

            assert!(!zh.trim().is_empty(), "empty Zh copy for {kind:?}");
            assert!(!en.trim().is_empty(), "empty En copy for {kind:?}");
            assert_ne!(zh, en, "Zh and En copy must differ for {kind:?}");
            assert!(
                zh.chars().any(|c| c >= '\u{4e00}'),
                "Zh copy should contain CJK characters for {kind:?}: {zh}"
            );
            assert!(
                !zh.contains(" / ") && !en.contains(" / "),
                "localized copy should not use bilingual slash format: {zh} | {en}"
            );
            for forbidden in [
                "META-INF",
                "word/document.xml",
                "ZipError",
                "roxmltree",
                "krilla",
            ] {
                assert!(
                    !zh.contains(forbidden) && !en.contains(forbidden),
                    "internal diagnostic token {forbidden:?} leaked into user copy for {kind:?}"
                );
            }

            assert!(
                zh_messages.insert(zh),
                "duplicate Zh import error message for {kind:?}: {zh}"
            );
            assert!(
                en_messages.insert(en),
                "duplicate En import error message for {kind:?}: {en}"
            );
        }

        assert_eq!(zh_messages.len(), ImportErrorKind::ALL.len());
        assert_eq!(en_messages.len(), ImportErrorKind::ALL.len());
    }

    #[test]
    fn web_open_warnings_handle_skipped_images_and_missing_glyphs() {
        assert_eq!(open_warnings_web_for_lang(0, 0, Lang::Zh), None);
        assert_eq!(open_warnings_web_for_lang(0, 0, Lang::En), None);

        let zh_skipped = open_warnings_web_for_lang(0, 2, Lang::Zh).unwrap();
        assert!(zh_skipped.contains("2"));
        assert!(zh_skipped.contains("本地图片"));
        assert!(zh_skipped.contains("桌面版"));

        let en_single = open_warnings_web_for_lang(0, 1, Lang::En).unwrap();
        assert!(en_single.contains("1 local image"));
        assert!(en_single.contains("desktop app"));

        let en_plural = open_warnings_web_for_lang(0, 2, Lang::En).unwrap();
        assert!(en_plural.contains("2 local images"));
        assert!(en_plural.contains("browser sandboxing"));

        let combined_en = open_warnings_web_for_lang(5, 2, Lang::En).unwrap();
        assert!(combined_en.contains("2 local images"));
        assert!(combined_en.contains("5 characters"));

        let combined_zh = open_warnings_web_for_lang(5, 2, Lang::Zh).unwrap();
        assert!(combined_zh.contains("2 张本地图片"));
        assert!(combined_zh.contains("5 个字"));
    }

    #[test]
    fn toolkit_errors_are_distinct_and_localized_for_every_variant() {
        use std::collections::HashSet;

        let mut zh_messages = HashSet::new();
        let mut en_messages = HashSet::new();

        for kind in ToolkitErrorKind::CORE_VARIANTS {
            let zh = toolkit_error_for_lang(kind, Lang::Zh);
            let en = toolkit_error_for_lang(kind, Lang::En);

            assert!(!zh.trim().is_empty(), "empty Zh copy for {kind:?}");
            assert!(!en.trim().is_empty(), "empty En copy for {kind:?}");
            assert_ne!(zh, en, "Zh and En copy must differ for {kind:?}");
            assert!(
                zh.chars().any(|c| c >= '\u{4e00}'),
                "Zh copy should contain CJK characters for {kind:?}: {zh}"
            );
            assert!(
                !zh.contains("PDF toolkit error:") && !en.contains("PDF toolkit error:"),
                "raw prefix leaked for {kind:?}"
            );
            assert!(
                !zh.contains(" / ") && !en.contains(" / "),
                "localized copy should not use bilingual slash format: {zh} | {en}"
            );
            assert!(zh_messages.insert(zh), "duplicate Zh toolkit error for {kind:?}");
            assert!(en_messages.insert(en), "duplicate En toolkit error for {kind:?}");
        }

        // Import errors delegate cleanly to import_error_for_lang
        for import_kind in ImportErrorKind::ALL {
            assert_eq!(
                toolkit_error_for_lang(ToolkitErrorKind::Import(import_kind), Lang::Zh),
                import_error_for_lang(import_kind, Lang::Zh)
            );
            assert_eq!(
                toolkit_error_for_lang(ToolkitErrorKind::Import(import_kind), Lang::En),
                import_error_for_lang(import_kind, Lang::En)
            );
        }
    }
}
