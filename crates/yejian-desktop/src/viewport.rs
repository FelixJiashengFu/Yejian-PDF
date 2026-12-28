//! Razor-sharp Retina / HiDPI PDF viewport renderer:
//! - Exact 1:1 physical pixel snapping (`round_to_pixels(ppp)`) + `TextureOptions::NEAREST`
//! - Smooth transient zoom preview (`TextureOptions::LINEAR`) while HiDPI renders finish
//! - Automatic >250% (`> 3072px`) 1024×1024 tiled rendering via `render_tile_themed`
//! - Single-page, Continuous Scroll, and Dual-page Book Spread layouts
//! - Search hit highlights, multi-color text highlights, interactive drag text selection,
//!   clickable internal/external PDF hyperlinks, and Reading Focus Ruler (`R`).

use std::ops::Range;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};
use eframe::emath::GuiRounding as _;
use yejian_core::{
    HighlightColor, LinkTarget, NormRect, PageRotation, PageSizePt, RenderPageRequest,
    RenderTileRequest, ThemeRenderOptions, sanitize_pdf_link_uri,
};

use crate::cache::{
    BASE_BACKDROP_MAX_PX, LruCache, PageCacheKey, PageRenderState, TILE_SIZE_PX, TileCacheKey,
    compute_physical_page_size, compute_visible_tiles, find_fallback_page_texture,
    snap_texture_rect_1to1, snap_tile_rect_1to1, theme_signature,
};
use crate::cli::LayoutMode;
use crate::glass_ui;
use crate::state::{
    ContinuousLayoutCache, ContinuousLayoutKey, ContinuousPageLayout, DocumentTab, PointerTool,
    TextSelection, ZoomMode, ZoomModeKey,
};
use crate::style::{YejianPalette, floating_glass, hex_to_color32};
use crate::worker::{JobPriority, RenderWorkerPool};

/// Natural logical width scale factor at 100% zoom (`1.25 * 595pt = 744 logical px = 1488 Retina px`).
pub const BASE_LOGICAL_SCALE: f32 = 1.25;

const CONTINUOUS_GAP_Y: f32 = 22.0;
const CONTINUOUS_TOP_PAD: f32 = 26.0;
const CONTINUOUS_BOTTOM_PAD: f32 = 92.0;
const CONTINUOUS_VIS_MARGIN: f32 = 40.0;

impl ContinuousLayoutKey {
    pub fn new(
        page_count: u32,
        rotation: PageRotation,
        zoom_mode: ZoomMode,
        viewport_size: Vec2,
        ppp: f32,
    ) -> Self {
        Self {
            page_count,
            rotation,
            zoom_mode: ZoomModeKey::from(zoom_mode),
            viewport_w_bits: viewport_size.x.to_bits(),
            viewport_h_bits: viewport_size.y.to_bits(),
            ppp_bits: ppp.to_bits(),
        }
    }
}

impl ContinuousLayoutCache {
    pub fn build(
        page_sizes: &[PageSizePt],
        rotation: PageRotation,
        zoom_mode: ZoomMode,
        viewport_size: Vec2,
        ppp: f32,
    ) -> Self {
        let key = ContinuousLayoutKey::new(
            page_sizes.len() as u32,
            rotation,
            zoom_mode,
            viewport_size,
            ppp,
        );
        let mut pages = Vec::with_capacity(page_sizes.len());
        let mut y = CONTINUOUS_TOP_PAD;
        let mut max_w = viewport_size.x;

        for (idx, &pt) in page_sizes.iter().enumerate() {
            let page = idx as u32 + 1;
            let (lw, effective_zoom_pct) = compute_logical_page_width(
                pt,
                rotation,
                zoom_mode,
                LayoutMode::Continuous,
                viewport_size,
            );
            let metrics = compute_physical_page_size(pt, rotation, lw, ppp);
            let exact_w = metrics.phys_w as f32 / ppp;
            let exact_h = metrics.phys_h as f32 / ppp;
            pages.push(ContinuousPageLayout {
                page,
                y,
                width: exact_w,
                height: exact_h,
                effective_zoom_pct,
            });
            max_w = max_w.max(exact_w + 64.0);
            y += exact_h + CONTINUOUS_GAP_Y;
        }

        let total_content_h = if pages.is_empty() {
            viewport_size.y
        } else {
            (y - CONTINUOUS_GAP_Y + CONTINUOUS_BOTTOM_PAD).max(viewport_size.y)
        };

        Self {
            key,
            pages,
            max_w,
            total_content_h,
        }
    }

    pub fn page(&self, page: u32) -> Option<&ContinuousPageLayout> {
        page.checked_sub(1)
            .and_then(|idx| self.pages.get(idx as usize))
    }

    /// Locate the contiguous index range of pages intersecting `[vis_top - 40, vis_bot + 40]`
    /// in `O(log N)` time.
    pub fn visible_page_range(&self, vis_top: f32, vis_bot: f32) -> Range<usize> {
        if self.pages.is_empty() {
            return 0..0;
        }
        let min_bottom = vis_top - CONTINUOUS_VIS_MARGIN;
        let max_top = vis_bot + CONTINUOUS_VIS_MARGIN;
        let start = self.pages.partition_point(|p| p.y + p.height < min_bottom);
        let end = self.pages.partition_point(|p| p.y <= max_top);
        if start >= end { 0..0 } else { start..end }
    }

    /// Locate the 1-based page whose vertical midpoint is closest to `vis_mid` in `O(log N)` time.
    pub fn center_page(&self, vis_mid: f32) -> Option<u32> {
        if self.pages.is_empty() {
            return None;
        }
        let idx = self
            .pages
            .partition_point(|p| p.y + p.height * 0.5 < vis_mid);
        if idx == 0 {
            Some(self.pages[0].page)
        } else if idx >= self.pages.len() {
            Some(self.pages[self.pages.len() - 1].page)
        } else {
            let prev = &self.pages[idx - 1];
            let curr = &self.pages[idx];
            let dist_prev = ((prev.y + prev.height * 0.5) - vis_mid).abs();
            let dist_curr = ((curr.y + curr.height * 0.5) - vis_mid).abs();
            if dist_curr < dist_prev {
                Some(curr.page)
            } else {
                Some(prev.page)
            }
        }
    }
}

fn get_or_build_continuous_layout_cache(
    cache_slot: &mut Option<Arc<ContinuousLayoutCache>>,
    page_sizes: &[PageSizePt],
    rotation: PageRotation,
    zoom_mode: ZoomMode,
    viewport_size: Vec2,
    ppp: f32,
) -> Arc<ContinuousLayoutCache> {
    let key = ContinuousLayoutKey::new(
        page_sizes.len() as u32,
        rotation,
        zoom_mode,
        viewport_size,
        ppp,
    );
    if let Some(existing) = cache_slot.as_ref()
        && existing.key == key
    {
        return Arc::clone(existing);
    }
    let built = Arc::new(ContinuousLayoutCache::build(
        page_sizes,
        rotation,
        zoom_mode,
        viewport_size,
        ppp,
    ));
    *cache_slot = Some(Arc::clone(&built));
    built
}

/// Side-effect actions emitted by the viewport back to the root app.
#[derive(Debug, Clone)]
pub enum ViewportAction {
    /// Handwriting finished, erased, undone…
    Ink(Vec<crate::ink::InkEvent>),
    JumpToPage(u32),
    OpenUrl(String),
    CopyText(String),
    AddHighlight {
        page: u32,
        color: HighlightColor,
        quote: String,
        rects: Vec<NormRect>,
    },
    StartNoteForQuote {
        page: u32,
        quote: String,
    },
    /// Proportional zoom around a point given relative to the viewport's top-left corner.
    ZoomBy {
        factor: f32,
        anchor: egui::Vec2,
    },
    /// User clicked Retry on a failed page's inline recovery card.
    RetryPageRender { doc_id: u64, page: u32 },
}

/// Shared references needed by the viewport during one frame.
pub struct ViewportResources<'a> {
    pub palette: &'a YejianPalette,
    pub theme_opts: &'a ThemeRenderOptions,
    pub page_cache: &'a mut LruCache<PageCacheKey, PageRenderState>,
    pub tile_cache: &'a mut LruCache<TileCacheKey, PageRenderState>,
    pub worker: &'a mut RenderWorkerPool,
    pub focus_ruler_enabled: bool,
    pub focus_ruler_y: &'a mut f32,
    pub max_texture_dim: u32,
}

/// Compute dual-page spreads for `total_pages`.
#[cfg(test)]
pub fn build_spreads(total_pages: u32, cover_page: bool) -> Vec<(u32, Option<u32>)> {
    let total = total_pages.max(1);
    let mut spreads = Vec::new();
    let mut p = 1u32;
    if cover_page {
        spreads.push((1, None));
        p = 2;
    }
    while p <= total {
        let right = if p < total { Some(p + 1) } else { None };
        spreads.push((p, right));
        p += 2;
    }
    spreads
}

/// Find the spread `(left, right)` containing `page`.
pub fn spread_for_page(page: u32, total_pages: u32, cover_page: bool) -> (u32, Option<u32>) {
    let page = page.clamp(1, total_pages.max(1));
    if cover_page && page == 1 {
        return (1, None);
    }
    let left = if cover_page {
        if page.is_multiple_of(2) { page } else { page - 1 }
    } else if page % 2 == 1 {
        page
    } else {
        page - 1
    };
    let right = if left < total_pages {
        Some(left + 1)
    } else {
        None
    };
    (left, right)
}

/// Compute desired logical display width for one page given layout, zoom mode, and viewport size.
pub fn compute_logical_page_width(
    page_pt: PageSizePt,
    rotation: PageRotation,
    zoom_mode: ZoomMode,
    layout: LayoutMode,
    viewport_size: Vec2,
) -> (f32, f32) {
    let rot = page_pt.rotated(rotation);
    let pt_w = rot.width.max(1.0);
    let pt_h = rot.height.max(1.0);
    let aspect = pt_h / pt_w;
    let base_w = pt_w * BASE_LOGICAL_SCALE;

    let avail_w = match layout {
        LayoutMode::DualSpread => ((viewport_size.x - 96.0) * 0.5).max(200.0),
        LayoutMode::Single | LayoutMode::Continuous => (viewport_size.x - 64.0).max(260.0),
    };
    let avail_h = (viewport_size.y - 108.0).max(240.0);

    let logical_w = match zoom_mode {
        ZoomMode::FitWidth => avail_w,
        ZoomMode::FitPage => {
            let w_by_h = avail_h / aspect;
            avail_w.min(w_by_h).max(200.0)
        }
        ZoomMode::Custom(pct) => {
            let pct_clamped = pct.clamp(25.0, 500.0);
            let desired = base_w * (pct_clamped / 100.0);
            // In DualSpread at 100% default, keep both pages comfortably visible if viewport is tight
            if layout == LayoutMode::DualSpread && (pct_clamped - 100.0).abs() < 0.5 {
                desired.min(avail_w)
            } else {
                desired
            }
        }
    };

    let effective_pct = ((logical_w / base_w) * 100.0).clamp(25.0, 500.0);
    (logical_w.max(160.0), effective_pct)
}

/// Render the active PDF reading canvas and return any user actions triggered this frame.
pub fn show_pdf_viewport(
    ui: &mut Ui,
    tab: &mut DocumentTab,
    res: &mut ViewportResources<'_>,
) -> Vec<ViewportAction> {
    let mut actions = Vec::new();
    let viewport_rect = ui.available_rect_before_wrap();
    let ppp = ui.ctx().pixels_per_point();
    let theme_sig = theme_signature(res.theme_opts);

    // 1. The scene backdrop is painted once across the whole window by the app, so glass
    //    shadows that spill onto the canvas stay visible.

    // 2. Zoom gestures over the viewport, on every platform:
    //    - Ctrl/Cmd + mouse wheel (Windows, Linux, macOS)
    //    - trackpad pinch (macOS gesture events; Windows precision touchpads send Ctrl+wheel)
    //    - two-finger pinch on a touchscreen (Windows touch, iPad / web)
    //    egui folds all of these into one proportional factor per frame. The page under the
    //    pointer, or under the centre of the pinch, stays put while it grows or shrinks.
    let (zoom_factor, anchor) = ui.ctx().input(|i| {
        let touch = i.multi_touch();
        let anchor = touch
            .as_ref()
            .map(|t| t.center_pos)
            .or_else(|| i.pointer.hover_pos());
        (i.zoom_delta(), anchor)
    });
    if ui.is_enabled()
        && let Some(anchor) = anchor.filter(|p| viewport_rect.contains(*p))
        && (zoom_factor - 1.0).abs() > 1e-4
        && !crate::pet::buddy_owns_zoom(ui.ctx())
    {
        actions.push(ViewportAction::ZoomBy {
            factor: zoom_factor,
            anchor: anchor - viewport_rect.min,
        });
    }

    // 3. Dispatch layout mode
    tab.ink_index.ensure_synced(&tab.annotations.ink);
    tab.tiled_mode_active = false;
    match tab.layout {
        LayoutMode::Continuous => {
            render_continuous_layout(ui, tab, res, viewport_rect, ppp, theme_sig, &mut actions);
        }
        LayoutMode::Single => {
            render_single_page_layout(ui, tab, res, viewport_rect, ppp, theme_sig, &mut actions);
        }
        LayoutMode::DualSpread => {
            render_dual_spread_layout(ui, tab, res, viewport_rect, ppp, theme_sig, &mut actions);
        }
    }

    // 4. Floating quick-action toolbar when text is selected (copy / highlight / note)
    if let Some(sel) = tab.selection.clone()
        && !sel.dragging
        && !sel.quote.trim().is_empty()
    {
        render_selection_toolbar(ui, viewport_rect, &sel, res.palette, tab, &mut actions);
    }

    // 5. Minimalist Reading Focus Ruler (`R`)
    if res.focus_ruler_enabled {
        render_focus_ruler(ui, viewport_rect, res.palette, res.focus_ruler_y);
    }

    actions
}

/// Put the first line of a hit below the floating search controls, including
/// horizontal panning at high zoom. Clamp against the document, not the page.
fn search_offset(
    hit: NormRect,
    rotation: PageRotation,
    page: Rect,
    viewport: Vec2,
    content: Vec2,
    expanded: bool,
) -> Vec2 {
    let rect = norm_rect_to_screen(hit, rotation, page);
    let center = rect.center();
    let x = (center.x - viewport.x * 0.42).clamp(0., (content.x - viewport.x).max(0.));
    let under_panel = rect.right() - x > viewport.x - 484.;
    let y = if expanded && under_panel {
        (viewport.y * 0.6).max(382.).min(viewport.y * 0.78)
    } else {
        // If a hit is already clear of the overlay, keep its chapter heading
        // visible instead of bringing the previous page into the viewport.
        let min_y = if under_panel { 118. } else { 38. };
        (viewport.y * 0.5).min((center.y - page.top() + 20.).max(min_y))
    };
    vec2(x, (center.y - y).clamp(0., (content.y - viewport.y).max(0.)))
}

#[allow(clippy::too_many_arguments)]
fn render_continuous_layout(
    ui: &mut Ui,
    tab: &mut DocumentTab,
    res: &mut ViewportResources<'_>,
    viewport_rect: Rect,
    ppp: f32,
    theme_sig: u64,
    actions: &mut Vec<ViewportAction>,
) {
    let layout_cache = get_or_build_continuous_layout_cache(
        &mut tab.continuous_layout_cache,
        &tab.page_sizes_pt,
        tab.rotation,
        tab.zoom_mode,
        viewport_rect.size(),
        ppp,
    );
    let total = layout_cache.pages.len() as u32;
    let max_w = layout_cache.max_w;
    let total_content_h = layout_cache.total_content_h;

    if let Some(entry) = layout_cache.page(tab.current_page) {
        tab.effective_zoom_pct = entry.effective_zoom_pct;
    }

    let mut scroll = egui::ScrollArea::both()
        .id_salt(("yejian_continuous_scroll", tab.id))
        .auto_shrink([false, false]);

    if let Some((target_page, ratio)) = tab.pending_scroll_to_page.take()
        && let Some(target) = layout_cache.page(target_page)
    {
        tab.zoom_anchor = None;
        if let Some(hit) = tab.pending_search_rect.take() {
            let left = ((max_w - target.width) * 0.5).max(24.);
            scroll = scroll.scroll_offset(search_offset(
                hit, tab.rotation,
                Rect::from_min_size(pos2(left, target.y), vec2(target.width, target.height)),
                viewport_rect.size(), vec2(max_w, total_content_h), tab.search.show_snippets,
            ));
        } else {
            scroll = scroll.vertical_scroll_offset((target.y - 20.0).max(0.0) + target.height * ratio);
        }
    }
    scroll = apply_zoom_anchor(scroll, tab);

    let scroll_out = scroll.show_viewport(ui, |ui, visible_local| {
        if ui.is_enabled() {
            let passthrough = crate::pet::buddy_scroll_passthrough(ui.ctx(), viewport_rect);
            if passthrough != Vec2::ZERO {
                ui.scroll_with_delta(passthrough);
            }
        }
        let (resp, painter) =
            ui.allocate_painter(vec2(max_w, total_content_h), Sense::click_and_drag());
        let canvas_origin = resp.rect.min;

        let vis_top = visible_local.min.y;
        let vis_bot = visible_local.max.y;
        let vis_mid = (vis_top + vis_bot) * 0.5;

        let center_page = layout_cache
            .center_page(vis_mid)
            .unwrap_or(tab.current_page);
        let vis_range = layout_cache.visible_page_range(vis_top, vis_bot);

        for entry in &layout_cache.pages[vis_range.clone()] {
            let left = canvas_origin.x + ((max_w - entry.width) * 0.5).max(24.0);
            let top = canvas_origin.y + entry.y;
            let page_rect = Rect::from_min_size(
                pos2(left, top).round_to_pixels(ppp),
                vec2(entry.width, entry.height),
            );

            draw_single_page_with_overlays(
                ui,
                &painter,
                &resp,
                tab,
                res,
                entry.page,
                page_rect,
                viewport_rect,
                ppp,
                theme_sig,
                actions,
            );
        }

        // Prefetch adjacent pages (first_vis - 1 and last_vis + 1) at Low priority
        if !vis_range.is_empty() {
            let first_v = layout_cache.pages[vis_range.start].page;
            if first_v > 1 {
                prefetch_page(tab, res, first_v - 1, viewport_rect, ppp, theme_sig);
            }
            let last_v = layout_cache.pages[vis_range.end - 1].page;
            if last_v < total {
                prefetch_page(tab, res, last_v + 1, viewport_rect, ppp, theme_sig);
            }
        }

        // Hand-pan drag support on canvas
        handle_canvas_pan(ui, &resp, tab.pointer_tool, tab.ink.active());

        center_page
    });

    // Update current page & scroll ratio from viewport scroll
    tab.last_scroll_offset = scroll_out.state.clamped_offset();
    let detected_page = scroll_out.inner;
    if detected_page != tab.current_page {
        tab.current_page = detected_page;
        tab.session_visited_pages.insert(detected_page);
    }
    if let Some(entry) = layout_cache.page(detected_page) {
        let page_offset = scroll_out.state.clamped_offset().y - (entry.y - 20.0).max(0.0);
        tab.scroll_ratio = (page_offset / entry.height).clamp(0.0, 1.0) as f64;
    }
}

#[allow(clippy::too_many_arguments)]
fn render_single_page_layout(
    ui: &mut Ui,
    tab: &mut DocumentTab,
    res: &mut ViewportResources<'_>,
    viewport_rect: Rect,
    ppp: f32,
    theme_sig: u64,
    actions: &mut Vec<ViewportAction>,
) {
    let p = tab.current_page.clamp(1, tab.page_count());
    let pt = tab.page_size_pt(p);
    let (lw, eff_pct) = compute_logical_page_width(
        pt,
        tab.rotation,
        tab.zoom_mode,
        LayoutMode::Single,
        viewport_rect.size(),
    );
    tab.effective_zoom_pct = eff_pct;
    let metrics = compute_physical_page_size(pt, tab.rotation, lw, ppp);
    let exact_w = metrics.phys_w as f32 / ppp;
    let exact_h = metrics.phys_h as f32 / ppp;

    let content_w = viewport_rect.width().max(exact_w + 64.0);
    let content_h = viewport_rect.height().max(exact_h + 116.0);

    let mut scroll = egui::ScrollArea::both()
        .id_salt(("yejian_single_scroll", tab.id))
        .auto_shrink([false, false]);
    if let Some((_, ratio)) = tab.pending_scroll_to_page.take() {
        tab.zoom_anchor = None;
        if let Some(hit) = tab.pending_search_rect.take() {
            let left = ((content_w - exact_w) * 0.5).max(24.);
            scroll = scroll.scroll_offset(search_offset(
                hit, tab.rotation,
                Rect::from_min_size(pos2(left, 24.), vec2(exact_w, exact_h)),
                viewport_rect.size(), vec2(content_w, content_h), tab.search.show_snippets,
            ));
        } else {
            scroll = scroll.vertical_scroll_offset(exact_h * ratio);
        }
    }
    scroll = apply_zoom_anchor(scroll, tab);

    let scroll_out = scroll.show(ui, |ui| {
        if ui.is_enabled() {
            let passthrough = crate::pet::buddy_scroll_passthrough(ui.ctx(), viewport_rect);
            if passthrough != Vec2::ZERO {
                ui.scroll_with_delta(passthrough);
            }
        }
        let (resp, painter) =
            ui.allocate_painter(vec2(content_w, content_h), Sense::click_and_drag());
        let left = resp.rect.left() + ((content_w - exact_w) * 0.5).max(24.0);
        let top = resp.rect.top()
            + if exact_h + 100.0 < viewport_rect.height() {
                ((viewport_rect.height() - exact_h - 48.0) * 0.5).max(20.0)
            } else {
                24.0
            };
        let page_rect =
            Rect::from_min_size(pos2(left, top).round_to_pixels(ppp), vec2(exact_w, exact_h));

        draw_single_page_with_overlays(
            ui,
            &painter,
            &resp,
            tab,
            res,
            p,
            page_rect,
            viewport_rect,
            ppp,
            theme_sig,
            actions,
        );

        if p > 1 {
            prefetch_page(tab, res, p - 1, viewport_rect, ppp, theme_sig);
        }
        if p < tab.page_count() {
            prefetch_page(tab, res, p + 1, viewport_rect, ppp, theme_sig);
        }

        handle_canvas_pan(ui, &resp, tab.pointer_tool, tab.ink.active());
    });
    tab.last_scroll_offset = scroll_out.state.clamped_offset();
    tab.scroll_ratio = (scroll_out.state.clamped_offset().y / exact_h).clamp(0.0, 1.0) as f64;
}

#[allow(clippy::too_many_arguments)]
fn render_dual_spread_layout(
    ui: &mut Ui,
    tab: &mut DocumentTab,
    res: &mut ViewportResources<'_>,
    viewport_rect: Rect,
    ppp: f32,
    theme_sig: u64,
    actions: &mut Vec<ViewportAction>,
) {
    let total = tab.page_count();
    let (left_p, right_opt) = spread_for_page(tab.current_page, total, tab.cover_page);

    let pt_l = tab.page_size_pt(left_p);
    let (lw_l, eff_pct) = compute_logical_page_width(
        pt_l,
        tab.rotation,
        tab.zoom_mode,
        LayoutMode::DualSpread,
        viewport_rect.size(),
    );
    tab.effective_zoom_pct = eff_pct;
    let m_l = compute_physical_page_size(pt_l, tab.rotation, lw_l, ppp);
    let w_l = m_l.phys_w as f32 / ppp;
    let h_l = m_l.phys_h as f32 / ppp;

    let (w_r, h_r) = if let Some(rp) = right_opt {
        let pt_r = tab.page_size_pt(rp);
        let (lw_r, _) = compute_logical_page_width(
            pt_r,
            tab.rotation,
            tab.zoom_mode,
            LayoutMode::DualSpread,
            viewport_rect.size(),
        );
        let m_r = compute_physical_page_size(pt_r, tab.rotation, lw_r, ppp);
        (m_r.phys_w as f32 / ppp, m_r.phys_h as f32 / ppp)
    } else {
        (0.0, 0.0)
    };

    let spine_gap = if right_opt.is_some() { 4.0 } else { 0.0 };
    let spread_w = w_l + spine_gap + w_r;
    let spread_h = h_l.max(h_r);

    let content_w = viewport_rect.width().max(spread_w + 64.0);
    let content_h = viewport_rect.height().max(spread_h + 116.0);

    let mut scroll = egui::ScrollArea::both()
        .id_salt(("yejian_dual_scroll", tab.id))
        .auto_shrink([false, false]);
    if let Some((_, ratio)) = tab.pending_scroll_to_page.take() {
        tab.zoom_anchor = None;
        if let Some(hit) = tab.pending_search_rect.take() {
            let left = ((content_w - spread_w) * 0.5).max(24.);
            let (x, w, h) = if right_opt == Some(tab.current_page) {
                (left + w_l + spine_gap, w_r, h_r)
            } else {
                (left, w_l, h_l)
            };
            scroll = scroll.scroll_offset(search_offset(
                hit, tab.rotation,
                Rect::from_min_size(pos2(x, 24. + (spread_h - h) * 0.5), vec2(w, h)),
                viewport_rect.size(), vec2(content_w, content_h), tab.search.show_snippets,
            ));
        } else {
            scroll = scroll.vertical_scroll_offset(spread_h * ratio);
        }
    }
    scroll = apply_zoom_anchor(scroll, tab);

    let scroll_out = scroll.show(ui, |ui| {
        if ui.is_enabled() {
            let passthrough = crate::pet::buddy_scroll_passthrough(ui.ctx(), viewport_rect);
            if passthrough != Vec2::ZERO {
                ui.scroll_with_delta(passthrough);
            }
        }
        let (resp, painter) =
            ui.allocate_painter(vec2(content_w, content_h), Sense::click_and_drag());
        let start_x = resp.rect.left() + ((content_w - spread_w) * 0.5).max(24.0);
        let top = resp.rect.top()
            + if spread_h + 100.0 < viewport_rect.height() {
                ((viewport_rect.height() - spread_h - 48.0) * 0.5).max(20.0)
            } else {
                24.0
            };

        let left_rect = Rect::from_min_size(
            pos2(start_x, top + (spread_h - h_l) * 0.5).round_to_pixels(ppp),
            vec2(w_l, h_l),
        );
        draw_single_page_with_overlays(
            ui,
            &painter,
            &resp,
            tab,
            res,
            left_p,
            left_rect,
            viewport_rect,
            ppp,
            theme_sig,
            actions,
        );

        if let Some(rp) = right_opt {
            let right_origin = pos2(left_rect.right() + spine_gap, top + (spread_h - h_r) * 0.5)
                .round_to_pixels(ppp);
            let right_rect = Rect::from_min_size(right_origin, vec2(w_r, h_r));
            draw_single_page_with_overlays(
                ui,
                &painter,
                &resp,
                tab,
                res,
                rp,
                right_rect,
                viewport_rect,
                ppp,
                theme_sig,
                actions,
            );

            // Subtle book spine crease shadow between pages
            let spine_rect = Rect::from_min_max(
                pos2(left_rect.right() - 4.0, left_rect.top()),
                pos2(
                    right_rect.left() + 4.0,
                    left_rect.bottom().max(right_rect.bottom()),
                ),
            );
            painter.rect_filled(
                spine_rect,
                CornerRadius::ZERO,
                Color32::from_rgba_premultiplied(
                    0,
                    0,
                    0,
                    if res.palette.is_dark { 65 } else { 28 },
                ),
            );
        }

        // Prefetch next spread
        let next_start = right_opt.unwrap_or(left_p) + 1;
        if next_start <= total {
            prefetch_page(tab, res, next_start, viewport_rect, ppp, theme_sig);
            if next_start < total {
                prefetch_page(tab, res, next_start + 1, viewport_rect, ppp, theme_sig);
            }
        }

        handle_canvas_pan(ui, &resp, tab.pointer_tool, tab.ink.active());
    });
    tab.last_scroll_offset = scroll_out.state.clamped_offset();
    tab.scroll_ratio = (scroll_out.state.clamped_offset().y / spread_h).clamp(0.0, 1.0) as f64;
}

/// Core 1:1 physical-pixel + automatic >250% tiled renderer & interactive overlay stack for one page.
#[allow(clippy::too_many_arguments)]
fn draw_single_page_with_overlays(
    ui: &mut Ui,
    painter: &egui::Painter,
    canvas_resp: &egui::Response,
    tab: &mut DocumentTab,
    res: &mut ViewportResources<'_>,
    page: u32,
    page_rect: Rect,
    viewport_rect: Rect,
    ppp: f32,
    theme_sig: u64,
    actions: &mut Vec<ViewportAction>,
) {
    let pt = tab.page_size_pt(page);
    let metrics = compute_physical_page_size(pt, tab.rotation, page_rect.width(), ppp);
    if page == tab.current_page {
        tab.last_page_phys_px = [metrics.phys_w, metrics.phys_h];
        tab.tiled_mode_active = metrics.needs_tiling;
    }

    // Soft elevated book drop-shadow behind page: a wide ambient shadow plus a contact shadow.
    let shade = res.palette.page_shadow.a() as f32 / 255.0;
    painter.add(
        egui::Shadow {
            offset: [0, 12],
            blur: 34,
            spread: 0,
            color: Color32::from_black_alpha((shade * 0.9 * 255.0) as u8),
        }
        .as_shape(page_rect, CornerRadius::same(2)),
    );
    painter.add(
        egui::Shadow {
            offset: [0, 1],
            blur: 4,
            spread: 0,
            color: Color32::from_black_alpha((shade * 0.8 * 255.0) as u8),
        }
        .as_shape(page_rect, CornerRadius::same(2)),
    );

    // Paper placeholder matching active theme paper color so zero white flash in dark mode
    let paper_c = res.theme_opts.paper_ink.paper.rgb;
    let paper_fill = Color32::from_rgb(paper_c.r, paper_c.g, paper_c.b);
    painter.rect_filled(page_rect, CornerRadius::ZERO, paper_fill);

    // Ensure async text + hyperlink data is loaded for this visible page
    if !tab.page_details.contains(&page) {
        res.worker
            .submit_page_text_and_links(tab.id, tab.doc.clone(), page);
    }

    let mut page_failed: Option<(u8, String)> = None;

    if !metrics.needs_tiling {
        // ---- Exact 1:1 physical-pixel full-page mode ----
        let key = PageCacheKey {
            doc_id: tab.id,
            page,
            phys_width: metrics.phys_w,
            rotation: tab.rotation,
            theme_sig,
        };

        match res.page_cache.get(&key).cloned() {
            Some(PageRenderState::Ready(tex)) => {
                let draw_rect = snap_texture_rect_1to1(
                    page_rect.min.x,
                    page_rect.min.y,
                    tex.phys_w as usize,
                    tex.phys_h as usize,
                    ppp,
                );
                painter.image(
                    tex.handle.id(),
                    draw_rect,
                    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            Some(PageRenderState::Failed { attempts, error }) => {
                page_failed = Some((attempts, error));
            }
            None | Some(PageRenderState::Pending { .. }) => {
                // Transient smooth preview while HiDPI bitmap renders asynchronously
                if let Some(fallback) = find_fallback_page_texture(
                    res.page_cache,
                    tab.id,
                    page,
                    tab.rotation,
                    metrics.phys_w,
                    theme_sig,
                ) {
                    painter.image(
                        fallback.handle.id(),
                        page_rect,
                        Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }

                if res.page_cache.peek(&key).is_none() {
                    res.page_cache
                        .insert(key, PageRenderState::Pending { attempts: 0 });
                }

                let req = RenderPageRequest::at_width(page, metrics.phys_w)
                    .with_rotation(tab.rotation)
                    .with_max_dimension(res.max_texture_dim.min(16_384));
                res.worker.submit_page(
                    key,
                    tab.doc.clone(),
                    req,
                    res.theme_opts.clone(),
                    JobPriority::High,
                    true,
                );
            }
        }
    } else {
        // ---- Automatic >250% (>3072px) 1024×1024 Tiled Rendering Mode ----
        let base_w = if metrics.phys_w >= metrics.phys_h {
            BASE_BACKDROP_MAX_PX.min(metrics.phys_w)
        } else {
            ((BASE_BACKDROP_MAX_PX as f32) * (metrics.phys_w as f32 / metrics.phys_h.max(1) as f32))
                .round()
                .max(256.0) as u32
        };
        let base_key = PageCacheKey {
            doc_id: tab.id,
            page,
            phys_width: base_w,
            rotation: tab.rotation,
            theme_sig,
        };
        let mut base_failed: Option<(u8, String)> = None;
        match res.page_cache.get(&base_key).cloned() {
            Some(PageRenderState::Ready(base_tex)) => {
                painter.image(
                    base_tex.handle.id(),
                    page_rect,
                    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            Some(PageRenderState::Failed { attempts, error }) => {
                base_failed = Some((attempts, error));
            }
            None | Some(PageRenderState::Pending { .. }) => {
                if let Some(fallback) = find_fallback_page_texture(
                    res.page_cache,
                    tab.id,
                    page,
                    tab.rotation,
                    base_w,
                    theme_sig,
                ) {
                    painter.image(
                        fallback.handle.id(),
                        page_rect,
                        Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                if res.page_cache.peek(&base_key).is_none() {
                    res.page_cache
                        .insert(base_key, PageRenderState::Pending { attempts: 0 });
                }
                let base_req = RenderPageRequest::at_width(page, base_w)
                    .with_rotation(tab.rotation)
                    .with_max_dimension(BASE_BACKDROP_MAX_PX);
                res.worker.submit_page(
                    base_key,
                    tab.doc.clone(),
                    base_req,
                    res.theme_opts.clone(),
                    JobPriority::Normal,
                    false,
                );
            }
        }

        // Compute visible intersection in page physical pixel coordinates
        let vis_clip = page_rect.intersect(viewport_rect);
        let mut visible_tiles_total = 0usize;
        let mut visible_tiles_failed = 0usize;
        let mut tile_failed: Option<(u8, String)> = None;
        if vis_clip.is_positive() {
            let vx0 = ((vis_clip.min.x - page_rect.min.x) * ppp).max(0.0);
            let vy0 = ((vis_clip.min.y - page_rect.min.y) * ppp).max(0.0);
            let vx1 = ((vis_clip.max.x - page_rect.min.x) * ppp).min(metrics.phys_w as f32);
            let vy1 = ((vis_clip.max.y - page_rect.min.y) * ppp).min(metrics.phys_h as f32);

            let tiles = compute_visible_tiles(
                metrics.phys_w,
                metrics.phys_h,
                vx0,
                vy0,
                vx1,
                vy1,
                TILE_SIZE_PX,
                1,
            );
            let scale_milli = (metrics.scale * 1000.0).round() as u32;

            for spec in tiles {
                if spec.is_visible {
                    visible_tiles_total += 1;
                }
                let tile_key = TileCacheKey {
                    doc_id: tab.id,
                    page,
                    scale_milli,
                    tile_x: spec.tile_x,
                    tile_y: spec.tile_y,
                    tile_w: spec.tile_w,
                    tile_h: spec.tile_h,
                    rotation: tab.rotation,
                    theme_sig,
                };
                match res.tile_cache.get(&tile_key).cloned() {
                    Some(PageRenderState::Ready(tile_tex)) => {
                        if spec.is_visible {
                            let tile_rect = snap_tile_rect_1to1(
                                page_rect.min,
                                spec.tile_x,
                                spec.tile_y,
                                tile_tex.phys_w as usize,
                                tile_tex.phys_h as usize,
                                ppp,
                            );
                            painter.image(
                                tile_tex.handle.id(),
                                tile_rect,
                                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                    }
                    Some(PageRenderState::Failed { attempts, error }) => {
                        if spec.is_visible {
                            visible_tiles_failed += 1;
                            let prev_a = tile_failed.as_ref().map_or(0, |(a, _)| *a);
                            if attempts >= prev_a {
                                tile_failed = Some((attempts, error));
                            }
                        }
                    }
                    None | Some(PageRenderState::Pending { .. }) => {
                        if res.tile_cache.peek(&tile_key).is_none() {
                            res.tile_cache
                                .insert(tile_key, PageRenderState::Pending { attempts: 0 });
                        }
                        let tile_req = RenderTileRequest::new(
                            page,
                            metrics.scale,
                            spec.tile_x,
                            spec.tile_y,
                            spec.tile_w,
                            spec.tile_h,
                        )
                        .with_rotation(tab.rotation);
                        res.worker.submit_tile(
                            tile_key,
                            tab.doc.clone(),
                            tile_req,
                            res.theme_opts.clone(),
                            if spec.is_visible {
                                JobPriority::High
                            } else {
                                JobPriority::Low
                            },
                            spec.is_visible,
                        );
                    }
                }
            }
        }
        if base_failed.is_some()
            && (visible_tiles_total == 0 || visible_tiles_failed == visible_tiles_total)
        {
            page_failed = base_failed.or(tile_failed);
        } else if visible_tiles_total > 0 && visible_tiles_failed == visible_tiles_total {
            page_failed = tile_failed;
        }
    }

    // A hairline keeps dark paper apart from a dark backdrop. Light paper has its shadow.
    painter.rect_stroke(
        page_rect,
        CornerRadius::ZERO,
        Stroke::new(
            1.0 / painter.pixels_per_point(),
            res.palette.border_subtle.gamma_multiply(0.45),
        ),
        StrokeKind::Inside,
    );

    if let Some((attempts, error)) = page_failed {
        if glass_ui::page_render_error_card(ui, page_rect, page, attempts, &error, res.palette) {
            actions.push(ViewportAction::RetryPageRender {
                doc_id: tab.id,
                page,
            });
        }
        return;
    }

    // ---- On-Page Overlays ----
    // 1. User multi-color highlights
    for hl in &tab.annotations.highlights {
        if hl.page != page {
            continue;
        }
        let base_c = hex_to_color32(hl.color.hex());
        let fill = Color32::from_rgba_unmultiplied(base_c.r(), base_c.g(), base_c.b(), 88);
        for &r in &hl.rects {
            let screen = norm_rect_to_screen(r, tab.rotation, page_rect);
            painter.rect_filled(screen.expand(1.0), CornerRadius::same(2), fill);
        }
    }

    // 1b. Handwriting
    crate::ink::paint_page_strokes(
        painter,
        &tab.annotations.ink,
        &tab.ink_index,
        page,
        tab.rotation,
        page_rect,
    );

    // 2. Search hit highlight rectangles (amber/gold)
    if tab.search.open {
        let hits = &tab.search.flat_hits;
        let first = hits.partition_point(|h| h.page < page);
        for (idx, hit) in hits.iter().enumerate().skip(first).take_while(|(_, h)| h.page == page) {
            let is_active = idx == tab.search.active_hit_idx;
            let fill = if is_active {
                res.palette.search_active_fill
            } else {
                res.palette.search_fill
            };
            for line in &hit.highlights {
                let screen = norm_rect_to_screen(line.rect_norm, tab.rotation, page_rect);
                if !painter.clip_rect().intersects(screen) {
                    continue;
                }
                painter.rect_filled(screen.expand(1.5), CornerRadius::same(2), fill);
                if is_active {
                    painter.rect_stroke(
                        screen.expand(2.0),
                        CornerRadius::same(3),
                        Stroke::new(1.6, res.palette.search_active_stroke),
                        StrokeKind::Outside,
                    );
                }
            }
        }
    }

    // 3. Active text selection quads
    if let Some(sel) = &tab.selection
        && sel.page == page
    {
        for &r in &sel.rects {
            let screen = norm_rect_to_screen(r, tab.rotation, page_rect);
            painter.rect_filled(
                screen.expand(1.0),
                CornerRadius::same(2),
                res.palette.selection_fill,
            );
        }
    }

    if !ui.is_enabled() {
        return;
    }

    // 4. Interactive PDF hyperlinks (hover underline + tooltip + click jump/open)
    let mut hovered_link = false;
    if let Some(details) = tab.page_details.get(&page) {
        let hover_pos = ui.ctx().pointer_hover_pos();
        for link in &details.links {
            let lrect = norm_rect_to_screen(link.rect_norm, tab.rotation, page_rect);
            if let Some(pos) = hover_pos
                && lrect.contains(pos)
            {
                let sanitized_uri = match &link.target {
                    LinkTarget::InternalPage(_) => None,
                    LinkTarget::Uri(u) => {
                        let Some(safe) = sanitize_pdf_link_uri(u) else {
                            continue;
                        };
                        Some(safe)
                    }
                };
                hovered_link = true;
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                painter.line_segment(
                    [
                        pos2(lrect.left(), lrect.bottom()),
                        pos2(lrect.right(), lrect.bottom()),
                    ],
                    Stroke::new(1.3, res.palette.accent_warm),
                );
                let tip = match &link.target {
                    LinkTarget::InternalPage(p) => crate::trf!("跳转至第 {p} 页", "Go to page {p}"),
                    LinkTarget::Uri(_) => {
                        let u = sanitized_uri.as_deref().unwrap_or_default();
                        crate::trf!("打开链接: {u}", "Open link: {u}")
                    }
                };
                egui::Tooltip::always_open(
                    ui.ctx().clone(),
                    ui.layer_id(),
                    egui::Id::unique(("pdf_link_tip", tab.id, page)),
                    egui::PopupAnchor::Pointer,
                )
                .show(|ui| {
                    ui.small(tip);
                });
                if canvas_resp.clicked() && !tab.ink.active() {
                    match &link.target {
                        LinkTarget::InternalPage(dest) => {
                            actions.push(ViewportAction::JumpToPage(*dest));
                        }
                        LinkTarget::Uri(_) => {
                            if let Some(safe_uri) = sanitized_uri {
                                actions.push(ViewportAction::OpenUrl(safe_uri));
                            }
                        }
                    }
                }
                break;
            }
        }
    }

    // 5. Handwriting input, or drag text selection (SelectText tool, Space not held).
    let space_held = ui.ctx().input(|i| i.key_down(egui::Key::Space));
    if tab.ink.active() && !space_held {
        let erase = tab.ink.mode == crate::ink::InkMode::Erase;
        let events = crate::ink::handle_page_input(
            ui,
            canvas_resp,
            &mut tab.ink,
            page,
            page_rect,
            tab.rotation,
            &tab.annotations.ink,
            &tab.ink_index,
            erase,
        );
        if !events.is_empty() {
            actions.push(ViewportAction::Ink(events));
        }
        return;
    }
    if !hovered_link
        && tab.pointer_tool == PointerTool::SelectText
        && !space_held
        && let Some(text_data) = tab.page_details.peek(&page).and_then(|d| d.text.as_ref())
    {
        handle_page_text_selection(
            ui,
            canvas_resp,
            page,
            page_rect,
            tab.rotation,
            text_data,
            &mut tab.selection,
        );
    }
}

fn prefetch_page(
    tab: &DocumentTab,
    res: &mut ViewportResources<'_>,
    page: u32,
    viewport_rect: Rect,
    ppp: f32,
    theme_sig: u64,
) {
    let pt = tab.page_size_pt(page);
    let (lw, _) = compute_logical_page_width(
        pt,
        tab.rotation,
        tab.zoom_mode,
        tab.layout,
        viewport_rect.size(),
    );
    let metrics = compute_physical_page_size(pt, tab.rotation, lw, ppp);
    if metrics.needs_tiling {
        return; // Only prefetch tiles for visible page
    }
    let key = PageCacheKey {
        doc_id: tab.id,
        page,
        phys_width: metrics.phys_w,
        rotation: tab.rotation,
        theme_sig,
    };
    if !res.page_cache.contains(&key) {
        let req = RenderPageRequest::at_width(page, metrics.phys_w)
            .with_rotation(tab.rotation)
            .with_max_dimension(res.max_texture_dim.min(16_384));
        res.worker.submit_page(
            key,
            tab.doc.clone(),
            req,
            res.theme_opts.clone(),
            JobPriority::Low,
            false,
        );
    }
}

fn handle_canvas_pan(ui: &Ui, resp: &egui::Response, tool: PointerTool, inking: bool) {
    if !ui.is_enabled() {
        return;
    }
    // While writing, a drag draws; Space, the middle button or two fingers still pan.
    if inking
        && let Some(t) = ui.ctx().input(|i| i.multi_touch())
        && t.translation_delta != Vec2::ZERO
    {
        ui.scroll_with_delta(t.translation_delta);
    }
    let tool = if inking {
        PointerTool::SelectText
    } else {
        tool
    };
    let space_held = ui.ctx().input(|i| i.key_down(egui::Key::Space));
    let middle_drag = ui.ctx().input(|i| i.pointer.middle_down());
    let should_pan = (tool == PointerTool::HandPan || space_held) && resp.dragged() || middle_drag;
    if should_pan {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        let delta = ui.ctx().input(|i| i.pointer.delta());
        if delta != Vec2::ZERO {
            ui.scroll_with_delta(delta);
        }
    } else if (tool == PointerTool::HandPan || space_held) && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }
}

/// Convert a normalized unrotated PDF rect into screen coordinates on `page_rect`.
pub fn norm_rect_to_screen(r: NormRect, rotation: PageRotation, page_rect: Rect) -> Rect {
    let rr = r.rotated(rotation);
    Rect::from_min_size(
        pos2(
            page_rect.left() + rr.x * page_rect.width(),
            page_rect.top() + rr.y * page_rect.height(),
        ),
        vec2(rr.width * page_rect.width(), rr.height * page_rect.height()),
    )
}

fn handle_page_text_selection(
    ui: &Ui,
    canvas_resp: &egui::Response,
    page: u32,
    page_rect: Rect,
    rotation: PageRotation,
    text_data: &yejian_core::PageTextData,
    selection: &mut Option<TextSelection>,
) {
    if text_data.chars.is_empty() {
        return;
    }
    let pointer_pos = ui.ctx().pointer_interact_pos();

    if canvas_resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(pos) = pointer_pos
        && page_rect.contains(pos)
        && let Some(idx) = nearest_char_index(pos, page_rect, rotation, text_data)
    {
        *selection = Some(TextSelection {
            page,
            start_char: idx,
            end_char: idx,
            quote: String::new(),
            rects: Vec::new(),
            dragging: true,
        });
    }

    if canvas_resp.dragged_by(egui::PointerButton::Primary)
        && let Some(sel) = selection.as_mut()
        && sel.dragging
        && sel.page == page
        && let Some(pos) = pointer_pos
        && let Some(idx) = nearest_char_index(pos, page_rect, rotation, text_data)
    {
        sel.end_char = idx;
        let (a, b) = (
            sel.start_char.min(sel.end_char),
            sel.start_char.max(sel.end_char),
        );
        let (quote, rects) = extract_selection_slice(text_data, a, b);
        sel.quote = quote;
        sel.rects = rects;
    }

    if canvas_resp.drag_stopped_by(egui::PointerButton::Primary)
        && let Some(sel) = selection.as_mut()
        && sel.dragging
        && sel.page == page
    {
        sel.dragging = false;
        if sel.quote.trim().is_empty() {
            *selection = None;
        }
    }

    if canvas_resp.clicked()
        && let Some(pos) = pointer_pos
        && page_rect.contains(pos)
    {
        *selection = None;
    }
}

fn nearest_char_index(
    screen_pos: Pos2,
    page_rect: Rect,
    rotation: PageRotation,
    text_data: &yejian_core::PageTextData,
) -> Option<usize> {
    let mut best_idx = None;
    let mut best_dist_sq = f32::MAX;
    for (idx, c) in text_data.chars.iter().enumerate() {
        if c.rect_norm.width <= 1e-6 && c.rect_norm.height <= 1e-6 {
            continue;
        }
        let r = norm_rect_to_screen(c.rect_norm, rotation, page_rect);
        let dx = if screen_pos.x < r.left() {
            r.left() - screen_pos.x
        } else if screen_pos.x > r.right() {
            screen_pos.x - r.right()
        } else {
            0.0
        };
        let dy = if screen_pos.y < r.top() {
            r.top() - screen_pos.y
        } else if screen_pos.y > r.bottom() {
            screen_pos.y - r.bottom()
        } else {
            0.0
        };
        // Weight vertical distance higher so lines stay crisp while dragging horizontally
        let d2 = dx * dx + (dy * 2.2) * (dy * 2.2);
        if d2 < best_dist_sq {
            best_dist_sq = d2;
            best_idx = Some(idx);
        }
    }
    if best_dist_sq <= 68.0 * 68.0 {
        best_idx
    } else {
        None
    }
}

fn extract_selection_slice(
    text_data: &yejian_core::PageTextData,
    start_idx: usize,
    end_idx: usize,
) -> (String, Vec<NormRect>) {
    let hi = end_idx.min(text_data.chars.len().saturating_sub(1));
    let mut quote = String::new();
    let mut rects: Vec<NormRect> = Vec::new();
    let mut cur: Option<NormRect> = None;

    for c in &text_data.chars[start_idx..=hi] {
        quote.push(c.ch);
        if c.ch.is_whitespace() || (c.rect_norm.width <= 1e-6 && c.rect_norm.height <= 1e-6) {
            continue;
        }
        let same_line = cur.is_some_and(|prev| {
            let cy0 = prev.y + prev.height * 0.5;
            let cy1 = c.rect_norm.y + c.rect_norm.height * 0.5;
            let max_h = prev.height.max(c.rect_norm.height).max(0.008);
            (cy0 - cy1).abs() <= max_h * 0.85
        });
        if same_line && let Some(ref mut r) = cur {
            *r = r.union(c.rect_norm);
        } else {
            if let Some(done) = cur.take() {
                rects.push(done);
            }
            cur = Some(c.rect_norm);
        }
    }
    if let Some(done) = cur {
        rects.push(done);
    }
    (quote.trim().to_string(), rects)
}

fn render_selection_toolbar(
    ui: &Ui,
    viewport_rect: Rect,
    sel: &TextSelection,
    palette: &YejianPalette,
    tab: &mut DocumentTab,
    actions: &mut Vec<ViewportAction>,
) {
    let area_pos = pos2(viewport_rect.center().x - 160.0, viewport_rect.top() + 14.0);
    egui::Area::new(egui::Id::unique("yejian_selection_bar"))
        .fixed_pos(area_pos)
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            floating_glass(ui, palette, 22.0, egui::Margin::symmetric(8, 5), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if glass_ui::chip(
                        ui,
                        None,
                        crate::i18n::tr("复制", "Copy"),
                        false,
                        palette,
                        28.0,
                    )
                    .clicked()
                    {
                        actions.push(ViewportAction::CopyText(sel.quote.clone()));
                        tab.selection = None;
                    }
                    glass_ui::vdivider(ui, palette, 16.0);
                    for color in [
                        HighlightColor::Yellow,
                        HighlightColor::Green,
                        HighlightColor::Blue,
                        HighlightColor::Pink,
                        HighlightColor::Purple,
                        HighlightColor::Orange,
                    ] {
                        let c = hex_to_color32(color.hex());
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                        let grow = crate::glass::spring(
                            ui.ctx(),
                            resp.id.with("dot"),
                            if resp.hovered() { 1.0 } else { 0.0 },
                            crate::glass::springs::HOVER_Y,
                        );
                        let dot =
                            Rect::from_center_size(r.center(), Vec2::splat(15.0 + 4.0 * grow));
                        ui.painter().add(
                            palette
                                .glass(crate::glass::Surface::Lens)
                                .radius(dot.height() * 0.5)
                                .tint(c)
                                .elevation(0.5 + 0.4 * grow)
                                .shape(ui.ctx(), dot),
                        );
                        if resp
                            .on_hover_text(crate::trf!(
                                "高亮：{}",
                                "Highlight: {}",
                                crate::i18n::highlight_label(color)
                            ))
                            .clicked()
                        {
                            tab.selected_highlight_color = color;
                            actions.push(ViewportAction::AddHighlight {
                                page: sel.page,
                                color,
                                quote: sel.quote.clone(),
                                rects: sel.rects.clone(),
                            });
                            tab.selection = None;
                        }
                    }
                    glass_ui::vdivider(ui, palette, 16.0);
                    if glass_ui::chip(
                        ui,
                        None,
                        crate::i18n::tr("记笔记", "Note"),
                        false,
                        palette,
                        28.0,
                    )
                    .clicked()
                    {
                        actions.push(ViewportAction::StartNoteForQuote {
                            page: sel.page,
                            quote: sel.quote.clone(),
                        });
                        tab.selection = None;
                    }
                    if glass_ui::close_button(
                        ui,
                        crate::i18n::tr("取消选择 (Esc)", "Clear selection (Esc)"),
                        palette,
                    )
                    .clicked()
                    {
                        tab.selection = None;
                    }
                });
            });
        });
}

fn render_focus_ruler(ui: &Ui, viewport_rect: Rect, palette: &YejianPalette, ruler_y: &mut f32) {
    if let Some(pos) = ui.ctx().pointer_hover_pos()
        && viewport_rect.contains(pos)
    {
        *ruler_y = pos.y;
    } else if *ruler_y < viewport_rect.top() || *ruler_y > viewport_rect.bottom() {
        *ruler_y = viewport_rect.center().y;
    }

    let band_half = 24.0_f32.min(viewport_rect.height() * 0.45);
    let y_center = ruler_y.clamp(
        viewport_rect.top() + band_half,
        viewport_rect.bottom() - band_half,
    );
    let top_rect = Rect::from_min_max(
        viewport_rect.min,
        pos2(
            viewport_rect.right(),
            (y_center - band_half).max(viewport_rect.top()),
        ),
    );
    let bot_rect = Rect::from_min_max(
        pos2(
            viewport_rect.left(),
            (y_center + band_half).min(viewport_rect.bottom()),
        ),
        viewport_rect.max,
    );

    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::unique("yejian_focus_ruler"),
    ));
    painter.rect_filled(top_rect, CornerRadius::ZERO, palette.ruler_dim);
    painter.rect_filled(bot_rect, CornerRadius::ZERO, palette.ruler_dim);
    painter.line_segment(
        [
            pos2(viewport_rect.left(), y_center - band_half),
            pos2(viewport_rect.right(), y_center - band_half),
        ],
        Stroke::new(1.0, palette.ruler_line),
    );
    painter.line_segment(
        [
            pos2(viewport_rect.left(), y_center + band_half),
            pos2(viewport_rect.right(), y_center + band_half),
        ],
        Stroke::new(1.0, palette.ruler_line),
    );
    // The keyboard hint stays outside the line being read, including at the upper edge.
    let hint = crate::i18n::tr("阅读尺  ·  R 关闭", "Reading ruler  ·  R to close");
    let text = painter.layout_no_wrap(
        hint.into(),
        FontId::proportional(11.0),
        palette.text_primary,
    );
    let tag_y = if top_rect.height() >= 32.0 {
        top_rect.bottom() - 17.0
    } else {
        bot_rect.top() + 17.0
    };
    let tag = Rect::from_center_size(
        pos2(viewport_rect.right() - text.size().x * 0.5 - 24.0, tag_y),
        text.size() + vec2(22.0, 9.0),
    );
    painter.rect_filled(tag, 11.0, palette.pill_bg);
    painter.galley(tag.center() - text.size() * 0.5, text, palette.text_primary);
    for side in [-1.0, 1.0] {
        let x = viewport_rect.center().x + side * (viewport_rect.width() * 0.5 - 6.0);
        painter.line_segment(
            [
                pos2(x, y_center - band_half + 5.0),
                pos2(x, y_center + band_half - 5.0),
            ],
            Stroke::new(3.0, palette.accent),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_navigation_pans_to_the_hit_even_on_a_zoomed_right_page() {
        let view = vec2(820., 620.);
        let page = Rect::from_min_size(pos2(2200., 3000.), vec2(2000., 2600.));
        let hit = NormRect { x: 0.78, y: 0.85, width: 0.035, height: 0.02 };
        for rotation in [PageRotation::Deg0, PageRotation::Deg90, PageRotation::Deg180, PageRotation::Deg270] {
            let offset = search_offset(hit, rotation, page, view, vec2(4300., 5800.), true);
            let point = norm_rect_to_screen(hit, rotation, page).center() - offset;
            assert!(point.x > 0. && point.x < view.x);
            assert!(point.y > 0. && point.y < view.y - 65.);
            if point.x > view.x - 484. {
                assert!(point.y >= 360.);
            }
        }
        assert_eq!(search_offset(hit, PageRotation::Deg0, page, view, view, true), Vec2::ZERO);
    }

    #[test]
    fn dual_spread_handles_cover_and_non_cover_book_layouts() {
        assert_eq!(
            build_spreads(5, true),
            vec![(1, None), (2, Some(3)), (4, Some(5))]
        );
        assert_eq!(
            build_spreads(5, false),
            vec![(1, Some(2)), (3, Some(4)), (5, None)]
        );
        assert_eq!(spread_for_page(1, 5, true), (1, None));
        assert_eq!(spread_for_page(3, 5, true), (2, Some(3)));
        assert_eq!(spread_for_page(4, 5, false), (3, Some(4)));
    }

    #[test]
    fn logical_width_scales_from_25_to_500_percent_and_fits_viewport() {
        let a4 = PageSizePt {
            width: 595.0,
            height: 842.0,
        };
        let vp = vec2(1200.0, 820.0);
        let (w100, p100) = compute_logical_page_width(
            a4,
            PageRotation::Deg0,
            ZoomMode::Custom(100.0),
            LayoutMode::Continuous,
            vp,
        );
        assert!((p100 - 100.0).abs() < 0.5);
        assert!((w100 - 595.0 * BASE_LOGICAL_SCALE).abs() < 1.0);

        let (w400, p400) = compute_logical_page_width(
            a4,
            PageRotation::Deg0,
            ZoomMode::Custom(400.0),
            LayoutMode::Continuous,
            vp,
        );
        assert!((p400 - 400.0).abs() < 0.5);
        assert!((w400 - w100 * 4.0).abs() < 2.0);

        let (wfit, _) = compute_logical_page_width(
            a4,
            PageRotation::Deg0,
            ZoomMode::FitWidth,
            LayoutMode::Single,
            vp,
        );
        assert!((wfit - (1200.0 - 64.0)).abs() < 1.0);
    }

    fn linear_visible_and_center(
        cache: &ContinuousLayoutCache,
        vis_top: f32,
        vis_bot: f32,
    ) -> (Vec<u32>, Option<u32>) {
        let vis_mid = (vis_top + vis_bot) * 0.5;
        let mut center_page = None;
        let mut best_center_dist = f32::MAX;
        let mut visible_pages = Vec::new();

        for entry in &cache.pages {
            let dist = ((entry.y + entry.height * 0.5) - vis_mid).abs();
            if dist < best_center_dist {
                best_center_dist = dist;
                center_page = Some(entry.page);
            }
            if entry.y + entry.height < vis_top - CONTINUOUS_VIS_MARGIN
                || entry.y > vis_bot + CONTINUOUS_VIS_MARGIN
            {
                continue;
            }
            visible_pages.push(entry.page);
        }
        (visible_pages, center_page)
    }

    fn mixed_page_sizes(count: usize) -> Vec<PageSizePt> {
        let presets = [
            PageSizePt {
                width: 595.0,
                height: 842.0,
            }, // A4 portrait
            PageSizePt {
                width: 612.0,
                height: 792.0,
            }, // US Letter
            PageSizePt {
                width: 842.0,
                height: 595.0,
            }, // A4 landscape
            PageSizePt {
                width: 420.0,
                height: 1188.0,
            }, // Tall poster
            PageSizePt {
                width: 300.0,
                height: 400.0,
            }, // Small card
        ];
        (0..count).map(|i| presets[i % presets.len()]).collect()
    }

    #[test]
    fn continuous_layout_cache_reuses_and_invalidates_on_key_changes() {
        let sizes = mixed_page_sizes(12);
        let mut slot: Option<Arc<ContinuousLayoutCache>> = None;
        let vp = vec2(1280.0, 800.0);

        let c1 = get_or_build_continuous_layout_cache(
            &mut slot,
            &sizes,
            PageRotation::Deg0,
            ZoomMode::Custom(100.0),
            vp,
            2.0,
        );
        let c2 = get_or_build_continuous_layout_cache(
            &mut slot,
            &sizes,
            PageRotation::Deg0,
            ZoomMode::Custom(100.0),
            vp,
            2.0,
        );
        assert!(
            Arc::ptr_eq(&c1, &c2),
            "identical inputs must reuse cached Arc"
        );

        // Small custom zoom delta invalidates cache via f32::to_bits()
        let c_zoom_delta = get_or_build_continuous_layout_cache(
            &mut slot,
            &sizes,
            PageRotation::Deg0,
            ZoomMode::Custom(100.001),
            vp,
            2.0,
        );
        assert!(!Arc::ptr_eq(&c1, &c_zoom_delta));

        // Zoom mode variant change invalidates cache
        let c_fit_width = get_or_build_continuous_layout_cache(
            &mut slot,
            &sizes,
            PageRotation::Deg0,
            ZoomMode::FitWidth,
            vp,
            2.0,
        );
        assert!(!Arc::ptr_eq(&c_zoom_delta, &c_fit_width));

        // Rotation change invalidates cache
        let c_rot = get_or_build_continuous_layout_cache(
            &mut slot,
            &sizes,
            PageRotation::Deg90,
            ZoomMode::FitWidth,
            vp,
            2.0,
        );
        assert!(!Arc::ptr_eq(&c_fit_width, &c_rot));

        // Viewport width/height resize invalidates cache
        let c_resize_w = get_or_build_continuous_layout_cache(
            &mut slot,
            &sizes,
            PageRotation::Deg90,
            ZoomMode::FitWidth,
            vec2(1280.5, 800.0),
            2.0,
        );
        assert!(!Arc::ptr_eq(&c_rot, &c_resize_w));

        let c_resize_h = get_or_build_continuous_layout_cache(
            &mut slot,
            &sizes,
            PageRotation::Deg90,
            ZoomMode::FitWidth,
            vec2(1280.5, 800.5),
            2.0,
        );
        assert!(!Arc::ptr_eq(&c_resize_w, &c_resize_h));

        // DPI (ppp) change invalidates cache
        let c_dpi = get_or_build_continuous_layout_cache(
            &mut slot,
            &sizes,
            PageRotation::Deg90,
            ZoomMode::FitWidth,
            vec2(1280.5, 800.5),
            2.25,
        );
        assert!(!Arc::ptr_eq(&c_resize_h, &c_dpi));

        // Verify per-page effective_zoom_pct matches compute_logical_page_width
        for (idx, &pt) in sizes.iter().enumerate() {
            let page = idx as u32 + 1;
            let (_, expected_pct) = compute_logical_page_width(
                pt,
                PageRotation::Deg90,
                ZoomMode::FitWidth,
                LayoutMode::Continuous,
                vec2(1280.5, 800.5),
            );
            let entry = c_dpi.page(page).expect("cached page must exist");
            assert!((entry.effective_zoom_pct - expected_pct).abs() < 1e-4);
        }
    }

    #[test]
    fn continuous_layout_handles_empty_single_and_overscrolled_documents() {
        let vp = vec2(1000.0, 700.0);

        // Empty document
        let empty =
            ContinuousLayoutCache::build(&[], PageRotation::Deg0, ZoomMode::FitWidth, vp, 2.0);
        assert!(empty.pages.is_empty());
        assert_eq!(empty.visible_page_range(0.0, 700.0), 0..0);
        assert_eq!(empty.center_page(350.0), None);
        assert_eq!(empty.page(1), None);
        assert_eq!(empty.page(0), None);
        assert_eq!(empty.total_content_h, vp.y);

        // Single-page document
        let single_sizes = [PageSizePt {
            width: 595.0,
            height: 842.0,
        }];
        let single = ContinuousLayoutCache::build(
            &single_sizes,
            PageRotation::Deg0,
            ZoomMode::Custom(100.0),
            vp,
            2.0,
        );
        assert_eq!(single.pages.len(), 1);
        assert_eq!(single.visible_page_range(-5000.0, -4000.0), 0..0);
        assert_eq!(single.center_page(-4500.0), Some(1));
        assert_eq!(single.visible_page_range(0.0, 700.0), 0..1);
        assert_eq!(single.center_page(350.0), Some(1));
        assert_eq!(single.visible_page_range(50_000.0, 51_000.0), 0..0);
        assert_eq!(single.center_page(50_500.0), Some(1));
    }

    #[test]
    fn continuous_layout_binary_search_matches_linear_scan_on_1000_mixed_pages() {
        let sizes = mixed_page_sizes(1_000);
        let vp = vec2(1280.0, 820.0);
        let cache = ContinuousLayoutCache::build(
            &sizes,
            PageRotation::Deg0,
            ZoomMode::Custom(115.0),
            vp,
            2.0,
        );
        assert_eq!(cache.pages.len(), 1_000);

        // Check exact midpoint tie-breaking between page 1 and page 2
        let mid0 = cache.pages[0].y + cache.pages[0].height * 0.5;
        let mid1 = cache.pages[1].y + cache.pages[1].height * 0.5;
        let exact_tie = (mid0 + mid1) * 0.5;
        let (_, linear_tie_center) = linear_visible_and_center(&cache, exact_tie, exact_tie);
        assert_eq!(cache.center_page(exact_tie), linear_tie_center);

        // Probe across overscrolled top, every few pages, gaps, and overscrolled bottom
        let total_h = cache.total_content_h;
        let mut test_windows: Vec<(f32, f32)> = vec![
            (-2000.0, -1200.0),
            (-500.0, 300.0),
            (0.0, 820.0),
            (total_h - 820.0, total_h),
            (total_h + 100.0, total_h + 900.0),
            (total_h + 5000.0, total_h + 5800.0),
        ];
        // Sample 250 positions across the full document with varying viewport heights
        for step in 0..250 {
            let frac = step as f32 / 249.0;
            let top = frac * total_h;
            let h = match step % 3 {
                0 => 10.0,   // narrow slit (can fall inside inter-page gap)
                1 => 820.0,  // standard viewport
                _ => 2400.0, // tall multi-page viewport
            };
            test_windows.push((top, top + h));
        }
        // Also test directly at page boundaries and inter-page gaps
        for idx in [0usize, 1, 2, 499, 500, 998, 999] {
            let p = cache.pages[idx];
            test_windows.push((p.y - 40.0, p.y - 40.0));
            test_windows.push((p.y + p.height + 11.0, p.y + p.height + 11.0));
            test_windows.push((p.y, p.y + p.height));
        }

        for (vis_top, vis_bot) in test_windows {
            let vis_mid = (vis_top + vis_bot) * 0.5;
            let (expected_vis, expected_center) =
                linear_visible_and_center(&cache, vis_top, vis_bot);
            let range = cache.visible_page_range(vis_top, vis_bot);
            let actual_vis: Vec<u32> = cache.pages[range].iter().map(|p| p.page).collect();
            let actual_center = cache.center_page(vis_mid);
            assert_eq!(
                actual_vis, expected_vis,
                "visible mismatch for window [{vis_top}, {vis_bot}]"
            );
            assert_eq!(
                actual_center, expected_center,
                "center mismatch for window [{vis_top}, {vis_bot}]"
            );
        }
    }

    #[test]
    #[ignore = "local microbenchmark; run with --release -- --ignored --nocapture"]
    fn bench_viewport_continuous_layout_and_text_borrow() {
        use std::hint::black_box;
        use std::time::Instant;
        use yejian_core::{CharBox, PageTextData, PdfRect, TextRect};

        let sizes = mixed_page_sizes(1_000);
        let vp = vec2(1280.0, 820.0);
        let iterations = 2_000usize;

        // 1. Continuous layout: uncached rebuild + linear scan vs cached O(log N) lookup
        let t0 = Instant::now();
        let mut linear_acc = 0u64;
        for i in 0..iterations {
            let cache = ContinuousLayoutCache::build(
                &sizes,
                PageRotation::Deg0,
                ZoomMode::Custom(100.0),
                vp,
                2.0,
            );
            let vis_top = (i as f32 * 53.0) % cache.total_content_h;
            let (vis, center) = linear_visible_and_center(&cache, vis_top, vis_top + vp.y);
            linear_acc += vis.len() as u64 + center.unwrap_or(0) as u64;
        }
        let uncached_dur = t0.elapsed();
        black_box(linear_acc);

        let mut slot: Option<Arc<ContinuousLayoutCache>> = None;
        let t1 = Instant::now();
        let mut cached_acc = 0u64;
        for i in 0..iterations {
            let cache = get_or_build_continuous_layout_cache(
                &mut slot,
                &sizes,
                PageRotation::Deg0,
                ZoomMode::Custom(100.0),
                vp,
                2.0,
            );
            let vis_top = (i as f32 * 53.0) % cache.total_content_h;
            let vis_bot = vis_top + vp.y;
            let range = cache.visible_page_range(vis_top, vis_bot);
            let center = cache.center_page((vis_top + vis_bot) * 0.5);
            cached_acc += range.len() as u64 + center.unwrap_or(0) as u64;
        }
        let cached_dur = t1.elapsed();
        black_box(cached_acc);

        // 2. Dense PageTextData: per-frame clone vs direct borrow
        let dense_chars: Vec<CharBox> = (0..3_000)
            .map(|idx| CharBox {
                ch: if idx % 6 == 5 { ' ' } else { 'a' },
                byte_offset: idx,
                char_index: idx,
                rect_norm: NormRect {
                    x: (idx % 80) as f32 * 0.01,
                    y: (idx / 80) as f32 * 0.02,
                    width: 0.008,
                    height: 0.015,
                },
                rect_pt: PdfRect {
                    left: 0.0,
                    bottom: 0.0,
                    right: 5.0,
                    top: 10.0,
                },
            })
            .collect();
        let dense_words: Vec<TextRect> = (0..500)
            .map(|idx| TextRect {
                text: format!("word{idx:04}"),
                start_char: idx * 6,
                end_char: idx * 6 + 5,
                rect_norm: NormRect {
                    x: 0.1,
                    y: 0.1,
                    width: 0.05,
                    height: 0.02,
                },
                rect_pt: PdfRect {
                    left: 0.0,
                    bottom: 0.0,
                    right: 10.0,
                    top: 10.0,
                },
            })
            .collect();
        let dense_text = PageTextData {
            page: 1,
            text: dense_chars.iter().map(|c| c.ch).collect(),
            chars: dense_chars,
            words: dense_words,
        };
        let mut cache_map = std::collections::HashMap::new();
        cache_map.insert(1u32, dense_text);

        let text_iters = 5_000usize;
        let t2 = Instant::now();
        let mut clone_acc = 0usize;
        for _ in 0..text_iters {
            if let Some(cloned) = cache_map.get(&1).cloned() {
                clone_acc += black_box(cloned.chars.len());
            }
        }
        let clone_dur = t2.elapsed();
        black_box(clone_acc);

        let t3 = Instant::now();
        let mut borrow_acc = 0usize;
        for _ in 0..text_iters {
            if let Some(borrowed) = cache_map.get(&1) {
                borrow_acc += black_box(borrowed.chars.len());
            }
        }
        let borrow_dur = t3.elapsed();
        black_box(borrow_acc);

        println!(
            "1000-page continuous layout ({iterations} frames): uncached+linear={uncached_dur:?} vs cached+bsearch={cached_dur:?}"
        );
        println!(
            "Dense PageTextData ({text_iters} lookups): clone={clone_dur:?} vs borrow={borrow_dur:?}"
        );
    }
}

/// Keep the point under the pointer (or pinch centre) fixed across a zoom step: the content
/// coordinate under the anchor scales with the zoom, so the new offset is
/// `(old_offset + anchor) * ratio - anchor`.
fn apply_zoom_anchor(scroll: egui::ScrollArea, tab: &mut DocumentTab) -> egui::ScrollArea {
    match tab.zoom_anchor.take() {
        Some(a) => scroll.scroll_offset(anchored_offset(tab.last_scroll_offset, a.point, a.ratio)),
        None => scroll,
    }
}

fn anchored_offset(offset: egui::Vec2, point: egui::Vec2, ratio: f32) -> egui::Vec2 {
    ((offset + point) * ratio - point).max(egui::Vec2::ZERO)
}

#[cfg(test)]
mod zoom_anchor_tests {
    use super::anchored_offset;
    use eframe::egui::vec2;

    #[test]
    fn point_under_pointer_stays_put() {
        // Content point under the pointer before: offset + point = (100+200, 50+300).
        let next = anchored_offset(vec2(100.0, 50.0), vec2(200.0, 300.0), 2.0);
        // After doubling, that content point is at (600, 700); minus the pointer gives the offset.
        assert_eq!(next, vec2(400.0, 400.0));
        // Zooming out near the top-left never scrolls past the start.
        assert_eq!(
            anchored_offset(vec2(0.0, 0.0), vec2(10.0, 10.0), 0.5),
            vec2(0.0, 0.0)
        );
    }
}
