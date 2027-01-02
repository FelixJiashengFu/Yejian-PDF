//! Non-blocking background worker pool for Retina PDFium/Hayro rendering,
//! >250% tiles, HiDPI thumbnails, procedural backgrounds, search, text/links, and PDF toolkit ops.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc::{self, Receiver, Sender},
};
use std::thread::{self, JoinHandle};

use eframe::egui;
use image::RgbaImage;
use yejian_core::search::{ReaderHit, ReaderSearch};
use yejian_core::{
    AnnotationMutation, AnnotationStore, BACKGROUNDS, DetailedPdfInfo, DocumentAnnotations,
    DocumentMemory, DocumentMemoryPatch, GlobalPreferencesPatch, ImageOutputFormat, ImportErrorKind,
    OutlineNode, PageLink, PageSizePt, PageTextData, PdfEngine, ReadingMemoryStore,
    RenderPageRequest, RenderTileRequest, SearchOptions, SplitMode, ThemeRenderOptions,
    ToolkitOutputSummary, YejianDocument, YejianError, atomic_write_file, compose_page_on_scene,
    encode_image, extract_pages_with_progress, inspect_pdf_details, merge_pdfs_with_progress,
    parse_page_ranges, render_background, render_custom_background,
    rotate_pages_and_save_with_progress, split_pdf_with_progress,
};

use crate::cache::{BackgroundCacheKey, PageCacheKey, ThumbCacheKey, TileCacheKey};
use crate::i18n::ToolkitErrorKind;

/// Lexically normalize a document path without blocking on filesystem metadata calls.
/// Relative paths are anchored against the current working directory when available.
pub fn normalize_document_path(path: &Path) -> PathBuf {
    let anchored = if path.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };

    let mut out = PathBuf::new();
    for comp in anchored.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Error returned when a background [`WorkerJob::OpenDocument`] fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenDocumentError {
    PasswordRequired,
    InvalidPassword,
    Import(ImportErrorKind),
    Other(String),
}

/// Pre-loaded document bundle delivered from a worker thread so the UI thread
/// never calls PDFium or storage APIs when activating a newly opened tab.
pub struct OpenedDocumentBundle {
    pub normalized_path: PathBuf,
    pub path: PathBuf,
    pub doc: YejianDocument,
    pub page_sizes_pt: Vec<PageSizePt>,
    pub outline: Vec<OutlineNode>,
    pub annotations: DocumentAnnotations,
    pub memory: Option<DocumentMemory>,
    pub skip_memory_restore: bool,
}

/// Job scheduling priority (High jumps to front of queue).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobPriority {
    High,
    Normal,
    Low,
}

/// Background rendering target for the reading canvas.
#[derive(Clone)]
pub enum BackgroundRenderSpec {
    Preset(&'static yejian_core::BackgroundPreset),
    CustomImage(Arc<RgbaImage>),
}

/// Toolkit job payload executed off the UI thread.
#[derive(Clone)]
#[allow(clippy::large_enum_variant)]
pub enum ToolkitRequest {
    Extract {
        input: PathBuf,
        output: PathBuf,
        page_spec: String,
    },
    Split {
        input: PathBuf,
        output_dir: PathBuf,
        mode: SplitMode,
    },
    Merge {
        inputs: Vec<PathBuf>,
        output: PathBuf,
        add_bookmarks: bool,
    },
    Rotate {
        input: PathBuf,
        output: PathBuf,
        page_spec: Option<String>,
        delta_degrees: i32,
    },
    ExportImages {
        doc: YejianDocument,
        page_spec: String,
        dpi: u32,
        format: ImageOutputFormat,
        theme: ThemeRenderOptions,
        include_scene_bg: Option<&'static yejian_core::BackgroundPreset>,
        dim_percent: f32,
        blur_px: f32,
        output_dir: PathBuf,
    },
    Inspect {
        input: PathBuf,
    },
}

/// Stage reported by `WorkerEvent::ToolkitProgress` so the UI can localize live progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolkitProgressStage {
    Extracting,
    Splitting,
    Merging,
    Rotating,
    Exporting,
    Inspecting,
}

/// Completed toolkit operation outcome.
#[derive(Debug, Clone)]
pub enum ToolkitOutcome {
    SingleOutput {
        title: String,
        summary: ToolkitOutputSummary,
    },
    MultiOutput {
        title: String,
        summaries: Vec<ToolkitOutputSummary>,
    },
    ExportedImages {
        output_dir: PathBuf,
        count: usize,
        format: ImageOutputFormat,
    },
    Inspected(Box<DetailedPdfInfo>),
    Cancelled {
        completed_count: usize,
        output_dir: Option<PathBuf>,
    },
    Error(ToolkitErrorKind),
}

/// Work item submitted to the background render pool.
pub enum WorkerJob {
    FullPage {
        key: PageCacheKey,
        doc: YejianDocument,
        req: RenderPageRequest,
        theme: ThemeRenderOptions,
        generation: u64,
        is_visible: bool,
    },
    Tile {
        key: TileCacheKey,
        doc: YejianDocument,
        req: RenderTileRequest,
        theme: ThemeRenderOptions,
        generation: u64,
    },
    Thumbnail {
        key: ThumbCacheKey,
        doc: YejianDocument,
        req: RenderPageRequest,
        theme: ThemeRenderOptions,
        generation: u64,
    },
    Background {
        key: BackgroundCacheKey,
        spec: BackgroundRenderSpec,
        dim_percent: f32,
        blur_px: f32,
        generation: u64,
    },
    BgSwatch {
        preset_id: &'static str,
        width: u32,
        height: u32,
    },
    Search {
        doc_id: u64,
        doc: YejianDocument,
        options: SearchOptions,
        request_id: u64,
    },
    PageTextAndLinks {
        doc_id: u64,
        doc: YejianDocument,
        page: u32,
    },
    Toolkit {
        request_id: u64,
        request: ToolkitRequest,
        cancel: Arc<AtomicBool>,
    },
    RenderPrintPreview {
        request_id: u64,
        key: crate::panels::print::PrintPreviewKey,
        doc: YejianDocument,
        page: u32,
        color_mode: yejian_core::PrintColorMode,
        theme: Option<ThemeRenderOptions>,
        annotations: Option<yejian_core::DocumentAnnotations>,
        include_annotations: bool,
        rotation: yejian_core::PageRotation,
    },
    OpenDocument {
        normalized_path: PathBuf,
        path: PathBuf,
        password: Option<String>,
        skip_memory_restore: bool,
        qa_mode: bool,
        engine: PdfEngine,
        annotation_store: AnnotationStore,
        memory_store: ReadingMemoryStore,
    },
    PersistMemory {
        seq: u64,
        memory_store: ReadingMemoryStore,
        preferences: Option<Box<GlobalPreferencesPatch>>,
        document: Option<Box<(String, DocumentMemoryPatch)>>,
    },
    PersistAnnotations {
        annotation_store: AnnotationStore,
        ops: Vec<AnnotationMutation>,
        is_retry: bool,
    },
}

/// Completed job result sent back to the UI thread.
pub enum WorkerEvent {
    FullPageReady {
        key: PageCacheKey,
        image: RgbaImage,
        is_visible: bool,
    },
    FullPageFailed {
        key: PageCacheKey,
        error: String,
    },
    TileReady {
        key: TileCacheKey,
        image: RgbaImage,
    },
    TileFailed {
        key: TileCacheKey,
        error: String,
    },
    ThumbnailReady {
        key: ThumbCacheKey,
        image: RgbaImage,
    },
    ThumbnailFailed {
        key: ThumbCacheKey,
    },
    BackgroundReady {
        key: BackgroundCacheKey,
        image: RgbaImage,
        frost_image: RgbaImage,
    },
    BgSwatchReady {
        preset_id: &'static str,
        image: RgbaImage,
    },
    SearchProgress {
        doc_id: u64,
        request_id: u64,
        searched: u32,
        hits: Vec<ReaderHit>,
    },
    SearchDone {
        doc_id: u64,
        request_id: u64,
        result: Result<Vec<ReaderHit>, String>,
    },
    PageTextAndLinksReady {
        doc_id: u64,
        page: u32,
        text: Option<PageTextData>,
        links: Vec<PageLink>,
    },
    ToolkitProgress {
        request_id: u64,
        completed: usize,
        total: usize,
        stage: ToolkitProgressStage,
    },
    ToolkitDone {
        request_id: u64,
        outcome: ToolkitOutcome,
    },
    PrintPreviewReady {
        request_id: u64,
        key: crate::panels::print::PrintPreviewKey,
        image: RgbaImage,
        page_size_pt: yejian_core::PageSizePt,
    },
    PrintPreviewFailed {
        request_id: u64,
        error: String,
    },
    PrintProgress {
        request_id: u64,
        current: usize,
        total: usize,
    },
    PrintDone {
        request_id: u64,
        outcome: crate::print::NativePrintOutcome,
    },
    #[cfg(target_os = "macos")]
    PrintReadyForMacOs {
        request_id: u64,
        pdf_bytes: Vec<u8>,
        page_count: usize,
        job_title: String,
        scale_mode: yejian_core::PrintScaleMode,
        auto_orientation: bool,
    },
    PrintPdfSaved {
        request_id: u64,
        output_path: PathBuf,
        page_count: usize,
    },
    DocumentOpened(Box<OpenedDocumentBundle>),
    DocumentOpenFailed {
        normalized_path: PathBuf,
        path: PathBuf,
        error: OpenDocumentError,
    },
    PersistDone,
    AnnotationsPersisted {
        is_retry: bool,
    },
    AnnotationsPersistFailed {
        ops: Vec<AnnotationMutation>,
        error: String,
    },
}

/// Maximum number of queued high-priority interactive render jobs before oldest
/// superseded entries are pruned.
pub(crate) const INTERACTIVE_HIGH_QUEUE_CAP: usize = 16;

struct SharedQueue {
    high: VecDeque<WorkerJob>,
    normal: VecDeque<WorkerJob>,
    low: VecDeque<WorkerJob>,
    lifo_high: bool,
    shutdown: bool,
    annotation_persist_active: bool,
}

impl SharedQueue {
    fn new(lifo_high: bool) -> Self {
        Self {
            high: VecDeque::new(),
            normal: VecDeque::new(),
            low: VecDeque::new(),
            lifo_high,
            shutdown: false,
            annotation_persist_active: false,
        }
    }

    fn pop_next(&mut self) -> Option<WorkerJob> {
        let high_job = if self.lifo_high {
            self.high.pop_back()
        } else {
            self.high.pop_front()
        };
        high_job
            .or_else(|| self.normal.pop_front())
            .or_else(|| self.low.pop_front())
    }
}

/// Thread-safe background worker pool with separate interactive and batch lanes,
/// LIFO high-priority scheduling, generation-based stale-job cancellation,
/// and exact in-flight tracking for smooth UX and deterministic `--qa-screenshot` waiting.
pub struct RenderWorkerPool {
    interactive_queue: Arc<(Mutex<SharedQueue>, Condvar)>,
    batch_queue: Arc<(Mutex<SharedQueue>, Condvar)>,
    annotation_persist_done: Arc<Condvar>,
    tx: mpsc::Sender<WorkerEvent>,
    ctx: egui::Context,
    rx: Receiver<WorkerEvent>,
    buffered_events: VecDeque<WorkerEvent>,
    render_generation: Arc<AtomicU64>,
    thumb_generation: Arc<AtomicU64>,
    bg_generation: Arc<AtomicU64>,
    latest_search_req: Arc<Mutex<HashMap<u64, u64>>>,
    next_persist_seq: u64,
    min_all_persist_seq: Arc<AtomicU64>,
    min_prefs_persist_seq: Arc<AtomicU64>,
    min_doc_persist_seq: Arc<Mutex<HashMap<String, u64>>>,
    alive: Arc<AtomicBool>,
    handles: Vec<JoinHandle<()>>,

    // In-flight deduplication sets owned by the UI thread
    in_flight_pages: HashSet<PageCacheKey>,
    in_flight_visible_pages: HashSet<PageCacheKey>,
    in_flight_tiles: HashSet<TileCacheKey>,
    in_flight_visible_tiles: HashSet<TileCacheKey>,
    in_flight_thumbs: HashSet<ThumbCacheKey>,
    in_flight_bg: HashSet<BackgroundCacheKey>,
    in_flight_swatches: HashSet<&'static str>,
    in_flight_text_links: HashSet<(u64, u32)>,
    in_flight_opens: HashSet<PathBuf>,
    in_flight_searches: HashMap<u64, u64>,
    in_flight_toolkit: bool,
    toolkit_cancels: HashMap<u64, Arc<AtomicBool>>,
    in_flight_annotation_persist: bool,
}

impl RenderWorkerPool {
    pub fn new(ctx: egui::Context) -> Self {
        let interactive_queue = Arc::new((Mutex::new(SharedQueue::new(true)), Condvar::new()));
        let batch_queue = Arc::new((Mutex::new(SharedQueue::new(false)), Condvar::new()));
        let annotation_persist_done = Arc::new(Condvar::new());
        let (tx, rx) = mpsc::channel();
        let render_generation = Arc::new(AtomicU64::new(1));
        let thumb_generation = Arc::new(AtomicU64::new(1));
        let bg_generation = Arc::new(AtomicU64::new(1));
        let latest_search_req = Arc::new(Mutex::new(HashMap::new()));
        let min_all_persist_seq = Arc::new(AtomicU64::new(0));
        let min_prefs_persist_seq = Arc::new(AtomicU64::new(0));
        let min_doc_persist_seq = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));

        let mut handles = Vec::with_capacity(3);
        for idx in 0..2 {
            let q = Arc::clone(&interactive_queue);
            let apd = Arc::clone(&annotation_persist_done);
            let tx_c = tx.clone();
            let ctx_c = ctx.clone();
            let rgen = Arc::clone(&render_generation);
            let tgen = Arc::clone(&thumb_generation);
            let bgen = Arc::clone(&bg_generation);
            let sreq = Arc::clone(&latest_search_req);
            let pall = Arc::clone(&min_all_persist_seq);
            let pprefs = Arc::clone(&min_prefs_persist_seq);
            let pdoc = Arc::clone(&min_doc_persist_seq);
            let handle = thread::Builder::new()
                .name(format!("yejian-render-{idx}"))
                .spawn(move || {
                    worker_loop(
                        q, apd, tx_c, ctx_c, rgen, tgen, bgen, sreq, pall, pprefs, pdoc,
                    )
                })
                .expect("spawn yejian interactive render worker");
            handles.push(handle);
        }

        {
            let q = Arc::clone(&batch_queue);
            let apd = Arc::clone(&annotation_persist_done);
            let tx_c = tx.clone();
            let ctx_c = ctx.clone();
            let rgen = Arc::clone(&render_generation);
            let tgen = Arc::clone(&thumb_generation);
            let bgen = Arc::clone(&bg_generation);
            let sreq = Arc::clone(&latest_search_req);
            let pall = Arc::clone(&min_all_persist_seq);
            let pprefs = Arc::clone(&min_prefs_persist_seq);
            let pdoc = Arc::clone(&min_doc_persist_seq);
            let handle = thread::Builder::new()
                .name("yejian-batch-0".to_string())
                .spawn(move || {
                    worker_loop(
                        q, apd, tx_c, ctx_c, rgen, tgen, bgen, sreq, pall, pprefs, pdoc,
                    )
                })
                .expect("spawn yejian batch worker");
            handles.push(handle);
        }

        Self {
            interactive_queue,
            batch_queue,
            annotation_persist_done,
            tx,
            ctx,
            rx,
            buffered_events: VecDeque::new(),
            render_generation,
            thumb_generation,
            bg_generation,
            latest_search_req,
            next_persist_seq: 1,
            min_all_persist_seq,
            min_prefs_persist_seq,
            min_doc_persist_seq,
            alive,
            handles,
            in_flight_pages: HashSet::new(),
            in_flight_visible_pages: HashSet::new(),
            in_flight_tiles: HashSet::new(),
            in_flight_visible_tiles: HashSet::new(),
            in_flight_thumbs: HashSet::new(),
            in_flight_bg: HashSet::new(),
            in_flight_swatches: HashSet::new(),
            in_flight_text_links: HashSet::new(),
            in_flight_opens: HashSet::new(),
            in_flight_searches: HashMap::new(),
            in_flight_toolkit: false,
            toolkit_cancels: HashMap::new(),
            in_flight_annotation_persist: false,
        }
    }

    pub fn bump_render_generation(&mut self) -> u64 {
        let next = self.render_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let next_thumb = self.thumb_generation.fetch_add(1, Ordering::SeqCst) + 1;
        // Clear pending stale entries so new requests execute immediately
        if let Ok(mut q) = self.interactive_queue.0.lock() {
            q.high.retain(|j| !is_stale_render_job(j, next, next_thumb));
            q.normal
                .retain(|j| !is_stale_render_job(j, next, next_thumb));
            q.low.retain(|j| !is_stale_render_job(j, next, next_thumb));
        }
        self.in_flight_pages.clear();
        self.in_flight_visible_pages.clear();
        self.in_flight_tiles.clear();
        self.in_flight_visible_tiles.clear();
        self.in_flight_thumbs.clear();
        next
    }

    /// Viewport-only invalidation for zoom changes: prunes stale queued `FullPage` and
    /// `Tile` jobs and clears their in-flight sets without cancelling `Thumbnail` jobs.
    pub fn bump_viewport_render_generation(&mut self) -> u64 {
        let next = self.render_generation.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut q) = self.interactive_queue.0.lock() {
            q.high.retain(|j| !is_stale_viewport_job(j, next));
            q.normal.retain(|j| !is_stale_viewport_job(j, next));
            q.low.retain(|j| !is_stale_viewport_job(j, next));
        }
        self.in_flight_pages.clear();
        self.in_flight_visible_pages.clear();
        self.in_flight_tiles.clear();
        self.in_flight_visible_tiles.clear();
        next
    }

    pub fn current_render_generation(&self) -> u64 {
        self.render_generation.load(Ordering::SeqCst)
    }

    pub fn bump_bg_generation(&mut self) -> u64 {
        let next = self.bg_generation.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut q) = self.batch_queue.0.lock() {
            q.high.retain(|j| !is_stale_bg_job(j, next));
            q.normal.retain(|j| !is_stale_bg_job(j, next));
            q.low.retain(|j| !is_stale_bg_job(j, next));
        }
        self.in_flight_bg.clear();
        next
    }

    pub fn submit_page(
        &mut self,
        key: PageCacheKey,
        doc: YejianDocument,
        req: RenderPageRequest,
        theme: ThemeRenderOptions,
        priority: JobPriority,
        is_visible: bool,
    ) {
        if self.in_flight_pages.contains(&key) {
            if is_visible {
                self.in_flight_visible_pages.insert(key);
                self.promote_queued_page_to_high(key);
            }
            return;
        }
        self.in_flight_pages.insert(key);
        if is_visible {
            self.in_flight_visible_pages.insert(key);
        }
        let generation = self.current_render_generation();
        self.enqueue_interactive(
            priority,
            WorkerJob::FullPage {
                key,
                doc,
                req,
                theme,
                generation,
                is_visible,
            },
        );
    }

    pub fn submit_tile(
        &mut self,
        key: TileCacheKey,
        doc: YejianDocument,
        req: RenderTileRequest,
        theme: ThemeRenderOptions,
        priority: JobPriority,
        is_visible: bool,
    ) {
        if self.in_flight_tiles.contains(&key) {
            if is_visible {
                self.in_flight_visible_tiles.insert(key);
                self.promote_queued_tile_to_high(key);
            }
            return;
        }
        self.in_flight_tiles.insert(key);
        if is_visible {
            self.in_flight_visible_tiles.insert(key);
        }
        let generation = self.current_render_generation();
        self.enqueue_interactive(
            priority,
            WorkerJob::Tile {
                key,
                doc,
                req,
                theme,
                generation,
            },
        );
    }

    pub fn submit_thumbnail(
        &mut self,
        key: ThumbCacheKey,
        doc: YejianDocument,
        req: RenderPageRequest,
        theme: ThemeRenderOptions,
    ) {
        if !self.in_flight_thumbs.insert(key) {
            return;
        }
        let generation = self.thumb_generation.load(Ordering::SeqCst);
        self.enqueue_interactive(
            JobPriority::Normal,
            WorkerJob::Thumbnail {
                key,
                doc,
                req,
                theme,
                generation,
            },
        );
    }

    pub fn submit_background(
        &mut self,
        key: BackgroundCacheKey,
        spec: BackgroundRenderSpec,
        dim_percent: f32,
        blur_px: f32,
    ) {
        if !self.in_flight_bg.insert(key.clone()) {
            return;
        }
        let generation = self.bg_generation.load(Ordering::SeqCst);
        self.enqueue_batch(
            JobPriority::High,
            WorkerJob::Background {
                key,
                spec,
                dim_percent,
                blur_px,
                generation,
            },
        );
    }

    pub fn submit_bg_swatch(&mut self, preset_id: &'static str, width: u32, height: u32) {
        if !self.in_flight_swatches.insert(preset_id) {
            return;
        }
        self.enqueue_batch(
            JobPriority::Low,
            WorkerJob::BgSwatch {
                preset_id,
                width,
                height,
            },
        );
    }

    pub fn submit_search(
        &mut self,
        doc_id: u64,
        doc: YejianDocument,
        options: SearchOptions,
        request_id: u64,
    ) {
        if let Ok(mut latest) = self.latest_search_req.lock() {
            latest.insert(doc_id, request_id);
        }
        self.in_flight_searches.insert(doc_id, request_id);
        let (lock, cvar) = &*self.batch_queue;
        if let Ok(mut q) = lock.lock() {
            let keep = |j: &WorkerJob| !matches!(j, WorkerJob::Search { doc_id: queued_doc, .. } if *queued_doc == doc_id);
            q.high.retain(keep);
            q.normal.retain(keep);
            q.low.retain(keep);
            q.high.push_back(WorkerJob::Search {
                doc_id,
                doc,
                options,
                request_id,
            });
            cvar.notify_one();
        }
    }

    pub fn cancel_search(&mut self, doc_id: u64) {
        self.in_flight_searches.remove(&doc_id);
        if let Ok(mut latest) = self.latest_search_req.lock() {
            latest.remove(&doc_id);
        }
        if let Ok(mut queue) = self.batch_queue.0.lock() {
            // Searches are submitted exclusively to the high-priority lane.
            queue.high.retain(|job| {
                !matches!(job, WorkerJob::Search { doc_id: id, .. } if *id == doc_id)
            });
        }
    }

    pub fn submit_page_text_and_links(&mut self, doc_id: u64, doc: YejianDocument, page: u32) {
        if !self.in_flight_text_links.insert((doc_id, page)) {
            return;
        }
        self.enqueue_interactive(
            JobPriority::Normal,
            WorkerJob::PageTextAndLinks { doc_id, doc, page },
        );
    }

    pub fn submit_toolkit(&mut self, request_id: u64, request: ToolkitRequest) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.toolkit_cancels.insert(request_id, Arc::clone(&cancel));
        self.in_flight_toolkit = true;
        self.enqueue_batch(
            JobPriority::Normal,
            WorkerJob::Toolkit {
                request_id,
                request,
                cancel,
            },
        );
    }

    pub fn cancel_toolkit(&mut self, request_id: u64) {
        if let Some(flag) = self.toolkit_cancels.get(&request_id) {
            flag.store(true, Ordering::SeqCst);
        }
        let mut removed_queued = false;
        if let Ok(mut queue) = self.batch_queue.0.lock() {
            let before = queue.normal.len();
            queue.normal.retain(|job| {
                !matches!(job, WorkerJob::Toolkit { request_id: id, .. } if *id == request_id)
            });
            removed_queued = queue.normal.len() < before;
        }
        if removed_queued {
            let _ = self.tx.send(WorkerEvent::ToolkitDone {
                request_id,
                outcome: ToolkitOutcome::Cancelled {
                    completed_count: 0,
                    output_dir: None,
                },
            });
            self.ctx.request_repaint();
        }
    }

    /// Submit a non-blocking print preview render onto the interactive worker lane.
    #[allow(clippy::too_many_arguments)]
    pub fn submit_print_preview(
        &mut self,
        request_id: u64,
        key: crate::panels::print::PrintPreviewKey,
        doc: YejianDocument,
        page: u32,
        color_mode: yejian_core::PrintColorMode,
        theme: Option<ThemeRenderOptions>,
        annotations: Option<yejian_core::DocumentAnnotations>,
        include_annotations: bool,
        rotation: yejian_core::PageRotation,
    ) {
        self.enqueue_interactive(
            JobPriority::High,
            WorkerJob::RenderPrintPreview {
                request_id,
                key,
                doc,
                page,
                color_mode,
                theme,
                annotations,
                include_annotations,
                rotation,
            },
        );
    }

    /// Spawn a dedicated short-lived print thread so native OS print dialogs (e.g. Windows
    /// `PrintDlgW`) and heavy print PDF assembly never stall render or toolkit worker lanes.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_print_document(
        &self,
        request_id: u64,
        doc: YejianDocument,
        source_pdf_path: Option<PathBuf>,
        annotations: Option<yejian_core::DocumentAnnotations>,
        theme: Option<ThemeRenderOptions>,
        options: yejian_core::PrintOptions,
        job_title: String,
        printer: Option<String>,
        copies: u16,
        cancel: Arc<AtomicBool>,
    ) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let _ = thread::Builder::new()
            .name("yejian-print".to_string())
            .spawn(move || {
                #[cfg(target_os = "windows")]
                {
                    let _ = (&source_pdf_path, &printer, copies);
                    let outcome = crate::print::windows::print_document_native(
                        &doc,
                        annotations.as_ref(),
                        theme.as_ref(),
                        &options,
                        &job_title,
                        &cancel,
                        |current, total| {
                            let _ = tx.send(WorkerEvent::PrintProgress {
                                request_id,
                                current,
                                total,
                            });
                            ctx.request_repaint();
                        },
                    );
                    let _ = tx.send(WorkerEvent::PrintDone {
                        request_id,
                        outcome,
                    });
                    ctx.request_repaint();
                }

                #[cfg(target_os = "macos")]
                {
                    let _ = (&printer, copies);
                    let pages = match yejian_core::resolve_print_pages(
                        &options.page_range,
                        doc.page_count(),
                    ) {
                        Ok(p) => p,
                        Err(e) => {
                            let _ = tx.send(WorkerEvent::PrintDone {
                                request_id,
                                outcome: crate::print::NativePrintOutcome::Error(e.to_string()),
                            });
                            ctx.request_repaint();
                            return;
                        }
                    };
                    let page_count = pages.len();
                    match yejian_core::build_print_pdf(
                        &doc,
                        None,
                        source_pdf_path.as_deref(),
                        &options,
                        300,
                        yejian_core::DESKTOP_MAX_PRINT_DIM,
                        theme.as_ref(),
                        annotations.as_ref(),
                        Some(&job_title),
                        &cancel,
                        |current, total| {
                            let _ = tx.send(WorkerEvent::PrintProgress {
                                request_id,
                                current,
                                total,
                            });
                            ctx.request_repaint();
                        },
                    ) {
                        Ok(pdf_bytes) => {
                            let _ = tx.send(WorkerEvent::PrintReadyForMacOs {
                                request_id,
                                pdf_bytes,
                                page_count,
                                job_title,
                                scale_mode: options.scale_mode,
                                auto_orientation: options.auto_orientation,
                            });
                        }
                        Err(e) if yejian_core::is_print_cancelled(&e) => {
                            let _ = tx.send(WorkerEvent::PrintDone {
                                request_id,
                                outcome: crate::print::NativePrintOutcome::Cancelled,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(WorkerEvent::PrintDone {
                                request_id,
                                outcome: crate::print::NativePrintOutcome::Error(e.to_string()),
                            });
                        }
                    }
                    ctx.request_repaint();
                }

                #[cfg(target_os = "linux")]
                {
                    let pages = match yejian_core::resolve_print_pages(
                        &options.page_range,
                        doc.page_count(),
                    ) {
                        Ok(p) => p,
                        Err(e) => {
                            let _ = tx.send(WorkerEvent::PrintDone {
                                request_id,
                                outcome: crate::print::NativePrintOutcome::Error(e.to_string()),
                            });
                            ctx.request_repaint();
                            return;
                        }
                    };
                    let page_count = pages.len();
                    let outcome = match yejian_core::build_print_pdf(
                        &doc,
                        None,
                        source_pdf_path.as_deref(),
                        &options,
                        300,
                        yejian_core::DESKTOP_MAX_PRINT_DIM,
                        theme.as_ref(),
                        annotations.as_ref(),
                        Some(&job_title),
                        &cancel,
                        |current, total| {
                            let _ = tx.send(WorkerEvent::PrintProgress {
                                request_id,
                                current,
                                total,
                            });
                            ctx.request_repaint();
                        },
                    ) {
                        Ok(pdf_bytes) => {
                            if cancel.load(Ordering::Relaxed) {
                                crate::print::NativePrintOutcome::Cancelled
                            } else {
                                crate::print::linux::print_pdf_bytes(
                                    &pdf_bytes,
                                    page_count,
                                    &job_title,
                                    printer.as_deref(),
                                    copies,
                                )
                            }
                        }
                        Err(e) if yejian_core::is_print_cancelled(&e) => {
                            crate::print::NativePrintOutcome::Cancelled
                        }
                        Err(e) => crate::print::NativePrintOutcome::Error(e.to_string()),
                    };
                    let _ = tx.send(WorkerEvent::PrintDone {
                        request_id,
                        outcome,
                    });
                    ctx.request_repaint();
                }

                #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
                {
                    let _ = (
                        &doc,
                        &source_pdf_path,
                        &annotations,
                        &theme,
                        &options,
                        &job_title,
                        &printer,
                        copies,
                        &cancel,
                    );
                    let _ = tx.send(WorkerEvent::PrintDone {
                        request_id,
                        outcome: crate::print::NativePrintOutcome::Error(
                            crate::i18n::tr(
                                "当前平台暂不支持直接打印，请使用“另存为打印 PDF”。",
                                "Direct printing is not available on this platform. Use Save as PDF.",
                            )
                            .to_string(),
                        ),
                    });
                    ctx.request_repaint();
                }
            });
    }

    /// Spawn a dedicated short-lived thread to assemble and save a print-ready PDF atomically.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_export_print_pdf(
        &self,
        request_id: u64,
        doc: YejianDocument,
        source_pdf_path: Option<PathBuf>,
        annotations: Option<yejian_core::DocumentAnnotations>,
        theme: Option<ThemeRenderOptions>,
        options: yejian_core::PrintOptions,
        job_title: String,
        output_path: PathBuf,
        cancel: Arc<AtomicBool>,
    ) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let _ = thread::Builder::new()
            .name("yejian-print-pdf".to_string())
            .spawn(move || {
                let page_count = match yejian_core::resolve_print_pages(
                    &options.page_range,
                    doc.page_count(),
                ) {
                    Ok(p) => p.len(),
                    Err(e) => {
                        let _ = tx.send(WorkerEvent::PrintDone {
                            request_id,
                            outcome: crate::print::NativePrintOutcome::Error(e.to_string()),
                        });
                        ctx.request_repaint();
                        return;
                    }
                };
                match yejian_core::build_print_pdf(
                    &doc,
                    None,
                    source_pdf_path.as_deref(),
                    &options,
                    300,
                    yejian_core::DESKTOP_MAX_PRINT_DIM,
                    theme.as_ref(),
                    annotations.as_ref(),
                    Some(&job_title),
                    &cancel,
                    |current, total| {
                        let _ = tx.send(WorkerEvent::PrintProgress {
                            request_id,
                            current,
                            total,
                        });
                        ctx.request_repaint();
                    },
                ) {
                    Ok(pdf_bytes) => {
                        if let Err(e) = yejian_core::atomic_write_file(&output_path, &pdf_bytes) {
                            let _ = tx.send(WorkerEvent::PrintDone {
                                request_id,
                                outcome: crate::print::NativePrintOutcome::Error(e.to_string()),
                            });
                        } else {
                            let _ = tx.send(WorkerEvent::PrintPdfSaved {
                                request_id,
                                output_path,
                                page_count,
                            });
                        }
                    }
                    Err(e) if yejian_core::is_print_cancelled(&e) => {
                        let _ = tx.send(WorkerEvent::PrintDone {
                            request_id,
                            outcome: crate::print::NativePrintOutcome::Cancelled,
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(WorkerEvent::PrintDone {
                            request_id,
                            outcome: crate::print::NativePrintOutcome::Error(e.to_string()),
                        });
                    }
                }
                ctx.request_repaint();
            });
    }

    /// Submit a non-blocking document open request deduplicated by normalized file path.
    /// Returns `true` if queued, or `false` if an open for the same path is already in flight.
    #[allow(clippy::too_many_arguments)]
    pub fn submit_open_document(
        &mut self,
        normalized_path: PathBuf,
        path: PathBuf,
        password: Option<String>,
        skip_memory_restore: bool,
        qa_mode: bool,
        engine: PdfEngine,
        annotation_store: AnnotationStore,
        memory_store: ReadingMemoryStore,
    ) -> bool {
        if !self.in_flight_opens.insert(normalized_path.clone()) {
            return false;
        }
        self.enqueue_interactive(
            JobPriority::High,
            WorkerJob::OpenDocument {
                normalized_path,
                path,
                password,
                skip_memory_restore,
                qa_mode,
                engine,
                annotation_store,
                memory_store,
            },
        );
        true
    }

    /// Submit a background persistence job to the batch lane to save global preferences
    /// and/or active tab memory without blocking interactive page renders.
    pub fn submit_persist_memory(
        &mut self,
        memory_store: ReadingMemoryStore,
        preferences: Option<GlobalPreferencesPatch>,
        document: Option<(String, DocumentMemoryPatch)>,
    ) {
        if preferences.is_none() && document.is_none() {
            return;
        }
        let seq = self.next_persist_seq;
        self.next_persist_seq += 1;
        self.enqueue_batch(
            JobPriority::Low,
            WorkerJob::PersistMemory {
                seq,
                memory_store,
                preferences: preferences.map(Box::new),
                document: document.map(Box::new),
            },
        );
    }

    /// Supersede queued or in-flight background global preference saves before a synchronous flush.
    pub fn cancel_global_prefs_persistence(&self) {
        self.min_prefs_persist_seq
            .store(self.next_persist_seq, Ordering::SeqCst);
        let (lock, _) = &*self.batch_queue;
        if let Ok(mut q) = lock.lock() {
            let strip = |j: &mut WorkerJob| -> bool {
                if let WorkerJob::PersistMemory {
                    preferences,
                    document,
                    ..
                } = j
                {
                    *preferences = None;
                    document.is_some()
                } else {
                    true
                }
            };
            q.high.retain_mut(strip);
            q.normal.retain_mut(strip);
            q.low.retain_mut(strip);
        }
    }

    /// Supersede queued or in-flight background document memory saves for `doc_key`
    /// before a synchronous flush (e.g. on tab close).
    pub fn cancel_doc_persistence(&self, doc_key: &str) {
        if let Ok(mut map) = self.min_doc_persist_seq.lock() {
            map.insert(doc_key.to_string(), self.next_persist_seq);
        }
        let (lock, _) = &*self.batch_queue;
        if let Ok(mut q) = lock.lock() {
            let strip = |j: &mut WorkerJob| -> bool {
                if let WorkerJob::PersistMemory {
                    preferences,
                    document,
                    ..
                } = j
                {
                    if document
                        .as_ref()
                        .is_some_and(|d| d.0 == doc_key)
                    {
                        *document = None;
                    }
                    preferences.is_some() || document.is_some()
                } else {
                    true
                }
            };
            q.high.retain_mut(strip);
            q.normal.retain_mut(strip);
            q.low.retain_mut(strip);
        }
    }

    /// Submit a batched annotation persistence job to the single-threaded batch lane
    /// (`yejian-batch-0`) at `JobPriority::Low` so mutations execute in strict FIFO order
    /// off the UI thread.
    pub fn submit_persist_annotations(
        &mut self,
        annotation_store: AnnotationStore,
        ops: Vec<AnnotationMutation>,
        is_retry: bool,
    ) {
        if ops.is_empty() {
            return;
        }
        self.in_flight_annotation_persist = true;
        self.enqueue_batch(
            JobPriority::Low,
            WorkerJob::PersistAnnotations {
                annotation_store,
                ops,
                is_retry,
            },
        );
    }

    /// True while a background `PersistAnnotations` batch is queued or actively writing on
    /// `yejian-batch-0`.
    pub fn has_in_flight_annotation_persist(&self) -> bool {
        self.in_flight_annotation_persist
    }

    /// Synchronously extract any queued `PersistAnnotations` batches from `batch_queue`,
    /// wait for any currently executing `PersistAnnotations` write on `yejian-batch-0` to
    /// finish, and return any failed-in-flight + extracted-queued operations in strict FIFO order.
    ///
    /// Unrelated worker events received while draining are buffered so [`drain_events`]
    /// still delivers them cleanly.
    pub fn take_pending_annotation_ops_and_wait(
        &mut self,
    ) -> (Vec<AnnotationMutation>, Option<String>) {
        let mut queued_ops = Vec::new();
        {
            let (lock, _) = &*self.batch_queue;
            if let Ok(mut q) = lock.lock() {
                extract_persist_annotation_ops(&mut q.high, &mut queued_ops);
                extract_persist_annotation_ops(&mut q.normal, &mut queued_ops);
                extract_persist_annotation_ops(&mut q.low, &mut queued_ops);
                while q.annotation_persist_active {
                    q = match self.annotation_persist_done.wait(q) {
                        Ok(g) => g,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                }
                extract_persist_annotation_ops(&mut q.high, &mut queued_ops);
                extract_persist_annotation_ops(&mut q.normal, &mut queued_ops);
                extract_persist_annotation_ops(&mut q.low, &mut queued_ops);
            }
        }

        let mut failed_ops = Vec::new();
        let mut last_error = None;
        let mut retained = VecDeque::with_capacity(self.buffered_events.len());
        for ev in self.buffered_events.drain(..) {
            match ev {
                WorkerEvent::AnnotationsPersisted { .. } => {}
                WorkerEvent::AnnotationsPersistFailed { ops, error } => {
                    failed_ops.extend(ops);
                    last_error = Some(error);
                }
                other => retained.push_back(other),
            }
        }
        self.buffered_events = retained;

        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                WorkerEvent::AnnotationsPersisted { .. } => {}
                WorkerEvent::AnnotationsPersistFailed { ops, error } => {
                    failed_ops.extend(ops);
                    last_error = Some(error);
                }
                other => self.buffered_events.push_back(other),
            }
        }

        self.in_flight_annotation_persist = false;
        failed_ops.extend(queued_ops);
        (failed_ops, last_error)
    }

    /// Supersede all queued or in-flight background persistence jobs before application exit.
    pub fn cancel_all_persistence(&self) {
        self.min_all_persist_seq
            .store(self.next_persist_seq, Ordering::SeqCst);
        let (lock, _) = &*self.batch_queue;
        if let Ok(mut q) = lock.lock() {
            let keep = |j: &WorkerJob| !matches!(j, WorkerJob::PersistMemory { .. });
            q.high.retain(keep);
            q.normal.retain(keep);
            q.low.retain(keep);
        }
    }

    /// Drain all finished worker events (and clean up in-flight bookkeeping).
    pub fn drain_events(&mut self) -> Vec<WorkerEvent> {
        let mut out = Vec::new();
        let mut raw = Vec::new();
        raw.extend(self.buffered_events.drain(..));
        while let Ok(ev) = self.rx.try_recv() {
            raw.push(ev);
        }
        for ev in raw {
            match &ev {
                WorkerEvent::FullPageReady { key, .. }
                | WorkerEvent::FullPageFailed { key, .. } => {
                    self.in_flight_pages.remove(key);
                    self.in_flight_visible_pages.remove(key);
                }
                WorkerEvent::TileReady { key, .. } | WorkerEvent::TileFailed { key, .. } => {
                    self.in_flight_tiles.remove(key);
                    self.in_flight_visible_tiles.remove(key);
                }
                WorkerEvent::ThumbnailReady { key, .. } | WorkerEvent::ThumbnailFailed { key } => {
                    self.in_flight_thumbs.remove(key);
                }
                WorkerEvent::BackgroundReady { key, .. } => {
                    self.in_flight_bg.remove(key);
                }
                WorkerEvent::BgSwatchReady { preset_id, .. } => {
                    self.in_flight_swatches.remove(preset_id);
                }
                WorkerEvent::SearchDone {
                    doc_id, request_id, ..
                } => {
                    if self.in_flight_searches.get(doc_id) == Some(request_id) {
                        self.in_flight_searches.remove(doc_id);
                        if let Ok(mut latest) = self.latest_search_req.lock() {
                            latest.remove(doc_id);
                        }
                    }
                }
                WorkerEvent::SearchProgress { .. } => {}
                WorkerEvent::PageTextAndLinksReady { doc_id, page, .. } => {
                    self.in_flight_text_links.remove(&(*doc_id, *page));
                }
                WorkerEvent::ToolkitProgress { .. } => {}
                WorkerEvent::ToolkitDone { request_id, .. } => {
                    self.toolkit_cancels.remove(request_id);
                    self.in_flight_toolkit = !self.toolkit_cancels.is_empty();
                }
                WorkerEvent::PrintPreviewReady { .. }
                | WorkerEvent::PrintPreviewFailed { .. }
                | WorkerEvent::PrintProgress { .. }
                | WorkerEvent::PrintDone { .. }
                | WorkerEvent::PrintPdfSaved { .. } => {}
                #[cfg(target_os = "macos")]
                WorkerEvent::PrintReadyForMacOs { .. } => {}
                WorkerEvent::DocumentOpened(bundle) => {
                    self.in_flight_opens.remove(&bundle.normalized_path);
                }
                WorkerEvent::DocumentOpenFailed {
                    normalized_path, ..
                } => {
                    self.in_flight_opens.remove(normalized_path);
                }
                WorkerEvent::PersistDone => {}
                WorkerEvent::AnnotationsPersisted { .. }
                | WorkerEvent::AnnotationsPersistFailed { .. } => {
                    self.in_flight_annotation_persist = false;
                }
            }
            out.push(ev);
        }
        out
    }

    /// True if any critical visible asset (page, tile, background, pending document open,
    /// active thumbnails, search, or visible swatches) is still running in the background.
    pub fn has_pending_visual_work(&self, require_swatches: bool, require_thumbs: bool) -> bool {
        !self.in_flight_visible_pages.is_empty()
            || !self.in_flight_visible_tiles.is_empty()
            || !self.in_flight_bg.is_empty()
            || !self.in_flight_opens.is_empty()
            || !self.in_flight_searches.is_empty()
            || (require_swatches && !self.in_flight_swatches.is_empty())
            || (require_thumbs && !self.in_flight_thumbs.is_empty())
    }

    pub fn has_pending_opens(&self) -> bool {
        !self.in_flight_opens.is_empty()
    }

    pub fn is_toolkit_busy(&self) -> bool {
        self.in_flight_toolkit
    }

    #[cfg(test)]
    pub fn is_search_busy(&self) -> bool {
        !self.in_flight_searches.is_empty()
    }

    #[cfg(test)]
    pub fn inject_event_for_test(&self, event: WorkerEvent) {
        let _ = self.tx.send(event);
    }

    fn enqueue_interactive(&mut self, priority: JobPriority, job: WorkerJob) {
        let mut dropped_jobs = Vec::new();
        {
            let (lock, cvar) = &*self.interactive_queue;
            if let Ok(mut q) = lock.lock() {
                match priority {
                    JobPriority::High => {
                        q.high.push_back(job);
                        trim_interactive_high(&mut q, &mut dropped_jobs);
                    }
                    JobPriority::Normal => q.normal.push_back(job),
                    JobPriority::Low => q.low.push_back(job),
                }
                cvar.notify_one();
            }
        }
        for dropped in &dropped_jobs {
            self.remove_in_flight_for_job(dropped);
        }
    }

    fn enqueue_batch(&self, priority: JobPriority, job: WorkerJob) {
        let (lock, cvar) = &*self.batch_queue;
        if let Ok(mut q) = lock.lock() {
            match priority {
                JobPriority::High => q.high.push_back(job),
                JobPriority::Normal => q.normal.push_back(job),
                JobPriority::Low => q.low.push_back(job),
            }
            cvar.notify_one();
        }
    }

    fn promote_queued_page_to_high(&mut self, key: PageCacheKey) {
        let mut dropped_jobs = Vec::new();
        {
            let (lock, cvar) = &*self.interactive_queue;
            if let Ok(mut q) = lock.lock() {
                let mut found = take_matching_job(
                    &mut q.high,
                    |j| matches!(j, WorkerJob::FullPage { key: k, .. } if *k == key),
                )
                .or_else(|| {
                    take_matching_job(
                        &mut q.normal,
                        |j| matches!(j, WorkerJob::FullPage { key: k, .. } if *k == key),
                    )
                })
                .or_else(|| {
                    take_matching_job(
                        &mut q.low,
                        |j| matches!(j, WorkerJob::FullPage { key: k, .. } if *k == key),
                    )
                });
                if let Some(ref mut job) = found
                    && let WorkerJob::FullPage { is_visible, .. } = job
                {
                    *is_visible = true;
                }
                if let Some(job) = found {
                    q.high.push_back(job);
                    trim_interactive_high(&mut q, &mut dropped_jobs);
                    cvar.notify_one();
                }
            }
        }
        for dropped in &dropped_jobs {
            self.remove_in_flight_for_job(dropped);
        }
    }

    fn promote_queued_tile_to_high(&mut self, key: TileCacheKey) {
        let mut dropped_jobs = Vec::new();
        {
            let (lock, cvar) = &*self.interactive_queue;
            if let Ok(mut q) = lock.lock() {
                let found = take_matching_job(
                    &mut q.high,
                    |j| matches!(j, WorkerJob::Tile { key: k, .. } if *k == key),
                )
                .or_else(|| {
                    take_matching_job(
                        &mut q.normal,
                        |j| matches!(j, WorkerJob::Tile { key: k, .. } if *k == key),
                    )
                })
                .or_else(|| {
                    take_matching_job(
                        &mut q.low,
                        |j| matches!(j, WorkerJob::Tile { key: k, .. } if *k == key),
                    )
                });
                if let Some(job) = found {
                    q.high.push_back(job);
                    trim_interactive_high(&mut q, &mut dropped_jobs);
                    cvar.notify_one();
                }
            }
        }
        for dropped in &dropped_jobs {
            self.remove_in_flight_for_job(dropped);
        }
    }

    fn remove_in_flight_for_job(&mut self, job: &WorkerJob) {
        match job {
            WorkerJob::FullPage { key, .. } => {
                self.in_flight_pages.remove(key);
                self.in_flight_visible_pages.remove(key);
            }
            WorkerJob::Tile { key, .. } => {
                self.in_flight_tiles.remove(key);
                self.in_flight_visible_tiles.remove(key);
            }
            _ => {}
        }
    }
}

impl Drop for RenderWorkerPool {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        for flag in self.toolkit_cancels.values() {
            flag.store(true, Ordering::SeqCst);
        }
        if let Ok(mut latest) = self.latest_search_req.lock() {
            latest.clear();
        }
        for queue in [&self.interactive_queue, &self.batch_queue] {
            let (lock, cvar) = &**queue;
            if let Ok(mut q) = lock.lock() {
                q.shutdown = true;
                q.high.clear();
                q.normal.clear();
                q.low.clear();
            }
            cvar.notify_all();
        }
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

fn take_matching_job(
    deque: &mut VecDeque<WorkerJob>,
    pred: impl Fn(&WorkerJob) -> bool,
) -> Option<WorkerJob> {
    let idx = deque.iter().position(pred)?;
    deque.remove(idx)
}

fn extract_persist_annotation_ops(
    deque: &mut VecDeque<WorkerJob>,
    out: &mut Vec<AnnotationMutation>,
) {
    let mut kept = VecDeque::with_capacity(deque.len());
    while let Some(job) = deque.pop_front() {
        match job {
            WorkerJob::PersistAnnotations { ops, .. } => out.extend(ops),
            other => kept.push_back(other),
        }
    }
    *deque = kept;
}

fn trim_interactive_high(q: &mut SharedQueue, dropped_out: &mut Vec<WorkerJob>) {
    while q.high.len() > INTERACTIVE_HIGH_QUEUE_CAP {
        let Some(drop_idx) = q
            .high
            .iter()
            .take(q.high.len().saturating_sub(1))
            .position(|j| matches!(j, WorkerJob::FullPage { .. } | WorkerJob::Tile { .. }))
        else {
            break;
        };
        if let Some(dropped) = q.high.remove(drop_idx) {
            dropped_out.push(dropped);
        }
    }
}

fn is_stale_render_job(job: &WorkerJob, current_render_gen: u64, current_thumb_gen: u64) -> bool {
    match job {
        WorkerJob::FullPage { generation, .. } | WorkerJob::Tile { generation, .. } => {
            *generation < current_render_gen
        }
        WorkerJob::Thumbnail { generation, .. } => *generation < current_thumb_gen,
        _ => false,
    }
}

fn is_stale_viewport_job(job: &WorkerJob, current_render_gen: u64) -> bool {
    match job {
        WorkerJob::FullPage { generation, .. } | WorkerJob::Tile { generation, .. } => {
            *generation < current_render_gen
        }
        _ => false,
    }
}

fn is_stale_bg_job(job: &WorkerJob, current_bg_gen: u64) -> bool {
    matches!(job, WorkerJob::Background { generation, .. } if *generation < current_bg_gen)
}

#[allow(clippy::too_many_arguments)]
fn worker_loop(
    queue: Arc<(Mutex<SharedQueue>, Condvar)>,
    annotation_persist_done: Arc<Condvar>,
    tx: Sender<WorkerEvent>,
    ctx: egui::Context,
    render_generation: Arc<AtomicU64>,
    thumb_generation: Arc<AtomicU64>,
    bg_generation: Arc<AtomicU64>,
    latest_search_req: Arc<Mutex<HashMap<u64, u64>>>,
    min_all_persist_seq: Arc<AtomicU64>,
    min_prefs_persist_seq: Arc<AtomicU64>,
    min_doc_persist_seq: Arc<Mutex<HashMap<String, u64>>>,
) {
    loop {
        let job = {
            let (lock, cvar) = &*queue;
            let mut q = match lock.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            loop {
                if q.shutdown {
                    return;
                }
                if let Some(j) = q.pop_next() {
                    if matches!(j, WorkerJob::PersistAnnotations { .. }) {
                        q.annotation_persist_active = true;
                    }
                    break j;
                }
                q = match cvar.wait(q) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
        };

        let is_annotation_persist = matches!(job, WorkerJob::PersistAnnotations { .. });

        let ev = match job {
            WorkerJob::FullPage {
                key,
                doc,
                req,
                theme,
                generation,
                is_visible,
            } => {
                if generation < render_generation.load(Ordering::SeqCst) {
                    Some(WorkerEvent::FullPageFailed {
                        key,
                        error: "cancelled".to_string(),
                    })
                } else {
                    match doc.render_page_themed(&req, &theme) {
                        Ok(bmp) => Some(WorkerEvent::FullPageReady {
                            key,
                            image: bmp.image,
                            is_visible,
                        }),
                        Err(e) => Some(WorkerEvent::FullPageFailed {
                            key,
                            error: e.to_string(),
                        }),
                    }
                }
            }
            WorkerJob::Tile {
                key,
                doc,
                req,
                theme,
                generation,
            } => {
                if generation < render_generation.load(Ordering::SeqCst) {
                    Some(WorkerEvent::TileFailed {
                        key,
                        error: "cancelled".to_string(),
                    })
                } else {
                    match doc.render_tile_themed(&req, &theme) {
                        Ok(bmp) => Some(WorkerEvent::TileReady {
                            key,
                            image: bmp.image,
                        }),
                        Err(e) => Some(WorkerEvent::TileFailed {
                            key,
                            error: e.to_string(),
                        }),
                    }
                }
            }
            WorkerJob::Thumbnail {
                key,
                doc,
                req,
                theme,
                generation,
            } => {
                if generation < thumb_generation.load(Ordering::SeqCst) {
                    Some(WorkerEvent::ThumbnailFailed { key })
                } else {
                    match doc.render_page_themed(&req, &theme) {
                        Ok(bmp) => Some(WorkerEvent::ThumbnailReady {
                            key,
                            image: bmp.image,
                        }),
                        Err(_) => Some(WorkerEvent::ThumbnailFailed { key }),
                    }
                }
            }
            WorkerJob::Background {
                key,
                spec,
                dim_percent,
                blur_px,
                generation,
            } => {
                if generation < bg_generation.load(Ordering::SeqCst) {
                    None
                } else {
                    let img = match spec {
                        BackgroundRenderSpec::Preset(preset) => {
                            render_background(key.width, key.height, preset, dim_percent, blur_px)
                        }
                        BackgroundRenderSpec::CustomImage(src) => render_custom_background(
                            key.width,
                            key.height,
                            &src,
                            dim_percent,
                            blur_px,
                        )
                        .unwrap_or_else(|_| {
                            render_background(
                                key.width,
                                key.height,
                                &BACKGROUNDS[0],
                                dim_percent,
                                blur_px,
                            )
                        }),
                    };
                    let frost_image = crate::cache::make_frost_backdrop(&img);
                    Some(WorkerEvent::BackgroundReady {
                        key,
                        image: img,
                        frost_image,
                    })
                }
            }
            WorkerJob::BgSwatch {
                preset_id,
                width,
                height,
            } => BACKGROUNDS
                .iter()
                .find(|b| b.id == preset_id)
                .map(|preset| WorkerEvent::BgSwatchReady {
                    preset_id,
                    image: render_background(width, height, preset, 0.0, 0.0),
                }),
            WorkerJob::Search {
                doc_id,
                doc,
                options,
                request_id,
            } => {
                let current = || latest_search_req.lock()
                    .is_ok_and(|latest| latest.get(&doc_id) == Some(&request_id));
                if !current() {
                    continue;
                }
                let mut hits = Vec::new();
                let result = ReaderSearch::new(&doc, &options).and_then(|mut search| {
                    let mut reported_first = false;
                    let mut last_update = std::time::Instant::now();
                    while current() && !search.finished() {
                        let Some(searched) = search.advance(&mut hits)? else { break };
                        // Stream the first match immediately. Coalesce later updates so
                        // a fast scan does not schedule a repaint for every page.
                        if !search.finished()
                            && ((!reported_first && !hits.is_empty())
                                || last_update.elapsed() >= std::time::Duration::from_millis(80))
                        {
                            reported_first |= !hits.is_empty();
                            if tx.send(WorkerEvent::SearchProgress {
                                doc_id,
                                request_id,
                                searched,
                                hits: std::mem::take(&mut hits),
                            }).is_err() {
                                break;
                            }
                            ctx.request_repaint();
                            last_update = std::time::Instant::now();
                        }
                    }
                    Ok(hits)
                });
                current().then(|| WorkerEvent::SearchDone {
                    doc_id,
                    request_id,
                    result: result.map_err(|e| e.to_string()),
                })
            }
            WorkerJob::PageTextAndLinks { doc_id, doc, page } => {
                let text = doc.extract_page_text(page).ok();
                let links = doc.page_links(page).unwrap_or_default();
                Some(WorkerEvent::PageTextAndLinksReady {
                    doc_id,
                    page,
                    text,
                    links,
                })
            }
            WorkerJob::Toolkit {
                request_id,
                request,
                cancel,
            } => {
                let outcome = execute_toolkit_request(request_id, request, &cancel, &tx, &ctx);
                Some(WorkerEvent::ToolkitDone {
                    request_id,
                    outcome,
                })
            }
            WorkerJob::RenderPrintPreview {
                request_id,
                key,
                doc,
                page,
                color_mode,
                theme,
                annotations,
                include_annotations,
                rotation,
            } => match yejian_core::render_print_page(
                &doc,
                page,
                144,
                yejian_core::PREVIEW_MAX_PRINT_DIM,
                color_mode,
                theme.as_ref(),
                annotations.as_ref(),
                include_annotations,
                rotation,
            ) {
                Ok(rendered) => Some(WorkerEvent::PrintPreviewReady {
                    request_id,
                    key,
                    image: rendered.image,
                    page_size_pt: rendered.page_size_pt,
                }),
                Err(e) => Some(WorkerEvent::PrintPreviewFailed {
                    request_id,
                    error: e.to_string(),
                }),
            },
            WorkerJob::OpenDocument {
                normalized_path,
                path,
                password,
                skip_memory_restore,
                qa_mode,
                engine,
                annotation_store,
                memory_store,
            } => match engine.open_file(&path, password.as_deref()) {
                Ok(doc) => {
                    let (page_sizes_pt, outline) = crate::state::collect_document_metadata(&doc);
                    let doc_key = doc.doc_key().to_string();
                    let annotations = annotation_store.get_document_annotations(&doc_key);
                    let memory = if !skip_memory_restore && !qa_mode {
                        memory_store.get_document(&doc_key)
                    } else {
                        None
                    };
                    Some(WorkerEvent::DocumentOpened(Box::new(
                        OpenedDocumentBundle {
                            normalized_path,
                            path,
                            doc,
                            page_sizes_pt,
                            outline,
                            annotations,
                            memory,
                            skip_memory_restore,
                        },
                    )))
                }
                Err(YejianError::PasswordRequired) => Some(WorkerEvent::DocumentOpenFailed {
                    normalized_path,
                    path,
                    error: OpenDocumentError::PasswordRequired,
                }),
                Err(YejianError::InvalidPassword) => Some(WorkerEvent::DocumentOpenFailed {
                    normalized_path,
                    path,
                    error: OpenDocumentError::InvalidPassword,
                }),
                Err(YejianError::Import { kind, .. }) => Some(WorkerEvent::DocumentOpenFailed {
                    normalized_path,
                    path,
                    error: OpenDocumentError::Import(kind),
                }),
                Err(e) => Some(WorkerEvent::DocumentOpenFailed {
                    normalized_path,
                    path,
                    error: OpenDocumentError::Other(e.to_string()),
                }),
            },
            WorkerJob::PersistMemory {
                seq,
                memory_store,
                preferences,
                document,
            } => {
                let min_all = min_all_persist_seq.load(Ordering::SeqCst);
                if let Some(prefs) = preferences
                    && seq >= min_all
                    && seq >= min_prefs_persist_seq.load(Ordering::SeqCst)
                {
                    let _ = memory_store.save_preferences(*prefs);
                }
                if let Some(doc) = document {
                    let (doc_key, patch) = *doc;
                    let doc_allowed = seq >= min_all
                        && min_doc_persist_seq
                            .lock()
                            .ok()
                            .and_then(|m| m.get(&doc_key).copied())
                            .is_none_or(|min_seq| seq >= min_seq);
                    if doc_allowed {
                        let _ = memory_store.save_document(&doc_key, patch);
                    }
                }
                Some(WorkerEvent::PersistDone)
            }
            WorkerJob::PersistAnnotations {
                annotation_store,
                ops,
                is_retry,
            } => match annotation_store.apply_batch(&ops) {
                Ok(_) => Some(WorkerEvent::AnnotationsPersisted { is_retry }),
                Err(e) => Some(WorkerEvent::AnnotationsPersistFailed {
                    ops,
                    error: e.to_string(),
                }),
            },
        };

        let send_failed = if let Some(event) = ev {
            if tx.send(event).is_err() {
                true
            } else {
                ctx.request_repaint();
                false
            }
        } else {
            false
        };

        if is_annotation_persist {
            let (lock, _) = &*queue;
            if let Ok(mut q) = lock.lock() {
                q.annotation_persist_active = false;
                annotation_persist_done.notify_all();
            }
        }

        if send_failed {
            return;
        }
    }
}

pub(crate) fn classify_toolkit_error(err: &YejianError) -> ToolkitErrorKind {
    match err {
        YejianError::InvalidPageRange { .. } | YejianError::PageOutOfRange { .. } => {
            ToolkitErrorKind::InvalidPageRange
        }
        YejianError::PasswordRequired | YejianError::InvalidPassword => {
            ToolkitErrorKind::EncryptedPdf
        }
        YejianError::InvalidPdf(_) => ToolkitErrorKind::UnreadablePdf,
        YejianError::Import { kind, .. } => ToolkitErrorKind::Import(*kind),
        YejianError::ProtectedBook => ToolkitErrorKind::ProtectedBook,
        YejianError::PathDenied { .. } => ToolkitErrorKind::PathDenied,
        YejianError::Image(_) | YejianError::Backend(_) => ToolkitErrorKind::ImageEncodeFailed,
        YejianError::Io(io_err) => match io_err.kind() {
            std::io::ErrorKind::NotFound => ToolkitErrorKind::FileNotFound,
            std::io::ErrorKind::PermissionDenied => ToolkitErrorKind::PermissionDenied,
            std::io::ErrorKind::ReadOnlyFilesystem | std::io::ErrorKind::AlreadyExists => {
                ToolkitErrorKind::OutputWriteFailed
            }
            _ => ToolkitErrorKind::OutputWriteFailed,
        },
        YejianError::Toolkit(msg) => {
            let lower = msg.to_ascii_lowercase();
            if lower.contains("encrypted") || lower.contains("password") {
                ToolkitErrorKind::EncryptedPdf
            } else if lower.contains("empty")
                || lower.contains("at least one")
                || lower.contains("no pages")
            {
                ToolkitErrorKind::EmptyInput
            } else if lower.contains("failed to write")
                || lower.contains("failed to save")
                || lower.contains("failed to serialize")
                || lower.contains("create")
            {
                ToolkitErrorKind::OutputWriteFailed
            } else if lower.contains("load")
                || lower.contains("missing pdf")
                || lower.contains("missing catalog")
                || lower.contains("missing pages")
            {
                ToolkitErrorKind::UnreadablePdf
            } else {
                ToolkitErrorKind::Unexpected
            }
        }
        _ => ToolkitErrorKind::Unexpected,
    }
}

fn classify_io_write_error(err: &std::io::Error) -> ToolkitErrorKind {
    match err.kind() {
        std::io::ErrorKind::PermissionDenied => ToolkitErrorKind::PermissionDenied,
        _ => ToolkitErrorKind::OutputWriteFailed,
    }
}

fn emit_toolkit_progress(
    tx: &Sender<WorkerEvent>,
    ctx: &egui::Context,
    request_id: u64,
    completed: usize,
    total: usize,
    stage: ToolkitProgressStage,
) {
    let _ = tx.send(WorkerEvent::ToolkitProgress {
        request_id,
        completed,
        total,
        stage,
    });
    ctx.request_repaint();
}

fn execute_toolkit_request(
    request_id: u64,
    req: ToolkitRequest,
    cancel: &AtomicBool,
    tx: &Sender<WorkerEvent>,
    ctx: &egui::Context,
) -> ToolkitOutcome {
    if cancel.load(Ordering::SeqCst) {
        return ToolkitOutcome::Cancelled {
            completed_count: 0,
            output_dir: None,
        };
    }

    match req {
        ToolkitRequest::Extract {
            input,
            output,
            page_spec,
        } => {
            emit_toolkit_progress(tx, ctx, request_id, 0, 1, ToolkitProgressStage::Extracting);
            match extract_pages_with_progress(&input, &output, &page_spec, cancel, |c, t| {
                emit_toolkit_progress(tx, ctx, request_id, c, t, ToolkitProgressStage::Extracting);
            }) {
                Ok(summary) => ToolkitOutcome::SingleOutput {
                    title: crate::trf!("已提取页面（{}）", "Extracted pages ({})", page_spec),
                    summary,
                },
                Err(YejianError::Cancelled) => ToolkitOutcome::Cancelled {
                    completed_count: 0,
                    output_dir: None,
                },
                Err(e) => ToolkitOutcome::Error(classify_toolkit_error(&e)),
            }
        }
        ToolkitRequest::Split {
            input,
            output_dir,
            mode,
        } => {
            let mut completed_parts = 0usize;
            emit_toolkit_progress(tx, ctx, request_id, 0, 0, ToolkitProgressStage::Splitting);
            match split_pdf_with_progress(&input, &output_dir, mode, cancel, |c, t| {
                completed_parts = c;
                emit_toolkit_progress(tx, ctx, request_id, c, t, ToolkitProgressStage::Splitting);
            }) {
                Ok(summaries) => ToolkitOutcome::MultiOutput {
                    title: crate::trf!(
                        "已拆分为 {} 个 PDF 文件",
                        "Split into {} PDF files",
                        summaries.len()
                    ),
                    summaries,
                },
                Err(YejianError::Cancelled) => ToolkitOutcome::Cancelled {
                    completed_count: completed_parts,
                    output_dir: (completed_parts > 0).then_some(output_dir),
                },
                Err(e) => ToolkitOutcome::Error(classify_toolkit_error(&e)),
            }
        }
        ToolkitRequest::Merge {
            inputs,
            output,
            add_bookmarks,
        } => {
            let refs: Vec<&std::path::Path> = inputs.iter().map(PathBuf::as_path).collect();
            emit_toolkit_progress(
                tx,
                ctx,
                request_id,
                0,
                inputs.len(),
                ToolkitProgressStage::Merging,
            );
            match merge_pdfs_with_progress(&refs, &output, add_bookmarks, cancel, |c, t| {
                emit_toolkit_progress(tx, ctx, request_id, c, t, ToolkitProgressStage::Merging);
            }) {
                Ok(summary) => ToolkitOutcome::SingleOutput {
                    title: crate::trf!(
                        "已将 {} 份文件合并为一个 PDF",
                        "Merged {} files into one PDF",
                        inputs.len()
                    ),
                    summary,
                },
                Err(YejianError::Cancelled) => ToolkitOutcome::Cancelled {
                    completed_count: 0,
                    output_dir: None,
                },
                Err(e) => ToolkitOutcome::Error(classify_toolkit_error(&e)),
            }
        }
        ToolkitRequest::Rotate {
            input,
            output,
            page_spec,
            delta_degrees,
        } => {
            emit_toolkit_progress(tx, ctx, request_id, 0, 0, ToolkitProgressStage::Rotating);
            match rotate_pages_and_save_with_progress(
                &input,
                &output,
                page_spec.as_deref(),
                delta_degrees,
                cancel,
                |c, t| {
                    emit_toolkit_progress(
                        tx,
                        ctx,
                        request_id,
                        c,
                        t,
                        ToolkitProgressStage::Rotating,
                    );
                },
            ) {
                Ok(summary) => ToolkitOutcome::SingleOutput {
                    title: crate::trf!(
                        "已旋转 {delta_degrees}° 并保存",
                        "Rotated {delta_degrees}° and saved"
                    ),
                    summary,
                },
                Err(YejianError::Cancelled) => ToolkitOutcome::Cancelled {
                    completed_count: 0,
                    output_dir: None,
                },
                Err(e) => ToolkitOutcome::Error(classify_toolkit_error(&e)),
            }
        }
        ToolkitRequest::ExportImages {
            doc,
            page_spec,
            dpi,
            format,
            theme,
            include_scene_bg,
            dim_percent,
            blur_px,
            output_dir,
        } => {
            let total = doc.page_count();
            let pages = match parse_page_ranges(&page_spec, total) {
                Ok(p) => p,
                Err(e) => return ToolkitOutcome::Error(classify_toolkit_error(&e)),
            };
            if let Err(e) = std::fs::create_dir_all(&output_dir) {
                return ToolkitOutcome::Error(classify_io_write_error(&e));
            }
            let stem = std::path::Path::new(doc.file_name())
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "page".to_string());
            let scale = (dpi.clamp(72, 600) as f32) / 72.0;
            let ext = format.as_str();
            let page_total = pages.len();
            let mut count = 0usize;
            emit_toolkit_progress(
                tx,
                ctx,
                request_id,
                0,
                page_total,
                ToolkitProgressStage::Exporting,
            );
            for p in pages {
                if cancel.load(Ordering::SeqCst) {
                    return ToolkitOutcome::Cancelled {
                        completed_count: count,
                        output_dir: (count > 0).then_some(output_dir),
                    };
                }
                let req = RenderPageRequest::at_scale(p, scale);
                match doc.render_page_themed(&req, &theme) {
                    Ok(bmp) => {
                        if cancel.load(Ordering::SeqCst) {
                            return ToolkitOutcome::Cancelled {
                                completed_count: count,
                                output_dir: (count > 0).then_some(output_dir),
                            };
                        }
                        let final_img = if let Some(bg) = include_scene_bg {
                            compose_page_on_scene(&bmp.image, bg, dim_percent, blur_px)
                        } else {
                            bmp.image
                        };
                        match encode_image(&final_img, format) {
                            Ok(enc) => {
                                if cancel.load(Ordering::SeqCst) {
                                    return ToolkitOutcome::Cancelled {
                                        completed_count: count,
                                        output_dir: (count > 0).then_some(output_dir),
                                    };
                                }
                                let out_path = output_dir.join(format!("{stem}_p{p:03}.{ext}"));
                                if let Err(e) = atomic_write_file(&out_path, &enc.bytes) {
                                    return ToolkitOutcome::Error(classify_toolkit_error(&e));
                                }
                                count += 1;
                                emit_toolkit_progress(
                                    tx,
                                    ctx,
                                    request_id,
                                    count,
                                    page_total,
                                    ToolkitProgressStage::Exporting,
                                );
                            }
                            Err(e) => return ToolkitOutcome::Error(classify_toolkit_error(&e)),
                        }
                    }
                    Err(e) => return ToolkitOutcome::Error(classify_toolkit_error(&e)),
                }
            }
            ToolkitOutcome::ExportedImages {
                output_dir,
                count,
                format,
            }
        }
        ToolkitRequest::Inspect { input } => {
            emit_toolkit_progress(tx, ctx, request_id, 0, 1, ToolkitProgressStage::Inspecting);
            match inspect_pdf_details(&input) {
                Ok(info) => {
                    if cancel.load(Ordering::SeqCst) {
                        return ToolkitOutcome::Cancelled {
                            completed_count: 0,
                            output_dir: None,
                        };
                    }
                    emit_toolkit_progress(
                        tx,
                        ctx,
                        request_id,
                        1,
                        1,
                        ToolkitProgressStage::Inspecting,
                    );
                    ToolkitOutcome::Inspected(Box::new(info))
                }
                Err(e) => ToolkitOutcome::Error(classify_toolkit_error(&e)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::app::SAMPLE_PDF_BYTES;
    use crate::cache::{FROST_BACKDROP_WIDTH, make_frost_backdrop};
    use crate::state::{DocumentTab, PERSIST_DEBOUNCE, PersistenceDebouncer};
    use yejian_core::{PageRotation, PdfEngine, merge_pdfs};

    /// Minimal valid 1-page RC4-128 encrypted PDF with user password `"yejian-test"`.
    const ENCRYPTED_PDF_BYTES: &[u8] = concat!(
        "%PDF-1.4\n",
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>\nendobj\n",
        "4 0 obj\n<< /Filter /Standard /V 2 /R 3 /Length 128 /P -4 ",
        "/O <895c1988262f85142fa6ad080e32f1bd7bf7997a72cad54daa3362219791f59e> ",
        "/U <d1816e6551e61de25c7195931a990bd000000000000000000000000000000000> >>\nendobj\n",
        "xref\n0 5\n",
        "0000000000 65535 f \n",
        "0000000009 00000 n \n",
        "0000000058 00000 n \n",
        "0000000115 00000 n \n",
        "0000000186 00000 n \n",
        "trailer\n<< /Size 5 /Root 1 0 R /Encrypt 4 0 R ",
        "/ID [<0123456789abcdef0123456789abcdef><0123456789abcdef0123456789abcdef>] >>\n",
        "startxref\n393\n%%EOF\n"
    )
    .as_bytes();

    struct TempTestDir(PathBuf);

    impl TempTestDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let n = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "yejian-desktop-worker-test-{label}-{}-{n}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp test dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempTestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn wait_for_event(
        pool: &mut RenderWorkerPool,
        timeout: Duration,
        mut predicate: impl FnMut(&WorkerEvent) -> bool,
    ) -> WorkerEvent {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            for ev in pool.drain_events() {
                if predicate(&ev) {
                    return ev;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("timed out waiting for worker event");
    }

    #[test]
    fn normalize_document_path_collapses_dot_segments() {
        let a = normalize_document_path(Path::new("/tmp/yejian/./sub/../doc.pdf"));
        let b = normalize_document_path(Path::new("/tmp/yejian/doc.pdf"));
        assert_eq!(a, b);
    }

    #[test]
    fn worker_open_document_success_deduplicates_and_precomputes_bundle() {
        let tmp = TempTestDir::new("open-ok");
        let pdf_path = tmp.path().join("sample.pdf");
        std::fs::write(&pdf_path, SAMPLE_PDF_BYTES).expect("write sample pdf");

        let memory_store = ReadingMemoryStore::new(tmp.path());
        let annotation_store = AnnotationStore::new(tmp.path());
        let engine = PdfEngine::auto();

        // Pre-seed reading memory & bookmark for this exact document key
        let expected_key = yejian_core::make_doc_key("sample.pdf", SAMPLE_PDF_BYTES.len() as u64);
        memory_store
            .save_document(
                &expected_key,
                DocumentMemoryPatch {
                    last_page: Some(2),
                    zoom: Some(135),
                    ..Default::default()
                },
            )
            .expect("seed memory");
        annotation_store
            .add_bookmark(&expected_key, 2, "Chapter 2".to_string())
            .expect("seed bookmark");

        let mut pool = RenderWorkerPool::new(egui::Context::default());
        let norm1 = normalize_document_path(&pdf_path);
        let norm2 = normalize_document_path(&tmp.path().join(".").join("sample.pdf"));
        assert_eq!(norm1, norm2);

        assert!(pool.submit_open_document(
            norm1.clone(),
            pdf_path.clone(),
            None,
            false,
            false,
            engine.clone(),
            annotation_store.clone(),
            memory_store.clone(),
        ));
        assert!(pool.has_pending_opens());
        assert!(pool.has_pending_visual_work(false, false));

        // Duplicate submission for the same normalized path must be ignored while in flight
        assert!(!pool.submit_open_document(
            norm2,
            pdf_path.clone(),
            None,
            false,
            false,
            engine,
            annotation_store,
            memory_store,
        ));

        let ev = wait_for_event(&mut pool, Duration::from_secs(10), |e| {
            matches!(e, WorkerEvent::DocumentOpened(_))
        });
        assert!(!pool.has_pending_opens());

        let WorkerEvent::DocumentOpened(bundle) = ev else {
            unreachable!();
        };
        assert_eq!(bundle.path, pdf_path);
        assert_eq!(bundle.page_sizes_pt.len(), bundle.doc.page_count() as usize);
        assert_eq!(bundle.annotations.bookmarks.len(), 1);
        assert_eq!(bundle.memory.as_ref().map(|m| m.last_page), Some(2));
        assert_eq!(bundle.memory.as_ref().and_then(|m| m.zoom), Some(135));

        // DocumentTab::new accepts pre-computed metadata without touching PDFium
        let tab = DocumentTab::new(
            1,
            bundle.doc,
            Some(bundle.path),
            bundle.page_sizes_pt,
            bundle.outline,
            bundle.annotations,
            crate::state::AppearanceState::default(),
        );
        assert_eq!(tab.page_sizes_pt.len(), tab.page_count() as usize);
    }

    #[test]
    fn worker_open_document_password_required_invalid_and_unlock() {
        let tmp = TempTestDir::new("open-pwd");
        let pdf_path = tmp.path().join("encrypted.pdf");
        std::fs::write(&pdf_path, ENCRYPTED_PDF_BYTES).expect("write encrypted pdf");

        let memory_store = ReadingMemoryStore::new(tmp.path());
        let annotation_store = AnnotationStore::new(tmp.path());
        let engine = PdfEngine::auto();
        let norm = normalize_document_path(&pdf_path);

        let mut pool = RenderWorkerPool::new(egui::Context::default());

        // 1. Missing password -> PasswordRequired
        assert!(pool.submit_open_document(
            norm.clone(),
            pdf_path.clone(),
            None,
            true,
            true,
            engine.clone(),
            annotation_store.clone(),
            memory_store.clone(),
        ));
        let ev = wait_for_event(&mut pool, Duration::from_secs(10), |e| {
            matches!(e, WorkerEvent::DocumentOpenFailed { .. })
        });
        assert!(matches!(
            ev,
            WorkerEvent::DocumentOpenFailed {
                error: OpenDocumentError::PasswordRequired,
                ..
            }
        ));
        assert!(!pool.has_pending_opens());

        // 2. Wrong password -> InvalidPassword
        assert!(pool.submit_open_document(
            norm.clone(),
            pdf_path.clone(),
            Some("wrong-pass".to_string()),
            true,
            true,
            engine.clone(),
            annotation_store.clone(),
            memory_store.clone(),
        ));
        let ev = wait_for_event(&mut pool, Duration::from_secs(10), |e| {
            matches!(e, WorkerEvent::DocumentOpenFailed { .. })
        });
        assert!(matches!(
            ev,
            WorkerEvent::DocumentOpenFailed {
                error: OpenDocumentError::InvalidPassword,
                ..
            }
        ));

        // 3. Valid password -> DocumentOpened
        assert!(pool.submit_open_document(
            norm,
            pdf_path,
            Some("yejian-test".to_string()),
            true,
            true,
            engine,
            annotation_store,
            memory_store,
        ));
        let ev = wait_for_event(&mut pool, Duration::from_secs(10), |e| {
            matches!(e, WorkerEvent::DocumentOpened(_))
        });
        let WorkerEvent::DocumentOpened(bundle) = ev else {
            unreachable!();
        };
        assert_eq!(bundle.doc.page_count(), 1);
        assert_eq!(bundle.page_sizes_pt.len(), 1);
    }

    #[test]
    fn worker_background_ready_produces_matching_frost_image() {
        let mut pool = RenderWorkerPool::new(egui::Context::default());
        let key = BackgroundCacheKey {
            preset_id: Some(BACKGROUNDS[0].id.to_string()),
            custom_image_rev: 0,
            width: 320,
            height: 240,
            dim_q: 150,
            blur_q: 40,
        };
        pool.submit_background(
            key.clone(),
            BackgroundRenderSpec::Preset(&BACKGROUNDS[0]),
            15.0,
            4.0,
        );

        let ev = wait_for_event(&mut pool, Duration::from_secs(10), |e| {
            matches!(e, WorkerEvent::BackgroundReady { .. })
        });
        let WorkerEvent::BackgroundReady {
            key: out_key,
            image,
            frost_image,
        } = ev
        else {
            unreachable!();
        };
        assert_eq!(out_key, key);
        assert_eq!(image.dimensions(), (320, 240));
        assert_eq!(frost_image.width(), FROST_BACKDROP_WIDTH);

        let expected_frost = make_frost_backdrop(&image);
        assert_eq!(frost_image.dimensions(), expected_frost.dimensions());
        assert_eq!(frost_image.as_raw(), expected_frost.as_raw());
    }

    #[test]
    fn debounced_persist_memory_coalesces_writes_and_flushes_on_exit() {
        let tmp = TempTestDir::new("persist-debounce");
        let memory_store = ReadingMemoryStore::new(tmp.path());
        let mut pool = RenderWorkerPool::new(egui::Context::default());
        let mut debouncer = PersistenceDebouncer::default();
        let t0 = Instant::now();

        // Simulate 2 seconds of rapid slider drags (120 Hz -> 240 frames)
        let mut submitted_jobs = 0usize;
        for frame in 0..240u64 {
            let now = t0 + Duration::from_micros(frame * 8_333);
            debouncer.mark_global_dirty(now);
            debouncer.mark_tab_dirty(now);
            if debouncer.take_if_due(now).is_some() {
                submitted_jobs += 1;
            }
        }
        assert_eq!(submitted_jobs, 0);
        assert!(
            !memory_store.storage_path().exists(),
            "reading-memory.json must not be written during active drag"
        );

        // After 300 ms debounce window, emit one coalesced PersistMemory job
        let flush_time = t0 + Duration::from_micros(239 * 8_333) + PERSIST_DEBOUNCE;
        let (save_prefs, save_tab) = debouncer
            .take_if_due(flush_time)
            .expect("debounce window should expire");
        assert!(save_prefs && save_tab);

        pool.submit_persist_memory(
            memory_store.clone(),
            Some(GlobalPreferencesPatch {
                dim_percent: Some(32.5),
                blur_px: Some(6.0),
                contrast: Some(1.15),
                ..Default::default()
            }),
            Some((
                "demo.pdf::1024".to_string(),
                DocumentMemoryPatch {
                    last_page: Some(5),
                    contrast: Some(1.15),
                    ..Default::default()
                },
            )),
        );
        let _ = wait_for_event(&mut pool, Duration::from_secs(10), |e| {
            matches!(e, WorkerEvent::PersistDone)
        });

        let prefs = memory_store.get_preferences();
        assert!((prefs.dim_percent - 32.5).abs() < 0.01);
        assert!((prefs.blur_px - 6.0).abs() < 0.01);
        assert_eq!(
            memory_store
                .get_document("demo.pdf::1024")
                .map(|d| d.last_page),
            Some(5)
        );

        // Simulate quitting mid-debounce: synchronous flush via take_all() preserves latest value
        let t1 = flush_time + Duration::from_millis(50);
        debouncer.mark_global_dirty(t1);
        assert_eq!(debouncer.take_if_due(t1 + Duration::from_millis(100)), None);
        let (sync_prefs, sync_tab) = debouncer
            .take_all()
            .expect("exit flush must capture pending dirty prefs");
        assert!(sync_prefs && !sync_tab);
        memory_store
            .save_preferences(GlobalPreferencesPatch {
                dim_percent: Some(45.0),
                ..Default::default()
            })
            .expect("sync flush on exit");
        assert!((memory_store.get_preferences().dim_percent - 45.0).abs() < 0.01);
    }

    #[test]
    fn bump_viewport_render_generation_preserves_open_document_and_in_flight_opens() {
        let tmp = TempTestDir::new("open-not-pruned");
        let pdf_path = tmp.path().join("sample.pdf");
        std::fs::write(&pdf_path, SAMPLE_PDF_BYTES).expect("write sample pdf");
        let norm = normalize_document_path(&pdf_path);

        let memory_store = ReadingMemoryStore::new(tmp.path());
        let annotation_store = AnnotationStore::new(tmp.path());
        let engine = PdfEngine::auto();

        let mut pool = RenderWorkerPool::new(egui::Context::default());
        {
            let (lock, cvar) = &*pool.interactive_queue;
            let mut q = lock.lock().unwrap();
            q.shutdown = true;
            cvar.notify_all();
        }
        thread::sleep(Duration::from_millis(20));

        assert!(pool.submit_open_document(
            norm.clone(),
            pdf_path.clone(),
            None,
            true,
            true,
            engine.clone(),
            annotation_store.clone(),
            memory_store.clone(),
        ));
        let doc = open_sample_doc();
        pool.submit_page(
            page_key(1, 1, 700),
            doc,
            RenderPageRequest::at_width(1, 700),
            test_theme(),
            JobPriority::High,
            true,
        );

        pool.bump_viewport_render_generation();

        assert!(pool.in_flight_pages.is_empty());
        assert!(pool.in_flight_opens.contains(&norm));
        {
            let q = pool.interactive_queue.0.lock().unwrap();
            assert_eq!(q.high.len(), 1);
            assert!(matches!(
                q.high.front(),
                Some(WorkerJob::OpenDocument { normalized_path, .. }) if *normalized_path == norm
            ));
        }

        // Also verify OpenDocument runs end-to-end on live interactive lane even after viewport bump
        let mut live_pool = RenderWorkerPool::new(egui::Context::default());
        assert!(live_pool.submit_open_document(
            norm,
            pdf_path,
            None,
            true,
            true,
            engine,
            annotation_store,
            memory_store,
        ));
        live_pool.bump_viewport_render_generation();
        let ev = wait_for_event(&mut live_pool, Duration::from_secs(10), |e| {
            matches!(e, WorkerEvent::DocumentOpened(_))
        });
        assert!(matches!(ev, WorkerEvent::DocumentOpened(_)));
        assert!(!live_pool.has_pending_opens());
    }

    #[test]
    fn persist_memory_routes_to_batch_lane_and_cancel_prevents_stale_overwrite() {
        let tmp = TempTestDir::new("persist-batch");
        let memory_store = ReadingMemoryStore::new(tmp.path());
        let mut pool = RenderWorkerPool::new(egui::Context::default());

        {
            let (lock, cvar) = &*pool.batch_queue;
            let mut q = lock.lock().unwrap();
            q.shutdown = true;
            cvar.notify_all();
        }
        thread::sleep(Duration::from_millis(20));

        pool.submit_persist_memory(
            memory_store.clone(),
            Some(GlobalPreferencesPatch {
                dim_percent: Some(12.0),
                ..Default::default()
            }),
            Some((
                "tab1.pdf::100".to_string(),
                DocumentMemoryPatch {
                    last_page: Some(2),
                    ..Default::default()
                },
            )),
        );
        {
            let iq = pool.interactive_queue.0.lock().unwrap();
            assert!(iq.high.is_empty() && iq.normal.is_empty() && iq.low.is_empty());
            let bq = pool.batch_queue.0.lock().unwrap();
            assert_eq!(bq.low.len(), 1);
            assert!(matches!(bq.low.front(), Some(WorkerJob::PersistMemory { .. })));
        }

        // Cancelling tab1.pdf::100 strips document patch while keeping preferences intact
        pool.cancel_doc_persistence("tab1.pdf::100");
        {
            let bq = pool.batch_queue.0.lock().unwrap();
            assert_eq!(bq.low.len(), 1);
            assert!(matches!(
                bq.low.front(),
                Some(WorkerJob::PersistMemory {
                    preferences: Some(_),
                    document: None,
                    ..
                })
            ));
        }

        // Cancelling all persistence removes queued PersistMemory jobs completely
        pool.cancel_all_persistence();
        {
            let bq = pool.batch_queue.0.lock().unwrap();
            assert!(bq.low.is_empty());
        }
    }

    fn test_theme() -> ThemeRenderOptions {
        ThemeRenderOptions::new(yejian_core::resolve_paper_ink(None, None, None).unwrap())
    }

    fn sample_pdf_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("mcp")
            .join("assets")
            .join("sample-yejian.pdf")
    }

    fn open_sample_doc() -> YejianDocument {
        PdfEngine::auto()
            .open_file(&sample_pdf_path(), None)
            .expect("open sample pdf")
    }

    fn make_20_page_doc() -> (YejianDocument, PathBuf) {
        let sample = sample_pdf_path();
        let engine = PdfEngine::auto();
        let base_doc = engine.open_file(&sample, None).expect("open sample pdf");
        let base_pages = base_doc.page_count().max(1);
        let copies = (20usize).div_ceil(base_pages as usize);
        let out_path = std::env::temp_dir().join(format!(
            "yejian-worker-bench-20p-{}.pdf",
            std::process::id()
        ));
        let inputs: Vec<&std::path::Path> = std::iter::repeat_n(sample.as_path(), copies).collect();
        merge_pdfs(&inputs, &out_path, false).expect("merge 20-page pdf");
        let doc = engine.open_file(&out_path, None).expect("open merged pdf");
        assert!(doc.page_count() >= 20);
        (doc, out_path)
    }

    fn page_key(doc_id: u64, page: u32, phys_width: u32) -> PageCacheKey {
        PageCacheKey {
            doc_id,
            page,
            phys_width,
            rotation: PageRotation::Deg0,
            theme_sig: 0,
        }
    }

    fn tile_key(doc_id: u64, page: u32, tile_x: u32, scale_milli: u32) -> TileCacheKey {
        TileCacheKey {
            doc_id,
            page,
            scale_milli,
            tile_x,
            tile_y: 0,
            tile_w: 512,
            tile_h: 512,
            rotation: PageRotation::Deg0,
            theme_sig: 0,
        }
    }

    fn thumb_key(doc_id: u64, page: u32) -> ThumbCacheKey {
        ThumbCacheKey {
            doc_id,
            page,
            phys_width: 160,
            rotation: PageRotation::Deg0,
            theme_sig: 0,
        }
    }

    fn bg_key(blur_q: u16, width: u32, height: u32) -> BackgroundCacheKey {
        BackgroundCacheKey {
            preset_id: Some(BACKGROUNDS[0].id.to_string()),
            custom_image_rev: 0,
            width,
            height,
            dim_q: 200,
            blur_q,
        }
    }

    fn wait_for_page(
        pool: &mut RenderWorkerPool,
        target: PageCacheKey,
        timeout: Duration,
    ) -> Duration {
        let start = Instant::now();
        while start.elapsed() < timeout {
            for ev in pool.drain_events() {
                if let WorkerEvent::FullPageReady { key, .. } = ev
                    && key == target
                {
                    return start.elapsed();
                }
            }
            thread::sleep(Duration::from_millis(1));
        }
        panic!("timed out waiting for page {target:?}");
    }

    #[test]
    fn interactive_high_jobs_execute_lifo_and_normal_low_fifo() {
        let doc = open_sample_doc();
        let theme = test_theme();
        let mut q = SharedQueue::new(true);

        for p in 1..=3u32 {
            q.high.push_back(WorkerJob::FullPage {
                key: page_key(1, p, 400),
                doc: doc.clone(),
                req: RenderPageRequest::at_width(1, 400),
                theme: theme.clone(),
                generation: 1,
                is_visible: true,
            });
        }
        for p in 10..=11u32 {
            q.normal.push_back(WorkerJob::FullPage {
                key: page_key(1, p, 400),
                doc: doc.clone(),
                req: RenderPageRequest::at_width(1, 400),
                theme: theme.clone(),
                generation: 1,
                is_visible: false,
            });
        }
        for p in 20..=21u32 {
            q.low.push_back(WorkerJob::FullPage {
                key: page_key(1, p, 400),
                doc: doc.clone(),
                req: RenderPageRequest::at_width(1, 400),
                theme: theme.clone(),
                generation: 1,
                is_visible: false,
            });
        }

        let mut order = Vec::new();
        while let Some(job) = q.pop_next() {
            if let WorkerJob::FullPage { key, .. } = job {
                order.push(key.page);
            }
        }
        // High drains LIFO (3, 2, 1), then Normal FIFO (10, 11), then Low FIFO (20, 21)
        assert_eq!(order, vec![3, 2, 1, 10, 11, 20, 21]);

        // Batch queue keeps High FIFO
        let mut batch_q = SharedQueue::new(false);
        for blur in [10u16, 20, 30] {
            batch_q.high.push_back(WorkerJob::Background {
                key: bg_key(blur, 64, 64),
                spec: BackgroundRenderSpec::Preset(&BACKGROUNDS[0]),
                dim_percent: 20.0,
                blur_px: blur as f32,
                generation: 1,
            });
        }
        let mut batch_order = Vec::new();
        while let Some(job) = batch_q.pop_next() {
            if let WorkerJob::Background { key, .. } = job {
                batch_order.push(key.blur_q);
            }
        }
        assert_eq!(batch_order, vec![10, 20, 30]);
    }

    #[test]
    fn promote_queued_visible_page_and_tile_moves_to_back_of_high() {
        let doc = open_sample_doc();
        let theme = test_theme();
        let mut pool = RenderWorkerPool::new(egui::Context::default());

        // Hold interactive queue lock while checking promotion order without worker interference
        // by shutting down workers or pausing? Instead, test directly on an idle pool with
        // locked queue: submit_page locks interactive_queue, so we can test promotion by
        // using a pool whose workers are stopped first.
        {
            let (lock, cvar) = &*pool.interactive_queue;
            let mut q = lock.lock().unwrap();
            q.shutdown = true;
            cvar.notify_all();
        }
        // Wait for interactive threads to exit while keeping batch thread alive
        thread::sleep(Duration::from_millis(20));

        let k1 = page_key(1, 1, 500);
        let k2 = page_key(1, 2, 500);
        let k3 = page_key(1, 3, 500);

        pool.submit_page(
            k1,
            doc.clone(),
            RenderPageRequest::at_width(1, 500),
            theme.clone(),
            JobPriority::Low,
            false,
        );
        pool.submit_page(
            k2,
            doc.clone(),
            RenderPageRequest::at_width(1, 500),
            theme.clone(),
            JobPriority::High,
            true,
        );
        pool.submit_page(
            k3,
            doc.clone(),
            RenderPageRequest::at_width(1, 500),
            theme.clone(),
            JobPriority::High,
            true,
        );

        // Re-submit k1 as visible: should promote from low -> back of high with is_visible=true
        pool.submit_page(
            k1,
            doc.clone(),
            RenderPageRequest::at_width(1, 500),
            theme.clone(),
            JobPriority::High,
            true,
        );
        assert!(pool.in_flight_visible_pages.contains(&k1));

        // Re-submit k2 as visible: should move from earlier in high -> back of high
        pool.submit_page(
            k2,
            doc.clone(),
            RenderPageRequest::at_width(1, 500),
            theme.clone(),
            JobPriority::High,
            true,
        );

        {
            let mut q = pool.interactive_queue.0.lock().unwrap();
            assert!(q.low.is_empty());
            let mut popped = Vec::new();
            while let Some(WorkerJob::FullPage {
                key, is_visible, ..
            }) = q.pop_next()
            {
                popped.push((key.page, is_visible));
            }
            assert_eq!(popped, vec![(2, true), (1, true), (3, true)]);
        }

        // Same promotion check for tiles
        let t1 = tile_key(1, 1, 0, 3000);
        let t2 = tile_key(1, 1, 512, 3000);
        pool.submit_tile(
            t1,
            doc.clone(),
            RenderTileRequest::new(1, 3.0, 0, 0, 512, 512),
            theme.clone(),
            JobPriority::Low,
            false,
        );
        pool.submit_tile(
            t2,
            doc.clone(),
            RenderTileRequest::new(1, 3.0, 512, 0, 512, 512),
            theme.clone(),
            JobPriority::High,
            true,
        );
        pool.submit_tile(
            t1,
            doc,
            RenderTileRequest::new(1, 3.0, 0, 0, 512, 512),
            theme,
            JobPriority::High,
            true,
        );
        assert!(pool.in_flight_visible_tiles.contains(&t1));
        {
            let mut q = pool.interactive_queue.0.lock().unwrap();
            assert!(q.low.is_empty());
            let first = q.pop_next().unwrap();
            assert!(matches!(first, WorkerJob::Tile { key, .. } if key == t1));
            let second = q.pop_next().unwrap();
            assert!(matches!(second, WorkerJob::Tile { key, .. } if key == t2));
        }
    }

    #[test]
    fn interactive_high_queue_cap_prunes_oldest_and_clears_in_flight() {
        let doc = open_sample_doc();
        let theme = test_theme();
        let mut pool = RenderWorkerPool::new(egui::Context::default());
        {
            let (lock, cvar) = &*pool.interactive_queue;
            let mut q = lock.lock().unwrap();
            q.shutdown = true;
            cvar.notify_all();
        }
        thread::sleep(Duration::from_millis(20));

        let total = (INTERACTIVE_HIGH_QUEUE_CAP + 8) as u32;
        for i in 1..=total {
            pool.submit_page(
                page_key(1, i, 600),
                doc.clone(),
                RenderPageRequest::at_width(1, 600),
                theme.clone(),
                JobPriority::High,
                true,
            );
        }

        {
            let q = pool.interactive_queue.0.lock().unwrap();
            assert_eq!(q.high.len(), INTERACTIVE_HIGH_QUEUE_CAP);
        }
        assert_eq!(pool.in_flight_pages.len(), INTERACTIVE_HIGH_QUEUE_CAP);
        assert_eq!(
            pool.in_flight_visible_pages.len(),
            INTERACTIVE_HIGH_QUEUE_CAP
        );
        // Oldest 8 pages must have been pruned from in-flight sets so they are not wedged
        for dropped_page in 1..=8u32 {
            assert!(
                !pool
                    .in_flight_pages
                    .contains(&page_key(1, dropped_page, 600))
            );
            assert!(
                !pool
                    .in_flight_visible_pages
                    .contains(&page_key(1, dropped_page, 600))
            );
        }
        // Newest 16 pages must remain in-flight
        for kept_page in 9..=total {
            assert!(pool.in_flight_pages.contains(&page_key(1, kept_page, 600)));
            assert!(
                pool.in_flight_visible_pages
                    .contains(&page_key(1, kept_page, 600))
            );
        }
    }

    #[test]
    fn bump_viewport_render_generation_prunes_pages_and_tiles_but_preserves_thumbnails() {
        let doc = open_sample_doc();
        let theme = test_theme();
        let mut pool = RenderWorkerPool::new(egui::Context::default());

        // Stop interactive workers to deterministically inspect queue pruning first
        {
            let (lock, cvar) = &*pool.interactive_queue;
            let mut q = lock.lock().unwrap();
            q.shutdown = true;
            cvar.notify_all();
        }
        thread::sleep(Duration::from_millis(20));

        let pk = page_key(1, 1, 700);
        let tk = tile_key(1, 1, 0, 3000);
        let thk = thumb_key(1, 1);

        pool.submit_page(
            pk,
            doc.clone(),
            RenderPageRequest::at_width(1, 700),
            theme.clone(),
            JobPriority::High,
            true,
        );
        pool.submit_tile(
            tk,
            doc.clone(),
            RenderTileRequest::new(1, 3.0, 0, 0, 512, 512),
            theme.clone(),
            JobPriority::High,
            true,
        );
        pool.submit_thumbnail(
            thk,
            doc.clone(),
            RenderPageRequest::at_width(1, 160),
            theme.clone(),
        );

        let prev_gen = pool.current_render_generation();
        let next_gen = pool.bump_viewport_render_generation();
        assert_eq!(next_gen, prev_gen + 1);

        // Pages and tiles must be pruned from queue and in_flight sets
        assert!(pool.in_flight_pages.is_empty());
        assert!(pool.in_flight_visible_pages.is_empty());
        assert!(pool.in_flight_tiles.is_empty());
        assert!(pool.in_flight_visible_tiles.is_empty());
        // Thumbnails must be preserved in both queue and in_flight_thumbs
        assert!(pool.in_flight_thumbs.contains(&thk));
        {
            let q = pool.interactive_queue.0.lock().unwrap();
            assert!(q.high.is_empty());
            assert_eq!(q.normal.len(), 1);
            assert!(
                matches!(q.normal.front(), Some(WorkerJob::Thumbnail { key, .. }) if *key == thk)
            );
        }

        // Also verify end-to-end on a live pool that a thumbnail submitted before
        // bump_viewport_render_generation still completes with ThumbnailReady.
        let mut live_pool = RenderWorkerPool::new(egui::Context::default());
        live_pool.submit_thumbnail(thk, doc, RenderPageRequest::at_width(1, 160), theme);
        live_pool.bump_viewport_render_generation();

        let start = Instant::now();
        let mut thumb_ready = false;
        while start.elapsed() < Duration::from_secs(15) {
            for ev in live_pool.drain_events() {
                match ev {
                    WorkerEvent::ThumbnailReady { key, .. } if key == thk => {
                        thumb_ready = true;
                        break;
                    }
                    WorkerEvent::ThumbnailFailed { key } if key == thk => {
                        panic!("thumbnail should not be cancelled by viewport zoom invalidation");
                    }
                    _ => {}
                }
            }
            if thumb_ready {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(
            thumb_ready,
            "expected ThumbnailReady after viewport zoom invalidation"
        );
        assert!(!live_pool.in_flight_thumbs.contains(&thk));
    }

    #[test]
    fn bump_bg_generation_prunes_stale_background_jobs_from_batch_queue() {
        let mut pool = RenderWorkerPool::new(egui::Context::default());
        {
            let (lock, cvar) = &*pool.batch_queue;
            let mut q = lock.lock().unwrap();
            q.shutdown = true;
            cvar.notify_all();
        }
        thread::sleep(Duration::from_millis(20));

        for blur in [10u16, 20, 30] {
            pool.submit_background(
                bg_key(blur, 320, 240),
                BackgroundRenderSpec::Preset(&BACKGROUNDS[0]),
                20.0,
                blur as f32,
            );
        }
        assert_eq!(pool.in_flight_bg.len(), 3);
        {
            let q = pool.batch_queue.0.lock().unwrap();
            assert_eq!(q.high.len(), 3);
        }

        pool.bump_bg_generation();
        assert!(pool.in_flight_bg.is_empty());
        {
            let q = pool.batch_queue.0.lock().unwrap();
            assert!(q.high.is_empty());
        }

        // New background job at latest generation stays queued
        let newest = bg_key(40, 320, 240);
        pool.submit_background(
            newest.clone(),
            BackgroundRenderSpec::Preset(&BACKGROUNDS[0]),
            20.0,
            40.0,
        );
        assert!(pool.in_flight_bg.contains(&newest));
        {
            let q = pool.batch_queue.0.lock().unwrap();
            assert_eq!(q.high.len(), 1);
        }
    }

    #[test]
    fn submit_search_deduplicates_queued_searches_and_skips_superseded() {
        let doc = open_sample_doc();
        let mut pool = RenderWorkerPool::new(egui::Context::default());
        {
            let (lock, cvar) = &*pool.batch_queue;
            let mut q = lock.lock().unwrap();
            q.shutdown = true;
            cvar.notify_all();
        }
        thread::sleep(Duration::from_millis(20));

        pool.submit_search(1, doc.clone(), SearchOptions::literal("a"), 1);
        pool.submit_search(1, doc.clone(), SearchOptions::literal("ab"), 2);
        pool.submit_search(2, doc.clone(), SearchOptions::literal("other"), 3);
        pool.submit_search(1, doc.clone(), SearchOptions::literal("abc"), 4);

        assert!(pool.is_search_busy());
        {
            let q = pool.batch_queue.0.lock().unwrap();
            let doc1_reqs: Vec<u64> = q
                .high
                .iter()
                .filter_map(|j| match j {
                    WorkerJob::Search {
                        doc_id: 1,
                        request_id,
                        ..
                    } => Some(*request_id),
                    _ => None,
                })
                .collect();
            let doc2_reqs: Vec<u64> = q
                .high
                .iter()
                .filter_map(|j| match j {
                    WorkerJob::Search {
                        doc_id: 2,
                        request_id,
                        ..
                    } => Some(*request_id),
                    _ => None,
                })
                .collect();
            // Only the newest request for doc 1 should remain; doc 2 stays intact
            assert_eq!(doc1_reqs, vec![4]);
            assert_eq!(doc2_reqs, vec![3]);
        }

        // Live pool check: submit rapid searches for same doc and verify final request completes
        // and clears is_search_busy().
        let mut live_pool = RenderWorkerPool::new(egui::Context::default());
        live_pool.submit_search(1, doc.clone(), SearchOptions::literal("PDF"), 10);
        live_pool.submit_search(1, doc.clone(), SearchOptions::literal("Yejian"), 11);
        live_pool.submit_search(1, doc, SearchOptions::literal("the"), 12);

        let start = Instant::now();
        let mut saw_latest = false;
        while start.elapsed() < Duration::from_secs(15) {
            for ev in live_pool.drain_events() {
                if let WorkerEvent::SearchDone {
                    doc_id: 1,
                    request_id: 12,
                    ..
                } = ev
                {
                    saw_latest = true;
                }
            }
            if saw_latest && !live_pool.is_search_busy() {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(saw_latest, "expected latest search request_id=12 to finish");
        assert!(!live_pool.is_search_busy());
    }

    #[test]
    fn batch_job_does_not_block_interactive_render_lane() {
        let doc = open_sample_doc();
        let theme = test_theme();
        let mut pool = RenderWorkerPool::new(egui::Context::default());

        // Warm up PDFium
        let warm = page_key(1, 1, 600);
        pool.submit_page(
            warm,
            doc.clone(),
            RenderPageRequest::at_width(1, 600),
            theme.clone(),
            JobPriority::High,
            true,
        );
        let _ = wait_for_page(&mut pool, warm, Duration::from_secs(15));

        // Occupy the batch lane with enough 2560x1440 Gaussian blur background jobs to outlast
        // the interactive page render even under release-mode Rayon + LUT optimizations.
        for i in 0..16u16 {
            pool.submit_background(
                bg_key(240 + i, 2560, 1440),
                BackgroundRenderSpec::Preset(&BACKGROUNDS[0]),
                20.0,
                24.0,
            );
        }
        thread::sleep(Duration::from_millis(5));

        // Submit an interactive FullPage render while batch thread is busy
        let interactive_key = page_key(1, 1, 900);
        pool.submit_page(
            interactive_key,
            doc,
            RenderPageRequest::at_width(1, 900),
            theme,
            JobPriority::High,
            true,
        );
        let page_latency = wait_for_page(&mut pool, interactive_key, Duration::from_secs(15));

        // Interactive page must finish while background blur is still in flight on batch lane
        assert!(
            !pool.in_flight_bg.is_empty(),
            "expected batch background blur to still be running when interactive page completed ({page_latency:?})"
        );
        assert!(
            page_latency < Duration::from_millis(500),
            "interactive render was blocked by batch lane: {page_latency:?}"
        );
    }

    #[test]
    fn three_flow_latency_benchmark() {
        let (doc, tmp_path) = make_20_page_doc();
        let theme = test_theme();

        // Warm up backend + measure single-page O(1) reference
        let single = {
            let mut pool = RenderWorkerPool::new(egui::Context::default());
            let key = page_key(1, 1, 900);
            pool.submit_page(
                key,
                doc.clone(),
                RenderPageRequest::at_width(1, 900),
                theme.clone(),
                JobPriority::High,
                true,
            );
            let elapsed = wait_for_page(&mut pool, key, Duration::from_secs(30));
            println!("[POST-FIX] Single page reference: {elapsed:?}");
            elapsed
        };

        // Flow 1: 20 sequential high-priority pages -> final page (page 20)
        let flow1 = {
            let mut pool = RenderWorkerPool::new(egui::Context::default());
            let mut last_key = None;
            for page in 1..=20u32 {
                let key = page_key(1, page, 900);
                pool.submit_page(
                    key,
                    doc.clone(),
                    RenderPageRequest::at_width(page, 900),
                    theme.clone(),
                    JobPriority::High,
                    true,
                );
                last_key = Some(key);
            }
            let elapsed = wait_for_page(&mut pool, last_key.unwrap(), Duration::from_secs(30));
            println!("[POST-FIX] Flow 1 (20-page scroll -> page 20): {elapsed:?}");
            elapsed
        };

        // Flow 2: 15 rapid zoom updates with viewport invalidation -> final zoom width
        let flow2 = {
            let mut pool = RenderWorkerPool::new(egui::Context::default());
            let mut last_key = None;
            for step in 0..15u32 {
                let width = 600 + step * 40;
                pool.bump_viewport_render_generation();
                let key = page_key(1, 1, width);
                pool.submit_page(
                    key,
                    doc.clone(),
                    RenderPageRequest::at_width(1, width),
                    theme.clone(),
                    JobPriority::High,
                    true,
                );
                last_key = Some(key);
            }
            let elapsed = wait_for_page(&mut pool, last_key.unwrap(), Duration::from_secs(30));
            println!("[POST-FIX] Flow 2 (15-frame zoom -> final width): {elapsed:?}");
            elapsed
        };

        // Flow 3: FullPage while Background blur jobs are running on batch lane
        let flow3 = {
            let mut pool = RenderWorkerPool::new(egui::Context::default());
            for i in 0..2u16 {
                pool.submit_background(
                    bg_key(240 + i, 1920, 1080),
                    BackgroundRenderSpec::Preset(&BACKGROUNDS[0]),
                    20.0,
                    24.0,
                );
            }
            thread::sleep(Duration::from_millis(15));
            let key = page_key(1, 1, 900);
            pool.submit_page(
                key,
                doc.clone(),
                RenderPageRequest::at_width(1, 900),
                theme,
                JobPriority::High,
                true,
            );
            let elapsed = wait_for_page(&mut pool, key, Duration::from_secs(30));
            println!("[POST-FIX] Flow 3 (FullPage during Background blur): {elapsed:?}");
            elapsed
        };

        let _ = std::fs::remove_file(tmp_path);

        // Regression guards: all three flows must stay bounded near O(1) render time
        // (well below baseline O(S) ~234ms, O(Z) ~251ms, and batch-blocked ~2307ms)
        let o1_bound = (single * 6).max(Duration::from_millis(200));
        assert!(
            flow1 < o1_bound,
            "Flow 1 (20-page scroll) exceeded O(1) bound: {flow1:?} >= {o1_bound:?}"
        );
        assert!(
            flow2 < o1_bound,
            "Flow 2 (15-frame zoom) exceeded O(1) bound: {flow2:?} >= {o1_bound:?}"
        );
        assert!(
            flow3 < Duration::from_millis(500),
            "Flow 3 (FullPage during Background blur) exceeded lane-isolation bound: {flow3:?}"
        );
    }

    #[test]
    fn persist_annotations_executes_fifo_on_batch_lane_and_drains_queued_ops() {
        use yejian_core::{InkStroke, InkTool};

        let tmp = TempTestDir::new("persist-annotations");
        let store = AnnotationStore::new(tmp.path());
        let doc = "notes.pdf::4096".to_string();
        let mut pool = RenderWorkerPool::new(egui::Context::default());

        let s1 = InkStroke::new(1, InkTool::Pen, "#1F2328", 0.0026, vec![[0.1, 0.2, 0.5]]);
        let s2 = InkStroke::new(1, InkTool::Pen, "#C8463A", 0.0026, vec![[0.3, 0.4, 0.5]]);
        let ops = vec![
            AnnotationMutation::AddInk {
                doc_key: doc.clone(),
                stroke: s1.clone(),
            },
            AnnotationMutation::AddInk {
                doc_key: doc.clone(),
                stroke: s2.clone(),
            },
            AnnotationMutation::RemoveInk {
                doc_key: doc.clone(),
                ids: vec![s1.id.clone()],
            },
        ];

        pool.submit_persist_annotations(store.clone(), ops, false);
        assert!(pool.has_in_flight_annotation_persist());
        let ev = wait_for_event(&mut pool, Duration::from_secs(10), |e| {
            matches!(e, WorkerEvent::AnnotationsPersisted { is_retry: false })
        });
        assert!(matches!(
            ev,
            WorkerEvent::AnnotationsPersisted { is_retry: false }
        ));
        assert!(!pool.has_in_flight_annotation_persist());

        let loaded = store.get_document_annotations(&doc);
        assert_eq!(loaded.ink.len(), 1);
        assert_eq!(loaded.ink[0].id, s2.id);

        // Verify queued batches are extracted in FIFO order by take_pending_annotation_ops_and_wait.
        {
            let (lock, cvar) = &*pool.batch_queue;
            let mut q = lock.lock().unwrap();
            q.shutdown = true;
            cvar.notify_all();
        }
        thread::sleep(Duration::from_millis(20));

        let s3 = InkStroke::new(2, InkTool::Pen, "#1F2328", 0.0026, vec![[0.5, 0.6, 0.5]]);
        let s4 = InkStroke::new(2, InkTool::Pen, "#1F2328", 0.0026, vec![[0.7, 0.8, 0.5]]);
        pool.submit_persist_annotations(
            store.clone(),
            vec![AnnotationMutation::AddInk {
                doc_key: doc.clone(),
                stroke: s3.clone(),
            }],
            false,
        );
        pool.submit_persist_annotations(
            store,
            vec![AnnotationMutation::AddInk {
                doc_key: doc,
                stroke: s4.clone(),
            }],
            false,
        );

        let (drained, err) = pool.take_pending_annotation_ops_and_wait();
        assert!(err.is_none());
        assert!(!pool.has_in_flight_annotation_persist());
        assert_eq!(drained.len(), 2);
        match (&drained[0], &drained[1]) {
            (
                AnnotationMutation::AddInk { stroke: a, .. },
                AnnotationMutation::AddInk { stroke: b, .. },
            ) => {
                assert_eq!(a.id, s3.id);
                assert_eq!(b.id, s4.id);
            }
            _ => panic!("expected two AddInk mutations in FIFO order"),
        }
    }

    #[test]
    fn classify_toolkit_error_maps_all_major_error_categories() {
        assert_eq!(
            classify_toolkit_error(&YejianError::InvalidPageRange {
                spec: "99".to_string(),
                reason: "out of range".to_string(),
            }),
            ToolkitErrorKind::InvalidPageRange
        );
        assert_eq!(
            classify_toolkit_error(&YejianError::PageOutOfRange {
                page: 5,
                total_pages: 2,
            }),
            ToolkitErrorKind::InvalidPageRange
        );
        assert_eq!(
            classify_toolkit_error(&YejianError::PasswordRequired),
            ToolkitErrorKind::EncryptedPdf
        );
        assert_eq!(
            classify_toolkit_error(&YejianError::InvalidPdf("bad header".to_string())),
            ToolkitErrorKind::UnreadablePdf
        );
        assert_eq!(
            classify_toolkit_error(&YejianError::import(ImportErrorKind::EmptyBook)),
            ToolkitErrorKind::Import(ImportErrorKind::EmptyBook)
        );
        assert_eq!(
            classify_toolkit_error(&YejianError::ProtectedBook),
            ToolkitErrorKind::ProtectedBook
        );
        assert_eq!(
            classify_toolkit_error(&YejianError::PathDenied {
                path: "/etc/passwd".to_string(),
            }),
            ToolkitErrorKind::PathDenied
        );
        assert_eq!(
            classify_toolkit_error(&YejianError::Image("encode failed".to_string())),
            ToolkitErrorKind::ImageEncodeFailed
        );
        assert_eq!(
            classify_toolkit_error(&YejianError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "missing"
            ))),
            ToolkitErrorKind::FileNotFound
        );
        assert_eq!(
            classify_toolkit_error(&YejianError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "denied"
            ))),
            ToolkitErrorKind::PermissionDenied
        );
        assert_eq!(
            classify_toolkit_error(&YejianError::Toolkit("Cannot split an empty PDF".to_string())),
            ToolkitErrorKind::EmptyInput
        );
        assert_eq!(
            classify_toolkit_error(&YejianError::Toolkit(
                "Failed to write output PDF".to_string()
            )),
            ToolkitErrorKind::OutputWriteFailed
        );
    }

    #[test]
    fn toolkit_progress_events_and_cooperative_cancellation_work() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "yejian_toolkit_worker_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let src_pdf = tmp_dir.join("sample.pdf");
        std::fs::write(&src_pdf, SAMPLE_PDF_BYTES).unwrap();
        let split_dir = tmp_dir.join("split_out");

        let mut pool = RenderWorkerPool::new(egui::Context::default());
        pool.submit_toolkit(
            7,
            ToolkitRequest::Split {
                input: src_pdf.clone(),
                output_dir: split_dir.clone(),
                mode: SplitMode::SinglePages,
            },
        );
        assert!(pool.is_toolkit_busy());

        let mut progress_events = Vec::new();
        let mut done_outcome = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && done_outcome.is_none() {
            for ev in pool.drain_events() {
                match ev {
                    WorkerEvent::ToolkitProgress {
                        request_id,
                        completed,
                        total,
                        stage,
                    } => {
                        assert_eq!(request_id, 7);
                        assert_eq!(stage, ToolkitProgressStage::Splitting);
                        progress_events.push((completed, total));
                    }
                    WorkerEvent::ToolkitDone {
                        request_id,
                        outcome,
                    } => {
                        assert_eq!(request_id, 7);
                        done_outcome = Some(outcome);
                    }
                    _ => {}
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!pool.is_toolkit_busy());
        assert!(
            !progress_events.is_empty(),
            "expected ToolkitProgress events during split"
        );
        assert!(matches!(
            done_outcome,
            Some(ToolkitOutcome::MultiOutput { .. })
        ));

        // Now test cancel_toolkit on a pre-cancelled direct execution via execute_toolkit_request
        let cancel = AtomicBool::new(true);
        let (tx, _rx) = mpsc::channel();
        let outcome = execute_toolkit_request(
            8,
            ToolkitRequest::Inspect {
                input: src_pdf.clone(),
            },
            &cancel,
            &tx,
            &egui::Context::default(),
        );
        assert!(matches!(
            outcome,
            ToolkitOutcome::Cancelled {
                completed_count: 0,
                output_dir: None
            }
        ));

        // Test cancel_toolkit removes a queued job immediately when batch worker is shut down
        {
            let (lock, cvar) = &*pool.batch_queue;
            let mut q = lock.lock().unwrap();
            q.shutdown = true;
            cvar.notify_all();
        }
        thread::sleep(Duration::from_millis(20));

        pool.submit_toolkit(
            9,
            ToolkitRequest::Inspect {
                input: src_pdf.clone(),
            },
        );
        assert!(pool.is_toolkit_busy());
        pool.cancel_toolkit(9);

        let events = pool.drain_events();
        assert!(!pool.is_toolkit_busy());
        assert!(events.iter().any(|ev| matches!(
            ev,
            WorkerEvent::ToolkitDone {
                request_id: 9,
                outcome: ToolkitOutcome::Cancelled {
                    completed_count: 0,
                    output_dir: None
                }
            }
        )));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
