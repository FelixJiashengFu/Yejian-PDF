//! Retina physical-pixel math, >250% viewport tile partitioning, deterministic theme
//! signature hashing, and bounded LRU texture caches.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

use eframe::egui::{Pos2, Rect, TextureHandle, Vec2, pos2, vec2};
use eframe::emath::GuiRounding as _;
use yejian_core::{PageRotation, PageSizePt, ThemeRenderOptions};

/// When either physical dimension exceeds this threshold (e.g. >250% Retina zoom),
/// switch automatically from full-page rasterization to 1024×1024 viewport-tiled rendering.
pub const TILE_THRESHOLD_PX: u32 = 3072;

/// Physical pixel edge size for high-zoom vector tiles.
pub const TILE_SIZE_PX: u32 = 1024;

/// Maximum longest-side resolution for the instant pan backdrop rendered beneath tiles.
pub const BASE_BACKDROP_MAX_PX: u32 = 2048;

/// Physical-pixel layout metrics for rendering one PDF page at a requested logical width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicalPageMetrics {
    /// Target physical bitmap width in pixels.
    pub phys_w: u32,
    /// Target physical bitmap height in pixels.
    pub phys_h: u32,
    /// Scale factor relative to 72-DPI PDF points (`phys_w / rotated_pt_w`).
    pub scale: f32,
    /// True when the page exceeds [`TILE_THRESHOLD_PX`] and should use 1024×1024 tiled rendering.
    pub needs_tiling: bool,
}

/// Compute exact physical pixel dimensions for a rotated page rendered at `logical_width`
/// on a monitor with `pixels_per_point` (e.g. `2.0` on macOS Retina, `1.25/1.5/2.0` on Windows).
pub fn compute_physical_page_size(
    page_pt: PageSizePt,
    rotation: PageRotation,
    logical_width: f32,
    ppp: f32,
) -> PhysicalPageMetrics {
    let rot = page_pt.rotated(rotation);
    let pt_w = rot.width.max(1.0);
    let pt_h = rot.height.max(1.0);
    let ppp = ppp.max(0.5);

    let phys_w = (logical_width.max(64.0) * ppp).round().max(64.0) as u32;
    let scale = (phys_w as f32 / pt_w).max(0.1);
    let phys_h = (pt_h * scale).round().max(64.0) as u32;
    let needs_tiling = phys_w.max(phys_h) > TILE_THRESHOLD_PX;

    PhysicalPageMetrics {
        phys_w,
        phys_h,
        scale,
        needs_tiling,
    }
}

/// Snap a page's top-left origin to exact physical monitor pixels and compute its exact 1:1
/// logical display rectangle (`texture_px / pixels_per_point`) for zero-resampling clarity.
pub fn snap_texture_rect_1to1(left: f32, top: f32, tex_w: usize, tex_h: usize, ppp: f32) -> Rect {
    let ppp = ppp.max(0.5);
    let origin = pos2(left, top).round_to_pixels(ppp);
    let size = vec2(tex_w as f32 / ppp, tex_h as f32 / ppp);
    Rect::from_min_size(origin, size)
}

/// Snap an arbitrary tile placement inside a physical-pixel-snapped page origin.
pub fn snap_tile_rect_1to1(
    page_origin: Pos2,
    tile_x: u32,
    tile_y: u32,
    tex_w: usize,
    tex_h: usize,
    ppp: f32,
) -> Rect {
    let ppp = ppp.max(0.5);
    let origin = pos2(
        page_origin.x + tile_x as f32 / ppp,
        page_origin.y + tile_y as f32 / ppp,
    )
    .round_to_pixels(ppp);
    let size = Vec2::new(tex_w as f32 / ppp, tex_h as f32 / ppp);
    Rect::from_min_size(origin, size)
}

/// One physical-pixel tile rectangle inside a virtual high-zoom page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileSpec {
    pub tile_x: u32,
    pub tile_y: u32,
    pub tile_w: u32,
    pub tile_h: u32,
    /// True if directly intersecting the visible viewport (High priority); false if prefetch margin.
    pub is_visible: bool,
}

/// Partition the visible slice `[vis_min_x..vis_max_x, vis_min_y..vis_max_y]` of a virtual
/// `(full_w, full_h)` page into aligned `tile_size × tile_size` physical tiles plus an optional
/// ring of prefetch tiles around the viewport.
#[allow(clippy::too_many_arguments)]
pub fn compute_visible_tiles(
    full_w: u32,
    full_h: u32,
    vis_min_x: f32,
    vis_min_y: f32,
    vis_max_x: f32,
    vis_max_y: f32,
    tile_size: u32,
    prefetch_margin_tiles: u32,
) -> Vec<TileSpec> {
    if full_w == 0 || full_h == 0 || tile_size == 0 {
        return Vec::new();
    }
    let fw = full_w as f32;
    let fh = full_h as f32;
    let vx0 = vis_min_x.clamp(0.0, fw);
    let vy0 = vis_min_y.clamp(0.0, fh);
    let vx1 = vis_max_x.clamp(0.0, fw);
    let vy1 = vis_max_y.clamp(0.0, fh);
    if vx1 <= vx0 || vy1 <= vy0 {
        return Vec::new();
    }

    let cols = full_w.div_ceil(tile_size);
    let rows = full_h.div_ceil(tile_size);

    let vis_col0 = ((vx0.floor() as u32) / tile_size).min(cols.saturating_sub(1));
    let vis_row0 = ((vy0.floor() as u32) / tile_size).min(rows.saturating_sub(1));
    let vis_col1 =
        (((vx1.ceil() as u32).saturating_sub(1)) / tile_size).min(cols.saturating_sub(1));
    let vis_row1 =
        (((vy1.ceil() as u32).saturating_sub(1)) / tile_size).min(rows.saturating_sub(1));

    let col0 = vis_col0.saturating_sub(prefetch_margin_tiles);
    let row0 = vis_row0.saturating_sub(prefetch_margin_tiles);
    let col1 = (vis_col1 + prefetch_margin_tiles).min(cols.saturating_sub(1));
    let row1 = (vis_row1 + prefetch_margin_tiles).min(rows.saturating_sub(1));

    let mut visible = Vec::new();
    let mut prefetch = Vec::new();

    for row in row0..=row1 {
        for col in col0..=col1 {
            let tx = col * tile_size;
            let ty = row * tile_size;
            let tw = tile_size.min(full_w.saturating_sub(tx));
            let th = tile_size.min(full_h.saturating_sub(ty));
            if tw == 0 || th == 0 {
                continue;
            }
            let is_vis = col >= vis_col0 && col <= vis_col1 && row >= vis_row0 && row <= vis_row1;
            let spec = TileSpec {
                tile_x: tx,
                tile_y: ty,
                tile_w: tw,
                tile_h: th,
                is_visible: is_vis,
            };
            if is_vis {
                visible.push(spec);
            } else {
                prefetch.push(spec);
            }
        }
    }

    visible.extend(prefetch);
    visible
}

#[allow(unused_imports)]
pub use yejian_core::{FROST_BACKDROP_WIDTH, make_frost_backdrop};

/// Stable 64-bit FNV-1a signature for [`ThemeRenderOptions`] so cache keys invalidate cleanly
/// whenever paper-ink, Smart Image Preservation, adaptive diagram, contrast, gamma, or sharpen changes.
pub fn theme_signature(opts: &ThemeRenderOptions) -> u64 {
    let clamped = opts.clamped();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    mix(clamped.paper_ink.id.as_bytes());
    mix(&[
        clamped.paper_ink.mode as u8,
        clamped.paper_ink.polarity as u8,
    ]);
    mix(&clamped.paper_ink.paper.rgb.as_array());
    mix(&clamped.paper_ink.ink.rgb.as_array());
    mix(&[
        u8::from(clamped.preserve_images),
        u8::from(clamped.smart_diagram_adaptive),
    ]);
    let contrast_q = (clamped.contrast * 100.0).round() as i32;
    let gamma_q = (clamped.gamma * 100.0).round() as i32;
    let sharpen_q = (clamped.sharpen * 100.0).round() as i32;
    mix(&contrast_q.to_le_bytes());
    mix(&gamma_q.to_le_bytes());
    mix(&sharpen_q.to_le_bytes());
    h
}

/// Cache key for full-page textures (including base backdrops for tiled mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageCacheKey {
    pub doc_id: u64,
    pub page: u32,
    pub phys_width: u32,
    pub rotation: PageRotation,
    pub theme_sig: u64,
}

/// Cache key for >250% physical-pixel tiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileCacheKey {
    pub doc_id: u64,
    pub page: u32,
    /// Quantized scale (`(scale * 1000.0).round() as u32`) to avoid float hash issues.
    pub scale_milli: u32,
    pub tile_x: u32,
    pub tile_y: u32,
    pub tile_w: u32,
    pub tile_h: u32,
    pub rotation: PageRotation,
    pub theme_sig: u64,
}

/// Cache key for sidebar HiDPI thumbnails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThumbCacheKey {
    pub doc_id: u64,
    pub page: u32,
    pub phys_width: u32,
    pub rotation: PageRotation,
    pub theme_sig: u64,
}

/// Cache key for full-viewport reading background texture.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BackgroundCacheKey {
    pub preset_id: Option<String>,
    pub custom_image_rev: u64,
    pub width: u32,
    pub height: u32,
    pub dim_q: u16,
    pub blur_q: u16,
}

/// Maximum automatic render attempts per page/tile before showing an inline recovery card.
pub const MAX_PAGE_RENDER_ATTEMPTS: u8 = 2;

/// Stored GPU texture entry with exact physical resolution metadata.
#[derive(Clone)]
pub struct CachedTexture {
    pub handle: TextureHandle,
    pub phys_w: u32,
    pub phys_h: u32,
}

/// Per-page / per-tile render lifecycle state machine.
#[derive(Clone)]
pub enum PageRenderState {
    /// Render in progress or scheduled for automatic retry.
    Pending { attempts: u8 },
    /// Render succeeded and GPU texture is ready to paint.
    Ready(CachedTexture),
    /// Render failed after reaching [`MAX_PAGE_RENDER_ATTEMPTS`]; waits for manual Retry.
    Failed { attempts: u8, error: String },
}

impl PageRenderState {
    /// Record a failed render attempt and advance the state machine.
    /// Returns `(next_state, entered_failed)` where `entered_failed` is true on the transition
    /// into [`PageRenderState::Failed`].
    pub fn record_failure(prev: Option<&Self>, error: String) -> (Self, bool) {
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

/// Approximate resident RGBA payload, excluding driver overhead and transient uploads.
pub const PAGE_BYTES: usize = 224 << 20;
pub const TILE_BYTES: usize = 192 << 20;
pub const THUMB_BYTES: usize = 32 << 20;

impl CachedTexture {
    pub fn byte_size(&self) -> usize {
        (self.phys_w as usize).saturating_mul(self.phys_h as usize).saturating_mul(4)
    }
}

impl PageRenderState {
    pub fn byte_size(&self) -> usize {
        match self {
            Self::Ready(texture) => texture.byte_size(),
            Self::Pending { .. } => 0,
            Self::Failed { error, .. } => error.capacity(),
        }
    }
}

/// Small LRU bounded by both entry count and estimated payload. A single oversized
/// entry can stand alone so rendering the current page always makes progress.
#[derive(Debug)]
pub struct LruCache<K, V> {
    capacity: usize,
    budget: usize,
    used: usize,
    weight: fn(&V) -> usize,
    entries: HashMap<K, V>,
    order: VecDeque<K>,
}

impl<K: Eq + Hash + Clone, V> LruCache<K, V> {
    #[cfg(test)]
    pub fn new(capacity: usize) -> Self {
        Self::with_budget(capacity, usize::MAX, |_| 0)
    }

    pub fn with_budget(capacity: usize, budget: usize, weight: fn(&V) -> usize) -> Self {
        Self {
            capacity: capacity.max(1),
            budget,
            used: 0,
            weight,
            entries: HashMap::with_capacity(capacity.max(1)),
            order: VecDeque::with_capacity(capacity.max(1)),
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    pub fn peek(&self, key: &K) -> Option<&V> {
        self.entries.get(key)
    }

    pub fn get(&mut self, key: &K) -> Option<&V> {
        if self.entries.contains_key(key) {
            self.touch(key);
            self.entries.get(key)
        } else {
            None
        }
    }

    pub fn insert(&mut self, key: K, value: V) {
        if let Some(previous) = self.entries.remove(&key) {
            self.used -= (self.weight)(&previous);
            self.order.retain(|k| k != &key);
        }
        let weight = (self.weight)(&value);
        while self.entries.len() >= self.capacity || self.used > self.budget.saturating_sub(weight) {
            let Some(oldest) = self.order.pop_front() else { break };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.used -= (self.weight)(&entry);
            }
        }
        self.used += weight;
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
    }

    pub fn retain<F>(&mut self, mut keep: F)
    where
        F: FnMut(&K, &V) -> bool,
    {
        self.entries.retain(|k, v| {
            let retain = keep(k, v);
            if !retain { self.used -= (self.weight)(v); }
            retain
        });
        self.order.retain(|k| self.entries.contains_key(k));
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.entries.iter()
    }

    pub fn clear(&mut self) {
        self.used = 0;
        self.entries.clear();
        self.order.clear();
    }

    fn touch(&mut self, key: &K) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
    }
}

/// Find the closest already-rendered full-page texture for `(doc_id, page)` to display as a smooth
/// bilinear (`LINEAR`) preview while the exact HiDPI/themed texture renders in the background.
pub fn find_fallback_page_texture<'a>(
    cache: &'a LruCache<PageCacheKey, PageRenderState>,
    doc_id: u64,
    page: u32,
    rotation: PageRotation,
    target_phys_w: u32,
    preferred_theme_sig: u64,
) -> Option<&'a CachedTexture> {
    let mut best: Option<(u8, u32, &'a CachedTexture)> = None;
    for (k, v) in cache.iter() {
        let PageRenderState::Ready(tex) = v else {
            continue;
        };
        if k.doc_id != doc_id || k.page != page || k.rotation != rotation {
            continue;
        }
        let tier = if k.theme_sig == preferred_theme_sig {
            0u8
        } else {
            1u8
        };
        let dist = k.phys_width.abs_diff(target_phys_w);
        let better = match best {
            None => true,
            Some((bt, bd, _)) => (tier, dist) < (bt, bd),
        };
        if better {
            best = Some((tier, dist, tex));
        }
    }
    best.map(|(_, _, tex)| tex)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yejian_core::resolve_paper_ink;

    #[test]
    fn pixel_snapping_lands_on_exact_physical_boundaries() {
        let ppp = 2.0;
        let rect = snap_texture_rect_1to1(123.3, 45.7, 1360, 1923, ppp);
        // 123.3 * 2 = 246.6 -> 247 -> 123.5; 45.7 * 2 = 91.4 -> 91 -> 45.5
        assert_eq!((rect.min.x * ppp).fract(), 0.0);
        assert_eq!((rect.min.y * ppp).fract(), 0.0);
        assert!((rect.width() * ppp - 1360.0).abs() < 1e-4);
        assert!((rect.height() * ppp - 1923.0).abs() < 1e-4);

        let tile = snap_tile_rect_1to1(rect.min, 1024, 512, 336, 1024, ppp);
        assert_eq!((tile.min.x * ppp).fract(), 0.0);
        assert_eq!((tile.min.y * ppp).fract(), 0.0);
        assert!((tile.min.x - (rect.min.x + 512.0)).abs() < 1e-4);
        assert!((tile.min.y - (rect.min.y + 256.0)).abs() < 1e-4);
    }

    #[test]
    fn physical_metrics_triggers_tiling_above_threshold() {
        let a4 = PageSizePt {
            width: 595.0,
            height: 842.0,
        };
        // Normal 100% Retina: ~1360x1924 -> no tiling
        let m1 = compute_physical_page_size(a4, PageRotation::Deg0, 680.0, 2.0);
        assert_eq!(m1.phys_w, 1360);
        assert!(!m1.needs_tiling);

        // 400% Retina: logical 2720 -> phys 5440x7699 -> needs tiling!
        let m4 = compute_physical_page_size(a4, PageRotation::Deg0, 2720.0, 2.0);
        assert_eq!(m4.phys_w, 5440);
        assert!(m4.needs_tiling);

        // 90° rotation swaps axes
        let m_rot = compute_physical_page_size(a4, PageRotation::Deg90, 842.0, 2.0);
        assert_eq!(m_rot.phys_w, 1684);
        assert_eq!(m_rot.phys_h, 1190);
    }

    #[test]
    fn visible_tiles_partitions_viewport_and_prefetch_margin_without_overflow() {
        let tiles =
            compute_visible_tiles(3572, 4745, 1000.0, 1000.0, 2100.0, 2200.0, TILE_SIZE_PX, 1);
        assert!(!tiles.is_empty());
        // Visible tiles come first
        let first_prefetch = tiles.iter().position(|t| !t.is_visible);
        if let Some(idx) = first_prefetch {
            assert!(tiles[..idx].iter().all(|t| t.is_visible));
            assert!(tiles[idx..].iter().all(|t| !t.is_visible));
        }
        // Every tile stays strictly within page bounds
        for t in &tiles {
            assert!(t.tile_x + t.tile_w <= 3572);
            assert!(t.tile_y + t.tile_h <= 4745);
            assert!(t.tile_w > 0 && t.tile_h > 0);
        }
        // Edge tile clamping test on bottom-right corner
        let corner = compute_visible_tiles(3572, 4745, 3100.0, 4100.0, 3572.0, 4745.0, 1024, 0);
        assert_eq!(corner.len(), 1);
        assert_eq!(corner[0].tile_x, 3072);
        assert_eq!(corner[0].tile_y, 4096);
        assert_eq!(corner[0].tile_w, 500);
        assert_eq!(corner[0].tile_h, 649);
    }

    #[test]
    fn lru_respects_payload_budget_on_replace_retain_and_clear() {
        let mut cache = LruCache::with_budget(4, 12, |v: &usize| *v);
        cache.insert(1, 7);
        cache.insert(2, 4);
        assert!(cache.get(&1).is_some());
        cache.insert(3, 5);
        assert!(!cache.contains(&2));
        assert_eq!(cache.used, 12);
        cache.insert(1, 2);
        assert_eq!(cache.used, 7);
        cache.retain(|key, _| *key == 3);
        assert_eq!(cache.used, 5);
        cache.insert(4, 13);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.used, 13);
        cache.insert(5, 0);
        assert_eq!(cache.used, 0);
        cache.insert(6, 7);
        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.used, 0);
    }

    #[test]
    fn long_retina_scroll_keeps_full_resolution_at_a_bounded_cost() {
        let mut cache = LruCache::with_budget(36, PAGE_BYTES, |v: &usize| *v);
        let bytes = 2048 * 2898 * 4;
        for page in 1..=1000 {
            cache.insert(page, bytes);
            assert!(cache.used <= PAGE_BYTES);
            assert_eq!(cache.peek(&page), Some(&bytes));
        }
        assert_eq!(cache.len(), PAGE_BYTES / bytes);
        assert!(cache.contains(&999));
        assert!(!cache.contains(&1));
    }

    #[test]
    fn lru_cache_evicts_least_recently_used_entry() {
        let mut lru = LruCache::new(3);
        lru.insert("a", 1);
        lru.insert("b", 2);
        lru.insert("c", 3);
        assert_eq!(lru.get(&"a"), Some(&1)); // "a" becomes MRU; "b" is now LRU
        lru.insert("d", 4);
        assert!(!lru.contains(&"b"));
        assert!(lru.contains(&"a"));
        assert!(lru.contains(&"c"));
        assert!(lru.contains(&"d"));
        assert_eq!(lru.len(), 3);
    }

    #[test]
    fn theme_signature_changes_on_clarity_and_preserve_toggle() {
        let ink = resolve_paper_ink(Some("night"), None, None).unwrap();
        let o1 = ThemeRenderOptions::new(ink.clone());
        let mut o2 = ThemeRenderOptions::new(ink.clone());
        o2.preserve_images = false;
        let mut o3 = ThemeRenderOptions::new(ink);
        o3.contrast = 1.2;
        assert_ne!(theme_signature(&o1), theme_signature(&o2));
        assert_ne!(theme_signature(&o1), theme_signature(&o3));
    }

    #[test]
    fn page_render_state_stops_after_two_automatic_attempts() {
        let (s1, entered1) = PageRenderState::record_failure(None, "corrupt stream".into());
        assert!(!entered1);
        assert!(matches!(s1, PageRenderState::Pending { attempts: 1 }));

        let (s2, entered2) = PageRenderState::record_failure(Some(&s1), "corrupt stream".into());
        assert!(entered2);
        assert!(matches!(
            s2,
            PageRenderState::Failed {
                attempts: MAX_PAGE_RENDER_ATTEMPTS,
                ..
            }
        ));

        // Subsequent failure on an already-failed state does not re-trigger the failure transition.
        let (s3, entered3) = PageRenderState::record_failure(Some(&s2), "corrupt stream".into());
        assert!(!entered3);
        assert!(matches!(s3, PageRenderState::Failed { .. }));
    }
}
