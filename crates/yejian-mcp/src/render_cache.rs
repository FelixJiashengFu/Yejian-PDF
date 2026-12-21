//! Bounded, thread-safe LRU cache for server-side rendered PDF pages and thumbnails.
//!
//! Enforces both a maximum entry count and a maximum total byte budget so server
//! memory remains strictly bounded across interactive page flips and thumbnail loads.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use serde_json::Value;
use yejian_core::{ImageOutputFormat, PageRotation, ThemeRenderOptions};

/// Default maximum number of cached rendered pages and thumbnails.
pub const DEFAULT_RENDER_CACHE_MAX_ENTRIES: usize = 64;

/// Default maximum total encoded image bytes held in `RenderCache` (64 MiB).
pub const DEFAULT_RENDER_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;

/// Canonicalize an `f32` into deterministic IEEE-754 bits (collapsing `-0.0` to `+0.0`).
#[inline]
pub fn canonical_f32_bits(value: f32) -> u32 {
    if value == 0.0 {
        0.0f32.to_bits()
    } else {
        value.to_bits()
    }
}

/// Distinguishes full themed page renders from unthemed thumbnail renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderKind {
    Page,
    Thumbnail,
}

/// Target sizing specification used in a render request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderSizingKey {
    TargetWidth(u32),
    ScaleBits(u32),
}

impl RenderSizingKey {
    pub fn from_scale(scale: f32) -> Self {
        Self::ScaleBits(canonical_f32_bits(scale))
    }
}

/// Normalized theme and clarity parameters included in `RenderCacheKey`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ThemeCacheKey {
    pub paper_ink_id: String,
    pub paper_hex: String,
    pub ink_hex: String,
    pub is_custom: bool,
    pub preserve_images: bool,
    pub smart_diagram_adaptive: bool,
    pub contrast_bits: u32,
    pub gamma_bits: u32,
    pub sharpen_bits: u32,
}

impl From<&ThemeRenderOptions> for ThemeCacheKey {
    fn from(opts: &ThemeRenderOptions) -> Self {
        Self {
            paper_ink_id: opts.paper_ink.id.clone(),
            paper_hex: opts.paper_ink.paper.hex.clone(),
            ink_hex: opts.paper_ink.ink.hex.clone(),
            is_custom: opts.paper_ink.is_custom,
            preserve_images: opts.preserve_images,
            smart_diagram_adaptive: opts.smart_diagram_adaptive,
            contrast_bits: canonical_f32_bits(opts.contrast),
            gamma_bits: canonical_f32_bits(opts.gamma),
            sharpen_bits: canonical_f32_bits(opts.sharpen),
        }
    }
}

/// Composite cache key uniquely identifying a rendered page or thumbnail.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RenderCacheKey {
    pub doc_key: String,
    pub page: u32,
    pub kind: RenderKind,
    pub sizing: RenderSizingKey,
    pub rotation: PageRotation,
    pub theme: Option<ThemeCacheKey>,
    pub format: ImageOutputFormat,
}

impl RenderCacheKey {
    /// Construct a cache key for a themed `yejian_app_render_page` request.
    pub fn for_page(
        doc_key: impl Into<String>,
        page: u32,
        sizing: RenderSizingKey,
        rotation: PageRotation,
        theme_opts: &ThemeRenderOptions,
        format: ImageOutputFormat,
    ) -> Self {
        Self {
            doc_key: doc_key.into(),
            page,
            kind: RenderKind::Page,
            sizing,
            rotation,
            theme: Some(ThemeCacheKey::from(theme_opts)),
            format,
        }
    }

    /// Construct a cache key for an unthemed `yejian_app_thumbnails` request.
    pub fn for_thumbnail(
        doc_key: impl Into<String>,
        page: u32,
        target_width: u32,
        format: ImageOutputFormat,
    ) -> Self {
        Self {
            doc_key: doc_key.into(),
            page,
            kind: RenderKind::Thumbnail,
            sizing: RenderSizingKey::TargetWidth(target_width),
            rotation: PageRotation::Deg0,
            theme: None,
            format,
        }
    }
}

/// Cached encoded image payload and metadata for a rendered page or thumbnail.
#[derive(Debug, Clone)]
pub struct CachedRender {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub mime_type: &'static str,
    pub image_boxes: Vec<Value>,
}

impl CachedRender {
    /// Encoded payload size in bytes used for cache byte-budget accounting.
    #[inline]
    pub fn byte_size(&self) -> usize {
        self.bytes.len()
    }

    /// Format the cached encoded bytes as a `data:<mime>;base64,...` URL.
    pub fn to_data_url(&self) -> String {
        let b64 = base64::engine::general_purpose::STANDARD.encode(&self.bytes);
        format!("data:{};base64,{b64}", self.mime_type)
    }
}

/// Snapshot of `RenderCache` counters and current occupancy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RenderCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub entries: usize,
    pub total_bytes: usize,
}

struct RenderCacheEntry {
    key: RenderCacheKey,
    value: Arc<CachedRender>,
    byte_size: usize,
}

struct RenderCacheInner {
    /// Ordered from least-recently-used (front) to most-recently-used (back).
    entries: VecDeque<RenderCacheEntry>,
    total_bytes: usize,
}

/// Bounded, thread-safe LRU cache for encoded page renders and thumbnails.
pub struct RenderCache {
    inner: Mutex<RenderCacheInner>,
    max_entries: usize,
    max_bytes: usize,
    hits: AtomicU64,
    misses: AtomicU64,
    evictions: AtomicU64,
}

impl Default for RenderCache {
    fn default() -> Self {
        Self::new(
            DEFAULT_RENDER_CACHE_MAX_ENTRIES,
            DEFAULT_RENDER_CACHE_MAX_BYTES,
        )
    }
}

impl RenderCache {
    /// Create a new `RenderCache` bounded by `max_entries` and `max_bytes`.
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        let max_entries = max_entries.max(1);
        Self {
            inner: Mutex::new(RenderCacheInner {
                entries: VecDeque::with_capacity(max_entries.min(256)),
                total_bytes: 0,
            }),
            max_entries,
            max_bytes,
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            evictions: AtomicU64::new(0),
        }
    }

    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// Look up a cached render by key, promoting it to most-recently-used on hit.
    pub fn get(&self, key: &RenderCacheKey) -> Option<Arc<CachedRender>> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = guard.entries.iter().position(|e| &e.key == key)
            && let Some(entry) = guard.entries.remove(pos)
        {
            let value = entry.value.clone();
            guard.entries.push_back(entry);
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Some(value);
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        None
    }

    /// Insert an encoded render into the cache, evicting LRU entries as needed to stay
    /// within both `max_entries` and `max_bytes`.
    ///
    /// If a single entry exceeds `max_bytes`, it is not cached so existing entries are
    /// not unnecessarily evicted.
    pub fn insert(&self, key: RenderCacheKey, value: Arc<CachedRender>) {
        let byte_size = value.byte_size();
        if byte_size > self.max_bytes {
            return;
        }

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());

        if let Some(pos) = guard.entries.iter().position(|e| e.key == key)
            && let Some(existing) = guard.entries.remove(pos)
        {
            guard.total_bytes = guard.total_bytes.saturating_sub(existing.byte_size);
        }

        guard.entries.push_back(RenderCacheEntry {
            key,
            value,
            byte_size,
        });
        guard.total_bytes = guard.total_bytes.saturating_add(byte_size);

        while guard.entries.len() > self.max_entries || guard.total_bytes > self.max_bytes {
            if let Some(evicted) = guard.entries.pop_front() {
                guard.total_bytes = guard.total_bytes.saturating_sub(evicted.byte_size);
                self.evictions.fetch_add(1, Ordering::Relaxed);
            } else {
                break;
            }
        }
    }

    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn total_bytes(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .total_bytes
    }

    pub fn stats(&self) -> RenderCacheStats {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        RenderCacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            evictions: self.evictions.load(Ordering::Relaxed),
            entries: guard.entries.len(),
            total_bytes: guard.total_bytes,
        }
    }

    pub fn reset_stats(&self) {
        self.hits.store(0, Ordering::Relaxed);
        self.misses.store(0, Ordering::Relaxed);
        self.evictions.store(0, Ordering::Relaxed);
    }

    pub fn clear(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.entries.clear();
        guard.total_bytes = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yejian_core::resolve_paper_ink;

    fn sample_cached(size: usize, width: u32) -> Arc<CachedRender> {
        Arc::new(CachedRender {
            bytes: vec![0xAB; size],
            width,
            height: 100,
            mime_type: "image/webp",
            image_boxes: Vec::new(),
        })
    }

    #[test]
    fn evicts_lru_when_byte_budget_exceeded() {
        let cache = RenderCache::new(10, 250);
        let k1 = RenderCacheKey::for_thumbnail("doc", 1, 200, ImageOutputFormat::Webp);
        let k2 = RenderCacheKey::for_thumbnail("doc", 2, 200, ImageOutputFormat::Webp);
        let k3 = RenderCacheKey::for_thumbnail("doc", 3, 200, ImageOutputFormat::Webp);

        cache.insert(k1.clone(), sample_cached(100, 1));
        cache.insert(k2.clone(), sample_cached(100, 2));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), 200);

        // Touch k1 so k2 becomes the least-recently-used entry.
        assert!(cache.get(&k1).is_some());

        // Inserting k3 (100 bytes) pushes total to 300 > 250, evicting k2 (LRU).
        cache.insert(k3.clone(), sample_cached(100, 3));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), 200);
        assert!(cache.get(&k2).is_none());
        assert!(cache.get(&k1).is_some());
        assert!(cache.get(&k3).is_some());

        let stats = cache.stats();
        assert_eq!(stats.evictions, 1);
        assert_eq!(stats.hits, 3);
        assert_eq!(stats.misses, 1);
    }

    #[test]
    fn evicts_lru_when_entry_count_exceeded() {
        let cache = RenderCache::new(2, 10_000);
        let k1 = RenderCacheKey::for_thumbnail("doc", 1, 200, ImageOutputFormat::Webp);
        let k2 = RenderCacheKey::for_thumbnail("doc", 2, 200, ImageOutputFormat::Webp);
        let k3 = RenderCacheKey::for_thumbnail("doc", 3, 200, ImageOutputFormat::Webp);

        cache.insert(k1.clone(), sample_cached(10, 1));
        cache.insert(k2.clone(), sample_cached(10, 2));
        cache.insert(k3.clone(), sample_cached(10, 3));

        assert_eq!(cache.len(), 2);
        assert!(cache.get(&k1).is_none());
        assert!(cache.get(&k2).is_some());
        assert!(cache.get(&k3).is_some());
    }

    #[test]
    fn skips_single_entry_larger_than_byte_budget() {
        let cache = RenderCache::new(4, 100);
        let k1 = RenderCacheKey::for_thumbnail("doc", 1, 200, ImageOutputFormat::Webp);
        let k_big = RenderCacheKey::for_thumbnail("doc", 2, 200, ImageOutputFormat::Webp);

        cache.insert(k1.clone(), sample_cached(50, 1));
        cache.insert(k_big.clone(), sample_cached(150, 2));

        assert_eq!(cache.len(), 1);
        assert_eq!(cache.total_bytes(), 50);
        assert!(cache.get(&k1).is_some());
        assert!(cache.get(&k_big).is_none());
    }

    #[test]
    fn cache_keys_differ_on_any_render_parameter() {
        let ink_orig = resolve_paper_ink(Some("original"), None, None).unwrap();
        let ink_night = resolve_paper_ink(Some("night"), None, None).unwrap();
        let ink_custom_a =
            resolve_paper_ink(Some("custom"), Some("#F5EFE2"), Some("#222222")).unwrap();
        let ink_custom_b =
            resolve_paper_ink(Some("custom"), Some("#FFF8E7"), Some("#222222")).unwrap();

        let base_opts = ThemeRenderOptions::new(ink_orig.clone());
        let base = RenderCacheKey::for_page(
            "doc-a",
            1,
            RenderSizingKey::TargetWidth(1200),
            PageRotation::Deg0,
            &base_opts,
            ImageOutputFormat::Webp,
        );

        let diff_doc = RenderCacheKey::for_page(
            "doc-b",
            1,
            RenderSizingKey::TargetWidth(1200),
            PageRotation::Deg0,
            &base_opts,
            ImageOutputFormat::Webp,
        );
        let diff_page = RenderCacheKey::for_page(
            "doc-a",
            2,
            RenderSizingKey::TargetWidth(1200),
            PageRotation::Deg0,
            &base_opts,
            ImageOutputFormat::Webp,
        );
        let diff_width = RenderCacheKey::for_page(
            "doc-a",
            1,
            RenderSizingKey::TargetWidth(1600),
            PageRotation::Deg0,
            &base_opts,
            ImageOutputFormat::Webp,
        );
        let diff_scale = RenderCacheKey::for_page(
            "doc-a",
            1,
            RenderSizingKey::from_scale(2.7),
            PageRotation::Deg0,
            &base_opts,
            ImageOutputFormat::Webp,
        );
        let diff_rotation = RenderCacheKey::for_page(
            "doc-a",
            1,
            RenderSizingKey::TargetWidth(1200),
            PageRotation::Deg90,
            &base_opts,
            ImageOutputFormat::Webp,
        );
        let diff_format = RenderCacheKey::for_page(
            "doc-a",
            1,
            RenderSizingKey::TargetWidth(1200),
            PageRotation::Deg0,
            &base_opts,
            ImageOutputFormat::Png,
        );
        let diff_theme = RenderCacheKey::for_page(
            "doc-a",
            1,
            RenderSizingKey::TargetWidth(1200),
            PageRotation::Deg0,
            &ThemeRenderOptions::new(ink_night),
            ImageOutputFormat::Webp,
        );
        let custom_a = RenderCacheKey::for_page(
            "doc-a",
            1,
            RenderSizingKey::TargetWidth(1200),
            PageRotation::Deg0,
            &ThemeRenderOptions::new(ink_custom_a),
            ImageOutputFormat::Webp,
        );
        let custom_b = RenderCacheKey::for_page(
            "doc-a",
            1,
            RenderSizingKey::TargetWidth(1200),
            PageRotation::Deg0,
            &ThemeRenderOptions::new(ink_custom_b),
            ImageOutputFormat::Webp,
        );

        let mut opts_preserve = base_opts.clone();
        opts_preserve.preserve_images = false;
        let diff_preserve = RenderCacheKey::for_page(
            "doc-a",
            1,
            RenderSizingKey::TargetWidth(1200),
            PageRotation::Deg0,
            &opts_preserve,
            ImageOutputFormat::Webp,
        );

        let mut opts_contrast = base_opts.clone();
        opts_contrast.contrast = 1.2;
        let diff_contrast = RenderCacheKey::for_page(
            "doc-a",
            1,
            RenderSizingKey::TargetWidth(1200),
            PageRotation::Deg0,
            &opts_contrast,
            ImageOutputFormat::Webp,
        );

        let mut opts_gamma = base_opts.clone();
        opts_gamma.gamma = 1.1;
        let diff_gamma = RenderCacheKey::for_page(
            "doc-a",
            1,
            RenderSizingKey::TargetWidth(1200),
            PageRotation::Deg0,
            &opts_gamma,
            ImageOutputFormat::Webp,
        );

        let mut opts_sharpen = base_opts.clone();
        opts_sharpen.sharpen = 0.5;
        let diff_sharpen = RenderCacheKey::for_page(
            "doc-a",
            1,
            RenderSizingKey::TargetWidth(1200),
            PageRotation::Deg0,
            &opts_sharpen,
            ImageOutputFormat::Webp,
        );

        let thumb =
            RenderCacheKey::for_thumbnail("doc-a", 1, 1200, ImageOutputFormat::Webp);

        for other in [
            diff_doc,
            diff_page,
            diff_width,
            diff_scale,
            diff_rotation,
            diff_format,
            diff_theme,
            custom_a.clone(),
            custom_b.clone(),
            diff_preserve,
            diff_contrast,
            diff_gamma,
            diff_sharpen,
            thumb,
        ] {
            assert_ne!(base, other);
        }
        assert_ne!(custom_a, custom_b);
    }
}
