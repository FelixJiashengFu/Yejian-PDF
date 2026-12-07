//! Non-blocking background worker pool for Retina PDFium/Hayro rendering,
//! >250% tiles, HiDPI thumbnails, procedural backgrounds, search, text/links, and PDF toolkit ops.

use std::collections::{HashSet, VecDeque};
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
            || self.in_flight_search
            || (require_swatches && !self.in_flight_swatches.is_empty())
            || (require_thumbs && !self.in_flight_thumbs.is_empty())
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
