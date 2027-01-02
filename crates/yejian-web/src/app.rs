//! The browser reader: a continuous page column with the desktop app's glass chrome.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Vec2, pos2, vec2,
};
use eframe::emath::GuiRounding as _;
use serde::{Deserialize, Serialize};
use yejian_core::{
    BACKGROUNDS, BookmarkEntry, DocumentNavState, FlightLogState, InkBackupBundle, InkHistory,
    InkStroke, OutlineNode, PAPER_INKS, PageRotation, PdfEngine, Polarity,
    RenderPageRequest, SearchOptions, ThemeRenderOptions, UiTone, YejianDocument, YejianError,
    clear_strokes_on_page, current_unix_secs_f64, find_airport, new_annotation_id, now_iso8601,
    remove_strokes_by_ids, render_background, resolve_paper_ink,
};

use crate::a11y::{
    A11yAction, A11yBridge, A11yDrawerTab, A11yFlightTab, A11yGardenTab, A11yNavTab, A11ySnapshot,
    BadgeSnapshot, BookmarkItemSnapshot, BookmarkUndoSnapshot, ClearPageConfirmSnapshot,
    FailedPageSnapshot, FlightLandedSnapshot, FlightModalSnapshot, FlightPassportSnapshot,
    FlightRecordSnapshot, FlightSoundSnapshot, GardenSnapshot, InkToolbarSnapshot, NavSnapshot,
    OutlineItemSnapshot, PageTextSection, PasswordModalSnapshot, PetControl, PetSnapshot,
    SearchHitSnapshot, SearchSnapshot, StatusAnnouncement, StorageErrorSnapshot,
    format_search_completed_announcement, format_search_hit_announcement, normalize_page_text,
};
use crate::flight::{
    FlightDocContext, FlightModalTab, FlightUiAction, FocusFlightController, show_flight_mini_hud,
    show_focus_flight_modal,
};
use crate::glass::{self, Surface};
use crate::glass_ui::{self, Seg};
use crate::i18n::{Lang, tr};
use crate::icons::{IconKind, draw_yejian_seal, paint_icon};
use crate::idb::{self, InkStorageEvent, InkStorageInbox};
use crate::ink::{InkEvent, InkMode, InkPageIndex, InkState};
use crate::platform::{self, Inbox, Incoming};
use crate::shared_ui::{
    self, PasswordPromptAction, StorageErrorBannerAction, truncate_label, upload_rgba_texture,
};
use crate::style::{
    YejianPalette, apply_palette_to_context, color32_to_hex, configure_fonts_and_base_style,
    floating_glass, hex_to_color32, kai,
};

const PET_KEY: &str = "yejian-pet";
const TOP_BAR_H: f32 = 58.0;
const MIN_ZOOM: f32 = 0.5;
const MAX_ZOOM: f32 = 4.0;
const MIN_UI_SCALE: f32 = 1.0;
const MAX_UI_SCALE: f32 = 2.0;
const UI_SCALE_OPTIONS: [(f32, &str); 4] = [
    (1.0, "100%"),
    (1.25, "125%"),
    (1.5, "150%"),
    (2.0, "200%"),
];
/// WebGL on older iPads caps textures at 4096 px; stay under it.
const MAX_TEXTURE_PX: f32 = 4096.0;
/// Pages kept as textures on each side of what is on screen.
const KEEP_AROUND: u32 = 4;
/// Target for retained RGBA textures. Never evict visible or overscan pages to meet it.
const TEXTURE_BUDGET: usize = 128 << 20;
/// Maximum automatic render attempts per page before showing an inline recovery card.
const MAX_PAGE_RENDER_ATTEMPTS: u8 = 2;
/// Minimum vertical gap between a toast and the floating chrome beneath it (>= 12 px).
const TOAST_GAP: f32 = 16.0;
const TOAST_MIN_BOTTOM_MARGIN: f32 = 18.0;
const TOAST_ESTIMATED_HEIGHT: f32 = 38.0;
const UNDO_TOAST_LIFETIME_SECS: f64 = 8.0;

#[derive(Clone, Debug, PartialEq)]
struct PendingBookmarkUndo {
    doc_key: String,
    entry: BookmarkEntry,
    deleted_at: f64,
}
/// Debounce window before coalesced handwriting edits are serialized and written to IndexedDB.
const INK_SAVE_DEBOUNCE_SECS: f64 = 0.4;
/// Pages scanned per animation frame during full-text search so WASM stays responsive.
const SEARCH_PAGES_PER_FRAME: u32 = 16;
const SEARCH_MAX_MATCHES: usize = 200;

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
    /// Interface chrome zoom factor (`1.0..=2.0`), independent of PDF page zoom.
    ui_scale: f32,
    /// Allow bare single-key shortcuts (P for handwriting, G for Focus Flight).
    /// When false, Alt+Shift+P and Alt+Shift+G still work.
    single_key_shortcuts: bool,
    /// Custom paper color hex (used when `ink == "custom"`).
    custom_paper_hex: String,
    /// Custom ink color hex (used when `ink == "custom"`).
    custom_ink_hex: String,
    /// Smart Image Preservation: keep embedded photos/figures in original colors.
    preserve_images: bool,
    /// Soften white chart backgrounds into dark paper while preserving colored data lines.
    smart_diagram_adaptive: bool,
    /// Tonal contrast multiplier (`0.7..=1.5`).
    contrast: f32,
    /// Gamma curve (`0.7..=1.4`).
    gamma: f32,
    /// Edge sharpen strength (`0.0..=1.0`).
    sharpen: f32,
    /// Floating glass UI tone (`Auto`, `Light`, `Dark`).
    ui_tone: UiTone,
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
            ui_scale: MIN_UI_SCALE,
            single_key_shortcuts: true,
            custom_paper_hex: "#FAF3E0".into(),
            custom_ink_hex: "#2B2118".into(),
            preserve_images: true,
            smart_diagram_adaptive: false,
            contrast: 1.0,
            gamma: 1.0,
            sharpen: 0.0,
            ui_tone: UiTone::Auto,
        }
    }
}

fn clamp_ui_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(MIN_UI_SCALE, MAX_UI_SCALE)
    } else {
        MIN_UI_SCALE
    }
}

fn drawer_scroll_max_height(screen_height: f32) -> f32 {
    // Reserve space for the top bar, drawer header, segmented tabs, sticky footer, and bottom margin
    // so controls stay visible and scrollable even at 200% UI scale.
    let available = (screen_height - TOP_BAR_H - 196.0).max(0.0);
    available.clamp(70.0_f32.min(available), (screen_height - TOP_BAR_H - 64.0).max(0.0))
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
    pub ui_scale: Option<f32>,
    pub appearance: bool,
    pub interface: bool,
    pub flight: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub window: Option<[f32; 2]>,
    #[cfg(not(target_arch = "wasm32"))]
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
                "--interface" => {
                    out.appearance = true;
                    out.interface = true;
                }
                "--flight" => out.flight = true,
                "--pen" => out.pen = true,
                "--page" => out.page = args.next().and_then(|v| v.parse().ok()),
                "--lang" => out.lang = args.next().and_then(|v| Lang::parse(&v)),
                "--bg" => out.background = args.next(),
                "--ink" => out.ink = args.next(),
                "--zoom" => out.zoom = args.next().and_then(|v| v.parse().ok()),
                "--ui-scale" => out.ui_scale = args.next().and_then(|v| v.parse().ok()),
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
    layout: crate::layout::PageIndex,
    /// Extracted PDF outline (table of contents).
    outline: Vec<OutlineNode>,
    /// Shared original file bytes (same `Arc` passed to `HayroDocument`) for fast vector PDF export.
    raw_bytes: Arc<Vec<u8>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WebPrintTarget {
    BrowserPrint,
    SavePdf,
}

/// Incremental per-frame print / print-PDF preparation state so WASM never freezes the UI.
struct WebPrintJob {
    target: WebPrintTarget,
    options: yejian_core::PrintOptions,
    pages: Vec<u32>,
    next_idx: usize,
    dpi: u32,
    rendered_pngs: Vec<(Vec<u8>, f32, f32)>,
    rendered_pages: Vec<yejian_core::RenderedPrintPage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ThemeRenderKey {
    ink_id: String,
    paper_hex: String,
    ink_hex: String,
    preserve_images: bool,
    smart_diagram_adaptive: bool,
    contrast_bits: u32,
    gamma_bits: u32,
    sharpen_bits: u32,
}

impl ThemeRenderKey {
    fn from_options(opts: &ThemeRenderOptions) -> Self {
        Self {
            ink_id: opts.paper_ink.id.clone(),
            paper_hex: opts.paper_ink.paper.hex.clone(),
            ink_hex: opts.paper_ink.ink.hex.clone(),
            preserve_images: opts.preserve_images,
            smart_diagram_adaptive: opts.smart_diagram_adaptive,
            contrast_bits: opts.contrast.to_bits(),
            gamma_bits: opts.gamma.to_bits(),
            sharpen_bits: opts.sharpen.to_bits(),
        }
    }
}

struct PageTexture {
    tex: TextureHandle,
    width_px: u32,
    bytes: usize,
    theme_key: ThemeRenderKey,
    rotation: PageRotation,
}

enum PageRenderState {
    Pending { attempts: u8 },
    Ready(PageTexture),
    Failed { attempts: u8, error: String },
}

impl PageRenderState {
    fn record_failure(prev: Option<&Self>, error: String) -> (Self, bool) {
        let prev_attempts = match prev {
            Some(Self::Pending { attempts }) => *attempts,
            Some(Self::Failed { attempts, .. }) => *attempts,
            _ => 0,
        };
        let attempts = prev_attempts.saturating_add(1);
        if attempts >= MAX_PAGE_RENDER_ATTEMPTS {
            let already_failed = matches!(prev, Some(Self::Failed { .. }));
            (Self::Failed { attempts, error }, !already_failed)
        } else {
            (Self::Pending { attempts }, false)
        }
    }
}

/// Transient in-memory state for unlocking an encrypted PDF (never persisted to storage).
struct WebPasswordModal {
    name: String,
    bytes: Arc<Vec<u8>>,
    password_input: String,
    error_message: Option<String>,
    focus_requested: bool,
}

/// Active floating HUD geometry collected during a frame so toasts never collide with chrome.
#[derive(Debug, Clone, Copy)]
struct ActiveHudChrome {
    screen: Rect,
    top_bar_bottom: f32,
    bottom_pill: Option<Rect>,
    ink_toolbar: Option<Rect>,
    flight_hud: Option<Rect>,
    drawer: Option<Rect>,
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
    Clarity,
    Interface,
}

impl From<DrawerTab> for A11yDrawerTab {
    fn from(tab: DrawerTab) -> Self {
        match tab {
            DrawerTab::Backdrop => Self::Backdrop,
            DrawerTab::Ink => Self::Ink,
            DrawerTab::Clarity => Self::Clarity,
            DrawerTab::Interface => Self::Interface,
        }
    }
}

impl From<A11yDrawerTab> for DrawerTab {
    fn from(tab: A11yDrawerTab) -> Self {
        match tab {
            A11yDrawerTab::Backdrop => Self::Backdrop,
            A11yDrawerTab::Ink => Self::Ink,
            A11yDrawerTab::Clarity => Self::Clarity,
            A11yDrawerTab::Interface => Self::Interface,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NavTab {
    Outline,
    Bookmarks,
}

impl From<NavTab> for A11yNavTab {
    fn from(tab: NavTab) -> Self {
        match tab {
            NavTab::Outline => Self::Outline,
            NavTab::Bookmarks => Self::Bookmarks,
        }
    }
}

impl From<A11yNavTab> for NavTab {
    fn from(tab: A11yNavTab) -> Self {
        match tab {
            A11yNavTab::Outline => Self::Outline,
            A11yNavTab::Bookmarks => Self::Bookmarks,
        }
    }
}

use yejian_core::search::{ReaderHit as WebSearchHit, ReaderSearch};

#[derive(Clone, Debug)]
struct WebSearchState {
    open: bool,
    query: String,
    last_executed_query: String,
    case_sensitive: bool,
    regex: bool,
    focus_requested: bool,
    show_snippets: bool,
    request_id: u64,
    total_matches: usize,
    searched_pages: u32,
    total_pages: u32,
    completed: bool,
    flat_hits: Vec<WebSearchHit>,
    active_hit_idx: usize,
    error: Option<String>,
    active_job: Option<ReaderSearch>,
}

impl Default for WebSearchState {
    fn default() -> Self {
        Self {
            open: false,
            query: String::new(),
            last_executed_query: String::new(),
            case_sensitive: false,
            regex: false,
            focus_requested: false,
            show_snippets: true,
            request_id: 0,
            total_matches: 0,
            searched_pages: 0,
            total_pages: 0,
            completed: false,
            flat_hits: Vec::new(),
            active_hit_idx: 0,
            error: None,
            active_job: None,
        }
    }
}

impl WebSearchState {
    fn clear_results(&mut self) {
        self.total_matches = 0;
        self.searched_pages = 0;
        self.total_pages = 0;
        self.completed = false;
        self.flat_hits.clear();
        self.active_hit_idx = 0;
        self.error = None;
        self.active_job = None;
    }

    fn close(&mut self) {
        self.open = false;
        self.focus_requested = false;
        if self.is_searching() {
            self.clear_results();
        }
    }

    fn toggle(&mut self) {
        if self.open {
            self.close();
        } else {
            self.open = true;
            self.focus_requested = true;
        }
    }

    fn is_searching(&self) -> bool {
        self.active_job.is_some()
    }

    fn active_hit(&self) -> Option<&WebSearchHit> {
        self.flat_hits.get(self.active_hit_idx)
    }
}

impl From<FlightModalTab> for A11yFlightTab {
    fn from(tab: FlightModalTab) -> Self {
        match tab {
            FlightModalTab::Flight => Self::Flight,
            FlightModalTab::Passport => Self::Passport,
            FlightModalTab::Log => Self::Log,
            FlightModalTab::Sound => Self::Sound,
        }
    }
}

impl From<A11yFlightTab> for FlightModalTab {
    fn from(tab: A11yFlightTab) -> Self {
        match tab {
            A11yFlightTab::Flight => Self::Flight,
            A11yFlightTab::Passport => Self::Passport,
            A11yFlightTab::Log => Self::Log,
            A11yFlightTab::Sound => Self::Sound,
        }
    }
}

pub struct WebReaderApp {
    settings: Settings,
    garden: crate::pet::Garden,
    engine: PdfEngine,
    doc: Option<OpenDoc>,
    pages: HashMap<u32, PageRenderState>,
    page_texts: HashMap<u32, String>,
    visible_pages: (u32, u32),
    inbox: Inbox,
    a11y: A11yBridge,
    last_a11y_fingerprint: Option<u64>,
    backdrop: Option<Backdrop>,
    drawer_open: bool,
    drawer_tab: DrawerTab,
    nav_drawer_open: bool,
    nav_tab: NavTab,
    outline_expanded: HashSet<String>,
    search: WebSearchState,
    /// Per-document bookmarks and page rotation (persisted in IndexedDB `doc_nav` store).
    doc_nav: HashMap<String, DocumentNavState>,
    editing_bookmark_id: Option<String>,
    editing_bookmark_title_draft: String,
    editing_bookmark_focus_requested: bool,
    pending_bookmark_undo: Option<PendingBookmarkUndo>,
    focus_flight: FocusFlightController,
    sound: crate::sound::Soundscape,
    /// Zoom relative to the fitted page width.
    zoom: f32,
    /// Time of the last zoom change; sharp re-renders wait until zooming pauses.
    zoom_changed_at: f64,
    zoom_anchor: Option<(Vec2, f32)>,
    last_offset: Vec2,
    /// Last viewport and page-column width. Fit-width changes are zooms too.
    previous_view: Option<(Vec2, f32)>,
    current_page: u32,
    jump_to: Option<u32>,
    page_jump_editing: bool,
    page_jump_buf: String,
    page_jump_focus_requested: bool,
    toast: Option<(String, f64, bool)>,
    password_modal: Option<WebPasswordModal>,
    print_modal: crate::print_ui::PrintModalState,
    print_job: Option<WebPrintJob>,
    print_error: Arc<Mutex<Option<String>>>,
    loading: bool,
    loading_status: Option<String>,
    pending_open: VecDeque<(String, Vec<u8>)>,
    pending_reads: usize,
    status_announcement: StatusAnnouncement,
    dev: DevArgs,
    shot_requested: bool,
    frames: u64,
    ink: InkState,
    /// Per-page index of the active document's handwriting strokes.
    ink_index: InkPageIndex,
    /// Document key that `ink_index` was built for.
    ink_index_doc_key: String,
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
    /// Context handle used to dispatch IndexedDB flushes from lifecycle hooks without a `Ui`.
    egui_ctx: egui::Context,
    /// Pending debounced IndexedDB save deadlines (`doc_key -> egui input time in seconds`).
    dirty_ink_deadlines: BTreeMap<String, f64>,
    /// Snapshot of currently dirty documents shared with `pagehide`/`beforeunload` listeners.
    #[cfg(target_arch = "wasm32")]
    pending_pagehide_ink: Arc<Mutex<HashMap<String, Vec<InkStroke>>>>,
    /// Browser lifecycle listeners removed on drop.
    #[cfg(target_arch = "wasm32")]
    lifecycle_listeners: Vec<LifecycleListener>,
}

#[cfg(target_arch = "wasm32")]
type LifecycleListener = (
    &'static str,
    wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
);

#[cfg(target_arch = "wasm32")]
impl Drop for WebReaderApp {
    fn drop(&mut self) {
        if let Some(window) = web_sys::window() {
            for (event_name, cb) in self.lifecycle_listeners.drain(..) {
                let _ = window.remove_event_listener_with_callback(
                    event_name,
                    wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                );
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn register_ink_flush_listeners(
    pending: &Arc<Mutex<HashMap<String, Vec<InkStroke>>>>,
    ink_storage: &InkStorageInbox,
    ctx: &egui::Context,
) -> Vec<LifecycleListener> {
    let Some(window) = web_sys::window() else {
        return Vec::new();
    };
    // iPadOS can end a page in the background without `pagehide`, so save when it is hidden too.
    const EVENTS: [&str; 3] = ["pagehide", "beforeunload", "visibilitychange"];
    let mut listeners = Vec::with_capacity(EVENTS.len());
    for event_name in EVENTS {
        let pending = Arc::clone(pending);
        let ink_storage = ink_storage.clone();
        let ctx = ctx.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
            let docs = pending
                .lock()
                .map(|mut map| std::mem::take(&mut *map))
                .unwrap_or_default();
            for (doc_key, strokes) in docs {
                idb::save_doc(&doc_key, &strokes, &ink_storage, &ctx);
            }
        });
        let _ = window.add_event_listener_with_callback(
            event_name,
            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
        );
        listeners.push((event_name, cb));
    }
    listeners
}

fn wardrobe_label(pet: &yejian_core::pet::Pet, outfit: yejian_core::pet::Outfit) -> String {
    let name = outfit.name(crate::i18n::is_en());
    let price = outfit.price();
    if price > 0 && !pet.can_wear(outfit) {
        crate::trf!("预览{name}，{price} 露珠", "Preview {name}, {price} dew")
    } else {
        name.to_owned()
    }
}

fn decor_label(pet: &yejian_core::pet::Pet, decor: yejian_core::pet::Decor) -> String {
    let name = decor.name(crate::i18n::is_en());
    let price = decor.price();
    if pet.life.decor.contains(&decor) {
        name.to_owned()
    } else {
        crate::trf!("预览{name}，{price} 露珠", "Preview {name}, {price} dew")
    }
}

impl WebReaderApp {
    pub fn new(cc: &eframe::CreationContext<'_>, dev: DevArgs, a11y: A11yBridge) -> Self {
        configure_fonts_and_base_style(&cc.egui_ctx);
        a11y.bind_context(cc.egui_ctx.clone());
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
        if let Some(s) = dev.ui_scale {
            settings.ui_scale = s;
        }
        settings.ui_scale = clamp_ui_scale(settings.ui_scale);
        cc.egui_ctx.set_zoom_factor(settings.ui_scale);
        let lang = Lang::parse(&settings.lang).unwrap_or_default();
        crate::i18n::set_lang(lang);
        platform::sync_document_lang(lang);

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
        idb::load_all_nav(&ink_storage, &cc.egui_ctx);

        let home = cc
            .storage
            .and_then(|s| eframe::get_value::<yejian_core::pet::Home>(s, PET_KEY))
            .unwrap_or_default()
            .checked();
        #[cfg(target_arch = "wasm32")]
        let pending_pagehide_ink = Arc::new(Mutex::new(HashMap::new()));
        #[cfg(target_arch = "wasm32")]
        let lifecycle_listeners =
            register_ink_flush_listeners(&pending_pagehide_ink, &ink_storage, &cc.egui_ctx);

        let app = Self {
            settings,
            garden: crate::pet::Garden::new(home),
            engine: PdfEngine::hayro_only(),
            doc: None,
            pages: HashMap::new(),
            page_texts: HashMap::new(),
            visible_pages: (1, 1),
            inbox: Inbox::default(),
            a11y,
            last_a11y_fingerprint: None,
            backdrop: None,
            drawer_open: dev.appearance,
            drawer_tab: if dev.interface {
                DrawerTab::Interface
            } else {
                DrawerTab::Backdrop
            },
            nav_drawer_open: false,
            nav_tab: NavTab::Outline,
            outline_expanded: HashSet::new(),
            search: WebSearchState::default(),
            doc_nav: HashMap::new(),
            editing_bookmark_id: None,
            editing_bookmark_title_draft: String::new(),
            editing_bookmark_focus_requested: false,
            pending_bookmark_undo: None,
            focus_flight,
            sound: Default::default(),
            zoom: dev.zoom.unwrap_or(1.0).clamp(MIN_ZOOM, MAX_ZOOM),
            zoom_changed_at: -10.0,
            zoom_anchor: None,
            last_offset: Vec2::ZERO,
            previous_view: None,
            current_page: 1,
            jump_to: None,
            page_jump_editing: false,
            page_jump_buf: String::new(),
            page_jump_focus_requested: false,
            toast: None,
            password_modal: None,
            print_modal: crate::print_ui::PrintModalState::default(),
            print_job: None,
            print_error: Arc::new(Mutex::new(None)),
            loading: false,
            loading_status: None,
            pending_open: VecDeque::new(),
            pending_reads: 0,
            status_announcement: StatusAnnouncement::default(),
            dev,
            shot_requested: false,
            frames: 0,
            ink: InkState::default(),
            ink_index: InkPageIndex::default(),
            ink_index_doc_key: String::new(),
            strokes: migrated_strokes,
            ink_histories: HashMap::new(),
            ink_storage,
            failed_ink_saves: BTreeSet::new(),
            storage_error: None,
            idb_unavailable: false,
            pan: Vec2::ZERO,
            egui_ctx: cc.egui_ctx.clone(),
            dirty_ink_deadlines: BTreeMap::new(),
            #[cfg(target_arch = "wasm32")]
            pending_pagehide_ink,
            #[cfg(target_arch = "wasm32")]
            lifecycle_listeners,
        };
        let mut app = app;
        if app.dev.pen {
            app.ink.mode = InkMode::Draw;
        }
        if app.dev.sample {
            app.pending_reads += 1;
            app.start_loading(tr("正在打开…", "Opening…"));
            platform::fetch_sample(&app.inbox, &cc.egui_ctx);
        } else if let Some(p) = app.dev.pdf.clone() {
            #[cfg(not(target_arch = "wasm32"))]
            app.inbox.push(match std::fs::read(&p) {
                Ok(bytes) => {
                    let name = p
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    Incoming::Loaded { name, bytes }
                }
                Err(e) => Incoming::Error(e.to_string()),
            });
            #[cfg(target_arch = "wasm32")]
            let _ = p;
        }
        app
    }

    fn lang(&self) -> Lang {
        Lang::parse(&self.settings.lang).unwrap_or_default()
    }

    fn paper_ink(&self) -> yejian_core::ResolvedPaperInk {
        let (custom_paper, custom_ink) = if self.settings.ink == "custom" {
            (
                Some(self.settings.custom_paper_hex.as_str()),
                Some(self.settings.custom_ink_hex.as_str()),
            )
        } else {
            (None, None)
        };
        resolve_paper_ink(Some(&self.settings.ink), custom_paper, custom_ink)
            .or_else(|_| resolve_paper_ink(Some("original"), None, None))
            .expect("the original paper ink always resolves")
    }

    fn theme_render_options(&self) -> ThemeRenderOptions {
        ThemeRenderOptions {
            paper_ink: self.paper_ink(),
            preserve_images: self.settings.preserve_images,
            smart_diagram_adaptive: self.settings.smart_diagram_adaptive,
            contrast: self.settings.contrast,
            gamma: self.settings.gamma,
            sharpen: self.settings.sharpen,
        }
        .clamped()
    }

    fn theme_render_key(&self) -> ThemeRenderKey {
        ThemeRenderKey::from_options(&self.theme_render_options())
    }

    fn reset_clarity(&mut self) {
        self.settings.contrast = 1.;
        self.settings.gamma = 1.;
        self.settings.sharpen = 0.;
    }

    fn reset_appearance_to_defaults(&mut self) {
        let defaults = Settings::default();
        self.settings.background = defaults.background;
        self.settings.ink = defaults.ink;
        self.settings.custom_paper_hex = defaults.custom_paper_hex;
        self.settings.custom_ink_hex = defaults.custom_ink_hex;
        self.settings.preserve_images = defaults.preserve_images;
        self.settings.smart_diagram_adaptive = defaults.smart_diagram_adaptive;
        self.settings.contrast = defaults.contrast;
        self.settings.gamma = defaults.gamma;
        self.settings.sharpen = defaults.sharpen;
        self.settings.ui_tone = defaults.ui_tone;
        self.pages.clear();
    }

    /// Whether the current paper ink has dark paper (handwriting then defaults to white ink).
    fn paper_is_dark(&self) -> bool {
        let p = self.paper_ink().paper.rgb.as_array();
        0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]) < 110.0
    }

    fn background(&self) -> &'static yejian_core::BackgroundPreset {
        BACKGROUNDS
            .iter()
            .find(|b| b.id == self.settings.background)
            .unwrap_or(&BACKGROUNDS[0])
    }

    fn palette(&self) -> YejianPalette {
        let is_dark = match self.settings.ui_tone {
            UiTone::Auto => self.background().polarity == Polarity::Dark,
            UiTone::Dark => true,
            UiTone::Light => false,
        };
        YejianPalette::for_polarity(is_dark)
    }

    fn announce_polite(&mut self, msg: impl Into<String>) {
        self.status_announcement.enqueue(msg, false);
    }

    fn announce_assertive(&mut self, msg: impl Into<String>) {
        self.status_announcement.enqueue(msg, true);
    }

    fn jump_to_page_and_announce(&mut self, target: u32, total: u32) {
        self.jump_to = Some(target);
        let msg = match self.lang() {
            Lang::Zh => format!("第 {target} / {total} 页"),
            Lang::En => format!("Page {target} of {total}"),
        };
        self.announce_polite(msg);
    }

    fn zoom_by_and_announce(&mut self, ctx: &egui::Context, factor: f32, anchor: Vec2) {
        self.zoom_by(ctx, factor, anchor);
        let pct = (self.zoom * 100.0).round() as u32;
        let msg = match self.lang() {
            Lang::Zh => format!("缩放比例 {pct}%"),
            Lang::En => format!("Zoom {pct}%"),
        };
        self.announce_polite(msg);
    }

    fn toast(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        let msg = msg.into();
        self.announce_polite(msg.clone());
        self.toast = Some((msg, ctx.input(|i| i.time), false));
    }

    fn start_loading(&mut self, msg: &str) {
        self.loading = true;
        self.loading_status = Some(msg.to_string());
        self.announce_polite(msg);
    }

    fn clear_loading_if_idle(&mut self) {
        if self.pending_reads == 0 && self.pending_open.is_empty() {
            self.loading = false;
            self.loading_status = None;
        }
    }

    fn toast_error(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        let msg = msg.into();
        self.announce_assertive(msg.clone());
        self.toast = Some((msg, ctx.input(|i| i.time), true));
    }

    fn open_bytes(
        &mut self,
        ctx: &egui::Context,
        name: String,
        bytes: impl Into<Arc<Vec<u8>>>,
        password: Option<&str>,
    ) {
        let bytes = bytes.into();
        match self.engine.open_shared_bytes(Arc::clone(&bytes), name.clone(), password) {
            Ok(doc) => {
                self.flush_dirty_ink_with_ctx(ctx);
                self.password_modal = None;
                let count = doc.page_count();
                let layout = crate::layout::PageIndex::new((0..count).map(|i| {
                    doc.page_size_pt(i + 1)
                        .map(|s| [s.width, s.height])
                        .unwrap_or([595.0, 842.0])
                }));
                let outline = doc.outline().unwrap_or_default();
                let resume = self
                    .settings
                    .last_pages
                    .get(doc.doc_key())
                    .copied()
                    .unwrap_or(1);
                let start = self.dev.page.unwrap_or(resume).clamp(1, count.max(1));
                self.pages.clear();
                self.page_texts.clear();
                self.outline_expanded.clear();
                self.search.clear_results();
                self.current_page = start;
                self.visible_pages = (start, start);
                self.previous_view = None;
                self.pan = Vec2::ZERO;
                self.jump_to = Some(start);
                self.page_jump_editing = false;
                self.page_jump_buf.clear();
                self.page_jump_focus_requested = false;
                self.editing_bookmark_id = None;
                self.editing_bookmark_title_draft.clear();
                self.editing_bookmark_focus_requested = false;
                let missing = doc.missing_glyphs();
                let skipped_images = doc.skipped_local_images();
                self.print_modal.clear_preview();
                self.print_modal.open = false;
                self.print_modal.busy = false;
                self.print_modal.progress = None;
                self.print_job = None;
                self.doc = Some(OpenDoc {
                    doc,
                    layout,
                    outline,
                    raw_bytes: bytes,
                });
                self.invalidate_ink_index();
                if let Some(warning) =
                    crate::i18n::open_warnings_web_for_lang(missing, skipped_images, self.lang())
                {
                    self.toast(ctx, warning);
                } else if start > 1 && self.dev.page.is_none() {
                    let msg = crate::trf!("从第 {} 页继续阅读", "Resuming at page {}", start);
                    self.toast(ctx, msg);
                }
            }
            Err(YejianError::PasswordRequired) => {
                self.announce_polite(match self.lang() {
                    Lang::Zh => "此 PDF 受密码保护，请输入密码。",
                    Lang::En => "This PDF is password-protected. Please enter the password.",
                });
                self.password_modal = Some(WebPasswordModal {
                    name,
                    bytes,
                    password_input: String::new(),
                    error_message: None,
                    focus_requested: true,
                });
            }
            Err(YejianError::InvalidPassword) => {
                let err_msg = match self.lang() {
                    Lang::Zh => "密码不正确，请重新输入。",
                    Lang::En => "Wrong password. Please try again.",
                }
                .to_string();
                self.announce_assertive(err_msg.clone());
                self.password_modal = Some(WebPasswordModal {
                    name,
                    bytes,
                    password_input: String::new(),
                    error_message: Some(err_msg),
                    focus_requested: true,
                });
            }
            Err(YejianError::Import { kind, .. }) => {
                self.password_modal = None;
                let lang = self.lang();
                let detail = crate::i18n::import_error_for_lang(kind, lang);
                let msg = match lang {
                    Lang::Zh => format!("无法打开：{detail}"),
                    Lang::En => format!("Could not open: {detail}"),
                };
                self.toast_error(ctx, msg);
            }
            Err(e) => {
                self.password_modal = None;
                let msg = crate::trf!(
                    "无法打开：{}",
                    "Could not open: {}",
                    crate::i18n::one_language(&e.to_string())
                );
                self.toast_error(ctx, msg);
            }
        }
    }

    fn close_document(&mut self) {
        self.flush_dirty_ink();
        if let Some(doc) = self.doc.take() {
            let key = doc.doc.doc_key().to_string();
            self.settings.last_pages.insert(key, self.current_page);
        }
        self.pages.clear();
        self.page_texts.clear();
        self.outline_expanded.clear();
        self.nav_drawer_open = false;
        self.search.open = false;
        self.search.clear_results();
        self.current_page = 1;
        self.jump_to = None;
        self.page_jump_editing = false;
        self.page_jump_buf.clear();
        self.page_jump_focus_requested = false;
        self.editing_bookmark_id = None;
        self.editing_bookmark_title_draft.clear();
        self.editing_bookmark_focus_requested = false;
        self.zoom = 1.0;
        self.zoom_anchor = None;
        self.last_offset = Vec2::ZERO;
        self.previous_view = None;
        self.pan = Vec2::ZERO;
        self.ink.mode = InkMode::Off;
        self.ink.live = None;
        self.ink.confirm_clear_page = None;
        self.print_modal.open = false;
        self.print_modal.busy = false;
        self.print_modal.progress = None;
        self.print_modal.clear_preview();
        self.print_job = None;
        self.invalidate_ink_index();
    }

    fn web_theme_sig(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let k = self.theme_render_key();
        k.ink_id.hash(&mut h);
        k.paper_hex.hash(&mut h);
        k.ink_hex.hash(&mut h);
        k.preserve_images.hash(&mut h);
        k.smart_diagram_adaptive.hash(&mut h);
        k.contrast_bits.hash(&mut h);
        k.gamma_bits.hash(&mut h);
        k.sharpen_bits.hash(&mut h);
        h.finish()
    }

    fn current_doc_annotations(&self) -> Option<yejian_core::DocumentAnnotations> {
        let doc = self.doc.as_ref()?;
        let key = doc.doc.doc_key();
        let ink = self.strokes.get(key).cloned().unwrap_or_default();
        if ink.is_empty() {
            return None;
        }
        Some(yejian_core::DocumentAnnotations {
            doc_key: key.to_string(),
            bookmarks: Vec::new(),
            highlights: Vec::new(),
            notes: Vec::new(),
            ink,
        })
    }

    fn open_print_modal(&mut self) {
        if self.doc.is_none() {
            return;
        }
        let page = self.current_page;
        self.print_modal.open_for_document(page);
    }

    fn cancel_print_job(&mut self) {
        self.print_job = None;
        self.print_modal.busy = false;
        self.print_modal.progress = None;
        self.print_modal.status_message = None;
    }

    fn start_web_print_job(
        &mut self,
        ctx: &egui::Context,
        target: WebPrintTarget,
        options: yejian_core::PrintOptions,
    ) {
        if self.print_modal.busy {
            return;
        }
        let Some(open_doc) = self.doc.as_ref() else {
            return;
        };
        let pages = match yejian_core::resolve_print_pages(
            &options.page_range,
            open_doc.doc.page_count(),
        ) {
            Ok(p) => p,
            Err(e) => {
                self.print_modal.error_message = Some(e.to_string());
                return;
            }
        };

        let annotations = if options.include_annotations {
            self.current_doc_annotations()
        } else {
            None
        };

        // Fast vector passthrough for Save as PDF on unmodified PDF sources.
        if target == WebPrintTarget::SavePdf
            && open_doc.doc.source_format() == yejian_core::SourceFormat::Pdf
            && yejian_core::can_use_vector_passthrough(&pages, &options, annotations.as_ref())
        {
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let title = open_doc.doc.title();
            if let Ok(pdf_bytes) = yejian_core::build_print_pdf(
                &open_doc.doc,
                Some(&open_doc.raw_bytes),
                None,
                &options,
                150,
                yejian_core::WEB_MAX_PRINT_DIM,
                None,
                annotations.as_ref(),
                Some(&title),
                &cancel,
                |_, _| {},
            ) {
                self.finish_web_pdf_download(ctx, &title, pages.len(), &pdf_bytes);
                return;
            }
        }

        let total = pages.len();
        let dpi = if total <= 20 { 200 } else { 150 };
        self.print_modal.busy = true;
        self.print_modal.error_message = None;
        self.print_modal.progress = Some((0, total));
        self.print_modal.status_message = Some(
            tr("正在准备打印页面…", "Preparing pages for printing…").to_string(),
        );
        self.print_job = Some(WebPrintJob {
            target,
            options,
            pages,
            next_idx: 0,
            dpi,
            rendered_pngs: Vec::new(),
            rendered_pages: Vec::new(),
        });
        ctx.request_repaint();
    }

    fn finish_web_pdf_download(
        &mut self,
        ctx: &egui::Context,
        title: &str,
        page_count: usize,
        pdf_bytes: &[u8],
    ) {
        #[cfg(target_arch = "wasm32")]
        {
            let filename = format!("{title}-print.pdf");
            match platform::download(&filename, pdf_bytes, "application/pdf") {
                Ok(()) => {
                    self.print_modal.open = false;
                    let msg = crate::trf!(
                        "已导出 {page_count} 页打印 PDF：{filename}",
                        "Saved {page_count}-page print PDF: {filename}"
                    );
                    self.toast(ctx, msg);
                }
                Err(err) => {
                    let msg = format!("{err:?}");
                    self.print_modal.error_message = Some(msg.clone());
                    self.toast_error(ctx, msg);
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (title, pdf_bytes);
            self.print_modal.open = false;
            let msg = crate::trf!(
                "已生成 {page_count} 页打印 PDF（开发模式已跳过浏览器下载）",
                "Prepared {page_count}-page print PDF (download skipped in native dev build)"
            );
            self.toast(ctx, msg);
        }
    }

    fn step_print_job(&mut self, ctx: &egui::Context) {
        let maybe_err = self
            .print_error
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        if let Some(err) = maybe_err {
            self.print_modal.error_message = Some(err.clone());
            self.toast_error(ctx, err);
        }

        let Some(mut job) = self.print_job.take() else {
            return;
        };
        let Some(open_doc) = self.doc.as_ref() else {
            self.cancel_print_job();
            return;
        };
        let doc_handle = open_doc.doc.clone();
        let doc_title = open_doc.doc.title();
        let theme = (job.options.color_mode == yejian_core::PrintColorMode::CurrentTheme)
            .then(|| self.theme_render_options());
        let annotations = job
            .options
            .include_annotations
            .then(|| self.current_doc_annotations())
            .flatten();

        if job.next_idx < job.pages.len() {
            let page_num = job.pages[job.next_idx];
            match yejian_core::render_print_page(
                &doc_handle,
                page_num,
                job.dpi,
                yejian_core::WEB_MAX_PRINT_DIM,
                job.options.color_mode,
                theme.as_ref(),
                annotations.as_ref(),
                job.options.include_annotations,
                job.options.rotation,
            ) {
                Ok(rp) => {
                    match job.target {
                        WebPrintTarget::BrowserPrint => {
                            match yejian_core::encode_image(
                                &rp.image,
                                yejian_core::ImageOutputFormat::Png,
                            ) {
                                Ok(enc) => {
                                    job.rendered_pngs.push((
                                        enc.bytes,
                                        rp.page_size_pt.width,
                                        rp.page_size_pt.height,
                                    ));
                                }
                                Err(e) => {
                                    self.cancel_print_job();
                                    let msg = e.to_string();
                                    self.print_modal.error_message = Some(msg.clone());
                                    self.toast_error(ctx, msg);
                                    return;
                                }
                            }
                        }
                        WebPrintTarget::SavePdf => {
                            job.rendered_pages.push(rp);
                        }
                    }
                    job.next_idx += 1;
                    self.print_modal.progress = Some((job.next_idx, job.pages.len()));
                    self.print_modal.status_message = Some(crate::trf!(
                        "正在准备打印页面… ({}/{})",
                        "Preparing pages for printing… ({}/{})",
                        job.next_idx,
                        job.pages.len()
                    ));
                    self.print_job = Some(job);
                    ctx.request_repaint();
                }
                Err(e) => {
                    self.cancel_print_job();
                    let msg = e.to_string();
                    self.print_modal.error_message = Some(msg.clone());
                    self.toast_error(ctx, msg);
                }
            }
            return;
        }

        // All pages finished rendering.
        let page_count = job.pages.len();
        self.print_modal.busy = false;
        self.print_modal.progress = None;
        self.print_modal.status_message = None;
        match job.target {
            WebPrintTarget::BrowserPrint => {
                let scale_mode = match job.options.scale_mode {
                    yejian_core::PrintScaleMode::FitToPage => "fit",
                    yejian_core::PrintScaleMode::ActualSize => "actual",
                };
                platform::print_pages(
                    doc_title,
                    job.rendered_pngs,
                    scale_mode,
                    ctx.clone(),
                    Arc::clone(&self.print_error),
                );
                self.print_modal.open = false;
                let msg = crate::trf!(
                    "已打开系统打印（共 {page_count} 页）",
                    "Opened system print ({page_count} pages)"
                );
                self.toast(ctx, msg);
            }
            WebPrintTarget::SavePdf => {
                match yejian_core::build_print_pdf_from_pages(&job.rendered_pages, Some(&doc_title))
                {
                    Ok(pdf_bytes) => {
                        self.finish_web_pdf_download(ctx, &doc_title, page_count, &pdf_bytes);
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        self.print_modal.error_message = Some(msg.clone());
                        self.toast_error(ctx, msg);
                    }
                }
            }
        }
    }

    fn show_print_modal(&mut self, ctx: &egui::Context, palette: &YejianPalette) {
        if !self.print_modal.open {
            return;
        }
        let Some(open_doc) = self.doc.as_ref() else {
            self.print_modal.open = false;
            return;
        };
        let doc_handle = open_doc.doc.clone();
        let doc_instance_id = doc_handle.instance_id();
        let doc_title = doc_handle.title();
        let total_pages = doc_handle.page_count();
        let rotation = self.current_rotation();
        let theme_sig = self.web_theme_sig();
        let doc_key = doc_handle.doc_key().to_string();
        let ink_count = self.strokes.get(&doc_key).map_or(0, Vec::len);

        let doc_ctx = crate::print_ui::PrintDocContext {
            doc_instance_id,
            title: &doc_title,
            current_page: self.current_page,
            total_pages,
            rotation,
            theme_sig,
            highlight_count: 0,
            ink_count,
        };
        let actions = crate::print_ui::show_print_modal(ctx, &mut self.print_modal, &doc_ctx, palette);
        for act in actions {
            match act {
                crate::print_ui::PrintModalAction::Close => {}
                crate::print_ui::PrintModalAction::PrintNow(opts) => {
                    self.start_web_print_job(ctx, WebPrintTarget::BrowserPrint, opts);
                }
                crate::print_ui::PrintModalAction::SaveAsPdf(opts) => {
                    self.start_web_print_job(ctx, WebPrintTarget::SavePdf, opts);
                }
                crate::print_ui::PrintModalAction::CancelJob => {
                    self.cancel_print_job();
                }
                crate::print_ui::PrintModalAction::RefreshPreview(req) => {
                    let theme = (req.color_mode == yejian_core::PrintColorMode::CurrentTheme)
                        .then(|| self.theme_render_options());
                    let anns = req
                        .include_annotations
                        .then(|| self.current_doc_annotations())
                        .flatten();
                    match yejian_core::render_print_page(
                        &doc_handle,
                        req.page,
                        108,
                        yejian_core::PREVIEW_MAX_PRINT_DIM,
                        req.color_mode,
                        theme.as_ref(),
                        anns.as_ref(),
                        req.include_annotations,
                        req.rotation,
                    ) {
                        Ok(rp) => {
                            self.print_modal
                                .set_preview_image(ctx, req.key, &rp.image, rp.page_size_pt);
                        }
                        Err(e) => {
                            self.print_modal.error_message = Some(e.to_string());
                        }
                    }
                }
            }
        }
    }

    fn invalidate_ink_index(&mut self) {
        self.ink_index.invalidate();
        self.ink_index_doc_key.clear();
    }

    fn handle_incoming(&mut self, ctx: &egui::Context) {
        // The web reader shows a single document. Process completed reads in order
        // and never replace a password prompt with the next queued file.
        if self.password_modal.is_none() && let Some((name, bytes)) = self.pending_open.pop_front() {
            self.open_bytes(ctx, name, bytes, None);
            self.clear_loading_if_idle();
            if !self.pending_open.is_empty() && self.password_modal.is_none() {
                ctx.request_repaint();
            }
        }
        let dropped: Vec<_> = ctx.input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() {
            self.pending_reads += dropped.len();
            self.start_loading(tr("正在打开…", "Opening…"));
            ctx.request_repaint();
            for file in dropped {
                platform::read_dropped(file, &self.inbox, ctx);
            }
        }
        for item in self.inbox.drain() {
            self.pending_reads = self.pending_reads.saturating_sub(1);
            match item {
                Incoming::Loaded { name, bytes } => {
                    if !self.loading {
                        self.start_loading(tr("正在打开…", "Opening…"));
                    }
                    self.pending_open.push_back((name, bytes));
                    ctx.request_repaint();
                }
                Incoming::Cancelled => {
                    self.clear_loading_if_idle();
                }
                Incoming::Error(e) => {
                    let msg = crate::trf!("读取失败：{}", "Could not read the file: {}", e);
                    self.toast_error(ctx, msg);
                    self.clear_loading_if_idle();
                }
            }
        }
        for ev in self.ink_storage.drain() {
            match ev {
                InkStorageEvent::LoadedAll(Ok(entries)) => {
                    self.idb_unavailable = false;
                    let mut changed = false;
                    for (doc_key, loaded) in entries {
                        let target = self.strokes.entry(doc_key).or_default();
                        let mut seen: HashSet<String> =
                            target.iter().map(|s| s.id.clone()).collect();
                        for stroke in loaded {
                            if seen.insert(stroke.id.clone()) {
                                target.push(stroke);
                                changed = true;
                            }
                        }
                    }
                    if changed {
                        self.invalidate_ink_index();
                    }
                }
                InkStorageEvent::LoadedAll(Err(e)) => {
                    self.idb_unavailable = true;
                    self.storage_error = Some(e);
                    self.announce_assertive(match self.lang() {
                        Lang::Zh => "浏览器存储不可用，手写仅暂存于内存",
                        Lang::En => "Browser storage unavailable — export a backup",
                    });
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
                        self.announce_assertive(match self.lang() {
                            Lang::Zh => "无法保存最新更改",
                            Lang::En => "Could not save latest changes",
                        });
                    }
                },
                InkStorageEvent::LoadedAllNav(Ok(entries)) => {
                    let active_key = self.active_doc_key();
                    let mut active_rotation_changed = false;
                    for (doc_key, loaded) in entries {
                        let entry = self.doc_nav.entry(doc_key.clone()).or_default();
                        let mut seen_bm: HashSet<String> =
                            entry.bookmarks.iter().map(|b| b.id.clone()).collect();
                        for bm in loaded.bookmarks {
                            if seen_bm.insert(bm.id.clone()) {
                                entry.bookmarks.push(bm);
                            }
                        }
                        entry.bookmarks.sort_by_key(|b| b.page);
                        if entry.rotation == PageRotation::Deg0
                            && loaded.rotation != PageRotation::Deg0
                        {
                            entry.rotation = loaded.rotation;
                            if active_key.as_deref() == Some(doc_key.as_str()) {
                                active_rotation_changed = true;
                            }
                        }
                    }
                    if active_rotation_changed {
                        self.pages.clear();
                        self.jump_to = Some(self.current_page);
                    }
                }
                InkStorageEvent::LoadedAllNav(Err(e)) => {
                    self.idb_unavailable = true;
                    if self.storage_error.is_none() {
                        self.storage_error = Some(e);
                    }
                }
                InkStorageEvent::SavedNav { doc_key, result } => {
                    if let Err(e) = result {
                        log::warn!("failed to save doc nav for {doc_key}: {e}");
                        self.storage_error = Some(e);
                    }
                }
                InkStorageEvent::ImportedBackup(Ok(bundle)) => {
                    let (touched, added) = bundle.merge_into(&mut self.strokes);
                    if !touched.is_empty() {
                        self.invalidate_ink_index();
                    }
                    for doc_key in &touched {
                        self.ink_histories.remove(doc_key);
                        self.clear_dirty_ink(doc_key);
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
        let tex = upload_rgba_texture(ctx, "web-backdrop", &img, TextureOptions::LINEAR);
        let frost = upload_rgba_texture(
            ctx,
            "web-backdrop-frost",
            &yejian_core::make_frost_backdrop(&img),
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
        let rotation = self.current_rotation();
        let theme = self.theme_render_options();
        let theme_key = ThemeRenderKey::from_options(&theme);
        let req = RenderPageRequest::at_width(page, width_px)
            .with_max_dimension(MAX_TEXTURE_PX as u32)
            .with_rotation(rotation);
        match doc.doc.render_page_themed(&req, &theme) {
            Ok(bmp) => {
                let tex = upload_rgba_texture(
                    ctx,
                    format!("page-{page}"),
                    &bmp.image,
                    TextureOptions::LINEAR,
                );
                self.pages.insert(
                    page,
                    PageRenderState::Ready(PageTexture {
                        tex,
                        width_px,
                        bytes: bmp.image.as_raw().len(),
                        theme_key,
                        rotation,
                    }),
                );
            }
            Err(e) => {
                log::warn!("page {page}: {e}");
                let (next, entered_failed) =
                    PageRenderState::record_failure(self.pages.get(&page), e.to_string());
                self.pages.insert(page, next);
                if entered_failed {
                    let msg = crate::trf!(
                        "第 {} 页渲染失败，请点击页面上的「重试」再试一次。",
                        "Page {} failed to render. Click Retry on the page to try again.",
                        page
                    );
                    self.toast_error(ctx, msg);
                }
            }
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
            self.invalidate_ink_index();
            self.mark_ink_dirty(ctx, doc_key);
        }
    }

    fn mark_ink_dirty(&mut self, ctx: &egui::Context, doc_key: &str) {
        let now = ctx.input(|i| i.time);
        self.dirty_ink_deadlines
            .insert(doc_key.to_string(), now + INK_SAVE_DEBOUNCE_SECS);
        #[cfg(target_arch = "wasm32")]
        if let Ok(mut pending) = self.pending_pagehide_ink.lock() {
            let strokes = self.strokes.get(doc_key).cloned().unwrap_or_default();
            pending.insert(doc_key.to_string(), strokes);
        }
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(INK_SAVE_DEBOUNCE_SECS));
    }

    fn clear_dirty_ink(&mut self, doc_key: &str) {
        self.dirty_ink_deadlines.remove(doc_key);
        #[cfg(target_arch = "wasm32")]
        if let Ok(mut pending) = self.pending_pagehide_ink.lock() {
            pending.remove(doc_key);
        }
    }

    fn dispatch_dirty_ink_save(&mut self, ctx: &egui::Context, doc_key: &str) {
        #[cfg(target_arch = "wasm32")]
        if let Ok(mut pending) = self.pending_pagehide_ink.lock()
            && pending.remove(doc_key).is_none()
        {
            // Already flushed by a `pagehide`/`beforeunload` listener with no newer edits.
            return;
        }
        let empty = Vec::new();
        let doc_strokes = self.strokes.get(doc_key).unwrap_or(&empty);
        idb::save_doc(doc_key, doc_strokes, &self.ink_storage, ctx);
    }

    fn flush_due_ink(&mut self, ctx: &egui::Context, now: f64) {
        if self.dirty_ink_deadlines.is_empty() {
            return;
        }
        let mut due = Vec::new();
        let mut next_deadline: Option<f64> = None;
        for (doc_key, &deadline) in &self.dirty_ink_deadlines {
            if now >= deadline {
                due.push(doc_key.clone());
            } else {
                next_deadline = Some(match next_deadline {
                    Some(prev) => prev.min(deadline),
                    None => deadline,
                });
            }
        }
        for doc_key in due {
            self.dirty_ink_deadlines.remove(&doc_key);
            self.dispatch_dirty_ink_save(ctx, &doc_key);
        }
        if let Some(deadline) = next_deadline {
            let wait = (deadline - now).max(0.0);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    fn flush_dirty_ink(&mut self) {
        let ctx = self.egui_ctx.clone();
        self.flush_dirty_ink_with_ctx(&ctx);
    }

    fn flush_dirty_ink_with_ctx(&mut self, ctx: &egui::Context) {
        if self.dirty_ink_deadlines.is_empty() {
            return;
        }
        let keys: Vec<String> = self.dirty_ink_deadlines.keys().cloned().collect();
        self.dirty_ink_deadlines.clear();
        for doc_key in keys {
            self.dispatch_dirty_ink_save(ctx, &doc_key);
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
            self.clear_dirty_ink(&key);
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

    // --------------------------------------------------- navigation & search

    fn active_doc_key(&self) -> Option<String> {
        self.doc.as_ref().map(|d| d.doc.doc_key().to_string())
    }

    fn current_rotation(&self) -> PageRotation {
        self.active_doc_key()
            .and_then(|k| self.doc_nav.get(&k))
            .map_or(PageRotation::Deg0, |n| n.rotation)
    }

    fn is_page_bookmarked(&self, page: u32) -> bool {
        self.active_doc_key()
            .and_then(|k| self.doc_nav.get(&k))
            .is_some_and(|n| n.bookmarks.iter().any(|b| b.page == page))
    }

    fn rotate_cw(&mut self, ctx: &egui::Context) {
        let Some(doc_key) = self.active_doc_key() else {
            return;
        };
        let next = {
            let nav = self.doc_nav.entry(doc_key.clone()).or_default();
            nav.rotation = nav.rotation.rotate_cw();
            let next = nav.rotation;
            idb::save_doc_nav(&doc_key, nav, &self.ink_storage, ctx);
            next
        };
        self.pages.clear();
        self.jump_to = Some(self.current_page);
        let msg = crate::trf!(
            "已顺时针旋转至 {}°",
            "Rotated clockwise to {}°",
            next.degrees()
        );
        self.toast(ctx, msg);
    }

    fn toggle_bookmark_current_page(&mut self, ctx: &egui::Context) {
        let Some(doc_key) = self.active_doc_key() else {
            return;
        };
        let page = self.current_page;
        let removed_entry = {
            let nav = self.doc_nav.entry(doc_key.clone()).or_default();
            if let Some(pos) = nav.bookmarks.iter().position(|b| b.page == page) {
                let removed = nav.bookmarks.remove(pos);
                idb::save_doc_nav(&doc_key, nav, &self.ink_storage, ctx);
                Some(removed)
            } else {
                nav.bookmarks.push(BookmarkEntry {
                    id: new_annotation_id(),
                    doc_key: doc_key.clone(),
                    page,
                    title: crate::trf!("第 {} 页", "Page {}", page),
                    created_at: now_iso8601(),
                });
                nav.bookmarks.sort_by_key(|b| b.page);
                idb::save_doc_nav(&doc_key, nav, &self.ink_storage, ctx);
                None
            }
        };
        if let Some(removed) = removed_entry {
            if self.editing_bookmark_id.as_deref() == Some(removed.id.as_str()) {
                self.editing_bookmark_id = None;
                self.editing_bookmark_focus_requested = false;
            }
            self.queue_bookmark_undo(ctx, doc_key, removed);
            let msg = match self.lang() {
                Lang::Zh => format!("已移除第 {page} 页书签"),
                Lang::En => format!("Removed bookmark on page {page}"),
            };
            self.announce_polite(msg);
        } else {
            let msg = crate::trf!("已收藏第 {} 页书签", "Bookmarked page {}", page);
            self.toast(ctx, msg);
        }
    }

    fn rename_bookmark(&mut self, ctx: &egui::Context, bookmark_id: &str, title: &str) -> bool {
        let Some(doc_key) = self.active_doc_key() else {
            return false;
        };
        let trimmed = title.trim().to_string();
        let updated_page = if let Some(nav) = self.doc_nav.get_mut(&doc_key) {
            if let Some(bm) = nav.bookmarks.iter_mut().find(|b| b.id == bookmark_id) {
                bm.title = trimmed.clone();
                let page = bm.page;
                idb::save_doc_nav(&doc_key, nav, &self.ink_storage, ctx);
                Some(page)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(page) = updated_page {
            let msg = if is_default_bookmark_title(page, &trimmed) {
                match self.lang() {
                    Lang::Zh => format!("已恢复第 {page} 页书签默认名称"),
                    Lang::En => format!("Reset bookmark title on page {page}"),
                }
            } else {
                match self.lang() {
                    Lang::Zh => format!("已更新第 {page} 页书签名称：{trimmed}"),
                    Lang::En => format!("Renamed bookmark on page {page} to {trimmed}"),
                }
            };
            self.announce_polite(msg);
            true
        } else {
            false
        }
    }

    fn queue_bookmark_undo(&mut self, ctx: &egui::Context, doc_key: String, entry: BookmarkEntry) {
        let now = ctx.input(|i| i.time);
        self.pending_bookmark_undo = Some(PendingBookmarkUndo {
            doc_key,
            entry,
            deleted_at: now,
        });
    }

    fn prune_expired_bookmark_undo(&mut self, now: f64) {
        if self
            .pending_bookmark_undo
            .as_ref()
            .is_some_and(|u| now - u.deleted_at >= UNDO_TOAST_LIFETIME_SECS)
        {
            self.pending_bookmark_undo = None;
        }
    }

    fn undo_bookmark_deletion(&mut self, ctx: &egui::Context) -> bool {
        let now = ctx.input(|i| i.time);
        self.prune_expired_bookmark_undo(now);
        let Some(pending) = self.pending_bookmark_undo.take() else {
            return false;
        };
        let page = pending.entry.page;
        let nav = self.doc_nav.entry(pending.doc_key.clone()).or_default();
        if !nav.bookmarks.iter().any(|b| b.id == pending.entry.id) {
            nav.bookmarks.push(pending.entry);
            nav.bookmarks.sort_by_key(|b| b.page);
        }
        idb::save_doc_nav(&pending.doc_key, nav, &self.ink_storage, ctx);
        let msg = match self.lang() {
            Lang::Zh => format!("已恢复第 {page} 页书签"),
            Lang::En => format!("Restored bookmark on page {page}"),
        };
        self.toast(ctx, msg);
        true
    }

    fn remove_bookmark(&mut self, ctx: &egui::Context, bookmark_id: &str) {
        let Some(doc_key) = self.active_doc_key() else {
            return;
        };
        let removed_entry = if let Some(nav) = self.doc_nav.get_mut(&doc_key) {
            if let Some(pos) = nav.bookmarks.iter().position(|b| b.id == bookmark_id) {
                let removed = nav.bookmarks.remove(pos);
                idb::save_doc_nav(&doc_key, nav, &self.ink_storage, ctx);
                Some(removed)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(removed) = removed_entry {
            let page = removed.page;
            if self.editing_bookmark_id.as_deref() == Some(removed.id.as_str()) {
                self.editing_bookmark_id = None;
                self.editing_bookmark_focus_requested = false;
            }
            self.queue_bookmark_undo(ctx, doc_key, removed);
            let msg = match self.lang() {
                Lang::Zh => format!("已移除第 {page} 页书签"),
                Lang::En => format!("Removed bookmark on page {page}"),
            };
            self.announce_polite(msg);
        }
    }

    fn start_search(&mut self, ctx: &egui::Context) {
        let Some(total_pages) = self.doc.as_ref().map(|d| d.doc.page_count()) else {
            return;
        };
        let query = self.search.query.trim().to_string();
        if query.is_empty() {
            self.search.clear_results();
            return;
        }
        self.search.request_id = self.search.request_id.wrapping_add(1).max(1);
        self.search.last_executed_query = query.clone();
        self.search.clear_results();
        self.search.total_pages = total_pages;
        if total_pages == 0 {
            self.search.completed = true;
            self.announce_polite(format_search_completed_announcement(
                0,
                0,
                None,
                self.lang(),
            ));
            return;
        }
        let start_msg = match self.lang() {
            Lang::Zh => format!("正在搜索“{query}”"),
            Lang::En => format!("Searching for \"{query}\""),
        };
        self.announce_polite(start_msg);
        let mut options = SearchOptions::literal(query);
        options.case_sensitive = self.search.case_sensitive;
        options.regex = self.search.regex;
        options.max_matches = SEARCH_MAX_MATCHES;
        options.include_rects = false;
        if let Some(doc) = &self.doc {
            match ReaderSearch::new(&doc.doc, &options) {
                Ok(search) => self.search.active_job = Some(search),
                Err(err) => self.search_error(err),
            }
        }
        ctx.request_repaint();
    }

    fn search_error(&mut self, err: YejianError) {
        self.search.clear_results();
        self.search.completed = true;
        self.search.error = Some(err.to_string());
        self.announce_assertive(match self.lang() {
            Lang::Zh => format!("搜索出错：{err}"),
            Lang::En => format!("Search error: {err}"),
        });
    }

    fn step_search(&mut self, ctx: &egui::Context) {
        let Some(mut job) = self.search.active_job.take() else { return };
        // Reuse the compiled matcher. Return control to the browser on the first
        // result, after 16 cheap pages, or after a costly text extraction.
        let deadline = current_unix_secs_f64() + 0.005;
        let was_empty = self.search.flat_hits.is_empty();
        for _ in 0..SEARCH_PAGES_PER_FRAME {
            match job.advance(&mut self.search.flat_hits) {
                Ok(Some(page)) => self.search.searched_pages = page,
                Ok(None) => break,
                Err(err) => {
                    self.search_error(err);
                    return;
                }
            }
            if was_empty && let Some(first) = self.search.flat_hits.first() {
                self.jump_to = Some(first.page);
                break;
            }
            if current_unix_secs_f64() >= deadline { break; }
        }
        self.search.total_matches = self.search.flat_hits.len();
        if job.finished() {
            self.search.completed = true;
            let first_page = self.search.flat_hits.first().map(|h| h.page);
            self.announce_polite(format_search_completed_announcement(
                self.search.flat_hits.len(),
                self.search.total_matches,
                first_page,
                self.lang(),
            ));
        } else {
            self.search.active_job = Some(job);
            ctx.request_repaint();
        }
    }

    fn jump_to_search_hit(&mut self, idx: usize) {
        if let Some(hit) = self.search.flat_hits.get(idx) {
            let page = hit.page;
            let total = self.search.flat_hits.len();
            self.search.active_hit_idx = idx;
            self.jump_to = Some(page);
            self.announce_polite(format_search_hit_announcement(
                idx,
                total,
                page,
                self.lang(),
            ));
        }
    }

    fn next_search_hit(&mut self) {
        if self.search.flat_hits.is_empty() {
            return;
        }
        let next = (self.search.active_hit_idx + 1) % self.search.flat_hits.len();
        self.jump_to_search_hit(next);
    }

    fn prev_search_hit(&mut self) {
        if self.search.flat_hits.is_empty() {
            return;
        }
        let len = self.search.flat_hits.len();
        let prev = (self.search.active_hit_idx + len - 1) % len;
        self.jump_to_search_hit(prev);
    }

    fn show_pages(&mut self, ui: &mut egui::Ui, palette: &YejianPalette) {
        let rotation = self.current_rotation();
        let view = ui.available_rect_before_wrap();
        let ppp = ui.ctx().pixels_per_point();
        let fit = Self::fit_width(view.width());
        // Zoom gestures: Ctrl/Cmd + wheel, trackpad pinch, two-finger touch pinch.
        let (zoom_factor, anchor) = ui.input(|i| {
            let anchor = i
                .multi_touch()
                .map(|t| t.center_pos)
                .or_else(|| i.pointer.hover_pos());
            (i.zoom_delta(), anchor)
        });
        if !self.garden.open
            && let Some(a) = anchor.filter(|p| view.contains(*p))
            && (zoom_factor - 1.0).abs() > 1e-4
            && !crate::pet::buddy_owns_zoom(ui.ctx())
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
        let drawing = !self.garden.open
            && (self.ink.active() || (self.settings.pencil_writes && platform::pencil_down()));
        if !self.ink.brush_chosen {
            self.ink.brush = if self.paper_is_dark() { 3 } else { 0 };
        }
        if !self.garden.open
            && self.ink.active()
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
        // Apply pinch and keyboard zoom to the very same frame as the scroll anchor.
        let Some(doc) = &self.doc else { return };
        let col_w = fit * self.zoom;
        let column = doc.layout.column(rotation.swaps_axes(), col_w, TOP_BAR_H + 6.0);
        let content = vec2((col_w + 48.0).max(view.width()), column.height());
        let pan = std::mem::take(&mut self.pan);
        let previous = self.previous_view.replace((view.size(), col_w));
        let previous_offset = self.last_offset;
        let map_anchor = |old_point: Vec2, point: Vec2, old_view: Vec2, old_column: f32| {
            let old = previous_offset + old_point;
            let old_width = (old_column + 48.0).max(old_view.x);
            let ratio = col_w / old_column;
            let anchor = vec2(
                (old.x - old_width * 0.5) * ratio + content.x * 0.5,
                column.zoomed_y(old.y, ratio),
            );
            (anchor - point - pan).clamp(Vec2::ZERO, (content - view.size()).max(Vec2::ZERO))
        };
        if let Some(page) = self.jump_to.take() {
            self.zoom_anchor = None;
            scroll = scroll.vertical_scroll_offset(column.jump_offset(page, view.height()));
        } else if let Some((point, ratio)) = self.zoom_anchor.take() {
            let (size, old_width) = previous.unwrap_or((view.size(), col_w / ratio));
            scroll = scroll.scroll_offset(map_anchor(point, point, size, old_width));
        } else if let Some((old_size, old_width)) = previous
            && old_size != view.size()
        {
            // Keep the same line at the center when split view, orientation or UI
            // scale changes. Reusing the old pixel offset can skip entire chapters.
            let mut next = map_anchor(old_size * 0.5, view.size() * 0.5, old_size, old_width);
            if self.last_offset.y <= 0.5 {
                next.y = 0.;
            }
            scroll = scroll.scroll_offset(next);
        } else if pan != Vec2::ZERO {
            scroll = scroll.scroll_offset((self.last_offset - pan).max(Vec2::ZERO));
        }

        let settled = ui.input(|i| i.time) - self.zoom_changed_at > 0.3;
        let theme_key = self.theme_render_key();
        let paper = self.paper_ink().paper.rgb.as_array();
        let paper = Color32::from_rgb(paper[0], paper[1], paper[2]);
        let mut wanted: Option<(u32, u32, f32)> = None; // (page, width_px, distance)
        let mut pending_count = 0usize;
        let mut retry_pages: Vec<u32> = Vec::new();
        let mut visible = (u32::MAX, 0u32);
        let mut center_page = self.current_page;
        let mut ink_events: Vec<InkEvent> = Vec::new();
        let no_strokes = Vec::new();
        let strokes = self.strokes.get(&doc_key).unwrap_or(&no_strokes);
        if self.ink_index_doc_key != doc_key {
            self.ink_index.invalidate();
            self.ink_index_doc_key.clone_from(&doc_key);
        }
        self.ink_index.ensure_synced(strokes);
        let ink_index = &self.ink_index;
        let ink_state = &mut self.ink;
        let pages = &self.pages;

        let garden_open = self.garden.open;
        let out = scroll.show_viewport(ui, |ui, vis| {
            if !garden_open {
                let passthrough = crate::pet::buddy_scroll_passthrough(ui.ctx(), view);
                if passthrough != Vec2::ZERO {
                    ui.scroll_with_delta(passthrough);
                }
            }
            let sense = if drawing {
                Sense::click_and_drag()
            } else {
                Sense::hover()
            };
            let (resp, painter) = ui.allocate_painter(content, sense);
            let origin = resp.rect.min;
            let mid = (vis.min.y + vis.max.y) * 0.5;
            center_page = if vis.min.y <= 0.5 {
                1
            } else if vis.max.y + 0.5 >= content.y {
                doc.doc.page_count().max(1)
            } else {
                column.nearest(mid).unwrap_or(center_page)
            };
            for i in column.visible(vis.min.y, vis.max.y) {
                let (py, w, h) = column.page(i);
                let size = vec2(w, h);
                let page = i as u32 + 1;
                let dist = (py + size.y * 0.5 - mid).abs();
                visible = (visible.0.min(page), visible.1.max(page));
                let left = origin.x + ((content.x - size.x) * 0.5).max(24.0);
                let rect =
                    Rect::from_min_size(pos2(left, origin.y + py), size).round_to_pixels(ppp);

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
                let mut is_failed = false;
                match pages.get(&page) {
                    Some(PageRenderState::Ready(t)) => {
                        painter.image(
                            t.tex.id(),
                            rect,
                            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        let stale = t.theme_key != theme_key
                            || t.rotation != rotation
                            || (settled
                                && (t.width_px as f32 - want_px as f32).abs()
                                    > want_px as f32 * 0.12);
                        if stale {
                            pending_count += 1;
                            if wanted.is_none_or(|w| dist < w.2) {
                                wanted = Some((page, want_px, dist));
                            }
                        }
                    }
                    Some(PageRenderState::Failed { attempts, error }) => {
                        is_failed = true;
                        if glass_ui::page_render_error_card(
                            ui, rect, page, *attempts, error, palette,
                        ) {
                            retry_pages.push(page);
                        }
                    }
                    None | Some(PageRenderState::Pending { .. }) => {
                        let spinner = Rect::from_center_size(rect.center(), Vec2::splat(28.0));
                        painter.text(
                            spinner.center(),
                            Align2::CENTER_CENTER,
                            format!("{page}"),
                            kai(18.0),
                            palette.text_muted,
                        );
                        // While zooming, a fresh page renders at the current size anyway.
                        pending_count += 1;
                        if wanted.is_none_or(|w| dist < w.2) {
                            wanted = Some((page, want_px, dist));
                        }
                    }
                }

                if !is_failed {
                    crate::ink::paint_page_strokes(
                        &painter,
                        strokes,
                        ink_index,
                        page,
                        rotation,
                        rect,
                    );
                    if drawing {
                        let erase = ink_state.mode == InkMode::Erase;
                        ink_events.extend(crate::ink::handle_page_input(
                            ui,
                            &resp,
                            ink_state,
                            page,
                            rect,
                            rotation,
                            strokes,
                            ink_index,
                            erase,
                        ));
                    }
                }
            }
        });
        if !doc_key.is_empty() && !ink_events.is_empty() {
            self.apply_ink(ui.ctx(), &doc_key, ink_events);
        }
        self.last_offset = out.state.clamped_offset();
        self.current_page = center_page;

        if !retry_pages.is_empty() {
            for page in retry_pages {
                self.pages.remove(&page);
            }
            ui.ctx().request_repaint();
        }

        // One page per frame keeps the interface responsive while pages render.
        if let Some((page, px, _)) = wanted {
            self.render_page_texture(ui.ctx(), page, px);
            if pending_count > 1
                || !matches!(self.pages.get(&page), Some(PageRenderState::Failed { .. }))
            {
                ui.ctx().request_repaint();
            }
        }
        // Free textures far from the screen and lazily extract text for visible/adjacent pages.
        if visible.0 != u32::MAX {
            self.visible_pages = visible;
            let lo = visible.0.saturating_sub(KEEP_AROUND).max(1);
            let total = self.doc.as_ref().map_or(0, |d| d.doc.page_count());
            let hi = (visible.1 + KEEP_AROUND).min(total);
            self.pages.retain(|p, _| *p >= lo && *p <= hi);
            self.trim_page_textures(visible, center_page);
            self.page_texts.retain(|p, _| *p >= lo && *p <= hi);
            self.extract_next_page_text(ui.ctx(), visible, lo..=hi, center_page);
        }
        if !settled {
            ui.ctx().request_repaint();
        }
    }

    fn trim_page_textures(&mut self, visible: (u32, u32), center: u32) {
        let mut used: usize = self.pages.values().map(|state| match state {
            PageRenderState::Ready(t) => t.bytes,
            _ => 0,
        }).sum();
        while used > TEXTURE_BUDGET {
            // Only the four neighbours on either side can be removed. Keep any
            // failed states, so scrolling does not trigger endless automatic retries.
            let farthest = self.pages.iter().filter_map(|(&page, state)| match state {
                PageRenderState::Ready(t) if page < visible.0 || page > visible.1 => {
                    Some((page.abs_diff(center), page, t.bytes))
                }
                _ => None,
            }).max();
            let Some((_, page, bytes)) = farthest else { break };
            self.pages.remove(&page);
            used -= bytes;
        }
    }

    /// Extract text for at most one uncached visible/adjacent page per frame so scrolling stays smooth.
    fn extract_next_page_text(
        &mut self,
        ctx: &egui::Context,
        visible: (u32, u32),
        window: std::ops::RangeInclusive<u32>,
        center_page: u32,
    ) {
        let Some(doc) = &self.doc else { return };
        let candidate = window
            .filter(|p| !self.page_texts.contains_key(p))
            .min_by_key(|&p| {
                let in_view = p >= visible.0 && p <= visible.1;
                (if in_view { 0u8 } else { 1u8 }, p.abs_diff(center_page))
            });
        if let Some(page) = candidate {
            let text = doc
                .doc
                .extract_page_text(page)
                .map(|data| normalize_page_text(&data.text))
                .unwrap_or_default();
            self.page_texts.insert(page, text);
            if page >= visible.0 && page <= visible.1 {
                ctx.request_repaint();
            }
        }
    }

    fn flight_doc_context(&self) -> FlightDocContext {
        self.doc
            .as_ref()
            .map(|d| FlightDocContext {
                doc_key: Some(d.doc.doc_key().to_string()),
                doc_title: Some(d.doc.file_name().to_string()),
                current_page: Some(self.current_page),
            })
            .unwrap_or_default()
    }

    fn handle_a11y_actions(&mut self, ctx: &egui::Context, actions: Vec<A11yAction>) -> bool {
        if actions.is_empty() {
            return false;
        }
        let before = self.garden.home.clone();
        let centre = ctx.content_rect().size() * 0.5;
        let total = self.doc.as_ref().map_or(0, |d| d.doc.page_count());
        for action in actions {
            match action {
                // A dropped PDF can put a password dialog over an open garden.
                A11yAction::SubmitPassword(password) => {
                    if let Some(modal) = self.password_modal.take() {
                        self.open_bytes(ctx, modal.name, modal.bytes, Some(password.as_str()));
                    }
                }
                A11yAction::CancelPassword => {
                    self.password_modal = None;
                }
                A11yAction::Pet(control) => {
                    if self.focus_flight.open || self.password_modal.is_some() {
                        continue;
                    }
                    let now = (current_unix_secs_f64() * 1000.) as i64;
                    let time = ctx.input(|i| i.time);
                    match control {
                        PetControl::Toggle if self.garden.open => self.garden.open = false,
                        PetControl::Toggle => {
                            self.drawer_open = false;
                            self.garden.visit();
                        }
                        _ if !self.garden.open => continue,
                        PetControl::Escape => self.garden.handle_escape(),
                        PetControl::SelectTab(tab) => self.garden.set_tab(tab.index()),
                        PetControl::SelectKind(kind) => self.garden.select_kind(kind, time),
                        PetControl::AdoptWithName(name) => {
                            let kind = self.garden.pick();
                            self.garden.adopt_with_name(kind, Some(name), now, time);
                        }
                        PetControl::Rename(name) => self.garden.rename_pet(&name),
                        PetControl::Care(action) => self.garden.act(action, now, time),
                        PetControl::Wear(acc) => self.garden.select_outfit(acc, time),
                        PetControl::Decorate(decor) => self.garden.select_decor(decor, time),
                        PetControl::ConfirmPurchase => self.garden.confirm_preview(time),
                        PetControl::CancelPurchase => self.garden.cancel_preview(),
                        PetControl::MoveBuddy(x, y) => self.garden.move_buddy(x, y),
                        PetControl::DockBuddy(right, bottom) => self.garden.dock_buddy(right, bottom),
                        PetControl::Collect(wish) => self.garden.collect(wish, now, time),
                        PetControl::StageTurnLeft => self.garden.stage_turn(-0.52, time),
                        PetControl::StageFaceForward => self.garden.stage_turn(0., time),
                        PetControl::StageTurnRight => self.garden.stage_turn(0.52, time),
                        PetControl::StageZoomOut => self.garden.stage_zoom_by(1. / 1.2),
                        PetControl::StageZoomReset => self.garden.stage_reset_zoom(),
                        PetControl::StageZoomIn => self.garden.stage_zoom_by(1.2),
                        PetControl::Buddy(on) => {
                            self.garden.home.hide_buddy = !on;
                            self.garden.home.hidden_on = None;
                        }
                        PetControl::HideBuddyToday => self.garden.hide_buddy_today(now),
                        PetControl::RestoreBuddyToday => self.garden.restore_buddy_today(),
                        PetControl::SetBuddyScale(pct) => self.garden.set_buddy_scale_percent(pct),
                        PetControl::StepBuddyScale(delta) => self.garden.step_buddy_scale(delta),
                        PetControl::ResetBuddy => self.garden.reset_buddy(),
                        PetControl::ReduceMotion(reduced) => {
                            self.garden.home.reduce_motion = reduced
                        }
                        PetControl::ExportModel => self.garden.export_current_model(ctx),
                        PetControl::RequestReset => self.garden.request_reset(),
                        PetControl::ConfirmReset => self.garden.confirm_start_over(),
                        PetControl::CancelReset => self.garden.cancel_reset(),
                        PetControl::StartGame(game) => {
                            self.garden.start_game_a11y(game, now, time)
                        }
                        PetControl::LeaveGame => self.garden.leave_game(),
                        PetControl::PlayAgain => self.garden.play_again(now, time),
                        PetControl::FlipMemoryCard(i) => {
                            self.garden.flip_memory_card(i, now, time)
                        }
                        PetControl::CatchMoveLeft => self.garden.nudge_catch_leaf(-0.12),
                        PetControl::CatchMoveRight => self.garden.nudge_catch_leaf(0.12),
                    }
                }
                _ if self.garden.open => continue,
                A11yAction::ToggleBrandCollapsed => {
                    self.settings.brand_collapsed = !self.settings.brand_collapsed;
                }
                A11yAction::OpenPdf => {
                    self.pending_reads += 1;
                    self.start_loading(tr("正在打开…", "Opening…"));
                    platform::pick_file(&self.inbox, ctx);
                }
                A11yAction::OpenPrint => {
                    self.open_print_modal();
                }
                A11yAction::ClosePrint => {
                    if self.print_modal.busy {
                        self.cancel_print_job();
                    }
                    self.print_modal.open = false;
                }
                A11yAction::PrintNow => {
                    let opts = self
                        .print_modal
                        .build_options(self.current_page, self.current_rotation());
                    self.start_web_print_job(ctx, WebPrintTarget::BrowserPrint, opts);
                }
                A11yAction::ExportPrintPdf => {
                    let opts = self
                        .print_modal
                        .build_options(self.current_page, self.current_rotation());
                    self.start_web_print_job(ctx, WebPrintTarget::SavePdf, opts);
                }
                A11yAction::CancelPrint => {
                    self.cancel_print_job();
                }
                A11yAction::CloseDocument => {
                    self.close_document();
                }
                A11yAction::OpenSample => {
                    self.pending_reads += 1;
                    self.start_loading(tr("正在载入示例…", "Loading the sample…"));
                    platform::fetch_sample(&self.inbox, ctx);
                }
                A11yAction::ToggleFlight => {
                    self.focus_flight.open = !self.focus_flight.open;
                }
                A11yAction::OpenFlightBoarding => {
                    self.focus_flight.open_boarding();
                }
                A11yAction::ToggleNavDrawer => {
                    if self.doc.is_some() {
                        self.nav_drawer_open = !self.nav_drawer_open;
                    }
                }
                A11yAction::CloseNavDrawer => {
                    self.nav_drawer_open = false;
                }
                A11yAction::SelectNavTab(tab) => {
                    if self.doc.is_some() {
                        self.nav_tab = tab.into();
                        self.nav_drawer_open = true;
                    }
                }
                A11yAction::ToggleOutlineExpanded(path) => {
                    if self.outline_expanded.contains(&path) {
                        self.outline_expanded.remove(&path);
                    } else {
                        self.outline_expanded.insert(path);
                    }
                }
                A11yAction::RenameBookmark { id, title } => {
                    self.rename_bookmark(ctx, &id, &title);
                }
                A11yAction::RemoveBookmark(id) => {
                    self.remove_bookmark(ctx, &id);
                }
                A11yAction::UndoBookmarkDelete => {
                    self.undo_bookmark_deletion(ctx);
                }
                A11yAction::DismissBookmarkUndo => {
                    self.pending_bookmark_undo = None;
                }
                A11yAction::ToggleSearch => {
                    if self.doc.is_some() {
                        self.search.toggle();
                    }
                }
                A11yAction::CloseSearch => {
                    self.search.close();
                }
                A11yAction::SetSearchQuery(query) => {
                    if self.search.query != query {
                        self.search.query = query;
                        self.search.clear_results();
                    }
                }
                A11yAction::SearchSubmit { reverse } => {
                    if self.doc.is_some() && !self.search.query.trim().is_empty() {
                        if !self.search.flat_hits.is_empty()
                            && self.search.query.trim() == self.search.last_executed_query
                        {
                            if reverse {
                                self.prev_search_hit();
                            } else {
                                self.next_search_hit();
                            }
                        } else {
                            self.start_search(ctx);
                        }
                    }
                }
                A11yAction::ToggleSearchCaseSensitive => {
                    self.search.case_sensitive = !self.search.case_sensitive;
                    self.search.clear_results();
                    if self.doc.is_some() && !self.search.query.trim().is_empty() {
                        self.start_search(ctx);
                    }
                }
                A11yAction::ToggleSearchRegex => {
                    self.search.regex = !self.search.regex;
                    self.search.clear_results();
                    if self.doc.is_some() && !self.search.query.trim().is_empty() {
                        self.start_search(ctx);
                    }
                }
                A11yAction::PrevSearchHit => {
                    self.prev_search_hit();
                }
                A11yAction::NextSearchHit => {
                    self.next_search_hit();
                }
                A11yAction::ToggleSearchSnippets => {
                    self.search.show_snippets = !self.search.show_snippets;
                }
                A11yAction::JumpToSearchHit(idx) => {
                    self.jump_to_search_hit(idx);
                }
                A11yAction::ToggleBookmark => {
                    if self.doc.is_some() {
                        self.toggle_bookmark_current_page(ctx);
                    }
                }
                A11yAction::RotateCw => {
                    if self.doc.is_some() {
                        self.rotate_cw(ctx);
                    }
                }
                A11yAction::CloseFlight => {
                    self.focus_flight.open = false;
                }
                A11yAction::SelectFlightTab(tab) => {
                    self.focus_flight.tab = tab.into();
                    self.focus_flight.open = true;
                }
                A11yAction::FlightSetFrom(iata) => {
                    if find_airport(&iata).is_some() {
                        if self.focus_flight.to_iata == iata {
                            self.focus_flight.to_iata = self.focus_flight.from_iata.clone();
                        }
                        self.focus_flight.from_iata = iata;
                        self.focus_flight.sync_prefs_to_log();
                        self.settings.flight_log = self.focus_flight.log.clone();
                    }
                }
                A11yAction::FlightSetTo(iata) => {
                    if find_airport(&iata).is_some() {
                        if self.focus_flight.from_iata == iata {
                            self.focus_flight.from_iata = self.focus_flight.to_iata.clone();
                        }
                        self.focus_flight.to_iata = iata;
                        self.focus_flight.mystery_mode = false;
                        self.focus_flight.sync_prefs_to_log();
                        self.settings.flight_log = self.focus_flight.log.clone();
                    }
                }
                A11yAction::FlightSwapRoute => {
                    std::mem::swap(
                        &mut self.focus_flight.from_iata,
                        &mut self.focus_flight.to_iata,
                    );
                    self.focus_flight.sync_prefs_to_log();
                    self.settings.flight_log = self.focus_flight.log.clone();
                }
                A11yAction::FlightRandomRoute => {
                    self.focus_flight.random_salt = self.focus_flight.random_salt.wrapping_add(1);
                    let origin = self.focus_flight.from_airport();
                    let dest = yejian_core::suggest_destination_for_duration(
                        origin,
                        self.focus_flight.duration_mins,
                        self.focus_flight.random_salt,
                    );
                    self.focus_flight.to_iata = dest.iata.to_string();
                    self.focus_flight.mystery_mode = false;
                    self.focus_flight.sync_prefs_to_log();
                    self.settings.flight_log = self.focus_flight.log.clone();
                }
                A11yAction::FlightToggleMystery => {
                    self.focus_flight.mystery_mode = !self.focus_flight.mystery_mode;
                    self.focus_flight.sync_prefs_to_log();
                    self.settings.flight_log = self.focus_flight.log.clone();
                }
                A11yAction::FlightMatchDuration => {
                    let from = self.focus_flight.from_airport();
                    let to = self.focus_flight.to_airport();
                    let dist = yejian_core::great_circle_distance_km(from, to);
                    self.focus_flight.duration_mins = yejian_core::recommended_focus_minutes(dist);
                    self.focus_flight.sync_prefs_to_log();
                    self.settings.flight_log = self.focus_flight.log.clone();
                }
                A11yAction::FlightSetDuration(mins) => {
                    self.focus_flight.duration_mins = mins.clamp(5, 180);
                    self.focus_flight.sync_prefs_to_log();
                    self.settings.flight_log = self.focus_flight.log.clone();
                }
                A11yAction::FlightSetTag(tag) => {
                    self.focus_flight.tag = tag;
                    self.focus_flight.sync_prefs_to_log();
                    self.settings.flight_log = self.focus_flight.log.clone();
                }
                A11yAction::FlightSetSeatsOpen(open) => {
                    self.focus_flight.seats_open = open;
                }
                A11yAction::FlightSetSeat(code) => {
                    if let Some(seat) = yejian_core::find_seat(&code) {
                        self.focus_flight.seat = seat.code.to_string();
                        self.focus_flight.sync_prefs_to_log();
                        self.settings.flight_log = self.focus_flight.log.clone();
                    }
                }
                A11yAction::FlightSetAutoHide(v) => {
                    self.focus_flight.auto_hide_on_takeoff = v;
                    self.focus_flight.sync_prefs_to_log();
                    self.settings.flight_log = self.focus_flight.log.clone();
                }
                A11yAction::FlightTakeoff => {
                    let flight_doc = self.flight_doc_context();
                    if self.focus_flight.start_flight(&flight_doc) {
                        self.settings.flight_log = self.focus_flight.log.clone();
                        self.toast(ctx, tr("专注飞行已起飞", "Focus Flight departed"));
                    }
                }
                A11yAction::FlightSetWindowView(v) => {
                    self.focus_flight.window_view = v;
                }
                A11yAction::FlightTogglePause => {
                    if self.focus_flight.is_running() {
                        self.focus_flight.pause_active_flight();
                    } else {
                        self.focus_flight.resume_active_flight();
                    }
                }
                A11yAction::FlightRequestAbort => {
                    if let Some(flight) = &mut self.focus_flight.active {
                        flight.confirm_abort = true;
                    }
                }
                A11yAction::FlightCancelAbort => {
                    if let Some(flight) = &mut self.focus_flight.active {
                        flight.confirm_abort = false;
                    }
                }
                A11yAction::FlightConfirmDivert | A11yAction::FlightEnd => {
                    if self.focus_flight.complete_active_flight(false).is_some() {
                        self.settings.flight_log = self.focus_flight.log.clone();
                        self.toast(ctx, tr("航班已记为备降", "Flight logged as diverted"));
                    }
                }
                A11yAction::FlightConfirmDiscard => {
                    self.focus_flight.discard_active_flight();
                    self.toast(ctx, tr("已取消本次航程", "Flight discarded"));
                }
                A11yAction::FlightLandedCollect => {
                    self.focus_flight.landed = None;
                }
                A11yAction::FlightLandedOpenPassport => {
                    self.focus_flight.landed = None;
                    self.focus_flight.tab = FlightModalTab::Passport;
                }
                A11yAction::FlightDeleteRecord(id) => {
                    if self.focus_flight.log.remove_record(&id) {
                        self.settings.flight_log = self.focus_flight.log.clone();
                    }
                }
                A11yAction::FlightExportMarkdown => {
                    let md = yejian_core::export_flight_log_markdown(
                        &self.focus_flight.log,
                        crate::i18n::is_en(),
                    );
                    ctx.copy_text(md);
                    self.toast(
                        ctx,
                        tr(
                            "已复制 Markdown 飞行日志到剪贴板",
                            "Copied Markdown flight log to clipboard",
                        ),
                    );
                }
                A11yAction::FlightSetSoundEnabled(enabled) => {
                    let prefs = &mut self.focus_flight.log.sound;
                    prefs.enabled = enabled;
                    if enabled {
                        if prefs.volume == 0 {
                            prefs.volume = 35;
                        }
                        self.focus_flight.request_preview(crate::sound::Cue::Boarding);
                    }
                    self.settings.flight_log = self.focus_flight.log.clone();
                }
                A11yAction::FlightSetSoundVolume(vol) => {
                    self.focus_flight.log.sound.volume = vol.min(100) as u8;
                    self.settings.flight_log = self.focus_flight.log.clone();
                }
                A11yAction::FlightSetSoundCabin(cabin) => {
                    self.focus_flight.log.sound.cabin = cabin;
                    self.settings.flight_log = self.focus_flight.log.clone();
                }
                A11yAction::FlightSetSoundReading(reading) => {
                    self.focus_flight.log.sound.reading = reading;
                    self.settings.flight_log = self.focus_flight.log.clone();
                }
                A11yAction::FlightPreviewCue(cue) => {
                    if self.focus_flight.log.sound.level() > 0.0 {
                        self.focus_flight.request_preview(cue);
                    }
                }
                A11yAction::ToggleDrawer => {
                    self.drawer_open = !self.drawer_open;
                }
                A11yAction::CloseDrawer => {
                    self.drawer_open = false;
                }
                A11yAction::SelectDrawerTab(tab) => {
                    self.drawer_tab = tab.into();
                    self.drawer_open = true;
                }
                A11yAction::SelectBackground(id) => {
                    self.settings.background = id;
                }
                A11yAction::SelectInk(id) => {
                    self.settings.ink = id;
                    let want_key = self.theme_render_key();
                    self.pages
                        .retain(|_, t| matches!(t, PageRenderState::Ready(p) if p.theme_key == want_key));
                }
                A11yAction::PreserveImages(v) => self.settings.preserve_images = v,
                A11yAction::AdaptDiagrams(v) => self.settings.smart_diagram_adaptive = v,
                A11yAction::SetContrast(v) => self.settings.contrast = v.clamp(70, 150) as f32 / 100.,
                A11yAction::SetGamma(v) => self.settings.gamma = v.clamp(70, 140) as f32 / 100.,
                A11yAction::SetSharpen(v) => self.settings.sharpen = v.min(100) as f32 / 100.,
                A11yAction::ResetClarity => self.reset_clarity(),
                A11yAction::SelectTone(tone) => self.settings.ui_tone = tone,
                A11yAction::SelectLang(lang) => {
                    self.settings.lang = lang.id().into();
                    crate::i18n::set_lang(lang);
                    platform::sync_document_lang(lang);
                }
                A11yAction::SetUiScalePercent(pct) => {
                    self.settings.ui_scale = clamp_ui_scale(pct as f32 / 100.0);
                    ctx.set_zoom_factor(self.settings.ui_scale);
                }
                A11yAction::SetScriptSubtitle(v) => {
                    self.settings.script_subtitle = v;
                }
                A11yAction::SetPencilWrites(v) => {
                    self.settings.pencil_writes = v;
                }
                A11yAction::SetSingleKeyShortcuts(v) => {
                    self.settings.single_key_shortcuts = v;
                }
                A11yAction::PrevPage => {
                    if self.current_page > 1 {
                        self.page_jump_editing = false;
                        self.jump_to_page_and_announce(self.current_page - 1, total);
                    }
                }
                A11yAction::NextPage => {
                    if self.current_page < total {
                        self.page_jump_editing = false;
                        self.jump_to_page_and_announce(self.current_page + 1, total);
                    }
                }
                A11yAction::JumpToPage(page) => {
                    if total > 0 {
                        let target = page.clamp(1, total);
                        self.page_jump_editing = false;
                        self.current_page = target;
                        self.jump_to = Some(target);
                    }
                }
                A11yAction::ToggleInk => {
                    if self.doc.is_some() {
                        let dark = self.paper_is_dark();
                        self.ink.toggle(dark);
                    }
                }
                A11yAction::SelectInkBrush(idx) => {
                    if idx < crate::ink::BRUSHES.len() {
                        self.ink.brush = idx;
                        self.ink.brush_chosen = true;
                        self.ink.mode = InkMode::Draw;
                    }
                }
                A11yAction::ToggleInkEraser => {
                    if self.ink.active() {
                        self.ink.mode = if self.ink.mode == InkMode::Erase {
                            InkMode::Draw
                        } else {
                            InkMode::Erase
                        };
                    }
                }
                A11yAction::SelectInkSize(size) => {
                    if size < crate::ink::SIZES.len() {
                        self.ink.size = size;
                        self.ink.mode = InkMode::Draw;
                    }
                }
                A11yAction::InkUndo => {
                    if let Some(doc_key) = self.doc.as_ref().map(|d| d.doc.doc_key().to_string()) {
                        self.apply_ink(ctx, &doc_key, vec![InkEvent::Undo]);
                    }
                }
                A11yAction::InkRedo => {
                    if let Some(doc_key) = self.doc.as_ref().map(|d| d.doc.doc_key().to_string()) {
                        self.apply_ink(ctx, &doc_key, vec![InkEvent::Redo]);
                    }
                }
                A11yAction::RequestClearPage => {
                    if let Some(doc_key) = self.doc.as_ref().map(|d| d.doc.doc_key().to_string()) {
                        self.apply_ink(ctx, &doc_key, vec![InkEvent::RequestClearPage]);
                    }
                }
                A11yAction::ConfirmClearPage => {
                    if let Some((page, _)) = self.ink.confirm_clear_page.take()
                        && let Some(doc_key) =
                            self.doc.as_ref().map(|d| d.doc.doc_key().to_string())
                    {
                        self.apply_ink(ctx, &doc_key, vec![InkEvent::ClearPage(page)]);
                    }
                }
                A11yAction::CancelClearPage => {
                    self.ink.confirm_clear_page = None;
                }
                A11yAction::CloseInk => {
                    if let Some(doc_key) = self.doc.as_ref().map(|d| d.doc.doc_key().to_string()) {
                        self.apply_ink(ctx, &doc_key, vec![InkEvent::Close]);
                    } else {
                        self.ink.mode = InkMode::Off;
                        self.ink.live = None;
                        self.ink.confirm_clear_page = None;
                    }
                }
                A11yAction::ZoomOut => {
                    self.zoom_by_and_announce(ctx, 1.0 / 1.2, centre);
                }
                A11yAction::ZoomIn => {
                    self.zoom_by_and_announce(ctx, 1.2, centre);
                }
                A11yAction::ZoomFit => {
                    self.zoom_by_and_announce(ctx, 1.0 / self.zoom, centre);
                }
                A11yAction::SetZoomPercent(pct) => {
                    let target = (pct as f32 / 100.0).clamp(MIN_ZOOM, MAX_ZOOM);
                    self.zoom_by_and_announce(ctx, target / self.zoom, centre);
                }
                A11yAction::RetryStorageSave => {
                    self.retry_failed_ink_saves(ctx);
                }
                A11yAction::ExportInkBackup => {
                    self.export_ink_backup(ctx);
                }
                A11yAction::ImportInkBackup => {
                    idb::import_backup(&self.ink_storage, ctx);
                }
                A11yAction::DismissStorageError => {
                    self.storage_error = None;
                }
                A11yAction::RetryPageRender(page) => {
                    self.pages.remove(&page);
                    ctx.request_repaint();
                }
            }
        }
        self.garden.home != before
    }

    /// Fast path for the settled reading surface. Interactive panels use exact snapshots.
    ///
    /// Computing this hash before constructing `A11ySnapshot` avoids allocating
    /// `Vec<PageTextSection>` and cloning `self.page_texts` strings on unchanged frames.
    fn a11y_fingerprint(&self) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let mut h = DefaultHasher::new();
        std::mem::discriminant(&self.lang()).hash(&mut h);
        self.settings.brand_collapsed.hash(&mut h);

        let (has_doc, page_count, doc_key) = match &self.doc {
            Some(d) => {
                true.hash(&mut h);
                d.doc.instance_id().hash(&mut h);
                d.doc.file_name().hash(&mut h);
                let count = d.doc.page_count();
                count.hash(&mut h);
                let key = d.doc.doc_key();
                key.hash(&mut h);
                (true, count, Some(key))
            }
            None => {
                false.hash(&mut h);
                (false, 0, None)
            }
        };

        self.current_page.hash(&mut h);
        ((self.zoom * 100.0).round() as u32).hash(&mut h);
        let ink_active = self.ink.active();
        ink_active.hash(&mut h);
        self.nav_drawer_open.hash(&mut h);
        std::mem::discriminant(&self.nav_tab).hash(&mut h);
        self.search.open.hash(&mut h);
        self.is_page_bookmarked(self.current_page).hash(&mut h);
        self.current_rotation().degrees().hash(&mut h);

        if let Some(key) = doc_key
            && ink_active
        {
            true.hash(&mut h);
            let page = self.current_page;
            self.ink.brush.hash(&mut h);
            (self.ink.mode == InkMode::Erase).hash(&mut h);
            self.ink.size.hash(&mut h);
            self.ink_histories
                .get(key)
                .is_some_and(|hist| hist.can_undo_page(page))
                .hash(&mut h);
            self.ink_histories
                .get(key)
                .is_some_and(|hist| hist.can_redo_page(page))
                .hash(&mut h);
            self.strokes
                .get(key)
                .map_or(0usize, |v| v.iter().filter(|s| s.page == page).count())
                .hash(&mut h);
        } else {
            false.hash(&mut h);
        }

        self.ink.confirm_clear_page.hash(&mut h);
        self.drawer_open.hash(&mut h);
        std::mem::discriminant(&self.drawer_tab).hash(&mut h);
        self.settings.background.hash(&mut h);
        self.settings.ink.hash(&mut h);
        ((self.settings.ui_scale * 100.0).round() as u32).hash(&mut h);
        self.settings.script_subtitle.hash(&mut h);
        self.settings.pencil_writes.hash(&mut h);
        self.settings.single_key_shortcuts.hash(&mut h);
        let backup_stroke_count: usize = self.strokes.values().map(Vec::len).sum();
        backup_stroke_count.hash(&mut h);

        self.focus_flight.open.hash(&mut h);
        self.focus_flight.is_flying().hash(&mut h);
        std::mem::discriminant(&self.focus_flight.tab).hash(&mut h);
        self.focus_flight.from_iata.hash(&mut h);
        self.focus_flight.to_iata.hash(&mut h);
        self.focus_flight.duration_mins.hash(&mut h);
        self.focus_flight
            .active
            .as_ref()
            .is_some_and(|f| f.paused)
            .hash(&mut h);
        self.focus_flight
            .active
            .as_ref()
            .map_or(0u64, |f| f.remaining_secs())
            .hash(&mut h);
        self.focus_flight.landed.is_some().hash(&mut h);
        self.focus_flight.log.records.len().hash(&mut h);

        if let Some(m) = &self.password_modal {
            true.hash(&mut h);
            m.name.hash(&mut h);
            m.error_message.hash(&mut h);
        } else {
            false.hash(&mut h);
        }

        if let Some(detail) = &self.storage_error {
            true.hash(&mut h);
            self.idb_unavailable.hash(&mut h);
            detail.hash(&mut h);
        } else {
            false.hash(&mut h);
        }

        let mut failed_count: usize = 0;
        let mut failed_acc: u64 = 0;
        for (&page, state) in &self.pages {
            if let PageRenderState::Failed { error, .. } = state {
                let mut fh = DefaultHasher::new();
                page.hash(&mut fh);
                error.hash(&mut fh);
                failed_acc = failed_acc.wrapping_add(fh.finish());
                failed_count += 1;
            }
        }
        failed_count.hash(&mut h);
        failed_acc.hash(&mut h);

        self.loading.hash(&mut h);
        if let Some(undo) = &self.pending_bookmark_undo {
            true.hash(&mut h);
            undo.entry.id.hash(&mut h);
            undo.entry.page.hash(&mut h);
            undo.entry.title.hash(&mut h);
        } else {
            false.hash(&mut h);
        }
        self.status_announcement.seq.hash(&mut h);
        self.status_announcement.text.hash(&mut h);
        self.status_announcement.assertive.hash(&mut h);

        if has_doc && page_count > 0 {
            let lo = self.visible_pages.0.clamp(1, page_count);
            let hi = self.visible_pages.1.clamp(lo, page_count);
            lo.hash(&mut h);
            hi.hash(&mut h);
            for page in lo..=hi {
                page.hash(&mut h);
                self.page_texts
                    .get(&page)
                    .map(String::as_str)
                    .hash(&mut h);
            }
        }

        h.finish()
    }

    fn sync_a11y(&mut self) -> bool {
        // Modal, game, navigation and search controls have dynamic nested state.
        // Compare their full snapshot rather than maintaining two competing field lists.
        let dynamic = self.garden.open || self.focus_flight.open || self.search.open
            || self.nav_drawer_open || self.drawer_open || self.ink.active();
        let fingerprint = (!dynamic).then(|| self.a11y_fingerprint());
        if fingerprint.is_some() && self.last_a11y_fingerprint == fingerprint {
            return false;
        }
        self.last_a11y_fingerprint = fingerprint;
        let lang = self.lang();
        let (has_doc, doc_name, page_count, doc_key) = match &self.doc {
            Some(d) => (
                true,
                d.doc.file_name().to_string(),
                d.doc.page_count(),
                Some(d.doc.doc_key().to_string()),
            ),
            None => (false, String::new(), 0, None),
        };
        let visible_pages = if has_doc && page_count > 0 {
            let lo = self.visible_pages.0.clamp(1, page_count);
            let hi = self.visible_pages.1.clamp(lo, page_count);
            (lo..=hi)
                .map(|page| PageTextSection {
                    page,
                    text: self.page_texts.get(&page).cloned().unwrap_or_default(),
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut failed_pages: Vec<FailedPageSnapshot> = self
            .pages
            .iter()
            .filter_map(|(&page, state)| match state {
                PageRenderState::Failed { error, .. } => Some(FailedPageSnapshot {
                    page,
                    error: error.clone(),
                }),
                _ => None,
            })
            .collect();
        failed_pages.sort_by_key(|f| f.page);

        let ink_toolbar = if let Some(key) = doc_key.as_deref()
            && self.ink.active()
        {
            let page = self.current_page;
            InkToolbarSnapshot {
                brush: self.ink.brush,
                erasing: self.ink.mode == InkMode::Erase,
                size: self.ink.size,
                can_undo: self
                    .ink_histories
                    .get(key)
                    .is_some_and(|h| h.can_undo_page(page)),
                can_redo: self
                    .ink_histories
                    .get(key)
                    .is_some_and(|h| h.can_redo_page(page)),
                page_stroke_count: self
                    .strokes
                    .get(key)
                    .map_or(0, |v| v.iter().filter(|s| s.page == page).count()),
            }
        } else {
            InkToolbarSnapshot::default()
        };

        let clear_page_confirm = self.ink.confirm_clear_page.map(|(page, stroke_count)| {
            ClearPageConfirmSnapshot { page, stroke_count }
        });
        let password_modal = self.password_modal.as_ref().map(|m| PasswordModalSnapshot {
            file_name: m.name.clone(),
            error_message: m.error_message.clone(),
        });
        let storage_error = self.storage_error.as_ref().map(|detail| StorageErrorSnapshot {
            idb_unavailable: self.idb_unavailable,
            detail: detail.clone(),
        });
        let backup_stroke_count: usize = self.strokes.values().map(Vec::len).sum();
        // A closed panel only exposes flight_flying in the toolbar. Keep reading
        // frames independent of the size of the user's passport and travel log.
        let flight_modal = if self.focus_flight.open {
            let ff = &self.focus_flight;
            let from = ff.from_airport();
            let to = ff.to_airport();
            let route_dist = yejian_core::great_circle_distance_km(from, to);
            let recommended_mins = yejian_core::recommended_focus_minutes(route_dist);

            let (
                paused,
                confirm_abort,
                remaining_secs,
                active_flight_number,
                active_seat,
                active_mystery,
                active_stage,
                altitude_m,
                flight_level,
                ground_speed_kmh,
                flown_km_rounded,
                total_km_rounded,
                pages_read,
                active_doc_title,
            ) = if let Some(f) = ff.active.as_ref() {
                let tel = yejian_core::compute_flight_telemetry(f.distance_km, f.progress());
                (
                    f.paused,
                    f.confirm_abort,
                    f.remaining_secs(),
                    f.flight_number.clone(),
                    f.seat.clone(),
                    f.mystery,
                    Some(tel.stage),
                    tel.altitude_m,
                    tel.flight_level,
                    tel.ground_speed_kmh,
                    tel.flown_km.round().max(0.0) as u32,
                    f.distance_km.round().max(0.0) as u32,
                    f.visited_pages.len(),
                    f.doc_title.clone(),
                )
            } else {
                (
                    false,
                    false,
                    0,
                    String::new(),
                    String::new(),
                    false,
                    None,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    None,
                )
            };

            let landed = ff.landed.as_ref().map(|l| FlightLandedSnapshot {
                flight_number: l.record.flight_number.clone(),
                from_iata: l.record.from_iata.clone(),
                to_iata: l.record.to_iata.clone(),
                seat: l.record.seat.clone(),
                mystery: l.record.mystery,
                distance_km_rounded: l.record.distance_km.round().max(0.0) as u32,
                actual_mins: (l.record.actual_secs / 60).max(1),
                pages_read: l.record.pages_read,
                is_new_city: l.is_new_city,
                upgraded_tier: (l.new_tier != l.prev_tier).then_some(l.new_tier),
            });

            let summary = ff.log.summary();
            let passport = FlightPassportSnapshot {
                tier: summary.tier,
                next_tier_remaining_km: summary.next_tier_km.map(|next| {
                    (next - summary.total_distance_km).max(0.0).round() as u32
                }),
                total_distance_km_rounded: summary.total_distance_km.round().max(0.0) as u32,
                total_focus_secs: summary.total_focus_secs,
                completed_flights: summary.completed_flights,
                unique_cities: summary.unique_cities,
                stamps: summary.stamps,
            };

            let records = ff
                .log
                .records
                .iter()
                .map(|r| FlightRecordSnapshot {
                    id: r.id.clone(),
                    flight_number: r.flight_number.clone(),
                    from_iata: r.from_iata.clone(),
                    to_iata: r.to_iata.clone(),
                    seat: r.seat.clone(),
                    tag: r.tag,
                    date: r.ended_at.get(..10).unwrap_or(&r.ended_at).to_string(),
                    actual_mins: (r.actual_secs / 60).max(1),
                    distance_km_rounded: r.distance_km.round().max(0.0) as u32,
                    pages_read: r.pages_read,
                    completed: r.completed,
                    doc_title: r.doc_title.clone(),
                })
                .collect();

            let sound = FlightSoundSnapshot {
                enabled: ff.log.sound.enabled,
                volume: ff.log.sound.volume,
                cabin: ff.log.sound.cabin,
                reading: ff.log.sound.reading,
                audio_unavailable: ff.audio_unavailable(),
            };

            FlightModalSnapshot {
                tab: ff.tab.into(),
                from_iata: ff.from_iata.clone(),
                to_iata: ff.to_iata.clone(),
                duration_mins: ff.duration_mins,
                seat: ff.seat.clone(),
                tag: ff.tag,
                mystery_mode: ff.mystery_mode,
                auto_hide_on_takeoff: ff.auto_hide_on_takeoff,
                seats_open: ff.seats_open,
                recommended_mins,
                window_view: ff.window_view,
                paused,
                confirm_abort,
                remaining_secs,
                active_flight_number,
                active_seat,
                active_mystery,
                active_stage,
                altitude_m,
                flight_level,
                ground_speed_kmh,
                flown_km_rounded,
                total_km_rounded,
                pages_read,
                active_doc_title,
                has_landed: landed.is_some(),
                landed,
                record_count: ff.log.records.len(),
                passport,
                records,
                sound,
            }
        } else {
            FlightModalSnapshot::default()
        };

        let garden = (self.garden.open && self.password_modal.is_none() && !self.focus_flight.open)
            .then(|| {
                use yejian_core::pet::{Badge, Decor, Outfit};
                let now = (current_unix_secs_f64() * 1000.) as i64;
                let en = lang == Lang::En;
                let home = &self.garden.home;
                let today = yejian_core::pet::local_day(now);
                let hidden_today = home.is_hidden_today(now);
                let active_game = self.garden.active_game_state();
                GardenSnapshot {
                    preview: self.garden.purchase_preview().map(|(name, price, dew)| (name.to_owned(), price, dew)),
                    buddy_position: ((home.buddy.x * 100.).round() as u8, (home.buddy.y * 100.).round() as u8),
                    pet: home.pet.as_ref().map(|pet| {
                        let s = pet.at(now);
                        let stats = crate::trf!(
                            "{} · {} 级 · 饱腹 {:.0} · 心情 {:.0} · 精力 {:.0} · 亲密度 {} · 露珠 {}",
                            "{} · Level {} · Fullness {:.0} · Joy {:.0} · Energy {:.0} · Bond {} · Dew {}",
                            s.name,
                            s.level(),
                            s.full,
                            s.joy,
                            s.energy,
                            s.xp,
                            s.life.dew
                        );
                        let counts_summary = crate::trf!(
                            "摸摸 {} 次 · 喂食 {} 次 · 玩耍 {} 次",
                            "{} pats · {} snacks · {} games",
                            s.count.pet,
                            s.count.feed,
                            s.count.play
                        );
                        let wishes = s.wishes(&today);
                        let l = &s.life;
                        let (pages, books) = (l.pages, l.books);
                        let (hours, streak) = (f64::from(l.focus_minutes) / 60., l.streak);
                        let badges_summary = crate::trf!(
                            "读了 {pages} 页 · 读完 {books} 份 · 专注 {hours:.1} 小时 · 连续 {streak} 天",
                            "{pages} pages · {books} finished · {hours:.1} h focused · {streak}-day streak"
                        );
                        let badges = Badge::ALL
                            .iter()
                            .map(|&badge| {
                                let (name, need) = badge.text(en);
                                let (done, goal) = s.badge_progress(badge);
                                let earned = l.badges.contains(&badge);
                                BadgeSnapshot {
                                    name: name.to_owned(),
                                    need: need.to_owned(),
                                    earned,
                                    progress: format!("{done} / {goal}"),
                                }
                            })
                            .collect();
                        PetSnapshot {
                            name: s.name.clone(),
                            kind: s.kind,
                            stats,
                            counts_summary,
                            asleep: s.asleep,
                            outfit: s.acc,
                            outfits: Outfit::ALL.map(|o| {
                                (o, wardrobe_label(&s, o), s.level() >= o.unlock_at())
                            }),
                            decor: Decor::ALL.map(|d| (d, decor_label(&s, d), s.life.shows(d))),
                            wishes: std::array::from_fn(|i| {
                                let wish = wishes[i];
                                let done = s.wish_progress(wish, &today);
                                let goal = wish.goal();
                                (
                                    format!("{} {done}/{goal}", crate::pet::wish_text(wish)),
                                    done >= goal && !s.wish_granted(i, &today),
                                )
                            }),
                            badges_summary,
                            badges,
                            catch_best: l.catch_best,
                            memory_best: l.memory_best,
                            games_played: l.games,
                        }
                    }),
                    tab: A11yGardenTab::from_index(self.garden.tab()),
                    pick: self.garden.pick(),
                    stage_zoom_percent: self.garden.stage_zoom_percent(),
                    buddy: !home.hide_buddy && !hidden_today,
                    buddy_enabled: !home.hide_buddy,
                    hidden_today,
                    buddy_scale_percent: (home.buddy.scale * 100.).round() as u32,
                    reduced: home.reduce_motion,
                    save_failed: self.garden.save_failed,
                    confirm_reset: self.garden.confirm_reset(),
                    message: self
                        .garden
                        .active_message()
                        .map(|(seq, text)| (seq, text.to_owned())),
                    active_game,
                }
            });
        let nav = if has_doc && self.nav_drawer_open {
            let mut outline_items = Vec::new();
            let has_outline = if let Some(d) = &self.doc {
                if d.outline.is_empty() {
                    false
                } else {
                    let reading_page = crate::shared_ui::outline_reading_page(&d.outline, self.current_page);
                    flatten_visible_outline(
                        &d.outline,
                        reading_page,
                        &self.outline_expanded,
                        "",
                        0,
                        &mut outline_items,
                    );
                    true
                }
            } else {
                false
            };
            let bookmarks = doc_key
                .as_deref()
                .and_then(|key| self.doc_nav.get(key))
                .map(|n| {
                    n.bookmarks
                        .iter()
                        .map(|bm| BookmarkItemSnapshot {
                            id: bm.id.clone(),
                            page: bm.page,
                            title: bm.title.clone(),
                            is_current: bm.page == self.current_page,
                        })
                        .collect()
                })
                .unwrap_or_default();
            NavSnapshot {
                has_outline,
                outline_items,
                bookmarks,
            }
        } else {
            NavSnapshot::default()
        };

        let search = if has_doc && self.search.open {
            SearchSnapshot {
                query: self.search.query.clone(),
                case_sensitive: self.search.case_sensitive,
                regex: self.search.regex,
                searching: self.search.is_searching(),
                searched_pages: self.search.searched_pages,
                total_pages: self.search.total_pages,
                completed: self.search.completed,
                total_matches: self.search.total_matches,
                active_hit_idx: self.search.active_hit_idx,
                show_snippets: self.search.show_snippets,
                error: self.search.error.clone(),
                hits: self
                    .search
                    .flat_hits
                    .iter()
                    .map(|h| SearchHitSnapshot {
                        page: h.page,
                        snippet: h.snippet.clone(),
                        page_matches: h.page_matches,
                    })
                    .collect(),
            }
        } else {
            SearchSnapshot::default()
        };

        let snapshot = A11ySnapshot {
            garden,
            lang,
            brand_collapsed: self.settings.brand_collapsed,
            has_doc,
            doc_name,
            page_count,
            current_page: self.current_page,
            zoom_percent: (self.zoom * 100.0).round() as u32,
            ink_active: self.ink.active(),
            nav_drawer_open: self.nav_drawer_open,
            nav_tab: self.nav_tab.into(),
            nav,
            search_open: self.search.open,
            search,
            current_page_bookmarked: self.is_page_bookmarked(self.current_page),
            rotation_degrees: self.current_rotation().degrees(),
            ink_toolbar,
            clear_page_confirm,
            drawer_open: self.drawer_open,
            drawer_tab: self.drawer_tab.into(),
            background_id: self.settings.background.clone(),
            ink_id: self.settings.ink.clone(),
            preserve_images: self.settings.preserve_images,
            adapt_diagrams: self.settings.smart_diagram_adaptive,
            clarity_percent: [self.settings.contrast, self.settings.gamma, self.settings.sharpen]
                .map(|v| (v * 100.).round() as u32),
            tone: self.settings.ui_tone,
            ui_scale_percent: (self.settings.ui_scale * 100.0).round() as u32,
            script_subtitle: self.settings.script_subtitle,
            pencil_writes: self.settings.pencil_writes,
            single_key_shortcuts: self.settings.single_key_shortcuts,
            backup_stroke_count,
            flight_open: self.focus_flight.open,
            flight_flying: self.focus_flight.is_flying(),
            flight_modal,
            password_modal,
            print_open: self.print_modal.open,
            print_busy: self.print_modal.busy,
            storage_error,
            bookmark_undo: self.pending_bookmark_undo.as_ref().map(|u| BookmarkUndoSnapshot {
                page: u.entry.page,
                title: u.entry.title.clone(),
            }),
            failed_pages,
            loading: self.loading,
            status_announcement: self.status_announcement.clone(),
            visible_pages,
        };
        self.a11y.sync(&snapshot)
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
                glass_ui::focus_ring(
                    ui,
                    &seal_resp,
                    seal,
                    seal.width() * 0.21,
                    palette,
                );
                let tip = if self.settings.brand_collapsed {
                    tr("展开品牌条", "Show the brand bar")
                } else {
                    tr("收起品牌条", "Fold the brand bar")
                };
                seal_resp.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::Button,
                        ui.is_enabled(),
                        !self.settings.brand_collapsed,
                        tip,
                    )
                });
                if seal_resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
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
                    let name = doc.doc.title();
                    crate::icons::document_label(
                        ui,
                        palette,
                        &truncate_label(&name, 36),
                        doc.doc.source_format(),
                        doc.doc.page_count(),
                    );
                }
                ui.add_space(8.0);
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let screen_width = ui.ctx().content_rect().width();
                let compact = screen_width < 460.0;
                let btn_size = if screen_width < 340.0 { 24.0 } else if compact { 26.0 } else { 30.0 };
                ui.spacing_mut().item_spacing.x = if compact { 6.0 } else { 10.0 };
                if compact {
                    // Preserve contrast over text and photographs, as on the wider bar.
                    glass_ui::capsule(ui, palette, true, |ui| {
                        ui.set_height(34.0);
                        if glass_ui::icon_button(
                            ui,
                            IconKind::Appearance,
                            tr("阅读外观", "Reading appearance"),
                            self.drawer_open,
                            palette,
                            30.0,
                        ).clicked() {
                            self.drawer_open = !self.drawer_open;
                        }
                    });
                } else if glass_ui::chip(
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
                    if compact {
                        ui.spacing_mut().item_spacing.x = 2.0;
                    }
                    if glass_ui::icon_button(
                        ui,
                        IconKind::Sparkles,
                        tr("宠物花园", "Pet garden"),
                        self.garden.open,
                        palette,
                        btn_size,
                    )
                    .clicked()
                    {
                        if self.garden.open {
                            self.garden.open = false;
                        } else {
                            self.drawer_open = false;
                            self.garden.visit();
                        }
                    }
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
                        btn_size,
                    )
                    .clicked()
                    {
                        self.focus_flight.open = !self.focus_flight.open;
                    }
                    if glass_ui::icon_button(
                        ui,
                        IconKind::OpenFolder,
                        tr("打开文件", "Open file"),
                        false,
                        palette,
                        btn_size,
                    )
                    .clicked()
                    {
                        self.pending_reads += 1;
                        self.start_loading(tr("正在打开…", "Opening…"));
                        platform::pick_file(&self.inbox, ui.ctx());
                    }
                    if self.doc.is_some() {
                        if glass_ui::icon_button(
                            ui,
                            IconKind::Close,
                            tr("关闭文档", "Close document"),
                            false,
                            palette,
                            btn_size,
                        )
                        .clicked()
                        {
                            self.close_document();
                        }
                        if glass_ui::icon_button(
                            ui,
                            IconKind::Print,
                            tr("打印文档 (⌘P / Ctrl+P)", "Print document (⌘P / Ctrl+P)"),
                            self.print_modal.open,
                            palette,
                            btn_size,
                        )
                        .clicked()
                        {
                            self.open_print_modal();
                        }
                        let is_bm = self.is_page_bookmarked(self.current_page);
                        if glass_ui::icon_button(
                            ui,
                            if is_bm {
                                IconKind::BookmarkFilled
                            } else {
                                IconKind::Bookmark
                            },
                            tr(
                                "收藏/取消当前页书签 (⌘D / Ctrl+D)",
                                "Toggle bookmark on this page (⌘D / Ctrl+D)",
                            ),
                            is_bm,
                            palette,
                            btn_size,
                        )
                        .clicked()
                        {
                            self.toggle_bookmark_current_page(ui.ctx());
                        }
                        if glass_ui::icon_button(
                            ui,
                            IconKind::Search,
                            tr("全文搜索 (⌘F / Ctrl+F)", "Search full text (⌘F / Ctrl+F)"),
                            self.search.open,
                            palette,
                            btn_size,
                        )
                        .clicked()
                        {
                            self.search.toggle();
                        }
                        if glass_ui::icon_button(
                            ui,
                            IconKind::Sidebar,
                            tr("目录与书签导航", "Outline & bookmarks navigator"),
                            self.nav_drawer_open,
                            palette,
                            btn_size,
                        )
                        .clicked()
                        {
                            self.nav_drawer_open = !self.nav_drawer_open;
                        }
                    }
                });
            });
        });
    }

    // -------------------------------------------------------- bottom controls

    fn show_bottom_pill(&mut self, ctx: &egui::Context, palette: &YejianPalette) -> Option<Rect> {
        let Some(doc) = &self.doc else { return None };
        let total = doc.doc.page_count();
        let rotation = self.current_rotation();
        let screen = ctx.content_rect();
        let small = screen.width() < 420.0;
        let button_size = if small { 25.0 } else { 34.0 };
        let inner = egui::Area::new(egui::Id::unique("yejian-web-bottom"))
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
                            self.page_jump_editing = false;
                            self.jump_to_page_and_announce(self.current_page - 1, total);
                        }
                        let page_font_size = if small { 13.0 } else { 15.0 };
                        if self.page_jump_editing {
                            let resp = glass_ui::labeled_text_edit(
                                ui,
                                egui::TextEdit::singleline(&mut self.page_jump_buf)
                                    .desired_width(if small { 28.0 } else { 36.0 })
                                    .font(egui::TextStyle::Monospace),
                                tr("跳转页码", "Jump to page number"),
                                palette,
                            );
                            if self.page_jump_focus_requested {
                                resp.request_focus();
                                self.page_jump_focus_requested = false;
                            }
                            let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
                            let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
                            if esc {
                                self.page_jump_editing = false;
                            } else if enter || resp.lost_focus() {
                                if let Ok(p) = self.page_jump_buf.trim().parse::<u32>() {
                                    let target = p.clamp(1, total.max(1));
                                    self.current_page = target;
                                    self.jump_to_page_and_announce(target, total);
                                }
                                self.page_jump_editing = false;
                            }
                        } else {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!("{}", self.current_page))
                                            .font(kai(page_font_size))
                                            .strong()
                                            .color(palette.text_primary),
                                    )
                                    .frame(false),
                                )
                                .on_hover_text(tr(
                                    "点击输入页码快速跳转",
                                    "Click to type a page number",
                                ))
                                .clicked()
                            {
                                self.page_jump_buf = self.current_page.to_string();
                                self.page_jump_editing = true;
                                self.page_jump_focus_requested = true;
                            }
                        }
                        ui.label(
                            RichText::new(format!("/ {}", total))
                                .font(kai(if small { 12.5 } else { 14.0 }))
                                .color(palette.text_muted),
                        );
                        if b(ui, IconKind::ChevronRight, tr("下一页", "Next page"))
                            && self.current_page < total
                        {
                            self.page_jump_editing = false;
                            self.jump_to_page_and_announce(self.current_page + 1, total);
                        }
                        glass_ui::vdivider(ui, palette, 18.0);
                        if glass_ui::icon_button(
                            ui,
                            IconKind::Pen,
                            if self.settings.single_key_shortcuts {
                                tr(
                                    "手写 (P)：手指、鼠标或 Apple Pencil 书写",
                                    "Handwriting (P): write with a finger, mouse or Apple Pencil",
                                )
                            } else {
                                tr(
                                    "手写 (Alt+Shift+P)：手指、鼠标或 Apple Pencil 书写",
                                    "Handwriting (Alt+Shift+P): write with a finger, mouse or Apple Pencil",
                                )
                            },
                            self.ink.active(),
                            palette,
                            button_size,
                        )
                        .clicked()
                        {
                            let dark = self.paper_is_dark();
                            self.ink.toggle(dark);
                        }
                        if glass_ui::icon_button(
                            ui,
                            IconKind::RotateCw,
                            &crate::trf!(
                                "顺时针旋转 90° (Shift+R · 当前 {}°)",
                                "Rotate 90° clockwise (Shift+R · now {}°)",
                                rotation.degrees()
                            ),
                            rotation != PageRotation::Deg0,
                            palette,
                            button_size,
                        )
                        .clicked()
                        {
                            self.rotate_cw(ctx);
                        }
                        glass_ui::vdivider(ui, palette, 18.0);
                        let centre = ui.ctx().content_rect().size() * 0.5;
                        if b(ui, IconKind::Minus, tr("缩小", "Zoom out")) {
                            self.zoom_by_and_announce(ui.ctx(), 1.0 / 1.2, centre);
                        }
                        ui.label(
                            RichText::new(format!("{:.0}%", self.zoom * 100.0))
                                .size(13.0)
                                .color(palette.text_secondary),
                        );
                        if b(ui, IconKind::Plus, tr("放大", "Zoom in")) {
                            self.zoom_by_and_announce(ui.ctx(), 1.2, centre);
                        }
                        if b(ui, IconKind::FitWidth, tr("适合宽度", "Fit width")) {
                            let r = 1.0 / self.zoom;
                            self.zoom_by_and_announce(ui.ctx(), r, centre);
                        }
                    });
                });
            });
        Some(inner.response.rect)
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
                            self.pending_reads += 1;
                            self.start_loading(tr("正在打开…", "Opening…"));
                            platform::pick_file(&self.inbox, ui.ctx());
                        }
                        Some(StartAction::Sample) => {
                            self.pending_reads += 1;
                            self.start_loading(tr("正在载入示例…", "Loading the sample…"));
                            platform::fetch_sample(&self.inbox, ui.ctx());
                        }
                        Some(StartAction::Pet) => self.garden.visit(),
                        Some(StartAction::Flight) => self.focus_flight.open_boarding(),
                        None => {}
                    }
                });
                ui.add_space(14.0);
                ui.label(RichText::new(tr(
                    "支持 PDF、EPUB、Word、Markdown、图片与漫画。\n文件只在本机打开，不会上传。\niPad 上可通过「分享 → 添加到主屏幕」离线阅读。",
                    "Opens PDF, EPUB, Word, Markdown, pictures and comics.\nFiles stay on this device.\nOn iPad, use Share → Add to Home Screen for offline reading."
                )).size(12.5).color(palette.text_secondary));
            });
        });
    }

    // --------------------------------------------------------- nav drawer

    fn show_nav_drawer(&mut self, ctx: &egui::Context, palette: &YejianPalette) {
        if !self.nav_drawer_open {
            return;
        }
        let Some((total_pages, outline, doc_key)) = self
            .doc
            .as_ref()
            .map(|d| (d.doc.page_count(), d.outline.clone(), d.doc.doc_key().to_string()))
        else {
            return;
        };
        let screen = ctx.content_rect();
        let width = (screen.width() - 24.0).clamp(200.0, 320.0);
        let max_h = drawer_scroll_max_height(screen.height());
        let mut jump_page: Option<u32> = None;
        let mut toggle_bm = false;
        let mut rename_bm: Option<(String, String)> = None;
        let mut remove_bm_id: Option<String> = None;
        let mut close_nav = false;
        let bookmarks: Vec<BookmarkEntry> = self
            .doc_nav
            .get(&doc_key)
            .map(|n| n.bookmarks.clone())
            .unwrap_or_default();
        let current_bookmarked = bookmarks.iter().any(|b| b.page == self.current_page);

        egui::Area::new(egui::Id::unique("yejian-web-nav-drawer"))
            .order(egui::Order::Foreground)
            .anchor(Align2::LEFT_TOP, vec2(12.0, TOP_BAR_H + 4.0))
            .constrain_to(screen)
            .show(ctx, |ui| {
                glass_ui::card(
                    ui,
                    palette.glass(Surface::Panel).radius(22.0),
                    Margin::same(14),
                    |ui| {
                        ui.set_width((width - 28.0).max(160.0));
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr("阅读导航", "Navigator"))
                                    .font(kai(18.0))
                                    .color(palette.text_primary),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if glass_ui::close_button(ui, tr("关闭导航", "Close navigator"), palette)
                                        .clicked()
                                    {
                                        close_nav = true;
                                    }
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(format!(
                                            "{} / {}",
                                            self.current_page,
                                            total_pages.max(1)
                                        ))
                                        .size(11.5)
                                        .monospace()
                                        .color(palette.text_secondary),
                                    );
                                },
                            );
                        });
                        let (rule, _) = ui.allocate_exact_size(
                            vec2(ui.available_width(), 2.0),
                            Sense::hover(),
                        );
                        let filled =
                            self.current_page as f32 / total_pages.max(1) as f32;
                        ui.painter().rect_filled(rule, 1, palette.divider);
                        ui.painter().rect_filled(
                            Rect::from_min_size(
                                rule.min,
                                vec2((rule.width() * filled).max(2.0), 2.0),
                            ),
                            1,
                            palette.accent,
                        );
                        ui.add_space(8.0);

                        let tabs = [
                            (NavTab::Outline, IconKind::Outline, tr("目录", "Outline")),
                            (NavTab::Bookmarks, IconKind::Bookmark, tr("书签", "Bookmarks")),
                        ];
                        let cur = tabs
                            .iter()
                            .position(|(t, _, _)| *t == self.nav_tab)
                            .unwrap_or(0);
                        let segs: Vec<Seg<'_>> = tabs
                            .iter()
                            .map(|(_, icon, label)| Seg::icon(*icon, label))
                            .collect();
                        if let Some(i) = glass_ui::segmented(
                            ui,
                            "web-nav-tabs",
                            &segs,
                            cur,
                            palette,
                            32.0,
                            true,
                        ) {
                            self.nav_tab = tabs[i].0;
                        }
                        ui.add_space(8.0);

                        match self.nav_tab {
                            NavTab::Outline => {
                                if outline.is_empty() {
                                    ui.add_space(16.0);
                                    ui.vertical_centered(|ui| {
                                        let (r, _) = ui
                                            .allocate_exact_size(Vec2::splat(42.0), Sense::hover());
                                        ui.painter().circle_filled(
                                            r.center(),
                                            20.0,
                                            palette.accent.gamma_multiply(0.12),
                                        );
                                        paint_icon(
                                            ui.painter(),
                                            r.shrink(10.0),
                                            IconKind::Outline,
                                            palette.accent,
                                        );
                                        ui.add_space(6.0);
                                        ui.label(
                                            RichText::new(tr(
                                                "此文档没有内嵌目录",
                                                "No embedded outline",
                                            ))
                                            .strong()
                                            .size(13.5)
                                            .color(palette.text_primary),
                                        );
                                        ui.label(
                                            RichText::new(tr(
                                                "按 ⌘D / Ctrl+D 收藏当前页，在书签中快速返回。",
                                                "Press ⌘D / Ctrl+D to bookmark pages for quick return.",
                                            ))
                                            .size(11.5)
                                            .color(palette.text_secondary),
                                        );
                                        ui.add_space(8.0);
                                        if glass_ui::chip(
                                            ui,
                                            Some(IconKind::Bookmark),
                                            tr("查看书签", "View bookmarks"),
                                            true,
                                            palette,
                                            28.0,
                                        )
                                        .clicked()
                                        {
                                            self.nav_tab = NavTab::Bookmarks;
                                        }
                                    });
                                    ui.add_space(10.0);
                                } else {
                                    let reading_page = crate::shared_ui::outline_reading_page(
                                        &outline,
                                        self.current_page,
                                    );
                                    egui::ScrollArea::vertical()
                                        .id_salt(("web-outline-scroll", &doc_key))
                                        .max_height(max_h)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            let resp = crate::shared_ui::render_outline_tree(
                                                ui,
                                                &outline,
                                                (reading_page > 0).then_some(reading_page),
                                                palette,
                                                &|path| self.outline_expanded.contains(path),
                                            );
                                            if let Some(path) = resp.toggle_path
                                                && !self.outline_expanded.remove(&path)
                                            {
                                                self.outline_expanded.insert(path);
                                            }
                                            if let Some(page) = resp.jump_page {
                                                jump_page = Some(page);
                                            }
                                        });
                                }
                            }
                            NavTab::Bookmarks => {
                                ui.horizontal(|ui| {
                                    let icon = if current_bookmarked {
                                        IconKind::BookmarkFilled
                                    } else {
                                        IconKind::Bookmark
                                    };
                                    let label = if current_bookmarked {
                                        tr("已收藏本页", "Bookmarked")
                                    } else {
                                        tr("收藏当前页", "Bookmark page")
                                    };
                                    if glass_ui::chip(
                                        ui,
                                        Some(icon),
                                        label,
                                        current_bookmarked,
                                        palette,
                                        28.0,
                                    )
                                    .on_hover_text(tr(
                                        "收藏或取消当前页书签 (⌘D / Ctrl+D)",
                                        "Toggle bookmark on current page (⌘D / Ctrl+D)",
                                    ))
                                    .clicked()
                                    {
                                        toggle_bm = true;
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(crate::trf!(
                                                    "{} 条",
                                                    "{} saved",
                                                    bookmarks.len()
                                                ))
                                                .size(11.5)
                                                .color(palette.text_muted),
                                            );
                                        },
                                    );
                                });
                                ui.add_space(6.0);
                                if bookmarks.is_empty() {
                                    ui.add_space(16.0);
                                    ui.vertical_centered(|ui| {
                                        let (r, _) = ui
                                            .allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                                        paint_icon(
                                            ui.painter(),
                                            r.shrink(6.0),
                                            IconKind::Bookmark,
                                            palette.accent,
                                        );
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(tr("还没有书签", "No bookmarks yet"))
                                                .size(13.5)
                                                .strong()
                                                .color(palette.text_primary),
                                        );
                                        ui.label(
                                            RichText::new(tr(
                                                "点击上方按钮或按 ⌘D / Ctrl+D 收藏页面。",
                                                "Tap above or press ⌘D / Ctrl+D to save a page.",
                                            ))
                                            .size(11.5)
                                            .color(palette.text_secondary),
                                        );
                                    });
                                    ui.add_space(10.0);
                                } else {
                                    egui::ScrollArea::vertical()
                                        .id_salt(("web-bookmarks-scroll", &doc_key))
                                        .max_height((max_h - 36.0).max(80.0))
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            egui::Frame::new()
                                                .inner_margin(Margin::symmetric(4, 4))
                                                .show(ui, |ui| {
                                                    ui.spacing_mut().item_spacing.y = 4.0;
                                                    for bm in &bookmarks {
                                                        let active = bm.page == self.current_page;
                                                        let editing = self
                                                            .editing_bookmark_id
                                                            .as_deref()
                                                            == Some(bm.id.as_str());
                                                        let is_default =
                                                            is_default_bookmark_title(
                                                                bm.page,
                                                                &bm.title,
                                                            );
                                                        let title = if is_default {
                                                            crate::trf!(
                                                                "第 {} 页",
                                                                "Page {}",
                                                                bm.page
                                                            )
                                                        } else {
                                                            format!(
                                                                "P.{} · {}",
                                                                bm.page,
                                                                bm.title.trim()
                                                            )
                                                        };
                                                        ui.horizontal(|ui| {
                                                            ui.spacing_mut().item_spacing.x = 4.0;
                                                            let row_w =
                                                                (ui.available_width() - 62.0)
                                                                    .max(80.0);
                                                            let resp = glass_ui::nav_row(
                                                                ui,
                                                                vec2(row_w, 32.0),
                                                                &title,
                                                                active,
                                                                palette,
                                                                |ui, rect, _resp| {
                                                                    let clip = Rect::from_min_max(
                                                                        pos2(
                                                                            rect.left() + 10.0,
                                                                            rect.top(),
                                                                        ),
                                                                        pos2(
                                                                            (rect.right() - 8.0)
                                                                                .max(
                                                                                    rect.left()
                                                                                        + 12.0,
                                                                                ),
                                                                            rect.bottom(),
                                                                        ),
                                                                    );
                                                                    ui.painter()
                                                                        .with_clip_rect(clip)
                                                                        .text(
                                                                            pos2(
                                                                                clip.left(),
                                                                                rect.center().y,
                                                                            ),
                                                                            Align2::LEFT_CENTER,
                                                                            &title,
                                                                            egui::FontId::proportional(
                                                                                12.5,
                                                                            ),
                                                                            if active {
                                                                                palette.accent
                                                                            } else {
                                                                                palette.text_primary
                                                                            },
                                                                        );
                                                                },
                                                            );
                                                            if resp.on_hover_text(&title).clicked()
                                                            {
                                                                jump_page = Some(bm.page);
                                                            }
                                                            if glass_ui::icon_button(
                                                                ui,
                                                                IconKind::Pen,
                                                                tr("重命名书签", "Rename bookmark"),
                                                                editing,
                                                                palette,
                                                                26.0,
                                                            )
                                                            .clicked()
                                                            {
                                                                if editing {
                                                                    self.editing_bookmark_id = None;
                                                                    self.editing_bookmark_focus_requested = false;
                                                                } else {
                                                                    self.editing_bookmark_id =
                                                                        Some(bm.id.clone());
                                                                    self.editing_bookmark_title_draft =
                                                                        if is_default {
                                                                            String::new()
                                                                        } else {
                                                                            bm.title.trim().to_owned()
                                                                        };
                                                                    self.editing_bookmark_focus_requested = true;
                                                                }
                                                            }
                                                            if glass_ui::icon_button(
                                                                ui,
                                                                IconKind::Trash,
                                                                tr("删除书签", "Delete bookmark"),
                                                                false,
                                                                palette,
                                                                26.0,
                                                            )
                                                            .clicked()
                                                            {
                                                                remove_bm_id = Some(bm.id.clone());
                                                            }
                                                        });
                                                        if self.editing_bookmark_id.as_deref()
                                                            == Some(bm.id.as_str())
                                                        {
                                                            let hint = crate::trf!(
                                                                "第 {} 页",
                                                                "Page {}",
                                                                bm.page
                                                            );
                                                            let label = crate::trf!(
                                                                "第 {} 页书签名称",
                                                                "Bookmark title for page {}",
                                                                bm.page
                                                            );
                                                            let edit_resp = glass_ui::labeled_text_edit(
                                                                ui,
                                                                egui::TextEdit::singleline(
                                                                    &mut self
                                                                        .editing_bookmark_title_draft,
                                                                )
                                                                .desired_width(f32::INFINITY)
                                                                .hint_text(&hint),
                                                                &label,
                                                                palette,
                                                            );
                                                            if self.editing_bookmark_focus_requested
                                                            {
                                                                edit_resp.request_focus();
                                                                self.editing_bookmark_focus_requested = false;
                                                            }
                                                            let pressed_enter = (edit_resp
                                                                .has_focus()
                                                                || edit_resp.lost_focus())
                                                                && ui.input(|i| {
                                                                    i.key_pressed(egui::Key::Enter)
                                                                });
                                                            let pressed_escape = (edit_resp
                                                                .has_focus()
                                                                || edit_resp.lost_focus())
                                                                && ui.input(|i| {
                                                                    i.key_pressed(egui::Key::Escape)
                                                                });
                                                            let mut decision: Option<bool> = None;
                                                            if pressed_escape {
                                                                ui.input_mut(|i| {
                                                                    i.consume_key(
                                                                        egui::Modifiers::NONE,
                                                                        egui::Key::Escape,
                                                                    );
                                                                });
                                                                decision = Some(false);
                                                            } else if pressed_enter {
                                                                decision = Some(true);
                                                            }
                                                            ui.horizontal(|ui| {
                                                                if glass_ui::chip(
                                                                    ui,
                                                                    None,
                                                                    tr("保存", "Save"),
                                                                    true,
                                                                    palette,
                                                                    24.0,
                                                                )
                                                                .clicked()
                                                                {
                                                                    decision = Some(true);
                                                                }
                                                                if glass_ui::chip(
                                                                    ui,
                                                                    None,
                                                                    tr("取消", "Cancel"),
                                                                    false,
                                                                    palette,
                                                                    24.0,
                                                                )
                                                                .clicked()
                                                                {
                                                                    decision = Some(false);
                                                                }
                                                            });
                                                            if let Some(save) = decision {
                                                                if save {
                                                                    rename_bm = Some((
                                                                        bm.id.clone(),
                                                                        self.editing_bookmark_title_draft
                                                                            .trim()
                                                                            .to_owned(),
                                                                    ));
                                                                }
                                                                self.editing_bookmark_id = None;
                                                                self.editing_bookmark_focus_requested = false;
                                                            }
                                                        }
                                                    }
                                                });
                                        });
                                }
                            }
                        }
                    },
                );
            });

        if close_nav {
            self.nav_drawer_open = false;
        }
        if let Some(p) = jump_page {
            self.current_page = p.clamp(1, total_pages.max(1));
            self.jump_to = Some(self.current_page);
        }
        if toggle_bm {
            self.toggle_bookmark_current_page(ctx);
        }
        if let Some((id, title)) = rename_bm {
            self.rename_bookmark(ctx, &id, &title);
        }
        if let Some(id) = remove_bm_id {
            self.remove_bookmark(ctx, &id);
        }
    }

    // ------------------------------------------------------- search overlay

    fn show_search_overlay(
        &mut self,
        ctx: &egui::Context,
        drawer_rect: Option<Rect>,
        palette: &YejianPalette,
    ) {
        if !self.search.open || self.doc.is_none() {
            return;
        }
        let screen = ctx.content_rect();
        let right_inset = drawer_rect.map_or(0.0, |r| (screen.right() - r.left()).max(0.0) + 8.0);
        let available = screen.width() - right_inset - 24.0;
        let width = available.clamp(240.0, 420.0).min((screen.width() - 16.0).max(200.0));
        let pos = pos2(
            (screen.right() - right_inset - width - 12.0).max(screen.left() + 8.0),
            screen.top() + TOP_BAR_H + 6.0,
        );

        let mut run_search = false;
        let mut next_hit = false;
        let mut prev_hit = false;
        let mut jump_idx: Option<usize> = None;
        let mut close_search = false;

        egui::Area::new(egui::Id::unique("yejian-web-search"))
            .fixed_pos(pos)
            .order(egui::Order::Foreground)
            .constrain_to(screen)
            .show(ctx, |ui| {
                floating_glass(ui, palette, 18.0, Margin::symmetric(12, 10), |ui| {
                    ui.set_width((width - 24.0).max(160.0));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let find = glass_ui::icon_button(
                            ui,
                            IconKind::Search,
                            tr("查找 (Enter)", "Find (Enter)"),
                            false,
                            palette,
                            28.0,
                        );
                        let search_label = tr("搜索全文", "Search document");
                        let input = glass_ui::labeled_text_edit(
                            ui,
                            egui::TextEdit::singleline(&mut self.search.query)
                                .desired_width((ui.available_width() - 116.0).max(56.0))
                                .margin(Margin::symmetric(9, 6))
                                .hint_text(search_label),
                            search_label,
                            palette,
                        );
                        let enter = (input.lost_focus() || input.has_focus())
                            && ctx.input(|i| i.key_pressed(egui::Key::Enter));
                        if self.search.focus_requested || enter || find.clicked() {
                            input.request_focus();
                            self.search.focus_requested = false;
                        }
                        let case = glass_ui::chip(
                            ui,
                            None,
                            "Aa",
                            self.search.case_sensitive,
                            palette,
                            26.0,
                        )
                        .on_hover_text(tr("区分大小写", "Match case"))
                        .clicked();
                        let regex =
                            glass_ui::chip(ui, None, ".*", self.search.regex, palette, 26.0)
                                .on_hover_text(tr("正则表达式", "Regular expression"))
                                .clicked();
                        self.search.case_sensitive ^= case;
                        self.search.regex ^= regex;
                        if glass_ui::close_button(
                            ui,
                            tr("关闭搜索 (Esc)", "Close search (Esc)"),
                            palette,
                        )
                        .clicked()
                        {
                            close_search = true;
                        }

                        if input.changed() || case || regex {
                            self.search.clear_results();
                        }
                        if !self.search.query.trim().is_empty()
                            && (enter || find.clicked() || case || regex)
                        {
                            if !self.search.flat_hits.is_empty()
                                && self.search.query.trim() == self.search.last_executed_query
                                && !case
                                && !regex
                            {
                                if enter && ctx.input(|i| i.modifiers.shift) {
                                    prev_hit = true;
                                } else {
                                    next_hit = true;
                                }
                            } else {
                                run_search = true;
                            }
                        }
                    });

                    if self.search.is_searching() {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0).color(palette.accent));
                            ui.label(
                                RichText::new(crate::trf!(
                                    "正在查找… {} / {} 页",
                                    "Searching… {} / {} pages",
                                    self.search.searched_pages,
                                    self.search.total_pages
                                ))
                                .size(12.0)
                                .color(palette.text_secondary),
                            );
                        });
                    } else if let Some(err) = &self.search.error {
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(RichText::new(err).size(12.0).color(palette.danger))
                                .truncate(),
                        )
                        .on_hover_text(err);
                    }

                    if !self.search.flat_hits.is_empty() {
                        ui.add_space(4.0);
                        let idx = self.search.active_hit_idx;
                        let hit_count = self.search.flat_hits.len();
                        let total_matches = self.search.total_matches;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            ui.label(
                                RichText::new(format!("{} / {hit_count}", idx + 1))
                                    .monospace()
                                    .size(12.5)
                                    .color(palette.accent),
                            );
                            if total_matches == SEARCH_MAX_MATCHES && ui.available_width() > 210.0 {
                                ui.label(
                                    RichText::new(tr("已达上限", "Limit reached"))
                                        .size(11.5)
                                        .color(palette.text_secondary),
                                );
                            }
                            if ui.available_width() > 175.0
                                && let Some(hit) = self.search.active_hit()
                            {
                                ui.label(
                                    RichText::new(crate::trf!("第 {} 页", "Page {}", hit.page))
                                        .size(12.0)
                                        .color(palette.text_secondary),
                                );
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if glass_ui::icon_button(
                                        ui,
                                        IconKind::ChevronDown,
                                        tr("展开或收起匹配列表", "Show or hide matches"),
                                        self.search.show_snippets,
                                        palette,
                                        26.0,
                                    )
                                    .clicked()
                                    {
                                        self.search.show_snippets = !self.search.show_snippets;
                                    }
                                    glass_ui::vdivider(ui, palette, 16.0);
                                    if glass_ui::icon_button(
                                        ui,
                                        IconKind::ChevronRight,
                                        tr("下一处 (Enter)", "Next match (Enter)"),
                                        false,
                                        palette,
                                        26.0,
                                    )
                                    .clicked()
                                    {
                                        next_hit = true;
                                    }
                                    if glass_ui::icon_button(
                                        ui,
                                        IconKind::ChevronLeft,
                                        tr("上一处 (Shift+Enter)", "Previous match (Shift+Enter)"),
                                        false,
                                        palette,
                                        26.0,
                                    )
                                    .clicked()
                                    {
                                        prev_hit = true;
                                    }
                                },
                            );
                        });

                        if self.search.show_snippets {
                            glass_ui::hdivider(ui, palette);
                            jump_idx = crate::shared_ui::search_results(
                                ui, &self.search.flat_hits, idx, self.search.request_id, palette,
                            );
                        }
                    } else if self.search.completed && self.search.error.is_none() {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(tr(
                                "未找到匹配项，试试更短的关键词。",
                                "No matches. Try a shorter phrase.",
                            ))
                            .size(12.0)
                            .color(palette.text_secondary),
                        );
                    }
                });
            });

        if close_search {
            self.search.close();
        } else if run_search {
            self.start_search(ctx);
        } else if let Some(i) = jump_idx {
            self.jump_to_search_hit(i);
        } else if next_hit {
            self.next_search_hit();
        } else if prev_hit {
            self.prev_search_hit();
        }
    }

    // ------------------------------------------------------------- drawer

    fn show_drawer(&mut self, ctx: &egui::Context, palette: &YejianPalette) -> (bool, Rect) {
        let screen = ctx.content_rect();
        let width = (screen.width() - 24.0).clamp(120.0, 356.0);
        let mut changed = false;
        let mut reset_clicked = false;
        let inner = egui::Area::new(egui::Id::unique("yejian-web-drawer"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_TOP, vec2(-12.0, TOP_BAR_H + 4.0))
            .constrain_to(screen)
            .show(ctx, |ui| {
                let max_h = drawer_scroll_max_height(screen.height());
                glass_ui::card(
                    ui,
                    palette.glass(Surface::Panel).radius(22.0),
                    Margin::same(16),
                    |ui| {
                        ui.set_width((width - 32.0).max(88.0));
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
                            (
                                DrawerTab::Backdrop,
                                Seg::text(tr("背景", "Backdrop")).badge("24"),
                            ),
                            (DrawerTab::Ink, Seg::text(tr("纸墨", "Ink")).badge("15")),
                            (DrawerTab::Clarity, Seg::text(tr("清晰", "Clarity"))),
                            (DrawerTab::Interface, Seg::text(tr("界面", "Interface"))),
                        ];
                        let segs: Vec<Seg<'_>> = tabs.iter().map(|(_, s)| *s).collect();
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
                            .id_salt(("web-drawer-scroll", self.drawer_tab as u8))
                            .max_height(max_h)
                            .show(ui, |ui| match self.drawer_tab {
                                DrawerTab::Backdrop => changed |= self.backdrop_grid(ui, palette),
                                DrawerTab::Ink => changed |= self.ink_grid(ui, palette),
                                DrawerTab::Clarity => changed |= self.clarity_tab(ui, palette),
                                DrawerTab::Interface => changed |= self.interface_tab(ui, palette),
                            });

                        // Sticky summary footer with live paper/ink sample and Reset button.
                        ui.add_space(6.0);
                        glass_ui::hdivider(ui, palette);
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let paper = self.paper_ink();
                            let bg = self.background();
                            let (sample, _) =
                                ui.allocate_exact_size(vec2(30.0, 26.0), Sense::hover());
                            ui.painter()
                                .rect_filled(sample, 6, hex_to_color32(&paper.paper.hex));
                            ui.painter().rect_stroke(
                                sample,
                                6,
                                Stroke::new(1.0, palette.border_subtle),
                                StrokeKind::Inside,
                            );
                            ui.painter().text(
                                sample.center(),
                                Align2::CENTER_CENTER,
                                "Aa",
                                kai(14.0),
                                hex_to_color32(&paper.ink.hex),
                            );
                            let summary = format!(
                                "{}  /  {}",
                                tr(bg.name_zh, bg.name_en),
                                if crate::i18n::is_en() {
                                    &paper.name_en
                                } else {
                                    &paper.name_zh
                                }
                            );
                            let label_w = (ui.available_width() - 84.0).max(40.0);
                            ui.allocate_ui(vec2(label_w, 26.0), |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&summary)
                                            .size(12.0)
                                            .color(palette.text_primary),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&summary);
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if glass_ui::chip(
                                        ui,
                                        None,
                                        tr("恢复默认", "Reset"),
                                        false,
                                        palette,
                                        26.0,
                                    )
                                    .on_hover_text(tr(
                                        "重置背景、纸墨与清晰度为默认设置",
                                        "Reset backdrop, ink and clarity to defaults",
                                    ))
                                    .clicked()
                                    {
                                        reset_clicked = true;
                                    }
                                },
                            );
                        });
                    },
                );
            });
        if reset_clicked {
            self.reset_appearance_to_defaults();
            self.toast(
                ctx,
                tr("已恢复默认阅读外观", "Reading appearance reset to defaults"),
            );
            changed = true;
        }
        (changed, inner.response.rect)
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

        // Smart images quick toggle (matching Desktop Ink tab).
        glass_ui::section(ui, palette, Margin::symmetric(10, 7), |ui| {
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                paint_icon(ui.painter(), ir, IconKind::Sparkles, palette.accent_warm);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(
                        RichText::new(tr("智能保图", "Smart images"))
                            .size(12.5)
                            .strong()
                            .color(palette.text_primary),
                    );
                    ui.label(
                        RichText::new(tr("保护图表与照片原色", "Keep original colors"))
                            .size(11.0)
                            .color(palette.text_secondary),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if glass_ui::switch(ui, &mut self.settings.preserve_images, palette).changed() {
                        changed = true;
                    }
                });
            });
        });

        ui.add_space(10.0);
        ui.label(
            RichText::new(tr("页面纸墨", "Page inks"))
                .size(12.5)
                .strong()
                .color(palette.text_primary),
        );
        ui.add_space(6.0);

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

        // Custom paper & ink color pickers (matching Desktop Ink tab).
        ui.add_space(10.0);
        ui.label(
            RichText::new(tr("自定义纸墨", "Custom ink"))
                .size(12.5)
                .strong()
                .color(palette.text_primary),
        );
        ui.add_space(6.0);

        let current_resolved = self.paper_ink();
        let preview = |text: &str, fallback: &str| {
            yejian_core::normalize_hex_color(text)
                .map(|c| hex_to_color32(&c.hex))
                .unwrap_or_else(|_| hex_to_color32(fallback))
        };
        let mut paper_c = preview(&self.settings.custom_paper_hex, &current_resolved.paper.hex);
        let mut ink_c = preview(&self.settings.custom_ink_hex, &current_resolved.ink.hex);

        let (prev_rect, prev_resp) =
            ui.allocate_exact_size(vec2((ui.available_width() - 4.0).max(80.0), 62.0), Sense::click());
        ui.painter()
            .rect_filled(prev_rect, CornerRadius::same(12), paper_c);
        ui.painter().text(
            pos2(prev_rect.left() + 12.0, prev_rect.top() + 8.0),
            Align2::LEFT_TOP,
            tr("Aa  静心阅读", "Aa  Quiet reading"),
            egui::FontId::proportional(17.0),
            ink_c,
        );
        ui.painter().line_segment(
            [
                pos2(prev_rect.left() + 12.0, prev_rect.bottom() - 20.0),
                pos2(prev_rect.right() - 18.0, prev_rect.bottom() - 20.0),
            ],
            Stroke::new(1.5, ink_c.linear_multiply(0.42)),
        );
        ui.painter().line_segment(
            [
                pos2(prev_rect.left() + 12.0, prev_rect.bottom() - 12.0),
                pos2((prev_rect.right() - 60.0).max(prev_rect.left() + 24.0), prev_rect.bottom() - 12.0),
            ],
            Stroke::new(1.5, ink_c.linear_multiply(0.28)),
        );
        let custom_selected = self.settings.ink == "custom";
        let ring = if custom_selected {
            Stroke::new(2.0, palette.accent)
        } else if prev_resp.hovered() {
            Stroke::new(1.5, palette.border_strong)
        } else {
            Stroke::new(1.0, palette.border_subtle)
        };
        ui.painter()
            .rect_stroke(prev_rect, CornerRadius::same(12), ring, StrokeKind::Inside);

        ui.add_space(6.0);
        let mut custom_changed = prev_resp.clicked();
        ui.columns(2, |columns| {
            for (col, label, color, hex) in [
                (
                    0,
                    tr("纸张", "Paper"),
                    &mut paper_c,
                    &mut self.settings.custom_paper_hex,
                ),
                (
                    1,
                    tr("文字", "Ink"),
                    &mut ink_c,
                    &mut self.settings.custom_ink_hex,
                ),
            ] {
                let ui = &mut columns[col];
                ui.label(
                    RichText::new(label)
                        .size(12.0)
                        .color(palette.text_secondary),
                );
                ui.horizontal(|ui| {
                    if ui.color_edit_button_srgba(color).changed() {
                        *hex = color32_to_hex(*color);
                        custom_changed = true;
                    }
                    let edit = ui.add(
                        egui::TextEdit::singleline(hex)
                            .desired_width(64.0)
                            .font(egui::TextStyle::Monospace),
                    );
                    if edit.lost_focus()
                        || (edit.changed() && hex.trim().trim_start_matches('#').len() == 6)
                    {
                        custom_changed = true;
                    }
                });
            }
        });
        match (
            yejian_core::normalize_hex_color(&self.settings.custom_paper_hex),
            yejian_core::normalize_hex_color(&self.settings.custom_ink_hex),
        ) {
            (Ok(paper), Ok(ink)) => {
                let ratio = web_contrast_ratio(hex_to_color32(&paper.hex), hex_to_color32(&ink.hex));
                let hint = if ratio < 4.5 {
                    crate::trf!(
                        "对比度 {ratio:.1}∶1，建议拉开纸墨明暗差。",
                        "Contrast {ratio:.1}∶1 · Try a lighter or darker ink."
                    )
                } else {
                    crate::trf!(
                        "纸墨对比度 {ratio:.1}∶1",
                        "Paper and ink contrast {ratio:.1}∶1"
                    )
                };
                ui.label(RichText::new(hint).size(11.5).color(if ratio < 4.5 {
                    palette.accent_warm
                } else {
                    palette.text_secondary
                }));
                if custom_changed {
                    self.settings.custom_paper_hex = paper.hex;
                    self.settings.custom_ink_hex = ink.hex;
                    self.settings.ink = "custom".to_string();
                    changed = true;
                }
            }
            _ => {
                ui.label(
                    RichText::new(tr(
                        "请输入有效的颜色，如 #FAF3E0。",
                        "Use a valid color such as #FAF3E0.",
                    ))
                    .size(11.5)
                    .color(palette.danger),
                );
            }
        }

        changed
    }

    fn clarity_tab(&mut self, ui: &mut egui::Ui, palette: &YejianPalette) -> bool {
        let mut changed = false;

        ui.label(
            RichText::new(tr("智能保图与图表护眼", "Smart images & gentle charts"))
                .size(12.5)
                .strong()
                .color(palette.text_primary),
        );
        ui.add_space(6.0);

        glass_ui::section(ui, palette, Margin::same(10), |ui| {
            if glass_ui::switch_row(
                ui,
                &mut self.settings.preserve_images,
                RichText::new(tr("保留插图原色", "Preserve images")).size(12.5),
                palette,
            )
            .changed()
            {
                changed = true;
            }
            ui.label(
                RichText::new(tr(
                    "深色或双色主题下，自动检测嵌入插图与照片区域并保留原始色彩，文字与公式保持线性光锐利笔划。",
                    "On dark or duotone themes, embedded figures and photos are detected and kept in their original colors, while text and formulas stay crisp.",
                ))
                .size(11.0)
                .color(palette.text_secondary),
            );

            ui.add_space(8.0);
            ui.add_enabled_ui(self.settings.preserve_images, |ui| {
                if glass_ui::switch_row(
                    ui,
                    &mut self.settings.smart_diagram_adaptive,
                    RichText::new(tr("柔化图表白底", "Adaptive diagrams")).size(12.5),
                    palette,
                )
                .changed()
                {
                    changed = true;
                }
                ui.label(
                    RichText::new(tr(
                        "柔化论文折线图/柱状图的纯白底色以融入深色纸面，同时完整保留彩色数据线条。",
                        "Softens the white backgrounds of line and bar charts so they blend into dark paper, while keeping colored data lines intact.",
                    ))
                    .size(11.0)
                    .color(palette.text_secondary),
                );
            });
        });

        ui.add_space(12.0);
        ui.label(
            RichText::new(tr("字迹锐度与对比调节", "Text sharpness & contrast"))
                .size(12.5)
                .strong()
                .color(palette.text_primary),
        );
        ui.add_space(6.0);

        glass_ui::section(ui, palette, Margin::same(10), |ui| {
            if web_clarity_slider(
                ui,
                tr("对比度", "Contrast"),
                &mut self.settings.contrast,
                0.70..=1.50,
                palette,
            ) {
                changed = true;
            }
            ui.add_space(6.0);
            if web_clarity_slider(
                ui,
                tr("伽马曲线", "Gamma"),
                &mut self.settings.gamma,
                0.70..=1.40,
                palette,
            ) {
                changed = true;
            }
            ui.add_space(6.0);
            if web_clarity_slider(
                ui,
                tr("边缘锐化", "Sharpen"),
                &mut self.settings.sharpen,
                0.00..=1.00,
                palette,
            ) {
                changed = true;
            }
            ui.add_space(8.0);
            if glass_ui::button(ui, tr("重置清晰度参数", "Reset clarity"), false, palette).clicked()
            {
                self.reset_clarity();
                changed = true;
            }
        });

        changed
    }

    fn interface_tab(&mut self, ui: &mut egui::Ui, palette: &YejianPalette) -> bool {
        let mut changed = false;

        // 1. Interface tone (Auto / Light / Dark)
        ui.label(
            RichText::new(tr("界面色调", "Interface tone"))
                .size(12.5)
                .color(palette.text_secondary),
        );
        ui.add_space(4.0);
        let tones = [
            (UiTone::Auto, tr("自动", "Auto")),
            (UiTone::Light, tr("浅色", "Light")),
            (UiTone::Dark, tr("深色", "Dark")),
        ];
        let tone_cur = tones
            .iter()
            .position(|(t, _)| *t == self.settings.ui_tone)
            .unwrap_or(0);
        let tone_segs: Vec<Seg<'_>> = tones.iter().map(|(_, l)| Seg::text(l)).collect();
        if let Some(i) =
            glass_ui::segmented(ui, "web-ui-tone", &tone_segs, tone_cur, palette, 32.0, true)
            && tones[i].0 != self.settings.ui_tone
        {
            self.settings.ui_tone = tones[i].0;
            changed = true;
        }
        ui.add_space(10.0);

        // 2. Language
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
            platform::sync_document_lang(langs[i].0);
            changed = true;
        }
        ui.add_space(10.0);

        // 3. Interface scale
        ui.label(
            RichText::new(tr("界面缩放", "Interface scale"))
                .size(12.5)
                .color(palette.text_secondary),
        );
        ui.add_space(4.0);
        let scale_cur = UI_SCALE_OPTIONS
            .iter()
            .enumerate()
            .min_by(|(_, (a, _)), (_, (b, _))| {
                (self.settings.ui_scale - a)
                    .abs()
                    .total_cmp(&(self.settings.ui_scale - b).abs())
            })
            .map(|(i, _)| i)
            .unwrap_or(0);
        let scale_segs: Vec<Seg<'_>> = UI_SCALE_OPTIONS
            .iter()
            .map(|(_, label)| Seg::text(label))
            .collect();
        if let Some(i) =
            glass_ui::segmented(ui, "web-ui-scale", &scale_segs, scale_cur, palette, 32.0, true)
        {
            self.settings.ui_scale = clamp_ui_scale(UI_SCALE_OPTIONS[i].0);
            ui.ctx().set_zoom_factor(self.settings.ui_scale);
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
        ui.add_space(6.0);
        if glass_ui::switch_row(
            ui,
            &mut self.settings.single_key_shortcuts,
            RichText::new(tr("单键快捷键 (P / G)", "Single-key shortcuts (P / G)"))
                .size(12.5)
                .color(palette.text_secondary),
            palette,
        )
        .on_hover_text(tr(
            "关闭后停用单键 P/G，改用 Alt+Shift+P（手写）与 Alt+Shift+G（专注飞行），避免语音输入误触",
            "When off, bare P/G are disabled; use Alt+Shift+P (handwriting) and Alt+Shift+G (Focus Flight)",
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
                "手写笔迹仅保存在本机浏览器中（当前共 {} 条）。可随时导出或导入 JSON 备份。",
                "Handwriting stays stored locally in this browser ({} strokes saved). Export or import a JSON backup anytime.",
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
                "缩放：双指捏合、触控板捏合、Ctrl/⌘ + 滚轮，或 Ctrl/⌘ + +/-/0。\n隐私保护：PDF 完全在您的设备上本地渲染，不会上传至服务器。",
                "Zoom: pinch with two fingers or a trackpad, Ctrl/⌘ + wheel, or Ctrl/⌘ + +/-/0.\nPrivacy: PDFs render privately on this device and are never uploaded.",
            ))
            .size(11.5)
            .color(palette.text_muted),
        );
        changed
    }

    fn show_ink_toolbar(
        &mut self,
        ctx: &egui::Context,
        bottom_pill: Option<Rect>,
        palette: &YejianPalette,
    ) -> Option<Rect> {
        let doc_key = self.doc.as_ref().map(|d| d.doc.doc_key().to_string())?;
        let mut rect = None;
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
            let screen = ctx.content_rect();
            let y_offset = match bottom_pill {
                Some(pill) => -((screen.bottom() - pill.top()) + 12.0),
                None => -76.0,
            };
            let mut events = Vec::new();
            let inner = egui::Area::new(egui::Id::unique("yejian-web-ink"))
                .order(egui::Order::Foreground)
                .anchor(Align2::CENTER_BOTTOM, vec2(0.0, y_offset))
                .constrain_to(screen)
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
            rect = Some(inner.response.rect);
            if !events.is_empty() {
                self.apply_ink(ctx, &doc_key, events);
            }
        }
        if let Some(page) = crate::ink::show_clear_page_dialog(ctx, &mut self.ink, palette) {
            self.apply_ink(ctx, &doc_key, vec![InkEvent::ClearPage(page)]);
        }
        rect
    }

    fn show_storage_error_banner(
        &mut self,
        ctx: &egui::Context,
        drawer_rect: Option<Rect>,
        palette: &YejianPalette,
    ) -> Option<Rect> {
        let err_detail = self.storage_error.clone()?;
        let screen = ctx.content_rect();
        let (anchor_offset, max_width) = compute_storage_banner_layout(screen, drawer_rect);
        let label = if self.idb_unavailable {
            tr(
                "浏览器存储不可用，手写仅暂存于内存",
                "Browser storage unavailable — export a backup",
            )
        } else {
            tr("无法保存最新更改", "Could not save latest changes")
        };
        let (action, rect) = shared_ui::show_storage_error_banner(
            ctx,
            egui::Id::unique("yejian-web-storage-error"),
            anchor_offset,
            max_width,
            label,
            &err_detail,
            None,
            Some(tr("导出备份", "Export backup")),
            palette,
        );
        match action {
            StorageErrorBannerAction::Retry => self.retry_failed_ink_saves(ctx),
            StorageErrorBannerAction::Secondary => self.export_ink_backup(ctx),
            StorageErrorBannerAction::Dismiss => self.storage_error = None,
            StorageErrorBannerAction::None => {}
        }
        Some(rect)
    }

    fn show_password_modal(&mut self, ctx: &egui::Context, palette: &YejianPalette) {
        let Some(mut modal) = self.password_modal.take() else {
            return;
        };
        match shared_ui::show_password_modal(
            ctx,
            egui::Id::unique("yejian_web_password_modal"),
            &modal.name,
            &mut modal.password_input,
            &mut modal.focus_requested,
            modal.error_message.as_deref(),
            palette,
        ) {
            Some(PasswordPromptAction::Submit) => {
                self.open_bytes(
                    ctx,
                    modal.name,
                    modal.bytes,
                    Some(modal.password_input.as_str()),
                );
            }
            Some(PasswordPromptAction::Cancel) => {
                // Dropping `modal` clears the pending PDF bytes and password from memory.
                self.password_modal = None;
            }
            None => {
                self.password_modal = Some(modal);
            }
        }
    }

    fn show_toast(
        &mut self,
        ctx: &egui::Context,
        chrome: &ActiveHudChrome,
        palette: &YejianPalette,
    ) {
        if self.loading {
            let msg = self
                .loading_status
                .as_deref()
                .unwrap_or_else(|| tr("正在打开…", "Opening…"));
            let max_w = (chrome.screen.width() - 32.0).clamp(180.0, 440.0);
            let est_w = (msg.chars().count() as f32 * 8.0 + 56.0).clamp(160.0, max_w);
            let anchor_offset = compute_toast_anchor_offset(chrome, est_w);
            egui::Area::new(egui::Id::unique("yejian-web-toast"))
                .order(egui::Order::Tooltip)
                .anchor(Align2::CENTER_BOTTOM, anchor_offset)
                .constrain_to(chrome.screen)
                .interactable(false)
                .show(ctx, |ui| {
                    floating_glass(ui, palette, 18.0, Margin::symmetric(14, 8), |ui| {
                        ui.set_max_width(max_w);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add(egui::Spinner::new().size(14.0).color(palette.accent));
                            ui.add(
                                egui::Label::new(
                                    RichText::new(msg).size(13.0).color(palette.text_primary),
                                )
                                .wrap(),
                            );
                        });
                    });
                });
            ctx.request_repaint();
            return;
        }
        let Some((msg, at, is_error)) = self.toast.clone() else {
            return;
        };
        let now = ctx.input(|i| i.time);
        if now - at > 3.5 {
            self.toast = None;
            return;
        }
        let max_w = (chrome.screen.width() - 32.0).clamp(180.0, 440.0);
        let est_w = (msg.chars().count() as f32 * 8.0 + 48.0).clamp(160.0, max_w);
        let anchor_offset = compute_toast_anchor_offset(chrome, est_w);
        egui::Area::new(egui::Id::unique("yejian-web-toast"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_BOTTOM, anchor_offset)
            .constrain_to(chrome.screen)
            .interactable(false)
            .show(ctx, |ui| {
                floating_glass(ui, palette, 18.0, Margin::symmetric(14, 8), |ui| {
                    ui.set_max_width(max_w);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let dot_color = if is_error {
                            palette.accent_warm
                        } else {
                            palette.accent
                        };
                        let (dot_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                        ui.painter()
                            .circle_filled(dot_rect.center(), 4.0, dot_color);
                        ui.add(
                            egui::Label::new(
                                RichText::new(msg).size(13.0).color(palette.text_primary),
                            )
                            .wrap(),
                        );
                    });
                });
            });
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }

    fn show_undo_toast(
        &mut self,
        ctx: &egui::Context,
        chrome: &ActiveHudChrome,
        palette: &YejianPalette,
    ) {
        let now = ctx.input(|i| i.time);
        let Some(pending) = self.pending_bookmark_undo.clone() else {
            return;
        };
        let elapsed = (now - pending.deleted_at).max(0.0);
        if elapsed >= UNDO_TOAST_LIFETIME_SECS {
            self.pending_bookmark_undo = None;
            return;
        }
        let elapsed_f32 = elapsed as f32;
        let lifetime_f32 = UNDO_TOAST_LIFETIME_SECS as f32;
        let alpha = (elapsed_f32 / 0.14)
            .min((lifetime_f32 - elapsed_f32) / 0.24)
            .clamp(0.0, 1.0);
        if alpha < 1.0 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f32(
                (lifetime_f32 - 0.24 - elapsed_f32).max(0.05),
            ));
        }

        let label = if is_default_bookmark_title(pending.entry.page, &pending.entry.title) {
            crate::trf!("已移除第 {} 页书签", "Removed bookmark on page {}", pending.entry.page)
        } else {
            crate::trf!(
                "已移除第 {} 页书签 · {}",
                "Removed page {} · {}",
                pending.entry.page,
                pending.entry.title.trim()
            )
        };
        let max_w = (chrome.screen.width() - 32.0).clamp(200.0, 440.0);
        let est_w = (label.chars().count() as f32 * 8.0 + 110.0).clamp(210.0, max_w);
        let non_interactive_toast_visible = self.loading
            || self
                .toast
                .as_ref()
                .is_some_and(|(_, at, _)| now - *at <= 3.5);
        let mut anchor_offset =
            compute_undo_toast_anchor_offset(chrome, est_w, non_interactive_toast_visible);
        anchor_offset.y += 6.0 * (1.0 - alpha);

        let mut undo_clicked = false;
        egui::Area::new(egui::Id::unique("yejian-web-undo-toast"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_BOTTOM, anchor_offset)
            .constrain_to(chrome.screen)
            .interactable(true)
            .show(ctx, |ui| {
                ui.multiply_opacity(alpha);
                floating_glass(ui, palette, 14.0, Margin::symmetric(14, 10), |ui| {
                    ui.set_min_width(210.0);
                    ui.set_max_width(max_w);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.add(
                            egui::Label::new(
                                RichText::new(&label)
                                    .size(12.5)
                                    .color(palette.text_primary),
                            )
                            .truncate(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let undo_btn = ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(tr("撤销", "Undo"))
                                            .size(12.5)
                                            .strong()
                                            .color(palette.accent),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(tr(
                                    "立即恢复刚才删除的书签",
                                    "Restore the removed bookmark immediately",
                                ));
                            if undo_btn.clicked() {
                                undo_clicked = true;
                            }
                        });
                    });
                });
            });

        if undo_clicked {
            self.undo_bookmark_deletion(ctx);
        }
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
        let settled_pages = self
            .pages
            .values()
            .filter(|s| matches!(s, PageRenderState::Ready(_) | PageRenderState::Failed { .. }))
            .count();
        let pages_ready = self
            .doc
            .as_ref()
            .is_none_or(|d| settled_pages >= (d.doc.page_count() as usize).min(2));
        let wants_doc = self.dev.sample || self.dev.pdf.is_some();
        let doc_ready = !wants_doc || self.doc.is_some();
        if (self.frames > 30 && pages_ready && doc_ready) || self.frames > 600 {
            self.shot_requested = true;
            let ctx2 = ctx.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img: std::sync::Arc<egui::ColorImage>| {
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
                self.garden.focused(ctx, rec.actual_secs);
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
        self.flush_due_ink(ctx, ctx.input(|i| i.time));
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let pet_changed = self.handle_a11y_actions(&ctx, self.a11y.drain_actions());
        self.handle_incoming(&ctx);
        self.flush_due_ink(&ctx, ctx.input(|i| i.time));
        self.step_search(&ctx);
        self.step_print_job(&ctx);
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
        let top_bar_resp = egui::Area::new(egui::Id::unique("yejian-web-top"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(screen.left() + 12.0, screen.top() + 10.0))
            .show(&ctx, |ui| {
                ui.set_width(screen.width() - 24.0);
                ui.set_height(TOP_BAR_H - 16.0);
                self.show_top_bar(ui, &palette);
            });
        let bottom_pill = self.show_bottom_pill(&ctx, &palette);
        let ink_toolbar = self.show_ink_toolbar(&ctx, bottom_pill, &palette);
        if self.focus_flight.is_flying() && self.doc.is_some() {
            self.focus_flight.note_page_visit(self.current_page);
        }
        show_flight_mini_hud(&ctx, &mut self.focus_flight, screen, false, &palette);
        let flight_hud = if self.focus_flight.is_flying() && !self.focus_flight.open {
            ctx.memory(|m| m.area_rect(egui::Id::unique(("yejian_focus_flight_mini_hud", false))))
        } else {
            None
        };
        let flight_doc = self.flight_doc_context();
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
        let mut drawer_rect = None;
        if self.drawer_open {
            let (changed, rect) = self.show_drawer(&ctx, &palette);
            drawer_rect = Some(rect);
            if changed {
                let want_key = self.theme_render_key();
                self.pages.retain(|_, state| {
                    matches!(state, PageRenderState::Ready(t) if t.theme_key == want_key)
                });
            }
        }
        self.show_nav_drawer(&ctx, &palette);
        self.show_search_overlay(&ctx, drawer_rect, &palette);
        self.show_password_modal(&ctx, &palette);
        self.show_print_modal(&ctx, &palette);
        self.show_storage_error_banner(&ctx, drawer_rect, &palette);
        let hud_chrome = ActiveHudChrome {
            screen,
            top_bar_bottom: top_bar_resp.response.rect.bottom().max(screen.top() + TOP_BAR_H),
            bottom_pill,
            ink_toolbar,
            flight_hud,
            drawer: drawer_rect,
        };
        self.show_toast(&ctx, &hud_chrome, &palette);
        self.show_undo_toast(&ctx, &hud_chrome, &palette);

        let pages = self.doc.as_ref().map(|d| {
            let total = d.doc.page_count();
            crate::pet::OpenPages {
                key: yejian_core::pet::book_key(d.doc.file_name(), total),
                first: self.current_page,
                last: self.current_page,
                total,
            }
        });
        self.garden.reading(&ctx, pages);
        let mut garden_input = false;
        if self.password_modal.is_none() && !self.print_modal.open && !self.focus_flight.open {
            garden_input = self.garden.handles_keyboard(&ctx);
            let allow_buddy = should_allow_buddy(
                self.drawer_open,
                self.ink.active(),
                self.settings.pencil_writes,
                platform::pencil_down(),
                self.focus_flight.is_flying(),
            );
            if self.garden.show(&ctx, &palette, screen, allow_buddy) || pet_changed {
                self.garden.save_failed = !frame.storage_mut().is_some_and(|storage| {
                    eframe::set_value(storage, PET_KEY, &self.garden.home);
                    storage.flush();
                    eframe::get_value::<yejian_core::pet::Home>(storage, PET_KEY)
                        .is_some_and(|saved| saved == self.garden.home)
                });
            }
        }

        // Keyboard: arrows and Page Up/Down step pages; P (or Alt+Shift+P) toggles handwriting;
        // G (or Alt+Shift+G) toggles Focus Flight; Ctrl/Cmd+O opens a PDF; Ctrl/Cmd+F searches;
        // Ctrl/Cmd+D toggles bookmark; Shift+R rotates 90° CW; Ctrl/Cmd +/-/0 zooms;
        // Escape closes overlays in priority order.
        let total = self.doc.as_ref().map_or(0, |d| d.doc.page_count());
        let allow_single_key = self.settings.single_key_shortcuts;
        let (
            prev,
            next,
            k_p,
            k_g,
            k_esc,
            k_undo,
            k_redo,
            k_open,
            k_print,
            k_find,
            k_bookmark,
            k_rotate,
            k_zoom_in,
            k_zoom_out,
            k_zoom_reset,
        ) = ctx.input(|i| {
            let cmd = i.modifiers.command || i.modifiers.ctrl;
            let no_alt = !i.modifiers.alt;
            let redo = (cmd && i.modifiers.shift && i.key_pressed(egui::Key::Z))
                || (i.modifiers.ctrl
                    && !i.modifiers.shift
                    && !i.modifiers.alt
                    && i.key_pressed(egui::Key::Y));
            let zoom = crate::shared_ui::match_zoom_shortcuts(i, allow_single_key);
            (
                i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::PageUp),
                i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::PageDown),
                crate::shared_ui::shortcut_pressed(
                    i.modifiers,
                    i.key_pressed(egui::Key::P),
                    allow_single_key,
                ),
                crate::shared_ui::shortcut_pressed(
                    i.modifiers,
                    i.key_pressed(egui::Key::G),
                    allow_single_key,
                ),
                i.key_pressed(egui::Key::Escape),
                cmd && !i.modifiers.shift && i.key_pressed(egui::Key::Z),
                redo,
                cmd && no_alt && !i.modifiers.shift && i.key_pressed(egui::Key::O),
                cmd && no_alt && !i.modifiers.shift && i.key_pressed(egui::Key::P),
                cmd && no_alt && !i.modifiers.shift && i.key_pressed(egui::Key::F),
                cmd && no_alt && !i.modifiers.shift && i.key_pressed(egui::Key::D),
                allow_single_key
                    && !cmd
                    && no_alt
                    && i.modifiers.shift
                    && i.key_pressed(egui::Key::R),
                zoom.zoom_in,
                zoom.zoom_out,
                zoom.zoom_reset,
            )
        });
        let typing = ctx.egui_wants_keyboard_input();
        if garden_input {
            // The garden handles Escape and owns keyboard input while editing a name.
        } else if k_esc {
            self.handle_escape_key();
        } else if k_print && self.doc.is_some() && !self.focus_flight.open && self.password_modal.is_none() {
            if self.print_modal.open {
                if !self.print_modal.busy {
                    self.print_modal.open = false;
                }
            } else {
                self.open_print_modal();
            }
        } else if !self.focus_flight.open && self.password_modal.is_none() && !self.print_modal.open {
            if k_find && self.doc.is_some() {
                self.search.open = true;
                self.search.focus_requested = true;
            } else if k_bookmark && self.doc.is_some() {
                self.toggle_bookmark_current_page(&ctx);
            } else if !typing {
                if k_open {
                    self.pending_reads += 1;
                    self.start_loading(tr("正在打开…", "Opening…"));
                    platform::pick_file(&self.inbox, &ctx);
                }
                if k_g {
                    self.focus_flight.open = true;
                }
                if self.doc.is_some() {
                    if k_p {
                        let dark = self.paper_is_dark();
                        self.ink.toggle(dark);
                    }
                    if k_rotate {
                        self.rotate_cw(&ctx);
                    }
                    if k_redo
                        && let Some(key) = self.doc.as_ref().map(|d| d.doc.doc_key().to_string())
                    {
                        self.apply_ink(&ctx, &key, vec![InkEvent::Redo]);
                    } else if k_undo
                        && let Some(key) = self.doc.as_ref().map(|d| d.doc.doc_key().to_string())
                    {
                        self.apply_ink(&ctx, &key, vec![InkEvent::Undo]);
                    }
                    let centre = screen.size() * 0.5;
                    if k_zoom_in {
                        self.zoom_by_and_announce(&ctx, 1.2, centre);
                    }
                    if k_zoom_out {
                        self.zoom_by_and_announce(&ctx, 1.0 / 1.2, centre);
                    }
                    if k_zoom_reset {
                        let r = 1.0 / self.zoom;
                        self.zoom_by_and_announce(&ctx, r, centre);
                    }
                }
                if prev && self.current_page > 1 {
                    self.jump_to_page_and_announce(self.current_page - 1, total);
                }
                if next && self.current_page < total {
                    self.jump_to_page_and_announce(self.current_page + 1, total);
                }
            }
        }
        if let Some(d) = &self.doc {
            let key = d.doc.doc_key().to_string();
            self.settings.record_last_page(&key, self.current_page);
        }
        self.sync_a11y();

        #[cfg(not(target_arch = "wasm32"))]
        self.maybe_screenshot(&ctx);
        let _ = (self.frames, self.shot_requested);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.flush_dirty_ink();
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

impl WebReaderApp {
    /// Dismiss active modals/overlays in predictable priority order on Escape.
    fn handle_escape_key(&mut self) {
        if self.password_modal.is_some() {
            self.password_modal = None;
        } else if self.print_modal.open {
            if self.print_modal.busy {
                self.cancel_print_job();
            } else {
                self.print_modal.open = false;
            }
        } else if self.ink.confirm_clear_page.is_some() {
            self.ink.confirm_clear_page = None;
        } else if self.page_jump_editing {
            self.page_jump_editing = false;
        } else if self.editing_bookmark_id.is_some() {
            self.editing_bookmark_id = None;
            self.editing_bookmark_focus_requested = false;
        } else if self.search.open {
            self.search.close();
        } else if self.focus_flight.open {
            self.focus_flight.open = false;
        } else if self.nav_drawer_open {
            self.nav_drawer_open = false;
        } else if self.drawer_open {
            self.drawer_open = false;
        } else if self.doc.is_some() && self.ink.active() {
            self.ink.mode = InkMode::Off;
            self.ink.live = None;
        }
    }
}

fn flatten_visible_outline(
    nodes: &[OutlineNode],
    reading_page: u32,
    expanded_set: &HashSet<String>,
    prefix: &str,
    depth: usize,
    out: &mut Vec<OutlineItemSnapshot>,
) {
    for (idx, node) in nodes.iter().enumerate() {
        let path = if prefix.is_empty() {
            idx.to_string()
        } else {
            format!("{prefix}.{idx}")
        };
        let has_children = !node.children.is_empty();
        let expanded = if depth == 0 {
            !expanded_set.contains(&path)
        } else {
            expanded_set.contains(&path)
        };
        let is_current = node.page == Some(reading_page) && reading_page > 0;
        out.push(OutlineItemSnapshot {
            path: path.clone(),
            title: node.title.clone(),
            page: node.page,
            depth,
            has_children,
            expanded,
            is_current,
        });
        if has_children && expanded {
            flatten_visible_outline(
                &node.children,
                reading_page,
                expanded_set,
                &path,
                depth + 1,
                out,
            );
        }
    }
}

fn web_clarity_slider(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    palette: &YejianPalette,
) -> bool {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .size(12.0)
                .color(palette.text_secondary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{:.2}", *value))
                    .size(11.5)
                    .monospace()
                    .color(palette.text_primary),
            );
        });
    });
    let default = if *range.start() == 0.0 { 0.0 } else { 1.0 };
    let slider = glass_ui::slider(ui, value, range, palette)
        .on_hover_text(tr("双击恢复默认值", "Double-click to reset"));
    if slider.double_clicked() {
        *value = default;
        true
    } else {
        slider.changed()
    }
}

fn web_contrast_ratio(a: Color32, b: Color32) -> f32 {
    let luminance = |color: Color32| {
        let linear = |v: u8| {
            let c = v as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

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
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), selected, caption)
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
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
    glass_ui::focus_ring(ui, &resp, rect, 10.0, palette);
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

/// Compute the `(x, -y)` anchor offset from `Align2::CENTER_BOTTOM` for the Web toast notice.
/// Ensures at least 12 px (`TOAST_GAP` = 16 px) of vertical clearance above any overlapping
/// bottom chrome (bottom pill, ink toolbar, Focus Flight mini HUD), shifts horizontally away
/// from an open appearance drawer when space permits, and never clips the top bar.
fn compute_toast_anchor_offset(chrome: &ActiveHudChrome, toast_width: f32) -> Vec2 {
    let screen = chrome.screen;
    let half_w = toast_width * 0.5;
    let mut x_offset = 0.0f32;

    if let Some(drawer) = chrome.drawer {
        let centered_right = screen.center().x + half_w;
        if centered_right > drawer.left() - 12.0 {
            let safe_left = screen.left() + 12.0;
            let safe_right = drawer.left() - 12.0;
            if safe_right - safe_left >= toast_width {
                let target_center = (safe_left + safe_right) * 0.5;
                x_offset = target_center - screen.center().x;
            }
        }
    }

    let toast_center_x = screen.center().x + x_offset;
    let toast_left = toast_center_x - half_w;
    let toast_right = toast_center_x + half_w;

    let mut bottom_offset = TOAST_MIN_BOTTOM_MARGIN;
    for obstacle in [chrome.bottom_pill, chrome.ink_toolbar, chrome.flight_hud]
        .into_iter()
        .flatten()
    {
        if obstacle.right() > toast_left && obstacle.left() < toast_right {
            let needed = (screen.bottom() - obstacle.top()) + TOAST_GAP;
            bottom_offset = bottom_offset.max(needed);
        }
    }

    let max_bottom_offset = (screen.bottom() - (chrome.top_bar_bottom + 8.0) - TOAST_ESTIMATED_HEIGHT)
        .max(TOAST_MIN_BOTTOM_MARGIN);
    bottom_offset = bottom_offset.min(max_bottom_offset);

    vec2(x_offset, -bottom_offset)
}

fn is_default_bookmark_title(page: u32, title: &str) -> bool {
    let trimmed = title.trim();
    trimmed.is_empty()
        || trimmed == format!("第 {} 页", page)
        || trimmed == format!("Page {}", page)
}

/// Compute the `(x, -y)` anchor offset for the interactive Web bookmark Undo toast, building on
/// [`compute_toast_anchor_offset`] so it avoids `ActiveHudChrome` controls and stacks above the
/// non-interactive loading/status toast whenever both are visible.
fn compute_undo_toast_anchor_offset(
    chrome: &ActiveHudChrome,
    toast_width: f32,
    non_interactive_toast_visible: bool,
) -> Vec2 {
    let mut offset = compute_toast_anchor_offset(chrome, toast_width);
    if non_interactive_toast_visible {
        let stacked_bottom = -offset.y + TOAST_ESTIMATED_HEIGHT + 12.0;
        let max_bottom = (chrome.screen.bottom()
            - (chrome.top_bar_bottom + 8.0)
            - TOAST_ESTIMATED_HEIGHT)
            .max(TOAST_MIN_BOTTOM_MARGIN);
        offset.y = -stacked_bottom.min(max_bottom);
    }
    offset
}

const STORAGE_BANNER_MARGIN: f32 = 16.0;
const STORAGE_BANNER_DRAWER_GAP: f32 = 18.0;
const STORAGE_BANNER_MIN_SIDE_WIDTH: f32 = 220.0;

/// Compute the `(anchor_offset, max_width)` for `show_storage_error_banner` anchored at
/// `Align2::RIGHT_TOP`. Mirrors Desktop's right-panel offset (`right_panel_width + 18.0`)
/// when the open Appearance drawer leaves enough side room, and falls back to the viewport
/// margin so the banner stays clamped and wrapped on narrow mobile screens.
fn compute_storage_banner_layout(screen: Rect, drawer_rect: Option<Rect>) -> (Vec2, f32) {
    let default_max_w = (screen.width() - 2.0 * STORAGE_BANNER_MARGIN).max(120.0);
    let (right_margin, max_width) = if let Some(drawer) = drawer_rect {
        let drawer_span = (screen.right() - drawer.left()).max(0.0);
        let shifted_margin = (drawer_span + STORAGE_BANNER_DRAWER_GAP).max(STORAGE_BANNER_MARGIN);
        let side_width = screen.width() - shifted_margin - STORAGE_BANNER_MARGIN;
        if side_width >= STORAGE_BANNER_MIN_SIDE_WIDTH {
            (shifted_margin, side_width)
        } else {
            (STORAGE_BANNER_MARGIN, default_max_w)
        }
    } else {
        (STORAGE_BANNER_MARGIN, default_max_w)
    };
    (vec2(-right_margin, TOP_BAR_H + 10.0), max_width)
}

/// Whether the floating study buddy may be shown on this frame.
/// Matches `drawing` so direct Apple Pencil strokes pass through cleanly even
/// when the Pen toolbar toggle is off.
fn should_allow_buddy(
    drawer_open: bool,
    ink_active: bool,
    pencil_writes: bool,
    pencil_down: bool,
    is_flying: bool,
) -> bool {
    !drawer_open && !ink_active && !(pencil_writes && pencil_down) && !is_flying
}

#[cfg(test)]
mod tests {
    use crate::a11y::GardenGameSnapshot;
    use eframe::Storage as _;
    use super::*;

    #[derive(Default)]
    struct MemoryStorage(HashMap<String, String>);

    impl eframe::Storage for MemoryStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }

        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_string(), value);
        }

        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }

        fn flush(&mut self) {}
    }

    #[test]
    fn pet_storage_round_trips_every_mascot_separately_from_reader_settings() {
        use yejian_core::pet::{Home, Kind, Outfit, Pet};
        let mut storage = MemoryStorage::default();
        for kind in Kind::ALL {
            for outfit in [Outfit::None, Outfit::Goggles, Outfit::Cap, Outfit::Halo] {
                let mut pet = Pet::new(kind, "小苞", false, 1_795_000_000_000);
                pet.xp = 222;
                pet.wear(outfit);
                let home = Home {
                    buddy: yejian_core::pet::BuddyLayout {
                        x: 0.3,
                        y: 0.6,
                        scale: 2.0,
                    },
                    pet: Some(pet),
                    hide_buddy: false,
                    hidden_on: Some("2026-12-01".into()),
                    reduce_motion: false,
                };
                eframe::set_value(&mut storage, PET_KEY, &home);
                let saved = eframe::get_value::<Home>(&storage, PET_KEY).unwrap_or_default();
                assert_eq!(saved.checked(), home);
            }
        }
        assert!(storage.get_string("yejian-web").is_none());
    }

    #[test]
    fn allow_buddy_hides_during_direct_apple_pencil_contact() {
        assert!(should_allow_buddy(false, false, true, false, false));
        assert!(
            !should_allow_buddy(false, false, true, true, false),
            "Active Apple Pencil contact must hide buddy even with Pen toggle off"
        );
        assert!(
            should_allow_buddy(false, false, false, true, false),
            "Stylus contact does not hide buddy when pencil_writes is disabled"
        );
        assert!(
            !should_allow_buddy(false, true, false, false, false),
            "Active Pen mode must hide buddy"
        );
        assert!(!should_allow_buddy(true, false, true, false, false));
        assert!(!should_allow_buddy(false, false, true, false, true));
    }

    #[test]
    fn settings_default_ui_scale_is_one() {
        let settings = Settings::default();
        assert_eq!(settings.ui_scale, 1.0);
    }

    #[test]
    fn clamp_ui_scale_bounds_and_non_finite() {
        assert_eq!(clamp_ui_scale(0.5), 1.0);
        assert_eq!(clamp_ui_scale(1.0), 1.0);
        assert_eq!(clamp_ui_scale(1.25), 1.25);
        assert_eq!(clamp_ui_scale(1.5), 1.5);
        assert_eq!(clamp_ui_scale(2.0), 2.0);
        assert_eq!(clamp_ui_scale(3.5), 2.0);
        assert_eq!(clamp_ui_scale(-2.0), 1.0);
        assert_eq!(clamp_ui_scale(f32::NAN), 1.0);
        assert_eq!(clamp_ui_scale(f32::INFINITY), 1.0);
        assert_eq!(clamp_ui_scale(f32::NEG_INFINITY), 1.0);
    }

    #[test]
    fn settings_ui_scale_serialization_roundtrip() {
        let mut storage = MemoryStorage::default();
        let settings = Settings {
            ui_scale: 1.5,
            ..Default::default()
        };

        eframe::set_value(&mut storage, "yejian-web", &settings);
        let restored: Settings =
            eframe::get_value(&storage, "yejian-web").expect("settings should deserialize");
        assert_eq!(restored.ui_scale, 1.5);
    }

    #[test]
    fn settings_deserializes_legacy_payload_without_ui_scale() {
        let mut storage = MemoryStorage::default();
        // Legacy RON payload missing the new `ui_scale` field should fall back to default 1.0.
        storage.set_string(
            "yejian-web",
            "(lang:\"en\",script_subtitle:true,background:\"sea_salt\",ink:\"original\")".into(),
        );
        let restored: Settings =
            eframe::get_value(&storage, "yejian-web").expect("legacy settings should deserialize");
        assert_eq!(restored.lang, "en");
        assert_eq!(restored.ui_scale, 1.0);
    }

    #[test]
    fn drawer_scroll_max_height_stays_within_viewport_at_200_percent() {
        // Desktop 1280x800 at 200% UI scale has a 400pt logical height.
        let h_200 = drawer_scroll_max_height(400.0);
        assert!(h_200 > 0.0);
        assert!(TOP_BAR_H + 132.0 + h_200 <= 400.0);

        // Smaller logical height should still clamp cleanly without overflowing.
        let h_small = drawer_scroll_max_height(260.0);
        assert!(h_small > 0.0);
        assert!(TOP_BAR_H + 132.0 + h_small <= 260.0);
    }

    #[test]
    fn settings_default_enables_single_key_shortcuts_and_persists_via_eframe_storage() {
        let mut storage = MemoryStorage::default();
        // Legacy RON stored before single_key_shortcuts existed
        storage.set_string(
            "yejian-web",
            "(lang:\"en\",script_subtitle:false,background:\"sea_salt\",ink:\"original\")".into(),
        );
        let parsed: Settings =
            eframe::get_value(&storage, "yejian-web").expect("legacy settings should load");
        assert!(parsed.single_key_shortcuts);

        let mut updated = parsed;
        updated.single_key_shortcuts = false;
        eframe::set_value(&mut storage, "yejian-web", &updated);

        let roundtrip: Settings =
            eframe::get_value(&storage, "yejian-web").expect("updated settings should reload");
        assert!(!roundtrip.single_key_shortcuts);
    }

    #[test]
    fn large_textures_evict_distant_neighbours_but_never_the_visible_span() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        let tex = ctx.load_texture("fixture", egui::ColorImage::filled([1, 1], Color32::WHITE), TextureOptions::LINEAR);
        for page in 1..=9 {
            let theme_key = app.theme_render_key();
            app.pages.insert(page, PageRenderState::Ready(PageTexture {
                tex: tex.clone(), width_px: 4096, bytes: 64 << 20, theme_key, rotation: PageRotation::Deg0,
            }));
        }
        app.trim_page_textures((4, 6), 5);
        assert_eq!(app.pages.len(), 3);
        assert!((4..=6).all(|page| app.pages.contains_key(&page)));
        app.trim_page_textures((5, 5), 5);
        assert_eq!(app.pages.len(), 2);
        assert!(app.pages.contains_key(&5));
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
    }

    #[test]
    fn browser_and_hayro_share_the_same_pdf_source() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        let bytes = Arc::new(TEST_PDF.to_vec());
        app.open_bytes(&ctx, "book.pdf".into(), Arc::clone(&bytes), None);
        assert!(Arc::strong_count(&bytes) >= 2);
        app.close_document();
        assert_eq!(Arc::strong_count(&bytes), 1);
    }

    #[test]
    fn page_render_state_caps_retries_at_two_attempts() {
        let (s1, entered1) = PageRenderState::record_failure(None, "decode error".into());
        assert!(!entered1);
        assert!(matches!(s1, PageRenderState::Pending { attempts: 1 }));

        let (s2, entered2) = PageRenderState::record_failure(Some(&s1), "decode error".into());
        assert!(entered2);
        assert!(matches!(
            s2,
            PageRenderState::Failed {
                attempts: MAX_PAGE_RENDER_ATTEMPTS,
                ..
            }
        ));
    }

    #[test]
    fn inbox_cancel_event_drains_cleanly() {
        let inbox = Inbox::default();
        inbox.push(Incoming::Cancelled);
        let items = inbox.drain();
        assert_eq!(items.len(), 1);
        assert!(matches!(items[0], Incoming::Cancelled));
    }

    #[test]
    fn toast_clears_ink_toolbar_by_at_least_12px() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 820.0));
        let bottom_pill = Rect::from_min_max(pos2(490.0, 758.0), pos2(790.0, 802.0));
        let ink_toolbar = Rect::from_min_max(pos2(480.0, 704.0), pos2(800.0, 746.0));
        let chrome = ActiveHudChrome {
            screen,
            top_bar_bottom: 58.0,
            bottom_pill: Some(bottom_pill),
            ink_toolbar: Some(ink_toolbar),
            flight_hud: None,
            drawer: None,
        };
        let offset = compute_toast_anchor_offset(&chrome, 320.0);
        let toast_bottom_y = screen.bottom() + offset.y;
        let clearance = ink_toolbar.top() - toast_bottom_y;
        assert!(
            clearance >= 12.0,
            "expected >= 12px clearance above ink toolbar, got {clearance}"
        );
        assert!(toast_bottom_y - TOAST_ESTIMATED_HEIGHT >= chrome.top_bar_bottom);
    }

    #[test]
    fn toast_shifts_clear_of_open_appearance_drawer() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 760.0));
        let drawer = Rect::from_min_max(pos2(548.0, 62.0), pos2(888.0, 680.0));
        let bottom_pill = Rect::from_min_max(pos2(300.0, 698.0), pos2(600.0, 742.0));
        let chrome = ActiveHudChrome {
            screen,
            top_bar_bottom: 58.0,
            bottom_pill: Some(bottom_pill),
            ink_toolbar: None,
            flight_hud: None,
            drawer: Some(drawer),
        };
        let toast_w = 300.0;
        let offset = compute_toast_anchor_offset(&chrome, toast_w);
        let toast_right = screen.center().x + offset.x + toast_w * 0.5;
        assert!(
            toast_right <= drawer.left() - 12.0 + 1e-3,
            "expected toast right ({toast_right}) left of drawer ({})",
            drawer.left()
        );
    }

    #[test]
    fn toast_never_clips_top_bar_on_short_viewport() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(480.0, 220.0));
        let flight_hud = Rect::from_min_max(pos2(16.0, 40.0), pos2(288.0, 180.0));
        let chrome = ActiveHudChrome {
            screen,
            top_bar_bottom: 58.0,
            bottom_pill: None,
            ink_toolbar: None,
            flight_hud: Some(flight_hud),
            drawer: None,
        };
        let offset = compute_toast_anchor_offset(&chrome, 260.0);
        let toast_top = screen.bottom() + offset.y - TOAST_ESTIMATED_HEIGHT;
        assert!(
            toast_top >= chrome.top_bar_bottom + 8.0 - 1e-3,
            "toast top ({toast_top}) clipped top bar ({})",
            chrome.top_bar_bottom
        );
    }

    const TEST_PDF: &[u8] = include_bytes!("../../../mcp/assets/sample-yejian.pdf");

    fn make_test_web_app() -> WebReaderApp {
        WebReaderApp {
            settings: Settings::default(),
            garden: Default::default(),
            engine: PdfEngine::hayro_only(),
            doc: None,
            pages: HashMap::new(),
            page_texts: HashMap::new(),
            visible_pages: (1, 1),
            inbox: Inbox::default(),
            a11y: A11yBridge::noop(),
            last_a11y_fingerprint: None,
            backdrop: None,
            drawer_open: false,
            drawer_tab: DrawerTab::Backdrop,
            nav_drawer_open: false,
            nav_tab: NavTab::Outline,
            outline_expanded: HashSet::new(),
            search: WebSearchState::default(),
            doc_nav: HashMap::new(),
            editing_bookmark_id: None,
            editing_bookmark_title_draft: String::new(),
            editing_bookmark_focus_requested: false,
            pending_bookmark_undo: None,
            focus_flight: FocusFlightController::from_log(FlightLogState::default()),
            sound: Default::default(),
            zoom: 1.0,
            zoom_changed_at: -10.0,
            zoom_anchor: None,
            last_offset: Vec2::ZERO,
            previous_view: None,
            current_page: 1,
            jump_to: None,
            page_jump_editing: false,
            page_jump_buf: String::new(),
            page_jump_focus_requested: false,
            toast: None,
            password_modal: None,
            print_modal: crate::print_ui::PrintModalState::default(),
            print_job: None,
            print_error: Arc::new(Mutex::new(None)),
            loading: false,
            loading_status: None,
            pending_open: VecDeque::new(),
            pending_reads: 0,
            status_announcement: StatusAnnouncement::default(),
            dev: DevArgs::default(),
            shot_requested: false,
            frames: 0,
            ink: InkState::default(),
            ink_index: InkPageIndex::default(),
            ink_index_doc_key: String::new(),
            strokes: HashMap::new(),
            ink_histories: HashMap::new(),
            ink_storage: InkStorageInbox::default(),
            failed_ink_saves: BTreeSet::new(),
            storage_error: None,
            idb_unavailable: false,
            pan: Vec2::ZERO,
            egui_ctx: egui::Context::default(),
            dirty_ink_deadlines: BTreeMap::new(),
            #[cfg(target_arch = "wasm32")]
            pending_pagehide_ink: Arc::new(Mutex::new(HashMap::new())),
            #[cfg(target_arch = "wasm32")]
            lifecycle_listeners: Vec::new(),
        }
    }

    #[test]
    fn close_document_preserves_progress_and_strokes_and_resets_state() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.open_bytes(&ctx, "sample-yejian.pdf".into(), TEST_PDF.to_vec(), None);
        let doc_key = app.doc.as_ref().unwrap().doc.doc_key().to_string();

        app.current_page = 2;
        app.zoom = 1.75;
        app.page_jump_editing = true;
        app.page_jump_buf = "3".into();
        app.ink.mode = InkMode::Draw;
        app.strokes.insert(
            doc_key.clone(),
            vec![InkStroke {
                id: "stroke-1".into(),
                page: 2,
                tool: yejian_core::InkTool::Pen,
                color: "#111111".into(),
                width: 0.004,
                points: vec![[0.1, 0.1, 0.5], [0.2, 0.2, 0.5]],
                created_at: "2026-01-01T00:00:00Z".into(),
            }],
        );

        app.close_document();

        assert!(app.doc.is_none());
        assert!(app.pages.is_empty());
        assert_eq!(app.current_page, 1);
        assert_eq!(app.jump_to, None);
        assert!(!app.page_jump_editing);
        assert!(app.page_jump_buf.is_empty());
        assert_eq!(app.zoom, 1.0);
        assert_eq!(app.ink.mode, InkMode::Off);
        assert_eq!(app.settings.last_pages.get(&doc_key), Some(&2));
        assert_eq!(app.strokes.get(&doc_key).map(Vec::len), Some(1));
    }

    #[test]
    fn bottom_pill_inline_page_jump_clamps_on_enter_and_cancels_on_escape() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.open_bytes(&ctx, "sample-yejian.pdf".into(), TEST_PDF.to_vec(), None);
        let total = app.doc.as_ref().unwrap().doc.page_count();
        assert!(total >= 1);
        let palette = app.palette();

        // Enter with out-of-range high page clamps to total.
        app.page_jump_editing = true;
        app.page_jump_buf = "9999".into();
        app.jump_to = None;
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(360.0, 740.0))),
            ..Default::default()
        };
        raw.events.push(egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let mut out = ctx.run_ui(raw, |ui| {
            app.show_bottom_pill(ui.ctx(), &palette);
        });
        out.textures_delta.clear();
        assert!(!app.page_jump_editing);
        assert_eq!(app.jump_to, Some(total));
        assert_eq!(app.current_page, total);

        // Escape cancels editing without changing current_page or jump_to.
        app.page_jump_editing = true;
        app.page_jump_buf = "1".into();
        app.jump_to = None;
        let mut raw_esc = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(360.0, 740.0))),
            ..Default::default()
        };
        raw_esc.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let mut out_esc = ctx.run_ui(raw_esc, |ui| {
            app.show_bottom_pill(ui.ctx(), &palette);
        });
        out_esc.textures_delta.clear();
        assert!(!app.page_jump_editing);
        assert_eq!(app.jump_to, None);
        assert_eq!(app.current_page, total);
    }

    #[test]
    fn narrow_mobile_viewport_top_bar_and_bottom_pill_fit_without_overflow() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.open_bytes(&ctx, "sample-yejian.pdf".into(), TEST_PDF.to_vec(), None);
        let palette = app.palette();

        let screen = Rect::from_min_size(Pos2::ZERO, vec2(360.0, 740.0));
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut top_rect = Rect::NOTHING;
        let mut out = ctx.run_ui(raw, |ui| {
            let area = egui::Area::new(egui::Id::unique("test-top"))
                .fixed_pos(pos2(12.0, 10.0))
                .show(ui.ctx(), |ui| {
                    ui.set_width(screen.width() - 24.0);
                    ui.set_height(TOP_BAR_H - 16.0);
                    app.show_top_bar(ui, &palette);
                });
            top_rect = area.response.rect;
            app.show_bottom_pill(ui.ctx(), &palette);
        });
        out.textures_delta.clear();
        assert!(
            top_rect.width() <= screen.width(),
            "top bar width {} exceeded viewport {}",
            top_rect.width(),
            screen.width()
        );
    }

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

    #[test]
    fn paper_is_dark_and_ink_toggle_defaults_to_moon_white_on_dark_paper() {
        let mut app = make_test_web_app();

        // Light paper ("original") defaults to Ink Black (brush 0).
        app.settings.ink = "original".into();
        assert!(!app.paper_is_dark());
        let dark = app.paper_is_dark();
        app.ink.toggle(dark);
        assert!(app.ink.active());
        assert_eq!(app.ink.brush, 0);

        // Toggle off, switch to dark paper ("night"), toggle on -> Moon White (brush 3).
        let dark = app.paper_is_dark();
        app.ink.toggle(dark);
        assert!(!app.ink.active());

        app.settings.ink = "night".into();
        assert!(app.paper_is_dark());
        let dark = app.paper_is_dark();
        app.ink.toggle(dark);
        assert!(app.ink.active());
        assert_eq!(app.ink.brush, 3);
    }

    #[test]
    fn ink_toggle_preserves_explicit_user_brush_selection_on_dark_paper() {
        let mut app = make_test_web_app();
        app.settings.ink = "night".into();
        assert!(app.paper_is_dark());

        // User explicitly chooses brush 1 (Vermilion); toggling must not override it.
        app.ink.brush = 1;
        app.ink.brush_chosen = true;
        let dark = app.paper_is_dark();
        app.ink.toggle(dark);
        assert!(app.ink.active());
        assert_eq!(app.ink.brush, 1);

        // Toggle off and back on still preserves the manual choice.
        let dark = app.paper_is_dark();
        app.ink.toggle(dark);
        let dark = app.paper_is_dark();
        app.ink.toggle(dark);
        assert!(app.ink.active());
        assert_eq!(app.ink.brush, 1);
    }

    #[test]
    fn ink_keyboard_shortcut_and_toolbar_use_dark_paper_brush_immediately() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.open_bytes(&ctx, "sample-yejian.pdf".into(), TEST_PDF.to_vec(), None);
        app.settings.ink = "night".into();
        assert!(app.paper_is_dark());
        assert_eq!(app.ink.brush, 0);

        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
            ..Default::default()
        };
        raw.events.push(egui::Event::Key {
            key: egui::Key::P,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let mut out = ctx.run_ui(raw, |ui| {
            eframe::App::ui(&mut app, ui, &mut eframe::Frame::_new_kittest());
        });
        out.textures_delta.clear();

        assert!(app.ink.active());
        assert_eq!(
            app.ink.brush, 3,
            "toggling handwriting on dark paper via keyboard shortcut should select Moon White immediately"
        );
    }

    #[test]
    fn storage_banner_layout_clears_open_drawer_when_width_permits() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0));
        let drawer = Rect::from_min_max(pos2(928.0, 62.0), pos2(1268.0, 680.0));

        let (offset_closed, max_w_closed) = compute_storage_banner_layout(screen, None);
        assert_eq!(offset_closed, vec2(-STORAGE_BANNER_MARGIN, TOP_BAR_H + 10.0));
        assert!((max_w_closed - (1280.0 - 32.0)).abs() < 1e-3);

        let (offset_open, max_w_open) = compute_storage_banner_layout(screen, Some(drawer));
        let banner_right = screen.right() + offset_open.x;
        assert!(
            banner_right <= drawer.left() - STORAGE_BANNER_DRAWER_GAP + 1e-3,
            "expected banner right ({banner_right}) at least {}px left of drawer ({})",
            STORAGE_BANNER_DRAWER_GAP,
            drawer.left()
        );
        assert!(max_w_open >= STORAGE_BANNER_MIN_SIDE_WIDTH);
        assert!(banner_right - max_w_open >= screen.left() + STORAGE_BANNER_MARGIN - 1e-3);

        // Verify headless rendered Area does not intersect the open Appearance drawer.
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.drawer_open = true;
        app.storage_error = Some("IndexedDB quota exceeded".into());
        let palette = app.palette();
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut rendered_drawer = Rect::NOTHING;
        let mut rendered_banner = None;
        let mut out = ctx.run_ui(raw, |ui| {
            let (_, d_rect) = app.show_drawer(ui.ctx(), &palette);
            rendered_drawer = d_rect;
            rendered_banner = app.show_storage_error_banner(ui.ctx(), Some(d_rect), &palette);
        });
        out.textures_delta.clear();

        let banner_rect = rendered_banner.expect("storage error banner should render");
        assert!(
            !banner_rect.intersects(rendered_drawer),
            "storage banner {banner_rect:?} overlapped open drawer {rendered_drawer:?}"
        );
        assert!(
            banner_rect.right() <= rendered_drawer.left() - STORAGE_BANNER_DRAWER_GAP + 1.0,
            "storage banner right {} did not clear drawer left {}",
            banner_rect.right(),
            rendered_drawer.left()
        );
        assert!(banner_rect.left() >= screen.left());
    }

    #[test]
    fn storage_banner_clamps_and_wraps_within_narrow_mobile_viewport() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(360.0, 740.0));
        let drawer = Rect::from_min_max(pos2(12.0, 62.0), pos2(348.0, 680.0));

        // On 360px with open drawer, side room is too small so layout falls back to viewport clamp.
        let (offset, max_w) = compute_storage_banner_layout(screen, Some(drawer));
        assert_eq!(offset, vec2(-STORAGE_BANNER_MARGIN, TOP_BAR_H + 10.0));
        assert!((max_w - (360.0 - 32.0)).abs() < 1e-3);

        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.idb_unavailable = true;
        app.storage_error = Some("IndexedDB unavailable in private browsing".into());
        let palette = app.palette();
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut rendered_banner = None;
        let mut out = ctx.run_ui(raw, |ui| {
            rendered_banner = app.show_storage_error_banner(ui.ctx(), Some(drawer), &palette);
        });
        out.textures_delta.clear();

        let banner_rect = rendered_banner.expect("storage error banner should render");
        assert!(
            banner_rect.left() >= screen.left() - 1e-3
                && banner_rect.right() <= screen.right() + 1e-3,
            "storage banner {banner_rect:?} overflowed narrow viewport {screen:?}"
        );
        assert!(
            banner_rect.width() <= screen.width() + 1e-3,
            "storage banner width {} exceeded viewport {}",
            banner_rect.width(),
            screen.width()
        );
    }

    fn sample_stroke(id: &str, page: u32) -> InkStroke {
        InkStroke {
            id: id.into(),
            page,
            tool: yejian_core::InkTool::Pen,
            color: "#111111".into(),
            width: 0.004,
            points: vec![[0.1, 0.1, 0.5], [0.2, 0.2, 0.5]],
            created_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    fn set_ctx_time(ctx: &egui::Context, time: f64) {
        let mut out = ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |_ui| {},
        );
        out.textures_delta.clear();
    }

    fn drain_saved_doc_keys(app: &WebReaderApp) -> Vec<String> {
        app.ink_storage
            .drain()
            .into_iter()
            .filter_map(|ev| match ev {
                InkStorageEvent::SavedDoc { doc_key, result } => {
                    assert!(result.is_ok(), "expected save_doc Ok, got {result:?}");
                    Some(doc_key)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn rapid_apply_ink_burst_coalesces_into_single_debounced_save() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        let doc_key = "burst-doc.pdf::100";

        // Simulate rapid drawing and erasing frames within the debounce window.
        for i in 0..10u32 {
            let t = 1.0 + f64::from(i) * 0.05;
            set_ctx_time(&ctx, t);
            app.apply_ink(
                &ctx,
                doc_key,
                vec![InkEvent::Finished(sample_stroke(&format!("s-{i}"), 1))],
            );
            app.flush_due_ink(&ctx, t);
        }
        // Erase several strokes across consecutive frames (like an eraser drag).
        for i in 0..5u32 {
            let t = 1.50 + f64::from(i) * 0.05;
            set_ctx_time(&ctx, t);
            app.apply_ink(&ctx, doc_key, vec![InkEvent::Erase(vec![format!("s-{i}")])]);
            app.flush_due_ink(&ctx, t);
        }

        // Still inside the 400 ms debounce window after the last edit at t = 1.70: zero saves.
        assert!(
            drain_saved_doc_keys(&app).is_empty(),
            "burst edits should not dispatch immediate IndexedDB writes"
        );
        assert!(app.dirty_ink_deadlines.contains_key(doc_key));

        // Before the deadline (1.70 + 0.40 = 2.10), still no save.
        app.flush_due_ink(&ctx, 2.09);
        assert!(drain_saved_doc_keys(&app).is_empty());

        // Once the deadline expires, all 15 edits coalesce into a single save_doc call.
        app.flush_due_ink(&ctx, 2.11);
        assert_eq!(drain_saved_doc_keys(&app), vec![doc_key.to_string()]);
        assert!(app.dirty_ink_deadlines.is_empty());
        assert_eq!(app.strokes.get(doc_key).map(Vec::len), Some(5));
    }

    #[test]
    fn close_document_and_document_switch_flush_dirty_ink_immediately() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        set_ctx_time(&ctx, 5.0);

        // Open first doc and make a debounced edit.
        app.open_bytes(&ctx, "first.pdf".into(), TEST_PDF.to_vec(), None);
        let first_key = app.doc.as_ref().unwrap().doc.doc_key().to_string();
        app.apply_ink(
            &ctx,
            &first_key,
            vec![InkEvent::Finished(sample_stroke("s-close", 1))],
        );
        assert!(drain_saved_doc_keys(&app).is_empty());

        // Closing the document flushes immediately without waiting for the debounce timer.
        app.close_document();
        assert_eq!(drain_saved_doc_keys(&app), vec![first_key.clone()]);
        assert!(app.dirty_ink_deadlines.is_empty());

        // Re-open, make another debounced edit, then switch to another document via open_bytes.
        app.open_bytes(&ctx, "first.pdf".into(), TEST_PDF.to_vec(), None);
        app.apply_ink(
            &ctx,
            &first_key,
            vec![InkEvent::Finished(sample_stroke("s-switch", 1))],
        );
        assert!(drain_saved_doc_keys(&app).is_empty());

        app.open_bytes(&ctx, "second.pdf".into(), TEST_PDF.to_vec(), None);
        assert_eq!(drain_saved_doc_keys(&app), vec![first_key]);
        assert!(app.dirty_ink_deadlines.is_empty());
    }

    #[test]
    fn eframe_save_flushes_pending_dirty_ink() {
        use eframe::App as _;

        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        set_ctx_time(&ctx, 10.0);
        let doc_key = "save-hook.pdf::42";
        app.apply_ink(
            &ctx,
            doc_key,
            vec![InkEvent::Finished(sample_stroke("s-save", 1))],
        );
        assert!(drain_saved_doc_keys(&app).is_empty());

        let mut storage = MemoryStorage::default();
        app.save(&mut storage);

        assert_eq!(drain_saved_doc_keys(&app), vec![doc_key.to_string()]);
        assert!(app.dirty_ink_deadlines.is_empty());
    }

    #[test]
    fn edits_during_inflight_save_stay_dirty_and_failures_record_for_retry() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        let doc_key = "inflight.pdf::99";

        set_ctx_time(&ctx, 1.0);
        app.apply_ink(
            &ctx,
            doc_key,
            vec![InkEvent::Finished(sample_stroke("s-1", 1))],
        );
        // Dispatch first save at deadline 1.4.
        app.flush_due_ink(&ctx, 1.45);
        assert_eq!(drain_saved_doc_keys(&app), vec![doc_key.to_string()]);

        // A new edit arrives while the prior save is still in flight.
        set_ctx_time(&ctx, 1.5);
        app.apply_ink(
            &ctx,
            doc_key,
            vec![InkEvent::Finished(sample_stroke("s-2", 1))],
        );
        assert!(app.dirty_ink_deadlines.contains_key(doc_key));

        // Prior save completes with an error: `failed_ink_saves` records it AND the newer edit stays dirty.
        app.ink_storage.push(InkStorageEvent::SavedDoc {
            doc_key: doc_key.to_string(),
            result: Err("quota exceeded".into()),
        });
        app.handle_incoming(&ctx);
        assert!(app.failed_ink_saves.contains(doc_key));
        assert!(app.storage_error.is_some());
        assert!(
            app.dirty_ink_deadlines.contains_key(doc_key),
            "new edit made while prior save was in flight must remain dirty"
        );

        // Next debounce expiry flushes the newer edit.
        app.flush_due_ink(&ctx, 1.95);
        assert_eq!(drain_saved_doc_keys(&app), vec![doc_key.to_string()]);
        assert!(app.dirty_ink_deadlines.is_empty());
    }

    #[test]
    fn closing_an_incomplete_search_does_not_trap_subsequent_submits_on_page_one() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.open_bytes(&ctx, "sample-yejian.pdf".into(), TEST_PDF.to_vec(), None);
        app.search.open = true;
        app.search.query = "e".into();
        app.start_search(&ctx);
        app.step_search(&ctx);
        assert!(app.search.is_searching());
        assert!(app.search.flat_hits.len() > 3);
        assert!(app.search.flat_hits.iter().all(|h| h.page == 1));
        let next = app.search.flat_hits[4].clone();
        assert_eq!(next.snippet[next.span].to_lowercase(), "e");
        app.handle_escape_key();
        assert!(!app.search.is_searching());
        assert!(app.search.flat_hits.is_empty());
        app.search.toggle();
        app.handle_a11y_actions(&ctx, vec![A11yAction::SearchSubmit { reverse: false }]);
        while app.search.is_searching() { app.step_search(&ctx); }
        assert!(app.search.flat_hits.iter().any(|h| h.page > 1));
        assert_eq!(app.search.flat_hits.len(), app.search.total_matches);
    }

    #[test]
    fn chunked_search_finds_hits_and_steps_through_results() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.open_bytes(&ctx, "sample-yejian.pdf".into(), TEST_PDF.to_vec(), None);

        app.search.open = true;
        app.search.query = "yejian".into();
        app.start_search(&ctx);
        assert!(app.search.is_searching());

        let mut steps = 0;
        while app.search.is_searching() && steps < 20 {
            app.step_search(&ctx);
            steps += 1;
        }
        assert!(app.search.completed);
        assert!(app.search.error.is_none());
        assert!(!app.search.flat_hits.is_empty());
        let first_page = app.search.flat_hits[0].page;
        assert_eq!(app.jump_to, Some(first_page));

        if app.search.flat_hits.len() > 1 {
            app.next_search_hit();
            assert_eq!(app.search.active_hit_idx, 1);
            app.prev_search_hit();
            assert_eq!(app.search.active_hit_idx, 0);
        }
    }

    #[test]
    fn bookmark_toggle_and_rotation_persist_via_doc_nav_and_invalidate_cache() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.open_bytes(&ctx, "sample-yejian.pdf".into(), TEST_PDF.to_vec(), None);
        let doc_key = app.active_doc_key().unwrap();

        // Toggle bookmark on page 2
        app.current_page = 2;
        assert!(!app.is_page_bookmarked(2));
        app.toggle_bookmark_current_page(&ctx);
        assert!(app.is_page_bookmarked(2));
        assert_eq!(app.doc_nav[&doc_key].bookmarks.len(), 1);
        assert_eq!(app.doc_nav[&doc_key].bookmarks[0].page, 2);

        // Rotate through all 4 angles and check serialization roundtrip
        app.rotate_cw(&ctx);
        assert_eq!(app.current_rotation(), PageRotation::Deg90);
        let serialized = yejian_core::serialize_doc_nav(&app.doc_nav[&doc_key]).unwrap();
        let restored = yejian_core::deserialize_doc_nav(&serialized).unwrap();
        assert_eq!(restored.rotation, PageRotation::Deg90);
        assert_eq!(restored.bookmarks.len(), 1);
        assert_eq!(restored.bookmarks[0].page, 2);

        app.rotate_cw(&ctx);
        assert_eq!(app.current_rotation(), PageRotation::Deg180);
        app.rotate_cw(&ctx);
        assert_eq!(app.current_rotation(), PageRotation::Deg270);
        app.rotate_cw(&ctx);
        assert_eq!(app.current_rotation(), PageRotation::Deg0);

        // Toggle bookmark off
        app.toggle_bookmark_current_page(&ctx);
        assert!(!app.is_page_bookmarked(2));
    }

    #[test]
    fn escape_dismissal_follows_predictable_priority_order() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.open_bytes(&ctx, "sample-yejian.pdf".into(), TEST_PDF.to_vec(), None);

        app.page_jump_editing = true;
        app.search.open = true;
        app.focus_flight.open = true;
        app.nav_drawer_open = true;
        app.drawer_open = true;
        app.ink.mode = InkMode::Draw;

        app.handle_escape_key();
        assert!(!app.page_jump_editing);
        assert!(app.search.open);

        app.handle_escape_key();
        assert!(!app.search.open);
        assert!(app.focus_flight.open);

        app.handle_escape_key();
        assert!(!app.focus_flight.open);
        assert!(app.nav_drawer_open);

        app.handle_escape_key();
        assert!(!app.nav_drawer_open);
        assert!(app.drawer_open);

        app.handle_escape_key();
        assert!(!app.drawer_open);
        assert!(app.ink.active());

        app.handle_escape_key();
        assert!(!app.ink.active());
    }

    #[test]
    fn live_region_queue_increments_seq_on_repeated_toasts_and_preserves_across_frames() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.settings.lang = "en".into();

        app.toast(&ctx, "Saved");
        assert_eq!(app.status_announcement.seq, 1);
        assert_eq!(app.status_announcement.text, "Saved");
        assert!(!app.status_announcement.assertive);
        app.sync_a11y();
        let first_syncs = app.a11y.sync_count();
        assert_eq!(
            app.a11y.last_snapshot().unwrap().status_announcement.seq,
            1
        );

        // Clearing toast does not wipe the live-region snapshot or trigger a blank rewrite.
        app.toast = None;
        app.sync_a11y();
        assert_eq!(app.a11y.sync_count(), first_syncs);
        assert_eq!(
            app.a11y.last_snapshot().unwrap().status_announcement.text,
            "Saved"
        );

        // Repeating the identical toast still increments `seq` and syncs.
        app.toast(&ctx, "Saved");
        assert_eq!(app.status_announcement.seq, 2);
        app.sync_a11y();
        assert_eq!(app.a11y.sync_count(), first_syncs + 1);
        assert_eq!(
            app.a11y.last_snapshot().unwrap().status_announcement.seq,
            2
        );
    }

    #[test]
    fn live_region_queue_enqueues_storage_errors_page_turns_and_zoom_changes() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.settings.lang = "en".into();
        app.open_bytes(&ctx, "sample-yejian.pdf".into(), TEST_PDF.to_vec(), None);
        let total = app.doc.as_ref().unwrap().doc.page_count();
        assert!(total >= 1);

        // IndexedDB load error -> assertive announcement.
        app.ink_storage
            .push(InkStorageEvent::LoadedAll(Err("quota exceeded".into())));
        app.handle_incoming(&ctx);
        assert_eq!(app.status_announcement.seq, 1);
        assert!(app.status_announcement.assertive);
        assert!(app.status_announcement.text.contains("storage"));

        // IndexedDB save error -> assertive announcement.
        app.ink_storage.push(InkStorageEvent::SavedDoc {
            doc_key: "doc-1".into(),
            result: Err("write failed".into()),
        });
        app.handle_incoming(&ctx);
        assert_eq!(app.status_announcement.seq, 2);
        assert!(app.status_announcement.assertive);
        assert!(app.status_announcement.text.contains("save"));

        // Explicit zoom change -> polite announcement.
        let seq_before_zoom = app.status_announcement.seq;
        app.zoom_by_and_announce(&ctx, 1.2, Vec2::ZERO);
        assert_eq!(app.status_announcement.seq, seq_before_zoom + 1);
        assert!(!app.status_announcement.assertive);
        assert!(app.status_announcement.text.contains("120%"));

        // Continuous wheel/pinch `zoom_by` does not flood announcements.
        let seq_after_explicit_zoom = app.status_announcement.seq;
        app.zoom_by(&ctx, 1.05, Vec2::ZERO);
        assert_eq!(app.status_announcement.seq, seq_after_explicit_zoom);

        // Explicit page jump -> polite announcement.
        app.jump_to_page_and_announce(total, total);
        assert_eq!(app.status_announcement.seq, seq_after_explicit_zoom + 1);
        assert!(!app.status_announcement.assertive);
        assert!(
            app.status_announcement
                .text
                .contains(&format!("Page {total} of {total}"))
        );

        // Toast error (e.g. failed PDF open) -> assertive announcement.
        let seq_before_err = app.status_announcement.seq;
        app.open_bytes(&ctx, "broken.pdf".into(), b"not a pdf".to_vec(), None);
        assert_eq!(app.status_announcement.seq, seq_before_err + 1);
        assert!(app.status_announcement.assertive);
    }

    #[test]
    fn password_actions_reach_the_dialog_above_an_open_garden() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.garden.visit();
        // Supply the pending document directly to test routing without encryption fixtures.
        let dialog = || WebPasswordModal {
            name: "sample.pdf".into(),
            bytes: Arc::new(TEST_PDF.to_vec()),
            password_input: String::new(),
            error_message: None,
            focus_requested: true,
        };
        app.password_modal = Some(dialog());
        app.handle_a11y_actions(
            &ctx,
            vec![
                A11yAction::Pet(PetControl::Toggle),
                A11yAction::CancelPassword,
            ],
        );
        assert!(app.garden.open && app.password_modal.is_none() && app.doc.is_none());

        app.password_modal = Some(dialog());
        app.handle_a11y_actions(&ctx, vec![A11yAction::SubmitPassword(String::new())]);
        assert!(app.garden.open && app.password_modal.is_none() && app.doc.is_some());
    }

    #[test]
    fn live_region_queue_enqueues_password_errors_assertively() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.settings.lang = "en".into();

        // Build a minimal encrypted PDF via lopdf? Instead, verify using `open_bytes` on a
        // real encrypted fixture if available, or directly verify both error branches via
        // `announce_assertive` / `open_bytes`. Let's use the encrypted fixture in yejian-core
        // if present; otherwise verify password error announcement helper.
        let encrypted_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../yejian-core/tests/fixtures/encrypted.pdf"
        );
        if let Ok(bytes) = std::fs::read(encrypted_path) {
            app.open_bytes(&ctx, "encrypted.pdf".into(), bytes.clone(), None);
            assert!(app.password_modal.is_some());
            assert_eq!(app.status_announcement.seq, 1);
            assert!(!app.status_announcement.assertive);

            app.open_bytes(&ctx, "encrypted.pdf".into(), bytes, Some("wrong-password"));
            assert!(app.password_modal.is_some());
            assert_eq!(app.status_announcement.seq, 2);
            assert!(app.status_announcement.assertive);
            assert!(app.status_announcement.text.contains("Wrong password"));
        } else {
            // Exercise assertive password error announcement directly when no fixture exists.
            app.announce_assertive("Wrong password. Please try again.");
            assert_eq!(app.status_announcement.seq, 1);
            assert!(app.status_announcement.assertive);
            assert!(app.status_announcement.text.contains("Wrong password"));
        }
    }

    #[test]
    fn web_open_bytes_shows_localized_skipped_image_toast_and_skips_data_uris() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();

        // Markdown with 2 local images in English -> localized skipped-image toast.
        app.settings.lang = "en".into();
        let md_local = "# Notes\n\n![first](img/a.png)\n\n![second](./b.jpg)\n\n![remote](https://example.com/c.png)\n";
        app.open_bytes(&ctx, "notes.md".into(), md_local.as_bytes().to_vec(), None);
        assert_eq!(app.doc.as_ref().unwrap().doc.skipped_local_images(), 2);
        let (toast_msg, _, is_err) = app.toast.as_ref().expect("expected skipped-image toast");
        assert!(!is_err);
        assert!(toast_msg.contains("2 local images"), "{toast_msg}");
        assert!(toast_msg.contains("browser sandboxing"), "{toast_msg}");

        // HTML with 2 local images in Chinese -> localized skipped-image toast.
        app.settings.lang = "zh".into();
        app.toast = None;
        let html_local = "<html><body><p>你好</p><img src=\"a.png\"><img src=\"sub/b.jpg\"></body></html>";
        app.open_bytes(
            &ctx,
            "page.html".into(),
            html_local.as_bytes().to_vec(),
            None,
        );
        assert_eq!(app.doc.as_ref().unwrap().doc.skipped_local_images(), 2);
        let (toast_msg, _, is_err) = app.toast.as_ref().expect("expected Zh skipped-image toast");
        assert!(!is_err);
        assert!(toast_msg.contains("2 张本地图片"), "{toast_msg}");
        assert!(toast_msg.contains("浏览器沙箱"), "{toast_msg}");

        // Markdown with only a valid data: URI image -> 0 skipped and no toast.
        app.toast = None;
        let svg_data = "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20width%3D%2210%22%20height%3D%2210%22%3E%3Crect%20width%3D%2210%22%20height%3D%2210%22%2F%3E%3C%2Fsvg%3E";
        let md_embedded = format!("# Embedded\n\n![ok]({svg_data})\n");
        app.open_bytes(&ctx, "embedded.md".into(), md_embedded.into_bytes(), None);
        assert_eq!(app.doc.as_ref().unwrap().doc.skipped_local_images(), 0);
        assert!(app.toast.is_none(), "unexpected toast: {:?}", app.toast);
    }

    #[test]
    fn web_open_bytes_shows_specific_localized_import_error_toasts() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();

        let cases: [(&str, Vec<u8>, yejian_core::ImportErrorKind); 4] = [
            ("empty.txt", b"   \n".to_vec(), yejian_core::ImportErrorKind::EmptyFile),
            ("bin.txt", vec![0; 32], yejian_core::ImportErrorKind::BinaryTextFile),
            ("unknown.xyz", b"hello".to_vec(), yejian_core::ImportErrorKind::UnsupportedFormat),
            ("broken.svg", b"<svg".to_vec(), yejian_core::ImportErrorKind::InvalidImage),
        ];

        for (name, bytes, kind) in cases {
            for (lang_id, lang) in [("zh", Lang::Zh), ("en", Lang::En)] {
                app.settings.lang = lang_id.into();
                app.toast = None;
                app.open_bytes(&ctx, name.into(), bytes.clone(), None);
                let (msg, _, is_err) = app
                    .toast
                    .as_ref()
                    .unwrap_or_else(|| panic!("expected error toast for {name} ({lang_id})"));
                assert!(is_err);
                let expected = crate::i18n::import_error_for_lang(kind, lang);
                assert!(
                    msg.contains(expected),
                    "toast for {name} ({lang_id}) was {msg:?}, expected {expected:?}"
                );
            }
        }
    }

    #[test]
    fn two_completed_reads_in_one_frame_are_both_processed_in_order() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.pending_reads = 2;
        for name in ["first.pdf", "second.pdf"] {
            app.inbox.push(Incoming::Loaded { name: name.into(), bytes: TEST_PDF.to_vec() });
        }
        app.handle_incoming(&ctx);
        assert_eq!(app.pending_open.len(), 2);
        assert!(app.loading);
        app.handle_incoming(&ctx);
        assert_eq!(app.doc.as_ref().unwrap().doc.file_name(), "first.pdf");
        assert!(app.loading);
        app.handle_incoming(&ctx);
        assert_eq!(app.doc.as_ref().unwrap().doc.file_name(), "second.pdf");
        assert!(app.pending_open.is_empty() && !app.loading);
    }

    #[test]
    fn dropped_file_sets_loading_stages_pending_open_and_clears_after_open() {
        #[derive(Debug)]
        struct TestDroppedFile {
            path: std::path::PathBuf,
            bytes: Vec<u8>,
        }
        impl egui::DroppedFile for TestDroppedFile {
            fn path(&self) -> &std::path::Path {
                &self.path
            }
            #[cfg(not(target_arch = "wasm32"))]
            fn bytes(&self) -> Result<Vec<u8>, String> {
                Ok(self.bytes.clone())
            }
            #[cfg(target_arch = "wasm32")]
            fn bytes_async(
                &self,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<u8>, String>> + '_>>
            {
                let bytes = self.bytes.clone();
                Box::pin(async move { Ok(bytes) })
            }
        }

        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.settings.lang = "en".into();

        let dropped: egui::DroppedFileHandle = std::sync::Arc::new(TestDroppedFile {
            path: std::path::PathBuf::from("dropped.pdf"),
            bytes: TEST_PDF.to_vec(),
        });
        let raw_drop = egui::RawInput {
            dropped_files: vec![dropped],
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw_drop, |ui| {
            app.handle_incoming(ui.ctx());
        });
        out.textures_delta.clear();

        // Frame 1: drop sets loading + stages bytes in pending_open without calling open_bytes yet.
        assert!(app.loading, "drop must set loading state");
        assert!(
            app.loading_status.is_some(),
            "drop must set loading_status label"
        );
        assert!(
            !app.pending_open.is_empty(),
            "Incoming::Loaded must stage pending_open for the next frame"
        );
        assert!(
            app.doc.is_none(),
            "synchronous open_bytes must wait one frame so the loading indicator paints first"
        );

        // Frame 2: staged pending_open opens the document and clears loading state.
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.handle_incoming(ui.ctx());
        });
        out.textures_delta.clear();
        assert!(app.doc.is_some(), "staged file must open on the next frame");
        assert!(app.pending_open.is_empty());
        assert!(!app.loading, "loading must clear after open_bytes completes");
        assert!(
            app.loading_status.is_none(),
            "loading_status must clear after open_bytes completes"
        );
    }

    #[test]
    fn multi_file_drop_keeps_loading_active_and_cancel_or_error_clears_loading() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.settings.lang = "en".into();

        // Simulate 2 dropped files in flight asynchronously.
        app.pending_reads = 2;
        app.start_loading("Opening…");

        // File 1 finishes reading -> staged in pending_open, 1 read still pending.
        app.inbox.push(Incoming::Loaded {
            name: "first.pdf".into(),
            bytes: TEST_PDF.to_vec(),
        });
        app.handle_incoming(&ctx);
        assert_eq!(app.pending_reads, 1);
        assert!(!app.pending_open.is_empty());
        assert!(app.loading);

        // Next frame opens file 1, but loading must remain active while file 2 is still in flight.
        app.handle_incoming(&ctx);
        assert!(app.doc.is_some());
        assert!(app.pending_open.is_empty());
        assert_eq!(app.pending_reads, 1);
        assert!(
            app.loading,
            "loading must remain active while another dropped file is still reading"
        );
        assert!(app.loading_status.is_some());

        // File 2 fails -> pending_reads reaches 0, loading clears, error toast is set.
        app.inbox.push(Incoming::Error("disk read failed".into()));
        app.handle_incoming(&ctx);
        assert_eq!(app.pending_reads, 0);
        assert!(!app.loading);
        assert!(app.loading_status.is_none());
        assert!(
            app.toast.as_ref().is_some_and(|(_, _, is_err)| *is_err),
            "Incoming::Error must surface an error toast"
        );

        // Cancelling the file picker clears loading immediately.
        app.pending_reads = 1;
        app.start_loading("Opening…");
        app.inbox.push(Incoming::Cancelled);
        app.handle_incoming(&ctx);
        assert_eq!(app.pending_reads, 0);
        assert!(!app.loading, "Incoming::Cancelled must clear loading");
        assert!(app.loading_status.is_none());

        // Global loading pill renders in show_toast even while a document is already open.
        assert!(app.doc.is_some());
        app.start_loading("Opening…");
        let palette = app.palette();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 768.0));
        let chrome = ActiveHudChrome {
            screen,
            top_bar_bottom: 64.0,
            bottom_pill: None,
            ink_toolbar: None,
            flight_hud: None,
            drawer: None,
        };
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                app.show_toast(ui.ctx(), &chrome, &palette);
            },
        );
        out.textures_delta.clear();
        assert!(
            ctx.memory(|m| m.area_rect(egui::Id::unique("yejian-web-toast")))
                .is_some(),
            "global loading pill must render even when self.doc.is_some()"
        );
    }

    #[test]
    fn keyboard_clarity_controls_change_render_keys_and_reset_independently() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.handle_a11y_actions(&ctx, vec![
            A11yAction::SelectDrawerTab(A11yDrawerTab::Clarity),
            A11yAction::SetContrast(900), A11yAction::SetGamma(18), A11yAction::SetSharpen(25),
            A11yAction::AdaptDiagrams(true), A11yAction::SelectTone(UiTone::Dark),
        ]);
        let changed = app.theme_render_key();
        app.sync_a11y();
        assert_eq!(app.a11y.last_snapshot().unwrap().clarity_percent, [150, 70, 25]);
        app.handle_a11y_actions(&ctx, vec![A11yAction::ResetClarity]);
        app.sync_a11y();
        let snap = app.a11y.last_snapshot().unwrap();
        assert_eq!(snap.clarity_percent, [100, 100, 0]);
        assert!(snap.adapt_diagrams);
        assert_eq!(snap.tone, UiTone::Dark);
        assert_ne!(app.theme_render_key(), changed);
    }

    #[test]
    fn settings_serde_defaults_new_appearance_fields() {
        let mut storage = MemoryStorage::default();
        storage.set_string(
            "yejian-web",
            r#"(lang:"en",background:"sea_salt",ink:"original")"#.to_string(),
        );
        let legacy: Settings = eframe::get_value(&storage, "yejian-web")
            .expect("legacy web settings RON should deserialize with defaults");
        assert!(legacy.preserve_images);
        assert!(!legacy.smart_diagram_adaptive);
        assert_eq!(legacy.contrast, 1.0);
        assert_eq!(legacy.gamma, 1.0);
        assert_eq!(legacy.sharpen, 0.0);
        assert_eq!(legacy.ui_tone, UiTone::Auto);
        assert_eq!(legacy.custom_paper_hex, "#FAF3E0");
        assert_eq!(legacy.custom_ink_hex, "#2B2118");
    }

    #[test]
    fn web_theme_render_key_invalidates_on_clarity_smart_images_and_custom_ink() {
        let mut app = make_test_web_app();
        let base_key = app.theme_render_key();

        app.settings.preserve_images = false;
        assert_ne!(app.theme_render_key(), base_key);
        app.settings.preserve_images = true;

        app.settings.smart_diagram_adaptive = true;
        assert_ne!(app.theme_render_key(), base_key);
        app.settings.smart_diagram_adaptive = false;

        app.settings.contrast = 1.25;
        assert_ne!(app.theme_render_key(), base_key);
        app.settings.contrast = 1.0;

        app.settings.gamma = 0.85;
        assert_ne!(app.theme_render_key(), base_key);
        app.settings.gamma = 1.0;

        app.settings.sharpen = 0.4;
        assert_ne!(app.theme_render_key(), base_key);
        app.settings.sharpen = 0.0;

        app.settings.ink = "custom".into();
        app.settings.custom_paper_hex = "#121820".into();
        app.settings.custom_ink_hex = "#EAECEF".into();
        let custom_key = app.theme_render_key();
        assert_ne!(custom_key, base_key);
        assert_eq!(custom_key.paper_hex, "#121820");
        assert_eq!(custom_key.ink_hex, "#EAECEF");

        // Clamping preserves core ThemeRenderOptions ranges
        app.settings.contrast = 9.0;
        app.settings.gamma = 0.1;
        app.settings.sharpen = 5.0;
        let opts = app.theme_render_options();
        assert_eq!(opts.contrast, 1.5);
        assert_eq!(opts.gamma, 0.7);
        assert_eq!(opts.sharpen, 1.0);

        // Reset restores all appearance & clarity defaults
        app.settings.ui_tone = UiTone::Dark;
        app.reset_appearance_to_defaults();
        assert_eq!(app.theme_render_key(), base_key);
        assert_eq!(app.settings.ui_tone, UiTone::Auto);
    }

    #[test]
    fn web_palette_respects_ui_tone_override() {
        let mut app = make_test_web_app();
        app.settings.background = "sea_salt".into(); // light backdrop
        app.settings.ui_tone = UiTone::Auto;
        assert!(!app.palette().is_dark);

        app.settings.ui_tone = UiTone::Dark;
        assert!(app.palette().is_dark);

        app.settings.ui_tone = UiTone::Light;
        assert!(!app.palette().is_dark);
    }

    #[test]
    fn sync_a11y_skips_unchanged_frames_and_rebuilds_on_state_changes() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.settings.lang = "en".into();
        app.open_bytes(&ctx, "sample-yejian.pdf".into(), TEST_PDF.to_vec(), None);
        app.visible_pages = (1, 1);
        app.page_texts.insert(1, "Page one text".into());

        // First sync builds the snapshot.
        assert!(app.sync_a11y());
        let syncs = app.a11y.sync_count();

        // Consecutive unchanged frames skip rebuilding A11ySnapshot completely.
        assert!(!app.sync_a11y());
        assert!(!app.sync_a11y());
        assert_eq!(app.a11y.sync_count(), syncs);

        // Changing current_page rebuilds immediately.
        app.current_page = 2;
        assert!(app.sync_a11y());
        assert_eq!(app.a11y.last_snapshot().unwrap().current_page, 2);
        assert!(!app.sync_a11y());

        // Changing visible_pages rebuilds immediately.
        app.visible_pages = (1, 2);
        assert!(app.sync_a11y());
        assert_eq!(app.a11y.last_snapshot().unwrap().visible_pages.len(), 2);
        assert!(!app.sync_a11y());

        // Extracted page_texts arriving for a visible page rebuilds immediately.
        app.page_texts.insert(2, "Extracted page two".into());
        assert!(app.sync_a11y());
        assert_eq!(
            app.a11y.last_snapshot().unwrap().visible_pages[1].text,
            "Extracted page two"
        );
        assert!(!app.sync_a11y());

        // Triggering a toast rebuilds immediately via status_announcement.
        app.toast(&ctx, "Bookmarked page 2");
        assert!(app.sync_a11y());
        assert_eq!(
            app.a11y.last_snapshot().unwrap().status_announcement.text,
            "Bookmarked page 2"
        );
        assert!(!app.sync_a11y());

        // Changing loading state rebuilds immediately.
        app.loading = true;
        assert!(app.sync_a11y());
        assert!(app.a11y.last_snapshot().unwrap().loading);
        app.loading = false;
        assert!(app.sync_a11y());
        assert!(!app.a11y.last_snapshot().unwrap().loading);
        assert!(!app.sync_a11y());

        // Opening Pet Garden and updating its state rebuilds immediately.
        app.garden.visit();
        assert!(app.sync_a11y());
        assert!(app.a11y.last_snapshot().unwrap().garden.is_some());
        assert!(!app.sync_a11y());

        app.garden
            .adopt(yejian_core::pet::Kind::Budi, 1_797_984_000_000, 1.0);
        assert!(app.sync_a11y());
        assert!(
            app.a11y
                .last_snapshot()
                .unwrap()
                .garden
                .as_ref()
                .unwrap()
                .pet
                .is_some()
        );
        assert!(!app.sync_a11y());

        app.garden.home.reduce_motion = true;
        assert!(app.sync_a11y());
        assert!(
            app.a11y
                .last_snapshot()
                .unwrap()
                .garden
                .as_ref()
                .unwrap()
                .reduced
        );
        assert!(!app.sync_a11y());

        // Closing Pet Garden rebuilds immediately and settles back to skipping.
        app.garden.open = false;
        assert!(app.sync_a11y());
        assert!(app.a11y.last_snapshot().unwrap().garden.is_none());
        assert!(!app.sync_a11y());
    }

    #[test]
    fn web_outline_bookmarks_and_search_expose_shared_accessible_primitives() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let palette = YejianPalette::for_polarity(true);
        let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 700.0));

        // 1. Outline disclosure target >= 24x24 px, aligned leaf indentation, AccessKit state.
        let outline_nodes = [
            OutlineNode {
                title: "Part I".into(),
                page: Some(1),
                level: 0,
                children: vec![OutlineNode {
                    title: "Child".into(),
                    page: Some(2),
                    level: 1,
                    children: vec![],
                }],
            },
            OutlineNode {
                title: "Part II".into(),
                page: Some(4),
                level: 0,
                children: vec![],
            },
        ];
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(4, 4))
                        .show(ui, |ui| {
                            crate::shared_ui::render_outline_tree(ui, &outline_nodes, Some(1), &palette, &|_| false);
                        });
                });
            },
        );
        out.textures_delta.clear();
        let update = out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("outline accesskit update");
        let collapse_label = crate::trf!("收起「{}」", "Collapse {}", "Part I");
        let part1_label = crate::trf!("{}，第 {} 页", "{}, page {}", "Part I", 1);
        let part2_label = crate::trf!("{}，第 {} 页", "{}, page {}", "Part II", 4);

        let disc_bounds = update
            .nodes
            .iter()
            .find_map(|(_, n)| {
                (n.role() == egui::accesskit::Role::Button
                    && n.label() == Some(collapse_label.as_str())
                    && n.is_expanded() == Some(true))
                .then(|| n.bounds())
                .flatten()
            })
            .expect("web outline disclosure button should expose expanded=true");
        assert!(disc_bounds.width() >= 24.0 && disc_bounds.height() >= 24.0);

        let p1_bounds = update
            .nodes
            .iter()
            .find_map(|(_, n)| {
                (n.role() == egui::accesskit::Role::Button
                    && n.label() == Some(part1_label.as_str())
                    && n.toggled() == Some(egui::accesskit::Toggled::True))
                .then(|| n.bounds())
                .flatten()
            })
            .expect("active web outline row should expose Toggled::True");
        let p2_bounds = update
            .nodes
            .iter()
            .find_map(|(_, n)| {
                (n.role() == egui::accesskit::Role::Button
                    && n.label() == Some(part2_label.as_str())
                    && n.toggled() == Some(egui::accesskit::Toggled::False))
                .then(|| n.bounds())
                .flatten()
            })
            .expect("leaf web outline row should expose Toggled::False");
        assert!((p1_bounds.x0 - p2_bounds.x0).abs() < 0.5);

        // 2. Bookmarks and search overlay expose labeled_text_edit and nav_row buttons.
        let mut app = make_test_web_app();
        app.settings.lang = "en".into();
        app.open_bytes(&ctx, "sample-yejian.pdf".into(), TEST_PDF.to_vec(), None);
        app.toggle_bookmark_current_page(&ctx);
        app.nav_drawer_open = true;
        app.nav_tab = NavTab::Bookmarks;
        app.search.open = true;
        app.search.query = "sample".into();
        app.search.last_executed_query = "sample".into();
        app.search.show_snippets = true;
        app.search.request_id = 1;
        app.search.flat_hits = vec![WebSearchHit {
            page: 1,
            snippet: "A sample snippet".into(),
                span: 2..8,
                highlights: Vec::new(),
            page_matches: 1,
        }];
        app.search.active_hit_idx = 0;

        // Frame 1 lays out the new floating Areas; Frame 2 has settled AccessKit nodes.
        let mut warmup = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            },
            |ui| {
                let c = ui.ctx().clone();
                app.show_nav_drawer(&c, &palette);
                app.show_search_overlay(&c, None, &palette);
            },
        );
        warmup.textures_delta.clear();

        let mut out2 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            },
            |ui| {
                let c = ui.ctx().clone();
                app.show_nav_drawer(&c, &palette);
                app.show_search_overlay(&c, None, &palette);
            },
        );
        out2.textures_delta.clear();
        let update2 = out2
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("drawer/search accesskit update");

        let search_label = tr("搜索全文", "Search document");
        assert!(
            update2.nodes.iter().any(|(_, n)| {
                n.role() == egui::accesskit::Role::TextInput && n.label() == Some(search_label)
            }),
            "web search input should expose localized AccessKit label"
        );
        let bm_label = crate::trf!("第 {} 页", "Page {}", 1);
        assert!(
            update2.nodes.iter().any(|(_, n)| {
                n.role() == egui::accesskit::Role::Button
                    && n.label() == Some(bm_label.as_str())
                    && n.toggled() == Some(egui::accesskit::Toggled::True)
            }),
            "web bookmark row should expose Button role, label, and Toggled::True"
        );
        let snippet_label = crate::trf!("第 {} 页：{}", "Page {}: {}", 1, "A sample snippet");
        assert!(
            update2.nodes.iter().any(|(_, n)| {
                n.role() == egui::accesskit::Role::Button
                    && n.label() == Some(snippet_label.as_str())
                    && n.toggled() == Some(egui::accesskit::Toggled::True)
            }),
            "web search snippet row should expose Button role, label, and Toggled::True"
        );
    }

    #[test]
    fn search_a11y_actions_update_snapshot_and_emit_live_region_announcements() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.settings.lang = "en".into();
        app.open_bytes(&ctx, "sample-yejian.pdf".into(), TEST_PDF.to_vec(), None);

        // Open search via A11yAction and enter a query that yields no matches.
        app.handle_a11y_actions(
            &ctx,
            vec![
                A11yAction::ToggleSearch,
                A11yAction::SetSearchQuery("zzzz_nonexistent_token_999".into()),
                A11yAction::SearchSubmit { reverse: false },
            ],
        );
        assert!(app.search.open);
        assert!(app.search.is_searching());
        // Search start emits polite announcement.
        assert!(!app.status_announcement.assertive);
        assert!(app.status_announcement.text.contains("Searching for"));

        while app.search.is_searching() {
            app.step_search(&ctx);
        }
        assert!(app.search.completed);
        assert!(app.search.flat_hits.is_empty());
        assert!(!app.status_announcement.assertive);
        assert_eq!(app.status_announcement.text, "No matches found");

        // Invalid regex emits an assertive alert and populates search.error in snapshot.
        app.handle_a11y_actions(
            &ctx,
            vec![
                A11yAction::SetSearchQuery("[unclosed".into()),
                A11yAction::ToggleSearchRegex,
            ],
        );
        assert!(app.search.regex);
        while app.search.is_searching() {
            app.step_search(&ctx);
        }
        assert!(app.search.error.is_some());
        assert!(app.status_announcement.assertive);
        assert!(app.status_announcement.text.contains("Search error"));

        app.sync_a11y();
        let snap = app.a11y.last_snapshot().unwrap();
        assert!(snap.search_open);
        assert!(snap.search.regex);
        assert!(snap.search.error.is_some());

        // Populate hits and verify next/prev/jump/snippets/close actions and polite announcements.
        app.search.error = None;
        app.search.flat_hits = vec![
            WebSearchHit {
                page: 1,
                snippet: "First hit".into(),
                span: 6..9,
                highlights: Vec::new(),
                page_matches: 1,
            },
            WebSearchHit {
                page: 2,
                snippet: "Second hit".into(),
                span: 7..10,
                highlights: Vec::new(),
                page_matches: 1,
            },
        ];
        app.search.total_matches = 2;
        app.search.active_hit_idx = 0;

        app.handle_a11y_actions(&ctx, vec![A11yAction::NextSearchHit]);
        assert_eq!(app.search.active_hit_idx, 1);
        assert_eq!(app.jump_to, Some(2));
        assert!(!app.status_announcement.assertive);
        assert_eq!(app.status_announcement.text, "Match 2 of 2, page 2");

        app.handle_a11y_actions(&ctx, vec![A11yAction::PrevSearchHit]);
        assert_eq!(app.search.active_hit_idx, 0);
        assert_eq!(app.jump_to, Some(1));
        assert_eq!(app.status_announcement.text, "Match 1 of 2, page 1");

        app.handle_a11y_actions(
            &ctx,
            vec![
                A11yAction::JumpToSearchHit(1),
                A11yAction::ToggleSearchSnippets,
            ],
        );
        assert_eq!(app.search.active_hit_idx, 1);
        assert!(!app.search.show_snippets);

        app.handle_a11y_actions(&ctx, vec![A11yAction::CloseSearch]);
        assert!(!app.search.open);
    }

    #[test]
    fn navigator_a11y_actions_manage_outline_and_bookmarks_with_announcements() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.settings.lang = "en".into();
        app.open_bytes(&ctx, "sample-yejian.pdf".into(), TEST_PDF.to_vec(), None);

        // Attach a synthetic nested outline to verify flattening and expand/collapse toggling.
        if let Some(doc) = app.doc.as_mut() {
            doc.outline = vec![OutlineNode {
                title: "Part I".into(),
                page: Some(1),
                level: 0,
                children: vec![OutlineNode {
                    title: "Chapter 1".into(),
                    page: Some(1),
                    level: 1,
                    children: vec![OutlineNode {
                        title: "Section 1.1".into(),
                        page: Some(1),
                        level: 2,
                        children: Vec::new(),
                    }],
                }],
            }];
        }

        // Open navigator, bookmark current page, and sync snapshot.
        app.handle_a11y_actions(
            &ctx,
            vec![A11yAction::ToggleNavDrawer, A11yAction::ToggleBookmark],
        );
        assert!(app.nav_drawer_open);
        app.sync_a11y();
        let snap = app.a11y.last_snapshot().unwrap();
        assert!(snap.nav.has_outline);
        // Root ("0") is expanded by default, child ("0.0") is collapsed by default.
        assert_eq!(snap.nav.outline_items.len(), 2);
        assert_eq!(snap.nav.outline_items[0].path, "0");
        assert!(snap.nav.outline_items[0].expanded);
        assert_eq!(snap.nav.outline_items[1].path, "0.0");
        assert!(!snap.nav.outline_items[1].expanded);
        assert_eq!(snap.nav.bookmarks.len(), 1);
        let bm_id = snap.nav.bookmarks[0].id.clone();

        // Expand nested child "0.0" -> now 3 visible outline items.
        app.handle_a11y_actions(&ctx, vec![A11yAction::ToggleOutlineExpanded("0.0".into())]);
        app.sync_a11y();
        let snap = app.a11y.last_snapshot().unwrap();
        assert_eq!(snap.nav.outline_items.len(), 3);
        assert_eq!(snap.nav.outline_items[2].path, "0.0.0");
        assert_eq!(snap.nav.outline_items[2].depth, 2);

        // Switch to Bookmarks tab, remove bookmark -> emits polite status announcement.
        app.handle_a11y_actions(
            &ctx,
            vec![
                A11yAction::SelectNavTab(A11yNavTab::Bookmarks),
                A11yAction::RemoveBookmark(bm_id),
            ],
        );
        assert!(app.nav_tab == NavTab::Bookmarks);
        assert!(!app.status_announcement.assertive);
        assert_eq!(app.status_announcement.text, "Removed bookmark on page 1");
        app.sync_a11y();
        assert!(app.a11y.last_snapshot().unwrap().nav.bookmarks.is_empty());

        app.handle_a11y_actions(&ctx, vec![A11yAction::CloseNavDrawer]);
        assert!(!app.nav_drawer_open);
    }

    #[test]
    fn garden_preview_never_spends_dew_without_confirmation() {
        use yejian_core::pet::{Decor, Kind};
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        let now = (current_unix_secs_f64() * 1000.) as i64;
        app.garden.visit();
        app.garden.adopt(Kind::Budi, now, 1.);
        let decor = Decor::Rainbow;
        let price = decor.price();
        app.garden.home.pet.as_mut().unwrap().life.dew = price;
        let click = |app: &mut WebReaderApp, action| {
            app.handle_a11y_actions(&ctx, vec![A11yAction::Pet(action)]);
            app.sync_a11y();
        };
        click(&mut app, PetControl::SelectTab(A11yGardenTab::Garden));
        click(&mut app, PetControl::Decorate(decor));
        let snap = app.a11y.last_snapshot().unwrap().garden.as_ref().unwrap();
        assert_eq!(snap.preview.as_ref().unwrap().1, price);
        assert_eq!(app.garden.home.pet.as_ref().unwrap().life.dew, price);
        click(&mut app, PetControl::CancelPurchase);
        assert!(app.garden.purchase_preview().is_none());
        click(&mut app, PetControl::Decorate(decor));
        click(&mut app, PetControl::SelectTab(A11yGardenTab::Settings));
        assert!(app.garden.purchase_preview().is_none());
        click(&mut app, PetControl::DockBuddy(false, false));
        click(&mut app, PetControl::MoveBuddy(1, 0));
        assert_eq!(app.a11y.last_snapshot().unwrap().garden.as_ref().unwrap().buddy_position, (10, 0));
        click(&mut app, PetControl::SelectTab(A11yGardenTab::Garden));
        click(&mut app, PetControl::Decorate(decor));
        click(&mut app, PetControl::ConfirmPurchase);
        click(&mut app, PetControl::ConfirmPurchase);
        let life = &app.garden.home.pet.as_ref().unwrap().life;
        assert_eq!(life.dew, 0);
        assert!(life.shows(decor));
    }

    #[test]
    fn pet_garden_a11y_controls_cover_tabs_settings_badges_games_and_escape() {
        use yejian_core::pet::{Action, Badge, Game, Kind};

        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.settings.lang = "en".into();

        // Open Pet Garden, choose species, adopt with custom name.
        app.handle_a11y_actions(
            &ctx,
            vec![
                A11yAction::Pet(PetControl::Toggle),
                A11yAction::Pet(PetControl::SelectKind(Kind::Astra)),
                A11yAction::Pet(PetControl::AdoptWithName("Nova".into())),
            ],
        );
        assert!(app.garden.open);
        assert_eq!(app.garden.home.pet.as_ref().unwrap().name, "Nova");
        assert_eq!(app.garden.home.pet.as_ref().unwrap().kind, Kind::Astra);

        // Switch tabs, rename, switch species, adjust stage zoom & buddy size, hide/restore today.
        app.handle_a11y_actions(
            &ctx,
            vec![
                A11yAction::Pet(PetControl::SelectTab(A11yGardenTab::Settings)),
                A11yAction::Pet(PetControl::Rename("Star".into())),
                A11yAction::Pet(PetControl::SelectKind(Kind::BudiRose)),
                A11yAction::Pet(PetControl::StageZoomIn),
                A11yAction::Pet(PetControl::SetBuddyScale(150)),
                A11yAction::Pet(PetControl::StepBuddyScale(10)),
                A11yAction::Pet(PetControl::HideBuddyToday),
            ],
        );
        assert_eq!(app.garden.tab(), A11yGardenTab::Settings.index());
        assert_eq!(app.garden.home.pet.as_ref().unwrap().name, "Star");
        assert_eq!(app.garden.home.pet.as_ref().unwrap().kind, Kind::BudiRose);
        assert!(app.garden.stage_zoom_percent() > 100);
        assert_eq!((app.garden.home.buddy.scale * 100.).round() as u32, 160);
        assert!(app.garden.home.hidden_on.is_some());

        app.handle_a11y_actions(
            &ctx,
            vec![
                A11yAction::Pet(PetControl::StageZoomReset),
                A11yAction::Pet(PetControl::RestoreBuddyToday),
                A11yAction::Pet(PetControl::ResetBuddy),
                A11yAction::Pet(PetControl::Care(Action::Pat)),
            ],
        );
        assert_eq!(app.garden.stage_zoom_percent(), 100);
        assert!(app.garden.home.hidden_on.is_none());
        assert_eq!((app.garden.home.buddy.scale * 100.).round() as u32, 100);

        // Verify snapshot exposes all 16 badges, pet reply message, and save_failed alert.
        app.garden.save_failed = true;
        app.sync_a11y();
        let snap = app.a11y.last_snapshot().unwrap();
        let garden_snap = snap.garden.as_ref().unwrap();
        assert!(garden_snap.save_failed);
        assert!(garden_snap.message.is_some());
        let pet_snap = garden_snap.pet.as_ref().unwrap();
        assert_eq!(pet_snap.badges.len(), Badge::ALL.len());
        assert_eq!(pet_snap.badges.len(), 16);

        // Start Element pairs, flip a card, then Escape exits game first, second Escape closes garden.
        app.handle_a11y_actions(
            &ctx,
            vec![
                A11yAction::Pet(PetControl::StartGame(Game::Memory)),
                A11yAction::Pet(PetControl::FlipMemoryCard(0)),
            ],
        );
        app.sync_a11y();
        assert!(matches!(
            app.a11y
                .last_snapshot()
                .unwrap()
                .garden
                .as_ref()
                .unwrap()
                .active_game,
            Some(GardenGameSnapshot::Memory { .. })
        ));

        app.handle_a11y_actions(&ctx, vec![A11yAction::Pet(PetControl::Escape)]);
        assert!(app.garden.open);
        assert!(app.garden.active_game_state().is_none());

        // Start Dew catch, move leaf left/right, then Escape exits game.
        app.handle_a11y_actions(
            &ctx,
            vec![
                A11yAction::Pet(PetControl::StartGame(Game::Catch)),
                A11yAction::Pet(PetControl::CatchMoveLeft),
            ],
        );
        app.sync_a11y();
        match &app
            .a11y
            .last_snapshot()
            .unwrap()
            .garden
            .as_ref()
            .unwrap()
            .active_game
        {
            Some(GardenGameSnapshot::Catch { leaf_percent, .. }) => {
                assert!(*leaf_percent < 50);
            }
            other => panic!("expected Catch game snapshot, got {other:?}"),
        }
        app.handle_a11y_actions(&ctx, vec![A11yAction::Pet(PetControl::Escape)]);
        assert!(app.garden.open);

        // Two-step start-over reset confirmation
        app.handle_a11y_actions(&ctx, vec![A11yAction::Pet(PetControl::RequestReset)]);
        assert!(app.garden.confirm_reset());
        app.handle_a11y_actions(&ctx, vec![A11yAction::Pet(PetControl::CancelReset)]);
        assert!(!app.garden.confirm_reset());
        assert!(app.garden.home.pet.is_some());
        app.handle_a11y_actions(
            &ctx,
            vec![
                A11yAction::Pet(PetControl::RequestReset),
                A11yAction::Pet(PetControl::ConfirmReset),
            ],
        );
        assert!(app.garden.home.pet.is_none());

        // Escape with no active game closes Pet Garden.
        app.handle_a11y_actions(&ctx, vec![A11yAction::Pet(PetControl::Escape)]);
        assert!(!app.garden.open);
    }

    #[test]
    fn print_modal_actions_and_escape_priority() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.open_bytes(&ctx, "sample.pdf".into(), TEST_PDF.to_vec(), None);

        app.handle_a11y_actions(&ctx, vec![A11yAction::OpenPrint]);
        assert!(app.print_modal.open);
        assert!(!app.ink.active());

        app.sync_a11y();
        let snap = app.a11y.last_snapshot().unwrap();
        assert!(snap.print_open);
        assert_eq!(snap.active_modal(), Some(crate::a11y::A11yModalKind::Print));

        app.handle_escape_key();
        assert!(!app.print_modal.open);
        assert!(!app.ink.active());
    }

    #[test]
    fn web_bookmark_rename_trims_clears_and_round_trips_doc_nav() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.settings.lang = "en".into();
        app.open_bytes(&ctx, "sample.pdf".into(), TEST_PDF.to_vec(), None);
        let doc_key = app.active_doc_key().unwrap();

        app.toggle_bookmark_current_page(&ctx);
        let bm_id = app.doc_nav[&doc_key].bookmarks[0].id.clone();

        // Rename trims leading/trailing whitespace and emits polite announcement.
        assert!(app.rename_bookmark(&ctx, &bm_id, "  Key Findings  "));
        assert_eq!(app.doc_nav[&doc_key].bookmarks[0].title, "Key Findings");
        assert!(!app.status_announcement.assertive);
        assert_eq!(
            app.status_announcement.text,
            "Renamed bookmark on page 1 to Key Findings"
        );

        // Persisted JSON round-trips custom title cleanly.
        let json = yejian_core::serialize_doc_nav(&app.doc_nav[&doc_key]).unwrap();
        let restored = yejian_core::deserialize_doc_nav(&json).unwrap();
        assert_eq!(restored.bookmarks[0].id, bm_id);
        assert_eq!(restored.bookmarks[0].title, "Key Findings");

        // Clearing title stores empty string so UI falls back to default localized page label.
        assert!(app.rename_bookmark(&ctx, &bm_id, "   "));
        assert!(app.doc_nav[&doc_key].bookmarks[0].title.is_empty());
        assert_eq!(
            app.status_announcement.text,
            "Reset bookmark title on page 1"
        );

        // Escape cancels inline bookmark editing before closing the nav drawer.
        app.nav_drawer_open = true;
        app.editing_bookmark_id = Some(bm_id);
        app.handle_escape_key();
        assert!(app.editing_bookmark_id.is_none());
        assert!(app.nav_drawer_open);
    }

    #[test]
    fn web_bookmark_undo_restores_from_drawer_and_toolbar_and_expires_after_8s() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.settings.lang = "en".into();
        app.open_bytes(&ctx, "sample.pdf".into(), TEST_PDF.to_vec(), None);
        let doc_key = app.active_doc_key().unwrap();

        // Create and rename a bookmark.
        app.toggle_bookmark_current_page(&ctx);
        let bm_id = app.doc_nav[&doc_key].bookmarks[0].id.clone();
        assert!(app.rename_bookmark(&ctx, &bm_id, "Executive Summary"));

        // 1. Delete via drawer remove_bookmark -> queues undo -> restore preserves ID and title.
        app.remove_bookmark(&ctx, &bm_id);
        assert!(app.doc_nav[&doc_key].bookmarks.is_empty());
        assert!(app.pending_bookmark_undo.is_some());
        assert!(app.undo_bookmark_deletion(&ctx));
        assert!(app.pending_bookmark_undo.is_none());
        assert_eq!(app.doc_nav[&doc_key].bookmarks.len(), 1);
        assert_eq!(app.doc_nav[&doc_key].bookmarks[0].id, bm_id);
        assert_eq!(app.doc_nav[&doc_key].bookmarks[0].title, "Executive Summary");

        // 2. Delete via toolbar toggle_bookmark_current_page -> queues undo -> restore works.
        app.toggle_bookmark_current_page(&ctx);
        assert!(app.doc_nav[&doc_key].bookmarks.is_empty());
        assert!(app.pending_bookmark_undo.is_some());
        assert!(app.undo_bookmark_deletion(&ctx));
        assert_eq!(app.doc_nav[&doc_key].bookmarks.len(), 1);
        assert_eq!(app.doc_nav[&doc_key].bookmarks[0].id, bm_id);
        assert_eq!(app.doc_nav[&doc_key].bookmarks[0].title, "Executive Summary");

        // 3. Undo expires after 8 seconds.
        app.remove_bookmark(&ctx, &bm_id);
        let deleted_at = app.pending_bookmark_undo.as_ref().unwrap().deleted_at;
        app.prune_expired_bookmark_undo(deleted_at + 7.9);
        assert!(app.pending_bookmark_undo.is_some());
        app.prune_expired_bookmark_undo(deleted_at + 8.0);
        assert!(app.pending_bookmark_undo.is_none());
    }

    #[test]
    fn web_undo_toast_stacks_above_non_interactive_toast_without_overlap() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
        let chrome = ActiveHudChrome {
            screen,
            top_bar_bottom: 48.0,
            bottom_pill: Some(Rect::from_min_size(pos2(500.0, 740.0), vec2(280.0, 42.0))),
            ink_toolbar: None,
            flight_hud: None,
            drawer: None,
        };
        let base_offset = compute_toast_anchor_offset(&chrome, 280.0);
        let alone_offset = compute_undo_toast_anchor_offset(&chrome, 280.0, false);
        assert_eq!(alone_offset, base_offset);

        let stacked_offset = compute_undo_toast_anchor_offset(&chrome, 280.0, true);
        let base_top = screen.bottom() + base_offset.y - TOAST_ESTIMATED_HEIGHT;
        let stacked_bottom = screen.bottom() + stacked_offset.y;
        assert!(
            stacked_bottom <= base_top - 10.0,
            "undo toast ({stacked_bottom}) should sit cleanly above loading/status toast ({base_top})"
        );
        assert!(
            stacked_bottom - TOAST_ESTIMATED_HEIGHT >= chrome.top_bar_bottom,
            "undo toast should never clip into the top bar"
        );
    }

    #[test]
    fn web_a11y_actions_rename_and_undo_bookmark_with_polite_announcements() {
        let ctx = egui::Context::default();
        let mut app = make_test_web_app();
        app.settings.lang = "en".into();
        app.open_bytes(&ctx, "sample.pdf".into(), TEST_PDF.to_vec(), None);

        app.handle_a11y_actions(
            &ctx,
            vec![
                A11yAction::ToggleNavDrawer,
                A11yAction::SelectNavTab(A11yNavTab::Bookmarks),
                A11yAction::ToggleBookmark,
            ],
        );
        app.sync_a11y();
        let bm_id = app.a11y.last_snapshot().unwrap().nav.bookmarks[0].id.clone();

        // Rename via A11yAction -> updates snapshot and emits polite announcement.
        app.handle_a11y_actions(
            &ctx,
            vec![A11yAction::RenameBookmark {
                id: bm_id.clone(),
                title: "  Appendix A  ".into(),
            }],
        );
        assert!(!app.status_announcement.assertive);
        assert_eq!(
            app.status_announcement.text,
            "Renamed bookmark on page 1 to Appendix A"
        );
        app.sync_a11y();
        assert_eq!(
            app.a11y.last_snapshot().unwrap().nav.bookmarks[0].title,
            "Appendix A"
        );

        // Delete via A11yAction -> exposes bookmark_undo in snapshot.
        app.handle_a11y_actions(&ctx, vec![A11yAction::RemoveBookmark(bm_id.clone())]);
        app.sync_a11y();
        let snap = app.a11y.last_snapshot().unwrap();
        assert!(snap.nav.bookmarks.is_empty());
        assert_eq!(
            snap.bookmark_undo,
            Some(BookmarkUndoSnapshot {
                page: 1,
                title: "Appendix A".into(),
            })
        );

        // Undo via A11yAction -> restores bookmark with custom title and clears bookmark_undo.
        app.handle_a11y_actions(&ctx, vec![A11yAction::UndoBookmarkDelete]);
        assert!(!app.status_announcement.assertive);
        assert_eq!(app.status_announcement.text, "Restored bookmark on page 1");
        app.sync_a11y();
        let snap = app.a11y.last_snapshot().unwrap();
        assert!(snap.bookmark_undo.is_none());
        assert_eq!(snap.nav.bookmarks.len(), 1);
        assert_eq!(snap.nav.bookmarks[0].id, bm_id);
        assert_eq!(snap.nav.bookmarks[0].title, "Appendix A");
    }
}
