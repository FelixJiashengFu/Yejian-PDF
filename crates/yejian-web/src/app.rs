//! The browser reader: a continuous page column with the desktop app's glass chrome.

use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, Margin, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Vec2, pos2, vec2,
};
use eframe::emath::GuiRounding as _;
use serde::{Deserialize, Serialize};
use yejian_core::{
    BACKGROUNDS, FlightLogState, InkStroke, PAPER_INKS, PageRotation, PdfEngine, Polarity,
    RenderPageRequest, ThemeRenderOptions, YejianDocument, YejianError, current_unix_secs_f64,
    find_airport, render_background, resolve_paper_ink,
};

use crate::flight::{
    FlightDocContext, FlightUiAction, FocusFlightController, show_flight_mini_hud,
    show_focus_flight_modal,
};
use crate::glass::{self, Surface};
use crate::glass_ui::{self, Seg};
use crate::i18n::{Lang, tr};
use crate::icons::{IconKind, draw_yejian_seal, paint_icon};
use crate::ink::{InkEvent, InkMode, InkState};
use crate::platform::{self, Inbox, Incoming};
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
/// Maximum automatic render attempts per page before showing an inline recovery card.
const MAX_PAGE_RENDER_ATTEMPTS: u8 = 2;
/// Minimum vertical gap between a toast and the floating chrome beneath it (>= 12 px).
const TOAST_GAP: f32 = 16.0;
const TOAST_MIN_BOTTOM_MARGIN: f32 = 18.0;
const TOAST_ESTIMATED_HEIGHT: f32 = 38.0;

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
    /// Focus Flight passport, route defaults, and flight log.
    flight_log: FlightLogState,
    /// Handwriting, per document key.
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
            flight_log: FlightLogState::default(),
            strokes: HashMap::new(),
            brand_collapsed: false,
            pencil_writes: true,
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
    bytes: Vec<u8>,
    password_input: String,
    error_message: Option<String>,
    focus_requested: bool,
}

enum WebPasswordAction {
    Submit {
        name: String,
        bytes: Vec<u8>,
        password: String,
    },
    Cancel,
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
    Interface,
}

pub struct WebReaderApp {
    settings: Settings,
    engine: PdfEngine,
    doc: Option<OpenDoc>,
    pages: HashMap<u32, PageRenderState>,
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
    toast: Option<(String, f64, bool)>,
    password_modal: Option<WebPasswordModal>,
    loading: bool,
    dev: DevArgs,
    shot_requested: bool,
    frames: u64,
    ink: InkState,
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
            password_modal: None,
            loading: false,
            dev,
            shot_requested: false,
            frames: 0,
            ink: InkState::default(),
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
        self.toast = Some((msg.into(), ctx.input(|i| i.time), false));
    }

    fn toast_error(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        self.toast = Some((msg.into(), ctx.input(|i| i.time), true));
    }

    fn open_bytes(
        &mut self,
        ctx: &egui::Context,
        name: String,
        bytes: Vec<u8>,
        password: Option<&str>,
    ) {
        match self.engine.open_bytes(bytes.clone(), name.clone(), password) {
            Ok(doc) => {
                self.password_modal = None;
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
            Err(YejianError::PasswordRequired) => {
                self.password_modal = Some(WebPasswordModal {
                    name,
                    bytes,
                    password_input: String::new(),
                    error_message: None,
                    focus_requested: true,
                });
            }
            Err(YejianError::InvalidPassword) => {
                self.password_modal = Some(WebPasswordModal {
                    name,
                    bytes,
                    password_input: String::new(),
                    error_message: Some(
                        tr(
                            "密码不正确，请重新输入。",
                            "Wrong password. Please try again.",
                        )
                        .to_string(),
                    ),
                    focus_requested: true,
                });
            }
            Err(e) => {
                self.password_modal = None;
                let msg = crate::trf!("无法打开 PDF：{}", "Could not open PDF: {}", e);
                self.toast_error(ctx, msg);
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
                Incoming::Loaded { name, bytes } => self.open_bytes(ctx, name, bytes, None),
                Incoming::Cancelled => {}
                Incoming::Error(e) => {
                    let msg = crate::trf!("读取失败：{}", "Could not read the file: {}", e);
                    self.toast_error(ctx, msg);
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
                    PageRenderState::Ready(PageTexture {
                        tex,
                        width_px,
                        ink: ink.id,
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

    /// Save, erase, undo or clear handwriting for the open document.
    fn apply_ink(&mut self, doc_key: &str, events: Vec<InkEvent>) {
        let strokes = self
            .settings
            .strokes
            .entry(doc_key.to_string())
            .or_default();
        for ev in events {
            match ev {
                InkEvent::Finished(s) => strokes.push(s),
                InkEvent::Erase(ids) => strokes.retain(|s| !ids.contains(&s.id)),
                InkEvent::Undo => {
                    strokes.pop();
                }
                InkEvent::ClearPage => {
                    let page = self.current_page;
                    strokes.retain(|s| s.page != page);
                }
                InkEvent::Close => {
                    self.ink.mode = InkMode::Off;
                    self.ink.live = None;
                }
            }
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
        let mut pending_count = 0usize;
        let mut retry_pages: Vec<u32> = Vec::new();
        let mut visible = (u32::MAX, 0u32);
        let mut center_page = self.current_page;
        let mut ink_events: Vec<InkEvent> = Vec::new();
        let no_strokes = Vec::new();
        let strokes = self.settings.strokes.get(&doc_key).unwrap_or(&no_strokes);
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
                let mut is_failed = false;
                match pages.get(&page) {
                    Some(PageRenderState::Ready(t)) => {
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
                        page,
                        PageRotation::Deg0,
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
                            PageRotation::Deg0,
                            strokes,
                            erase,
                        ));
                    }
                }
            }
        });
        if !doc_key.is_empty() && !ink_events.is_empty() {
            self.apply_ink(&doc_key, ink_events);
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

    fn show_bottom_pill(&mut self, ctx: &egui::Context, palette: &YejianPalette) -> Option<Rect> {
        let Some(doc) = &self.doc else { return None };
        let total = doc.doc.page_count();
        let screen = ctx.content_rect();
        let small = screen.width() < 385.0;
        let button_size = if small { 27.0 } else { 34.0 };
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

    fn show_drawer(&mut self, ctx: &egui::Context, palette: &YejianPalette) -> (bool, Rect) {
        let screen = ctx.content_rect();
        let width = (screen.width() - 24.0).min(340.0);
        let mut changed = false;
        let inner = egui::Area::new(egui::Id::unique("yejian-web-drawer"))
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

    fn show_ink_toolbar(
        &mut self,
        ctx: &egui::Context,
        bottom_pill: Option<Rect>,
        palette: &YejianPalette,
    ) -> Option<Rect> {
        if !self.ink.active() || self.doc.is_none() {
            return None;
        }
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
                    events = crate::ink::toolbar(ui, &mut self.ink, palette);
                });
            });
        if !events.is_empty()
            && let Some(key) = self.doc.as_ref().map(|d| d.doc.doc_key().to_string())
        {
            self.apply_ink(&key, events);
        }
        Some(inner.response.rect)
    }

    fn show_password_modal(&mut self, ctx: &egui::Context, palette: &YejianPalette) {
        let Some(mut modal) = self.password_modal.take() else {
            return;
        };
        let mut action: Option<WebPasswordAction> = None;

        egui::Modal::new(egui::Id::unique("yejian_web_password_modal"))
            .frame(egui::Frame::NONE)
            .backdrop_color(glass_ui::scrim(palette))
            .show(ctx, |ui| {
                glass_ui::card(
                    ui,
                    palette
                        .glass(Surface::Panel)
                        .radius(26.0)
                        .frost(false)
                        .cover(0.95),
                    Margin::same(20),
                    |ui| {
                        ui.set_width((ctx.content_rect().width() - 72.0).clamp(212.0, 360.0));
                        ui.horizontal(|ui| {
                            let (ir, _) =
                                ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
                            ui.painter().add(
                                palette
                                    .glass(Surface::Lens)
                                    .radius(12.0)
                                    .tint(palette.accent)
                                    .shape(ui.ctx(), ir),
                            );
                            paint_icon(
                                ui.painter(),
                                ir.shrink(10.0),
                                IconKind::Lock,
                                palette.accent_fg,
                            );
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(
                                    RichText::new(tr("受密码保护的 PDF", "Password-protected PDF"))
                                        .size(15.0)
                                        .strong()
                                        .color(palette.text_primary),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&modal.name)
                                            .size(12.0)
                                            .color(palette.text_secondary),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&modal.name);
                            });
                        });

                        ui.add_space(10.0);
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut modal.password_input)
                                .password(true)
                                .desired_width(f32::INFINITY)
                                .margin(Margin::symmetric(12, 8))
                                .hint_text(tr("输入打开密码", "Enter the PDF password")),
                        );
                        if modal.focus_requested {
                            resp.request_focus();
                            modal.focus_requested = false;
                        }

                        if let Some(err) = &modal.error_message {
                            ui.add_space(6.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(err).size(12.0).color(palette.danger),
                                )
                                .wrap(),
                            );
                        }

                        ui.add_space(10.0);
                        let submit_enter =
                            resp.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 30.0),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                if glass_ui::button(ui, tr("解锁打开", "Unlock"), true, palette)
                                    .clicked()
                                    || submit_enter
                                {
                                    action = Some(WebPasswordAction::Submit {
                                        name: modal.name.clone(),
                                        bytes: modal.bytes.clone(),
                                        password: modal.password_input.clone(),
                                    });
                                }
                                if glass_ui::button(ui, tr("取消", "Cancel"), false, palette)
                                    .clicked()
                                {
                                    action = Some(WebPasswordAction::Cancel);
                                }
                            },
                        );
                    },
                );
            });

        match action {
            Some(WebPasswordAction::Submit {
                name,
                bytes,
                password,
            }) => {
                self.open_bytes(ctx, name, bytes, Some(password.as_str()));
            }
            Some(WebPasswordAction::Cancel) => {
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
        let mut drawer_rect = None;
        if self.drawer_open {
            let (changed, rect) = self.show_drawer(&ctx, &palette);
            drawer_rect = Some(rect);
            if changed {
                self.pages.retain(|_, state| {
                    matches!(state, PageRenderState::Ready(t) if t.ink == self.settings.ink)
                });
            }
        }
        self.show_password_modal(&ctx, &palette);
        let hud_chrome = ActiveHudChrome {
            screen,
            top_bar_bottom: top_bar_resp.response.rect.bottom().max(screen.top() + TOP_BAR_H),
            bottom_pill,
            ink_toolbar,
            flight_hud,
            drawer: drawer_rect,
        };
        self.show_toast(&ctx, &hud_chrome, &palette);

        // Keyboard: arrows and Page Up/Down step pages; P toggles handwriting; G toggles Focus Flight.
        let total = self.doc.as_ref().map_or(0, |d| d.doc.page_count());
        let (prev, next, k_p, k_g, k_esc, k_undo) = ctx.input(|i| {
            let cmd = i.modifiers.command || i.modifiers.ctrl;
            let no_cmd = !cmd && !i.modifiers.alt;
            (
                i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::PageUp),
                i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::PageDown),
                no_cmd && !i.modifiers.shift && i.key_pressed(egui::Key::P),
                no_cmd && !i.modifiers.shift && i.key_pressed(egui::Key::G),
                i.key_pressed(egui::Key::Escape),
                cmd && i.key_pressed(egui::Key::Z),
            )
        });
        let typing = ctx.egui_wants_keyboard_input();
        if k_esc && self.password_modal.is_some() {
            self.password_modal = None;
        } else if k_esc && self.focus_flight.open {
            self.focus_flight.open = false;
        } else if !typing && !self.focus_flight.open && self.password_modal.is_none() {
            if k_g {
                self.focus_flight.open = true;
            }
            if self.doc.is_some() {
                if k_p {
                    self.ink.toggle(false);
                }
                if k_esc && self.ink.active() {
                    self.ink.mode = InkMode::Off;
                }
                if k_undo && let Some(key) = self.doc.as_ref().map(|d| d.doc.doc_key().to_string())
                {
                    self.apply_ink(&key, vec![InkEvent::Undo]);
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
            self.settings.last_pages.insert(key, self.current_page);
        }

        #[cfg(not(target_arch = "wasm32"))]
        self.maybe_screenshot(&ctx);
        let _ = (self.frames, self.shot_requested);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.focus_flight.sync_prefs_to_log();
        self.settings.flight_log = self.focus_flight.log.clone();
        // Keep the reading-position map from growing without bound.
        if self.settings.last_pages.len() > 200 {
            let keep: Vec<_> = self.settings.last_pages.keys().take(200).cloned().collect();
            self.settings.last_pages.retain(|k, _| keep.contains(k));
        }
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
