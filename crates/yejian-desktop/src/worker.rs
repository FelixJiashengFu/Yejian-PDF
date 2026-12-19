//! Non-blocking background worker pool for Retina PDFium/Hayro rendering,
//! >250% tiles, HiDPI thumbnails, procedural backgrounds, search, text/links, and PDF toolkit ops.

use std::collections::{HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc::{self, Receiver, Sender},
};
use std::thread::{self, JoinHandle};

use eframe::egui;
use image::RgbaImage;
use yejian_core::{
    AnnotationStore, BACKGROUNDS, DetailedPdfInfo, DocumentAnnotations, DocumentMemory,
    DocumentMemoryPatch, GlobalPreferencesPatch, ImageOutputFormat, OutlineNode, PageLink,
    PageSizePt, PageTextData, PdfEngine, ReadingMemoryStore, RenderPageRequest, RenderTileRequest,
    SearchOptions, SearchPdfResult, SplitMode, ThemeRenderOptions, ToolkitOutputSummary,
    YejianDocument, YejianError, compose_page_on_scene, encode_image, extract_pages,
    inspect_pdf_details, merge_pdfs, parse_page_ranges, render_background,
    render_custom_background, rotate_pages_and_save, search_document, split_pdf,
};

use crate::cache::{BackgroundCacheKey, PageCacheKey, ThumbCacheKey, TileCacheKey};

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
    Error(String),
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
        memory_store: ReadingMemoryStore,
        preferences: Option<Box<GlobalPreferencesPatch>>,
        document: Option<Box<(String, DocumentMemoryPatch)>>,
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
    SearchDone {
        doc_id: u64,
        request_id: u64,
        result: Result<SearchPdfResult, String>,
    },
    PageTextAndLinksReady {
        doc_id: u64,
        page: u32,
        text: Option<PageTextData>,
        links: Vec<PageLink>,
    },
    ToolkitDone {
        request_id: u64,
        outcome: ToolkitOutcome,
    },
    DocumentOpened(Box<OpenedDocumentBundle>),
    DocumentOpenFailed {
        normalized_path: PathBuf,
        path: PathBuf,
        error: OpenDocumentError,
    },
    PersistDone,
}

struct SharedQueue {
    high: VecDeque<WorkerJob>,
    normal: VecDeque<WorkerJob>,
    low: VecDeque<WorkerJob>,
    shutdown: bool,
}

impl SharedQueue {
    fn pop_next(&mut self) -> Option<WorkerJob> {
        self.high
            .pop_front()
            .or_else(|| self.normal.pop_front())
            .or_else(|| self.low.pop_front())
    }
}

/// Thread-safe background worker pool with generation-based stale-job cancellation
/// and exact in-flight tracking for smooth UX and deterministic `--qa-screenshot` waiting.
pub struct RenderWorkerPool {
    queue: Arc<(Mutex<SharedQueue>, Condvar)>,
    rx: Receiver<WorkerEvent>,
    render_generation: Arc<AtomicU64>,
    bg_generation: Arc<AtomicU64>,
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
    in_flight_search: bool,
    in_flight_toolkit: bool,
}

impl RenderWorkerPool {
    pub fn new(ctx: egui::Context) -> Self {
        let queue = Arc::new((
            Mutex::new(SharedQueue {
                high: VecDeque::new(),
                normal: VecDeque::new(),
                low: VecDeque::new(),
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let (tx, rx) = mpsc::channel();
        let render_generation = Arc::new(AtomicU64::new(1));
        let bg_generation = Arc::new(AtomicU64::new(1));
        let alive = Arc::new(AtomicBool::new(true));

        let mut handles = Vec::new();
        for idx in 0..2 {
            let q = Arc::clone(&queue);
            let tx_c = tx.clone();
            let ctx_c = ctx.clone();
            let rgen = Arc::clone(&render_generation);
            let bgen = Arc::clone(&bg_generation);
            let handle = thread::Builder::new()
                .name(format!("yejian-worker-{idx}"))
                .spawn(move || worker_loop(q, tx_c, ctx_c, rgen, bgen))
                .expect("spawn yejian render worker");
            handles.push(handle);
        }

        Self {
            queue,
            rx,
            render_generation,
            bg_generation,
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
            in_flight_search: false,
            in_flight_toolkit: false,
        }
    }

    pub fn bump_render_generation(&mut self) -> u64 {
        let next = self.render_generation.fetch_add(1, Ordering::SeqCst) + 1;
        // Clear pending stale entries so new requests execute immediately
        if let Ok(mut q) = self.queue.0.lock() {
            q.high.retain(|j| !is_stale_render_job(j, next));
            q.normal.retain(|j| !is_stale_render_job(j, next));
            q.low.retain(|j| !is_stale_render_job(j, next));
        }
        self.in_flight_pages.clear();
        self.in_flight_visible_pages.clear();
        self.in_flight_tiles.clear();
        self.in_flight_visible_tiles.clear();
        self.in_flight_thumbs.clear();
        next
    }

    pub fn current_render_generation(&self) -> u64 {
        self.render_generation.load(Ordering::SeqCst)
    }

    pub fn bump_bg_generation(&mut self) -> u64 {
        let next = self.bg_generation.fetch_add(1, Ordering::SeqCst) + 1;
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
            }
            return;
        }
        self.in_flight_pages.insert(key);
        if is_visible {
            self.in_flight_visible_pages.insert(key);
        }
        let generation = self.current_render_generation();
        self.enqueue(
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
            }
            return;
        }
        self.in_flight_tiles.insert(key);
        if is_visible {
            self.in_flight_visible_tiles.insert(key);
        }
        let generation = self.current_render_generation();
        self.enqueue(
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
        let generation = self.current_render_generation();
        self.enqueue(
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
        self.enqueue(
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
        self.enqueue(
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
        self.in_flight_search = true;
        self.enqueue(
            JobPriority::High,
            WorkerJob::Search {
                doc_id,
                doc,
                options,
                request_id,
            },
        );
    }

    pub fn submit_page_text_and_links(&mut self, doc_id: u64, doc: YejianDocument, page: u32) {
        if !self.in_flight_text_links.insert((doc_id, page)) {
            return;
        }
        self.enqueue(
            JobPriority::Normal,
            WorkerJob::PageTextAndLinks { doc_id, doc, page },
        );
    }

    pub fn submit_toolkit(&mut self, request_id: u64, request: ToolkitRequest) {
        self.in_flight_toolkit = true;
        self.enqueue(
            JobPriority::Normal,
            WorkerJob::Toolkit {
                request_id,
                request,
            },
        );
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
        self.enqueue(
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

    /// Submit a background persistence job to save global preferences and/or active tab memory.
    pub fn submit_persist_memory(
        &mut self,
        memory_store: ReadingMemoryStore,
        preferences: Option<GlobalPreferencesPatch>,
        document: Option<(String, DocumentMemoryPatch)>,
    ) {
        if preferences.is_none() && document.is_none() {
            return;
        }
        self.enqueue(
            JobPriority::Low,
            WorkerJob::PersistMemory {
                memory_store,
                preferences: preferences.map(Box::new),
                document: document.map(Box::new),
            },
        );
    }

    /// Drain all finished worker events (and clean up in-flight bookkeeping).
    pub fn drain_events(&mut self) -> Vec<WorkerEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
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
                WorkerEvent::SearchDone { .. } => {
                    self.in_flight_search = false;
                }
                WorkerEvent::PageTextAndLinksReady { doc_id, page, .. } => {
                    self.in_flight_text_links.remove(&(*doc_id, *page));
                }
                WorkerEvent::ToolkitDone { .. } => {
                    self.in_flight_toolkit = false;
                }
                WorkerEvent::DocumentOpened(bundle) => {
                    self.in_flight_opens.remove(&bundle.normalized_path);
                }
                WorkerEvent::DocumentOpenFailed {
                    normalized_path, ..
                } => {
                    self.in_flight_opens.remove(normalized_path);
                }
                WorkerEvent::PersistDone => {}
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
            || self.in_flight_search
            || (require_swatches && !self.in_flight_swatches.is_empty())
            || (require_thumbs && !self.in_flight_thumbs.is_empty())
    }

    pub fn has_pending_opens(&self) -> bool {
        !self.in_flight_opens.is_empty()
    }

    pub fn is_toolkit_busy(&self) -> bool {
        self.in_flight_toolkit
    }

    pub fn is_search_busy(&self) -> bool {
        self.in_flight_search
    }

    fn enqueue(&self, priority: JobPriority, job: WorkerJob) {
        let (lock, cvar) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            match priority {
                JobPriority::High => q.high.push_back(job),
                JobPriority::Normal => q.normal.push_back(job),
                JobPriority::Low => q.low.push_back(job),
            }
            cvar.notify_one();
        }
    }
}

impl Drop for RenderWorkerPool {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        let (lock, cvar) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.shutdown = true;
            q.high.clear();
            q.normal.clear();
            q.low.clear();
        }
        cvar.notify_all();
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

fn is_stale_render_job(job: &WorkerJob, current_gen: u64) -> bool {
    match job {
        WorkerJob::FullPage { generation, .. }
        | WorkerJob::Tile { generation, .. }
        | WorkerJob::Thumbnail { generation, .. } => *generation < current_gen,
        _ => false,
    }
}

fn worker_loop(
    queue: Arc<(Mutex<SharedQueue>, Condvar)>,
    tx: Sender<WorkerEvent>,
    ctx: egui::Context,
    render_generation: Arc<AtomicU64>,
    bg_generation: Arc<AtomicU64>,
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
                    break j;
                }
                q = match cvar.wait(q) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
        };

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
                if generation < render_generation.load(Ordering::SeqCst) {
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
                let result = search_document(&doc, &options).map_err(|e| e.to_string());
                Some(WorkerEvent::SearchDone {
                    doc_id,
                    request_id,
                    result,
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
            } => {
                let outcome = execute_toolkit_request(request);
                Some(WorkerEvent::ToolkitDone {
                    request_id,
                    outcome,
                })
            }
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
                Err(e) => Some(WorkerEvent::DocumentOpenFailed {
                    normalized_path,
                    path,
                    error: OpenDocumentError::Other(e.to_string()),
                }),
            },
            WorkerJob::PersistMemory {
                memory_store,
                preferences,
                document,
            } => {
                if let Some(prefs) = preferences {
                    let _ = memory_store.save_preferences(*prefs);
                }
                if let Some(doc) = document {
                    let (doc_key, patch) = *doc;
                    let _ = memory_store.save_document(&doc_key, patch);
                }
                Some(WorkerEvent::PersistDone)
            }
        };

        if let Some(event) = ev {
            if tx.send(event).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    }
}

fn execute_toolkit_request(req: ToolkitRequest) -> ToolkitOutcome {
    match req {
        ToolkitRequest::Extract {
            input,
            output,
            page_spec,
        } => match extract_pages(&input, &output, &page_spec) {
            Ok(summary) => ToolkitOutcome::SingleOutput {
                title: crate::trf!("已提取页面（{}）", "Extracted pages ({})", page_spec),
                summary,
            },
            Err(e) => ToolkitOutcome::Error(e.to_string()),
        },
        ToolkitRequest::Split {
            input,
            output_dir,
            mode,
        } => match split_pdf(&input, &output_dir, mode) {
            Ok(summaries) => ToolkitOutcome::MultiOutput {
                title: crate::trf!(
                    "已拆分为 {} 个 PDF 文件",
                    "Split into {} PDF files",
                    summaries.len()
                ),
                summaries,
            },
            Err(e) => ToolkitOutcome::Error(e.to_string()),
        },
        ToolkitRequest::Merge {
            inputs,
            output,
            add_bookmarks,
        } => {
            let refs: Vec<&std::path::Path> = inputs.iter().map(PathBuf::as_path).collect();
            match merge_pdfs(&refs, &output, add_bookmarks) {
                Ok(summary) => ToolkitOutcome::SingleOutput {
                    title: crate::trf!(
                        "已合并 {} 个 PDF 文档",
                        "Merged {} PDF documents",
                        inputs.len()
                    ),
                    summary,
                },
                Err(e) => ToolkitOutcome::Error(e.to_string()),
            }
        }
        ToolkitRequest::Rotate {
            input,
            output,
            page_spec,
            delta_degrees,
        } => match rotate_pages_and_save(&input, &output, page_spec.as_deref(), delta_degrees) {
            Ok(summary) => ToolkitOutcome::SingleOutput {
                title: crate::trf!(
                    "已旋转 {delta_degrees}° 并保存",
                    "Rotated {delta_degrees}° and saved"
                ),
                summary,
            },
            Err(e) => ToolkitOutcome::Error(e.to_string()),
        },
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
                Err(e) => return ToolkitOutcome::Error(e.to_string()),
            };
            if let Err(e) = std::fs::create_dir_all(&output_dir) {
                return ToolkitOutcome::Error(crate::trf!(
                    "无法创建输出目录: {e}",
                    "Could not create output folder: {e}"
                ));
            }
            let stem = std::path::Path::new(doc.file_name())
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "page".to_string());
            let scale = (dpi.clamp(72, 600) as f32) / 72.0;
            let ext = format.as_str();
            let mut count = 0usize;
            for p in pages {
                let req = RenderPageRequest::at_scale(p, scale);
                match doc.render_page_themed(&req, &theme) {
                    Ok(bmp) => {
                        let final_img = if let Some(bg) = include_scene_bg {
                            compose_page_on_scene(&bmp.image, bg, dim_percent, blur_px)
                        } else {
                            bmp.image
                        };
                        match encode_image(&final_img, format) {
                            Ok(enc) => {
                                let out_path = output_dir.join(format!("{stem}_p{p:03}.{ext}"));
                                if let Err(e) = std::fs::write(&out_path, &enc.bytes) {
                                    return ToolkitOutcome::Error(crate::trf!(
                                        "写入 {} 失败: {e}",
                                        "Could not write {}: {e}",
                                        out_path.display()
                                    ));
                                }
                                count += 1;
                            }
                            Err(e) => return ToolkitOutcome::Error(e.to_string()),
                        }
                    }
                    Err(e) => return ToolkitOutcome::Error(e.to_string()),
                }
            }
            ToolkitOutcome::ExportedImages {
                output_dir,
                count,
                format,
            }
        }
        ToolkitRequest::Inspect { input } => match inspect_pdf_details(&input) {
            Ok(info) => ToolkitOutcome::Inspected(Box::new(info)),
            Err(e) => ToolkitOutcome::Error(e.to_string()),
        },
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
}
