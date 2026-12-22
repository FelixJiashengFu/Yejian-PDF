//! Interface language (简体中文 / English).
//!
//! The language is a process-wide setting read on every frame, so a switch in the appearance
//! panel takes effect on the next repaint without threading a parameter through every panel.
//! Strings stay next to the code that shows them: `tr("中文", "English")` for plain text and
//! `trf!("第 {} 页", "Page {}", n)` for formatted text.

use std::sync::atomic::{AtomicU8, Ordering};

use yejian_core::{BACKGROUNDS, PAPER_INKS};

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

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set_lang(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == Lang::En as u8 {
        Lang::En
    } else {
        Lang::Zh
    }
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
    trf!(
        "{} 个字没有可用的字体，页面上会留空",
        "No font for {} characters; they are blank on the page",
        count
    )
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
}
