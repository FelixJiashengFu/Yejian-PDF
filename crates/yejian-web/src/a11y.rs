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

/// Drawer tab mirrored between `WebReaderApp` and the semantic DOM overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A11yDrawerTab {
    Backdrop,
    Ink,
    Interface,
}

/// User actions triggered from semantic DOM controls and dispatched to `WebReaderApp`.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub enum A11yAction {
    ToggleBrandCollapsed,
    OpenPdf,
    OpenSample,
    ToggleFlight,
    OpenFlightBoarding,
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

/// Monotonic screen-reader live-region announcement owned by `WebReaderApp` and mirrored
/// exclusively by [`A11yBridge`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusAnnouncement {
    /// Strictly increasing sequence number; `0` means nothing has been announced yet.
    pub seq: u64,
    /// Localized announcement text.
    pub text: String,
    /// When `true`, announces urgently (`role="alert"`, `aria-live="assertive"` — ARIA19);
    /// when `false`, announces politely (`role="status"`, `aria-live="polite"` — ARIA22).
    pub assertive: bool,
}

impl StatusAnnouncement {
    /// Record a new announcement, incrementing `seq` even when `text` repeats verbatim.
    pub fn enqueue(&mut self, text: impl Into<String>, assertive: bool) {
        let text = text.into();
        if text.trim().is_empty() {
            return;
        }
        self.seq = self.seq.saturating_add(1);
        self.text = text;
        self.assertive = assertive;
    }
}

/// Format live-region text so repeating an identical message produces a distinct DOM mutation
/// (alternating a trailing zero-width space) that browser engines cannot coalesce away.
pub fn format_live_region_text(text: &str, previous_rendered: Option<&str>) -> String {
    if previous_rendered == Some(text) {
        format!("{text}\u{200B}")
    } else {
        text.to_string()
    }
}

/// Keyboard navigation intent inside an ARIA `tablist` or `radiogroup`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RovingKey {
    Prev,
    Next,
    First,
    Last,
}

/// Map a DOM `KeyboardEvent.key` value to a roving-focus navigation intent.
pub fn parse_roving_key(key: &str) -> Option<RovingKey> {
    match key {
        "ArrowLeft" | "ArrowUp" => Some(RovingKey::Prev),
        "ArrowRight" | "ArrowDown" => Some(RovingKey::Next),
        "Home" => Some(RovingKey::First),
        "End" => Some(RovingKey::Last),
        _ => None,
    }
}

/// Compute the next focused/selected index for a roving-tabindex widget, wrapping on arrows.
pub fn next_roving_index(current: usize, len: usize, key: RovingKey) -> Option<usize> {
    if len == 0 || current >= len {
        return None;
    }
    Some(match key {
        RovingKey::Prev => (current + len - 1) % len,
        RovingKey::Next => (current + 1) % len,
        RovingKey::First => 0,
        RovingKey::Last => len - 1,
    })
}

/// Roving `tabindex` attribute value for item `index` when `active` is selected.
pub const fn roving_tabindex(index: usize, active: usize) -> &'static str {
    if index == active { "0" } else { "-1" }
}

/// DOM element ID for a drawer `role="tab"` button.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub const fn drawer_tab_element_id(tab: A11yDrawerTab) -> &'static str {
    match tab {
        A11yDrawerTab::Backdrop => "yejian_a11y_tab_backdrop",
        A11yDrawerTab::Ink => "yejian_a11y_tab_ink",
        A11yDrawerTab::Interface => "yejian_a11y_tab_interface",
    }
}

/// Immutable snapshot of reader state mirrored into the semantic DOM overlay.
///
/// The reconciler compares consecutive snapshots and updates only the DOM nodes whose fields
/// actually changed, preserving DOM node identity so screen readers keep virtual cursor focus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A11ySnapshot {
    pub lang: Lang,
    pub brand_collapsed: bool,
    pub has_doc: bool,
    pub doc_name: String,
    pub page_count: u32,
    pub current_page: u32,
    pub zoom_percent: u32,
    pub ink_active: bool,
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
    pub status_announcement: StatusAnnouncement,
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
    last_status_rendered: Option<String>,
    initialized: bool,
}

#[cfg(target_arch = "wasm32")]
impl A11yBridge {
    pub fn new(document: web_sys::Document) -> Self {
        Self {
            document,
            inbox: A11yInbox::default(),
            last: None,
            last_status_rendered: None,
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

        if prev.is_none_or(|p| p.lang != snapshot.lang) {
            self.sync_lang(snapshot.lang);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.brand_collapsed != snapshot.brand_collapsed
                || p.has_doc != snapshot.has_doc
                || p.doc_name != snapshot.doc_name
                || p.page_count != snapshot.page_count
                || p.flight_open != snapshot.flight_open
                || p.flight_flying != snapshot.flight_flying
                || p.drawer_open != snapshot.drawer_open
        }) {
            self.sync_header(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.has_doc != snapshot.has_doc
                || p.doc_name != snapshot.doc_name
                || p.page_count != snapshot.page_count
                || p.current_page != snapshot.current_page
                || p.zoom_percent != snapshot.zoom_percent
                || p.ink_active != snapshot.ink_active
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
            self.sync_drawer(snapshot, prev.map(|p| p.drawer_open));
        }
        if snapshot.status_announcement.seq != 0
            && prev.is_none_or(|p| p.status_announcement.seq != snapshot.status_announcement.seq)
        {
            self.sync_status(&snapshot.status_announcement);
        }

        self.last = Some(snapshot.clone());
    }

    fn init_dom(&self) {
        if let Some(header) = self.el("yejian_a11y_header") {
            let _ = self.ensure_button(&header, "yejian_a11y_brand_toggle", A11yAction::ToggleBrandCollapsed);
            let _ = self.ensure_el(&header, "span", "yejian_a11y_doc_meta", Some("a11y-sr"));
            let _ = self.ensure_button(&header, "yejian_a11y_open_btn", A11yAction::OpenPdf);
            let _ = self.ensure_button(&header, "yejian_a11y_flight_btn", A11yAction::ToggleFlight);
            if let Some(btn) = self.ensure_button(&header, "yejian_a11y_drawer_btn", A11yAction::ToggleDrawer) {
                let _ = btn.set_attribute("aria-controls", "yejian_a11y_drawer");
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
                    let _ = self.ensure_button(&tb, "yejian_a11y_zoom_out", A11yAction::ZoomOut);
                    let _ = self.ensure_range(&tb, "yejian_a11y_zoom_slider", 50, 400, 10);
                    let _ = self.ensure_button(&tb, "yejian_a11y_zoom_in", A11yAction::ZoomIn);
                    let _ = self.ensure_button(&tb, "yejian_a11y_zoom_fit", A11yAction::ZoomFit);
                }
                let _ = self.ensure_el(&reader, "div", "yejian_a11y_pages", Some("a11y-sr"));
            }
        }

        if let Some(drawer) = self.el("yejian_a11y_drawer") {
            self.attach_drawer_escape(&drawer);
            let _ = self.ensure_el(&drawer, "h2", "yejian_a11y_drawer_h2", Some("a11y-sr"));
            let _ = self.ensure_button(&drawer, "yejian_a11y_drawer_close", A11yAction::CloseDrawer);

            if let Some(tabs) = self.ensure_el(&drawer, "div", "yejian_a11y_drawer_tabs", None) {
                let _ = tabs.set_attribute("role", "tablist");
                let tab_items = [
                    (
                        "yejian_a11y_tab_backdrop",
                        "yejian_a11y_panel_backdrop",
                        A11yDrawerTab::Backdrop,
                    ),
                    (
                        "yejian_a11y_tab_ink",
                        "yejian_a11y_panel_ink",
                        A11yDrawerTab::Ink,
                    ),
                    (
                        "yejian_a11y_tab_interface",
                        "yejian_a11y_panel_interface",
                        A11yDrawerTab::Interface,
                    ),
                ];
                let mut roving = Vec::with_capacity(tab_items.len());
                for (id, panel_id, tab) in tab_items {
                    let action = A11yAction::SelectDrawerTab(tab);
                    if let Some(btn) = self.ensure_button(&tabs, id, action.clone()) {
                        let _ = btn.set_attribute("role", "tab");
                        let _ = btn.set_attribute("aria-controls", panel_id);
                    }
                    roving.push((id.to_string(), action));
                }
                self.attach_roving_keydown(&tabs, roving);
            }

            if let Some(bg_panel) = self.ensure_el(&drawer, "div", "yejian_a11y_panel_backdrop", None) {
                let _ = bg_panel.set_attribute("role", "tabpanel");
                let _ = bg_panel.set_attribute("aria-labelledby", "yejian_a11y_tab_backdrop");
                if let Some(bg_group) =
                    self.ensure_el(&bg_panel, "div", "yejian_a11y_bg_group", None)
                {
                    let _ = bg_group.set_attribute("role", "radiogroup");
                    let mut roving = Vec::with_capacity(yejian_core::BACKGROUNDS.len());
                    for preset in yejian_core::BACKGROUNDS {
                        let id = format!("yejian_a11y_bg_{}", preset.id);
                        let action = A11yAction::SelectBackground(preset.id.to_string());
                        if let Some(btn) = self.ensure_button(&bg_group, &id, action.clone()) {
                            let _ = btn.set_attribute("role", "radio");
                        }
                        roving.push((id, action));
                    }
                    self.attach_roving_keydown(&bg_group, roving);
                }
            }

            if let Some(ink_panel) = self.ensure_el(&drawer, "div", "yejian_a11y_panel_ink", None) {
                let _ = ink_panel.set_attribute("role", "tabpanel");
                let _ = ink_panel.set_attribute("aria-labelledby", "yejian_a11y_tab_ink");
                if let Some(ink_group) =
                    self.ensure_el(&ink_panel, "div", "yejian_a11y_ink_group", None)
                {
                    let _ = ink_group.set_attribute("role", "radiogroup");
                    let mut roving = Vec::with_capacity(yejian_core::PAPER_INKS.len());
                    for preset in yejian_core::PAPER_INKS {
                        let id = format!("yejian_a11y_ink_{}", preset.id);
                        let action = A11yAction::SelectInk(preset.id.to_string());
                        if let Some(btn) = self.ensure_button(&ink_group, &id, action.clone()) {
                            let _ = btn.set_attribute("role", "radio");
                        }
                        roving.push((id, action));
                    }
                    self.attach_roving_keydown(&ink_group, roving);
                }
            }

            if let Some(iface) = self.ensure_el(&drawer, "div", "yejian_a11y_panel_interface", None) {
                let _ = iface.set_attribute("role", "tabpanel");
                let _ = iface.set_attribute("aria-labelledby", "yejian_a11y_tab_interface");
                if let Some(lang_group) = self.ensure_el(&iface, "div", "yejian_a11y_lang_group", None) {
                    let _ = lang_group.set_attribute("role", "radiogroup");
                    let lang_items = [
                        ("yejian_a11y_lang_zh", Lang::Zh, "简体中文"),
                        ("yejian_a11y_lang_en", Lang::En, "English"),
                    ];
                    let mut roving = Vec::with_capacity(lang_items.len());
                    for (id, lang, label) in lang_items {
                        let action = A11yAction::SelectLang(lang);
                        if let Some(btn) = self.ensure_button(&lang_group, id, action.clone()) {
                            let _ = btn.set_attribute("role", "radio");
                            btn.set_text_content(Some(label));
                        }
                        roving.push((id.to_string(), action));
                    }
                    self.attach_roving_keydown(&lang_group, roving);
                }
                if let Some(scale_group) =
                    self.ensure_el(&iface, "div", "yejian_a11y_ui_scale_group", None)
                {
                    let _ = scale_group.set_attribute("role", "radiogroup");
                    let scale_items = [
                        ("yejian_a11y_ui_scale_100", 100, "100%"),
                        ("yejian_a11y_ui_scale_125", 125, "125%"),
                        ("yejian_a11y_ui_scale_150", 150, "150%"),
                        ("yejian_a11y_ui_scale_200", 200, "200%"),
                    ];
                    let mut roving = Vec::with_capacity(scale_items.len());
                    for (id, pct, label) in scale_items {
                        let action = A11yAction::SetUiScalePercent(pct);
                        if let Some(btn) = self.ensure_button(&scale_group, id, action.clone()) {
                            let _ = btn.set_attribute("role", "radio");
                            btn.set_text_content(Some(label));
                        }
                        roving.push((id.to_string(), action));
                    }
                    self.attach_roving_keydown(&scale_group, roving);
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
        if let Some(btn) = self.el("yejian_a11y_open_btn") {
            btn.set_text_content(Some(pick(l, "打开 PDF", "Open PDF")));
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
                "文件只在本机打开，不会上传。iPad 上可通过「分享 → 添加到主屏幕」离线阅读。",
                "Files stay on this device. On iPad, use Share → Add to Home Screen for offline reading.",
            )));
        }
        if let Some(btn) = self.el("yejian_a11y_welcome_open") {
            btn.set_text_content(Some(pick(l, "打开 PDF", "Open PDF")));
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

    fn sync_drawer(&self, s: &A11ySnapshot, prev_drawer_open: Option<bool>) {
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
        let tab_specs = [
            ("yejian_a11y_tab_backdrop", A11yDrawerTab::Backdrop, "背景", "Backdrop"),
            ("yejian_a11y_tab_ink", A11yDrawerTab::Ink, "纸墨", "Ink"),
            ("yejian_a11y_tab_interface", A11yDrawerTab::Interface, "界面", "Interface"),
        ];
        let active_tab_idx = tab_specs
            .iter()
            .position(|(_, tab, _, _)| *tab == s.drawer_tab)
            .unwrap_or(0);
        for (idx, (id, tab, zh, en)) in tab_specs.iter().enumerate() {
            if let Some(btn) = self.el(id) {
                btn.set_text_content(Some(pick(l, zh, en)));
                let _ = btn.set_attribute("aria-selected", bool_str(s.drawer_tab == *tab));
                let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_tab_idx));
            }
        }

        if let Some(bg_panel) = self.el("yejian_a11y_panel_backdrop") {
            set_hidden(&bg_panel, s.drawer_tab != A11yDrawerTab::Backdrop);
        }
        if let Some(bg_group) = self.el("yejian_a11y_bg_group") {
            let _ = bg_group.set_attribute("aria-label", pick(l, "背景主题", "Backdrop theme"));
            let active_bg_idx = yejian_core::BACKGROUNDS
                .iter()
                .position(|p| p.id == s.background_id)
                .unwrap_or(0);
            for (idx, preset) in yejian_core::BACKGROUNDS.iter().enumerate() {
                let id = format!("yejian_a11y_bg_{}", preset.id);
                if let Some(btn) = self.el(&id) {
                    btn.set_text_content(Some(pick(l, preset.name_zh, preset.name_en)));
                    let _ = btn.set_attribute("aria-checked", bool_str(s.background_id == preset.id));
                    let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_bg_idx));
                }
            }
        }

        if let Some(ink_panel) = self.el("yejian_a11y_panel_ink") {
            set_hidden(&ink_panel, s.drawer_tab != A11yDrawerTab::Ink);
        }
        if let Some(ink_group) = self.el("yejian_a11y_ink_group") {
            let _ = ink_group.set_attribute("aria-label", pick(l, "纸墨主题", "Paper and ink theme"));
            let active_ink_idx = yejian_core::PAPER_INKS
                .iter()
                .position(|p| p.id == s.ink_id)
                .unwrap_or(0);
            for (idx, preset) in yejian_core::PAPER_INKS.iter().enumerate() {
                let id = format!("yejian_a11y_ink_{}", preset.id);
                if let Some(btn) = self.el(&id) {
                    btn.set_text_content(Some(pick(l, preset.name_zh, preset.name_en)));
                    let _ = btn.set_attribute("aria-checked", bool_str(s.ink_id == preset.id));
                    let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_ink_idx));
                }
            }
        }

        if let Some(iface) = self.el("yejian_a11y_panel_interface") {
            set_hidden(&iface, s.drawer_tab != A11yDrawerTab::Interface);
            if let Some(lg) = self.el("yejian_a11y_lang_group") {
                let _ = lg.set_attribute("aria-label", pick(l, "界面语言", "Language"));
            }
            let active_lang_idx = usize::from(s.lang != Lang::Zh);
            for (idx, (id, lang)) in [
                ("yejian_a11y_lang_zh", Lang::Zh),
                ("yejian_a11y_lang_en", Lang::En),
            ]
            .into_iter()
            .enumerate()
            {
                if let Some(btn) = self.el(id) {
                    let _ = btn.set_attribute("aria-checked", bool_str(s.lang == lang));
                    let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_lang_idx));
                }
            }
            if let Some(sg) = self.el("yejian_a11y_ui_scale_group") {
                let _ = sg.set_attribute("aria-label", pick(l, "界面缩放", "Interface scale"));
            }
            let scale_specs = [
                ("yejian_a11y_ui_scale_100", 100u32),
                ("yejian_a11y_ui_scale_125", 125),
                ("yejian_a11y_ui_scale_150", 150),
                ("yejian_a11y_ui_scale_200", 200),
            ];
            let active_scale = scale_specs
                .iter()
                .map(|(_, pct)| *pct)
                .min_by_key(|pct| pct.abs_diff(s.ui_scale_percent))
                .unwrap_or(100);
            let active_scale_idx = scale_specs
                .iter()
                .position(|(_, pct)| *pct == active_scale)
                .unwrap_or(0);
            for (idx, (id, pct)) in scale_specs.into_iter().enumerate() {
                if let Some(btn) = self.el(id) {
                    let _ = btn.set_attribute("aria-checked", bool_str(active_scale == pct));
                    let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_scale_idx));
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

        match (prev_drawer_open, s.drawer_open) {
            (Some(false), true) => {
                if !self.focus_element(drawer_tab_element_id(s.drawer_tab)) {
                    let _ = self.focus_element("yejian_a11y_drawer_close");
                }
            }
            (Some(true), false) => {
                let _ = self.focus_element("yejian_a11y_drawer_btn");
            }
            _ => {}
        }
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

    fn sync_status(&mut self, announcement: &StatusAnnouncement) {
        let Some(status) = self.el("yejian_a11y_status") else {
            return;
        };
        let (role, live) = if announcement.assertive {
            ("alert", "assertive")
        } else {
            ("status", "polite")
        };
        let _ = status.set_attribute("role", role);
        let _ = status.set_attribute("aria-live", live);

        let rendered =
            format_live_region_text(&announcement.text, self.last_status_rendered.as_deref());
        if status.text_content().as_deref() == Some(announcement.text.as_str()) {
            status.set_text_content(Some(""));
        }
        status.set_text_content(Some(&rendered));
        self.last_status_rendered = Some(rendered);
    }

    fn focus_element(&self, id: &str) -> bool {
        let Some(el) = self.el(id) else {
            return false;
        };
        if let Ok(html_el) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlElement>(el) {
            html_el.focus().is_ok()
        } else {
            false
        }
    }

    fn attach_drawer_escape(&self, drawer: &web_sys::Element) {
        let inbox = self.inbox.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
            move |ev: web_sys::KeyboardEvent| {
                if ev.key() == "Escape" && !ev.alt_key() && !ev.ctrl_key() && !ev.meta_key() {
                    ev.prevent_default();
                    ev.stop_propagation();
                    inbox.push(A11yAction::CloseDrawer);
                }
            },
        );
        let _ = drawer.add_event_listener_with_callback(
            "keydown",
            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
        );
        cb.forget();
    }

    fn attach_roving_keydown(&self, container: &web_sys::Element, items: Vec<(String, A11yAction)>) {
        let document = self.document.clone();
        let inbox = self.inbox.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
            move |ev: web_sys::KeyboardEvent| {
                if ev.alt_key() || ev.ctrl_key() || ev.meta_key() {
                    return;
                }
                let Some(roving_key) = parse_roving_key(&ev.key()) else {
                    return;
                };
                let Some(target) = ev.target() else {
                    return;
                };
                let Ok(target_el) = wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(target)
                else {
                    return;
                };
                let target_id = target_el.id();
                let Some(current_idx) = items.iter().position(|(id, _)| *id == target_id) else {
                    return;
                };
                let Some(next_idx) = next_roving_index(current_idx, items.len(), roving_key) else {
                    return;
                };
                ev.prevent_default();
                ev.stop_propagation();
                for (idx, (id, _)) in items.iter().enumerate() {
                    if let Some(el) = document.get_element_by_id(id) {
                        let _ = el.set_attribute("tabindex", roving_tabindex(idx, next_idx));
                        if idx == next_idx
                            && let Ok(html_el) =
                                wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlElement>(el)
                        {
                            let _ = html_el.focus();
                        }
                    }
                }
                inbox.push(items[next_idx].1.clone());
            },
        );
        let _ = container.add_event_listener_with_callback(
            "keydown",
            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
        );
        cb.forget();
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
            lang: Lang::En,
            brand_collapsed: false,
            has_doc: true,
            doc_name: "sample.pdf".into(),
            page_count: 5,
            current_page: 1,
            zoom_percent: 100,
            ink_active: false,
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
            status_announcement: StatusAnnouncement::default(),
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

    #[test]
    fn roving_keyboard_navigation_wraps_and_jumps_endpoints() {
        assert_eq!(parse_roving_key("ArrowLeft"), Some(RovingKey::Prev));
        assert_eq!(parse_roving_key("ArrowUp"), Some(RovingKey::Prev));
        assert_eq!(parse_roving_key("ArrowRight"), Some(RovingKey::Next));
        assert_eq!(parse_roving_key("ArrowDown"), Some(RovingKey::Next));
        assert_eq!(parse_roving_key("Home"), Some(RovingKey::First));
        assert_eq!(parse_roving_key("End"), Some(RovingKey::Last));
        assert_eq!(parse_roving_key("Tab"), None);

        assert_eq!(next_roving_index(0, 3, RovingKey::Prev), Some(2));
        assert_eq!(next_roving_index(2, 3, RovingKey::Next), Some(0));
        assert_eq!(next_roving_index(1, 4, RovingKey::First), Some(0));
        assert_eq!(next_roving_index(1, 4, RovingKey::Last), Some(3));
        assert_eq!(next_roving_index(0, 0, RovingKey::Next), None);

        assert_eq!(roving_tabindex(1, 1), "0");
        assert_eq!(roving_tabindex(0, 1), "-1");
    }

    #[test]
    fn status_announcement_increments_seq_for_repeated_messages_and_alternates_zwsp() {
        let mut ann = StatusAnnouncement::default();
        assert_eq!(ann.seq, 0);

        // Blank messages do not advance the sequence.
        ann.enqueue("   ", false);
        assert_eq!(ann.seq, 0);

        ann.enqueue("Zoom 120%", false);
        assert_eq!(ann.seq, 1);
        assert_eq!(ann.text, "Zoom 120%");
        assert!(!ann.assertive);

        // Repeating the exact same text still increments `seq`.
        ann.enqueue("Zoom 120%", false);
        assert_eq!(ann.seq, 2);
        assert_eq!(ann.text, "Zoom 120%");

        ann.enqueue("Wrong password.", true);
        assert_eq!(ann.seq, 3);
        assert!(ann.assertive);

        let first = format_live_region_text("Zoom 120%", None);
        assert_eq!(first, "Zoom 120%");
        let second = format_live_region_text("Zoom 120%", Some(&first));
        assert_eq!(second, "Zoom 120%\u{200B}");
        let third = format_live_region_text("Zoom 120%", Some(&second));
        assert_eq!(third, "Zoom 120%");
    }
}
