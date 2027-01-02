//! Main multi-tab native desktop application (`YejianDesktopApp`) implementing `eframe::App`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, Margin, TextureHandle, TextureOptions,
};
use image::RgbaImage;
use yejian_core::{
    AnnotationStore, BACKGROUNDS, BookReadingStats, BookmarkEntry, DocumentMemory,
    DocumentMemoryPatch, FlightLogStore, GlobalPreferencesPatch, HighlightColor, HighlightEntry,
    NewReadingSession, NormRect, PageNoteEntry, PdfEngine, ReadingMemoryStore, ReadingStatsStore,
    SearchOptions, YejianError, clear_strokes_on_page, current_unix_secs_f64,
    export_annotations_to_markdown, find_airport, now_iso8601, remove_strokes_by_ids,
    resolve_background, resolve_paper_ink, sanitize_pdf_link_uri, suggest_ui_polarity_for_image,
};

use crate::cache::{
    BASE_BACKDROP_MAX_PX, BackgroundCacheKey, CachedTexture, LruCache, PageCacheKey,
    PageRenderState, ThumbCacheKey, TileCacheKey, compute_physical_page_size, theme_signature,
};
use crate::cli::{
    CliArgs, InitialPanel, LayoutMode, resolve_cli_background, resolve_cli_paper_ink,
};
use crate::panels::{
    appearance::{AppearanceAction, show_appearance_drawer},
    flight::{
        FlightDocContext, FlightModalTab, FlightUiAction, FocusFlightController,
        show_flight_mini_hud, show_focus_flight_modal,
    },
    hud::{
        ChromeAction, TopBarAnchors, paint_bottom_progress_bar, show_bottom_floating_pill,
        show_focus_popover, show_focus_timer_hud, show_more_tools_popover, show_top_bar,
    },
    modals::{
        PasswordModalAction, StorageBannerAction, UndoToastAction, show_password_modal,
        show_storage_error_banner, show_toast_overlay, show_undo_toast,
    },
    print::{PrintDocContext, PrintModalAction, PrintModalState, show_print_modal},
    search::{SearchAction, show_floating_search_bar},
    sidebar::{SidebarAction, show_sidebar_drawer},
    toolkit::{ToolkitUiAction, show_toolkit_modal},
    welcome::{WelcomeAction, show_welcome_shelf},
};
use crate::shared_ui::upload_rgba_texture;
use crate::state::{
    AnnotationPersistenceDebouncer, AppearanceState, AppearanceTab, BgGroupFilter,
    DeletedAnnotation, DocumentTab, FocusModeChoice, FocusTimerState, InterfacePreferences,
    OutlineExpandedSet, PasswordModalState, PendingAnnotationOp, PendingAnnotationUndo,
    PersistenceDebouncer, PointerTool, SidebarTab, StorageErrorNotice, SwatchTextureMap,
    ToastKind, ToastNotice, ToolkitModalState, ToolkitProgressState, ZoomMode,
    collect_document_metadata,
};
use crate::style::{
    YejianPalette, apply_palette_to_context, configure_fonts_and_base_style, hex_to_color32,
    resolve_ui_is_dark,
};
use crate::viewport::{
    ViewportAction, ViewportResources, compute_logical_page_width, show_pdf_viewport,
};
use crate::worker::{
    BackgroundRenderSpec, OpenDocumentError, OpenedDocumentBundle, RenderWorkerPool,
    ToolkitOutcome, WorkerEvent, normalize_document_path,
};
use crate::{glass, glass_ui};

/// Embedded Yejian PDF built-in sample document (always works offline).
/// File picker for everything the reader opens.
pub fn document_dialog() -> rfd::FileDialog {
    let every: Vec<&str> = yejian_core::OPEN_GROUPS
        .iter()
        .flat_map(|(.., extensions)| extensions.iter().copied())
        .collect();
    yejian_core::OPEN_GROUPS.iter().fold(
        rfd::FileDialog::new().add_filter(
            crate::i18n::tr("所有可读的文件", "All readable files"),
            &every,
        ),
        |dialog, (zh, en, extensions)| dialog.add_filter(crate::i18n::tr(zh, en), extensions),
    )
}

pub const SAMPLE_PDF_BYTES: &[u8] = include_bytes!("../../../mcp/assets/sample-yejian.pdf");

/// Automated Retina QA screenshot state machine.
struct QaScreenshotState {
    output_path: PathBuf,
    started_at: Instant,
    settled_frames: u32,
    requested: bool,
    saved: Arc<AtomicBool>,
    backend_name: &'static str,
}

/// Top-level native Rust Desktop PDF Reader application.
pub struct YejianDesktopApp {
    #[cfg(target_os = "macos")]
    finder: Option<crate::finder::Finder>,
    engine: PdfEngine,
    memory_store: ReadingMemoryStore,
    annotation_store: AnnotationStore,
    stats_store: ReadingStatsStore,
    flight_store: FlightLogStore,
    garden: crate::pet::Garden,

    tabs: Vec<DocumentTab>,
    active_tab: usize,
    next_doc_id: u64,
    next_search_req_id: u64,
    next_toolkit_req_id: u64,
    next_print_req_id: u64,
    next_custom_bg_rev: u64,

    default_appearance: AppearanceState,
    interface: InterfacePreferences,
    appearance_open: bool,
    appearance_tab: AppearanceTab,
    bg_filter: BgGroupFilter,

    sidebar_open: bool,
    sidebar_tab: SidebarTab,
    outline_expanded: OutlineExpandedSet,

    focus_ruler_enabled: bool,
    focus_ruler_y: f32,
    focus_timer: FocusTimerState,
    focus_flight: FocusFlightController,
    focus_popover_open: bool,
    focus_popover_mode: FocusModeChoice,
    more_tools_popover_open: bool,
    top_bar_anchors: TopBarAnchors,
    sound: crate::sound::Soundscape,
    fullscreen: bool,

    page_jump_editing: bool,
    page_jump_buf: String,
    page_jump_focus_requested: bool,

    password_modal: Option<PasswordModalState>,
    toolkit_modal: ToolkitModalState,
    print_modal: PrintModalState,
    print_cancel: Option<Arc<AtomicBool>>,
    active_print_req_id: u64,
    active_print_preview_req_id: u64,
    toast: Option<ToastNotice>,
    opening_started_at: Option<Instant>,
    pending_annotation_undos: Vec<PendingAnnotationUndo>,
    storage_error: Option<StorageErrorNotice>,

    // Cached welcome shelf data
    recent_books: Vec<BookReadingStats>,
    recent_memories: Vec<DocumentMemory>,

    // GPU texture caches & background worker pool
    page_cache: LruCache<PageCacheKey, PageRenderState>,
    tile_cache: LruCache<TileCacheKey, PageRenderState>,
    thumb_cache: LruCache<ThumbCacheKey, CachedTexture>,
    bg_cache_key: Option<BackgroundCacheKey>,
    bg_texture: Option<TextureHandle>,
    /// Blurred, saturated copy of the backdrop that glass surfaces sample.
    bg_frost_texture: Option<TextureHandle>,
    bg_swatches: SwatchTextureMap,
    swatches_queued: bool,

    worker: RenderWorkerPool,
    persistence: PersistenceDebouncer,
    annotation_persistence: AnnotationPersistenceDebouncer,
    max_texture_dim: u32,
    last_palette_dark: Option<bool>,
    frame_count: u64,
    qa_mode: bool,
    qa_state: Option<QaScreenshotState>,
}

impl YejianDesktopApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        cli: CliArgs,
        #[cfg(target_os = "macos")] finder: crate::finder::Finder,
    ) -> Self {
        configure_fonts_and_base_style(&cc.egui_ctx);

        let max_texture_dim = cc
            .wgpu_render_state
            .as_ref()
            .map(|rs| rs.device.limits().max_texture_dimension_2d)
            .unwrap_or(8192);

        let engine = PdfEngine::auto();
        let backend_name = engine.backend_name();
        tracing::info!(
            "Yejian Desktop initialized: backend={backend_name}, max_texture_dimension_2d={max_texture_dim}, ppp={:.2}",
            cc.egui_ctx.pixels_per_point()
        );

        let memory_store = ReadingMemoryStore::default_store();
        let annotation_store = AnnotationStore::default_store();
        let stats_store = ReadingStatsStore::default_store();
        let flight_store = FlightLogStore::default_store();
        let qa_mode = cli.qa_screenshot.is_some();
        let focus_flight = FocusFlightController::from_log(if qa_mode {
            Default::default()
        } else {
            flight_store.load_state()
        });

        // Load global saved appearance preferences (skipped if QA mode wants clean defaults first)
        let mut default_appearance = AppearanceState::default();
        let mut interface = InterfacePreferences::default();
        let mut next_custom_bg_rev = 1u64;
        let mut saved_timer_rect = None;

        if !qa_mode {
            let prefs = memory_store.get_preferences();
            if let Ok(bg_opt) = resolve_background(Some(&prefs.background)) {
                default_appearance.background_id = bg_opt.map(|b| b.id.to_string());
            }
            if let Ok(ink) = resolve_paper_ink(
                Some(&prefs.paper_ink),
                prefs.custom_paper_color.as_deref(),
                prefs.custom_ink_color.as_deref(),
            ) {
                default_appearance.paper_ink = ink;
            }
            if let Some(cp) = prefs.custom_paper_color {
                default_appearance.custom_paper_hex = cp;
            }
            if let Some(ci) = prefs.custom_ink_color {
                default_appearance.custom_ink_hex = ci;
            }
            default_appearance.dim_percent = prefs.dim_percent.clamp(0.0, 60.0);
            default_appearance.blur_px = prefs.blur_px.clamp(0.0, 16.0);
            if let Some(tone) = prefs.ui_tone {
                interface.ui_tone = tone;
            }
            interface.language = prefs
                .language
                .as_deref()
                .and_then(crate::i18n::Lang::parse)
                .unwrap_or_else(crate::i18n::Lang::from_system);
            if let Some(v) = prefs.script_subtitle {
                interface.script_subtitle = v;
            }
            if let Some(v) = prefs.brand_collapsed {
                interface.brand_collapsed = v;
            }
            if let Some(v) = prefs.single_key_shortcuts {
                interface.single_key_shortcuts = v;
            }
            if let Some(scale) = prefs.ui_scale {
                interface.ui_scale = crate::state::clamp_ui_scale(scale);
            }
            saved_timer_rect = prefs.timer_rect;
            if let Some(pi) = prefs.preserve_images {
                default_appearance.preserve_images = pi;
            }
            if let Some(sda) = prefs.smart_diagram_adaptive {
                default_appearance.smart_diagram_adaptive = sda;
            }
            if let Some(c) = prefs.contrast {
                default_appearance.contrast = c.clamp(0.7, 1.5);
            }
            if let Some(g) = prefs.gamma {
                default_appearance.gamma = g.clamp(0.7, 1.4);
            }
            if let Some(s) = prefs.sharpen {
                default_appearance.sharpen = s.clamp(0.0, 1.0);
            }
            if let Some(img_path_str) = prefs.custom_background_image_path {
                let p = PathBuf::from(img_path_str);
                if p.is_file()
                    && let Ok(img) = image::open(&p)
                {
                    let rgba = img.to_rgba8();
                    default_appearance.custom_bg_polarity = suggest_ui_polarity_for_image(&rgba);
                    default_appearance.custom_bg_image = Some(Arc::new(rgba));
                    default_appearance.custom_bg_path = Some(p);
                    default_appearance.custom_bg_rev = next_custom_bg_rev;
                    next_custom_bg_rev = next_custom_bg_rev.wrapping_add(1);
                }
            }
        }

        // Apply explicit CLI appearance overrides
        if let Some(lang) = cli.language {
            interface.language = lang;
        }
        crate::i18n::set_lang(interface.language);
        if let Some(bg_arg) = cli.background.as_deref() {
            match resolve_cli_background(bg_arg) {
                Ok(bg_opt) => {
                    default_appearance.custom_bg_image = None;
                    default_appearance.custom_bg_path = None;
                    default_appearance.background_id = bg_opt.map(|b| b.id.to_string());
                }
                Err(err) => {
                    eprintln!("[yejian-pdf] warning: {err}");
                }
            }
        }
        if cli.paper_ink.is_some()
            || cli.custom_paper_color.is_some()
            || cli.custom_ink_color.is_some()
        {
            if let Some(cp) = &cli.custom_paper_color {
                default_appearance.custom_paper_hex = cp.clone();
            }
            if let Some(ci) = &cli.custom_ink_color {
                default_appearance.custom_ink_hex = ci.clone();
            }
            let ink_in = cli.paper_ink.as_deref().unwrap_or("custom");
            match resolve_cli_paper_ink(
                ink_in,
                cli.custom_paper_color.as_deref(),
                cli.custom_ink_color.as_deref(),
            ) {
                Ok(resolved) => default_appearance.paper_ink = resolved,
                Err(err) => eprintln!("[yejian-pdf] warning: {err}"),
            }
        }
        if let Some(pi) = cli.preserve_images {
            default_appearance.preserve_images = pi;
        }
        if let Some(ad) = cli.adaptive_diagram {
            default_appearance.smart_diagram_adaptive = ad;
        }
        if let Some(c) = cli.contrast {
            default_appearance.contrast = c.clamp(0.7, 1.5);
        }
        if let Some(g) = cli.gamma {
            default_appearance.gamma = g.clamp(0.7, 1.4);
        }
        if let Some(s) = cli.sharpen {
            default_appearance.sharpen = s.clamp(0.0, 1.0);
        }

        let recent_books = stats_store.recent_books(8);
        let recent_memories = memory_store.list_documents();
        let worker = RenderWorkerPool::new(cc.egui_ctx.clone());

        let qa_state = cli
            .qa_screenshot
            .clone()
            .map(|output_path| QaScreenshotState {
                output_path,
                started_at: Instant::now(),
                settled_frames: 0,
                requested: false,
                saved: Arc::new(AtomicBool::new(false)),
                backend_name,
            });

        cc.egui_ctx.set_zoom_factor(interface.ui_scale);

        let mut app = Self {
            #[cfg(target_os = "macos")]
            finder: Some(finder.attach(&cc.egui_ctx)),
            engine,
            memory_store,
            annotation_store,
            stats_store,
            flight_store,
            garden: crate::pet::Garden::new(
                if qa_mode && std::env::var_os("YEJIAN_DATA_DIR").is_none() {
                    Default::default()
                } else {
                    yejian_core::pet::Home::load(&yejian_core::default_data_dir())
                },
            ),
            tabs: Vec::new(),
            active_tab: 0,
            next_doc_id: 1,
            next_search_req_id: 1,
            next_toolkit_req_id: 1,
            next_print_req_id: 1,
            next_custom_bg_rev,
            default_appearance,
            interface,
            appearance_open: false,
            appearance_tab: AppearanceTab::PaperInks,
            bg_filter: BgGroupFilter::All,
            sidebar_open: false,
            sidebar_tab: SidebarTab::Thumbnails,
            outline_expanded: OutlineExpandedSet::new(),
            focus_ruler_enabled: cli.ruler,
            focus_ruler_y: 420.0,
            focus_timer: FocusTimerState {
                visible: cli.focus_timer,
                saved_rect: saved_timer_rect,
                ..Default::default()
            },
            focus_flight,
            focus_popover_open: false,
            focus_popover_mode: if cli.focus_flight {
                FocusModeChoice::Flight
            } else {
                FocusModeChoice::Pomodoro
            },
            more_tools_popover_open: false,
            top_bar_anchors: TopBarAnchors::default(),
            sound: Default::default(),
            fullscreen: false,
            page_jump_editing: false,
            page_jump_buf: String::new(),
            page_jump_focus_requested: false,
            password_modal: None,
            toolkit_modal: ToolkitModalState::default(),
            print_modal: PrintModalState::default(),
            print_cancel: None,
            active_print_req_id: 0,
            active_print_preview_req_id: 0,
            toast: None,
            opening_started_at: None,
            pending_annotation_undos: Vec::new(),
            storage_error: None,
            recent_books,
            recent_memories,
            page_cache: LruCache::with_budget(36, crate::cache::PAGE_BYTES, PageRenderState::byte_size),
            tile_cache: LruCache::with_budget(96, crate::cache::TILE_BYTES, PageRenderState::byte_size),
            thumb_cache: LruCache::with_budget(120, crate::cache::THUMB_BYTES, CachedTexture::byte_size),
            bg_cache_key: None,
            bg_texture: None,
            bg_frost_texture: None,
            bg_swatches: HashMap::new(),
            swatches_queued: false,
            worker,
            persistence: PersistenceDebouncer::default(),
            annotation_persistence: AnnotationPersistenceDebouncer::default(),
            max_texture_dim,
            last_palette_dark: None,
            frame_count: 0,
            qa_mode,
            qa_state,
        };

        // Open initial document from CLI synchronously so CLI overrides (--page, --zoom,
        // --layout, --search) and --qa-screenshot remain deterministic.
        if let Some(pdf_path) = cli.pdf_path.clone() {
            app.open_pdf_path_sync(&pdf_path, cli.password.as_deref(), true);
        } else if cli.use_sample || (qa_mode && std::env::var_os("YEJIAN_QA_WELCOME").is_none()) {
            app.open_sample_pdf();
        }

        // Apply initial CLI tab state overrides (page, zoom, layout, search)
        let dark_paper = app.paper_is_dark();
        if let Some(tab) = app.tabs.get_mut(app.active_tab) {
            if let Some(layout) = cli.layout {
                tab.layout = layout;
            }
            if let Some(cp) = cli.cover_page {
                tab.cover_page = cp;
            }
            if let Some(zoom) = cli.zoom_pct {
                tab.zoom_mode = ZoomMode::Custom(zoom.clamp(25.0, 500.0));
                tab.effective_zoom_pct = zoom.clamp(25.0, 500.0);
            }
            if let Some(page) = cli.page {
                tab.jump_to_page(page);
            }
            if cli.ink {
                tab.ink.toggle(dark_paper);
            }
        }

        // Open requested CLI panel
        match cli.panel {
            InitialPanel::None => {}
            InitialPanel::Appearance => {
                app.appearance_open = true;
                app.appearance_tab = AppearanceTab::PaperInks;
            }
            InitialPanel::Interface => {
                app.appearance_open = true;
                app.appearance_tab = AppearanceTab::Interface;
            }
            InitialPanel::Thumbnails => {
                app.sidebar_open = true;
                app.sidebar_tab = SidebarTab::Thumbnails;
            }
            InitialPanel::Toc => {
                app.sidebar_open = true;
                app.sidebar_tab = SidebarTab::Outline;
            }
            InitialPanel::Bookmarks => {
                app.sidebar_open = true;
                app.sidebar_tab = SidebarTab::Bookmarks;
            }
            InitialPanel::Search => {
                if let Some(tab) = app.tabs.get_mut(app.active_tab) {
                    tab.search.open = true;
                    tab.search.focus_requested = !qa_mode;
                }
            }
            InitialPanel::Pet => {
                app.garden.visit();
                if qa_mode && let Ok(view) = std::env::var("YEJIAN_QA_PET") {
                    app.garden.preview(&view);
                }
            }
            InitialPanel::Toolkit => {
                app.toolkit_modal.open = true;
            }
            panel => {
                app.focus_flight.open_boarding();
                match panel {
                    InitialPanel::Seat => app.focus_flight.seats_open = true,
                    InitialPanel::WindowView => app.focus_flight.window_view = true,
                    InitialPanel::Sound => app.focus_flight.tab = FlightModalTab::Sound,
                    InitialPanel::Passport => app.focus_flight.tab = FlightModalTab::Passport,
                    InitialPanel::FlightLog => app.focus_flight.tab = FlightModalTab::Log,
                    _ => {}
                }
            }
        }

        if cli.focus_flight || cli.panel == InitialPanel::WindowView {
            let doc_ctx = app.active_flight_doc_ctx();
            app.focus_flight.seed_demo_in_flight(&doc_ctx, 0.44);
        }

        // Trigger initial search query if supplied via CLI
        if let Some(q) = cli.search_query
            && !q.trim().is_empty()
        {
            if let Some(tab) = app.tabs.get_mut(app.active_tab) {
                tab.search.open = true;
                tab.search.query = q;
                tab.search.show_snippets = true;
            }
            app.trigger_search_for_active_tab();
        }

        app
    }

    fn active_flight_doc_ctx(&self) -> FlightDocContext {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            FlightDocContext {
                doc_key: Some(tab.doc.doc_key().to_string()),
                doc_title: Some(tab.title()),
                current_page: Some(tab.current_page),
            }
        } else {
            FlightDocContext::default()
        }
    }

    fn apply_flight_actions(&mut self, actions: Vec<FlightUiAction>) {
        for act in actions {
            match act {
                FlightUiAction::PersistLog => {
                    if !self.qa_mode {
                        let _ = self.flight_store.save_state(&self.focus_flight.log);
                    }
                }
                FlightUiAction::ExportMarkdown(md) => {
                    if let Some(save_path) = rfd::FileDialog::new()
                        .set_title(crate::i18n::tr(
                            "导出专注飞行护照与日志",
                            "Export Focus Flight passport & log",
                        ))
                        .add_filter("Markdown", &["md"])
                        .set_file_name(crate::i18n::tr(
                            "yejian-专注飞行日志.md",
                            "yejian-focus-flight-log.md",
                        ))
                        .save_file()
                    {
                        match std::fs::write(&save_path, md.as_bytes()) {
                            Ok(()) => self.push_toast(
                                crate::trf!(
                                    "已导出飞行日志至 {}",
                                    "Flight log exported to {}",
                                    save_path.display()
                                ),
                                false,
                            ),
                            Err(e) => self.push_toast(
                                crate::trf!("导出失败：{e}", "Export failed: {e}"),
                                true,
                            ),
                        }
                    }
                }
                FlightUiAction::Toast(msg) => {
                    self.push_toast(msg, false);
                }
            }
        }
    }

    fn active_appearance(&self) -> &AppearanceState {
        self.tabs
            .get(self.active_tab)
            .map(|t| &t.appearance)
            .unwrap_or(&self.default_appearance)
    }

    fn active_appearance_mut(&mut self) -> &mut AppearanceState {
        self.tabs
            .get_mut(self.active_tab)
            .map(|t| &mut t.appearance)
            .unwrap_or(&mut self.default_appearance)
    }

    fn sync_default_appearance_from_active(&mut self) {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.default_appearance = tab.appearance.clone();
        }
    }

    fn current_palette(&self) -> YejianPalette {
        let is_dark = resolve_ui_is_dark(
            self.interface.ui_tone,
            self.active_appearance().effective_bg_polarity(),
        );
        YejianPalette::for_polarity(is_dark)
    }

    fn push_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some(ToastNotice {
            message: msg.into(),
            kind: if is_error {
                ToastKind::Error
            } else {
                ToastKind::Info
            },
            created_at: Instant::now(),
        });
    }

    fn active_toast_notice(&mut self) -> Option<ToastNotice> {
        if self.worker.has_pending_opens() {
            let started_at = *self.opening_started_at.get_or_insert_with(Instant::now);
            Some(ToastNotice {
                message: crate::i18n::tr("正在打开…", "Opening…").to_string(),
                kind: ToastKind::Loading,
                created_at: started_at,
            })
        } else {
            self.opening_started_at = None;
            self.toast.clone()
        }
    }

    fn refresh_welcome_shelf(&mut self) {
        self.recent_books = self.stats_store.recent_books(8);
        self.recent_memories = self.memory_store.list_documents();
    }

    fn open_file_dialog(&mut self) {
        if let Some(path) = document_dialog()
            .set_title(crate::i18n::tr("打开文件", "Open a file"))
            .pick_file()
        {
            self.open_pdf_path(&path, None, false);
        }
    }

    fn open_sample_pdf(&mut self) {
        match self
            .engine
            .open_bytes(SAMPLE_PDF_BYTES.to_vec(), "sample-yejian.pdf", None)
        {
            Ok(doc) => {
                self.flush_pending_annotations_sync();
                let (page_sizes_pt, outline) = collect_document_metadata(&doc);
                let doc_key = doc.doc_key().to_string();
                let ann = self.annotation_store.get_document_annotations(&doc_key);
                let id = self.next_doc_id;
                self.next_doc_id += 1;
                let tab = DocumentTab::new(
                    id,
                    doc,
                    None,
                    page_sizes_pt,
                    outline,
                    ann,
                    self.default_appearance.clone(),
                );
                self.tabs.push(tab);
                self.active_tab = self.tabs.len() - 1;
                self.invalidate_background();
            }
            Err(e) => {
                self.push_toast(
                    crate::trf!(
                        "打开内置示例文档失败：{e}",
                        "Could not open the built-in sample: {e}"
                    ),
                    true,
                );
            }
        }
    }

    fn find_open_tab_by_normalized_path(&self, normalized: &Path) -> Option<usize> {
        self.tabs.iter().position(|t| {
            t.file_path
                .as_deref()
                .map(normalize_document_path)
                .as_deref()
                == Some(normalized)
        })
    }

    fn focus_open_tab_by_normalized_path(&mut self, normalized: &Path) -> bool {
        let Some(existing_idx) = self.find_open_tab_by_normalized_path(normalized) else {
            return false;
        };
        if self.active_tab != existing_idx {
            self.active_tab = existing_idx;
            self.invalidate_background();
        }
        true
    }

    /// Queue a non-blocking document open on [`RenderWorkerPool`].
    /// Deduplicates in-flight opens by normalized path and activates an already-open tab immediately.
    fn open_pdf_path(&mut self, path: &Path, password: Option<&str>, skip_memory_restore: bool) {
        let normalized = normalize_document_path(path);
        if self.focus_open_tab_by_normalized_path(&normalized) {
            return;
        }

        self.flush_pending_annotations_sync();
        self.worker.submit_open_document(
            normalized,
            path.to_path_buf(),
            password.map(str::to_string),
            skip_memory_restore,
            self.qa_mode,
            self.engine.clone(),
            self.annotation_store.clone(),
            self.memory_store.clone(),
        );
    }

    /// Synchronous document open used only for CLI startup arguments so `--page`, `--zoom`,
    /// `--layout`, `--search`, and `--qa-screenshot` apply deterministically before the first frame.
    fn open_pdf_path_sync(
        &mut self,
        path: &Path,
        password: Option<&str>,
        skip_memory_restore: bool,
    ) {
        let normalized = normalize_document_path(path);
        if self.focus_open_tab_by_normalized_path(&normalized) {
            return;
        }

        match self.engine.open_file(path, password) {
            Ok(doc) => {
                self.flush_pending_annotations_sync();
                let (page_sizes_pt, outline) = collect_document_metadata(&doc);
                let doc_key = doc.doc_key().to_string();
                let annotations = self.annotation_store.get_document_annotations(&doc_key);
                let memory = if !skip_memory_restore && !self.qa_mode {
                    self.memory_store.get_document(&doc_key)
                } else {
                    None
                };
                self.finish_opened_document(
                    OpenedDocumentBundle {
                        normalized_path: normalized,
                        path: path.to_path_buf(),
                        doc,
                        page_sizes_pt,
                        outline,
                        annotations,
                        memory,
                        skip_memory_restore,
                    },
                    true,
                );
            }
            Err(YejianError::PasswordRequired) => {
                self.handle_open_document_error(
                    path.to_path_buf(),
                    OpenDocumentError::PasswordRequired,
                );
            }
            Err(YejianError::InvalidPassword) => {
                self.handle_open_document_error(
                    path.to_path_buf(),
                    OpenDocumentError::InvalidPassword,
                );
            }
            Err(YejianError::Import { kind, .. }) => {
                self.handle_open_document_error(
                    path.to_path_buf(),
                    OpenDocumentError::Import(kind),
                );
            }
            Err(e) => {
                self.handle_open_document_error(
                    path.to_path_buf(),
                    OpenDocumentError::Other(e.to_string()),
                );
            }
        }
    }

    fn finish_opened_document(&mut self, bundle: OpenedDocumentBundle, sync_persist: bool) {
        if let Some(existing_idx) = self.find_open_tab_by_normalized_path(&bundle.normalized_path) {
            self.active_tab = existing_idx;
            return;
        }

        self.password_modal = None;
        if bundle.doc.missing_glyphs() > 0 {
            self.push_toast(
                crate::i18n::missing_glyphs(bundle.doc.missing_glyphs()),
                false,
            );
        }
        let id = self.next_doc_id;
        self.next_doc_id += 1;
        let mut tab = DocumentTab::new(
            id,
            bundle.doc,
            Some(bundle.path),
            bundle.page_sizes_pt,
            bundle.outline,
            bundle.annotations,
            self.default_appearance.clone(),
        );

        if !bundle.skip_memory_restore
            && !self.qa_mode
            && let Some(mem) = bundle.memory
        {
            if mem.last_page >= 1 && mem.last_page <= tab.page_count() {
                tab.jump_to_page(mem.last_page);
                tab.scroll_ratio = mem.scroll_ratio.unwrap_or(0.0).clamp(0.0, 1.0);
                tab.pending_scroll_to_page = Some((mem.last_page, tab.scroll_ratio as f32));
            }
            if let Some(z) = mem.zoom {
                let zf = (z as f32).clamp(25.0, 500.0);
                tab.zoom_mode = ZoomMode::Custom(zf);
                tab.effective_zoom_pct = zf;
            }
            if let Some(rot) = mem.rotation {
                tab.rotation = rot;
            }
            if let Some(bg_id) = &mem.background
                && let Ok(bg_opt) = resolve_background(Some(bg_id))
            {
                tab.appearance.custom_bg_image = None;
                tab.appearance.custom_bg_path = None;
                tab.appearance.background_id = bg_opt.map(|b| b.id.to_string());
            }
            if let Some(cp) = &mem.custom_paper_color {
                tab.appearance.custom_paper_hex = cp.clone();
            }
            if let Some(ci) = &mem.custom_ink_color {
                tab.appearance.custom_ink_hex = ci.clone();
            }
            if let Some(ink_id) = &mem.paper_ink
                && let Ok(resolved) = resolve_paper_ink(
                    Some(ink_id),
                    mem.custom_paper_color.as_deref(),
                    mem.custom_ink_color.as_deref(),
                )
            {
                tab.appearance.paper_ink = resolved;
            }
            if let Some(pi) = mem.preserve_images {
                tab.appearance.preserve_images = pi;
            }
            if let Some(sda) = mem.smart_diagram_adaptive {
                tab.appearance.smart_diagram_adaptive = sda;
            }
            if let Some(c) = mem.contrast {
                tab.appearance.contrast = c.clamp(0.7, 1.5);
            }
            if let Some(g) = mem.gamma {
                tab.appearance.gamma = g.clamp(0.7, 1.4);
            }
            if let Some(s) = mem.sharpen {
                tab.appearance.sharpen = s.clamp(0.0, 1.0);
            }
        }

        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.invalidate_background();
        self.invalidate_renders();
        if sync_persist {
            self.persist_active_tab_memory();
        } else {
            self.mark_active_tab_memory_dirty();
        }
    }

    fn handle_open_document_error(&mut self, path: PathBuf, error: OpenDocumentError) {
        match error {
            OpenDocumentError::PasswordRequired => {
                self.password_modal = Some(PasswordModalState {
                    path,
                    password_input: String::new(),
                    error_message: None,
                    focus_requested: true,
                });
            }
            OpenDocumentError::InvalidPassword => {
                self.password_modal = Some(PasswordModalState {
                    path,
                    password_input: String::new(),
                    error_message: Some(
                        crate::i18n::tr(
                            "密码不正确，请重新输入。",
                            "Wrong password. Please try again.",
                        )
                        .to_string(),
                    ),
                    focus_requested: true,
                });
            }
            OpenDocumentError::Import(kind) => {
                self.push_toast(
                    crate::trf!(
                        "无法打开“{}”：{}",
                        "Could not open “{}”: {}",
                        path.file_name().unwrap_or_default().to_string_lossy(),
                        crate::i18n::import_error(kind)
                    ),
                    true,
                );
            }
            OpenDocumentError::Other(e) => {
                self.push_toast(
                    crate::trf!(
                        "无法打开“{}”：{}",
                        "Could not open “{}”: {}",
                        path.file_name().unwrap_or_default().to_string_lossy(),
                        crate::i18n::one_language(&e)
                    ),
                    true,
                );
            }
        }
    }

    fn close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        self.flush_pending_persistence_sync(Some(idx));
        if let Some(tab) = self.tabs.get(idx) {
            self.worker.cancel_doc_persistence(tab.doc.doc_key());
            self.worker.cancel_search(tab.id);
        }
        self.record_tab_session_and_memory(idx);
        let removed = self.tabs.remove(idx);
        let removed_id = removed.id;
        self.page_cache.retain(|k, _| k.doc_id != removed_id);
        self.tile_cache.retain(|k, _| k.doc_id != removed_id);
        self.thumb_cache.retain(|k, _| k.doc_id != removed_id);
        if self.active_tab >= self.tabs.len() && !self.tabs.is_empty() {
            self.active_tab = self.tabs.len() - 1;
        }
        self.print_modal.clear_preview();
        if self.tabs.is_empty() {
            if let Some(cancel) = self.print_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            self.print_modal.open = false;
            self.print_modal.busy = false;
            self.print_modal.progress = None;
        }
        self.invalidate_background();
        self.refresh_welcome_shelf();
    }

    fn open_print_modal(&mut self) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let current_page = tab.current_page;
        self.focus_popover_open = false;
        self.more_tools_popover_open = false;
        #[cfg(target_os = "linux")]
        {
            let (printers, default_printer) = crate::print::list_system_printers();
            self.print_modal.available_printers = printers;
            if self.print_modal.selected_printer.is_none() {
                self.print_modal.selected_printer = default_printer;
            }
        }
        self.print_modal.open_for_document(current_page);
    }

    fn cancel_active_print_job(&mut self) {
        if let Some(cancel) = self.print_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.print_modal.status_message = Some(
            crate::i18n::tr("正在取消打印…", "Cancelling print…").to_string(),
        );
    }

    fn start_desktop_print(&mut self, options: yejian_core::PrintOptions) {
        if self.print_modal.busy {
            return;
        }
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let req_id = self.next_print_req_id;
        self.next_print_req_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.print_cancel = Some(Arc::clone(&cancel));
        self.active_print_req_id = req_id;
        self.print_modal.busy = true;
        self.print_modal.progress = None;
        self.print_modal.error_message = None;
        self.print_modal.status_message = None;

        let theme = if options.color_mode == yejian_core::PrintColorMode::CurrentTheme {
            Some(tab.appearance.theme_render_options())
        } else {
            None
        };
        let annotations = if options.include_annotations {
            Some(tab.annotations.clone())
        } else {
            None
        };
        let source_pdf_path = (tab.doc.source_format() == yejian_core::SourceFormat::Pdf)
            .then(|| tab.file_path.clone())
            .flatten();
        let job_title = tab.doc.title();
        let printer = self.print_modal.selected_printer.clone();
        let copies = self.print_modal.copies;

        self.worker.spawn_print_document(
            req_id,
            tab.doc.clone(),
            source_pdf_path,
            annotations,
            theme,
            options,
            job_title,
            printer,
            copies,
            cancel,
        );
    }

    fn start_save_print_pdf(&mut self, options: yejian_core::PrintOptions) {
        if self.print_modal.busy {
            return;
        }
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let default_name = format!("{}-print.pdf", tab.doc.title());
        let Some(output_path) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("PDF", &["pdf"])
            .save_file()
        else {
            return;
        };

        let req_id = self.next_print_req_id;
        self.next_print_req_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.print_cancel = Some(Arc::clone(&cancel));
        self.active_print_req_id = req_id;
        self.print_modal.busy = true;
        self.print_modal.progress = Some((0, 0));
        self.print_modal.error_message = None;
        self.print_modal.status_message = Some(
            crate::i18n::tr("正在生成打印 PDF…", "Generating print PDF…").to_string(),
        );

        let theme = if options.color_mode == yejian_core::PrintColorMode::CurrentTheme {
            Some(tab.appearance.theme_render_options())
        } else {
            None
        };
        let annotations = if options.include_annotations {
            Some(tab.annotations.clone())
        } else {
            None
        };
        let source_pdf_path = (tab.doc.source_format() == yejian_core::SourceFormat::Pdf)
            .then(|| tab.file_path.clone())
            .flatten();
        let job_title = tab.doc.title();

        self.worker.spawn_export_print_pdf(
            req_id,
            tab.doc.clone(),
            source_pdf_path,
            annotations,
            theme,
            options,
            job_title,
            output_path,
            cancel,
        );
    }

    fn record_tab_session_and_memory(&mut self, idx: usize) {
        if self.qa_mode {
            return;
        }
        let Some((doc_key, patch)) = self.build_tab_memory_patch(idx) else {
            return;
        };
        let _ = self.memory_store.save_document(&doc_key, patch);

        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        let duration_secs = tab.session_start_instant.elapsed().as_secs();
        if duration_secs >= 3 || tab.session_visited_pages.len() > 1 {
            let _ = self.stats_store.record_session(NewReadingSession {
                doc_key,
                file_name: tab.doc.file_name().to_string(),
                file_path: tab.file_path.as_ref().map(|p| p.display().to_string()),
                total_pages: tab.page_count(),
                started_at: tab.session_started_at.clone(),
                ended_at: now_iso8601(),
                duration_secs: duration_secs.max(1),
                start_page: tab.session_start_page,
                end_page: tab.current_page,
                visited_pages: tab.session_visited_pages.iter().copied().collect(),
            });
        }
    }

    fn build_tab_memory_patch(&self, idx: usize) -> Option<(String, DocumentMemoryPatch)> {
        let tab = self.tabs.get(idx)?;
        let patch = DocumentMemoryPatch {
            file_name: Some(tab.doc.file_name().to_string()),
            file_size_bytes: Some(tab.doc.file_size_bytes()),
            last_page: Some(tab.current_page),
            total_pages: Some(tab.page_count()),
            scroll_ratio: Some(tab.scroll_ratio),
            zoom: Some(tab.effective_zoom_pct.round() as u32),
            background: Some(
                tab.appearance
                    .background_id
                    .clone()
                    .unwrap_or_else(|| "none".to_string()),
            ),
            paper_ink: Some(tab.appearance.paper_ink.id.clone()),
            custom_paper_color: Some(tab.appearance.custom_paper_hex.clone()),
            custom_ink_color: Some(tab.appearance.custom_ink_hex.clone()),
            note: None,
            file_path: tab.file_path.as_ref().map(|p| p.display().to_string()),
            rotation: Some(tab.rotation),
            preserve_images: Some(tab.appearance.preserve_images),
            smart_diagram_adaptive: Some(tab.appearance.smart_diagram_adaptive),
            contrast: Some(tab.appearance.contrast),
            gamma: Some(tab.appearance.gamma),
            sharpen: Some(tab.appearance.sharpen),
        };
        Some((tab.doc.doc_key().to_string(), patch))
    }

    fn build_global_preferences_patch(&self) -> GlobalPreferencesPatch {
        GlobalPreferencesPatch {
            background: Some(
                self.default_appearance
                    .background_id
                    .clone()
                    .unwrap_or_else(|| "none".to_string()),
            ),
            paper_ink: Some(self.default_appearance.paper_ink.id.clone()),
            zoom: self
                .tabs
                .get(self.active_tab)
                .map(|t| t.effective_zoom_pct.round() as u32),
            dim_percent: Some(self.default_appearance.dim_percent),
            blur_px: Some(self.default_appearance.blur_px),
            custom_paper_color: Some(self.default_appearance.custom_paper_hex.clone()),
            custom_ink_color: Some(self.default_appearance.custom_ink_hex.clone()),
            preserve_images: Some(self.default_appearance.preserve_images),
            smart_diagram_adaptive: Some(self.default_appearance.smart_diagram_adaptive),
            contrast: Some(self.default_appearance.contrast),
            gamma: Some(self.default_appearance.gamma),
            sharpen: Some(self.default_appearance.sharpen),
            custom_background_image_path: Some(
                self.default_appearance
                    .custom_bg_path
                    .as_ref()
                    .map(|p| p.display().to_string()),
            ),
            ui_tone: Some(self.interface.ui_tone),
            dual_page_mode: self
                .tabs
                .get(self.active_tab)
                .map(|t| t.layout == LayoutMode::DualSpread),
            focus_ruler: Some(self.focus_ruler_enabled),
            window_width: None,
            window_height: None,
            language: Some(self.interface.language.id().to_string()),
            script_subtitle: Some(self.interface.script_subtitle),
            brand_collapsed: Some(self.interface.brand_collapsed),
            single_key_shortcuts: Some(self.interface.single_key_shortcuts),
            timer_rect: self.focus_timer.saved_rect,
            ui_scale: Some(self.interface.ui_scale),
        }
    }

    fn persist_active_tab_memory(&mut self) {
        if self.qa_mode {
            return;
        }
        if let Some((doc_key, patch)) = self.build_tab_memory_patch(self.active_tab) {
            self.worker.cancel_doc_persistence(&doc_key);
            let _ = self.memory_store.save_document(&doc_key, patch);
        }
    }

    fn persist_global_preferences(&self) {
        if self.qa_mode {
            return;
        }
        self.worker.cancel_global_prefs_persistence();
        let patch = self.build_global_preferences_patch();
        let _ = self.memory_store.save_preferences(patch);
    }

    fn mark_global_preferences_dirty(&mut self) {
        if self.qa_mode {
            return;
        }
        self.persistence.mark_global_dirty(Instant::now());
    }

    fn mark_active_tab_memory_dirty(&mut self) {
        if self.qa_mode {
            return;
        }
        self.persistence.mark_tab_dirty(Instant::now());
    }

    fn flush_due_persistence(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let mut next_repaint: Option<Duration> = None;

        if self.qa_mode {
            let _ = self.persistence.take_all();
        } else if let Some((save_prefs, save_tab)) = self.persistence.take_if_due(now) {
            let preferences = save_prefs.then(|| self.build_global_preferences_patch());
            let document = save_tab
                .then(|| self.build_tab_memory_patch(self.active_tab))
                .flatten();
            self.worker
                .submit_persist_memory(self.memory_store.clone(), preferences, document);
        } else if let Some(remaining) = self.persistence.remaining(now) {
            next_repaint = Some(remaining);
        }

        if self.storage_error.is_none() && !self.worker.has_in_flight_annotation_persist() {
            if let Some(ops) = self.annotation_persistence.take_if_due(now) {
                self.worker
                    .submit_persist_annotations(self.annotation_store.clone(), ops, false);
            } else if let Some(remaining) = self.annotation_persistence.remaining(now) {
                next_repaint = Some(match next_repaint {
                    Some(cur) => cur.min(remaining),
                    None => remaining,
                });
            }
        }

        if let Some(delay) = next_repaint {
            ctx.request_repaint_after(delay);
        }
    }

    fn flush_pending_annotations_sync(&mut self) {
        if self.storage_error.is_none()
            && self.annotation_persistence.is_empty()
            && !self.worker.has_in_flight_annotation_persist()
        {
            return;
        }
        let (worker_ops, _worker_err) = self.worker.take_pending_annotation_ops_and_wait();
        let mut all_ops = self
            .storage_error
            .take()
            .map(|n| n.pending_ops)
            .unwrap_or_default();
        all_ops.extend(worker_ops);
        all_ops.extend(self.annotation_persistence.take_all());
        if all_ops.is_empty() {
            return;
        }
        if let Err(e) = self.annotation_store.apply_batch(&all_ops) {
            self.storage_error = Some(StorageErrorNotice {
                last_error: e.to_string(),
                pending_ops: all_ops,
            });
        }
    }

    fn flush_pending_persistence_sync(&mut self, skip_tab_idx: Option<usize>) {
        self.flush_pending_annotations_sync();
        let Some((save_prefs, save_tab)) = self.persistence.take_all() else {
            return;
        };
        if self.qa_mode {
            return;
        }
        if save_prefs {
            self.persist_global_preferences();
        }
        if save_tab && skip_tab_idx != Some(self.active_tab) {
            self.persist_active_tab_memory();
        }
    }

    fn invalidate_renders(&mut self) {
        self.worker.bump_render_generation();
        self.page_cache
            .retain(|_, v| matches!(v, PageRenderState::Ready(_)));
        self.tile_cache.clear();
        self.thumb_cache.clear();
    }

    fn invalidate_background(&mut self) {
        self.worker.bump_bg_generation();
        self.bg_cache_key = None;
    }

    fn ensure_background_texture(&mut self, viewport_size: egui::Vec2, ppp: f32) {
        let appearance = self.active_appearance();
        if appearance.custom_bg_image.is_none() && appearance.background_id.is_none() {
            self.bg_texture = None;
            self.bg_frost_texture = None;
            self.bg_cache_key = None;
            return;
        }
        let raw_w = (viewport_size.x * ppp).round().clamp(320.0, 2400.0) as u32;
        let raw_h = (viewport_size.y * ppp).round().clamp(240.0, 1600.0) as u32;
        let w = raw_w.div_ceil(32) * 32;
        let h = raw_h.div_ceil(32) * 32;

        let desired = BackgroundCacheKey {
            preset_id: if appearance.custom_bg_image.is_some() {
                None
            } else {
                appearance.background_id.clone()
            },
            custom_image_rev: appearance.custom_bg_rev,
            width: w,
            height: h,
            dim_q: (appearance.dim_percent * 10.0).round() as u16,
            blur_q: (appearance.blur_px * 10.0).round() as u16,
        };

        if self.bg_cache_key.as_ref() == Some(&desired) && self.bg_texture.is_some() {
            return;
        }

        let spec = if let Some(img) = &appearance.custom_bg_image {
            BackgroundRenderSpec::CustomImage(Arc::clone(img))
        } else if let Some(preset) = appearance.active_preset() {
            BackgroundRenderSpec::Preset(preset)
        } else {
            return;
        };
        let dim_percent = appearance.dim_percent;
        let blur_px = appearance.blur_px;

        self.worker
            .submit_background(desired, spec, dim_percent, blur_px);
    }

    fn ensure_bg_swatches_queued(&mut self) {
        if self.swatches_queued {
            return;
        }
        self.swatches_queued = true;
        for preset in BACKGROUNDS {
            self.worker.submit_bg_swatch(preset.id, 168, 104);
        }
    }

    fn trigger_search_for_active_tab(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let query = tab.search.query.trim().to_string();
        tab.search.clear_results();
        if query.is_empty() {
            self.worker.cancel_search(tab.id);
            tab.search.last_executed_query.clear();
            return;
        }
        let req_id = self.next_search_req_id;
        self.next_search_req_id += 1;
        tab.search.request_id = req_id;
        tab.search.searching = true;
        tab.search.total_pages = tab.page_count();
        tab.search.last_executed_query = query.clone();
        tab.search.error = None;

        let mut opts = if tab.search.regex {
            SearchOptions::regex_query(query)
        } else {
            SearchOptions::literal(query)
        };
        opts.case_sensitive = tab.search.case_sensitive;
        opts.max_matches = crate::state::SEARCH_LIMIT;
        opts.include_rects = true;

        self.worker
            .submit_search(tab.id, tab.doc.clone(), opts, req_id);
    }

    fn execute_annotation_op(&mut self, op: PendingAnnotationOp) -> bool {
        self.annotation_persistence.enqueue(op, Instant::now());
        true
    }

    fn retry_failed_annotation_ops(&mut self) {
        let Some(notice) = self.storage_error.take() else {
            return;
        };
        let (worker_ops, _) = self.worker.take_pending_annotation_ops_and_wait();
        let mut all_ops = notice.pending_ops;
        all_ops.extend(worker_ops);
        all_ops.extend(self.annotation_persistence.take_all());
        if all_ops.is_empty() {
            self.push_toast(
                crate::i18n::tr("已保存全部挂起更改", "All pending changes saved"),
                false,
            );
            return;
        }
        self.worker
            .submit_persist_annotations(self.annotation_store.clone(), all_ops, true);
    }

    fn push_annotation_undo(&mut self, doc_key: String, item: DeletedAnnotation) {
        self.pending_annotation_undos.push(PendingAnnotationUndo {
            doc_key,
            item,
            deleted_at: Instant::now(),
        });
        if self.pending_annotation_undos.len() > 20 {
            self.pending_annotation_undos.remove(0);
        }
    }

    fn undo_last_annotation_deletion(&mut self) {
        let Some(pending) = self.pending_annotation_undos.pop() else {
            return;
        };
        let restored_msg = pending.item.restored_label();
        let doc_key = pending.doc_key;
        let tab_opt = self.tabs.iter_mut().find(|t| t.doc.doc_key() == doc_key);
        let op = match pending.item {
            DeletedAnnotation::Bookmark(bm) => {
                if let Some(tab) = tab_opt
                    && !tab.annotations.bookmarks.iter().any(|b| b.id == bm.id)
                {
                    tab.annotations.bookmarks.push(bm.clone());
                    tab.annotations.bookmarks.sort_by_key(|b| b.page);
                }
                PendingAnnotationOp::SaveBookmark {
                    doc_key,
                    entry: bm,
                }
            }
            DeletedAnnotation::Highlight(hl) => {
                if let Some(tab) = tab_opt
                    && !tab.annotations.highlights.iter().any(|h| h.id == hl.id)
                {
                    tab.annotations.highlights.push(hl.clone());
                }
                PendingAnnotationOp::SaveHighlight {
                    doc_key,
                    entry: hl,
                }
            }
            DeletedAnnotation::PageNote(note) => {
                if let Some(tab) = tab_opt
                    && !tab.annotations.notes.iter().any(|n| n.id == note.id)
                {
                    tab.annotations.notes.push(note.clone());
                }
                PendingAnnotationOp::SaveNote {
                    doc_key,
                    entry: note,
                }
            }
        };
        if self.execute_annotation_op(op) {
            self.push_toast(restored_msg, false);
        }
    }

    fn toggle_bookmark_current_page(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let page = tab.current_page;
        let doc_key = tab.doc.doc_key().to_string();
        if let Some(existing) = tab
            .annotations
            .bookmarks
            .iter()
            .find(|b| b.page == page)
            .cloned()
        {
            tab.annotations.bookmarks.retain(|b| b.id != existing.id);
            let ok = self.execute_annotation_op(PendingAnnotationOp::RemoveBookmark {
                doc_key: doc_key.clone(),
                bookmark_id: existing.id.clone(),
            });
            self.push_annotation_undo(doc_key, DeletedAnnotation::Bookmark(existing));
            if ok && self.focus_flight.log.sound.reading {
                self.sound.play(crate::sound::Cue::Bookmark);
            }
        } else {
            let entry = BookmarkEntry {
                id: yejian_core::new_annotation_id(),
                doc_key: doc_key.clone(),
                page: page.max(1),
                title: crate::trf!("第 {page} 页", "Page {page}"),
                created_at: now_iso8601(),
            };
            tab.annotations.bookmarks.push(entry.clone());
            tab.annotations.bookmarks.sort_by_key(|b| b.page);
            if self.execute_annotation_op(PendingAnnotationOp::SaveBookmark { doc_key, entry }) {
                if self.focus_flight.log.sound.reading {
                    self.sound.play(crate::sound::Cue::Bookmark);
                }
                self.push_toast(
                    crate::trf!("已收藏第 {page} 页书签", "Bookmarked page {page}"),
                    false,
                );
            }
        }
    }

    fn export_active_notes_markdown(&mut self) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let md = export_annotations_to_markdown(&tab.annotations, tab.doc.file_name());
        let stem = Path::new(tab.doc.file_name())
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "notes".to_string());
        if let Some(save_path) = rfd::FileDialog::new()
            .set_title(crate::i18n::tr(
                "导出 Markdown 阅读笔记",
                "Export reading notes as Markdown",
            ))
            .add_filter("Markdown", &["md"])
            .set_file_name(crate::trf!("{stem}-笔记.md", "{stem}-notes.md"))
            .save_file()
        {
            match std::fs::write(&save_path, md.as_bytes()) {
                Ok(()) => self.push_toast(
                    crate::trf!(
                        "已导出笔记至 {}",
                        "Notes exported to {}",
                        save_path.display()
                    ),
                    false,
                ),
                Err(e) => self.push_toast(crate::trf!("导出失败：{e}", "Export failed: {e}"), true),
            }
        }
    }

    fn load_custom_background_image(&mut self, path: &Path) {
        match image::open(path) {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let rev = self.next_custom_bg_rev;
                self.next_custom_bg_rev = self.next_custom_bg_rev.wrapping_add(1);
                let appearance = self.active_appearance_mut();
                appearance.custom_bg_polarity = suggest_ui_polarity_for_image(&rgba);
                appearance.custom_bg_image = Some(Arc::new(rgba));
                appearance.custom_bg_path = Some(path.to_path_buf());
                appearance.custom_bg_rev = rev;
                self.sync_default_appearance_from_active();
                self.invalidate_background();
                self.mark_active_tab_memory_dirty();
                self.mark_global_preferences_dirty();
                self.push_toast(
                    crate::i18n::tr("已应用自定义背景图片", "Custom background image applied"),
                    false,
                );
            }
            Err(e) => {
                self.push_toast(
                    crate::trf!(
                        "无法加载背景图片：{e}",
                        "Could not load background image: {e}"
                    ),
                    true,
                );
            }
        }
    }

    fn drain_worker_events(&mut self, ctx: &egui::Context) {
        let tiled_now = self
            .tabs
            .get(self.active_tab)
            .is_some_and(|t| t.tiled_mode_active);

        for ev in self.worker.drain_events() {
            // A closed tab can still have a raster job running. Never upload its
            // pixels or reintroduce its cache entries when a late reply arrives.
            let doc = match &ev {
                WorkerEvent::FullPageReady { key, .. } | WorkerEvent::FullPageFailed { key, .. } => Some(key.doc_id),
                WorkerEvent::TileReady { key, .. } | WorkerEvent::TileFailed { key, .. } => Some(key.doc_id),
                WorkerEvent::ThumbnailReady { key, .. } => Some(key.doc_id),
                _ => None,
            };
            if doc.is_some_and(|id| !self.tabs.iter().any(|t| t.id == id)) {
                continue;
            }
            match ev {
                WorkerEvent::FullPageReady {
                    key,
                    image,
                    is_visible,
                } => {
                    let is_backdrop =
                        !is_visible && tiled_now && key.phys_width <= BASE_BACKDROP_MAX_PX;
                    let opts = if is_backdrop {
                        TextureOptions::LINEAR
                    } else {
                        TextureOptions::NEAREST
                    };
                    let tex = upload_rgba_texture(
                        ctx,
                        format!(
                            "page_{}_{}_{}_{}",
                            key.doc_id, key.page, key.phys_width, key.theme_sig
                        ),
                        &image,
                        opts,
                    );
                    self.page_cache.insert(
                        key,
                        PageRenderState::Ready(CachedTexture {
                            handle: tex,
                            phys_w: image.width(),
                            phys_h: image.height(),
                        }),
                    );
                }
                WorkerEvent::FullPageFailed { key, error } => {
                    if error != "cancelled" {
                        tracing::warn!("page {} render failed: {error}", key.page);
                        let (next, entered_failed) =
                            PageRenderState::record_failure(self.page_cache.peek(&key), error);
                        self.page_cache.insert(key, next);
                        if entered_failed {
                            self.push_toast(
                                crate::trf!(
                                    "第 {} 页渲染失败，请点击页面上的「重试」再试一次。",
                                    "Page {} failed to render. Click Retry on the page to try again.",
                                    key.page
                                ),
                                true,
                            );
                        }
                    }
                }
                WorkerEvent::TileReady { key, image } => {
                    let tex = upload_rgba_texture(
                        ctx,
                        format!(
                            "tile_{}_{}_{}_{}_{}_{}",
                            key.doc_id,
                            key.page,
                            key.scale_milli,
                            key.tile_x,
                            key.tile_y,
                            key.theme_sig
                        ),
                        &image,
                        TextureOptions::NEAREST,
                    );
                    self.tile_cache.insert(
                        key,
                        PageRenderState::Ready(CachedTexture {
                            handle: tex,
                            phys_w: image.width(),
                            phys_h: image.height(),
                        }),
                    );
                }
                WorkerEvent::TileFailed { key, error } => {
                    if error != "cancelled" {
                        tracing::warn!("tile render failed (page {}): {error}", key.page);
                        let (next, _) =
                            PageRenderState::record_failure(self.tile_cache.peek(&key), error);
                        self.tile_cache.insert(key, next);
                    }
                }
                WorkerEvent::ThumbnailReady { key, image } => {
                    let tex = upload_rgba_texture(
                        ctx,
                        format!("thumb_{}_{}_{}", key.doc_id, key.page, key.theme_sig),
                        &image,
                        TextureOptions::LINEAR,
                    );
                    self.thumb_cache.insert(
                        key,
                        CachedTexture {
                            handle: tex,
                            phys_w: image.width(),
                            phys_h: image.height(),
                        },
                    );
                }
                WorkerEvent::ThumbnailFailed { .. } => {}
                WorkerEvent::BackgroundReady {
                    key,
                    image,
                    frost_image,
                } => {
                    let tex = upload_rgba_texture(
                        ctx,
                        format!(
                            "bg_{:?}_{}_{}x{}_{}_{}",
                            key.preset_id,
                            key.custom_image_rev,
                            key.width,
                            key.height,
                            key.dim_q,
                            key.blur_q
                        ),
                        &image,
                        TextureOptions::LINEAR,
                    );
                    let frost = upload_rgba_texture(
                        ctx,
                        format!("bg_frost_{}x{}", key.width, key.height),
                        &frost_image,
                        TextureOptions::LINEAR,
                    );
                    self.bg_cache_key = Some(key);
                    self.bg_texture = Some(tex);
                    self.bg_frost_texture = Some(frost);
                }
                WorkerEvent::BgSwatchReady { preset_id, image } => {
                    let tex = upload_rgba_texture(
                        ctx,
                        format!("bg_swatch_{preset_id}"),
                        &image,
                        TextureOptions::LINEAR,
                    );
                    self.bg_swatches.insert(preset_id, tex);
                }
                WorkerEvent::SearchProgress { doc_id, request_id, searched, hits } => {
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == doc_id)
                        && tab.search.request_id == request_id
                    {
                        tab.search.searched = searched;
                        tab.append_search_hits(hits);
                    }
                }
                WorkerEvent::SearchDone { doc_id, request_id, result } => {
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == doc_id)
                        && tab.search.request_id == request_id
                    {
                        tab.search.searching = false;
                        match result {
                            Ok(hits) => {
                                tab.search.complete = true;
                                tab.append_search_hits(hits);
                            }
                            Err(err) => {
                                tab.search.clear_results();
                                tab.search.error = Some(err);
                            }
                        }
                    }
                }
                WorkerEvent::PageTextAndLinksReady {
                    doc_id,
                    page,
                    text,
                    links,
                } => {
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == doc_id) {
                        tab.page_details.insert(page, crate::state::PageDetails { text, links });
                    }
                }
                WorkerEvent::ToolkitProgress {
                    request_id,
                    completed,
                    total,
                    stage,
                } => {
                    if request_id == self.toolkit_modal.last_request_id {
                        self.toolkit_modal.progress = Some(ToolkitProgressState {
                            completed,
                            total,
                            stage,
                        });
                    }
                }
                WorkerEvent::ToolkitDone {
                    request_id,
                    outcome,
                } => {
                    if request_id == self.toolkit_modal.last_request_id {
                        self.toolkit_modal.progress = None;
                        self.toolkit_modal.cancelling = false;
                        if let ToolkitOutcome::Inspected(ref info) = outcome {
                            self.toolkit_modal.inspected_info = Some((**info).clone());
                        }
                        let toast_msg = match &outcome {
                            ToolkitOutcome::SingleOutput { title, .. } => {
                                Some((title.clone(), false))
                            }
                            ToolkitOutcome::MultiOutput { title, .. } => {
                                Some((title.clone(), false))
                            }
                            ToolkitOutcome::ExportedImages { count, .. } => Some((
                                crate::trf!(
                                    "已导出 {count} 张高清页面图片",
                                    "Exported {count} high-resolution page images"
                                ),
                                false,
                            )),
                            ToolkitOutcome::Inspected(_) => Some((
                                crate::i18n::tr("文档体检已完成", "Document inspection complete")
                                    .to_string(),
                                false,
                            )),
                            ToolkitOutcome::Cancelled {
                                completed_count, ..
                            } => {
                                let msg = if *completed_count > 0 {
                                    crate::trf!(
                                        "已取消操作（已写入 {completed_count} 个文件）",
                                        "Operation cancelled ({completed_count} files written)"
                                    )
                                } else {
                                    crate::i18n::tr("已取消操作", "Operation cancelled").to_string()
                                };
                                Some((msg, false))
                            }
                            ToolkitOutcome::Error(kind) => {
                                Some((crate::i18n::toolkit_error(*kind).to_string(), true))
                            }
                        };
                        self.toolkit_modal.last_outcome = Some(outcome);
                        if let Some((msg, is_err)) = toast_msg {
                            self.push_toast(msg, is_err);
                        }
                    }
                }
                WorkerEvent::PrintPreviewReady {
                    request_id,
                    key,
                    image,
                    page_size_pt,
                } => {
                    if request_id == self.active_print_preview_req_id {
                        self.print_modal
                            .set_preview_image(ctx, key, &image, page_size_pt);
                    }
                }
                WorkerEvent::PrintPreviewFailed { request_id, error } => {
                    if request_id == self.active_print_preview_req_id {
                        self.print_modal.error_message = Some(error);
                    }
                }
                WorkerEvent::PrintProgress {
                    request_id,
                    current,
                    total,
                } => {
                    if request_id == self.active_print_req_id {
                        self.print_modal.progress = Some((current, total));
                    }
                }
                WorkerEvent::PrintDone {
                    request_id,
                    outcome,
                } => {
                    if request_id == self.active_print_req_id {
                        self.print_cancel = None;
                        self.print_modal.busy = false;
                        self.print_modal.progress = None;
                        self.print_modal.status_message = None;
                        match outcome {
                            crate::print::NativePrintOutcome::Completed { pages } => {
                                self.print_modal.open = false;
                                self.push_toast(
                                    crate::trf!(
                                        "已发送 {pages} 页到打印机",
                                        "Sent {pages} pages to the printer"
                                    ),
                                    false,
                                );
                            }
                            crate::print::NativePrintOutcome::Cancelled => {
                                self.print_modal.error_message = None;
                            }
                            crate::print::NativePrintOutcome::Error(err) => {
                                self.print_modal.error_message = Some(err.clone());
                                self.push_toast(err, true);
                            }
                        }
                    }
                }
                #[cfg(target_os = "macos")]
                WorkerEvent::PrintReadyForMacOs {
                    request_id,
                    pdf_bytes,
                    page_count,
                    job_title,
                    scale_mode,
                    auto_orientation,
                } => {
                    if request_id == self.active_print_req_id {
                        let outcome = crate::print::macos::present_native_print_dialog(
                            &pdf_bytes,
                            page_count,
                            &job_title,
                            scale_mode,
                            auto_orientation,
                        );
                        self.print_cancel = None;
                        self.print_modal.busy = false;
                        self.print_modal.progress = None;
                        self.print_modal.status_message = None;
                        match outcome {
                            crate::print::NativePrintOutcome::Completed { pages } => {
                                self.print_modal.open = false;
                                self.push_toast(
                                    crate::trf!(
                                        "已发送 {pages} 页到打印机",
                                        "Sent {pages} pages to the printer"
                                    ),
                                    false,
                                );
                            }
                            crate::print::NativePrintOutcome::Cancelled => {
                                self.print_modal.error_message = None;
                            }
                            crate::print::NativePrintOutcome::Error(err) => {
                                self.print_modal.error_message = Some(err.clone());
                                self.push_toast(err, true);
                            }
                        }
                    }
                }
                WorkerEvent::PrintPdfSaved {
                    request_id,
                    output_path,
                    page_count,
                } => {
                    if request_id == self.active_print_req_id {
                        self.print_cancel = None;
                        self.print_modal.busy = false;
                        self.print_modal.progress = None;
                        self.print_modal.status_message = None;
                        self.print_modal.open = false;
                        let name = output_path
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| output_path.display().to_string());
                        self.push_toast(
                            crate::trf!(
                                "已保存 {page_count} 页打印 PDF：{name}",
                                "Saved {page_count}-page print PDF: {name}"
                            ),
                            false,
                        );
                    }
                }
                WorkerEvent::DocumentOpened(bundle) => {
                    self.finish_opened_document(*bundle, false);
                }
                WorkerEvent::DocumentOpenFailed { path, error, .. } => {
                    self.handle_open_document_error(path, error);
                }
                WorkerEvent::PersistDone => {}
                WorkerEvent::AnnotationsPersisted { is_retry } => {
                    if is_retry {
                        self.push_toast(
                            crate::i18n::tr("已保存全部挂起更改", "All pending changes saved"),
                            false,
                        );
                    }
                }
                WorkerEvent::AnnotationsPersistFailed { ops, error } => {
                    let notice = self
                        .storage_error
                        .get_or_insert_with(StorageErrorNotice::default);
                    notice.last_error = error;
                    notice.pending_ops.extend(ops);
                }
            }
        }
    }

    fn handle_keyboard_shortcuts(&mut self, ctx: &egui::Context) {
        let wants_kb = ctx.egui_wants_keyboard_input();

        let (cmd_o, cmd_f, cmd_d, cmd_k, cmd_w, cmd_p, esc) = ctx.input(|i| {
            let cmd = i.modifiers.command || i.modifiers.ctrl;
            (
                cmd && i.key_pressed(egui::Key::O),
                cmd && i.key_pressed(egui::Key::F),
                cmd && i.key_pressed(egui::Key::D),
                cmd && i.key_pressed(egui::Key::K),
                cmd && i.key_pressed(egui::Key::W),
                cmd && !i.modifiers.shift && !i.modifiers.alt && i.key_pressed(egui::Key::P),
                i.key_pressed(egui::Key::Escape),
            )
        });

        if cmd_o {
            self.open_file_dialog();
            return;
        }
        if cmd_p && !self.tabs.is_empty() && self.password_modal.is_none() {
            if self.print_modal.open {
                if !self.print_modal.busy {
                    self.print_modal.open = false;
                }
            } else {
                self.open_print_modal();
            }
            return;
        }
        if cmd_k {
            self.toolkit_modal.open = !self.toolkit_modal.open;
            return;
        }
        if cmd_f && let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.search.open = true;
            tab.search.focus_requested = true;
            return;
        }
        if cmd_d && !self.tabs.is_empty() {
            self.toggle_bookmark_current_page();
            return;
        }
        if cmd_w && !self.tabs.is_empty() {
            let idx = self.active_tab;
            self.close_tab(idx);
            return;
        }

        let allow_single_key = self.interface.single_key_shortcuts;
        let (cmd_z, cmd_redo, k_p) = ctx.input(|i| {
            let cmd = i.modifiers.command || i.modifiers.ctrl;
            let redo = (cmd && i.modifiers.shift && i.key_pressed(egui::Key::Z))
                || (i.modifiers.ctrl
                    && !i.modifiers.shift
                    && !i.modifiers.alt
                    && i.key_pressed(egui::Key::Y));
            (
                cmd && !i.modifiers.shift && i.key_pressed(egui::Key::Z),
                redo,
                crate::shared_ui::shortcut_pressed(
                    i.modifiers,
                    i.key_pressed(egui::Key::P),
                    allow_single_key,
                ),
            )
        });
        let inking = self
            .tabs
            .get(self.active_tab)
            .is_some_and(|t| t.ink.active());
        let clear_dialog_open = self
            .tabs
            .get(self.active_tab)
            .is_some_and(|t| t.ink.confirm_clear_page.is_some());
        if cmd_redo && inking && !wants_kb {
            self.apply_ink_events(vec![crate::ink::InkEvent::Redo]);
            return;
        }
        if cmd_z && !wants_kb {
            if inking {
                self.apply_ink_events(vec![crate::ink::InkEvent::Undo]);
                return;
            }
            if !self.pending_annotation_undos.is_empty() {
                self.undo_last_annotation_deletion();
                return;
            }
        }
        let dark = self.paper_is_dark();
        if k_p
            && !wants_kb
            && self.password_modal.is_none()
            && !self.toolkit_modal.open
            && !self.print_modal.open
            && !self.focus_flight.open
            && let Some(tab) = self.tabs.get_mut(self.active_tab)
        {
            tab.ink.toggle(dark);
            tab.selection = None;
            return;
        }

        if esc {
            if self.password_modal.is_some() {
                self.password_modal = None;
            } else if clear_dialog_open {
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    tab.ink.confirm_clear_page = None;
                }
            } else if self.focus_popover_open || self.more_tools_popover_open {
                self.focus_popover_open = false;
                self.more_tools_popover_open = false;
            } else if self.focus_flight.open {
                self.focus_flight.open = false;
            } else if self.print_modal.open {
                if self.print_modal.busy {
                    self.cancel_active_print_job();
                } else {
                    self.print_modal.open = false;
                }
            } else if self.toolkit_modal.open {
                self.toolkit_modal.open = false;
            } else if self.page_jump_editing {
                self.page_jump_editing = false;
                self.page_jump_focus_requested = false;
            } else if self
                .tabs
                .get(self.active_tab)
                .is_some_and(|t| t.search.open)
            {
                self.close_search();
            } else if inking {
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    tab.ink.mode = crate::ink::InkMode::Off;
                    tab.ink.live = None;
                    tab.ink.confirm_clear_page = None;
                }
            } else if self
                .tabs
                .get(self.active_tab)
                .is_some_and(|t| t.selection.is_some())
            {
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    tab.selection = None;
                }
            } else if self.fullscreen {
                self.fullscreen = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            } else if self.appearance_open {
                self.appearance_open = false;
            } else if self.sidebar_open {
                self.sidebar_open = false;
            }
            return;
        }

        if wants_kb
            || self.password_modal.is_some()
            || self.toolkit_modal.open
            || self.print_modal.open
            || self.focus_flight.open
        {
            return;
        }

        let input_keys = ctx.input(|i| {
            let cmd = i.modifiers.command || i.modifiers.ctrl;
            let no_alt = !i.modifiers.alt;
            let no_cmd = !cmd && no_alt;
            let zoom = crate::shared_ui::match_zoom_shortcuts(i, allow_single_key);
            (
                crate::shared_ui::shortcut_pressed(
                    i.modifiers,
                    i.key_pressed(egui::Key::B),
                    allow_single_key,
                ),
                crate::shared_ui::shortcut_pressed(
                    i.modifiers,
                    i.key_pressed(egui::Key::T),
                    allow_single_key,
                ),
                crate::shared_ui::shortcut_pressed(
                    i.modifiers,
                    i.key_pressed(egui::Key::D),
                    allow_single_key,
                ),
                crate::shared_ui::shortcut_pressed(
                    i.modifiers,
                    i.key_pressed(egui::Key::F),
                    allow_single_key,
                ),
                crate::shared_ui::shortcut_pressed(
                    i.modifiers,
                    i.key_pressed(egui::Key::R),
                    allow_single_key,
                ),
                allow_single_key && no_cmd && i.modifiers.shift && i.key_pressed(egui::Key::R),
                crate::shared_ui::shortcut_pressed(
                    i.modifiers,
                    i.key_pressed(egui::Key::G),
                    allow_single_key,
                ),
                no_cmd && (i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::PageUp)),
                no_cmd
                    && (i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::PageDown)),
                zoom.zoom_in,
                zoom.zoom_out,
                zoom.zoom_reset,
                no_cmd && i.key_pressed(egui::Key::ArrowUp),
                no_cmd && i.key_pressed(egui::Key::ArrowDown),
            )
        });

        let (
            k_b,
            k_t,
            k_d,
            k_f,
            k_r,
            k_shift_r,
            k_g,
            k_prev,
            k_next,
            k_plus,
            k_minus,
            k_zero,
            k_up,
            k_down,
        ) = input_keys;

        if k_b {
            self.appearance_open = !self.appearance_open;
        }
        if k_g {
            self.focus_flight.open = !self.focus_flight.open;
        }
        if k_t && !self.tabs.is_empty() {
            self.sidebar_open = !self.sidebar_open;
        }
        if k_d && let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.layout = if tab.layout == LayoutMode::DualSpread {
                LayoutMode::Continuous
            } else {
                LayoutMode::DualSpread
            };
        }
        if k_f {
            self.fullscreen = !self.fullscreen;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        }
        if k_r {
            self.focus_ruler_enabled = !self.focus_ruler_enabled;
        }
        if k_shift_r && let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.rotation = tab.rotation.rotate_cw();
            self.invalidate_renders();
        }
        if k_prev && let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.step_page(-1);
        }
        if k_next && let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.step_page(1);
        }
        if k_plus {
            self.adjust_active_zoom(15.0);
        }
        if k_minus {
            self.adjust_active_zoom(-15.0);
        }
        if k_zero {
            let changed = if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                if tab.zoom_mode != ZoomMode::FitWidth {
                    tab.zoom_mode = ZoomMode::FitWidth;
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if changed {
                self.worker.bump_viewport_render_generation();
            }
        }
        if self.focus_ruler_enabled {
            if k_up {
                self.focus_ruler_y -= 24.0;
            }
            if k_down {
                self.focus_ruler_y += 24.0;
            }
        }
    }

    /// Proportional zoom (wheel, trackpad or touch pinch) around `anchor`.
    fn zoom_active_by(&mut self, factor: f32, anchor: egui::Vec2) {
        let changed = if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let base = match tab.zoom_mode {
                ZoomMode::Custom(pct) => pct,
                ZoomMode::FitWidth | ZoomMode::FitPage => tab.effective_zoom_pct,
            };
            let next = (base * factor).clamp(25.0, 500.0);
            if (next - base).abs() < 0.01 {
                return;
            }
            let ratio = next / base.max(1.0);
            tab.zoom_anchor = Some(match tab.zoom_anchor {
                // Several steps before the next frame compose around the same point.
                Some(prev) => crate::state::ZoomAnchor {
                    point: anchor,
                    ratio: prev.ratio * ratio,
                },
                None => crate::state::ZoomAnchor {
                    point: anchor,
                    ratio,
                },
            });
            tab.zoom_mode = ZoomMode::Custom(next);
            tab.effective_zoom_pct = next;
            true
        } else {
            false
        };
        if changed {
            self.worker.bump_viewport_render_generation();
        }
    }

    fn adjust_active_zoom(&mut self, delta_pct: f32) {
        let changed = if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let base = match tab.zoom_mode {
                ZoomMode::Custom(pct) => pct,
                ZoomMode::FitWidth | ZoomMode::FitPage => tab.effective_zoom_pct,
            };
            let next = (base + delta_pct).clamp(25.0, 500.0);
            let zoom_changed = tab.zoom_mode != ZoomMode::Custom(next)
                || (tab.effective_zoom_pct - next).abs() >= 0.01;
            tab.zoom_mode = ZoomMode::Custom(next);
            tab.effective_zoom_pct = next;
            zoom_changed
        } else {
            false
        };
        if changed {
            self.worker.bump_viewport_render_generation();
        }
    }

    fn apply_chrome_actions(&mut self, ctx: &egui::Context, actions: Vec<ChromeAction>) {
        for act in actions {
            match act {
                ChromeAction::OpenFileDialog => self.open_file_dialog(),
                ChromeAction::OpenPrint => self.open_print_modal(),
                ChromeAction::SelectTab(i) => {
                    if i < self.tabs.len() && self.active_tab != i {
                        self.active_tab = i;
                        self.invalidate_background();
                    }
                }
                ChromeAction::CloseTab(i) => self.close_tab(i),
                ChromeAction::ToggleSidebar => self.sidebar_open = !self.sidebar_open,
                ChromeAction::ToggleSearch => {
                    if self.tabs.get(self.active_tab).is_some_and(|tab| tab.search.open) {
                        self.close_search();
                    } else if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.search.open = true;
                        tab.search.focus_requested = true;
                    }
                }
                ChromeAction::ToggleDualSpread => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.layout = if tab.layout == LayoutMode::DualSpread {
                            LayoutMode::Continuous
                        } else {
                            LayoutMode::DualSpread
                        };
                    }
                }
                ChromeAction::ToggleInk => {
                    let dark = self.paper_is_dark();
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.ink.toggle(dark);
                        tab.selection = None;
                    }
                }
                ChromeAction::Ink(events) => self.apply_ink_events(events),
                ChromeAction::ToggleBrandCollapsed => {
                    self.interface.brand_collapsed = !self.interface.brand_collapsed;
                    self.mark_global_preferences_dirty();
                }
                ChromeAction::ToggleCoverPage => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.cover_page = !tab.cover_page;
                    }
                }
                ChromeAction::SetLayout(layout) => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.layout = layout;
                        tab.jump_to_page(tab.current_page);
                    }
                }
                ChromeAction::TogglePointerTool => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.pointer_tool = match tab.pointer_tool {
                            PointerTool::SelectText => PointerTool::HandPan,
                            PointerTool::HandPan => PointerTool::SelectText,
                        };
                    }
                }
                ChromeAction::ToggleFocusRuler => {
                    self.focus_ruler_enabled = !self.focus_ruler_enabled;
                }
                ChromeAction::ToggleFocusPopover => {
                    self.focus_popover_open = !self.focus_popover_open;
                    if self.focus_popover_open {
                        self.more_tools_popover_open = false;
                        if self.focus_flight.is_flying() && !self.focus_timer.is_active() {
                            self.focus_popover_mode = FocusModeChoice::Flight;
                        } else if self.focus_timer.is_active() {
                            self.focus_popover_mode = FocusModeChoice::Pomodoro;
                        }
                    }
                }
                ChromeAction::ToggleMoreToolsPopover => {
                    self.more_tools_popover_open = !self.more_tools_popover_open;
                    if self.more_tools_popover_open {
                        self.focus_popover_open = false;
                    }
                }
                ChromeAction::StartFocusPomodoro => {
                    if self.focus_flight.pause_active_flight() {
                        self.push_toast(
                            crate::i18n::tr(
                                "已暂停专注飞行，番茄钟已开始",
                                "Focus Flight paused for Pomodoro",
                            ),
                            false,
                        );
                    }
                    self.focus_timer.start();
                }
                ChromeAction::PauseFocusPomodoro => {
                    self.focus_timer.pause();
                }
                ChromeAction::HideFocusPomodoro => {
                    self.focus_timer.visible = false;
                    self.focus_timer.pause();
                }
                ChromeAction::OpenFocusFlight => {
                    self.focus_flight.open_boarding();
                }
                ChromeAction::ToggleFlightPause => {
                    if self.focus_flight.is_running() {
                        self.focus_flight.pause_active_flight();
                    } else if self.focus_flight.resume_active_flight()
                        && self.focus_timer.pause()
                    {
                        self.push_toast(
                            crate::i18n::tr(
                                "已暂停番茄钟，继续专注飞行",
                                "Pomodoro paused for Focus Flight",
                            ),
                            false,
                        );
                    }
                }
                ChromeAction::OpenPet => self.garden.visit(),
                ChromeAction::ToggleToolkit => {
                    self.toolkit_modal.open = !self.toolkit_modal.open;
                }
                ChromeAction::ToggleAppearance => {
                    self.appearance_open = !self.appearance_open;
                }
                ChromeAction::ToggleFullscreen => {
                    self.fullscreen = !self.fullscreen;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
                }
                ChromeAction::PrevPage => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.step_page(-1);
                    }
                }
                ChromeAction::NextPage => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.step_page(1);
                    }
                }
                ChromeAction::JumpToPage(p) => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.jump_to_page(p);
                    }
                }
                ChromeAction::ZoomIn => self.adjust_active_zoom(15.0),
                ChromeAction::ZoomOut => self.adjust_active_zoom(-15.0),
                ChromeAction::SetZoomMode(mode) => {
                    let changed = if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        let zoom_changed = tab.zoom_mode != mode;
                        tab.zoom_mode = mode;
                        if let ZoomMode::Custom(p) = mode {
                            tab.effective_zoom_pct = p;
                        }
                        zoom_changed
                    } else {
                        false
                    };
                    if changed {
                        self.worker.bump_viewport_render_generation();
                    }
                }
                ChromeAction::RotateCw => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.rotation = tab.rotation.rotate_cw();
                        self.invalidate_renders();
                    }
                }
                ChromeAction::ToggleBookmark => self.toggle_bookmark_current_page(),
            }
        }
    }

    fn apply_appearance_actions(&mut self, actions: Vec<AppearanceAction>) {
        for act in actions {
            match act {
                AppearanceAction::Close => self.appearance_open = false,
                AppearanceAction::BackgroundChanged => {
                    self.sync_default_appearance_from_active();
                    self.invalidate_background();
                    self.mark_active_tab_memory_dirty();
                    self.mark_global_preferences_dirty();
                }
                AppearanceAction::ThemeChanged => {
                    self.sync_default_appearance_from_active();
                    self.invalidate_renders();
                    self.mark_active_tab_memory_dirty();
                    self.mark_global_preferences_dirty();
                }
                AppearanceAction::InterfaceChanged => {
                    crate::i18n::set_lang(self.interface.language);
                    self.mark_global_preferences_dirty();
                }
                AppearanceAction::PickCustomBgImage => {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title(crate::i18n::tr(
                            "选择本地背景图片",
                            "Choose a background image",
                        ))
                        .add_filter(
                            crate::i18n::tr("图片文件", "Image files"),
                            &["png", "jpg", "jpeg", "webp"],
                        )
                        .pick_file()
                    {
                        self.load_custom_background_image(&path);
                    }
                }
                AppearanceAction::ClearCustomBgImage => {
                    let rev = self.next_custom_bg_rev;
                    self.next_custom_bg_rev = self.next_custom_bg_rev.wrapping_add(1);
                    let appearance = self.active_appearance_mut();
                    appearance.custom_bg_image = None;
                    appearance.custom_bg_path = None;
                    appearance.custom_bg_rev = rev;
                    if appearance.background_id.is_none() {
                        appearance.background_id = Some(BACKGROUNDS[0].id.to_string());
                    }
                    self.sync_default_appearance_from_active();
                    self.invalidate_background();
                    self.mark_active_tab_memory_dirty();
                    self.mark_global_preferences_dirty();
                }
                AppearanceAction::ResetAll => {
                    self.active_appearance_mut().reset_to_defaults();
                    self.sync_default_appearance_from_active();
                    self.invalidate_background();
                    self.invalidate_renders();
                    self.mark_active_tab_memory_dirty();
                    self.mark_global_preferences_dirty();
                    self.push_toast(
                        crate::i18n::tr(
                            "已恢复默认阅读外观",
                            "Reading appearance reset to defaults",
                        ),
                        false,
                    );
                }
                AppearanceAction::ApplyRecommendedPair { bg_id, ink_id } => {
                    let appearance = self.active_appearance_mut();
                    appearance.custom_bg_image = None;
                    appearance.custom_bg_path = None;
                    appearance.background_id = Some(bg_id);
                    if let Ok(resolved) = resolve_paper_ink(Some(&ink_id), None, None) {
                        appearance.paper_ink = resolved;
                    }
                    self.sync_default_appearance_from_active();
                    self.invalidate_background();
                    self.invalidate_renders();
                    self.mark_active_tab_memory_dirty();
                    self.mark_global_preferences_dirty();
                }
            }
        }
    }

    fn apply_sidebar_actions(&mut self, actions: Vec<SidebarAction>) {
        for act in actions {
            match act {
                SidebarAction::Close => self.sidebar_open = false,
                SidebarAction::JumpToPage(p) => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.jump_to_page(p);
                    }
                }
                SidebarAction::ToggleBookmarkCurrentPage => self.toggle_bookmark_current_page(),
                SidebarAction::RemoveBookmark(id) => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        let key = tab.doc.doc_key().to_string();
                        if let Some(pos) = tab.annotations.bookmarks.iter().position(|b| b.id == id)
                        {
                            let removed_entry = tab.annotations.bookmarks.remove(pos);
                            let ok = self.execute_annotation_op(
                                PendingAnnotationOp::RemoveBookmark {
                                    doc_key: key.clone(),
                                    bookmark_id: id,
                                },
                            );
                            self.push_annotation_undo(
                                key,
                                DeletedAnnotation::Bookmark(removed_entry),
                            );
                            if ok && self.focus_flight.log.sound.reading {
                                self.sound.play(crate::sound::Cue::Bookmark);
                            }
                        }
                    }
                }
                SidebarAction::AddPageNote { page, content } => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        let key = tab.doc.doc_key().to_string();
                        let now = now_iso8601();
                        let entry = PageNoteEntry {
                            id: yejian_core::new_annotation_id(),
                            doc_key: key.clone(),
                            page: page.max(1),
                            anchor: None,
                            content,
                            created_at: now.clone(),
                            updated_at: now,
                        };
                        tab.annotations.notes.push(entry.clone());
                        if self.execute_annotation_op(PendingAnnotationOp::SaveNote {
                            doc_key: key,
                            entry,
                        }) {
                            self.push_toast(
                                crate::trf!("已保存第 {page} 页笔记", "Saved note on page {page}"),
                                false,
                            );
                        }
                    }
                }
                SidebarAction::UpdatePageNote { note_id, content } => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        let key = tab.doc.doc_key().to_string();
                        if let Some(item) =
                            tab.annotations.notes.iter_mut().find(|n| n.id == note_id)
                        {
                            item.content = content.clone();
                            item.updated_at = now_iso8601();
                        }
                        self.execute_annotation_op(PendingAnnotationOp::UpdateNote {
                            doc_key: key,
                            note_id,
                            content,
                        });
                    }
                }
                SidebarAction::RemovePageNote(note_id) => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        let key = tab.doc.doc_key().to_string();
                        if let Some(pos) = tab.annotations.notes.iter().position(|n| n.id == note_id)
                        {
                            let removed_entry = tab.annotations.notes.remove(pos);
                            self.execute_annotation_op(PendingAnnotationOp::RemoveNote {
                                doc_key: key.clone(),
                                note_id,
                            });
                            self.push_annotation_undo(
                                key,
                                DeletedAnnotation::PageNote(removed_entry),
                            );
                        }
                    }
                }
                SidebarAction::UpdateHighlightNote { highlight_id, note } => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        let key = tab.doc.doc_key().to_string();
                        if let Some(item) = tab
                            .annotations
                            .highlights
                            .iter_mut()
                            .find(|h| h.id == highlight_id)
                        {
                            item.note = note.clone();
                            item.updated_at = now_iso8601();
                        }
                        self.execute_annotation_op(PendingAnnotationOp::UpdateHighlightNote {
                            doc_key: key,
                            highlight_id,
                            note,
                        });
                    }
                }
                SidebarAction::RemoveHighlight(hl_id) => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        let key = tab.doc.doc_key().to_string();
                        if let Some(pos) =
                            tab.annotations.highlights.iter().position(|h| h.id == hl_id)
                        {
                            let removed_entry = tab.annotations.highlights.remove(pos);
                            self.execute_annotation_op(PendingAnnotationOp::RemoveHighlight {
                                doc_key: key.clone(),
                                highlight_id: hl_id,
                            });
                            self.push_annotation_undo(
                                key,
                                DeletedAnnotation::Highlight(removed_entry),
                            );
                        }
                    }
                }
                SidebarAction::ExportMarkdownNotes => self.export_active_notes_markdown(),
            }
        }
    }

    /// Whether the current paper ink has dark paper (handwriting then defaults to white ink).
    fn paper_is_dark(&self) -> bool {
        let p = self.active_appearance().paper_ink.paper.rgb.as_array();
        0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * (p[2] as f32) < 110.0
    }

    /// Save, erase, undo, redo, or clear handwriting on the active tab.
    fn apply_ink_events(&mut self, events: Vec<crate::ink::InkEvent>) {
        use crate::ink::InkEvent;
        let Some(key) = self
            .tabs
            .get(self.active_tab)
            .map(|t| t.doc.doc_key().to_string())
        else {
            return;
        };
        let mut ops_to_persist = Vec::new();
        {
            let Some(tab) = self.tabs.get_mut(self.active_tab) else {
                return;
            };
            let mut ink_changed = false;
            for ev in events {
                match ev {
                    InkEvent::Finished(stroke) => {
                        tab.annotations.ink.push(stroke.clone());
                        tab.ink_history.record_add(stroke.clone());
                        ink_changed = true;
                        ops_to_persist.push(PendingAnnotationOp::AddInk {
                            doc_key: key.clone(),
                            stroke,
                        });
                    }
                    InkEvent::Erase(ids) => {
                        let removed = remove_strokes_by_ids(&mut tab.annotations.ink, &ids);
                        if let Some((_, first)) = removed.first() {
                            let page = first.page;
                            let removed_ids: Vec<String> =
                                removed.iter().map(|(_, s)| s.id.clone()).collect();
                            tab.ink_history.record_erase(page, removed);
                            ink_changed = true;
                            ops_to_persist.push(PendingAnnotationOp::RemoveInk {
                                doc_key: key.clone(),
                                ids: removed_ids,
                            });
                        }
                    }
                    InkEvent::Undo => {
                        let page = tab.current_page;
                        if let Some(delta) =
                            tab.ink_history.undo_page(page, &mut tab.annotations.ink)
                        {
                            ink_changed = true;
                            if !delta.added.is_empty() {
                                ops_to_persist.push(PendingAnnotationOp::AddInkBatch {
                                    doc_key: key.clone(),
                                    strokes: delta.added,
                                });
                            }
                            if !delta.removed_ids.is_empty() {
                                ops_to_persist.push(PendingAnnotationOp::RemoveInk {
                                    doc_key: key.clone(),
                                    ids: delta.removed_ids,
                                });
                            }
                        }
                    }
                    InkEvent::Redo => {
                        let page = tab.current_page;
                        if let Some(delta) =
                            tab.ink_history.redo_page(page, &mut tab.annotations.ink)
                        {
                            ink_changed = true;
                            if !delta.added.is_empty() {
                                ops_to_persist.push(PendingAnnotationOp::AddInkBatch {
                                    doc_key: key.clone(),
                                    strokes: delta.added,
                                });
                            }
                            if !delta.removed_ids.is_empty() {
                                ops_to_persist.push(PendingAnnotationOp::RemoveInk {
                                    doc_key: key.clone(),
                                    ids: delta.removed_ids,
                                });
                            }
                        }
                    }
                    InkEvent::RequestClearPage => {
                        let page = tab.current_page;
                        let count = tab
                            .annotations
                            .ink
                            .iter()
                            .filter(|s| s.page == page)
                            .count();
                        if count > 0 {
                            tab.ink.confirm_clear_page = Some((page, count));
                        }
                    }
                    InkEvent::ClearPage(page) => {
                        let removed = clear_strokes_on_page(&mut tab.annotations.ink, page);
                        if !removed.is_empty() {
                            let ids: Vec<String> =
                                removed.iter().map(|(_, s)| s.id.clone()).collect();
                            tab.ink_history.record_clear_page(page, removed);
                            ink_changed = true;
                            ops_to_persist.push(PendingAnnotationOp::RemoveInk {
                                doc_key: key.clone(),
                                ids,
                            });
                        }
                    }
                    InkEvent::Close => {
                        tab.ink.mode = crate::ink::InkMode::Off;
                        tab.ink.live = None;
                        tab.ink.confirm_clear_page = None;
                    }
                }
            }
            if ink_changed {
                tab.ink_index.invalidate();
            }
        }
        for op in ops_to_persist {
            self.execute_annotation_op(op);
        }
    }

    fn apply_viewport_actions(&mut self, ctx: &egui::Context, actions: Vec<ViewportAction>) {
        for act in actions {
            match act {
                ViewportAction::Ink(events) => self.apply_ink_events(events),
                ViewportAction::JumpToPage(p) => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.jump_to_page(p);
                    }
                }
                ViewportAction::OpenUrl(url) => {
                    if let Some(safe_url) = sanitize_pdf_link_uri(&url) {
                        ctx.open_url(egui::OpenUrl::new_tab(safe_url));
                    } else {
                        self.push_toast(
                            crate::i18n::tr(
                                "已拦截不安全的链接协议（仅允许 http/https/mailto）",
                                "Blocked unsafe link scheme (only http/https/mailto allowed)",
                            ),
                            true,
                        );
                    }
                }
                ViewportAction::CopyText(txt) => {
                    ctx.copy_text(txt);
                    self.push_toast(
                        crate::i18n::tr("已复制选中文本", "Copied selected text"),
                        false,
                    );
                }
                ViewportAction::AddHighlight {
                    page,
                    color,
                    quote,
                    rects,
                } => {
                    self.add_highlight_to_active_tab(page, color, quote, rects);
                }
                ViewportAction::StartNoteForQuote { page, quote } => {
                    self.sidebar_open = true;
                    self.sidebar_tab = SidebarTab::Bookmarks;
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.current_page = page;
                        tab.new_note_draft = format!("「{quote}」\n");
                    }
                }
                ViewportAction::ZoomBy { factor, anchor } => {
                    self.zoom_active_by(factor, anchor);
                }
                ViewportAction::RetryPageRender { doc_id, page } => {
                    self.page_cache
                        .retain(|k, _| !(k.doc_id == doc_id && k.page == page));
                    self.tile_cache
                        .retain(|k, _| !(k.doc_id == doc_id && k.page == page));
                    ctx.request_repaint();
                }
            }
        }
    }

    fn add_highlight_to_active_tab(
        &mut self,
        page: u32,
        color: HighlightColor,
        quote: String,
        rects: Vec<NormRect>,
    ) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let key = tab.doc.doc_key().to_string();
            let now = now_iso8601();
            let entry = HighlightEntry {
                id: yejian_core::new_annotation_id(),
                doc_key: key.clone(),
                page: page.max(1),
                color,
                quote,
                note: None,
                rects,
                created_at: now.clone(),
                updated_at: now,
            };
            tab.annotations.highlights.push(entry.clone());
            if self.execute_annotation_op(PendingAnnotationOp::SaveHighlight {
                doc_key: key,
                entry,
            }) {
                self.push_toast(
                    crate::trf!(
                        "已添加{}高亮",
                        "Added {} highlight",
                        crate::i18n::highlight_label(color)
                    ),
                    false,
                );
            }
        }
    }

    fn close_search(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.search.open = false;
            tab.search.focus_requested = false;
            tab.pending_search_rect = None;
            if tab.search.searching {
                self.worker.cancel_search(tab.id);
                tab.search.clear_results();
            }
        }
    }

    fn apply_search_actions(&mut self, actions: Vec<SearchAction>) {
        for act in actions {
            let Some(tab) = self.tabs.get_mut(self.active_tab) else { return };
            let len = tab.search.flat_hits.len();
            let idx = tab.search.active_hit_idx;
            match act {
                SearchAction::RunSearch => self.trigger_search_for_active_tab(),
                SearchAction::Cancel => self.worker.cancel_search(tab.id),
                SearchAction::NextHit if len > 0 => tab.jump_to_hit((idx + 1) % len),
                SearchAction::PrevHit if len > 0 => tab.jump_to_hit((idx + len - 1) % len),
                SearchAction::JumpToHit(i) => tab.jump_to_hit(i),
                SearchAction::Close => self.close_search(),
                _ => {}
            }
        }
    }

    /// Check whether all visible pages/tiles/background textures are ready, and drive `--qa-screenshot`.
    fn drive_qa_screenshot(&mut self, ctx: &egui::Context, viewport_size: egui::Vec2, ppp: f32) {
        let Some(ref mut qa) = self.qa_state else {
            return;
        };

        if qa.saved.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if qa.requested {
            ctx.request_repaint();
            return;
        }

        let timed_out = qa.started_at.elapsed() >= Duration::from_secs(25);
        let require_swatches =
            self.appearance_open && self.appearance_tab == AppearanceTab::Backgrounds;
        let require_thumbs = self.sidebar_open && self.sidebar_tab == SidebarTab::Thumbnails;

        let active_app = self
            .tabs
            .get(self.active_tab)
            .map(|t| &t.appearance)
            .unwrap_or(&self.default_appearance);
        let bg_needed = active_app.custom_bg_image.is_some() || active_app.background_id.is_some();
        let bg_ready = !bg_needed || self.bg_texture.is_some();

        let theme_sig = theme_signature(&active_app.theme_render_options());
        let page_ready = if let Some(tab) = self.tabs.get(self.active_tab) {
            let pt = tab.page_size_pt(tab.current_page);
            let (lw, _) = compute_logical_page_width(
                pt,
                tab.rotation,
                tab.zoom_mode,
                tab.layout,
                viewport_size,
            );
            let metrics = compute_physical_page_size(pt, tab.rotation, lw, ppp);
            if metrics.needs_tiling {
                !self.tile_cache.is_empty()
            } else {
                let key = PageCacheKey {
                    doc_id: tab.id,
                    page: tab.current_page,
                    phys_width: metrics.phys_w,
                    rotation: tab.rotation,
                    theme_sig,
                };
                matches!(
                    self.page_cache.peek(&key),
                    Some(PageRenderState::Ready(_) | PageRenderState::Failed { .. })
                )
            }
        } else {
            true
        };

        let swatches_ready = !require_swatches || self.bg_swatches.len() >= BACKGROUNDS.len();
        let worker_idle = !self
            .worker
            .has_pending_visual_work(require_swatches, require_thumbs);

        if (self.frame_count >= 6 && bg_ready && page_ready && swatches_ready && worker_idle)
            || timed_out
        {
            qa.settled_frames += 1;
        } else {
            qa.settled_frames = 0;
        }

        if qa.settled_frames >= 3 || timed_out {
            qa.requested = true;
            let save_path = qa.output_path.clone();
            let saved_flag = Arc::clone(&qa.saved);
            let ctx_clone = ctx.clone();
            let backend = qa.backend_name;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img: Arc<ColorImage>| {
                    let [w, h] = img.resolution();
                    let rgba: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
                    if let Some(parent) = save_path.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    match RgbaImage::from_raw(w as u32, h as u32, rgba) {
                        Some(buf) => match buf.save(&save_path) {
                            Ok(()) => {
                                eprintln!(
                                    "[yejian-qa] saved Retina screenshot {}x{} px (pixels_per_point={:.2}, backend={}) -> {}",
                                    w,
                                    h,
                                    ppp,
                                    backend,
                                    save_path.display()
                                );
                            }
                            Err(e) => {
                                eprintln!("[yejian-qa] ERROR saving screenshot: {e}");
                            }
                        },
                        None => {
                            eprintln!("[yejian-qa] ERROR constructing RGBA buffer {}x{}", w, h);
                        }
                    }
                    saved_flag.store(true, Ordering::SeqCst);
                    // The GPU callback can finish after this window was covered.
                    // Do not rely on another visible UI pass to close QA mode.
                    ctx_clone.send_viewport_cmd(egui::ViewportCommand::Close);
                    ctx_clone.request_repaint();
                }),
            ));
        } else {
            ctx.request_repaint();
        }
    }
}

impl eframe::App for YejianDesktopApp {
    // eframe also calls logic when a minimized window or background tab isn't painted.
    // Drive clocks from elapsed time and stop the cabin bed even if no UI pass follows.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.qa_state.as_ref().is_some_and(|qa| qa.saved.load(Ordering::SeqCst)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // Pause a multi-file request until the current password dialog is resolved.
        #[cfg(target_os = "macos")]
        if self.password_modal.is_none()
            && let Some(path) = self.finder.as_ref().and_then(|f| f.next_path())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.open_pdf_path(&path, None, false);
            while self.password_modal.is_none()
                && let Some(path) = self.finder.as_ref().and_then(|f| f.next_path())
            {
                self.open_pdf_path(&path, None, false);
            }
        }

        if self.focus_timer.visible {
            let cycles = self.focus_timer.completed_cycles;
            self.focus_timer.tick();
            if self.focus_timer.completed_cycles > cycles {
                self.sound.play(crate::sound::Cue::Timer);
                let seconds = self.focus_timer.pomodoro_target_secs;
                self.garden.focused(ctx, seconds);
                self.push_toast(
                    crate::i18n::tr(
                        "专注结束，休息片刻吧",
                        "Session complete. Time for a break.",
                    ),
                    false,
                );
            }
            if self.focus_timer.running && !self.qa_mode {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }
        if self.focus_flight.is_flying() {
            if let Some(rec) = self.focus_flight.tick(current_unix_secs_f64()) {
                self.garden.focused(ctx, rec.actual_secs);
                if !self.qa_mode {
                    let _ = self.flight_store.save_state(&self.focus_flight.log);
                }
                let city = find_airport(&rec.to_iata)
                    .map(|a| {
                        if crate::i18n::is_en() {
                            a.city_en
                        } else {
                            a.city_zh
                        }
                    })
                    .unwrap_or(rec.to_iata.as_str());
                self.push_toast(
                    crate::trf!(
                        "安全降落：{city} ({}) · +{:.0} km",
                        "Landed in {city} ({}) · +{:.0} km",
                        rec.to_iata,
                        rec.distance_km
                    ),
                    false,
                );
            }
            if self.focus_flight.is_running() && !self.qa_mode {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }
        self.focus_flight.sync_sound(&mut self.sound);
        self.flush_due_persistence(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let target_scale = crate::state::clamp_ui_scale(self.interface.ui_scale);
        if (ctx.zoom_factor() - target_scale).abs() > 1e-4 {
            ctx.set_zoom_factor(target_scale);
        }
        let previous = self
            .tabs
            .get(self.active_tab)
            .map(|tab| (tab.id, tab.current_page));
        self.frame_count += 1;
        let ppp = ctx.pixels_per_point();

        self.drain_worker_events(&ctx);

        if let Some(t) = &self.toast
            && t.kind != ToastKind::Loading
            && t.created_at.elapsed() >= Duration::from_secs(4)
        {
            self.toast = None;
        }

        let palette = self.current_palette();
        if self.last_palette_dark != Some(palette.is_dark) {
            apply_palette_to_context(&ctx, &palette);
            self.last_palette_dark = Some(palette.is_dark);
        }

        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for f in dropped {
            self.open_pdf_path(f.path(), None, false);
        }

        if self.password_modal.is_some()
            || self.focus_flight.open
            || !self.garden.handles_keyboard(&ctx)
        {
            self.handle_keyboard_shortcuts(&ctx);
        }

        if self.appearance_open && self.appearance_tab == AppearanceTab::Backgrounds {
            self.ensure_bg_swatches_queued();
        }

        // Scene backdrop across the whole window: every glass surface floats over it.
        let screen = ctx.content_rect();
        let bg_fallback = self
            .active_appearance()
            .active_preset()
            .map(|p| hex_to_color32(p.base_color))
            .unwrap_or(if palette.is_dark {
                Color32::from_rgb(18, 20, 26)
            } else {
                Color32::from_rgb(238, 236, 232)
            });
        self.ensure_background_texture(screen.size(), ppp);
        ui.painter()
            .rect_filled(screen, CornerRadius::ZERO, bg_fallback);
        if let Some(tex) = &self.bg_texture {
            ui.painter().image(
                tex.id(),
                screen,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        glass::set_backdrop(
            &ctx,
            match (&self.bg_texture, &self.bg_frost_texture) {
                (Some(_), Some(frost)) => Some(glass::Backdrop {
                    frost: frost.id(),
                    screen,
                }),
                _ => None,
            },
        );

        let pointer_near_top = ctx
            .pointer_hover_pos()
            .is_some_and(|p| p.y <= TOP_BAR_HEIGHT);
        let show_top = !self.fullscreen || pointer_near_top;
        let top_bar_h = if show_top { TOP_BAR_HEIGHT } else { 0.0 };

        if show_top {
            // Reserve the strip; the capsules themselves are drawn later as an overlay so their
            // shadows fall over the reading canvas instead of being cut at the strip.
            egui::Panel::top("yejian_top_bar")
                .frame(egui::Frame::NONE)
                .show_separator_line(false)
                .resizable(false)
                .exact_size(TOP_BAR_HEIGHT)
                .show(ui, |_ui| {});
        }

        let top_gap: i8 = if show_top { 2 } else { 10 };
        if self.sidebar_open && !self.tabs.is_empty() {
            let left_frame = egui::Frame::new().inner_margin(panel_margin(true, top_gap));
            let theme_opts = self.active_appearance().theme_render_options();
            let mut sidebar_actions = Vec::new();
            egui::Panel::left("yejian_left_sidebar")
                .frame(left_frame)
                .show_separator_line(false)
                .default_size(276.0)
                .min_size(236.0)
                .max_size(360.0)
                .show(ui, |ui| {
                    paint_panel_glass(ui, &palette);
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        sidebar_actions = show_sidebar_drawer(
                            ui,
                            tab,
                            &mut self.sidebar_tab,
                            &mut self.thumb_cache,
                            &mut self.worker,
                            &theme_opts,
                            &mut self.outline_expanded,
                            &palette,
                        );
                    }
                });
            self.apply_sidebar_actions(sidebar_actions);
        }

        let mut right_panel_width = 0.0f32;
        if self.appearance_open {
            let right_frame = egui::Frame::new().inner_margin(panel_margin(false, top_gap));
            let backend_name = self.engine.backend_name();
            let (tiled_active, phys_px) = self
                .tabs
                .get(self.active_tab)
                .map(|t| (t.tiled_mode_active, t.last_page_phys_px))
                .unwrap_or((false, [0, 0]));
            let screen_w = ctx.content_rect().width();
            let max_w = (screen_w - 24.0).clamp(240.0, 392.0);
            let default_w = 348.0_f32.min(max_w);
            let min_w = 320.0_f32.min(max_w);
            let mut app_actions = Vec::new();
            let resp = egui::Panel::right("yejian_appearance_drawer")
                .frame(right_frame)
                .show_separator_line(false)
                .default_size(default_w)
                .min_size(min_w)
                .max_size(max_w)
                .show(ui, |ui| {
                    paint_panel_glass(ui, &palette);
                    let active_appearance = self
                        .tabs
                        .get_mut(self.active_tab)
                        .map(|t| &mut t.appearance)
                        .unwrap_or(&mut self.default_appearance);
                    app_actions = show_appearance_drawer(
                        ui,
                        active_appearance,
                        &mut self.interface,
                        &mut self.appearance_tab,
                        &mut self.bg_filter,
                        &self.bg_swatches,
                        &palette,
                        backend_name,
                        ppp,
                        tiled_active,
                        phys_px,
                    );
                });
            right_panel_width = resp.response.rect.width();
            self.apply_appearance_actions(app_actions);
        }

        let mut central_viewport_rect = ctx.content_rect();
        let central_frame = egui::Frame::new().inner_margin(Margin::ZERO);
        let mut vp_actions = Vec::new();
        let mut welcome_actions = Vec::new();

        egui::CentralPanel::default()
            .frame(central_frame)
            .show(ui, |ui| {
                central_viewport_rect = ui.available_rect_before_wrap();
                if self.garden.open {
                    ui.disable();
                }

                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    let theme_opts = tab.appearance.theme_render_options();
                    let mut res = ViewportResources {
                        palette: &palette,
                        theme_opts: &theme_opts,
                        page_cache: &mut self.page_cache,
                        tile_cache: &mut self.tile_cache,
                        worker: &mut self.worker,
                        focus_ruler_enabled: self.focus_ruler_enabled,
                        focus_ruler_y: &mut self.focus_ruler_y,
                        max_texture_dim: self.max_texture_dim,
                    };
                    vp_actions = show_pdf_viewport(ui, tab, &mut res);
                } else {
                    welcome_actions = show_welcome_shelf(
                        ui,
                        &self.recent_books,
                        &self.recent_memories,
                        &palette,
                    );
                }
            });

        if !self.tabs.is_empty() {
            paint_scroll_edge_fades(
                &ctx,
                central_viewport_rect,
                self.bg_texture.as_ref(),
                bg_fallback,
            );
        }

        if show_top {
            let search_open = self
                .tabs
                .get(self.active_tab)
                .is_some_and(|t| t.search.open);
            let mut chrome_actions = Vec::new();
            let mut anchors = TopBarAnchors::default();
            egui::Area::new(egui::Id::unique("yejian_top_bar_overlay"))
                .fixed_pos(screen.min)
                .order(egui::Order::Middle)
                .show(&ctx, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin {
                            left: 12,
                            right: 12,
                            top: 8,
                            bottom: 6,
                        })
                        .show(ui, |ui| {
                            ui.set_width(screen.width() - 24.0);
                            ui.set_height(TOP_BAR_HEIGHT - 14.0);
                            let (acts, bar_anchors) = show_top_bar(
                                ui,
                                &self.tabs,
                                self.active_tab,
                                self.sidebar_open,
                                self.appearance_open,
                                search_open,
                                self.focus_ruler_enabled,
                                self.focus_timer.visible,
                                self.focus_timer.is_active(),
                                self.focus_flight.open,
                                self.focus_flight.is_flying(),
                                self.focus_popover_open,
                                self.more_tools_popover_open,
                                self.toolkit_modal.open,
                                self.fullscreen,
                                self.interface.script_subtitle,
                                self.interface.brand_collapsed,
                                &palette,
                            );
                            chrome_actions = acts;
                            anchors = bar_anchors;
                        });
                });
            self.top_bar_anchors = anchors;
            self.apply_chrome_actions(&ctx, chrome_actions);
        }

        let has_doc = !self.tabs.is_empty();
        let is_dual_spread = self
            .tabs
            .get(self.active_tab)
            .is_some_and(|t| t.layout == LayoutMode::DualSpread);
        let focus_pop_actions = show_focus_popover(
            &ctx,
            &mut self.focus_popover_open,
            &mut self.focus_popover_mode,
            self.top_bar_anchors.focus_btn,
            has_doc,
            &self.focus_timer,
            &self.focus_flight,
            &palette,
        );
        self.apply_chrome_actions(&ctx, focus_pop_actions);

        let more_tools_actions = show_more_tools_popover(
            &ctx,
            &mut self.more_tools_popover_open,
            self.top_bar_anchors.more_tools_btn,
            has_doc,
            self.toolkit_modal.open,
            self.focus_ruler_enabled,
            is_dual_spread,
            &palette,
        );
        self.apply_chrome_actions(&ctx, more_tools_actions);

        let prev_timer_active = self.focus_timer.is_active();
        let prev_flight_running = self.focus_flight.is_running();

        self.apply_viewport_actions(&ctx, vp_actions);
        for wa in welcome_actions {
            match wa {
                WelcomeAction::OpenFileDialog => self.open_file_dialog(),
                WelcomeAction::OpenSample => self.open_sample_pdf(),
                WelcomeAction::OpenPet => self.garden.visit(),
                WelcomeAction::OpenFlight => self.focus_flight.open_boarding(),
                WelcomeAction::OpenRecentPath(p) => self.open_pdf_path(&p, None, false),
            }
        }

        if let Some(tab) = self.tabs.get(self.active_tab) {
            paint_bottom_progress_bar(
                &ctx,
                central_viewport_rect,
                tab.current_page,
                tab.page_count(),
                &palette,
            );
            let pill_actions = show_bottom_floating_pill(
                &ctx,
                tab,
                central_viewport_rect,
                &mut self.page_jump_editing,
                &mut self.page_jump_buf,
                &mut self.page_jump_focus_requested,
                &palette,
            );
            let (timer_moved, open_flight) = show_focus_timer_hud(
                &ctx,
                &mut self.focus_timer,
                tab,
                central_viewport_rect,
                &palette,
            );
            if open_flight {
                self.focus_flight.open = true;
            }
            self.apply_chrome_actions(&ctx, pill_actions);
            if timer_moved {
                self.mark_global_preferences_dirty();
            }
        }
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let ink_actions =
                crate::panels::hud::show_ink_toolbar(&ctx, tab, central_viewport_rect, &palette);
            let confirmed_clear = crate::ink::show_clear_page_dialog(&ctx, &mut tab.ink, &palette);
            self.apply_chrome_actions(&ctx, ink_actions);
            if let Some(page) = confirmed_clear {
                self.apply_ink_events(vec![crate::ink::InkEvent::ClearPage(page)]);
            }
        }

        show_flight_mini_hud(
            &ctx,
            &mut self.focus_flight,
            central_viewport_rect,
            self.focus_timer.visible && !self.tabs.is_empty(),
            &palette,
        );

        let flight_doc_ctx = self.active_flight_doc_ctx();
        let flight_actions =
            show_focus_flight_modal(&ctx, &mut self.focus_flight, &flight_doc_ctx, &palette);
        self.apply_flight_actions(flight_actions);
        match reconcile_focus_timers(
            &mut self.focus_timer,
            &mut self.focus_flight,
            prev_timer_active,
            prev_flight_running,
        ) {
            FocusHandoff::None => {}
            FocusHandoff::PausedTimerForFlight => {
                self.push_toast(
                    crate::i18n::tr(
                        "已暂停番茄钟，专注飞行已开始",
                        "Pomodoro paused for Focus Flight",
                    ),
                    false,
                );
            }
            FocusHandoff::PausedFlightForTimer => {
                self.push_toast(
                    crate::i18n::tr(
                        "已暂停专注飞行，番茄钟已开始",
                        "Focus Flight paused for Pomodoro",
                    ),
                    false,
                );
            }
        }
        self.focus_flight.sync_sound(&mut self.sound);
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let search_actions = show_floating_search_bar(
                &ctx,
                &mut tab.search,
                right_panel_width,
                top_bar_h,
                &palette,
            );
            self.apply_search_actions(search_actions);
        }

        if self.focus_flight.is_flying()
            && let Some(tab) = self.tabs.get(self.active_tab)
        {
            self.focus_flight.note_page_visit(tab.current_page);
        }
        if self.focus_flight.log.sound.reading
            && let (Some((id, page)), Some(tab)) = (previous, self.tabs.get(self.active_tab))
            && id == tab.id
            && page != tab.current_page
        {
            self.sound.play(crate::sound::Cue::Page);
        }

        let toolkit_busy = self.worker.is_toolkit_busy();
        let active_tab = self.tabs.get(self.active_tab);
        let active_appearance = active_tab
            .map(|t| &t.appearance)
            .unwrap_or(&self.default_appearance);
        let toolkit_actions = show_toolkit_modal(
            &ctx,
            &mut self.toolkit_modal,
            active_tab,
            active_appearance,
            toolkit_busy,
            &palette,
        );
        for ta in toolkit_actions {
            match ta {
                ToolkitUiAction::Close => {}
                ToolkitUiAction::Submit(req) => {
                    let req_id = self.next_toolkit_req_id;
                    self.next_toolkit_req_id += 1;
                    self.toolkit_modal.last_request_id = req_id;
                    self.toolkit_modal.progress = None;
                    self.toolkit_modal.cancelling = false;
                    self.toolkit_modal.last_outcome = None;
                    self.worker.submit_toolkit(req_id, req);
                }
                ToolkitUiAction::OpenOutput(path) => {
                    self.open_pdf_path(&path, None, false);
                    self.toolkit_modal.open = false;
                }
                ToolkitUiAction::RevealPath(path) => {
                    if let Err(err) = reveal_path_in_file_manager(&path) {
                        let msg = match err {
                            RevealPathError::NotFound => crate::i18n::tr(
                                "找不到目标文件或目录，可能已被移动或删除。",
                                "Target file or folder no longer exists.",
                            ),
                            RevealPathError::LaunchFailed => crate::i18n::tr(
                                "无法打开系统文件管理器，请手动前往该目录查看。",
                                "Could not open the system file manager.",
                            ),
                        };
                        self.push_toast(msg.to_string(), true);
                    }
                }
                ToolkitUiAction::CopyPath(path) => {
                    ctx.copy_text(path.display().to_string());
                    self.push_toast(
                        crate::i18n::tr("已复制路径到剪贴板", "Path copied to clipboard")
                            .to_string(),
                        false,
                    );
                }
                ToolkitUiAction::Cancel => {
                    if self.worker.is_toolkit_busy() && !self.toolkit_modal.cancelling {
                        self.toolkit_modal.cancelling = true;
                        self.worker.cancel_toolkit(self.toolkit_modal.last_request_id);
                    }
                }
            }
        }

        if self.print_modal.open
            && let Some(tab) = self.tabs.get(self.active_tab)
        {
            let theme_opts = tab.appearance.theme_render_options();
            let doc_ctx = PrintDocContext {
                doc_instance_id: tab.doc.instance_id(),
                title: &tab.doc.title(),
                current_page: tab.current_page,
                total_pages: tab.page_count(),
                rotation: tab.rotation,
                theme_sig: theme_signature(&theme_opts),
                highlight_count: tab.annotations.highlights.len(),
                ink_count: tab.annotations.ink.len(),
            };
            let print_actions =
                show_print_modal(&ctx, &mut self.print_modal, &doc_ctx, &palette);
            for pa in print_actions {
                match pa {
                    PrintModalAction::Close => {}
                    PrintModalAction::PrintNow(opts) => self.start_desktop_print(opts),
                    PrintModalAction::SaveAsPdf(opts) => self.start_save_print_pdf(opts),
                    PrintModalAction::CancelJob => self.cancel_active_print_job(),
                    PrintModalAction::RefreshPreview(req) => {
                        if let Some(t) = self.tabs.get(self.active_tab) {
                            let req_id = self.next_print_req_id;
                            self.next_print_req_id += 1;
                            self.active_print_preview_req_id = req_id;
                            let theme = if req.color_mode
                                == yejian_core::PrintColorMode::CurrentTheme
                            {
                                Some(t.appearance.theme_render_options())
                            } else {
                                None
                            };
                            let anns = if req.include_annotations {
                                Some(t.annotations.clone())
                            } else {
                                None
                            };
                            self.worker.submit_print_preview(
                                req_id,
                                req.key,
                                t.doc.clone(),
                                req.page,
                                req.color_mode,
                                theme,
                                anns,
                                req.include_annotations,
                                req.rotation,
                            );
                        }
                    }
                }
            }
        }

        if let Some(mut modal) = self.password_modal.take() {
            let act = show_password_modal(&ctx, &mut modal, &palette);
            match act {
                Some(PasswordModalAction::Submit { path, password }) => {
                    self.open_pdf_path(&path, Some(&password), false);
                }
                Some(PasswordModalAction::Cancel) => {
                    self.password_modal = None;
                }
                None => {
                    self.password_modal = Some(modal);
                }
            }
        }

        let pages = self.tabs.get(self.active_tab).map(|tab| {
            let total = tab.page_count();
            let (first, right) = if tab.layout == LayoutMode::DualSpread {
                crate::viewport::spread_for_page(tab.current_page, total, tab.cover_page)
            } else {
                (tab.current_page, None)
            };
            crate::pet::OpenPages {
                key: yejian_core::pet::book_key(tab.doc.file_name(), total),
                first,
                last: right.unwrap_or(first),
                total,
            }
        });
        self.garden.reading(&ctx, pages);
        if self.password_modal.is_none()
            && !self.toolkit_modal.open
            && !self.print_modal.open
            && !self.focus_flight.open
        {
            let allow_buddy = !self.fullscreen
                && !self.appearance_open
                && !self.focus_flight.is_flying()
                && !self.focus_timer.is_active()
                && !self
                    .tabs
                    .get(self.active_tab)
                    .is_some_and(|t| t.ink.active() || t.selection.is_some());
            if self
                .garden
                .show(&ctx, &palette, central_viewport_rect, allow_buddy)
                && !self.qa_mode
            {
                let result = self.garden.home.save(&yejian_core::default_data_dir());
                self.garden.save_failed = result.is_err();
                if let Err(err) = result {
                    tracing::warn!("Could not save pet: {err}");
                }
            }
        }

        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let screen = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("yejian_drop_overlay"),
            ));
            painter.rect_filled(
                screen,
                CornerRadius::ZERO,
                Color32::from_rgba_premultiplied(14, 16, 22, 165),
            );
            painter.text(
                screen.center(),
                egui::Align2::CENTER_CENTER,
                crate::i18n::tr("松开鼠标即可打开", "Release to open"),
                egui::FontId::proportional(20.0),
                Color32::WHITE,
            );
        }

        if let Some(notice) = &self.storage_error {
            match show_storage_error_banner(&ctx, notice, right_panel_width, top_bar_h, &palette) {
                StorageBannerAction::Retry => self.retry_failed_annotation_ops(),
                StorageBannerAction::Dismiss => self.storage_error = None,
                StorageBannerAction::None => {}
            }
        }

        if let Some(pending) = self.pending_annotation_undos.last() {
            match show_undo_toast(&ctx, pending, right_panel_width, &palette) {
                UndoToastAction::Undo => self.undo_last_annotation_deletion(),
                UndoToastAction::Dismiss => {
                    self.pending_annotation_undos.pop();
                }
                UndoToastAction::None => {}
            }
        }

        if let Some(notice) = self.active_toast_notice() {
            show_toast_overlay(&ctx, &notice, right_panel_width, &palette);
        }

        self.flush_due_persistence(&ctx);
        self.drive_qa_screenshot(&ctx, central_viewport_rect.size(), ppp);
    }

    fn on_exit(&mut self) {
        if self.qa_mode {
            return;
        }
        // Flush all pending, queued, and in-flight annotation mutations synchronously first
        // so no edits are lost when the worker pool shuts down.
        self.flush_pending_annotations_sync();
        // Clear pending debounced flags and cancel queued background persistence jobs since
        // we flush all tabs and global preferences synchronously below before shutdown.
        let _ = self.persistence.take_all();
        self.worker.cancel_all_persistence();
        let tab_count = self.tabs.len();
        for idx in 0..tab_count {
            self.record_tab_session_and_memory(idx);
        }
        self.persist_global_preferences();
        self.focus_flight.sync_prefs_to_log();
        let _ = self.flight_store.save_state(&self.focus_flight.log);
    }
}

/// Height of the transparent toolbar strip holding the glass capsules.
pub const TOP_BAR_HEIGHT: f32 = 52.0;

/// Inner margin of a side panel: the gap around its glass card plus the card's padding.
fn panel_margin(left_side: bool, top_gap: i8) -> Margin {
    let (outer, inner, pad) = (10i8, 4i8, 12i8);
    Margin {
        left: if left_side { outer } else { inner } + pad,
        right: if left_side { inner } else { outer } + pad,
        top: top_gap + pad,
        bottom: outer + pad,
    }
}

/// Lay a frosted resting glass card under a side panel's content.
fn paint_panel_glass(ui: &egui::Ui, palette: &YejianPalette) {
    let pad = 12.0;
    let card = ui.max_rect().expand(pad);
    glass_ui::paint_resting_glass(ui, palette.glass(glass::Surface::Panel), card);
}

/// Pages dissolve into the backdrop where the viewport clips them (a scroll edge effect),
/// so no hard cut shows between the glass toolbar and the reading canvas.
fn paint_scroll_edge_fades(
    ctx: &egui::Context,
    rect: egui::Rect,
    bg_texture: Option<&TextureHandle>,
    fallback: Color32,
) {
    // Painted on the background layer after the central panel, so above the pages and
    // below every floating glass surface.
    let painter = ctx.layer_painter(egui::LayerId::background());
    let screen = ctx.content_rect();
    let size = screen.size().max(egui::vec2(1.0, 1.0));
    let uv =
        |p: egui::Pos2| egui::pos2((p.x - screen.min.x) / size.x, (p.y - screen.min.y) / size.y);
    let (tex, tint) = match bg_texture {
        Some(t) => (t.id(), Color32::WHITE),
        None => (egui::TextureId::default(), fallback),
    };
    let band = |mesh: &mut egui::Mesh, r: egui::Rect, from_top: bool| {
        let corners = [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
        ];
        let base = mesh.vertices.len() as u32;
        for (i, p) in corners.iter().enumerate() {
            let solid = (i < 2) == from_top;
            let c = if solid { tint } else { Color32::TRANSPARENT };
            mesh.vertices.push(egui::epaint::Vertex {
                pos: *p,
                uv: if bg_texture.is_some() {
                    uv(*p)
                } else {
                    egui::epaint::WHITE_UV
                },
                color: c,
            });
        }
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
    };
    let mut mesh = egui::Mesh::with_texture(tex);
    let h = 22.0f32.min(rect.height() * 0.1);
    band(
        &mut mesh,
        egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.top() + h)),
        true,
    );
    band(
        &mut mesh,
        egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - h), rect.max),
        false,
    );
    painter.add(egui::Shape::mesh(mesh));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusHandoff {
    None,
    PausedTimerForFlight,
    PausedFlightForTimer,
}

/// Ensure Pomodoro (`FocusTimerState`) and Focus Flight (`FocusFlightController`) never run
/// simultaneously. When one transitions from inactive/paused to running while the other is
/// already running, pause the previously running session cleanly.
fn reconcile_focus_timers(
    timer: &mut FocusTimerState,
    flight: &mut FocusFlightController,
    prev_timer_active: bool,
    prev_flight_running: bool,
) -> FocusHandoff {
    if !(timer.is_active() && flight.is_running()) {
        return FocusHandoff::None;
    }
    if !prev_flight_running && prev_timer_active {
        timer.pause();
        FocusHandoff::PausedTimerForFlight
    } else if !prev_timer_active && prev_flight_running {
        flight.pause_active_flight();
        FocusHandoff::PausedFlightForTimer
    } else {
        // Fallback if both became active in the same frame: prefer the newly boarded flight.
        timer.pause();
        FocusHandoff::PausedTimerForFlight
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RevealPathError {
    NotFound,
    LaunchFailed,
}

fn build_reveal_command(path: &Path) -> Result<(String, Vec<std::ffi::OsString>), RevealPathError> {
    if !path.exists() {
        return Err(RevealPathError::NotFound);
    }

    #[cfg(target_os = "macos")]
    {
        if path.is_dir() {
            Ok(("open".to_string(), vec![path.as_os_str().to_os_string()]))
        } else {
            Ok((
                "open".to_string(),
                vec![
                    std::ffi::OsString::from("-R"),
                    path.as_os_str().to_os_string(),
                ],
            ))
        }
    }

    #[cfg(target_os = "windows")]
    {
        if path.is_dir() {
            Ok((
                "explorer".to_string(),
                vec![path.as_os_str().to_os_string()],
            ))
        } else {
            let mut arg = std::ffi::OsString::from("/select,");
            arg.push(path.as_os_str());
            Ok(("explorer".to_string(), vec![arg]))
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let target = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        Ok((
            "xdg-open".to_string(),
            vec![target.as_os_str().to_os_string()],
        ))
    }
}

fn reveal_path_in_file_manager(path: &Path) -> Result<(), RevealPathError> {
    let (program, args) = build_reveal_command(path)?;
    std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|_| RevealPathError::LaunchFailed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yejian_core::UiTone;

    #[test]
    fn starting_flight_pauses_running_pomodoro() {
        let mut timer = FocusTimerState::default();
        timer.start();
        let mut flight = FocusFlightController::default();

        let prev_timer = timer.is_active();
        let prev_flight = flight.is_running();
        assert!(prev_timer);
        assert!(!prev_flight);

        assert!(flight.start_flight(&FlightDocContext::default()));
        let handoff = reconcile_focus_timers(&mut timer, &mut flight, prev_timer, prev_flight);

        assert_eq!(handoff, FocusHandoff::PausedTimerForFlight);
        assert!(!timer.is_active());
        assert!(flight.is_running());
    }

    #[test]
    fn starting_pomodoro_pauses_running_flight() {
        let mut timer = FocusTimerState::default();
        let mut flight = FocusFlightController::default();
        assert!(flight.start_flight(&FlightDocContext::default()));

        let prev_timer = timer.is_active();
        let prev_flight = flight.is_running();
        assert!(!prev_timer);
        assert!(prev_flight);

        timer.start();
        let handoff = reconcile_focus_timers(&mut timer, &mut flight, prev_timer, prev_flight);

        assert_eq!(handoff, FocusHandoff::PausedFlightForTimer);
        assert!(timer.is_active());
        assert!(!flight.is_running());
        assert!(flight.is_flying());
    }

    #[test]
    fn appearance_reset_preserves_interface_preferences() {
        let interface = InterfacePreferences {
            language: crate::i18n::Lang::En,
            ui_scale: 1.5,
            script_subtitle: false,
            brand_collapsed: true,
            ui_tone: UiTone::Dark,
            single_key_shortcuts: false,
        };
        let mut appearance = AppearanceState {
            dim_percent: 30.0,
            ..Default::default()
        };

        appearance.reset_to_defaults();

        assert_eq!(interface.language, crate::i18n::Lang::En);
        assert!(!interface.script_subtitle);
        assert!(interface.brand_collapsed);
        assert_eq!(interface.ui_tone, UiTone::Dark);
        assert!(!interface.single_key_shortcuts);
        assert_eq!(appearance.dim_percent, 0.0);
    }

    #[test]
    fn appearance_tab_includes_interface() {
        let tabs = [
            AppearanceTab::Backgrounds,
            AppearanceTab::PaperInks,
            AppearanceTab::Clarity,
            AppearanceTab::Interface,
        ];
        assert_eq!(tabs.len(), 4);
        assert_eq!(AppearanceTab::default(), AppearanceTab::PaperInks);
    }

    fn make_test_app(data_dir: &Path) -> YejianDesktopApp {
        let ctx = egui::Context::default();
        let memory_store = ReadingMemoryStore::new(data_dir);
        let annotation_store = AnnotationStore::new(data_dir);
        let stats_store = ReadingStatsStore::new(data_dir);
        let flight_store = FlightLogStore::new(data_dir);

        let mut default_appearance = AppearanceState::default();
        let mut interface = InterfacePreferences::default();
        let prefs = memory_store.get_preferences();
        if let Ok(bg_opt) = resolve_background(Some(&prefs.background)) {
            default_appearance.background_id = bg_opt.map(|b| b.id.to_string());
        }
        if let Ok(ink) = resolve_paper_ink(
            Some(&prefs.paper_ink),
            prefs.custom_paper_color.as_deref(),
            prefs.custom_ink_color.as_deref(),
        ) {
            default_appearance.paper_ink = ink;
        }
        if let Some(tone) = prefs.ui_tone {
            interface.ui_tone = tone;
        }
        if let Some(v) = prefs.single_key_shortcuts {
            interface.single_key_shortcuts = v;
        }
        if let Some(scale) = prefs.ui_scale {
            interface.ui_scale = crate::state::clamp_ui_scale(scale);
        }
        if let Some(pi) = prefs.preserve_images {
            default_appearance.preserve_images = pi;
        }
        if let Some(sda) = prefs.smart_diagram_adaptive {
            default_appearance.smart_diagram_adaptive = sda;
        }

        YejianDesktopApp {
            #[cfg(target_os = "macos")]
            finder: None,
            engine: PdfEngine::hayro_only(),
            memory_store,
            annotation_store,
            stats_store,
            flight_store,
            garden: Default::default(),
            tabs: Vec::new(),
            active_tab: 0,
            next_doc_id: 1,
            next_search_req_id: 1,
            next_toolkit_req_id: 1,
            next_print_req_id: 1,
            next_custom_bg_rev: 1,
            default_appearance,
            interface,
            appearance_open: false,
            appearance_tab: AppearanceTab::PaperInks,
            bg_filter: BgGroupFilter::All,
            sidebar_open: false,
            sidebar_tab: SidebarTab::Thumbnails,
            outline_expanded: OutlineExpandedSet::new(),
            focus_ruler_enabled: false,
            focus_ruler_y: 420.0,
            focus_timer: FocusTimerState::default(),
            focus_flight: FocusFlightController::from_log(Default::default()),
            focus_popover_open: false,
            focus_popover_mode: FocusModeChoice::default(),
            more_tools_popover_open: false,
            top_bar_anchors: TopBarAnchors::default(),
            sound: Default::default(),
            fullscreen: false,
            page_jump_editing: false,
            page_jump_buf: String::new(),
            page_jump_focus_requested: false,
            password_modal: None,
            toolkit_modal: ToolkitModalState::default(),
            print_modal: PrintModalState::default(),
            print_cancel: None,
            active_print_req_id: 0,
            active_print_preview_req_id: 0,
            toast: None,
            opening_started_at: None,
            storage_error: None,
            pending_annotation_undos: Vec::new(),
            recent_books: Vec::new(),
            recent_memories: Vec::new(),
            page_cache: LruCache::new(8),
            tile_cache: LruCache::new(8),
            thumb_cache: LruCache::new(8),
            bg_cache_key: None,
            bg_texture: None,
            bg_frost_texture: None,
            bg_swatches: HashMap::new(),
            swatches_queued: false,
            worker: RenderWorkerPool::new(ctx),
            persistence: PersistenceDebouncer::default(),
            annotation_persistence: AnnotationPersistenceDebouncer::default(),
            max_texture_dim: 4096,
            last_palette_dark: None,
            frame_count: 0,
            qa_mode: false,
            qa_state: None,
        }
    }

    #[test]
    fn pet_garden_captures_page_zoom_and_ink_shortcuts_until_dismissed() {
        let dir = std::env::temp_dir().join(format!("yejian-pet-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = make_test_app(&dir);
        app.qa_mode = true;
        app.open_sample_pdf();
        let ctx = egui::Context::default();
        configure_fonts_and_base_style(&ctx);
        app.apply_chrome_actions(&ctx, vec![ChromeAction::OpenPet]);
        let mut frame = eframe::Frame::_new_kittest();
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let mut draw = |app: &mut YejianDesktopApp, events| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 750.),
                )),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| eframe::App::ui(app, ui, &mut frame));
            out.textures_delta.clear();
        };
        for _ in 0..3 {
            draw(&mut app, vec![]);
        }
        let zoom = app.tabs[0].zoom_mode;
        draw(
            &mut app,
            vec![
                key(egui::Key::PageDown),
                key(egui::Key::P),
                key(egui::Key::G),
                egui::Event::PointerMoved(egui::pos2(560., 310.)),
                egui::Event::Zoom(1.5),
            ],
        );
        assert!(app.garden.open);
        assert!(!app.focus_flight.open);
        assert_eq!(app.tabs[0].current_page, 1);
        assert_eq!(app.tabs[0].zoom_mode, zoom);
        assert!(!app.tabs[0].ink.active());
        assert!(app.tabs[0].annotations.ink.is_empty());
        assert!(app.tabs[0].selection.is_none());
        draw(&mut app, vec![key(egui::Key::Escape)]);
        assert!(!app.garden.open);
        draw(&mut app, vec![key(egui::Key::ArrowRight)]);
        assert_eq!(app.tabs[0].current_page, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_remembered_pdf_does_not_clobber_other_tabs_or_global_defaults() {
        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-tab-isolation-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_a = dir.join("textbook.pdf");
        let pdf_b = dir.join("paper.pdf");
        std::fs::write(&pdf_a, SAMPLE_PDF_BYTES).unwrap();
        std::fs::write(&pdf_b, SAMPLE_PDF_BYTES).unwrap();

        let mut app = make_test_app(&dir);
        // Pre-seed remembered dark appearance for pdf_b only.
        let doc_b_key = yejian_core::make_doc_key("paper.pdf", SAMPLE_PDF_BYTES.len() as u64);
        app.memory_store
            .save_document(
                &doc_b_key,
                DocumentMemoryPatch {
                    file_name: Some("paper.pdf".into()),
                    file_size_bytes: Some(SAMPLE_PDF_BYTES.len() as u64),
                    background: Some("ink_night".into()),
                    paper_ink: Some("night".into()),
                    preserve_images: Some(false),
                    smart_diagram_adaptive: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();

        app.open_pdf_path_sync(&pdf_a, None, false);
        assert_eq!(app.tabs.len(), 1);
        let tab0_bg_before = app.tabs[0].appearance.background_id.clone();
        let tab0_ink_before = app.tabs[0].appearance.paper_ink.id.clone();
        let default_bg_before = app.default_appearance.background_id.clone();

        app.open_pdf_path_sync(&pdf_b, None, false);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 1);

        // Tab 1 restored its remembered look.
        assert_eq!(
            app.tabs[1].appearance.background_id.as_deref(),
            Some("ink_night")
        );
        assert_eq!(app.tabs[1].appearance.paper_ink.id, "night");
        assert!(!app.tabs[1].appearance.preserve_images);
        assert!(app.tabs[1].appearance.smart_diagram_adaptive);

        // Tab 0 and global defaults remain untouched.
        assert_eq!(app.tabs[0].appearance.background_id, tab0_bg_before);
        assert_eq!(app.tabs[0].appearance.paper_ink.id, tab0_ink_before);
        assert!(app.tabs[0].appearance.preserve_images);
        assert!(!app.tabs[0].appearance.smart_diagram_adaptive);
        assert_eq!(app.default_appearance.background_id, default_bg_before);

        // Switching tabs updates active_appearance() cleanly.
        let ctx = egui::Context::default();
        app.apply_chrome_actions(&ctx, vec![ChromeAction::SelectTab(0)]);
        assert_eq!(app.active_tab, 0);
        assert_eq!(app.active_appearance().paper_ink.id, tab0_ink_before);

        app.apply_chrome_actions(&ctx, vec![ChromeAction::SelectTab(1)]);
        assert_eq!(app.active_tab, 1);
        assert_eq!(app.active_appearance().paper_ink.id, "night");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn appearance_actions_persist_smart_diagram_adaptive_and_ui_tone_across_restart() {
        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-persist-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("persist.pdf");
        std::fs::write(&pdf_path, SAMPLE_PDF_BYTES).unwrap();

        {
            let mut app = make_test_app(&dir);
            app.open_pdf_path_sync(&pdf_path, None, false);
            let active = app.active_appearance_mut();
            active.background_id = Some("sea_salt".into());
            active.paper_ink = resolve_paper_ink(Some("night"), None, None).unwrap();
            active.smart_diagram_adaptive = true;
            app.interface.ui_tone = UiTone::Dark;

            app.apply_appearance_actions(vec![
                AppearanceAction::BackgroundChanged,
                AppearanceAction::ThemeChanged,
                AppearanceAction::InterfaceChanged,
            ]);
            app.flush_pending_persistence_sync(None);
        }

        // Simulate restart with fresh app backed by the same data_dir.
        let restarted = make_test_app(&dir);
        assert_eq!(
            restarted.default_appearance.background_id.as_deref(),
            Some("sea_salt")
        );
        assert_eq!(restarted.default_appearance.paper_ink.id, "night");
        assert!(restarted.default_appearance.smart_diagram_adaptive);
        assert_eq!(restarted.interface.ui_tone, UiTone::Dark);

        let doc_key = yejian_core::make_doc_key("persist.pdf", SAMPLE_PDF_BYTES.len() as u64);
        let mem = restarted.memory_store.get_document(&doc_key).unwrap();
        assert_eq!(mem.background.as_deref(), Some("sea_salt"));
        assert_eq!(mem.paper_ink.as_deref(), Some("night"));
        assert_eq!(mem.smart_diagram_adaptive, Some(true));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ui_tone_change_in_appearance_drawer_emits_interface_changed() {
        let ctx = egui::Context::default();
        let mut appearance = AppearanceState::default();
        let mut interface = InterfacePreferences::default();
        let mut tab = AppearanceTab::Backgrounds;
        let mut filter = BgGroupFilter::All;
        let swatches = HashMap::new();
        let palette = YejianPalette::for_polarity(false);

        // First frame to lay out widgets and locate the "深色" / "Dark" tone segment.
        let mut actions = Vec::new();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                actions = show_appearance_drawer(
                    ui,
                    &mut appearance,
                    &mut interface,
                    &mut tab,
                    &mut filter,
                    &swatches,
                    &palette,
                    "hayro",
                    1.0,
                    false,
                    [800, 1000],
                );
            });
        });
        out.textures_delta.clear();
        assert!(actions.is_empty());
        assert_eq!(interface.ui_tone, UiTone::Auto);
    }

    #[test]
    fn duplicate_open_paths_focus_existing_tab_without_opening_duplicate() {
        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-dup-open-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_a = dir.join("alpha.pdf");
        let pdf_b = dir.join("beta.pdf");
        std::fs::write(&pdf_a, SAMPLE_PDF_BYTES).unwrap();
        std::fs::write(&pdf_b, SAMPLE_PDF_BYTES).unwrap();

        let mut app = make_test_app(&dir);
        app.open_pdf_path_sync(&pdf_a, None, false);
        app.open_pdf_path_sync(&pdf_b, None, false);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 1);

        let dummy_bg_key = || BackgroundCacheKey {
            preset_id: Some("sea_salt".into()),
            custom_image_rev: 0,
            width: 800,
            height: 600,
            dim_q: 0,
            blur_q: 0,
        };

        // Re-opening tab 0 via an unnormalized equivalent path in open_pdf_path_sync
        // focuses tab 0, invalidates background, and does not add a duplicate tab.
        let pdf_a_alt = dir.join(".").join("alpha.pdf");
        app.bg_cache_key = Some(dummy_bg_key());
        app.open_pdf_path_sync(&pdf_a_alt, None, false);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 0);
        assert!(app.bg_cache_key.is_none());

        // Re-opening the already-active tab 0 does not invalidate background.
        app.bg_cache_key = Some(dummy_bg_key());
        app.open_pdf_path(&pdf_a_alt, None, false);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 0);
        assert!(app.bg_cache_key.is_some());

        // Re-opening inactive tab 1 via open_pdf_path focuses tab 1 and invalidates background.
        let pdf_b_alt = dir.join(".").join("beta.pdf");
        app.open_pdf_path(&pdf_b_alt, None, false);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 1);
        assert!(app.bg_cache_key.is_none());

        // Completing an async open for an already-open document focuses the existing tab
        // without adding a duplicate or invalidating the background.
        let doc_a = app.engine.open_file(&pdf_a, None).unwrap();
        let (page_sizes_pt, outline) = collect_document_metadata(&doc_a);
        app.bg_cache_key = Some(dummy_bg_key());
        app.finish_opened_document(
            OpenedDocumentBundle {
                normalized_path: normalize_document_path(&pdf_a_alt),
                path: pdf_a_alt,
                doc: doc_a,
                page_sizes_pt,
                outline,
                annotations: Default::default(),
                memory: None,
                skip_memory_restore: false,
            },
            false,
        );
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 0);
        assert!(app.bg_cache_key.is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn record_tab_session_and_memory_persists_all_fields_via_build_tab_memory_patch() {
        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-record-memory-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("memory-check.pdf");
        std::fs::write(&pdf_path, SAMPLE_PDF_BYTES).unwrap();

        let mut app = make_test_app(&dir);
        app.open_pdf_path_sync(&pdf_path, None, false);
        assert_eq!(app.tabs.len(), 1);

        {
            let tab = &mut app.tabs[0];
            tab.current_page = 1;
            tab.scroll_ratio = 0.42;
            tab.effective_zoom_pct = 135.4;
            tab.rotation = yejian_core::PageRotation::Deg90;
            tab.appearance.background_id = Some("ink_night".into());
            tab.appearance.paper_ink = resolve_paper_ink(Some("night"), None, None).unwrap();
            tab.appearance.custom_paper_hex = "#112233".into();
            tab.appearance.custom_ink_hex = "#ddeeff".into();
            tab.appearance.preserve_images = false;
            tab.appearance.smart_diagram_adaptive = true;
            tab.appearance.contrast = 1.15;
            tab.appearance.gamma = 0.92;
            tab.appearance.sharpen = 0.35;
        }

        // qa_mode prevents persistence.
        let (expected_key, expected_patch) = app.build_tab_memory_patch(0).unwrap();
        app.qa_mode = true;
        app.record_tab_session_and_memory(0);
        app.qa_mode = false;
        let before_save = app.memory_store.get_document(&expected_key);
        assert_ne!(
            before_save.as_ref().and_then(|m| m.rotation),
            expected_patch.rotation
        );
        assert_ne!(
            before_save.as_ref().and_then(|m| m.zoom),
            expected_patch.zoom
        );

        // Out-of-bounds index is a safe no-op.
        app.record_tab_session_and_memory(99);

        app.record_tab_session_and_memory(0);

        let saved = app.memory_store.get_document(&expected_key).unwrap();
        assert_eq!(Some(saved.file_name), expected_patch.file_name);
        assert_eq!(Some(saved.file_size_bytes), expected_patch.file_size_bytes);
        assert_eq!(Some(saved.last_page), expected_patch.last_page);
        assert_eq!(saved.total_pages, expected_patch.total_pages);
        assert_eq!(saved.scroll_ratio, expected_patch.scroll_ratio);
        assert_eq!(saved.zoom, expected_patch.zoom);
        assert_eq!(saved.background, expected_patch.background);
        assert_eq!(saved.paper_ink, expected_patch.paper_ink);
        assert_eq!(saved.custom_paper_color, expected_patch.custom_paper_color);
        assert_eq!(saved.custom_ink_color, expected_patch.custom_ink_color);
        assert_eq!(saved.file_path, expected_patch.file_path);
        assert_eq!(saved.rotation, expected_patch.rotation);
        assert_eq!(saved.preserve_images, expected_patch.preserve_images);
        assert_eq!(
            saved.smart_diagram_adaptive,
            expected_patch.smart_diagram_adaptive
        );
        assert_eq!(saved.contrast, expected_patch.contrast);
        assert_eq!(saved.gamma, expected_patch.gamma);
        assert_eq!(saved.sharpen, expected_patch.sharpen);
        assert_eq!(saved.note, None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn dispatch_key(
        app: &mut YejianDesktopApp,
        ctx: &egui::Context,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) {
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            ..Default::default()
        };
        raw.events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        });
        let mut out = ctx.run_ui(raw, |ui| {
            ui.ctx().input_mut(|i| i.modifiers = modifiers);
            app.handle_keyboard_shortcuts(ui.ctx());
        });
        out.textures_delta.clear();
    }

    #[test]
    fn desktop_zoom_shortcuts_accept_cmd_and_single_key_or_alt_shift() {
        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-zoom-keys-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("zoom.pdf");
        std::fs::write(&pdf_path, SAMPLE_PDF_BYTES).unwrap();

        let ctx = egui::Context::default();
        let mut app = make_test_app(&dir);
        app.open_pdf_path_sync(&pdf_path, None, false);
        app.tabs[0].effective_zoom_pct = 100.0;

        let ctrl = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let alt_shift = egui::Modifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };

        // Bare '+' / '-' / '0' work when single_key_shortcuts is enabled.
        dispatch_key(&mut app, &ctx, egui::Key::Equals, egui::Modifiers::NONE);
        assert_eq!(app.tabs[0].zoom_mode, ZoomMode::Custom(115.0));

        dispatch_key(&mut app, &ctx, egui::Key::Minus, egui::Modifiers::NONE);
        assert_eq!(app.tabs[0].zoom_mode, ZoomMode::Custom(100.0));

        dispatch_key(&mut app, &ctx, egui::Key::Num0, egui::Modifiers::NONE);
        assert_eq!(app.tabs[0].zoom_mode, ZoomMode::FitWidth);

        // Disable single-key shortcuts: bare keys stop firing.
        app.interface.single_key_shortcuts = false;
        dispatch_key(&mut app, &ctx, egui::Key::Plus, egui::Modifiers::NONE);
        assert_eq!(app.tabs[0].zoom_mode, ZoomMode::FitWidth);

        // Cmd/Ctrl zoom chords still work when single-key shortcuts are disabled.
        dispatch_key(&mut app, &ctx, egui::Key::Equals, ctrl);
        assert_eq!(app.tabs[0].zoom_mode, ZoomMode::Custom(115.0));

        dispatch_key(&mut app, &ctx, egui::Key::Minus, ctrl);
        assert_eq!(app.tabs[0].zoom_mode, ZoomMode::Custom(100.0));

        dispatch_key(&mut app, &ctx, egui::Key::Num0, ctrl);
        assert_eq!(app.tabs[0].zoom_mode, ZoomMode::FitWidth);

        // Alt+Shift fallback also works when single-key shortcuts are disabled.
        dispatch_key(&mut app, &ctx, egui::Key::Equals, alt_shift);
        assert_eq!(app.tabs[0].zoom_mode, ZoomMode::Custom(115.0));
        dispatch_key(&mut app, &ctx, egui::Key::Num0, alt_shift);
        assert_eq!(app.tabs[0].zoom_mode, ZoomMode::FitWidth);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_bare_shortcuts_respect_opt_out_and_alt_shift_fallback() {
        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-optout-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("optout.pdf");
        std::fs::write(&pdf_path, SAMPLE_PDF_BYTES).unwrap();

        let ctx = egui::Context::default();
        let mut app = make_test_app(&dir);
        app.open_pdf_path_sync(&pdf_path, None, false);
        app.interface.single_key_shortcuts = false;

        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        let alt_shift = egui::Modifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };

        // Bare character keys (and Shift+R) do nothing when opted out.
        dispatch_key(&mut app, &ctx, egui::Key::P, egui::Modifiers::NONE);
        assert!(!app.tabs[0].ink.active());
        dispatch_key(&mut app, &ctx, egui::Key::B, egui::Modifiers::NONE);
        assert!(!app.appearance_open);
        dispatch_key(&mut app, &ctx, egui::Key::R, shift);
        assert_eq!(app.tabs[0].rotation, yejian_core::PageRotation::Deg0);

        // Alt+Shift chords still work when opted out.
        dispatch_key(&mut app, &ctx, egui::Key::P, alt_shift);
        assert!(app.tabs[0].ink.active());
        dispatch_key(&mut app, &ctx, egui::Key::B, alt_shift);
        assert!(app.appearance_open);

        // Re-enabling single-key shortcuts restores bare keys and Shift+R.
        app.interface.single_key_shortcuts = true;
        dispatch_key(&mut app, &ctx, egui::Key::R, shift);
        assert_eq!(app.tabs[0].rotation, yejian_core::PageRotation::Deg90);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_ink_redo_accepts_ctrl_y_and_cmd_shift_z() {
        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-redo-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("redo.pdf");
        std::fs::write(&pdf_path, SAMPLE_PDF_BYTES).unwrap();

        let ctx = egui::Context::default();
        let mut app = make_test_app(&dir);
        app.open_pdf_path_sync(&pdf_path, None, false);
        app.tabs[0].ink.mode = crate::ink::InkMode::Draw;

        let stroke = yejian_core::InkStroke {
            id: "s1".into(),
            page: 1,
            tool: yejian_core::InkTool::Pen,
            color: "#111111".into(),
            width: 0.004,
            points: vec![[0.1, 0.1, 0.5], [0.2, 0.2, 0.5]],
            created_at: "2026-01-01T00:00:00Z".into(),
        };
        app.apply_ink_events(vec![crate::ink::InkEvent::Finished(stroke)]);
        assert_eq!(app.tabs[0].annotations.ink.len(), 1);

        let ctrl = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let ctrl_shift = egui::Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };

        // Undo via Ctrl+Z, then redo via Ctrl+Y.
        dispatch_key(&mut app, &ctx, egui::Key::Z, ctrl);
        assert_eq!(app.tabs[0].annotations.ink.len(), 0);
        dispatch_key(&mut app, &ctx, egui::Key::Y, ctrl);
        assert_eq!(app.tabs[0].annotations.ink.len(), 1);

        // Undo via Ctrl+Z, then redo via Ctrl+Shift+Z.
        dispatch_key(&mut app, &ctx, egui::Key::Z, ctrl);
        assert_eq!(app.tabs[0].annotations.ink.len(), 0);
        dispatch_key(&mut app, &ctx, egui::Key::Z, ctrl_shift);
        assert_eq!(app.tabs[0].annotations.ink.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_escape_dismisses_overlays_before_exiting_handwriting() {
        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-esc-order-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("esc.pdf");
        std::fs::write(&pdf_path, SAMPLE_PDF_BYTES).unwrap();

        let ctx = egui::Context::default();
        let mut app = make_test_app(&dir);
        app.open_pdf_path_sync(&pdf_path, None, false);

        // Turn on handwriting and every higher-priority overlay simultaneously.
        app.tabs[0].ink.mode = crate::ink::InkMode::Draw;
        app.password_modal = Some(PasswordModalState {
            path: pdf_path.clone(),
            password_input: String::new(),
            error_message: None,
            focus_requested: false,
        });
        app.tabs[0].ink.confirm_clear_page = Some((1, 1));
        app.focus_popover_open = true;
        app.focus_flight.open = true;
        app.toolkit_modal.open = true;
        app.page_jump_editing = true;
        app.tabs[0].search.open = true;

        // 1. Password modal closes first.
        dispatch_key(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(app.password_modal.is_none());
        assert!(app.tabs[0].ink.active());

        // 2. Confirm-clear-page dialog closes second.
        dispatch_key(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(app.tabs[0].ink.confirm_clear_page.is_none());
        assert!(app.tabs[0].ink.active());

        // 3. Popovers close third.
        dispatch_key(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!app.focus_popover_open);
        assert!(app.tabs[0].ink.active());

        // 4. Focus flight closes fourth.
        dispatch_key(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!app.focus_flight.open);
        assert!(app.tabs[0].ink.active());

        // 5. Toolkit modal closes fifth.
        dispatch_key(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!app.toolkit_modal.open);
        assert!(app.tabs[0].ink.active());

        // 6. Inline page jump closes sixth.
        dispatch_key(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!app.page_jump_editing);
        assert!(app.tabs[0].ink.active());

        // 7. Search bar closes seventh.
        dispatch_key(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!app.tabs[0].search.open);
        assert!(app.tabs[0].ink.active());

        // 8. Only after all overlays are closed does Escape exit handwriting mode.
        dispatch_key(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!app.tabs[0].ink.active());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_bottom_pill_page_jump_focuses_on_mount() {
        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-pagejump-focus-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("jump.pdf");
        std::fs::write(&pdf_path, SAMPLE_PDF_BYTES).unwrap();

        let ctx = egui::Context::default();
        let mut app = make_test_app(&dir);
        app.open_pdf_path_sync(&pdf_path, None, false);
        let palette = YejianPalette::for_polarity(false);
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));

        app.page_jump_editing = true;
        app.page_jump_buf = "1".into();
        app.page_jump_focus_requested = true;

        let raw = egui::RawInput {
            screen_rect: Some(viewport),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            let _ = show_bottom_floating_pill(
                ui.ctx(),
                &app.tabs[0],
                viewport,
                &mut app.page_jump_editing,
                &mut app.page_jump_buf,
                &mut app.page_jump_focus_requested,
                &palette,
            );
        });
        out.textures_delta.clear();

        assert!(!app.page_jump_focus_requested);
        assert!(ctx.egui_wants_keyboard_input());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn single_key_shortcuts_defaults_true_and_persists_across_restart() {
        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-singlekey-persist-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // Fresh/legacy state defaults single_key_shortcuts to true.
        {
            let mut app = make_test_app(&dir);
            assert!(app.interface.single_key_shortcuts);

            app.interface.single_key_shortcuts = false;
            app.apply_appearance_actions(vec![AppearanceAction::InterfaceChanged]);
            app.flush_pending_persistence_sync(None);
        }

        // Restarted app restores single_key_shortcuts == false.
        let restarted = make_test_app(&dir);
        assert!(!restarted.interface.single_key_shortcuts);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ui_scale_defaults_to_100_clamps_and_persists_across_restart() {
        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-uiscale-persist-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        {
            let mut app = make_test_app(&dir);
            assert_eq!(app.interface.ui_scale, 1.0);

            app.interface.ui_scale = crate::state::clamp_ui_scale(1.5);
            app.apply_appearance_actions(vec![AppearanceAction::InterfaceChanged]);
            app.flush_pending_persistence_sync(None);
        }

        let restarted = make_test_app(&dir);
        assert_eq!(restarted.interface.ui_scale, 1.5);
        assert_eq!(crate::state::clamp_ui_scale(0.5), 1.0);
        assert_eq!(crate::state::clamp_ui_scale(3.0), 2.0);
        assert_eq!(crate::state::clamp_ui_scale(f32::NAN), 1.0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn batched_annotation_writes_coalesce_on_background_worker_and_flush_on_exit_and_close() {
        use crate::ink::InkEvent;
        use eframe::App;
        use yejian_core::{InkStroke, InkTool};

        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-ann-batch-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("handwriting.pdf");
        std::fs::write(&pdf_path, SAMPLE_PDF_BYTES).unwrap();

        let ctx = egui::Context::default();
        let mut app = make_test_app(&dir);
        app.open_pdf_path_sync(&pdf_path, None, false);
        let doc_key = app.tabs[0].doc.doc_key().to_string();

        // Simulate a rapid burst of 20 ink strokes and 10 per-frame eraser drags.
        let mut strokes = Vec::new();
        for i in 0..20usize {
            strokes.push(InkStroke::new(
                1,
                InkTool::Pen,
                "#1F2328",
                0.0026,
                vec![[0.1 + i as f32 * 0.01, 0.2, 0.5]],
            ));
        }

        let dispatch_start = Instant::now();
        for s in &strokes {
            app.apply_ink_events(vec![InkEvent::Finished(s.clone())]);
        }
        for s in strokes.iter().take(10) {
            app.apply_ink_events(vec![InkEvent::Erase(vec![s.id.clone()])]);
        }
        let dispatch_elapsed = dispatch_start.elapsed();
        assert!(
            dispatch_elapsed < Duration::from_millis(50),
            "UI thread annotation dispatch must stay in-memory and fast, took {dispatch_elapsed:?}"
        );
        // Nothing written to disk during the burst.
        assert!(
            !app.annotation_store.storage_path().exists(),
            "annotations.json must not be written synchronously on the UI thread"
        );
        // In-memory state is updated immediately.
        assert_eq!(app.tabs[0].annotations.ink.len(), 10);

        // Wait past debounce window, then flush to background worker.
        std::thread::sleep(crate::state::PERSIST_DEBOUNCE + Duration::from_millis(20));
        app.flush_due_persistence(&ctx);
        assert!(app.worker.has_in_flight_annotation_persist());

        // Poll until background worker completes.
        let wait_start = Instant::now();
        while app.worker.has_in_flight_annotation_persist() {
            app.drain_worker_events(&ctx);
            assert!(
                wait_start.elapsed() < Duration::from_secs(10),
                "timed out waiting for background PersistAnnotations"
            );
            std::thread::sleep(Duration::from_millis(5));
        }

        let persisted = app.annotation_store.get_document_annotations(&doc_key);
        assert_eq!(persisted.ink.len(), 10);
        assert_eq!(
            persisted
                .ink
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>(),
            strokes[10..]
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>()
        );

        // Queue a new stroke + bookmark and immediately close the tab (before debounce expires).
        let before_close_stroke =
            InkStroke::new(1, InkTool::Pen, "#C8463A", 0.0026, vec![[0.5, 0.5, 0.5]]);
        app.apply_ink_events(vec![InkEvent::Finished(before_close_stroke.clone())]);
        app.toggle_bookmark_current_page();
        assert!(!app.annotation_persistence.is_empty());

        app.close_tab(0);
        assert!(app.annotation_persistence.is_empty());
        let after_close = app.annotation_store.get_document_annotations(&doc_key);
        assert_eq!(after_close.ink.len(), 11);
        assert!(after_close.ink.iter().any(|s| s.id == before_close_stroke.id));
        assert_eq!(after_close.bookmarks.len(), 1);

        // Reopen the document and verify all flushed annotations reload.
        app.open_pdf_path_sync(&pdf_path, None, false);
        assert_eq!(app.tabs[0].annotations.ink.len(), 11);
        assert_eq!(app.tabs[0].annotations.bookmarks.len(), 1);

        // Queue one more stroke and immediately exit (before debounce expires).
        let before_exit_stroke =
            InkStroke::new(1, InkTool::Pen, "#2E7D32", 0.0026, vec![[0.8, 0.8, 0.5]]);
        app.apply_ink_events(vec![InkEvent::Finished(before_exit_stroke.clone())]);
        assert!(!app.annotation_persistence.is_empty());

        app.on_exit();
        assert!(app.annotation_persistence.is_empty());
        let after_exit = app.annotation_store.get_document_annotations(&doc_key);
        assert_eq!(after_exit.ink.len(), 12);
        assert!(after_exit.ink.iter().any(|s| s.id == before_exit_stroke.id));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn annotation_persistence_failure_preserves_order_and_recovers_on_retry() {
        use crate::ink::InkEvent;
        use std::os::unix::fs::PermissionsExt;
        use yejian_core::{InkStroke, InkTool};

        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-ann-err-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("recovery.pdf");
        std::fs::write(&pdf_path, SAMPLE_PDF_BYTES).unwrap();

        let ctx = egui::Context::default();
        let mut app = make_test_app(&dir);
        app.open_pdf_path_sync(&pdf_path, None, false);
        let doc_key = app.tabs[0].doc.doc_key().to_string();

        // Make data directory read-only so background PersistAnnotations fails.
        let mut perms = std::fs::metadata(&dir).unwrap().permissions();
        perms.set_mode(0o555);
        std::fs::set_permissions(&dir, perms).unwrap();

        let s1 = InkStroke::new(1, InkTool::Pen, "#1F2328", 0.0026, vec![[0.1, 0.1, 0.5]]);
        app.apply_ink_events(vec![InkEvent::Finished(s1.clone())]);

        std::thread::sleep(crate::state::PERSIST_DEBOUNCE + Duration::from_millis(20));
        app.flush_due_persistence(&ctx);

        // Wait for background failure event to populate storage_error.
        let wait_start = Instant::now();
        while app.storage_error.is_none() {
            app.drain_worker_events(&ctx);
            assert!(
                wait_start.elapsed() < Duration::from_secs(10),
                "timed out waiting for AnnotationsPersistFailed"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(app.storage_error.as_ref().unwrap().pending_ops.len(), 1);

        // While storage_error is active, erase s1 and add s2. These must NOT overtake s1.
        let s2 = InkStroke::new(1, InkTool::Pen, "#C8463A", 0.0026, vec![[0.2, 0.2, 0.5]]);
        app.apply_ink_events(vec![
            InkEvent::Erase(vec![s1.id.clone()]),
            InkEvent::Finished(s2.clone()),
        ]);

        // Restore write permissions and verify flush_due_persistence still waits for Retry
        // so newer edits never execute before the failed batch.
        let mut restore = std::fs::metadata(&dir).unwrap().permissions();
        restore.set_mode(0o755);
        std::fs::set_permissions(&dir, restore).unwrap();

        std::thread::sleep(crate::state::PERSIST_DEBOUNCE + Duration::from_millis(20));
        app.flush_due_persistence(&ctx);
        assert!(
            !app.worker.has_in_flight_annotation_persist(),
            "newer edits must not overtake failed ops while storage_error is active"
        );

        // Trigger Retry and wait for background completion.
        app.retry_failed_annotation_ops();
        assert!(app.worker.has_in_flight_annotation_persist());
        let retry_start = Instant::now();
        while app.worker.has_in_flight_annotation_persist() {
            app.drain_worker_events(&ctx);
            assert!(
                retry_start.elapsed() < Duration::from_secs(10),
                "timed out waiting for retry PersistAnnotations"
            );
            std::thread::sleep(Duration::from_millis(5));
        }

        assert!(app.storage_error.is_none());
        assert!(app.toast.is_some(), "retry success must show confirmation toast");
        let saved = app.annotation_store.get_document_annotations(&doc_key);
        assert_eq!(saved.ink.len(), 1);
        assert_eq!(saved.ink[0].id, s2.id);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "local microbenchmark; run with --release -- --ignored --nocapture"]
    fn bench_annotation_dispatch_sync_vs_batched() {
        use crate::ink::InkEvent;
        use yejian_core::{AnnotationMutation, InkStroke, InkTool};

        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-ann-bench-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("bench.pdf");
        std::fs::write(&pdf_path, SAMPLE_PDF_BYTES).unwrap();

        // Pre-seed a realistic heavily annotated document (100 strokes x 20 points each).
        let seed_strokes: Vec<InkStroke> = (0..100usize)
            .map(|i| {
                let pts = (0..20usize)
                    .map(|j| [0.05 + j as f32 * 0.04, 0.05 + (i % 50) as f32 * 0.018, 0.5])
                    .collect();
                InkStroke::new((i % 5 + 1) as u32, InkTool::Pen, "#1F2328", 0.0026, pts)
            })
            .collect();

        // Measure BEFORE: synchronous per-event AnnotationStore writes (20 ink + 20 erase = 40 ops).
        let sync_dir = dir.join("sync");
        std::fs::create_dir_all(&sync_dir).unwrap();
        let sync_store = AnnotationStore::new(&sync_dir);
        let doc_key = yejian_core::make_doc_key("bench.pdf", SAMPLE_PDF_BYTES.len() as u64);
        sync_store
            .apply_batch(&[AnnotationMutation::AddInkBatch {
                doc_key: doc_key.clone(),
                strokes: seed_strokes.clone(),
            }])
            .unwrap();

        let burst: Vec<InkStroke> = (0..20usize)
            .map(|i| {
                let pts = (0..15usize)
                    .map(|j| [0.1 + j as f32 * 0.03, 0.2 + i as f32 * 0.02, 0.5])
                    .collect();
                InkStroke::new(1, InkTool::Pen, "#C8463A", 0.0026, pts)
            })
            .collect();

        let t_sync = Instant::now();
        for s in &burst {
            sync_store
                .apply_batch(&[AnnotationMutation::AddInk {
                    doc_key: doc_key.clone(),
                    stroke: s.clone(),
                }])
                .unwrap();
        }
        for s in &burst {
            sync_store
                .apply_batch(&[AnnotationMutation::RemoveInk {
                    doc_key: doc_key.clone(),
                    ids: vec![s.id.clone()],
                }])
                .unwrap();
        }
        let sync_total = t_sync.elapsed();

        // Measure AFTER: UI-thread in-memory queueing via apply_ink_events + single background batch write.
        let async_dir = dir.join("async");
        std::fs::create_dir_all(&async_dir).unwrap();
        let mut app = make_test_app(&async_dir);
        app.annotation_store
            .apply_batch(&[AnnotationMutation::AddInkBatch {
                doc_key: doc_key.clone(),
                strokes: seed_strokes.clone(),
            }])
            .unwrap();
        app.open_pdf_path_sync(&pdf_path, None, false);

        let t_ui = Instant::now();
        for s in &burst {
            app.apply_ink_events(vec![InkEvent::Finished(s.clone())]);
        }
        for s in &burst {
            app.apply_ink_events(vec![InkEvent::Erase(vec![s.id.clone()])]);
        }
        let ui_total = t_ui.elapsed();

        let t_batch = Instant::now();
        app.flush_pending_annotations_sync();
        let batch_write = t_batch.elapsed();

        println!(
            "[BENCH] 40 annotation ops (20 ink + 20 erase) on 100-stroke annotations.json:\n  \
             BEFORE (sync per-op on UI thread): total={sync_total:?}, avg={:?}/op\n  \
             AFTER  (UI-thread queueing):       total={ui_total:?}, avg={:?}/op\n  \
             AFTER  (single coalesced write):   {batch_write:?}",
            sync_total / 40,
            ui_total / 40,
        );

        assert!(ui_total < Duration::from_millis(5));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_toast_persists_timestamp_stays_visible_past_4s_and_clears_after_finish() {
        use crate::panels::modals::toast_opacity;

        // Loading toast fades in over 0.14s and stays at full opacity past 4 seconds.
        assert!((toast_opacity(ToastKind::Loading, 0.0) - 0.0).abs() < 1e-4);
        assert!((toast_opacity(ToastKind::Loading, 0.07) - 0.5).abs() < 1e-4);
        assert!((toast_opacity(ToastKind::Loading, 0.14) - 1.0).abs() < 1e-4);
        assert!((toast_opacity(ToastKind::Loading, 5.0) - 1.0).abs() < 1e-4);

        // Info and Error toasts still fade out at 4 seconds.
        assert!((toast_opacity(ToastKind::Info, 0.14) - 1.0).abs() < 1e-4);
        assert!((toast_opacity(ToastKind::Info, 4.0) - 0.0).abs() < 1e-4);
        assert!((toast_opacity(ToastKind::Error, 4.0) - 0.0).abs() < 1e-4);

        let dir = std::env::temp_dir().join(format!(
            "yejian-desktop-opening-toast-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        let mut app = make_test_app(&dir);

        let missing_path = dir.join("does-not-exist.pdf");
        app.open_pdf_path(&missing_path, None, false);
        assert!(app.worker.has_pending_opens());

        let first = app
            .active_toast_notice()
            .expect("loading toast must be active while open is pending");
        assert_eq!(first.kind, ToastKind::Loading);
        assert_eq!(app.opening_started_at, Some(first.created_at));

        std::thread::sleep(Duration::from_millis(15));
        let second = app
            .active_toast_notice()
            .expect("loading toast must stay active on subsequent frames");
        assert_eq!(second.kind, ToastKind::Loading);
        assert_eq!(
            second.created_at, first.created_at,
            "opening_started_at must persist across frames"
        );

        // Simulate an open lasting more than 4 seconds and verify opacity remains 1.0.
        app.opening_started_at = Some(Instant::now() - Duration::from_secs(5));
        let past_4s = app.active_toast_notice().unwrap();
        assert_eq!(past_4s.kind, ToastKind::Loading);
        assert_eq!(
            toast_opacity(past_4s.kind, past_4s.created_at.elapsed().as_secs_f32()),
            1.0
        );

        let wait_start = Instant::now();
        while app.worker.has_pending_opens() {
            app.drain_worker_events(&ctx);
            assert!(
                wait_start.elapsed() < Duration::from_secs(10),
                "timed out waiting for pending open to finish"
            );
            std::thread::sleep(Duration::from_millis(5));
        }

        let after_finish = app
            .active_toast_notice()
            .expect("failed open must surface its error toast immediately after pending opens finish");
        assert!(
            app.opening_started_at.is_none(),
            "opening_started_at must clear when pending opens finish"
        );
        assert_eq!(after_finish.kind, ToastKind::Error);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ctrl_p_opens_print_modal_and_blocks_single_key_ink() {
        let dir = std::env::temp_dir().join(format!(
            "yejian-print-shortcut-{}",
            yejian_core::new_annotation_id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("sample.pdf");
        std::fs::write(&pdf_path, SAMPLE_PDF_BYTES).unwrap();

        let ctx = egui::Context::default();
        let mut app = make_test_app(&dir);
        app.open_pdf_path(&pdf_path, None, false);
        let start = Instant::now();
        while app.tabs.is_empty() {
            app.drain_worker_events(&ctx);
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }

        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };

        // Ctrl+P opens Print modal without toggling handwriting ink mode.
        dispatch_key(&mut app, &ctx, egui::Key::P, ctrl);
        assert!(app.print_modal.open);
        assert!(!app.tabs[0].ink.active());

        // Bare P is suppressed while Print modal is open.
        dispatch_key(&mut app, &ctx, egui::Key::P, egui::Modifiers::NONE);
        assert!(app.print_modal.open);
        assert!(!app.tabs[0].ink.active());

        // Escape closes Print modal without toggling ink.
        dispatch_key(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!app.print_modal.open);
        assert!(!app.tabs[0].ink.active());

        // Once closed, bare P toggles handwriting ink mode as before.
        dispatch_key(&mut app, &ctx, egui::Key::P, egui::Modifiers::NONE);
        assert!(app.tabs[0].ink.active());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_toolkit_events_are_ignored_and_matching_errors_are_localized() {
        let dir = std::env::temp_dir().join(format!(
            "yejian_stale_toolkit_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let ctx = egui::Context::default();
        let mut app = make_test_app(&dir);
        app.toolkit_modal.last_request_id = 5;

        // Inject stale progress & done events for request_id 4 (must be ignored)
        app.worker.inject_event_for_test(WorkerEvent::ToolkitProgress {
            request_id: 4,
            completed: 1,
            total: 3,
            stage: crate::worker::ToolkitProgressStage::Exporting,
        });
        app.worker.inject_event_for_test(WorkerEvent::ToolkitDone {
            request_id: 4,
            outcome: ToolkitOutcome::Error(crate::i18n::ToolkitErrorKind::InvalidPageRange),
        });
        app.drain_worker_events(&ctx);
        assert!(app.toolkit_modal.progress.is_none());
        assert!(app.toolkit_modal.last_outcome.is_none());
        assert!(app.toast.is_none());

        // Inject matching progress event for request_id 5
        app.worker.inject_event_for_test(WorkerEvent::ToolkitProgress {
            request_id: 5,
            completed: 2,
            total: 4,
            stage: crate::worker::ToolkitProgressStage::Splitting,
        });
        app.drain_worker_events(&ctx);
        let prog = app.toolkit_modal.progress.expect("matching progress recorded");
        assert_eq!(prog.completed, 2);
        assert_eq!(prog.total, 4);
        assert_eq!(prog.stage, crate::worker::ToolkitProgressStage::Splitting);

        // Inject matching error outcome in English and verify localization
        crate::i18n::set_lang(crate::i18n::Lang::En);
        app.toolkit_modal.cancelling = true;
        app.worker.inject_event_for_test(WorkerEvent::ToolkitDone {
            request_id: 5,
            outcome: ToolkitOutcome::Error(crate::i18n::ToolkitErrorKind::InvalidPageRange),
        });
        app.drain_worker_events(&ctx);
        assert!(app.toolkit_modal.progress.is_none());
        assert!(!app.toolkit_modal.cancelling);
        assert!(matches!(
            app.toolkit_modal.last_outcome,
            Some(ToolkitOutcome::Error(
                crate::i18n::ToolkitErrorKind::InvalidPageRange
            ))
        ));
        let toast = app.toast.as_ref().expect("localized error toast");
        assert_eq!(
            toast.message,
            crate::i18n::toolkit_error_for_lang(
                crate::i18n::ToolkitErrorKind::InvalidPageRange,
                crate::i18n::Lang::En
            )
        );
        assert!(!toast.message.contains("PDF toolkit error:"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_reveal_command_validates_target_and_builds_safe_args() {
        let dir = std::env::temp_dir().join(format!(
            "yejian_reveal_cmd_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("output.pdf");
        std::fs::write(&file, b"%PDF-1.5").unwrap();
        let missing = dir.join("does_not_exist.pdf");

        assert_eq!(build_reveal_command(&missing), Err(RevealPathError::NotFound));

        let (prog_file, args_file) = build_reveal_command(&file).unwrap();
        let (prog_dir, args_dir) = build_reveal_command(&dir).unwrap();
        assert!(!prog_file.is_empty());
        assert!(!prog_dir.is_empty());
        assert!(!args_file.is_empty());
        assert!(!args_dir.is_empty());

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            assert_eq!(prog_file, "xdg-open");
            assert_eq!(args_file, vec![dir.as_os_str().to_os_string()]);
            assert_eq!(prog_dir, "xdg-open");
            assert_eq!(args_dir, vec![dir.as_os_str().to_os_string()]);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
