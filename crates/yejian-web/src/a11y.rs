//! Synchronized semantic DOM overlay and action bridge for assistive technologies.
//!
//! Screen readers on iPadOS Safari (VoiceOver), macOS (VoiceOver), and Windows (NVDA) read the
//! HTML DOM rather than WebGL canvas internals. This module mirrors active reader controls and
//! lazily extracted PDF page text into stable semantic landmarks (`<header>`, `<main>`, `<aside>`,
//! and a polite live status region) and routes DOM interactions back to `WebReaderApp` via an
//! action queue patterned on [`crate::platform::Inbox`].

use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::i18n::Lang;
use yejian_core::pet::{Action, Decor, Kind, Outfit};

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq)]
pub enum PetControl {
    Toggle,
    Adopt(Kind),
    Care(Action),
    Wear(Outfit),
    Decorate(Decor),
    Collect(usize),
    Buddy(bool),
    ReduceMotion(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GardenSnapshot {
    pub pet: Option<PetSnapshot>,
    pub buddy: bool,
    pub reduced: bool,
}

/// Each entry is the item, its label and whether it is available (or on display).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PetSnapshot {
    pub stats: String,
    pub asleep: bool,
    pub outfit: Outfit,
    pub outfits: [(Outfit, String, bool); 8],
    pub decor: [(Decor, String, bool); 8],
    pub wishes: [(String, bool); 3],
}

/// Drawer tab mirrored between `WebReaderApp` and the semantic DOM overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A11yDrawerTab {
    Backdrop,
    Ink,
    Interface,
}

/// Navigator drawer tab mirrored between `WebReaderApp` and the semantic DOM overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A11yNavTab {
    Outline,
    Bookmarks,
}

/// User actions triggered from semantic DOM controls and dispatched to `WebReaderApp`.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub enum A11yAction {
    Pet(PetControl),
    ToggleBrandCollapsed,
    OpenPdf,
    OpenSample,
    ToggleFlight,
    OpenFlightBoarding,
    ToggleNavDrawer,
    CloseNavDrawer,
    SelectNavTab(A11yNavTab),
    ToggleSearch,
    ToggleBookmark,
    RotateCw,
    ToggleDrawer,
    CloseDrawer,
    SelectDrawerTab(A11yDrawerTab),
    SelectBackground(String),
    SelectInk(String),
    SelectLang(Lang),
    SetUiScalePercent(u32),
    SetScriptSubtitle(bool),
    SetPencilWrites(bool),
    PrevPage,
    NextPage,
    ToggleInk,
    ZoomOut,
    ZoomIn,
    ZoomFit,
    SetZoomPercent(u32),
}

/// Thread-safe action queue patterned on [`crate::platform::Inbox`].
#[derive(Clone, Default)]
pub struct A11yInbox {
    queue: Arc<Mutex<Vec<A11yAction>>>,
    repaint_ctx: Arc<Mutex<Option<egui::Context>>>,
}

impl A11yInbox {
    pub fn set_repaint_ctx(&self, ctx: egui::Context) {
        if let Ok(mut guard) = self.repaint_ctx.lock() {
            *guard = Some(ctx);
        }
    }

    pub fn push(&self, action: A11yAction) {
        if let Ok(mut q) = self.queue.lock() {
            q.push(action);
        }
        if let Ok(guard) = self.repaint_ctx.lock()
            && let Some(ctx) = guard.as_ref()
        {
            ctx.request_repaint();
        }
    }

    pub fn drain(&self) -> Vec<A11yAction> {
        self.queue
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}

/// One visible PDF page's extracted text for the `<main>` document landmark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageTextSection {
    pub page: u32,
    pub text: String,
}

/// Immutable snapshot of reader state mirrored into the semantic DOM overlay.
///
/// The reconciler compares consecutive snapshots and updates only the DOM nodes whose fields
/// actually changed, preserving DOM node identity so screen readers keep virtual cursor focus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A11ySnapshot {
    pub garden: Option<GardenSnapshot>,
    pub lang: Lang,
    pub brand_collapsed: bool,
    pub has_doc: bool,
    pub doc_name: String,
    pub page_count: u32,
    pub current_page: u32,
    pub zoom_percent: u32,
    pub ink_active: bool,
    pub nav_drawer_open: bool,
    pub nav_tab: A11yNavTab,
    pub search_open: bool,
    pub current_page_bookmarked: bool,
    pub rotation_degrees: u16,
    pub drawer_open: bool,
    pub drawer_tab: A11yDrawerTab,
    pub background_id: String,
    pub ink_id: String,
    pub ui_scale_percent: u32,
    pub script_subtitle: bool,
    pub pencil_writes: bool,
    pub flight_open: bool,
    pub flight_flying: bool,
    pub loading: bool,
    pub status_announcement: String,
    pub visible_pages: Vec<PageTextSection>,
}

/// Normalize extracted PDF page text for screen reader output, collapsing redundant whitespace
/// while keeping paragraph breaks intact.
pub fn normalize_page_text(raw: &str) -> String {
    let mut paragraphs = Vec::new();
    let mut current = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !current.is_empty() {
                paragraphs.push(current.join(" "));
                current.clear();
            }
        } else {
            current.push(trimmed);
        }
    }
    if !current.is_empty() {
        paragraphs.push(current.join(" "));
    }
    paragraphs.join("\n\n")
}

/// Localized fallback description when a PDF page yields no extractable text (e.g. scanned page).
pub fn empty_page_fallback(page: u32, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("第 {page} 页（未提取到可选文字，可能是扫描图片页面）"),
        Lang::En => format!("Page {page} (no extractable text; this page may be a scanned image)"),
    }
}

/// Localized accessible label for a PDF page `<section>` landmark.
pub fn page_section_label(page: u32, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("第 {page} 页"),
        Lang::En => format!("Page {page}"),
    }
}

/// Resolve the text rendered inside a page `<section>`, substituting the fallback if empty.
pub fn resolved_page_text(section: &PageTextSection, lang: Lang) -> String {
    if section.text.trim().is_empty() {
        empty_page_fallback(section.page, lang)
    } else {
        section.text.clone()
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub struct A11yBridge {
    inbox: A11yInbox,
    last: Option<A11ySnapshot>,
    sync_count: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl A11yBridge {
    pub fn noop() -> Self {
        Self {
            inbox: A11yInbox::default(),
            last: None,
            sync_count: 0,
        }
    }

    pub fn bind_context(&self, ctx: egui::Context) {
        self.inbox.set_repaint_ctx(ctx);
    }

    pub fn drain_actions(&self) -> Vec<A11yAction> {
        self.inbox.drain()
    }

    pub fn sync(&mut self, snapshot: &A11ySnapshot) {
        if self.last.as_ref() == Some(snapshot) {
            return;
        }
        self.last = Some(snapshot.clone());
        self.sync_count += 1;
    }

    #[cfg(test)]
    pub fn sync_count(&self) -> usize {
        self.sync_count
    }

    #[cfg(test)]
    pub fn last_snapshot(&self) -> Option<&A11ySnapshot> {
        self.last.as_ref()
    }
}

#[cfg(target_arch = "wasm32")]
pub struct A11yBridge {
    document: web_sys::Document,
    inbox: A11yInbox,
    last: Option<A11ySnapshot>,
    initialized: bool,
}

#[cfg(target_arch = "wasm32")]
impl A11yBridge {
    pub fn new(document: web_sys::Document) -> Self {
        Self {
            document,
            inbox: A11yInbox::default(),
            last: None,
            initialized: false,
        }
    }

    pub fn bind_context(&self, ctx: egui::Context) {
        self.inbox.set_repaint_ctx(ctx);
    }

    pub fn drain_actions(&self) -> Vec<A11yAction> {
        self.inbox.drain()
    }

    pub fn sync(&mut self, snapshot: &A11ySnapshot) {
        if !self.initialized {
            self.init_dom();
            self.initialized = true;
        }
        if self.last.as_ref() == Some(snapshot) {
            return;
        }
        let prev = self.last.as_ref();

        if prev.is_none_or(|p| p.lang != snapshot.lang || p.garden != snapshot.garden) {
            self.sync_garden(snapshot);
        }
        if prev.is_none_or(|p| p.lang != snapshot.lang) {
            self.sync_lang(snapshot.lang);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.brand_collapsed != snapshot.brand_collapsed
                || p.has_doc != snapshot.has_doc
                || p.doc_name != snapshot.doc_name
                || p.page_count != snapshot.page_count
                || p.nav_drawer_open != snapshot.nav_drawer_open
                || p.search_open != snapshot.search_open
                || p.current_page_bookmarked != snapshot.current_page_bookmarked
                || p.flight_open != snapshot.flight_open
                || p.flight_flying != snapshot.flight_flying
                || p.drawer_open != snapshot.drawer_open
        }) {
            self.sync_header(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.has_doc != snapshot.has_doc
                || p.nav_drawer_open != snapshot.nav_drawer_open
                || p.nav_tab != snapshot.nav_tab
                || p.current_page_bookmarked != snapshot.current_page_bookmarked
        }) {
            self.sync_nav_drawer(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.has_doc != snapshot.has_doc
                || p.doc_name != snapshot.doc_name
                || p.page_count != snapshot.page_count
                || p.current_page != snapshot.current_page
                || p.zoom_percent != snapshot.zoom_percent
                || p.ink_active != snapshot.ink_active
                || p.rotation_degrees != snapshot.rotation_degrees
                || p.loading != snapshot.loading
        }) {
            self.sync_main_controls(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.has_doc != snapshot.has_doc
                || p.visible_pages != snapshot.visible_pages
        }) {
            self.sync_pages(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.drawer_open != snapshot.drawer_open
                || p.drawer_tab != snapshot.drawer_tab
                || p.background_id != snapshot.background_id
                || p.ink_id != snapshot.ink_id
                || p.ui_scale_percent != snapshot.ui_scale_percent
                || p.script_subtitle != snapshot.script_subtitle
                || p.pencil_writes != snapshot.pencil_writes
        }) {
            self.sync_drawer(snapshot);
        }
        if prev.is_none_or(|p| p.status_announcement != snapshot.status_announcement) {
            self.sync_status(&snapshot.status_announcement);
        }

        self.last = Some(snapshot.clone());
    }

    fn init_dom(&self) {
        if let Some(header) = self.el("yejian_a11y_header") {
            let _ = self.ensure_button(&header, "yejian_a11y_brand_toggle", A11yAction::ToggleBrandCollapsed);
            let _ = self.ensure_el(&header, "span", "yejian_a11y_doc_meta", Some("a11y-sr"));
            if let Some(btn) = self.ensure_button(&header, "yejian_a11y_nav_btn", A11yAction::ToggleNavDrawer) {
                let _ = btn.set_attribute("aria-controls", "yejian_a11y_nav");
            }
            let _ = self.ensure_button(&header, "yejian_a11y_search_btn", A11yAction::ToggleSearch);
            let _ = self.ensure_button(&header, "yejian_a11y_bookmark_btn", A11yAction::ToggleBookmark);
            let _ = self.ensure_button(&header, "yejian_a11y_open_btn", A11yAction::OpenPdf);
            let _ = self.ensure_button(&header, "yejian_a11y_flight_btn", A11yAction::ToggleFlight);
            if let Some(btn) = self.ensure_button(&header, "yejian_a11y_drawer_btn", A11yAction::ToggleDrawer) {
                let _ = btn.set_attribute("aria-controls", "yejian_a11y_drawer");
            }
        }

        if let Some(nav) = self.el("yejian_a11y_nav") {
            let _ = self.ensure_el(&nav, "h2", "yejian_a11y_nav_h2", Some("a11y-sr"));
            let _ = self.ensure_button(&nav, "yejian_a11y_nav_close", A11yAction::CloseNavDrawer);
            if let Some(tabs) = self.ensure_el(&nav, "div", "yejian_a11y_nav_tabs", None) {
                let _ = tabs.set_attribute("role", "tablist");
                for (id, tab) in [
                    ("yejian_a11y_nav_tab_outline", A11yNavTab::Outline),
                    ("yejian_a11y_nav_tab_bookmarks", A11yNavTab::Bookmarks),
                ] {
                    if let Some(btn) = self.ensure_button(&tabs, id, A11yAction::SelectNavTab(tab)) {
                        let _ = btn.set_attribute("role", "tab");
                    }
                }
            }
        }

        if let Some(main) = self.el("yejian_a11y_main") {
            if let Some(welcome) = self.ensure_el(&main, "section", "yejian_a11y_welcome", None) {
                let _ = self.ensure_el(&welcome, "h1", "yejian_a11y_welcome_h1", Some("a11y-sr"));
                let _ = self.ensure_el(&welcome, "p", "yejian_a11y_welcome_note", Some("a11y-sr"));
                let _ = self.ensure_button(&welcome, "yejian_a11y_welcome_open", A11yAction::OpenPdf);
                let _ = self.ensure_button(&welcome, "yejian_a11y_welcome_sample", A11yAction::OpenSample);
                let _ = self.ensure_button(&welcome, "yejian_a11y_welcome_flight", A11yAction::OpenFlightBoarding);
            }
            if let Some(reader) = self.ensure_el(&main, "div", "yejian_a11y_reader", None) {
                let _ = self.ensure_el(&reader, "h1", "yejian_a11y_doc_h1", Some("a11y-sr"));
                if let Some(tb) = self.ensure_el(&reader, "div", "yejian_a11y_reader_controls", None) {
                    let _ = tb.set_attribute("role", "toolbar");
                    let _ = self.ensure_button(&tb, "yejian_a11y_prev_page", A11yAction::PrevPage);
                    let _ = self.ensure_el(&tb, "span", "yejian_a11y_page_info", Some("a11y-sr"));
                    let _ = self.ensure_button(&tb, "yejian_a11y_next_page", A11yAction::NextPage);
                    let _ = self.ensure_button(&tb, "yejian_a11y_ink_toggle", A11yAction::ToggleInk);
                    let _ = self.ensure_button(&tb, "yejian_a11y_rotate_cw", A11yAction::RotateCw);
                    let _ = self.ensure_button(&tb, "yejian_a11y_zoom_out", A11yAction::ZoomOut);
                    let _ = self.ensure_range(&tb, "yejian_a11y_zoom_slider", 50, 400, 10);
                    let _ = self.ensure_button(&tb, "yejian_a11y_zoom_in", A11yAction::ZoomIn);
                    let _ = self.ensure_button(&tb, "yejian_a11y_zoom_fit", A11yAction::ZoomFit);
                }
                let _ = self.ensure_el(&reader, "div", "yejian_a11y_pages", Some("a11y-sr"));
            }
        }

        if let Some(drawer) = self.el("yejian_a11y_drawer") {
            let _ = self.ensure_el(&drawer, "h2", "yejian_a11y_drawer_h2", Some("a11y-sr"));
            let _ = self.ensure_button(&drawer, "yejian_a11y_drawer_close", A11yAction::CloseDrawer);

            if let Some(tabs) = self.ensure_el(&drawer, "div", "yejian_a11y_drawer_tabs", None) {
                let _ = tabs.set_attribute("role", "tablist");
                for (id, tab) in [
                    ("yejian_a11y_tab_backdrop", A11yDrawerTab::Backdrop),
                    ("yejian_a11y_tab_ink", A11yDrawerTab::Ink),
                    ("yejian_a11y_tab_interface", A11yDrawerTab::Interface),
                ] {
                    if let Some(btn) = self.ensure_button(&tabs, id, A11yAction::SelectDrawerTab(tab)) {
                        let _ = btn.set_attribute("role", "tab");
                    }
                }
            }

            if let Some(bg_group) = self.ensure_el(&drawer, "div", "yejian_a11y_panel_backdrop", None) {
                let _ = bg_group.set_attribute("role", "radiogroup");
                for preset in yejian_core::BACKGROUNDS {
                    let id = format!("yejian_a11y_bg_{}", preset.id);
                    if let Some(btn) = self.ensure_button(
                        &bg_group,
                        &id,
                        A11yAction::SelectBackground(preset.id.to_string()),
                    ) {
                        let _ = btn.set_attribute("role", "radio");
                    }
                }
            }

            if let Some(ink_group) = self.ensure_el(&drawer, "div", "yejian_a11y_panel_ink", None) {
                let _ = ink_group.set_attribute("role", "radiogroup");
                for preset in yejian_core::PAPER_INKS {
                    let id = format!("yejian_a11y_ink_{}", preset.id);
                    if let Some(btn) = self.ensure_button(
                        &ink_group,
                        &id,
                        A11yAction::SelectInk(preset.id.to_string()),
                    ) {
                        let _ = btn.set_attribute("role", "radio");
                    }
                }
            }

            if let Some(iface) = self.ensure_el(&drawer, "div", "yejian_a11y_panel_interface", None) {
                if let Some(lang_group) = self.ensure_el(&iface, "div", "yejian_a11y_lang_group", None) {
                    let _ = lang_group.set_attribute("role", "radiogroup");
                    for (id, lang, label) in [
                        ("yejian_a11y_lang_zh", Lang::Zh, "简体中文"),
                        ("yejian_a11y_lang_en", Lang::En, "English"),
                    ] {
                        if let Some(btn) = self.ensure_button(&lang_group, id, A11yAction::SelectLang(lang)) {
                            let _ = btn.set_attribute("role", "radio");
                            btn.set_text_content(Some(label));
                        }
                    }
                }
                if let Some(scale_group) =
                    self.ensure_el(&iface, "div", "yejian_a11y_ui_scale_group", None)
                {
                    let _ = scale_group.set_attribute("role", "radiogroup");
                    for (id, pct, label) in [
                        ("yejian_a11y_ui_scale_100", 100, "100%"),
                        ("yejian_a11y_ui_scale_125", 125, "125%"),
                        ("yejian_a11y_ui_scale_150", 150, "150%"),
                        ("yejian_a11y_ui_scale_200", 200, "200%"),
                    ] {
                        if let Some(btn) = self.ensure_button(
                            &scale_group,
                            id,
                            A11yAction::SetUiScalePercent(pct),
                        ) {
                            let _ = btn.set_attribute("role", "radio");
                            btn.set_text_content(Some(label));
                        }
                    }
                }
                let _ = self.ensure_switch(
                    &iface,
                    "yejian_a11y_switch_subtitle",
                    A11yAction::SetScriptSubtitle,
                );
                let _ = self.ensure_switch(
                    &iface,
                    "yejian_a11y_switch_pencil",
                    A11yAction::SetPencilWrites,
                );
            }
        }
    }

    fn sync_lang(&self, lang: Lang) {
        let code = crate::platform::html_lang_tag(lang);
        if let Some(root) = self.document.document_element() {
            let _ = root.set_attribute("lang", code);
        }
        if let Some(h) = self.el("yejian_a11y_header") {
            let _ = h.set_attribute("aria-label", pick(lang, "页间 PDF 工具栏", "Yejian PDF toolbar"));
        }
        if let Some(n) = self.el("yejian_a11y_nav") {
            let _ = n.set_attribute("aria-label", pick(lang, "阅读导航", "Navigator"));
        }
        if let Some(m) = self.el("yejian_a11y_main") {
            let _ = m.set_attribute("aria-label", pick(lang, "阅读区域", "Reading area"));
        }
        if let Some(d) = self.el("yejian_a11y_drawer") {
            let _ = d.set_attribute("aria-label", pick(lang, "阅读外观", "Reading appearance"));
        }
    }

    fn sync_header(&self, s: &A11ySnapshot) {
        let l = s.lang;
        if let Some(btn) = self.el("yejian_a11y_brand_toggle") {
            let label = if s.brand_collapsed {
                pick(l, "展开品牌条", "Show the brand bar")
            } else {
                pick(l, "收起品牌条", "Fold the brand bar")
            };
            btn.set_text_content(Some(label));
            let _ = btn.set_attribute("aria-pressed", bool_str(!s.brand_collapsed));
        }
        if let Some(meta) = self.el("yejian_a11y_doc_meta") {
            if s.has_doc {
                let text = match l {
                    Lang::Zh => format!("{}，共 {} 页", s.doc_name, s.page_count),
                    Lang::En => format!("{}, {} pages", s.doc_name, s.page_count),
                };
                meta.set_text_content(Some(&text));
                set_hidden(&meta, false);
            } else {
                meta.set_text_content(Some(""));
                set_hidden(&meta, true);
            }
        }
        if let Some(btn) = self.el("yejian_a11y_nav_btn") {
            btn.set_text_content(Some(pick(l, "目录与书签导航", "Outline and bookmarks navigator")));
            let _ = btn.set_attribute("aria-expanded", bool_str(s.nav_drawer_open));
            set_hidden(&btn, !s.has_doc);
        }
        if let Some(btn) = self.el("yejian_a11y_search_btn") {
            btn.set_text_content(Some(pick(l, "全文搜索", "Search full text")));
            let _ = btn.set_attribute("aria-pressed", bool_str(s.search_open));
            set_hidden(&btn, !s.has_doc);
        }
        if let Some(btn) = self.el("yejian_a11y_bookmark_btn") {
            let label = if s.current_page_bookmarked {
                pick(l, "取消当前页书签", "Remove bookmark on this page")
            } else {
                pick(l, "收藏当前页书签", "Bookmark this page")
            };
            btn.set_text_content(Some(label));
            let _ = btn.set_attribute("aria-pressed", bool_str(s.current_page_bookmarked));
            set_hidden(&btn, !s.has_doc);
        }
        if let Some(btn) = self.el("yejian_a11y_open_btn") {
            btn.set_text_content(Some(pick(l, "打开文件", "Open file")));
        }
        if let Some(btn) = self.el("yejian_a11y_flight_btn") {
            let label = if s.flight_flying {
                pick(l, "专注飞行中：查看航图", "Focus Flight airborne: view map")
            } else {
                pick(
                    l,
                    "专注飞行：登机牌与护照",
                    "Focus Flight: boarding pass & passport",
                )
            };
            btn.set_text_content(Some(label));
            let _ = btn.set_attribute("aria-pressed", bool_str(s.flight_open || s.flight_flying));
        }
        if let Some(btn) = self.el("yejian_a11y_drawer_btn") {
            btn.set_text_content(Some(pick(l, "阅读外观", "Reading appearance")));
            let _ = btn.set_attribute("aria-expanded", bool_str(s.drawer_open));
        }
    }

    fn sync_nav_drawer(&self, s: &A11ySnapshot) {
        let l = s.lang;
        if let Some(nav) = self.el("yejian_a11y_nav") {
            set_hidden(&nav, !s.has_doc || !s.nav_drawer_open);
        }
        if let Some(h2) = self.el("yejian_a11y_nav_h2") {
            h2.set_text_content(Some(pick(l, "阅读导航", "Navigator")));
        }
        if let Some(btn) = self.el("yejian_a11y_nav_close") {
            btn.set_text_content(Some(pick(l, "关闭导航", "Close navigator")));
        }
        if let Some(tabs) = self.el("yejian_a11y_nav_tabs") {
            let _ = tabs.set_attribute("aria-label", pick(l, "导航分类", "Navigator sections"));
        }
        for (id, tab, zh, en) in [
            ("yejian_a11y_nav_tab_outline", A11yNavTab::Outline, "目录", "Outline"),
            ("yejian_a11y_nav_tab_bookmarks", A11yNavTab::Bookmarks, "书签", "Bookmarks"),
        ] {
            if let Some(btn) = self.el(id) {
                btn.set_text_content(Some(pick(l, zh, en)));
                let _ = btn.set_attribute("aria-selected", bool_str(s.nav_tab == tab));
            }
        }
    }

    fn sync_main_controls(&self, s: &A11ySnapshot) {
        let l = s.lang;
        if let Some(welcome) = self.el("yejian_a11y_welcome") {
            set_hidden(&welcome, s.has_doc);
        }
        if let Some(h1) = self.el("yejian_a11y_welcome_h1") {
            h1.set_text_content(Some(pick(
                l,
                "页间 PDF — 把时间还给文字",
                "Yejian PDF — Time for the written word",
            )));
        }
        if let Some(note) = self.el("yejian_a11y_welcome_note") {
            note.set_text_content(Some(pick(
                l,
                "支持 PDF、EPUB、Word、Markdown、图片与漫画。文件只在本机打开，不会上传。iPad 上可通过「分享 → 添加到主屏幕」离线阅读。",
                "Opens PDF, EPUB, Word, Markdown, pictures and comics. Files stay on this device. On iPad, use Share → Add to Home Screen for offline reading.",
            )));
        }
        if let Some(btn) = self.el("yejian_a11y_welcome_open") {
            btn.set_text_content(Some(pick(l, "打开文件", "Open file")));
        }
        if let Some(btn) = self.el("yejian_a11y_welcome_sample") {
            btn.set_text_content(Some(pick(l, "阅读示例", "Sample")));
        }
        if let Some(btn) = self.el("yejian_a11y_welcome_flight") {
            btn.set_text_content(Some(pick(l, "专注飞行", "Focus Flight")));
        }

        if let Some(reader) = self.el("yejian_a11y_reader") {
            set_hidden(&reader, !s.has_doc);
        }
        if let Some(h1) = self.el("yejian_a11y_doc_h1") {
            h1.set_text_content(Some(&s.doc_name));
        }
        if let Some(tb) = self.el("yejian_a11y_reader_controls") {
            let _ = tb.set_attribute("aria-label", pick(l, "阅读控制", "Reading controls"));
        }
        if let Some(btn) = self.el("yejian_a11y_prev_page") {
            btn.set_text_content(Some(pick(l, "上一页", "Previous page")));
            set_disabled(&btn, s.current_page <= 1);
        }
        if let Some(info) = self.el("yejian_a11y_page_info") {
            let text = match l {
                Lang::Zh => format!("第 {} / {} 页", s.current_page, s.page_count),
                Lang::En => format!("Page {} of {}", s.current_page, s.page_count),
            };
            info.set_text_content(Some(&text));
        }
        if let Some(btn) = self.el("yejian_a11y_next_page") {
            btn.set_text_content(Some(pick(l, "下一页", "Next page")));
            set_disabled(&btn, s.current_page >= s.page_count);
        }
        if let Some(btn) = self.el("yejian_a11y_ink_toggle") {
            btn.set_text_content(Some(pick(
                l,
                "手写：手指、鼠标或 Apple Pencil 书写",
                "Handwriting: write with a finger, mouse or Apple Pencil",
            )));
            let _ = btn.set_attribute("aria-pressed", bool_str(s.ink_active));
        }
        if let Some(btn) = self.el("yejian_a11y_rotate_cw") {
            let label = match l {
                Lang::Zh => format!("顺时针旋转 90°（当前 {}°）", s.rotation_degrees),
                Lang::En => format!("Rotate 90° clockwise (now {}°)", s.rotation_degrees),
            };
            btn.set_text_content(Some(&label));
            let _ = btn.set_attribute("aria-pressed", bool_str(s.rotation_degrees != 0));
        }
        if let Some(btn) = self.el("yejian_a11y_zoom_out") {
            btn.set_text_content(Some(pick(l, "缩小", "Zoom out")));
        }
        if let Some(el) = self.el("yejian_a11y_zoom_slider") {
            let _ = el.set_attribute("aria-label", pick(l, "缩放比例", "Zoom level"));
            let pct = format!("{}%", s.zoom_percent);
            let _ = el.set_attribute("aria-valuetext", &pct);
            if let Ok(input) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(el) {
                let v = s.zoom_percent.to_string();
                if input.value() != v {
                    input.set_value(&v);
                }
            }
        }
        if let Some(btn) = self.el("yejian_a11y_zoom_in") {
            btn.set_text_content(Some(pick(l, "放大", "Zoom in")));
        }
        if let Some(btn) = self.el("yejian_a11y_zoom_fit") {
            btn.set_text_content(Some(pick(l, "适合宽度", "Fit width")));
        }
    }

    fn sync_pages(&self, s: &A11ySnapshot) {
        let Some(container) = self.el("yejian_a11y_pages") else {
            return;
        };
        if !s.has_doc {
            while let Some(child) = container.first_child() {
                let _ = container.remove_child(&child);
            }
            return;
        }

        // Remove page sections no longer in the visible set.
        let mut child = container.first_element_child();
        while let Some(el) = child {
            let next = el.next_element_sibling();
            let keep = el
                .get_attribute("data-page")
                .and_then(|v| v.parse::<u32>().ok())
                .is_some_and(|p| s.visible_pages.iter().any(|vp| vp.page == p));
            if !keep {
                let _ = container.remove_child(&el);
            }
            child = next;
        }

        // Create or update visible page sections in order, keeping DOM identity stable.
        for section in &s.visible_pages {
            let id = format!("yejian_a11y_page_{}", section.page);
            let label = page_section_label(section.page, s.lang);
            let body = resolved_page_text(section, s.lang);
            let sec_el = match self.el(&id) {
                Some(existing) => existing,
                None => {
                    let Ok(created) = self.document.create_element("section") else {
                        continue;
                    };
                    let _ = created.set_attribute("id", &id);
                    let _ = created.set_attribute("data-page", &section.page.to_string());
                    let _ = container.append_child(&created);
                    created
                }
            };
            let _ = sec_el.set_attribute("aria-label", &label);
            let h_id = format!("{id}_h");
            if let Some(h) = self.ensure_el(&sec_el, "h2", &h_id, None) {
                if h.text_content().as_deref() != Some(label.as_str()) {
                    h.set_text_content(Some(&label));
                }
            }
            let p_id = format!("{id}_p");
            if let Some(p) = self.ensure_el(&sec_el, "p", &p_id, None) {
                if p.text_content().as_deref() != Some(body.as_str()) {
                    p.set_text_content(Some(&body));
                }
            }
        }
    }

    fn sync_drawer(&self, s: &A11ySnapshot) {
        let l = s.lang;
        if let Some(drawer) = self.el("yejian_a11y_drawer") {
            set_hidden(&drawer, !s.drawer_open);
        }
        if let Some(h2) = self.el("yejian_a11y_drawer_h2") {
            h2.set_text_content(Some(pick(l, "阅读外观", "Reading appearance")));
        }
        if let Some(btn) = self.el("yejian_a11y_drawer_close") {
            btn.set_text_content(Some(pick(l, "关闭阅读外观", "Close reading appearance")));
        }
        if let Some(tabs) = self.el("yejian_a11y_drawer_tabs") {
            let _ = tabs.set_attribute("aria-label", pick(l, "外观分类", "Appearance sections"));
        }
        for (id, tab, zh, en) in [
            ("yejian_a11y_tab_backdrop", A11yDrawerTab::Backdrop, "背景", "Backdrop"),
            ("yejian_a11y_tab_ink", A11yDrawerTab::Ink, "纸墨", "Ink"),
            ("yejian_a11y_tab_interface", A11yDrawerTab::Interface, "界面", "Interface"),
        ] {
            if let Some(btn) = self.el(id) {
                btn.set_text_content(Some(pick(l, zh, en)));
                let _ = btn.set_attribute("aria-selected", bool_str(s.drawer_tab == tab));
            }
        }

        if let Some(bg) = self.el("yejian_a11y_panel_backdrop") {
            set_hidden(&bg, s.drawer_tab != A11yDrawerTab::Backdrop);
            let _ = bg.set_attribute("aria-label", pick(l, "背景主题", "Backdrop theme"));
            for preset in yejian_core::BACKGROUNDS {
                let id = format!("yejian_a11y_bg_{}", preset.id);
                if let Some(btn) = self.el(&id) {
                    btn.set_text_content(Some(pick(l, preset.name_zh, preset.name_en)));
                    let _ = btn.set_attribute("aria-checked", bool_str(s.background_id == preset.id));
                }
            }
        }

        if let Some(ink) = self.el("yejian_a11y_panel_ink") {
            set_hidden(&ink, s.drawer_tab != A11yDrawerTab::Ink);
            let _ = ink.set_attribute("aria-label", pick(l, "纸墨主题", "Paper and ink theme"));
            for preset in yejian_core::PAPER_INKS {
                let id = format!("yejian_a11y_ink_{}", preset.id);
                if let Some(btn) = self.el(&id) {
                    btn.set_text_content(Some(pick(l, preset.name_zh, preset.name_en)));
                    let _ = btn.set_attribute("aria-checked", bool_str(s.ink_id == preset.id));
                }
            }
        }

        if let Some(iface) = self.el("yejian_a11y_panel_interface") {
            set_hidden(&iface, s.drawer_tab != A11yDrawerTab::Interface);
            if let Some(lg) = self.el("yejian_a11y_lang_group") {
                let _ = lg.set_attribute("aria-label", pick(l, "界面语言", "Language"));
            }
            if let Some(btn) = self.el("yejian_a11y_lang_zh") {
                let _ = btn.set_attribute("aria-checked", bool_str(s.lang == Lang::Zh));
            }
            if let Some(btn) = self.el("yejian_a11y_lang_en") {
                let _ = btn.set_attribute("aria-checked", bool_str(s.lang == Lang::En));
            }
            if let Some(sg) = self.el("yejian_a11y_ui_scale_group") {
                let _ = sg.set_attribute("aria-label", pick(l, "界面缩放", "Interface scale"));
            }
            let active_scale = [100u32, 125, 150, 200]
                .into_iter()
                .min_by_key(|pct| pct.abs_diff(s.ui_scale_percent))
                .unwrap_or(100);
            for (id, pct) in [
                ("yejian_a11y_ui_scale_100", 100u32),
                ("yejian_a11y_ui_scale_125", 125),
                ("yejian_a11y_ui_scale_150", 150),
                ("yejian_a11y_ui_scale_200", 200),
            ] {
                if let Some(btn) = self.el(id) {
                    let _ = btn.set_attribute("aria-checked", bool_str(active_scale == pct));
                }
            }
            self.sync_switch(
                "yejian_a11y_switch_subtitle",
                pick(l, "品牌花体英文", "Script subtitle in brand"),
                s.script_subtitle,
            );
            self.sync_switch(
                "yejian_a11y_switch_pencil",
                pick(l, "Apple Pencil 直接书写", "Apple Pencil writes right away"),
                s.pencil_writes,
            );
        }
    }

    // The WebGL canvas is aria-hidden. Mirror the garden using the same command
    // queue as the reader, and keep background shortcuts out of the tab order.
    fn sync_garden(&self, snapshot: &A11ySnapshot) {
        use yejian_core::pet::Snack;
        let Some(root) = self.el("yejian_a11y_root") else {
            return;
        };
        let lang = snapshot.lang;
        let open = snapshot.garden.is_some();
        for id in [
            "yejian_a11y_header",
            "yejian_a11y_main",
            "yejian_a11y_drawer",
        ] {
            if let Some(el) = self.el(id) {
                if open {
                    let _ = el.set_attribute("inert", "");
                    let _ = el.set_attribute("aria-hidden", "true");
                } else {
                    let _ = el.remove_attribute("inert");
                    let _ = el.remove_attribute("aria-hidden");
                }
            }
        }
        if let Some(toggle) = self.ensure_button(
            &root,
            "yejian_pet_toggle",
            A11yAction::Pet(PetControl::Toggle),
        ) {
            toggle.set_text_content(Some(if open {
                pick(lang, "关闭宠物花园", "Close pet garden")
            } else {
                pick(lang, "宠物花园", "Pet garden")
            }));
            let _ = toggle.set_attribute("aria-expanded", bool_str(open));
            let _ = toggle.set_attribute("aria-controls", "yejian_pet_controls");
        }
        let Some(panel) = self.ensure_el(&root, "section", "yejian_pet_controls", None) else {
            return;
        };
        set_hidden(&panel, !open);
        let Some(garden) = &snapshot.garden else {
            return;
        };
        let _ = panel.set_attribute("aria-label", pick(lang, "宠物花园", "Pet garden"));
        let button = |id: &str, label: &str, command: PetControl, visible: bool| {
            let btn = self.ensure_button(
                &panel,
                &format!("yejian_pet_{id}"),
                A11yAction::Pet(command),
            )?;
            btn.set_text_content(Some(label));
            set_hidden(&btn, !visible);
            Some(btn)
        };
        for (i, kind) in Kind::ALL.into_iter().enumerate() {
            let name = kind.name(lang == Lang::En);
            let label = format!("{} {name}", pick(lang, "领养", "Adopt"));
            button(
                &format!("adopt_{i}"),
                &label,
                PetControl::Adopt(kind),
                garden.pet.is_none(),
            );
        }
        let adopted = garden.pet.is_some();
        let sleeping = garden.pet.as_ref().is_some_and(|p| p.asleep);
        if let Some(status) = self.ensure_el(&panel, "p", "yejian_pet_stats", Some("a11y-sr")) {
            let _ = status.set_attribute("aria-live", "polite");
            status.set_text_content(garden.pet.as_ref().map(|p| p.stats.as_str()));
        }
        for (id, zh, en, action) in [
            ("pat", "摸摸", "Pat", Action::Pat),
            (
                "cookie",
                "苯环饼干",
                "Benzene cookie",
                Action::Feed(Snack::Cookie),
            ),
            (
                "jelly",
                "水分子果冻",
                "Water jelly",
                Action::Feed(Snack::Jelly),
            ),
            (
                "candy",
                "富勒烯糖球",
                "Buckyball candy",
                Action::Feed(Snack::Candy),
            ),
            (
                "cake",
                "草莓蛋糕，3 露珠",
                "Strawberry cake, 3 dew",
                Action::Feed(Snack::Cake),
            ),
            (
                "cocoa",
                "热可可，4 露珠",
                "Hot cocoa, 4 dew",
                Action::Feed(Snack::Cocoa),
            ),
            (
                "star",
                "星星糖，6 露珠",
                "Star candy, 6 dew",
                Action::Feed(Snack::Star),
            ),
            ("play", "玩耍", "Play", Action::Play),
            ("sleep", "睡觉", "Sleep", Action::Sleep),
            ("wake", "叫醒", "Wake", Action::Wake),
        ] {
            let visible = match action {
                Action::Pat => true,
                Action::Wake => sleeping,
                _ => !sleeping,
            };
            button(
                id,
                pick(lang, zh, en),
                PetControl::Care(action),
                adopted && visible,
            );
        }
        // Shop, wardrobe and wishes share one section that hides without a pet.
        if let Some(items) = self.ensure_el(&panel, "div", "yejian_pet_items", None) {
            set_hidden(&items, !adopted);
        }
        if let Some(pet) = &garden.pet
            && let Some(items) = self.el("yejian_pet_items")
        {
            let button = |id: &str, label: &str, command: PetControl| {
                let btn =
                    self.ensure_button(&items, &format!("yejian_pet_{id}"), A11yAction::Pet(command))?;
                btn.set_text_content(Some(label));
                Some(btn)
            };
            for (i, (label, ready)) in pet.wishes.iter().enumerate() {
                if let Some(btn) = button(
                    &format!("wish_{i}"),
                    label,
                    PetControl::Collect(i),
                ) {
                    set_disabled(&btn, !ready);
                }
            }
            for (i, (outfit, label, open)) in pet.outfits.iter().enumerate() {
                if let Some(btn) = button(
                    &format!("wear_{i}"),
                    label,
                    PetControl::Wear(*outfit),
                ) {
                    set_disabled(&btn, !open);
                    let _ = btn.set_attribute("aria-pressed", bool_str(pet.outfit == *outfit));
                }
            }
            for (i, (decor, label, shown)) in pet.decor.iter().enumerate() {
                if let Some(btn) = button(
                    &format!("decor_{i}"),
                    label,
                    PetControl::Decorate(*decor),
                ) {
                    let _ = btn.set_attribute("aria-pressed", bool_str(*shown));
                }
            }
        }
        if let Some(el) = self.ensure_switch(&panel, "yejian_pet_buddy", |v| {
            A11yAction::Pet(PetControl::Buddy(v))
        }) {
            set_hidden(&el, !adopted);
            self.sync_switch(
                "yejian_pet_buddy",
                pick(lang, "显示陪读伙伴", "Show reading buddy"),
                garden.buddy,
            );
        }
        self.ensure_switch(&panel, "yejian_pet_still", |v| {
            A11yAction::Pet(PetControl::ReduceMotion(v))
        });
        self.sync_switch(
            "yejian_pet_still",
            pick(lang, "减少动态效果", "Reduce motion"),
            garden.reduced,
        );
    }

    fn sync_switch(&self, id: &str, label: &str, checked: bool) {
        let Some(el) = self.el(id) else { return };
        let _ = el.set_attribute("aria-label", label);
        let _ = el.set_attribute("aria-checked", bool_str(checked));
        if let Ok(input) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(el) {
            if input.checked() != checked {
                input.set_checked(checked);
            }
        }
    }

    fn sync_status(&self, msg: &str) {
        if let Some(status) = self.el("yejian_a11y_status")
            && status.text_content().as_deref() != Some(msg)
        {
            status.set_text_content(Some(msg));
        }
    }

    fn el(&self, id: &str) -> Option<web_sys::Element> {
        self.document.get_element_by_id(id)
    }

    fn ensure_el(
        &self,
        parent: &web_sys::Element,
        tag: &str,
        id: &str,
        class_name: Option<&str>,
    ) -> Option<web_sys::Element> {
        if let Some(existing) = self.el(id) {
            return Some(existing);
        }
        let el = self.document.create_element(tag).ok()?;
        let _ = el.set_attribute("id", id);
        if let Some(cls) = class_name {
            let _ = el.set_attribute("class", cls);
        }
        let _ = parent.append_child(&el);
        Some(el)
    }

    fn ensure_button(
        &self,
        parent: &web_sys::Element,
        id: &str,
        action: A11yAction,
    ) -> Option<web_sys::Element> {
        if let Some(existing) = self.el(id) {
            return Some(existing);
        }
        let el = self.document.create_element("button").ok()?;
        let _ = el.set_attribute("id", id);
        let _ = el.set_attribute("type", "button");
        let _ = el.set_attribute("class", "a11y-sr");
        let inbox = self.inbox.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
            inbox.push(action.clone());
        });
        let _ = el.add_event_listener_with_callback("click", wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()));
        cb.forget();
        let _ = parent.append_child(&el);
        Some(el)
    }

    fn ensure_switch(
        &self,
        parent: &web_sys::Element,
        id: &str,
        make_action: fn(bool) -> A11yAction,
    ) -> Option<web_sys::Element> {
        if let Some(existing) = self.el(id) {
            return Some(existing);
        }
        let el = self.document.create_element("input").ok()?;
        let _ = el.set_attribute("id", id);
        let _ = el.set_attribute("type", "checkbox");
        let _ = el.set_attribute("role", "switch");
        let _ = el.set_attribute("class", "a11y-sr");
        let inbox = self.inbox.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
            move |ev: web_sys::Event| {
                if let Some(target) = ev.target()
                    && let Ok(input) =
                        wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(target)
                {
                    inbox.push(make_action(input.checked()));
                }
            },
        );
        let _ = el.add_event_listener_with_callback("change", wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()));
        cb.forget();
        let _ = parent.append_child(&el);
        Some(el)
    }

    fn ensure_range(
        &self,
        parent: &web_sys::Element,
        id: &str,
        min: u32,
        max: u32,
        step: u32,
    ) -> Option<web_sys::Element> {
        if let Some(existing) = self.el(id) {
            return Some(existing);
        }
        let el = self.document.create_element("input").ok()?;
        let _ = el.set_attribute("id", id);
        let _ = el.set_attribute("type", "range");
        let _ = el.set_attribute("min", &min.to_string());
        let _ = el.set_attribute("max", &max.to_string());
        let _ = el.set_attribute("step", &step.to_string());
        let _ = el.set_attribute("class", "a11y-sr");
        let inbox = self.inbox.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
            move |ev: web_sys::Event| {
                if let Some(target) = ev.target()
                    && let Ok(input) =
                        wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(target)
                    && let Ok(val) = input.value().parse::<u32>()
                {
                    inbox.push(A11yAction::SetZoomPercent(val));
                }
            },
        );
        let _ = el.add_event_listener_with_callback("input", wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()));
        cb.forget();
        let _ = parent.append_child(&el);
        Some(el)
    }
}

#[cfg(target_arch = "wasm32")]
fn pick<'a>(lang: Lang, zh: &'a str, en: &'a str) -> &'a str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

#[cfg(target_arch = "wasm32")]
fn bool_str(v: bool) -> &'static str {
    if v { "true" } else { "false" }
}

#[cfg(target_arch = "wasm32")]
fn set_hidden(el: &web_sys::Element, hidden: bool) {
    if hidden {
        let _ = el.set_attribute("hidden", "");
    } else {
        let _ = el.remove_attribute("hidden");
    }
}

#[cfg(target_arch = "wasm32")]
fn set_disabled(el: &web_sys::Element, disabled: bool) {
    if disabled {
        let _ = el.set_attribute("disabled", "");
    } else {
        let _ = el.remove_attribute("disabled");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_snapshot() -> A11ySnapshot {
        A11ySnapshot {
            garden: None,
            lang: Lang::En,
            brand_collapsed: false,
            has_doc: true,
            doc_name: "sample.pdf".into(),
            page_count: 5,
            current_page: 1,
            zoom_percent: 100,
            ink_active: false,
            nav_drawer_open: false,
            nav_tab: A11yNavTab::Outline,
            search_open: false,
            current_page_bookmarked: false,
            rotation_degrees: 0,
            drawer_open: false,
            drawer_tab: A11yDrawerTab::Backdrop,
            background_id: "sea_salt".into(),
            ink_id: "original".into(),
            ui_scale_percent: 100,
            script_subtitle: true,
            pencil_writes: true,
            flight_open: false,
            flight_flying: false,
            loading: false,
            status_announcement: String::new(),
            visible_pages: vec![PageTextSection {
                page: 1,
                text: "Hello world".into(),
            }],
        }
    }

    #[test]
    fn inbox_pushes_and_drains_in_order() {
        let inbox = A11yInbox::default();
        inbox.push(A11yAction::OpenSample);
        inbox.push(A11yAction::NextPage);
        inbox.push(A11yAction::SetZoomPercent(150));

        let drained = inbox.drain();
        assert_eq!(
            drained,
            vec![
                A11yAction::OpenSample,
                A11yAction::NextPage,
                A11yAction::SetZoomPercent(150),
            ]
        );
        assert!(inbox.drain().is_empty());
    }

    #[test]
    fn noop_bridge_diffs_identical_snapshots() {
        let mut bridge = A11yBridge::noop();
        let snap = sample_snapshot();
        bridge.sync(&snap);
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 1);

        let mut updated = snap.clone();
        updated.current_page = 2;
        bridge.sync(&updated);
        assert_eq!(bridge.sync_count(), 2);
        assert_eq!(bridge.last_snapshot().unwrap().current_page, 2);
    }

    #[test]
    fn normalize_page_text_preserves_paragraphs_and_collapses_lines() {
        let raw = "  Line one  \n  line two\n\n\n  Second paragraph  \n";
        assert_eq!(normalize_page_text(raw), "Line one line two\n\nSecond paragraph");
    }

    #[test]
    fn empty_page_uses_localized_fallback_description() {
        let sec = PageTextSection {
            page: 3,
            text: "   ".into(),
        };
        assert!(resolved_page_text(&sec, Lang::En).contains("Page 3"));
        assert!(resolved_page_text(&sec, Lang::En).contains("scanned"));
        assert!(resolved_page_text(&sec, Lang::Zh).contains("第 3 页"));
        assert_eq!(page_section_label(3, Lang::En), "Page 3");
        assert_eq!(page_section_label(3, Lang::Zh), "第 3 页");
    }

    #[test]
    fn hayro_extract_page_text_produces_section_text_for_sample_pdf() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../media/demo/nahan-luxun.pdf"
        );
        let bytes = std::fs::read(path).expect("sample PDF should exist");
        let engine = yejian_core::PdfEngine::hayro_only();
        let doc = engine
            .open_bytes(bytes, "nahan-luxun.pdf", None)
            .expect("sample PDF should open with Hayro");
        assert!(doc.page_count() >= 1);
        let extracted = doc
            .extract_page_text(1)
            .expect("extract_page_text should succeed on page 1");
        let normalized = normalize_page_text(&extracted.text);
        let sec = PageTextSection {
            page: 1,
            text: normalized,
        };
        assert!(!resolved_page_text(&sec, Lang::Zh).is_empty());
    }
}
