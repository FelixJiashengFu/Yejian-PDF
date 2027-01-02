//! Shared desktop application state structs for multi-tab PDF reading, appearance,
//! search, annotations, focus timer, and PDF toolkit.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::TextureHandle;
use image::RgbaImage;
use yejian_core::{
    AnnotationMutation, BACKGROUNDS, BookmarkEntry, DetailedPdfInfo, DocumentAnnotations,
    HighlightColor, HighlightEntry, ImageOutputFormat, InkHistory, NormRect, OutlineNode, PageLink,
    PageNoteEntry, PageRotation, PageSizePt, PageTextData, Polarity, ResolvedPaperInk,
    ThemeRenderOptions, UiTone, YejianDocument, now_iso8601, resolve_paper_ink,
};

use crate::cli::LayoutMode;
use crate::worker::ToolkitOutcome;

/// Zoom sizing policy for the active document tab.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ZoomMode {
    FitWidth,
    FitPage,
    Custom(f32),
}

impl Default for ZoomMode {
    fn default() -> Self {
        Self::Custom(100.0)
    }
}

/// Active tab inside the collapsible left sidebar drawer (`T`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SidebarTab {
    #[default]
    Thumbnails,
    Outline,
    Bookmarks,
}

/// Active tab inside the right appearance drawer (`B`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AppearanceTab {
    Backgrounds,
    #[default]
    PaperInks,
    Clarity,
    Interface,
}

/// Selected mode inside the unified top-bar Focus chooser popover.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FocusModeChoice {
    #[default]
    Pomodoro,
    Flight,
}

/// Active tab inside the PDF Toolbox modal (`Ctrl/Cmd+K`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToolkitTab {
    #[default]
    ExtractSplit,
    Merge,
    Rotate,
    ExportImages,
    Inspect,
}

/// Pointer interaction mode on the PDF page canvas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PointerTool {
    #[default]
    SelectText,
    HandPan,
}

/// Active background filter inside the Appearance drawer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BgGroupFilter {
    #[default]
    All,
    Solid,
    Gradient,
    Texture,
    Atmosphere,
}

pub const SEARCH_LIMIT: usize = 200;

/// Per-tab full-text search state.
#[derive(Debug, Clone, Default)]
pub struct SearchState {
    pub open: bool,
    pub focus_requested: bool,
    pub query: String,
    pub last_executed_query: String,
    pub case_sensitive: bool,
    pub regex: bool,
    pub request_id: u64,
    pub searching: bool,
    pub searched: u32,
    pub total_pages: u32,
    pub complete: bool,
    pub error: Option<String>,
    pub flat_hits: Vec<yejian_core::search::ReaderHit>,
    pub active_hit_idx: usize,
    pub show_snippets: bool,
}

impl SearchState {
    pub fn clear_results(&mut self) {
        self.request_id = 0;
        self.searching = false;
        self.searched = 0;
        self.complete = false;
        self.error = None;
        self.flat_hits.clear();
        self.active_hit_idx = 0;
    }

    pub fn active_hit(&self) -> Option<&yejian_core::search::ReaderHit> {
        self.flat_hits.get(self.active_hit_idx)
    }
}

/// Active on-page text selection (for copy / multi-color highlight / note).
#[derive(Debug, Clone)]
pub struct TextSelection {
    pub page: u32,
    pub start_char: usize,
    pub end_char: usize,
    pub quote: String,
    pub rects: Vec<NormRect>,
    pub dragging: bool,
}

/// Per-tab reading appearance & clarity configuration (also used as app-level defaults for new tabs).
#[derive(Debug, Clone)]
pub struct AppearanceState {
    pub background_id: Option<String>,
    pub custom_bg_path: Option<PathBuf>,
    pub custom_bg_image: Option<Arc<RgbaImage>>,
    pub custom_bg_polarity: Polarity,
    pub custom_bg_rev: u64,
    pub dim_percent: f32,
    pub blur_px: f32,
    pub paper_ink: ResolvedPaperInk,
    pub custom_paper_hex: String,
    pub custom_ink_hex: String,
    pub preserve_images: bool,
    pub smart_diagram_adaptive: bool,
    pub contrast: f32,
    pub gamma: f32,
    pub sharpen: f32,
}

impl Default for AppearanceState {
    fn default() -> Self {
        let paper_ink = resolve_paper_ink(Some("original"), None, None)
            .expect("original paper ink preset must resolve");
        Self {
            background_id: Some(BACKGROUNDS[0].id.to_string()),
            custom_bg_path: None,
            custom_bg_image: None,
            custom_bg_polarity: Polarity::Light,
            custom_bg_rev: 0,
            dim_percent: 0.0,
            blur_px: 0.0,
            paper_ink,
            custom_paper_hex: "#FAF3E0".to_string(),
            custom_ink_hex: "#2B2118".to_string(),
            preserve_images: true,
            smart_diagram_adaptive: false,
            contrast: 1.0,
            gamma: 1.0,
            sharpen: 0.0,
        }
    }
}

/// Supported interface chrome zoom options (`1.0..=2.0`), matching Web and MCP.
pub const UI_SCALE_OPTIONS: [(f32, &str); 4] = [
    (1.0, "100%"),
    (1.25, "125%"),
    (1.5, "150%"),
    (2.0, "200%"),
];

pub fn clamp_ui_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(1.0, 2.0)
    } else {
        1.0
    }
}

/// App-global interface preferences shared across all tabs.
#[derive(Debug, Clone, PartialEq)]
pub struct InterfacePreferences {
    pub ui_tone: UiTone,
    /// Interface language.
    pub language: crate::i18n::Lang,
    /// Interface chrome zoom factor (`1.0..=2.0`), independent of PDF page zoom.
    pub ui_scale: f32,
    /// Show the script English subtitle under 页间 in the brand capsule.
    pub script_subtitle: bool,
    /// Brand capsule folded down to the seal (click the seal to unfold).
    pub brand_collapsed: bool,
    /// Allow bare single-key shortcuts (`P`, `B`, `T`, `D`, `F`, `R`, `G`, `+`, `-`, `0`).
    /// When false, `Alt+Shift+<key>` chords remain active (WCAG 2.2 SC 2.1.4).
    pub single_key_shortcuts: bool,
}

impl Default for InterfacePreferences {
    fn default() -> Self {
        Self {
            ui_tone: UiTone::Auto,
            language: crate::i18n::Lang::Zh,
            ui_scale: 1.0,
            script_subtitle: true,
            brand_collapsed: false,
            single_key_shortcuts: true,
        }
    }
}

impl AppearanceState {
    pub fn theme_render_options(&self) -> ThemeRenderOptions {
        ThemeRenderOptions {
            paper_ink: self.paper_ink.clone(),
            preserve_images: self.preserve_images,
            smart_diagram_adaptive: self.smart_diagram_adaptive,
            contrast: self.contrast,
            gamma: self.gamma,
            sharpen: self.sharpen,
        }
        .clamped()
    }

    pub fn active_preset(&self) -> Option<&'static yejian_core::BackgroundPreset> {
        let id = self.background_id.as_deref()?;
        BACKGROUNDS.iter().find(|b| b.id == id)
    }

    pub fn effective_bg_polarity(&self) -> Polarity {
        if self.custom_bg_image.is_some() {
            return self.custom_bg_polarity;
        }
        self.active_preset()
            .map(|p| p.polarity)
            .unwrap_or(Polarity::Light)
    }

    pub fn background_display_name(&self) -> String {
        if self.custom_bg_image.is_some() {
            crate::i18n::tr("自定义图片", "Custom image").to_string()
        } else if let Some(preset) = self.active_preset() {
            crate::i18n::tr(preset.name_zh, preset.name_en).to_string()
        } else {
            crate::i18n::tr("无背景", "No backdrop").to_string()
        }
    }

    /// Reset the reading look to default values.
    pub fn reset_to_defaults(&mut self) {
        *self = Self::default();
    }
}

/// Comparable key representation of [`ZoomMode`] using `f32::to_bits()` for custom zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomModeKey {
    FitWidth,
    FitPage,
    Custom(u32),
}

impl From<ZoomMode> for ZoomModeKey {
    fn from(mode: ZoomMode) -> Self {
        match mode {
            ZoomMode::FitWidth => Self::FitWidth,
            ZoomMode::FitPage => Self::FitPage,
            ZoomMode::Custom(pct) => Self::Custom(pct.to_bits()),
        }
    }
}

/// Cache invalidation key for continuous scroll page geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContinuousLayoutKey {
    pub page_count: u32,
    pub rotation: PageRotation,
    pub zoom_mode: ZoomModeKey,
    pub viewport_w_bits: u32,
    pub viewport_h_bits: u32,
    pub ppp_bits: u32,
}

/// Cached layout entry for one page in continuous scroll mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContinuousPageLayout {
    pub page: u32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub effective_zoom_pct: f32,
}

/// Cached continuous scroll layout for all pages in a document tab.
#[derive(Debug, Clone)]
pub struct ContinuousLayoutCache {
    pub key: ContinuousLayoutKey,
    pub pages: Vec<ContinuousPageLayout>,
    pub max_w: f32,
    pub total_content_h: f32,
}

/// Text and hyperlinks come from the same job and must be evicted together.
/// None is a cached extraction failure, avoiding a new request on every frame.
pub struct PageDetails {
    pub text: Option<PageTextData>,
    pub links: Vec<PageLink>,
}

impl PageDetails {
    fn byte_size(&self) -> usize {
        let text = self.text.as_ref().map_or(0, |data| {
            data.text.capacity()
                + data.chars.capacity() * size_of::<yejian_core::CharBox>()
                + data.words.capacity() * size_of::<yejian_core::TextRect>()
                + data.words.iter().map(|w| w.text.capacity()).sum::<usize>()
        });
        text + self.links.capacity() * size_of::<PageLink>()
            + self.links.iter().map(|link| match &link.target {
                yejian_core::LinkTarget::Uri(url) => url.capacity(),
                _ => 0,
            }).sum::<usize>()
    }
}

/// One open PDF document tab.
/// A zoom step that should keep `point` (relative to the viewport) in place.
#[derive(Debug, Clone, Copy)]
pub struct ZoomAnchor {
    pub point: egui::Vec2,
    pub ratio: f32,
}

pub struct DocumentTab {
    pub id: u64,
    pub doc: YejianDocument,
    pub file_path: Option<PathBuf>,
    pub page_sizes_pt: Vec<PageSizePt>,
    pub outline: Vec<OutlineNode>,
    pub annotations: DocumentAnnotations,
    /// Per-tab reading look (backdrop, paper ink, and clarity settings).
    pub appearance: AppearanceState,
    /// Handwriting tool state for this tab.
    pub ink: crate::ink::InkState,
    /// Per-page index of `annotations.ink` with cached colors and normalized bounds.
    pub ink_index: crate::ink::InkPageIndex,
    /// Bounded page-scoped handwriting undo/redo command stack.
    pub ink_history: InkHistory,

    pub current_page: u32,
    pub scroll_ratio: f64,
    /// Scroll offset of the page scroll area in the last frame.
    pub last_scroll_offset: egui::Vec2,
    /// Pending zoom anchor, applied to the scroll offset in the next frame.
    pub zoom_anchor: Option<ZoomAnchor>,
    pub zoom_mode: ZoomMode,
    pub effective_zoom_pct: f32,
    pub rotation: PageRotation,
    pub layout: LayoutMode,
    pub cover_page: bool,
    pub pointer_tool: PointerTool,

    /// Programmatic scroll to a page and relative vertical position on the next frame.
    pub pending_scroll_to_page: Option<(u32, f32)>,
    pub pending_search_rect: Option<NormRect>,
    /// True when the active zoom currently exceeds the tiling threshold (>3072px).
    pub tiled_mode_active: bool,
    /// Last rendered physical page pixel size for HUD clarity readout.
    pub last_page_phys_px: [u32; 2],

    /// Cached extracted page text & hyperlinks (loaded asynchronously on demand).
    pub page_details: crate::cache::LruCache<u32, PageDetails>,
    /// Cached continuous layout geometry, invalidated on rotation/zoom/viewport/DPI changes.
    pub continuous_layout_cache: Option<Arc<ContinuousLayoutCache>>,

    pub search: SearchState,
    pub selection: Option<TextSelection>,

    /// Session reading telemetry for this tab (recorded to ReadingStatsStore).
    pub session_started_at: String,
    pub session_start_instant: Instant,
    pub session_start_page: u32,
    pub session_visited_pages: BTreeSet<u32>,

    /// Inline editing states for the Bookmarks & Notes sidebar.
    pub new_note_draft: String,
    pub editing_note_id: Option<String>,
    pub editing_note_draft: String,
    pub editing_highlight_id: Option<String>,
    pub editing_highlight_note_draft: String,
    pub selected_highlight_color: HighlightColor,
}

/// Collect page dimensions and outline metadata from an opened PDF document.
/// Intended to run on a background worker thread for interactive document opens.
pub fn collect_document_metadata(doc: &YejianDocument) -> (Vec<PageSizePt>, Vec<OutlineNode>) {
    let total = doc.page_count().max(1);
    let mut page_sizes_pt = Vec::with_capacity(total as usize);
    for p in 1..=total {
        let sz = doc.page_size_pt(p).unwrap_or(PageSizePt {
            width: 595.0,
            height: 842.0,
        });
        page_sizes_pt.push(sz);
    }
    let outline = doc.outline().unwrap_or_default();
    (page_sizes_pt, outline)
}

impl DocumentTab {
    pub fn new(
        id: u64,
        doc: YejianDocument,
        file_path: Option<PathBuf>,
        page_sizes_pt: Vec<PageSizePt>,
        outline: Vec<OutlineNode>,
        annotations: DocumentAnnotations,
        appearance: AppearanceState,
    ) -> Self {
        let mut visited = BTreeSet::new();
        visited.insert(1);

        Self {
            id,
            doc,
            file_path,
            page_sizes_pt,
            outline,
            annotations,
            appearance,
            ink: crate::ink::InkState::default(),
            ink_index: crate::ink::InkPageIndex::default(),
            ink_history: InkHistory::default(),
            current_page: 1,
            scroll_ratio: 0.0,
            last_scroll_offset: egui::Vec2::ZERO,
            zoom_anchor: None,
            zoom_mode: ZoomMode::Custom(100.0),
            effective_zoom_pct: 100.0,
            rotation: PageRotation::Deg0,
            layout: LayoutMode::Continuous,
            cover_page: true,
            pointer_tool: PointerTool::SelectText,
            pending_scroll_to_page: Some((1, 0.0)),
            pending_search_rect: None,
            tiled_mode_active: false,
            last_page_phys_px: [0, 0],
            page_details: crate::cache::LruCache::with_budget(32, 16 << 20, PageDetails::byte_size),
            continuous_layout_cache: None,
            search: SearchState { show_snippets: true, ..Default::default() },
            selection: None,
            session_started_at: now_iso8601(),
            session_start_instant: Instant::now(),
            session_start_page: 1,
            session_visited_pages: visited,
            new_note_draft: String::new(),
            editing_note_id: None,
            editing_note_draft: String::new(),
            editing_highlight_id: None,
            editing_highlight_note_draft: String::new(),
            selected_highlight_color: HighlightColor::Yellow,
        }
    }

    pub fn page_count(&self) -> u32 {
        self.doc.page_count().max(1)
    }

    pub fn page_size_pt(&self, page: u32) -> PageSizePt {
        let idx = page.saturating_sub(1) as usize;
        self.page_sizes_pt.get(idx).copied().unwrap_or(PageSizePt {
            width: 595.0,
            height: 842.0,
        })
    }

    pub fn jump_to_page(&mut self, page: u32) {
        let clamped = page.clamp(1, self.page_count());
        self.current_page = clamped;
        self.scroll_ratio = 0.0;
        self.session_visited_pages.insert(clamped);
        self.pending_scroll_to_page = Some((clamped, 0.0));
        self.pending_search_rect = None;
    }

    pub fn jump_to_hit(&mut self, idx: usize) {
        let Some(hit) = self.search.flat_hits.get(idx) else { return };
        let page = hit.page;
        let first_line = hit.highlights.first().map(|h| h.rect_norm);
        self.search.active_hit_idx = idx;
        self.jump_to_page(page);
        self.pending_search_rect = first_line;
    }

    pub fn append_search_hits(&mut self, hits: Vec<yejian_core::search::ReaderHit>) {
        let first = self.search.flat_hits.is_empty() && !hits.is_empty();
        self.search.flat_hits.extend(hits);
        if first {
            self.jump_to_hit(0);
        }
    }

    pub fn step_page(&mut self, delta: i32) {
        let step = if self.layout == LayoutMode::DualSpread {
            if delta > 0 { 2 } else { -2 }
        } else {
            delta
        };
        let target = (self.current_page as i32 + step).clamp(1, self.page_count() as i32) as u32;
        self.jump_to_page(target);
    }

    pub fn is_page_bookmarked(&self, page: u32) -> bool {
        self.annotations.bookmarks.iter().any(|b| b.page == page)
    }

    pub fn title(&self) -> String {
        self.doc.file_name().to_string()
    }
}

/// Focus Timer / Pomodoro + Session reading stats HUD state.
#[derive(Debug, Clone)]
pub struct FocusTimerState {
    pub visible: bool,
    pub pomodoro_mode: bool,
    pub pomodoro_target_secs: u64,
    pub running: bool,
    pub accumulated_secs: f64,
    pub last_tick: Option<Instant>,
    pub completed_cycles: u32,
    /// Saved window placement: [x, y, width, height] in points (height is informational).
    pub saved_rect: Option<[f32; 4]>,
}

impl Default for FocusTimerState {
    fn default() -> Self {
        Self {
            visible: false,
            pomodoro_mode: true,
            pomodoro_target_secs: 25 * 60,
            running: true,
            accumulated_secs: 0.0,
            last_tick: Some(Instant::now()),
            completed_cycles: 0,
            saved_rect: None,
        }
    }
}

impl FocusTimerState {
    pub fn is_active(&self) -> bool {
        self.visible && self.running
    }

    pub fn start(&mut self) {
        self.visible = true;
        self.running = true;
        self.last_tick = Some(Instant::now());
    }

    pub fn pause(&mut self) -> bool {
        let was_active = self.is_active();
        self.running = false;
        self.last_tick = None;
        was_active
    }

    pub fn tick(&mut self) {
        if !self.running {
            self.last_tick = None;
            return;
        }
        let now = Instant::now();
        if let Some(prev) = self.last_tick {
            self.accumulated_secs += now.duration_since(prev).as_secs_f64();
        }
        self.last_tick = Some(now);
        if self.pomodoro_mode && self.accumulated_secs >= self.pomodoro_target_secs as f64 {
            self.accumulated_secs = 0.0;
            self.completed_cycles = self.completed_cycles.saturating_add(1);
            self.running = false;
            self.last_tick = None;
        }
    }

    pub fn display_secs(&self) -> u64 {
        if self.pomodoro_mode {
            self.pomodoro_target_secs
                .saturating_sub(self.accumulated_secs.floor() as u64)
        } else {
            self.accumulated_secs.floor() as u64
        }
    }
}

/// Password prompt modal state for encrypted PDFs.
#[derive(Debug, Clone)]
pub struct PasswordModalState {
    pub path: PathBuf,
    pub password_input: String,
    pub error_message: Option<String>,
    pub focus_requested: bool,
}

/// Active progress snapshot for a running PDF Toolbox job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolkitProgressState {
    pub completed: usize,
    pub total: usize,
    pub stage: crate::worker::ToolkitProgressStage,
}

/// PDF Toolbox modal state (`Ctrl/Cmd+K`).
#[derive(Debug, Clone)]
pub struct ToolkitModalState {
    pub open: bool,
    pub tab: ToolkitTab,
    pub extract_range: String,
    pub split_mode_idx: usize, // 0 = SinglePages, 1 = EveryN, 2 = Ranges
    pub split_every_n: u32,
    pub split_ranges_text: String,
    pub merge_files: Vec<PathBuf>,
    pub merge_add_bookmarks: bool,
    pub rotate_range: String,
    pub rotate_degrees: i32,
    pub export_range: String,
    pub export_dpi: u32,
    pub export_format: ImageOutputFormat,
    pub export_include_scene: bool,
    pub last_request_id: u64,
    pub progress: Option<ToolkitProgressState>,
    pub cancelling: bool,
    pub last_outcome: Option<ToolkitOutcome>,
    pub inspected_info: Option<DetailedPdfInfo>,
}

impl Default for ToolkitModalState {
    fn default() -> Self {
        Self {
            open: false,
            tab: ToolkitTab::ExtractSplit,
            extract_range: "1-2".to_string(),
            split_mode_idx: 1,
            split_every_n: 2,
            split_ranges_text: "1-2; 3-4".to_string(),
            merge_files: Vec::new(),
            merge_add_bookmarks: true,
            rotate_range: String::new(),
            rotate_degrees: 90,
            export_range: "1".to_string(),
            export_dpi: 216,
            export_format: ImageOutputFormat::Png,
            export_include_scene: true,
            last_request_id: 0,
            progress: None,
            cancelling: false,
            last_outcome: None,
            inspected_info: None,
        }
    }
}

/// Visual and lifecycle kind for a toast notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Error,
    Loading,
}

/// Non-blocking toast notification.
#[derive(Debug, Clone)]
pub struct ToastNotice {
    pub message: String,
    pub kind: ToastKind,
    pub created_at: Instant,
}

/// A deleted sidebar annotation held in the undo queue so the user can restore it in one click.
#[derive(Debug, Clone)]
pub enum DeletedAnnotation {
    Bookmark(BookmarkEntry),
    Highlight(HighlightEntry),
    PageNote(PageNoteEntry),
}

impl DeletedAnnotation {
    pub fn removed_label(&self) -> &'static str {
        match self {
            Self::Bookmark(_) => crate::i18n::tr("书签已删除", "Bookmark removed"),
            Self::Highlight(_) => crate::i18n::tr("高亮已删除", "Highlight removed"),
            Self::PageNote(_) => crate::i18n::tr("笔记已删除", "Page note removed"),
        }
    }

    pub fn restored_label(&self) -> &'static str {
        match self {
            Self::Bookmark(_) => crate::i18n::tr("已恢复书签", "Bookmark restored"),
            Self::Highlight(_) => crate::i18n::tr("已恢复高亮", "Highlight restored"),
            Self::PageNote(_) => crate::i18n::tr("已恢复笔记", "Page note restored"),
        }
    }
}

/// One undoable sidebar deletion waiting in the floating undo toast queue.
#[derive(Debug, Clone)]
pub struct PendingAnnotationUndo {
    pub doc_key: String,
    pub item: DeletedAnnotation,
    pub deleted_at: Instant,
}

/// An `AnnotationStore` persistence operation queued for debounced background saving or Retry.
pub type PendingAnnotationOp = AnnotationMutation;

/// Persistent top-right error notice shown whenever `AnnotationStore` fails to write or delete.
#[derive(Debug, Clone, Default)]
pub struct StorageErrorNotice {
    pub last_error: String,
    pub pending_ops: Vec<PendingAnnotationOp>,
}

/// Cached background swatch texture map (`preset_id -> TextureHandle`).
pub type SwatchTextureMap = HashMap<&'static str, TextureHandle>;

/// Cached expanded TOC outline paths (`(doc_id, node_path)`).
pub type OutlineExpandedSet = HashSet<(u64, String)>;

/// Debounce window before flushing dirty appearance preferences or tab memory to disk.
pub const PERSIST_DEBOUNCE: Duration = Duration::from_millis(300);

/// Coalesces rapid appearance slider and reading-state changes into a single background
/// persistence job after [`PERSIST_DEBOUNCE`] of inactivity, while supporting immediate
/// synchronous flushes on tab close or application exit.
#[derive(Debug, Default, Clone)]
pub struct PersistenceDebouncer {
    dirty_global_prefs: bool,
    dirty_active_tab: bool,
    deadline: Option<Instant>,
}

impl PersistenceDebouncer {
    pub fn mark_global_dirty(&mut self, now: Instant) {
        self.dirty_global_prefs = true;
        self.deadline = Some(now + PERSIST_DEBOUNCE);
    }

    pub fn mark_tab_dirty(&mut self, now: Instant) {
        self.dirty_active_tab = true;
        self.deadline = Some(now + PERSIST_DEBOUNCE);
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty_global_prefs || self.dirty_active_tab
    }

    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        if !self.is_dirty() {
            return None;
        }
        self.deadline.map(|d| d.saturating_duration_since(now))
    }

    /// If the debounce window has elapsed, returns `Some((save_global_prefs, save_active_tab))`
    /// and clears the dirty flags.
    pub fn take_if_due(&mut self, now: Instant) -> Option<(bool, bool)> {
        if !self.is_dirty() {
            return None;
        }
        if self.deadline.is_some_and(|d| now >= d) {
            return self.take_all();
        }
        None
    }

    /// Immediately takes any pending dirty flags (for synchronous flush on tab close or exit).
    pub fn take_all(&mut self) -> Option<(bool, bool)> {
        if !self.is_dirty() {
            return None;
        }
        let res = (self.dirty_global_prefs, self.dirty_active_tab);
        self.dirty_global_prefs = false;
        self.dirty_active_tab = false;
        self.deadline = None;
        Some(res)
    }
}

/// Coalesces rapid annotation mutations (handwriting strokes, eraser drags, bookmarks,
/// highlights, and notes) into a single FIFO batch flushed to the background worker after
/// [`PERSIST_DEBOUNCE`] of inactivity, while supporting immediate synchronous drains on
/// tab close, document reload, or application exit.
#[derive(Debug, Default, Clone)]
pub struct AnnotationPersistenceDebouncer {
    pending_ops: Vec<PendingAnnotationOp>,
    deadline: Option<Instant>,
}

impl AnnotationPersistenceDebouncer {
    pub fn enqueue(&mut self, op: PendingAnnotationOp, now: Instant) {
        self.pending_ops.push(op);
        self.deadline = Some(now + PERSIST_DEBOUNCE);
    }

    pub fn is_empty(&self) -> bool {
        self.pending_ops.is_empty()
    }

    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        if self.pending_ops.is_empty() {
            return None;
        }
        self.deadline.map(|d| d.saturating_duration_since(now))
    }

    /// If the debounce window has elapsed, returns `Some(ops)` in FIFO order and clears the queue.
    pub fn take_if_due(&mut self, now: Instant) -> Option<Vec<PendingAnnotationOp>> {
        if self.pending_ops.is_empty() {
            return None;
        }
        if self.deadline.is_some_and(|d| now >= d) {
            return Some(self.take_all());
        }
        None
    }

    /// Immediately takes all queued operations in FIFO order (for synchronous flush or retry).
    pub fn take_all(&mut self) -> Vec<PendingAnnotationOp> {
        self.deadline = None;
        std::mem::take(&mut self.pending_ops)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persistence_debouncer_coalesces_rapid_slider_updates() {
        let mut debouncer = PersistenceDebouncer::default();
        let t0 = Instant::now();

        assert!(!debouncer.is_dirty());
        assert_eq!(debouncer.take_if_due(t0), None);

        // Simulate 120 Hz slider drag for 2 seconds (240 frames ~8.33ms apart)
        let mut flushes = 0usize;
        for frame in 0..240u64 {
            let now = t0 + Duration::from_micros(frame * 8_333);
            debouncer.mark_global_dirty(now);
            if frame % 2 == 0 {
                debouncer.mark_tab_dirty(now);
            }
            if debouncer.take_if_due(now).is_some() {
                flushes += 1;
            }
        }
        assert_eq!(flushes, 0, "must never flush during active drag");
        assert!(debouncer.is_dirty());

        let last_drag = t0 + Duration::from_micros(239 * 8_333);
        assert_eq!(
            debouncer.take_if_due(last_drag + Duration::from_millis(299)),
            None
        );
        assert_eq!(
            debouncer.take_if_due(last_drag + PERSIST_DEBOUNCE),
            Some((true, true))
        );
        assert!(!debouncer.is_dirty());
        assert_eq!(
            debouncer.take_if_due(last_drag + Duration::from_secs(1)),
            None
        );
    }

    #[test]
    fn persistence_debouncer_take_all_flushes_immediately_before_deadline() {
        let mut debouncer = PersistenceDebouncer::default();
        let t0 = Instant::now();
        debouncer.mark_global_dirty(t0);
        assert_eq!(debouncer.take_if_due(t0 + Duration::from_millis(50)), None);
        assert_eq!(debouncer.take_all(), Some((true, false)));
        assert!(!debouncer.is_dirty());
        assert_eq!(debouncer.take_all(), None);
    }

    #[test]
    fn annotation_debouncer_coalesces_burst_and_preserves_fifo_order() {
        use yejian_core::{InkStroke, InkTool};

        let mut debouncer = AnnotationPersistenceDebouncer::default();
        let t0 = Instant::now();
        assert!(debouncer.is_empty());
        assert_eq!(debouncer.take_if_due(t0), None);

        let mut expected_ids = Vec::new();
        for i in 0..20u64 {
            let now = t0 + Duration::from_millis(i * 16);
            let stroke = InkStroke::new(1, InkTool::Pen, "#1F2328", 0.0026, vec![[0.1, 0.2, 0.5]]);
            expected_ids.push(stroke.id.clone());
            debouncer.enqueue(
                PendingAnnotationOp::AddInk {
                    doc_key: "doc.pdf::100".to_string(),
                    stroke,
                },
                now,
            );
            assert!(debouncer.take_if_due(now).is_none());
        }

        let last = t0 + Duration::from_millis(19 * 16);
        assert!(debouncer.take_if_due(last + Duration::from_millis(299)).is_none());
        let batch = debouncer
            .take_if_due(last + PERSIST_DEBOUNCE)
            .expect("batch should flush after debounce");
        assert_eq!(batch.len(), 20);
        let actual_ids: Vec<String> = batch
            .into_iter()
            .map(|op| match op {
                PendingAnnotationOp::AddInk { stroke, .. } => stroke.id,
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(actual_ids, expected_ids);
        assert!(debouncer.is_empty());
    }
}
