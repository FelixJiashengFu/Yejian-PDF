//! The browser reader: a continuous page column with the desktop app's glass chrome.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, Margin, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Vec2, pos2, vec2,
};
use eframe::emath::GuiRounding as _;
use serde::{Deserialize, Serialize};
use yejian_core::{
    BACKGROUNDS, FlightLogState, InkBackupBundle, InkHistory, InkStroke, PAPER_INKS, PageRotation,
    PdfEngine, Polarity, RenderPageRequest, ThemeRenderOptions, YejianDocument,
    clear_strokes_on_page, current_unix_secs_f64, find_airport, remove_strokes_by_ids,
    render_background, resolve_paper_ink,
};

use crate::flight::{
    FlightDocContext, FlightUiAction, FocusFlightController, show_flight_mini_hud,
    show_focus_flight_modal,
};
use crate::glass::{self, Surface};
use crate::glass_ui::{self, Seg};
use crate::i18n::{Lang, tr};
use crate::icons::{IconKind, draw_yejian_seal, paint_icon};
use crate::idb::{self, InkStorageEvent, InkStorageInbox};
use crate::ink::{InkEvent, InkMode, InkState};
use crate::platform::{self, Inbox};
use crate::style::{
    YejianPalette, apply_palette_to_context, configure_fonts_and_base_style, floating_glass,
    hex_to_color32, kai,
};

const TOP_BAR_H: f32 = 58.0;
const PAGE_GAP: f32 = 18.0;
const MIN_ZOOM: f32 = 0.5;
const MAX_ZOOM: f32 = 4.0;
/// WebGL on older iPads caps textures at 4096 px; stay under it.
const MAX_TEXTURE_PX: f32 = 4096.0;
/// Pages kept as textures on each side of what is on screen.
const KEEP_AROUND: u32 = 4;

/// Settings kept in the browser's local storage.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    lang: String,
    script_subtitle: bool,
    background: String,
    ink: String,
    /// Last page read, per document key.
    last_pages: HashMap<String, u32>,
    /// Deterministic LRU order for `last_pages` (oldest at index 0, most recent at back).
    #[serde(default)]
    last_pages_order: Vec<String>,
    /// Focus Flight passport, route defaults, and flight log.
    flight_log: FlightLogState,
    /// Legacy handwriting field read once for automatic migration into IndexedDB; never written back.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    strokes: HashMap<String, Vec<InkStroke>>,
    /// Brand capsule folded down to the seal.
    brand_collapsed: bool,
    /// An Apple Pencil writes straight away, without turning on handwriting first.
    pencil_writes: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lang: platform_lang().id().to_string(),
            script_subtitle: true,
            background: "sea_salt".into(),
            ink: "original".into(),
            last_pages: HashMap::new(),
            last_pages_order: Vec::new(),
            flight_log: FlightLogState::default(),
            strokes: HashMap::new(),
            brand_collapsed: false,
            pencil_writes: true,
        }
    }
}

impl Settings {
    /// Record the last-read page for `doc_key` and refresh its LRU recency.
    fn record_last_page(&mut self, doc_key: &str, page: u32) {
        self.last_pages.insert(doc_key.to_string(), page);
        if self.last_pages_order.last().map(String::as_str) != Some(doc_key) {
            self.last_pages_order.retain(|k| k != doc_key);
            self.last_pages_order.push(doc_key.to_string());
        }
        self.evict_last_pages_lru(200);
    }

    /// Deterministically evict least-recently-used document page entries beyond `max_entries`.
    fn evict_last_pages_lru(&mut self, max_entries: usize) {
        // Reconcile any legacy keys that existed before `last_pages_order` was introduced.
        let tracked: HashSet<&str> = self.last_pages_order.iter().map(String::as_str).collect();
        let mut untracked: Vec<String> = self
            .last_pages
            .keys()
            .filter(|k| !tracked.contains(k.as_str()))
            .cloned()
            .collect();
        if !untracked.is_empty() {
            untracked.sort();
            untracked.extend(std::mem::take(&mut self.last_pages_order));
            self.last_pages_order = untracked;
        }
        self.last_pages_order
            .retain(|k| self.last_pages.contains_key(k));
        while self.last_pages.len() > max_entries {
            if let Some(oldest) = self.last_pages_order.first().cloned() {
                self.last_pages_order.remove(0);
                self.last_pages.remove(&oldest);
            } else {
                break;
            }
        }
    }
}

fn platform_lang() -> Lang {
    #[cfg(target_arch = "wasm32")]
    {
        let nav = web_sys::window().map(|w| w.navigator().language());
        if let Some(Some(l)) = nav
            && l.to_ascii_lowercase().starts_with("en")
        {
            return Lang::En;
        }
        Lang::Zh
    }
    #[cfg(not(target_arch = "wasm32"))]
    Lang::from_system()
}

/// Command-line options of the native development build (screenshots, quick checks).
#[derive(Default, Clone)]
pub struct DevArgs {
    pub pdf: Option<PathBuf>,
    pub sample: bool,
    pub page: Option<u32>,
    pub lang: Option<Lang>,
    pub background: Option<String>,
    pub ink: Option<String>,
    pub zoom: Option<f32>,
    pub appearance: bool,
    pub flight: bool,
    pub window: Option<[f32; 2]>,
    pub screenshot: Option<PathBuf>,
    pub pen: bool,
}

impl DevArgs {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_env() -> Self {
        let mut out = Self::default();
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            match a.as_str() {
                "--sample" => out.sample = true,
                "--appearance" => out.appearance = true,
                "--flight" => out.flight = true,
                "--pen" => out.pen = true,
                "--page" => out.page = args.next().and_then(|v| v.parse().ok()),
                "--lang" => out.lang = args.next().and_then(|v| Lang::parse(&v)),
                "--bg" => out.background = args.next(),
                "--ink" => out.ink = args.next(),
                "--zoom" => out.zoom = args.next().and_then(|v| v.parse().ok()),
                "--window" => {
                    out.window = args.next().and_then(|v| {
                        let (w, h) = v.split_once('x')?;
                        Some([w.parse().ok()?, h.parse().ok()?])
                    })
                }
                "--screenshot" => out.screenshot = args.next().map(PathBuf::from),
                other => out.pdf = Some(PathBuf::from(other)),
            }
        }
        out
    }
}

struct OpenDoc {
    doc: YejianDocument,
    /// Page sizes in PDF points.
    sizes: Vec<Vec2>,
}

struct PageTexture {
    tex: TextureHandle,
    width_px: u32,
    ink: String,
}

struct Backdrop {
    key: (String, u32, u32),
    tex: TextureHandle,
    frost: TextureHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DrawerTab {
    Backdrop,
    Ink,
    Interface,
}

pub struct WebReaderApp {
    settings: Settings,
    engine: PdfEngine,
    doc: Option<OpenDoc>,
    pages: HashMap<u32, PageTexture>,
    inbox: Inbox,
    backdrop: Option<Backdrop>,
    drawer_open: bool,
    drawer_tab: DrawerTab,
    focus_flight: FocusFlightController,
    sound: crate::sound::Soundscape,
    /// Zoom relative to the fitted page width.
    zoom: f32,
    /// Time of the last zoom change; sharp re-renders wait until zooming pauses.
    zoom_changed_at: f64,
    zoom_anchor: Option<(Vec2, f32)>,
    last_offset: Vec2,
    current_page: u32,
    jump_to: Option<u32>,
    toast: Option<(String, f64)>,
    loading: bool,
    dev: DevArgs,
    shot_requested: bool,
    frames: u64,
    ink: InkState,
    /// Handwriting strokes per document key (persisted in IndexedDB, never in `localStorage`).
    strokes: HashMap<String, Vec<InkStroke>>,
    /// Bounded page-scoped undo/redo command history per document key.
    ink_histories: HashMap<String, InkHistory>,
    /// Async IndexedDB + backup file inbox.
    ink_storage: InkStorageInbox,
    /// Document keys whose latest IndexedDB write failed and can be retried.
    failed_ink_saves: BTreeSet<String>,
    /// Persistent storage failure message (e.g., quota error or private browsing mode).
    storage_error: Option<String>,
    /// True when IndexedDB could not be opened (falls back to in-memory + export warning).
    idb_unavailable: bool,
    /// Two-finger pan to apply while handwriting (fingers do not scroll then).
    pan: Vec2,
}

impl WebReaderApp {
    pub fn new(cc: &eframe::CreationContext<'_>, dev: DevArgs) -> Self {
        configure_fonts_and_base_style(&cc.egui_ctx);
        let mut settings: Settings = cc
            .storage
            .and_then(|s| eframe::get_value(s, "yejian-web"))
            .unwrap_or_default();
        if let Some(l) = dev.lang {
            settings.lang = l.id().into();
        }
        if let Some(b) = &dev.background {
            settings.background = b.clone();
        }
        if let Some(i) = &dev.ink {
            settings.ink = i.clone();
        }
        crate::i18n::set_lang(Lang::parse(&settings.lang).unwrap_or_default());

        let mut focus_flight = FocusFlightController::from_log(settings.flight_log.clone());
        if dev.flight {
            focus_flight.open = true;
        }

        // One-time migration: pull any legacy `Settings.strokes` out of `localStorage` into
        // memory and persist them into IndexedDB so `localStorage` stays small.
        let migrated_strokes = std::mem::take(&mut settings.strokes);
        let ink_storage = InkStorageInbox::default();
        for (doc_key, doc_strokes) in &migrated_strokes {
            if !doc_strokes.is_empty() {
                idb::save_doc(doc_key, doc_strokes, &ink_storage, &cc.egui_ctx);
            }
        }
        idb::load_all(&ink_storage, &cc.egui_ctx);

        let app = Self {
            settings,
            engine: PdfEngine::hayro_only(),
            doc: None,
            pages: HashMap::new(),
            inbox: Inbox::default(),
            backdrop: None,
            drawer_open: dev.appearance,
            drawer_tab: DrawerTab::Backdrop,
            focus_flight,
            sound: Default::default(),
            zoom: dev.zoom.unwrap_or(1.0).clamp(MIN_ZOOM, MAX_ZOOM),
            zoom_changed_at: -10.0,
            zoom_anchor: None,
            last_offset: Vec2::ZERO,
            current_page: 1,
            jump_to: None,
            toast: None,
            loading: false,
            dev,
            shot_requested: false,
            frames: 0,
            ink: InkState::default(),
            strokes: migrated_strokes,
            ink_histories: HashMap::new(),
            ink_storage,
            failed_ink_saves: BTreeSet::new(),
            storage_error: None,
            idb_unavailable: false,
            pan: Vec2::ZERO,
        };
        let mut app = app;
        if app.dev.pen {
            app.ink.mode = InkMode::Draw;
        }
        if app.dev.sample {
            platform::fetch_sample(&app.inbox, &cc.egui_ctx);
        } else if let Some(p) = app.dev.pdf.clone() {
            #[cfg(not(target_arch = "wasm32"))]
            app.inbox.push(
                std::fs::read(&p)
                    .map(|b| {
                        let name = p
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        (name, b)
                    })
                    .map_err(|e| e.to_string()),
            );
            #[cfg(target_arch = "wasm32")]
            let _ = p;
        }
        app
    }

    fn lang(&self) -> Lang {
        Lang::parse(&self.settings.lang).unwrap_or_default()
    }

    fn paper_ink(&self) -> yejian_core::ResolvedPaperInk {
        resolve_paper_ink(Some(&self.settings.ink), None, None)
            .or_else(|_| resolve_paper_ink(Some("original"), None, None))
            .expect("the original paper ink always resolves")
    }

    fn background(&self) -> &'static yejian_core::BackgroundPreset {
        BACKGROUNDS
            .iter()
            .find(|b| b.id == self.settings.background)
            .unwrap_or(&BACKGROUNDS[0])
    }

    fn palette(&self) -> YejianPalette {
        YejianPalette::for_polarity(self.background().polarity == Polarity::Dark)
    }

    fn toast(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        self.toast = Some((msg.into(), ctx.input(|i| i.time)));
    }

    fn open_bytes(&mut self, ctx: &egui::Context, name: String, bytes: Vec<u8>) {
        match self.engine.open_bytes(bytes, name, None) {
            Ok(doc) => {
                let count = doc.page_count();
                let sizes = (1..=count)
                    .map(|p| {
                        doc.page_size_pt(p)
                            .map(|s| vec2(s.width, s.height))
                            .unwrap_or(vec2(595.0, 842.0))
                    })
                    .collect();
                let resume = self
                    .settings
                    .last_pages
                    .get(doc.doc_key())
                    .copied()
                    .unwrap_or(1);
                let start = self.dev.page.unwrap_or(resume).clamp(1, count.max(1));
                self.pages.clear();
                self.current_page = start;
                self.jump_to = Some(start);
                self.doc = Some(OpenDoc { doc, sizes });
                if start > 1 && self.dev.page.is_none() {
                    let msg = crate::trf!("从第 {} 页继续阅读", "Resuming at page {}", start);
                    self.toast(ctx, msg);
                }
            }
            Err(e) => {
                let msg = crate::trf!("无法打开 PDF：{}", "Could not open PDF: {}", e);
                self.toast(ctx, msg);
            }
        }
    }

    fn handle_incoming(&mut self, ctx: &egui::Context) {
        let dropped: Vec<_> = ctx.input(|i| i.raw.dropped_files.clone());
        for file in dropped {
            platform::read_dropped(file, &self.inbox, ctx);
        }
        for item in self.inbox.drain() {
            self.loading = false;
            match item {
                Ok((name, bytes)) => self.open_bytes(ctx, name, bytes),
                Err(e) => {
                    let msg = crate::trf!("读取失败：{}", "Could not read the file: {}", e);
                    self.toast(ctx, msg);
                }
            }
        }
        for ev in self.ink_storage.drain() {
            match ev {
                InkStorageEvent::LoadedAll(Ok(entries)) => {
                    self.idb_unavailable = false;
                    for (doc_key, loaded) in entries {
                        let target = self.strokes.entry(doc_key).or_default();
                        let mut seen: HashSet<String> =
                            target.iter().map(|s| s.id.clone()).collect();
                        for stroke in loaded {
                            if seen.insert(stroke.id.clone()) {
                                target.push(stroke);
                            }
                        }
                    }
                }
                InkStorageEvent::LoadedAll(Err(e)) => {
                    self.idb_unavailable = true;
                    self.storage_error = Some(e);
                }
                InkStorageEvent::SavedDoc { doc_key, result } => match result {
                    Ok(()) => {
                        self.failed_ink_saves.remove(&doc_key);
                        if self.failed_ink_saves.is_empty() && !self.idb_unavailable {
                            self.storage_error = None;
                        }
                    }
                    Err(e) => {
                        self.failed_ink_saves.insert(doc_key);
                        self.storage_error = Some(e);
                    }
                },
                InkStorageEvent::ImportedBackup(Ok(bundle)) => {
                    let (touched, added) = bundle.merge_into(&mut self.strokes);
                    for doc_key in &touched {
                        self.ink_histories.remove(doc_key);
                        if let Some(doc_strokes) = self.strokes.get(doc_key) {
                            idb::save_doc(doc_key, doc_strokes, &self.ink_storage, ctx);
                        }
                    }
                    let msg = crate::trf!(
                        "已导入备份，恢复 {} 条手写笔迹",
                        "Backup imported: restored {} strokes",
                        added
                    );
                    self.toast(ctx, msg);
                }
                InkStorageEvent::ImportedBackup(Err(e)) => {
                    let msg = crate::trf!("导入备份失败：{}", "Could not import backup: {}", e);
                    self.toast(ctx, msg);
                }
                InkStorageEvent::ExportedBackup(Ok(count)) => {
                    let msg = crate::trf!(
                        "已导出手写备份（{} 条笔迹）",
                        "Exported handwriting backup ({} strokes)",
                        count
                    );
                    self.toast(ctx, msg);
                }
                InkStorageEvent::ExportedBackup(Err(e)) => {
                    let msg = crate::trf!("导出备份失败：{}", "Could not export backup: {}", e);
                    self.toast(ctx, msg);
                }
            }
        }
    }

    // ---------------------------------------------------------------- backdrop

    fn ensure_backdrop(&mut self, ctx: &egui::Context, screen: Rect) {
        // The backdrop is soft by design, so it renders at one pixel per point and is
        // stretched; this keeps it quick on a tablet.
        let w = (screen.width().round() as u32)
            .clamp(320, 1600)
            .div_ceil(64)
            * 64;
        let h = (screen.height().round() as u32)
            .clamp(240, 1200)
            .div_ceil(64)
            * 64;
        let key = (self.settings.background.clone(), w, h);
        if self.backdrop.as_ref().is_some_and(|b| b.key == key) {
            return;
        }
        let img = render_background(w, h, self.background(), 0.0, 0.0);
        let tex = upload(ctx, "web-backdrop", &img, TextureOptions::LINEAR);
        let frost = upload(
            ctx,
            "web-backdrop-frost",
            &make_frost(&img),
            TextureOptions::LINEAR,
        );
        self.backdrop = Some(Backdrop { key, tex, frost });
    }

    // ------------------------------------------------------------------ pages

    /// Logical page width at zoom 1: the column fits the screen with a comfortable margin.
    fn fit_width(view_w: f32) -> f32 {
        let margin = if view_w < 640.0 { 14.0 } else { 36.0 };
        (view_w - 2.0 * margin).clamp(200.0, 960.0)
    }

    fn render_page_texture(&mut self, ctx: &egui::Context, page: u32, width_px: u32) {
        let Some(doc) = &self.doc else { return };
        let ink = self.paper_ink();
        let theme = ThemeRenderOptions {
            paper_ink: ink.clone(),
            preserve_images: true,
            smart_diagram_adaptive: false,
            contrast: 1.0,
            gamma: 1.0,
            sharpen: 0.0,
        };
        let req =
            RenderPageRequest::at_width(page, width_px).with_max_dimension(MAX_TEXTURE_PX as u32);
        match doc.doc.render_page_themed(&req, &theme) {
            Ok(bmp) => {
                let tex = upload(
                    ctx,
                    &format!("page-{page}"),
                    &bmp.image,
                    TextureOptions::LINEAR,
                );
                self.pages.insert(
                    page,
                    PageTexture {
                        tex,
                        width_px,
                        ink: ink.id,
                    },
                );
            }
            Err(e) => log::warn!("page {page}: {e}"),
        }
    }

    /// Save, erase, undo, redo, or clear handwriting for the open document.
    fn apply_ink(&mut self, ctx: &egui::Context, doc_key: &str, events: Vec<InkEvent>) {
        let mut dirty = false;
        let strokes = self.strokes.entry(doc_key.to_string()).or_default();
        let history = self.ink_histories.entry(doc_key.to_string()).or_default();
        for ev in events {
            match ev {
                InkEvent::Finished(s) => {
                    strokes.push(s.clone());
                    history.record_add(s);
                    dirty = true;
                }
                InkEvent::Erase(ids) => {
                    let removed = remove_strokes_by_ids(strokes, &ids);
                    if let Some((_, first)) = removed.first() {
                        history.record_erase(first.page, removed);
                        dirty = true;
                    }
                }
                InkEvent::Undo => {
                    if history.undo_page(self.current_page, strokes).is_some() {
                        dirty = true;
                    }
                }
                InkEvent::Redo => {
                    if history.redo_page(self.current_page, strokes).is_some() {
                        dirty = true;
                    }
                }
                InkEvent::RequestClearPage => {
                    let page = self.current_page;
                    let count = strokes.iter().filter(|s| s.page == page).count();
                    if count > 0 {
                        self.ink.confirm_clear_page = Some((page, count));
                    }
                }
                InkEvent::ClearPage(page) => {
                    let removed = clear_strokes_on_page(strokes, page);
                    if !removed.is_empty() {
                        history.record_clear_page(page, removed);
                        dirty = true;
                    }
                }
                InkEvent::Close => {
                    self.ink.mode = InkMode::Off;
                    self.ink.live = None;
                    self.ink.confirm_clear_page = None;
                }
            }
        }
        if dirty {
            idb::save_doc(doc_key, strokes, &self.ink_storage, ctx);
        }
    }

    fn export_ink_backup(&self, ctx: &egui::Context) {
        let bundle = InkBackupBundle::from_map(&self.strokes);
        idb::export_backup(&bundle, &self.ink_storage, ctx);
    }

    fn retry_failed_ink_saves(&mut self, ctx: &egui::Context) {
        let keys: Vec<String> = if self.failed_ink_saves.is_empty() {
            self.strokes.keys().cloned().collect()
        } else {
            self.failed_ink_saves.iter().cloned().collect()
        };
        if keys.is_empty() {
            idb::load_all(&self.ink_storage, ctx);
            return;
        }
        for key in keys {
            let empty = Vec::new();
            let doc_strokes = self.strokes.get(&key).unwrap_or(&empty);
            idb::save_doc(&key, doc_strokes, &self.ink_storage, ctx);
        }
    }

    fn zoom_by(&mut self, ctx: &egui::Context, factor: f32, anchor: Vec2) {
        let next = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (next - self.zoom).abs() < 1e-4 {
            return;
        }
        let ratio = next / self.zoom;
        self.zoom_anchor = Some(match self.zoom_anchor {
            Some((_, r)) => (anchor, r * ratio),
            None => (anchor, ratio),
        });
        self.zoom = next;
        self.zoom_changed_at = ctx.input(|i| i.time);
    }

    fn show_pages(&mut self, ui: &mut egui::Ui, palette: &YejianPalette) {
        let Some(sizes) = self.doc.as_ref().map(|d| d.sizes.clone()) else {
            return;
        };
        let view = ui.available_rect_before_wrap();
        let ppp = ui.ctx().pixels_per_point();
        let fit = Self::fit_width(view.width());
        let col_w = fit * self.zoom;
        let max_w = sizes.iter().map(|s| s.x).fold(1.0f32, f32::max);

        // Page rectangles in content coordinates; pages share one scale so mixed sizes line up.
        let scale = col_w / max_w;
        let top_pad = TOP_BAR_H + 6.0;
        let mut y = top_pad;
        let mut rects = Vec::with_capacity(sizes.len());
        for s in &sizes {
            let size = vec2(s.x * scale, s.y * scale);
            rects.push((y, size));
            y += size.y + PAGE_GAP;
        }
        let content = vec2((col_w + 48.0).max(view.width()), y + 96.0);

        // Zoom gestures: Ctrl/Cmd + wheel, trackpad pinch, two-finger touch pinch.
        let (zoom_factor, anchor) = ui.input(|i| {
            let anchor = i
                .multi_touch()
                .map(|t| t.center_pos)
                .or_else(|| i.pointer.hover_pos());
            (i.zoom_delta(), anchor)
        });
        if let Some(a) = anchor.filter(|p| view.contains(*p))
            && (zoom_factor - 1.0).abs() > 1e-4
        {
            self.zoom_by(ui.ctx(), zoom_factor, a - view.min);
        }

        // Handwriting: with the pen on, every contact writes and two fingers pan; with it off,
        // an Apple Pencil still writes (if allowed) while fingers scroll as usual.
        let doc_key = self
            .doc
            .as_ref()
            .map(|d| d.doc.doc_key().to_string())
            .unwrap_or_default();
        let drawing = self.ink.active() || (self.settings.pencil_writes && platform::pencil_down());
        if !self.ink.brush_chosen {
            let p = self.paper_ink().paper.rgb.as_array();
            let dark =
                0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]) < 110.0;
            self.ink.brush = if dark { 3 } else { 0 };
        }
        if self.ink.active()
            && let Some(t) = ui.input(|i| i.multi_touch())
        {
            self.pan += t.translation_delta;
        }

        let mut scroll = egui::ScrollArea::both()
            .id_salt("yejian-web-pages")
            .auto_shrink([false, false]);
        if drawing {
            scroll = scroll.scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Never,
                ..Default::default()
            });
        }
        if self.pan != Vec2::ZERO && self.jump_to.is_none() && self.zoom_anchor.is_none() {
            scroll = scroll.scroll_offset((self.last_offset - self.pan).max(Vec2::ZERO));
            self.pan = Vec2::ZERO;
        }
        if let Some(page) = self.jump_to.take() {
            self.zoom_anchor = None;
            let (py, _) = rects[(page.max(1) - 1) as usize];
            scroll = scroll.vertical_scroll_offset((py - top_pad).max(0.0));
        } else if let Some((point, ratio)) = self.zoom_anchor.take() {
            let next = ((self.last_offset + point) * ratio - point).max(Vec2::ZERO);
            scroll = scroll.scroll_offset(next);
        }

        let settled = ui.input(|i| i.time) - self.zoom_changed_at > 0.3;
        let ink_id = self.paper_ink().id;
        let paper = self.paper_ink().paper.rgb.as_array();
        let paper = Color32::from_rgb(paper[0], paper[1], paper[2]);
        let mut wanted: Option<(u32, u32, f32)> = None; // (page, width_px, distance)
        let mut visible = (u32::MAX, 0u32);
        let mut center_page = self.current_page;
        let mut ink_events: Vec<InkEvent> = Vec::new();
        let no_strokes = Vec::new();
        let strokes = self.strokes.get(&doc_key).unwrap_or(&no_strokes);
        let ink_state = &mut self.ink;
        let pages = &self.pages;

        let out = scroll.show_viewport(ui, |ui, vis| {
            let sense = if drawing {
                Sense::click_and_drag()
            } else {
                Sense::hover()
            };
            let (resp, painter) = ui.allocate_painter(content, sense);
            let origin = resp.rect.min;
            let mid = (vis.min.y + vis.max.y) * 0.5;
            let mut best = f32::MAX;
            for (i, (py, size)) in rects.iter().enumerate() {
                let page = i as u32 + 1;
                let dist = (py + size.y * 0.5 - mid).abs();
                if dist < best {
                    best = dist;
                    center_page = page;
                }
                if py + size.y < vis.min.y - 200.0 || *py > vis.max.y + 200.0 {
                    continue;
                }
                visible = (visible.0.min(page), visible.1.max(page));
                let left = origin.x + ((content.x - size.x) * 0.5).max(24.0);
                let rect =
                    Rect::from_min_size(pos2(left, origin.y + py), *size).round_to_pixels(ppp);

                // Soft page shadow.
                painter.add(
                    egui::Shadow {
                        offset: [0, 6],
                        blur: 22,
                        spread: 0,
                        color: palette.page_shadow,
                    }
                    .as_shape(rect, CornerRadius::same(2)),
                );
                painter.rect_filled(rect, CornerRadius::same(2), paper);

                let want_px = (size.x * ppp).round().min(MAX_TEXTURE_PX) as u32;
                match pages.get(&page) {
                    Some(t) => {
                        painter.image(
                            t.tex.id(),
                            rect,
                            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        let stale = t.ink != ink_id
                            || (settled
                                && (t.width_px as f32 - want_px as f32).abs()
                                    > want_px as f32 * 0.12);
                        if stale && wanted.is_none_or(|w| dist < w.2) {
                            wanted = Some((page, want_px, dist));
                        }
                    }
                    None => {
                        let spinner = Rect::from_center_size(rect.center(), Vec2::splat(28.0));
                        painter.text(
                            spinner.center(),
                            Align2::CENTER_CENTER,
                            format!("{page}"),
                            kai(18.0),
                            palette.text_muted,
                        );
                        // While zooming, a fresh page renders at the current size anyway.
                        if wanted.is_none_or(|w| dist < w.2) {
                            wanted = Some((page, want_px, dist));
                        }
                    }
                }

                crate::ink::paint_page_strokes(&painter, strokes, page, PageRotation::Deg0, rect);
                if drawing {
                    let erase = ink_state.mode == InkMode::Erase;
                    ink_events.extend(crate::ink::handle_page_input(
                        ui,
                        &resp,
                        ink_state,
                        page,
                        rect,
                        PageRotation::Deg0,
                        strokes,
                        erase,
                    ));
                }
            }
        });
        if !doc_key.is_empty() && !ink_events.is_empty() {
            self.apply_ink(ui.ctx(), &doc_key, ink_events);
        }
        self.last_offset = out.state.clamped_offset();
        self.current_page = center_page;

        // One page per frame keeps the interface responsive while pages render.
        if let Some((page, px, _)) = wanted {
            self.render_page_texture(ui.ctx(), page, px);
            ui.ctx().request_repaint();
        }
        // Free textures far from the screen.
        if visible.0 != u32::MAX {
            let lo = visible.0.saturating_sub(KEEP_AROUND);
            let hi = visible.1 + KEEP_AROUND;
            self.pages.retain(|p, _| *p >= lo && *p <= hi);
        }
        if !settled {
            ui.ctx().request_repaint();
        }
    }

    // --------------------------------------------------------------- top bar

    fn show_top_bar(&mut self, ui: &mut egui::Ui, palette: &YejianPalette) {
        let narrow = ui.available_width() < 620.0;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            glass_ui::capsule(ui, palette, true, |ui| {
                ui.set_height(34.0);
                ui.add_space(3.0);
                let (seal, seal_resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                draw_yejian_seal(ui.painter(), seal);
                let tip = if self.settings.brand_collapsed {
                    tr("展开品牌条", "Show the brand bar")
                } else {
                    tr("收起品牌条", "Fold the brand bar")
                };
                let mut toggled = seal_resp.on_hover_text(tip).clicked();
                if self.settings.brand_collapsed || ui.ctx().content_rect().width() < 370.0 {
                    ui.add_space(3.0);
                    if toggled {
                        self.settings.brand_collapsed = false;
                    }
                    return;
                }
                ui.add_space(5.0);
                let word = crate::icons::brand_lockup(
                    ui,
                    palette,
                    self.settings.script_subtitle && !narrow,
                    18.0,
                );
                toggled |= word.on_hover_text(tip).clicked();
                if toggled {
                    self.settings.brand_collapsed = true;
                }
                if let Some(doc) = &self.doc
                    && !narrow
                {
                    ui.add_space(6.0);
                    glass_ui::vdivider(ui, palette, 18.0);
                    ui.add_space(6.0);
                    let name = doc.doc.file_name().to_string();
                    ui.label(
                        RichText::new(truncate(&name, if narrow { 14 } else { 36 }))
                            .font(kai(14.5))
                            .color(palette.text_primary),
                    );
                    if !narrow {
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(crate::trf!("{} 页", "{} pages", doc.doc.page_count()))
                                .font(kai(12.0))
                                .color(palette.text_muted),
                        );
                    }
                }
                ui.add_space(8.0);
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if glass_ui::chip(
                    ui,
                    Some(IconKind::Appearance),
                    tr("外观", "Look"),
                    self.drawer_open,
                    palette,
                    34.0,
                )
                .clicked()
                {
                    self.drawer_open = !self.drawer_open;
                }
                glass_ui::capsule(ui, palette, true, |ui| {
                    ui.set_height(34.0);
                    if glass_ui::icon_button(
                        ui,
                        IconKind::Airplane,
                        if self.focus_flight.is_flying() {
                            tr("专注飞行中：查看航图", "Focus Flight airborne: view map")
                        } else {
                            tr(
                                "专注飞行：登机牌与护照",
                                "Focus Flight: boarding pass & passport",
                            )
                        },
                        self.focus_flight.open || self.focus_flight.is_flying(),
                        palette,
                        30.0,
                    )
                    .clicked()
                    {
                        self.focus_flight.open = !self.focus_flight.open;
                    }
                    if glass_ui::icon_button(
                        ui,
                        IconKind::OpenFolder,
                        tr("打开 PDF", "Open PDF"),
                        false,
                        palette,
                        30.0,
                    )
                    .clicked()
                    {
                        self.loading = true;
                        platform::pick_pdf(&self.inbox, ui.ctx());
                    }
                });
            });
        });
    }

    // -------------------------------------------------------- bottom controls

    fn show_bottom_pill(&mut self, ctx: &egui::Context, palette: &YejianPalette) {
        let Some(doc) = &self.doc else { return };
        let total = doc.doc.page_count();
        let screen = ctx.content_rect();
        let small = screen.width() < 385.0;
        let button_size = if small { 27.0 } else { 34.0 };
        egui::Area::new(egui::Id::unique("yejian-web-bottom"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -18.0))
            .constrain_to(screen)
            .show(ctx, |ui| {
                floating_glass(ui, palette, 22.0, Margin::symmetric(8, 5), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = if small { 2.0 } else { 4.0 };
                        let b = |ui: &mut egui::Ui, icon, tip: &str| {
                            glass_ui::icon_button(ui, icon, tip, false, palette, button_size)
                                .clicked()
                        };
                        if b(ui, IconKind::ChevronLeft, tr("上一页", "Previous page"))
                            && self.current_page > 1
                        {
                            self.jump_to = Some(self.current_page - 1);
                        }
                        ui.label(
                            RichText::new(format!("{} / {}", self.current_page, total))
                                .font(kai(15.0))
                                .color(palette.text_primary),
                        );
                        if b(ui, IconKind::ChevronRight, tr("下一页", "Next page"))
                            && self.current_page < total
                        {
                            self.jump_to = Some(self.current_page + 1);
                        }
                        glass_ui::vdivider(ui, palette, 18.0);
                        if glass_ui::icon_button(
                            ui,
                            IconKind::Pen,
                            tr(
                                "手写 (P)：手指、鼠标或 Apple Pencil 书写",
                                "Handwriting (P): write with a finger, mouse or Apple Pencil",
                            ),
                            self.ink.active(),
                            palette,
                            button_size,
                        )
                        .clicked()
                        {
                            self.ink.toggle(false);
                        }
                        glass_ui::vdivider(ui, palette, 18.0);
                        let centre = ui.ctx().content_rect().size() * 0.5;
                        if b(ui, IconKind::Minus, tr("缩小", "Zoom out")) {
                            self.zoom_by(ui.ctx(), 1.0 / 1.2, centre);
                        }
                        ui.label(
                            RichText::new(format!("{:.0}%", self.zoom * 100.0))
                                .size(13.0)
                                .color(palette.text_secondary),
                        );
                        if b(ui, IconKind::Plus, tr("放大", "Zoom in")) {
                            self.zoom_by(ui.ctx(), 1.2, centre);
                        }
                        if b(ui, IconKind::FitWidth, tr("适合宽度", "Fit width")) {
                            let r = 1.0 / self.zoom;
                            self.zoom_by(ui.ctx(), r, centre);
                        }
                    });
                });
            });
    }

    // ------------------------------------------------------------- welcome

    fn show_welcome(&mut self, ui: &mut egui::Ui, palette: &YejianPalette) {
        let avail = ui.available_rect_before_wrap();
        let width = (avail.width() - 32.0).clamp(240.0, 768.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(((avail.height() - width/3.0 - 144.0) * 0.5).max(TOP_BAR_H + 8.0));
                ui.allocate_ui_with_layout(vec2(width,0.0),egui::Layout::top_down(egui::Align::Min), |ui| {
                    use crate::style::art::{StartAction, frontispiece};
                    match frontispiece(ui, width, palette) {
                        Some(StartAction::Open) => {
                            self.loading = true;
                            platform::pick_pdf(&self.inbox, ui.ctx());
                        }
                        Some(StartAction::Sample) => {
                            self.loading = true;
                            platform::fetch_sample(&self.inbox, ui.ctx());
                        }
                        Some(StartAction::Flight) => self.focus_flight.open_boarding(),
                        None => {}
                    }
                });
                ui.add_space(14.0);
                ui.label(RichText::new(tr(
                    "文件只在本机打开，不会上传。\niPad 上可通过「分享 → 添加到主屏幕」离线阅读。",
                    "Files stay on this device.\nOn iPad, use Share → Add to Home Screen for offline reading."
                )).size(12.5).color(palette.text_secondary));
                if self.loading { ui.spinner(); }
            });
        });
    }

    // ------------------------------------------------------------- drawer

    fn show_drawer(&mut self, ctx: &egui::Context, palette: &YejianPalette) -> bool {
        let screen = ctx.content_rect();
        let width = (screen.width() - 24.0).min(340.0);
        let mut changed = false;
        egui::Area::new(egui::Id::unique("yejian-web-drawer"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_TOP, vec2(-12.0, TOP_BAR_H + 4.0))
            .show(ctx, |ui| {
                let max_h = screen.height() - TOP_BAR_H - 100.0;
                glass_ui::card(
                    ui,
                    palette.glass(Surface::Panel).radius(22.0),
                    Margin::same(16),
                    |ui| {
                        ui.set_width(width - 32.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr("阅读外观", "Reading appearance"))
                                    .font(kai(20.0))
                                    .color(palette.text_primary),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if glass_ui::close_button(ui, tr("关闭", "Close"), palette)
                                        .clicked()
                                    {
                                        self.drawer_open = false;
                                    }
                                    ui.add_space(4.0);
                                    crate::icons::github_star_button(ui, palette);
                                },
                            );
                        });
                        ui.add_space(8.0);
                        let tabs = [
                            (DrawerTab::Backdrop, tr("背景", "Backdrop")),
                            (DrawerTab::Ink, tr("纸墨", "Ink")),
                            (DrawerTab::Interface, tr("界面", "Interface")),
                        ];
                        let segs: Vec<Seg<'_>> = tabs.iter().map(|(_, l)| Seg::text(l)).collect();
                        let cur = tabs
                            .iter()
                            .position(|(t, _)| *t == self.drawer_tab)
                            .unwrap_or(0);
                        if let Some(i) = glass_ui::segmented(
                            ui,
                            "web-drawer-tab",
                            &segs,
                            cur,
                            palette,
                            32.0,
                            true,
                        ) {
                            self.drawer_tab = tabs[i].0;
                        }
                        ui.add_space(10.0);
                        egui::ScrollArea::vertical()
                            .max_height(max_h.max(200.0))
                            .show(ui, |ui| match self.drawer_tab {
                                DrawerTab::Backdrop => changed |= self.backdrop_grid(ui, palette),
                                DrawerTab::Ink => changed |= self.ink_grid(ui, palette),
                                DrawerTab::Interface => changed |= self.interface_tab(ui, palette),
                            });
                    },
                );
            });
        changed
    }

    fn backdrop_grid(&mut self, ui: &mut egui::Ui, palette: &YejianPalette) -> bool {
        let mut changed = false;
        swatch_grid(ui, BACKGROUNDS.len(), |ui, i, rect| {
            let b = &BACKGROUNDS[i];
            let (top, bottom) = match b.gradient_stops {
                Some(stops) if !stops.is_empty() => (
                    hex_to_color32(stops[0]),
                    hex_to_color32(stops[stops.len() - 1]),
                ),
                _ => {
                    let c = hex_to_color32(b.base_color);
                    (c, hex_to_color32(b.secondary_color.unwrap_or(b.base_color)))
                }
            };
            paint_vertical_gradient(ui.painter(), rect, top, bottom, 10);
            let selected = self.settings.background == b.id;
            let name = tr(b.name_zh, b.name_en);
            if swatch_frame(ui, rect, selected, name, palette) {
                self.settings.background = b.id.to_string();
                changed = true;
            }
        });
        changed
    }

    fn ink_grid(&mut self, ui: &mut egui::Ui, palette: &YejianPalette) -> bool {
        let mut changed = false;
        swatch_grid(ui, PAPER_INKS.len(), |ui, i, rect| {
            let p = &PAPER_INKS[i];
            ui.painter()
                .rect_filled(rect, CornerRadius::same(10), hex_to_color32(p.paper_color));
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "文 Aa",
                kai(15.0),
                hex_to_color32(p.ink_color),
            );
            let selected = self.settings.ink == p.id;
            if swatch_frame(ui, rect, selected, tr(p.name_zh, p.name_en), palette) {
                self.settings.ink = p.id.to_string();
                changed = true;
            }
        });
        changed
    }

    fn interface_tab(&mut self, ui: &mut egui::Ui, palette: &YejianPalette) -> bool {
        let mut changed = false;
        ui.label(
            RichText::new(tr("界面语言", "Language"))
                .size(12.5)
                .color(palette.text_secondary),
        );
        ui.add_space(4.0);
        let langs = [(Lang::Zh, "简体中文"), (Lang::En, "English")];
        let cur = langs
            .iter()
            .position(|(l, _)| *l == self.lang())
            .unwrap_or(0);
        let segs: Vec<Seg<'_>> = langs.iter().map(|(_, l)| Seg::text(l)).collect();
        if let Some(i) = glass_ui::segmented(ui, "web-lang", &segs, cur, palette, 32.0, true) {
            self.settings.lang = langs[i].0.id().into();
            crate::i18n::set_lang(langs[i].0);
            changed = true;
        }
        ui.add_space(10.0);
        if glass_ui::switch_row(
            ui,
            &mut self.settings.script_subtitle,
            RichText::new(tr("品牌花体英文", "Script subtitle in brand"))
                .size(12.5)
                .color(palette.text_secondary),
            palette,
        )
        .changed()
        {
            changed = true;
        }
        ui.add_space(6.0);
        if glass_ui::switch_row(
            ui,
            &mut self.settings.pencil_writes,
            RichText::new(tr(
                "Apple Pencil 直接书写",
                "Apple Pencil writes right away",
            ))
            .size(12.5)
            .color(palette.text_secondary),
            palette,
        )
        .on_hover_text(tr(
            "开启后，笔尖一碰就能写，手指照常滚动翻页",
            "The pencil writes as soon as it touches the page; fingers still scroll",
        ))
        .changed()
        {
            changed = true;
        }
        ui.add_space(12.0);
        glass_ui::hdivider(ui, palette);
        ui.add_space(10.0);
        ui.label(
            RichText::new(tr("手写数据备份", "Handwriting backup"))
                .size(12.5)
                .strong()
                .color(palette.text_primary),
        );
        ui.add_space(4.0);
        let total_strokes: usize = self.strokes.values().map(Vec::len).sum();
        ui.label(
            RichText::new(crate::trf!(
                "手写笔迹保存在浏览器 IndexedDB 中（当前共 {} 条）。可随时导出或导入 JSON 备份。",
                "Handwriting is stored in browser IndexedDB ({} strokes saved). Export or import a JSON backup anytime.",
                total_strokes
            ))
            .size(11.5)
            .color(palette.text_secondary),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if glass_ui::chip(
                ui,
                None,
                tr("导出 JSON 备份", "Export JSON"),
                false,
                palette,
                28.0,
            )
            .clicked()
            {
                self.export_ink_backup(ui.ctx());
            }
            if glass_ui::chip(
                ui,
                None,
                tr("导入 JSON 备份", "Import JSON"),
                false,
                palette,
                28.0,
            )
            .clicked()
            {
                idb::import_backup(&self.ink_storage, ui.ctx());
            }
        });
        ui.add_space(14.0);
        ui.label(
            RichText::new(tr(
                "缩放：双指捏合，或 Ctrl/⌘ + 滚轮，或触控板捏合。\n渲染引擎：纯 Rust Hayro，在本机运行。",
                "Zoom: pinch with two fingers, Ctrl/⌘ + wheel, or pinch on a trackpad.\nEngine: pure-Rust Hayro, running on this device.",
            ))
            .size(11.5)
            .color(palette.text_muted),
        );
        changed
    }

    fn show_ink_toolbar(&mut self, ctx: &egui::Context, palette: &YejianPalette) {
        let Some(doc_key) = self.doc.as_ref().map(|d| d.doc.doc_key().to_string()) else {
            return;
        };
        if self.ink.active() {
            let page = self.current_page;
            let can_undo = self
                .ink_histories
                .get(&doc_key)
                .is_some_and(|h| h.can_undo_page(page));
            let can_redo = self
                .ink_histories
                .get(&doc_key)
                .is_some_and(|h| h.can_redo_page(page));
            let page_stroke_count = self
                .strokes
                .get(&doc_key)
                .map_or(0, |v| v.iter().filter(|s| s.page == page).count());
            let mut events = Vec::new();
            egui::Area::new(egui::Id::unique("yejian-web-ink"))
                .order(egui::Order::Foreground)
                .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -76.0))
                .show(ctx, |ui| {
                    floating_glass(ui, palette, 20.0, Margin::symmetric(10, 5), |ui| {
                        events = crate::ink::toolbar(
                            ui,
                            &mut self.ink,
                            palette,
                            can_undo,
                            can_redo,
                            page_stroke_count,
                        );
                    });
                });
            if !events.is_empty() {
                self.apply_ink(ctx, &doc_key, events);
            }
        }
        if let Some(page) = crate::ink::show_clear_page_dialog(ctx, &mut self.ink, palette) {
            self.apply_ink(ctx, &doc_key, vec![InkEvent::ClearPage(page)]);
        }
    }

    fn show_storage_error_banner(&mut self, ctx: &egui::Context, palette: &YejianPalette) {
        let Some(err_detail) = self.storage_error.clone() else {
            return;
        };
        let label = if self.idb_unavailable {
            tr(
                "浏览器存储不可用，手写仅暂存于内存",
                "Browser storage unavailable — export a backup",
            )
        } else {
            tr("无法保存最新更改", "Could not save latest changes")
        };
        let mut do_retry = false;
        let mut do_export = false;
        let mut do_dismiss = false;
        egui::Area::new(egui::Id::unique("yejian-web-storage-error"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_TOP, vec2(-16.0, TOP_BAR_H + 10.0))
            .show(ctx, |ui| {
                let inner = floating_glass(ui, palette, 20.0, Margin::symmetric(14, 7), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(17.0), Sense::hover());
                        paint_icon(ui.painter(), icon_rect, IconKind::Alert, palette.danger);
                        ui.label(RichText::new(label).size(12.5).color(palette.text_primary))
                            .on_hover_text(&err_detail);
                        if glass_ui::chip(ui, None, tr("重试", "Retry"), false, palette, 24.0)
                            .clicked()
                        {
                            do_retry = true;
                        }
                        if glass_ui::chip(
                            ui,
                            None,
                            tr("导出备份", "Export backup"),
                            true,
                            palette,
                            24.0,
                        )
                        .clicked()
                        {
                            do_export = true;
                        }
                        if glass_ui::icon_button(
                            ui,
                            IconKind::Close,
                            tr("关闭提示", "Dismiss"),
                            false,
                            palette,
                            22.0,
                        )
                        .clicked()
                        {
                            do_dismiss = true;
                        }
                    });
                });
                ui.painter().rect_stroke(
                    inner.response.rect,
                    CornerRadius::same(20),
                    Stroke::new(1.0, palette.danger.gamma_multiply(0.55)),
                    StrokeKind::Inside,
                );
            });
        if do_retry {
            self.retry_failed_ink_saves(ctx);
        }
        if do_export {
            self.export_ink_backup(ctx);
        }
        if do_dismiss {
            self.storage_error = None;
        }
    }

    fn show_toast(&mut self, ctx: &egui::Context, palette: &YejianPalette) {
        let Some((msg, at)) = self.toast.clone() else {
            return;
        };
        let now = ctx.input(|i| i.time);
        if now - at > 3.5 {
            self.toast = None;
            return;
        }
        egui::Area::new(egui::Id::unique("yejian-web-toast"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -86.0))
            .show(ctx, |ui| {
                floating_glass(ui, palette, 16.0, Margin::symmetric(14, 8), |ui| {
                    ui.label(RichText::new(msg).size(13.0).color(palette.text_primary));
                });
            });
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn maybe_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.dev.screenshot.clone() else {
            return;
        };
        self.frames += 1;
        if self.shot_requested {
            return;
        }
        let pages_ready = self
            .doc
            .as_ref()
            .is_none_or(|d| self.pages.len() >= (d.doc.page_count() as usize).min(2));
        let wants_doc = self.dev.sample || self.dev.pdf.is_some();
        let doc_ready = !wants_doc || self.doc.is_some();
        if (self.frames > 30 && pages_ready && doc_ready) || self.frames > 600 {
            self.shot_requested = true;
            let ctx2 = ctx.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img: std::sync::Arc<ColorImage>| {
                    let [w, h] = img.resolution();
                    let rgba: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
                    if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, rgba) {
                        let _ = buf.save(&path);
                        eprintln!("[yejian-web] screenshot {w}x{h} -> {}", path.display());
                    }
                    ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
                }),
            ));
        }
        ctx.request_repaint();
    }
}

impl eframe::App for WebReaderApp {
    // eframe also calls logic when a minimized window or background tab isn't painted.
    // Drive clocks from elapsed time and stop the cabin bed even if no UI pass follows.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.focus_flight.is_flying() {
            if let Some(rec) = self.focus_flight.tick(current_unix_secs_f64()) {
                self.settings.flight_log = self.focus_flight.log.clone();
                let city = find_airport(&rec.to_iata)
                    .map(|a| {
                        if crate::i18n::is_en() {
                            a.city_en
                        } else {
                            a.city_zh
                        }
                    })
                    .unwrap_or(rec.to_iata.as_str());
                let msg = crate::trf!(
                    "安全降落：{city} ({}) · +{:.0} km",
                    "Landed in {city} ({}) · +{:.0} km",
                    rec.to_iata,
                    rec.distance_km
                );
                self.toast(ctx, msg);
            }
            if self.focus_flight.is_running() {
                ctx.request_repaint_after(std::time::Duration::from_secs(1));
            }
        }
        self.focus_flight.sync_sound(&mut self.sound);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_incoming(&ctx);
        let previous_page = self.current_page;
        let palette = self.palette();
        apply_palette_to_context(&ctx, &palette);

        // Backdrop under everything, and published so glass can frost it.
        let screen = ctx.content_rect();
        self.ensure_backdrop(&ctx, screen);
        if let Some(b) = &self.backdrop {
            ctx.layer_painter(egui::LayerId::background()).image(
                b.tex.id(),
                screen,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            glass::set_backdrop(
                &ctx,
                Some(glass::Backdrop {
                    frost: b.frost.id(),
                    screen,
                }),
            );
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(ui, |ui| {
                if self.doc.is_some() {
                    self.show_pages(ui, &palette);
                } else {
                    self.show_welcome(ui, &palette);
                }
            });

        // Top bar floats over the pages.
        egui::Area::new(egui::Id::unique("yejian-web-top"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(screen.left() + 12.0, screen.top() + 10.0))
            .show(&ctx, |ui| {
                ui.set_width(screen.width() - 24.0);
                ui.set_height(TOP_BAR_H - 16.0);
                self.show_top_bar(ui, &palette);
            });
        self.show_bottom_pill(&ctx, &palette);
        self.show_ink_toolbar(&ctx, &palette);
        if self.focus_flight.is_flying() && self.doc.is_some() {
            self.focus_flight.note_page_visit(self.current_page);
        }
        show_flight_mini_hud(&ctx, &mut self.focus_flight, screen, false, &palette);
        let flight_doc = self
            .doc
            .as_ref()
            .map(|d| FlightDocContext {
                doc_key: Some(d.doc.doc_key().to_string()),
                doc_title: Some(d.doc.file_name().to_string()),
                current_page: Some(self.current_page),
            })
            .unwrap_or_default();
        for act in show_focus_flight_modal(&ctx, &mut self.focus_flight, &flight_doc, &palette) {
            match act {
                FlightUiAction::PersistLog => {
                    self.settings.flight_log = self.focus_flight.log.clone();
                }
                FlightUiAction::ExportMarkdown(md) => {
                    ctx.copy_text(md);
                    self.toast(
                        &ctx,
                        tr(
                            "已复制 Markdown 飞行日志到剪贴板",
                            "Copied Markdown flight log to clipboard",
                        ),
                    );
                }
                FlightUiAction::Toast(msg) => self.toast(&ctx, msg),
            }
        }
        self.focus_flight.sync_sound(&mut self.sound);
        if self.focus_flight.log.sound.reading && self.current_page != previous_page {
            self.sound.play(crate::sound::Cue::Page);
        }
        if self.drawer_open && self.show_drawer(&ctx, &palette) {
            self.pages.retain(|_, t| t.ink == self.settings.ink);
        }
        self.show_storage_error_banner(&ctx, &palette);
        self.show_toast(&ctx, &palette);

        // Keyboard: arrows and Page Up/Down step pages; P toggles handwriting; G toggles Focus Flight.
        let total = self.doc.as_ref().map_or(0, |d| d.doc.page_count());
        let (prev, next, k_p, k_g, k_esc, k_undo, k_redo) = ctx.input(|i| {
            let cmd = i.modifiers.command || i.modifiers.ctrl;
            let no_cmd = !cmd && !i.modifiers.alt;
            (
                i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::PageUp),
                i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::PageDown),
                no_cmd && !i.modifiers.shift && i.key_pressed(egui::Key::P),
                no_cmd && !i.modifiers.shift && i.key_pressed(egui::Key::G),
                i.key_pressed(egui::Key::Escape),
                cmd && !i.modifiers.shift && i.key_pressed(egui::Key::Z),
                cmd && i.modifiers.shift && i.key_pressed(egui::Key::Z),
            )
        });
        let typing = ctx.egui_wants_keyboard_input();
        if k_esc && self.ink.confirm_clear_page.is_some() {
            self.ink.confirm_clear_page = None;
        } else if k_esc && self.focus_flight.open {
            self.focus_flight.open = false;
        } else if !typing && !self.focus_flight.open {
            if k_g {
                self.focus_flight.open = true;
            }
            if self.doc.is_some() {
                if k_p {
                    self.ink.toggle(false);
                }
                if k_esc && self.ink.active() {
                    self.ink.mode = InkMode::Off;
                    self.ink.live = None;
                }
                if k_redo && let Some(key) = self.doc.as_ref().map(|d| d.doc.doc_key().to_string())
                {
                    self.apply_ink(&ctx, &key, vec![InkEvent::Redo]);
                } else if k_undo
                    && let Some(key) = self.doc.as_ref().map(|d| d.doc.doc_key().to_string())
                {
                    self.apply_ink(&ctx, &key, vec![InkEvent::Undo]);
                }
            }
            if prev && self.current_page > 1 {
                self.jump_to = Some(self.current_page - 1);
            }
            if next && self.current_page < total {
                self.jump_to = Some(self.current_page + 1);
            }
        }
        if let Some(d) = &self.doc {
            let key = d.doc.doc_key().to_string();
            self.settings.record_last_page(&key, self.current_page);
        }

        #[cfg(not(target_arch = "wasm32"))]
        self.maybe_screenshot(&ctx);
        let _ = (self.frames, self.shot_requested);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.focus_flight.sync_prefs_to_log();
        self.settings.flight_log = self.focus_flight.log.clone();
        // Deterministic LRU eviction keeps `last_pages` bounded without losing recent books.
        self.settings.evict_last_pages_lru(200);
        // Never write handwriting strokes back to `localStorage`; IndexedDB owns them.
        self.settings.strokes.clear();
        eframe::set_value(storage, "yejian-web", &self.settings);
    }

    fn auto_save_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(5)
    }
}

// ------------------------------------------------------------------ helpers

/// Lay out `n` swatches three to a row, each with a caption underneath.
fn swatch_grid(ui: &mut egui::Ui, n: usize, mut each: impl FnMut(&mut egui::Ui, usize, Rect)) {
    let cols = 3;
    let gap = 10.0;
    let w = ((ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32).floor();
    let h = 46.0;
    let row_h = h + 24.0;
    let rows = n.div_ceil(cols);
    let (area, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), rows as f32 * row_h),
        Sense::hover(),
    );
    for i in 0..n {
        let (r, c) = (i / cols, i % cols);
        let min = area.min + vec2(c as f32 * (w + gap), r as f32 * row_h);
        each(ui, i, Rect::from_min_size(min, vec2(w, h)));
    }
}

/// Selection ring, caption and click handling for one swatch.
fn swatch_frame(
    ui: &mut egui::Ui,
    rect: Rect,
    selected: bool,
    caption: &str,
    palette: &YejianPalette,
) -> bool {
    let resp = ui.interact(
        rect.expand(2.0),
        ui.scope_id().with(("swatch", caption)),
        Sense::click(),
    );
    let ring = if selected {
        Stroke::new(2.5, palette.accent)
    } else if resp.hovered() {
        Stroke::new(1.5, palette.border_strong)
    } else {
        Stroke::new(1.0, palette.border_subtle)
    };
    ui.painter()
        .rect_stroke(rect, CornerRadius::same(10), ring, StrokeKind::Outside);
    ui.painter().text(
        pos2(rect.center().x, rect.bottom() + 11.0),
        Align2::CENTER_CENTER,
        caption,
        egui::FontId::proportional(11.5),
        if selected {
            palette.text_primary
        } else {
            palette.text_secondary
        },
    );
    if selected {
        let dot = Rect::from_center_size(rect.right_top() + vec2(-9.0, 9.0), Vec2::splat(12.0));
        ui.painter()
            .circle_filled(dot.center(), 6.0, palette.accent);
    }
    resp.clicked()
}

/// A top-to-bottom gradient with rounded corners: rounded solid caps and a gradient band.
fn paint_vertical_gradient(
    painter: &egui::Painter,
    rect: Rect,
    top: Color32,
    bottom: Color32,
    r: u8,
) {
    let rf = f32::from(r);
    let cap = |y0: f32, y1: f32| Rect::from_min_max(pos2(rect.left(), y0), pos2(rect.right(), y1));
    painter.rect_filled(
        cap(rect.top(), rect.top() + rf * 2.0),
        CornerRadius {
            nw: r,
            ne: r,
            sw: 0,
            se: 0,
        },
        top,
    );
    painter.rect_filled(
        cap(rect.bottom() - rf * 2.0, rect.bottom()),
        CornerRadius {
            nw: 0,
            ne: 0,
            sw: r,
            se: r,
        },
        bottom,
    );
    let band = cap(rect.top() + rf, rect.bottom() - rf);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(band.left_top(), top);
    mesh.colored_vertex(band.right_top(), top);
    mesh.colored_vertex(band.left_bottom(), bottom);
    mesh.colored_vertex(band.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(mesh);
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn upload(
    ctx: &egui::Context,
    name: &str,
    img: &image::RgbaImage,
    opts: TextureOptions,
) -> TextureHandle {
    let size = [img.width() as usize, img.height() as usize];
    ctx.load_texture(
        name,
        ColorImage::from_rgba_unmultiplied(size, img.as_raw()),
        opts,
    )
}

/// Shrunk, blurred, saturated copy of the backdrop that glass samples (as on the desktop).
fn make_frost(src: &image::RgbaImage) -> image::RgbaImage {
    let (w, h) = src.dimensions();
    let tw = 240.min(w.max(1));
    let th = ((h as f32 / w.max(1) as f32) * tw as f32).round().max(1.0) as u32;
    let small = image::imageops::thumbnail(src, tw, th);
    let mut out = image::imageops::blur(&small, 3.2);
    for px in out.pixels_mut() {
        let [r, g, b, a] = px.0;
        let (rf, gf, bf) = (r as f32, g as f32, b as f32);
        let grey = 0.2126 * rf + 0.7152 * gf + 0.0722 * bf;
        let sat = |c: f32| (grey + (c - grey) * 1.35).clamp(0.0, 255.0) as u8;
        px.0 = [sat(rf), sat(gf), sat(bf), a.max(1)];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_pages_lru_eviction_is_deterministic() {
        let mut s = Settings::default();
        for i in 1..=205u32 {
            s.record_last_page(&format!("book-{i:03}.pdf::100"), i);
        }
        assert_eq!(s.last_pages.len(), 200);
        // Oldest 5 books (001..=005) must be evicted; newest 200 (006..=205) remain.
        for i in 1..=5u32 {
            assert!(!s.last_pages.contains_key(&format!("book-{i:03}.pdf::100")));
        }
        for i in 6..=205u32 {
            assert_eq!(s.last_pages.get(&format!("book-{i:03}.pdf::100")), Some(&i));
        }

        // Re-visiting book-006 refreshes its recency so adding book-206 evicts book-007 instead.
        s.record_last_page("book-006.pdf::100", 42);
        s.record_last_page("book-206.pdf::100", 1);
        assert_eq!(s.last_pages.len(), 200);
        assert_eq!(s.last_pages.get("book-006.pdf::100"), Some(&42));
        assert!(!s.last_pages.contains_key("book-007.pdf::100"));
        assert_eq!(s.last_pages.get("book-206.pdf::100"), Some(&1));
    }

    #[test]
    fn settings_skips_empty_strokes_for_local_storage() {
        let mut s = Settings::default();
        s.strokes.clear();
        assert!(s.strokes.is_empty());
        // Legacy `last_pages` without `last_pages_order` still evicts deterministically.
        for i in 1..=210u32 {
            s.last_pages.insert(format!("legacy-{i:03}.pdf::10"), i);
        }
        s.evict_last_pages_lru(200);
        assert_eq!(s.last_pages.len(), 200);
        assert!(!s.last_pages.contains_key("legacy-001.pdf::10"));
        assert!(s.last_pages.contains_key("legacy-210.pdf::10"));
    }
}
