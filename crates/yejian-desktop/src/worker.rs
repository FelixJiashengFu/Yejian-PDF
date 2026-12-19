//! Non-blocking background worker pool for Retina PDFium/Hayro rendering,
//! >250% tiles, HiDPI thumbnails, procedural backgrounds, search, text/links, and PDF toolkit ops.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc::{self, Receiver, Sender},
};
use std::thread::{self, JoinHandle};

use eframe::egui;
use image::RgbaImage;
use yejian_core::{
    BACKGROUNDS, DetailedPdfInfo, ImageOutputFormat, PageLink, PageTextData, RenderPageRequest,
    RenderTileRequest, SearchOptions, SearchPdfResult, SplitMode, ThemeRenderOptions,
    ToolkitOutputSummary, YejianDocument, compose_page_on_scene, encode_image, extract_pages,
    inspect_pdf_details, merge_pdfs, parse_page_ranges, render_background,
    render_custom_background, rotate_pages_and_save, search_document, split_pdf,
};

use crate::cache::{BackgroundCacheKey, PageCacheKey, ThumbCacheKey, TileCacheKey};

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
}

impl SharedQueue {
    fn new(lifo_high: bool) -> Self {
        Self {
            high: VecDeque::new(),
            normal: VecDeque::new(),
            low: VecDeque::new(),
            lifo_high,
            shutdown: false,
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
    rx: Receiver<WorkerEvent>,
    render_generation: Arc<AtomicU64>,
    thumb_generation: Arc<AtomicU64>,
    bg_generation: Arc<AtomicU64>,
    latest_search_req: Arc<Mutex<HashMap<u64, u64>>>,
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
    in_flight_searches: HashMap<u64, u64>,
    in_flight_toolkit: bool,
}

impl RenderWorkerPool {
    pub fn new(ctx: egui::Context) -> Self {
        let interactive_queue = Arc::new((Mutex::new(SharedQueue::new(true)), Condvar::new()));
        let batch_queue = Arc::new((Mutex::new(SharedQueue::new(false)), Condvar::new()));
        let (tx, rx) = mpsc::channel();
        let render_generation = Arc::new(AtomicU64::new(1));
        let thumb_generation = Arc::new(AtomicU64::new(1));
        let bg_generation = Arc::new(AtomicU64::new(1));
        let latest_search_req = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));

        let mut handles = Vec::with_capacity(3);
        for idx in 0..2 {
            let q = Arc::clone(&interactive_queue);
            let tx_c = tx.clone();
            let ctx_c = ctx.clone();
            let rgen = Arc::clone(&render_generation);
            let tgen = Arc::clone(&thumb_generation);
            let bgen = Arc::clone(&bg_generation);
            let sreq = Arc::clone(&latest_search_req);
            let handle = thread::Builder::new()
                .name(format!("yejian-render-{idx}"))
                .spawn(move || worker_loop(q, tx_c, ctx_c, rgen, tgen, bgen, sreq))
                .expect("spawn yejian interactive render worker");
            handles.push(handle);
        }

        {
            let q = Arc::clone(&batch_queue);
            let tx_c = tx;
            let ctx_c = ctx;
            let rgen = Arc::clone(&render_generation);
            let tgen = Arc::clone(&thumb_generation);
            let bgen = Arc::clone(&bg_generation);
            let sreq = Arc::clone(&latest_search_req);
            let handle = thread::Builder::new()
                .name("yejian-batch-0".to_string())
                .spawn(move || worker_loop(q, tx_c, ctx_c, rgen, tgen, bgen, sreq))
                .expect("spawn yejian batch worker");
            handles.push(handle);
        }

        Self {
            interactive_queue,
            batch_queue,
            rx,
            render_generation,
            thumb_generation,
            bg_generation,
            latest_search_req,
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
            in_flight_searches: HashMap::new(),
            in_flight_toolkit: false,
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
        self.in_flight_toolkit = true;
        self.enqueue_batch(
            JobPriority::Normal,
            WorkerJob::Toolkit {
                request_id,
                request,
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
                WorkerEvent::SearchDone {
                    doc_id, request_id, ..
                } => {
                    if self.in_flight_searches.get(doc_id) == Some(request_id) {
                        self.in_flight_searches.remove(doc_id);
                    }
                }
                WorkerEvent::PageTextAndLinksReady { doc_id, page, .. } => {
                    self.in_flight_text_links.remove(&(*doc_id, *page));
                }
                WorkerEvent::ToolkitDone { .. } => {
                    self.in_flight_toolkit = false;
                }
            }
            out.push(ev);
        }
        out
    }

    /// True if any critical visible asset (page, tile, background, active thumbnails, search,
    /// or visible swatches) is still rendering in the background.
    pub fn has_pending_visual_work(&self, require_swatches: bool, require_thumbs: bool) -> bool {
        !self.in_flight_visible_pages.is_empty()
            || !self.in_flight_visible_tiles.is_empty()
            || !self.in_flight_bg.is_empty()
            || !self.in_flight_searches.is_empty()
            || (require_swatches && !self.in_flight_swatches.is_empty())
            || (require_thumbs && !self.in_flight_thumbs.is_empty())
    }

    pub fn is_toolkit_busy(&self) -> bool {
        self.in_flight_toolkit
    }

    pub fn is_search_busy(&self) -> bool {
        !self.in_flight_searches.is_empty()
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

fn worker_loop(
    queue: Arc<(Mutex<SharedQueue>, Condvar)>,
    tx: Sender<WorkerEvent>,
    ctx: egui::Context,
    render_generation: Arc<AtomicU64>,
    thumb_generation: Arc<AtomicU64>,
    bg_generation: Arc<AtomicU64>,
    latest_search_req: Arc<Mutex<HashMap<u64, u64>>>,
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
                    Some(WorkerEvent::BackgroundReady { key, image: img })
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
                let superseded = latest_search_req
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&doc_id).copied())
                    .is_some_and(|latest| request_id < latest);
                if superseded {
                    None
                } else {
                    let result = search_document(&doc, &options).map_err(|e| e.to_string());
                    Some(WorkerEvent::SearchDone {
                        doc_id,
                        request_id,
                        result,
                    })
                }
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
    use super::*;
    use std::time::{Duration, Instant};
    use yejian_core::{PageRotation, PdfEngine};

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

        // Occupy the batch lane with heavy 1920x1080 Gaussian blur background jobs
        for i in 0..2u16 {
            pool.submit_background(
                bg_key(240 + i, 1920, 1080),
                BackgroundRenderSpec::Preset(&BACKGROUNDS[0]),
                20.0,
                24.0,
            );
        }
        thread::sleep(Duration::from_millis(15));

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
}
