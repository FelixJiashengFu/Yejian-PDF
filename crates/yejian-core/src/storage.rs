//! Local persistent storage with 100% v1.1.0 compatibility and atomic writes:
//! 1. `reading-memory.json` (`version: 1`, keyed by `fileName::fileSizeBytes`)
//! 2. `annotations.json` (Bookmarks, multi-color Highlights with rects, Page/Margin Notes + Markdown export)
//! 3. `reading-stats.json` (Reading sessions, per-book stats, pace, recent books list)

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::backend::{NormRect, PageRotation};
use crate::error::Result;
use crate::presets::UiTone;
use crate::security::atomic_write_file;

/// Serialize updates across the desktop reader and MCP processes. The lock
/// stays on a sidecar file because saving atomically replaces the JSON file.
fn lock_store(file_path: &Path) -> Result<File> {
    let lock_path = file_path.with_extension("lock");
    if let Some(parent) = lock_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    lock.lock()?;
    Ok(lock)
}

/// Crate-internal helper encapsulating sidecar `.lock` locking, JSON loading,
/// and atomic pretty-printed writes for local JSON stores.
#[derive(Debug, Clone)]
pub(crate) struct JsonFileStore<T> {
    file_path: PathBuf,
    _marker: PhantomData<fn() -> T>,
}

impl<T> JsonFileStore<T> {
    pub(crate) fn new(data_dir: impl AsRef<Path>, file_name: &str) -> Self {
        Self {
            file_path: data_dir.as_ref().join(file_name),
            _marker: PhantomData,
        }
    }

    pub(crate) fn default_store(file_name: &str) -> Self {
        Self::new(default_data_dir(), file_name)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.file_path
    }
}

impl<T: DeserializeOwned + Default> JsonFileStore<T> {
    pub(crate) fn load(&self) -> T {
        let Ok(raw) = fs::read_to_string(&self.file_path) else {
            return T::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }
}

impl<T: Serialize> JsonFileStore<T> {
    fn write_unlocked(&self, state: &T) -> Result<()> {
        let mut json = serde_json::to_string_pretty(state)?;
        json.push('\n');
        atomic_write_file(&self.file_path, json.as_bytes())
    }

    pub(crate) fn save(&self, state: &T) -> Result<()> {
        let _lock = lock_store(&self.file_path)?;
        self.write_unlocked(state)
    }
}

impl<T: DeserializeOwned + Default + Serialize> JsonFileStore<T> {
    pub(crate) fn update<R>(&self, mutate: impl FnOnce(&mut T) -> R) -> Result<R> {
        self.update_if(|state| (true, mutate(state)))
    }

    pub(crate) fn update_if<R>(&self, mutate: impl FnOnce(&mut T) -> (bool, R)) -> Result<R> {
        let _lock = lock_store(&self.file_path)?;
        let mut state = self.load();
        let (should_write, result) = mutate(&mut state);
        if should_write {
            self.write_unlocked(&state)?;
        }
        Ok(result)
    }
}

/// Build canonical v1.1.0-compatible document identity key (`"${fileName}::${fileSizeBytes}"`).
pub fn make_doc_key(file_name: &str, file_size_bytes: u64) -> String {
    format!("{file_name}::{file_size_bytes}")
}

/// Current UTC timestamp formatted as RFC 3339 / ISO-8601.
pub fn now_iso8601() -> String {
    Timestamp::now().to_string()
}

/// Generate a fresh unique annotation ID (UUID v4).
pub fn new_annotation_id() -> String {
    Uuid::new_v4().to_string()
}

/// Platform default Yejian data directory matching v1.1.0 paths:
/// - macOS: `~/Library/Application Support/Yejian-PDF-MCP`
/// - Windows: `%LOCALAPPDATA%\Yejian-PDF-MCP`
/// - Linux: `$XDG_DATA_HOME/yejian-pdf-mcp` (fallback `~/.local/share/yejian-pdf-mcp`)
pub fn default_data_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var("YEJIAN_DATA_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(base) = directories::BaseDirs::new() {
        #[cfg(target_os = "macos")]
        {
            return base.data_dir().join("Yejian-PDF-MCP");
        }
        #[cfg(target_os = "windows")]
        {
            return base.data_local_dir().join("Yejian-PDF-MCP");
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            return base.data_local_dir().join("yejian-pdf-mcp");
        }
    }
    PathBuf::from(".yejian-pdf-data")
}

// ============================================================================
// 1. Reading Memory Store (`reading-memory.json`, v1.1.0 100% compatible)
// ============================================================================

/// Per-document reading memory (strictly compatible with v1.1.0 `reading-memory.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentMemory {
    pub doc_key: String,
    pub file_name: String,
    pub file_size_bytes: u64,
    pub last_page: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_pages: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper_ink: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_paper_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_ink_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub updated_at: String,

    // Clean v2.0 optional extensions (ignored by v1.1.0, deserialized with #[serde(default)])
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<PageRotation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preserve_images: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smart_diagram_adaptive: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamma: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharpen: Option<f32>,
}

/// Partial update patch for [`ReadingMemoryStore::save_document`].
#[derive(Debug, Clone, Default)]
pub struct DocumentMemoryPatch {
    pub file_name: Option<String>,
    pub file_size_bytes: Option<u64>,
    pub last_page: Option<u32>,
    pub total_pages: Option<u32>,
    pub scroll_ratio: Option<f64>,
    pub zoom: Option<u32>,
    pub background: Option<String>,
    pub paper_ink: Option<String>,
    pub custom_paper_color: Option<String>,
    pub custom_ink_color: Option<String>,
    pub note: Option<String>,
    pub file_path: Option<String>,
    pub rotation: Option<PageRotation>,
    pub preserve_images: Option<bool>,
    pub smart_diagram_adaptive: Option<bool>,
    pub contrast: Option<f32>,
    pub gamma: Option<f32>,
    pub sharpen: Option<f32>,
}

/// Global user appearance & viewer preferences (100% v1.1.0 compatible).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalPreferences {
    #[serde(default = "default_background_id")]
    pub background: String,
    #[serde(default = "default_paper_ink_id")]
    pub paper_ink: String,
    #[serde(default = "default_zoom")]
    pub zoom: u32,
    #[serde(default)]
    pub dim_percent: f32,
    #[serde(default)]
    pub blur_px: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_paper_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_ink_color: Option<String>,
    #[serde(default = "epoch_iso8601")]
    pub updated_at: String,

    // Clean v2.0 optional extensions
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preserve_images: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smart_diagram_adaptive: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamma: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharpen: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_background_image_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_tone: Option<UiTone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dual_page_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_ruler: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_height: Option<f32>,
    /// Desktop interface language (`zh` / `en`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Whether the brand capsule shows its script English subtitle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_subtitle: Option<bool>,
    /// The brand capsule is folded down to just the seal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand_collapsed: Option<bool>,
    /// Whether bare single-key reader shortcuts are enabled (WCAG 2.2 SC 2.1.4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub single_key_shortcuts: Option<bool>,
    /// Position and size of the focus timer window: [x, y, width, height] in points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timer_rect: Option<[f32; 4]>,
    /// Interface chrome zoom factor (`1.0..=2.0`), independent of PDF page zoom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_scale: Option<f32>,
}

fn default_background_id() -> String {
    "rice_paper".to_string()
}

fn default_paper_ink_id() -> String {
    "original".to_string()
}

const fn default_zoom() -> u32 {
    100
}

fn epoch_iso8601() -> String {
    "1970-01-01T00:00:00.000Z".to_string()
}

impl Default for GlobalPreferences {
    fn default() -> Self {
        Self {
            background: default_background_id(),
            paper_ink: default_paper_ink_id(),
            zoom: default_zoom(),
            dim_percent: 0.0,
            blur_px: 0.0,
            custom_paper_color: None,
            custom_ink_color: None,
            updated_at: epoch_iso8601(),
            preserve_images: None,
            smart_diagram_adaptive: None,
            contrast: None,
            gamma: None,
            sharpen: None,
            custom_background_image_path: None,
            ui_tone: None,
            dual_page_mode: None,
            focus_ruler: None,
            window_width: None,
            window_height: None,
            language: None,
            script_subtitle: None,
            brand_collapsed: None,
            single_key_shortcuts: None,
            timer_rect: None,
            ui_scale: None,
        }
    }
}

/// Partial update patch for [`ReadingMemoryStore::save_preferences`].
#[derive(Debug, Clone, Default)]
pub struct GlobalPreferencesPatch {
    pub background: Option<String>,
    pub paper_ink: Option<String>,
    pub zoom: Option<u32>,
    pub dim_percent: Option<f32>,
    pub blur_px: Option<f32>,
    pub custom_paper_color: Option<String>,
    pub custom_ink_color: Option<String>,
    pub preserve_images: Option<bool>,
    pub smart_diagram_adaptive: Option<bool>,
    pub contrast: Option<f32>,
    pub gamma: Option<f32>,
    pub sharpen: Option<f32>,
    pub custom_background_image_path: Option<Option<String>>,
    pub ui_tone: Option<UiTone>,
    pub dual_page_mode: Option<bool>,
    pub focus_ruler: Option<bool>,
    pub window_width: Option<f32>,
    pub window_height: Option<f32>,
    pub language: Option<String>,
    pub script_subtitle: Option<bool>,
    pub brand_collapsed: Option<bool>,
    pub single_key_shortcuts: Option<bool>,
    pub timer_rect: Option<[f32; 4]>,
    pub ui_scale: Option<f32>,
}

/// Top-level JSON structure of `reading-memory.json` (`version: 1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingMemoryState {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub preferences: GlobalPreferences,
    #[serde(default)]
    pub documents: BTreeMap<String, DocumentMemory>,
}

const fn default_version() -> u32 {
    1
}

impl Default for ReadingMemoryState {
    fn default() -> Self {
        Self {
            version: 1,
            preferences: GlobalPreferences::default(),
            documents: BTreeMap::new(),
        }
    }
}

/// Atomic file-backed reading memory store (`<data_dir>/reading-memory.json`).
#[derive(Debug, Clone)]
pub struct ReadingMemoryStore {
    store: JsonFileStore<ReadingMemoryState>,
}

impl ReadingMemoryStore {
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        Self {
            store: JsonFileStore::new(data_dir, "reading-memory.json"),
        }
    }

    pub fn default_store() -> Self {
        Self {
            store: JsonFileStore::default_store("reading-memory.json"),
        }
    }

    pub fn storage_path(&self) -> &Path {
        self.store.path()
    }

    pub fn load_state(&self) -> ReadingMemoryState {
        let mut parsed = self.store.load();
        parsed.version = 1;
        parsed
    }

    pub fn get_document(&self, doc_key: &str) -> Option<DocumentMemory> {
        self.load_state().documents.remove(doc_key)
    }

    pub fn save_document(
        &self,
        doc_key: &str,
        patch: DocumentMemoryPatch,
    ) -> Result<DocumentMemory> {
        self.store.update(|state| {
            state.version = 1;
            let existing = state.documents.get(doc_key).cloned();

            let (parsed_name, parsed_size) = match doc_key.rsplit_once("::") {
                Some((n, sz)) => (n.to_string(), sz.parse::<u64>().unwrap_or(0)),
                None => (doc_key.to_string(), 0),
            };

            let file_name = patch
                .file_name
                .or_else(|| existing.as_ref().map(|e| e.file_name.clone()))
                .unwrap_or(parsed_name);
            let file_size_bytes = patch
                .file_size_bytes
                .or_else(|| existing.as_ref().map(|e| e.file_size_bytes))
                .unwrap_or(parsed_size);

            let updated = DocumentMemory {
                doc_key: doc_key.to_string(),
                file_name,
                file_size_bytes,
                last_page: patch
                    .last_page
                    .or_else(|| existing.as_ref().map(|e| e.last_page))
                    .unwrap_or(1)
                    .max(1),
                total_pages: patch
                    .total_pages
                    .or_else(|| existing.as_ref().and_then(|e| e.total_pages)),
                scroll_ratio: patch
                    .scroll_ratio
                    .map(|r| r.clamp(0.0, 1.0))
                    .or_else(|| existing.as_ref().and_then(|e| e.scroll_ratio)),
                zoom: patch
                    .zoom
                    .map(|z| z.clamp(25, 500))
                    .or_else(|| existing.as_ref().and_then(|e| e.zoom)),
                background: patch
                    .background
                    .or_else(|| existing.as_ref().and_then(|e| e.background.clone())),
                paper_ink: patch
                    .paper_ink
                    .or_else(|| existing.as_ref().and_then(|e| e.paper_ink.clone())),
                custom_paper_color: patch
                    .custom_paper_color
                    .or_else(|| existing.as_ref().and_then(|e| e.custom_paper_color.clone())),
                custom_ink_color: patch
                    .custom_ink_color
                    .or_else(|| existing.as_ref().and_then(|e| e.custom_ink_color.clone())),
                note: patch
                    .note
                    .or_else(|| existing.as_ref().and_then(|e| e.note.clone())),
                updated_at: now_iso8601(),
                file_path: patch
                    .file_path
                    .or_else(|| existing.as_ref().and_then(|e| e.file_path.clone())),
                rotation: patch
                    .rotation
                    .or_else(|| existing.as_ref().and_then(|e| e.rotation)),
                preserve_images: patch
                    .preserve_images
                    .or_else(|| existing.as_ref().and_then(|e| e.preserve_images)),
                smart_diagram_adaptive: patch
                    .smart_diagram_adaptive
                    .or_else(|| existing.as_ref().and_then(|e| e.smart_diagram_adaptive)),
                contrast: patch
                    .contrast
                    .map(|v| v.clamp(0.7, 1.5))
                    .or_else(|| existing.as_ref().and_then(|e| e.contrast)),
                gamma: patch
                    .gamma
                    .map(|v| v.clamp(0.7, 1.4))
                    .or_else(|| existing.as_ref().and_then(|e| e.gamma)),
                sharpen: patch
                    .sharpen
                    .map(|v| v.clamp(0.0, 1.0))
                    .or_else(|| existing.as_ref().and_then(|e| e.sharpen)),
            };

            state.documents.insert(doc_key.to_string(), updated.clone());
            updated
        })
    }

    /// List all stored documents sorted by `updated_at` descending (most recent first).
    pub fn list_documents(&self) -> Vec<DocumentMemory> {
        let mut docs: Vec<DocumentMemory> = self.load_state().documents.into_values().collect();
        docs.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        docs
    }

    pub fn delete_document(&self, doc_key: &str) -> Result<bool> {
        self.store.update_if(|state| {
            state.version = 1;
            let removed = state.documents.remove(doc_key).is_some();
            (removed, removed)
        })
    }

    pub fn get_preferences(&self) -> GlobalPreferences {
        self.load_state().preferences
    }

    pub fn save_preferences(&self, patch: GlobalPreferencesPatch) -> Result<GlobalPreferences> {
        self.store.update(|state| {
            state.version = 1;
            let p = &mut state.preferences;

            if let Some(v) = patch.background {
                p.background = v;
            }
            if let Some(v) = patch.paper_ink {
                p.paper_ink = v;
            }
            if let Some(v) = patch.zoom {
                p.zoom = v.clamp(25, 500);
            }
            if let Some(v) = patch.dim_percent {
                p.dim_percent = v.clamp(0.0, 60.0);
            }
            if let Some(v) = patch.blur_px {
                p.blur_px = v.clamp(0.0, 16.0);
            }
            if let Some(v) = patch.custom_paper_color {
                p.custom_paper_color = Some(v);
            }
            if let Some(v) = patch.custom_ink_color {
                p.custom_ink_color = Some(v);
            }
            if let Some(v) = patch.preserve_images {
                p.preserve_images = Some(v);
            }
            if let Some(v) = patch.smart_diagram_adaptive {
                p.smart_diagram_adaptive = Some(v);
            }
            if let Some(v) = patch.contrast {
                p.contrast = Some(v.clamp(0.7, 1.5));
            }
            if let Some(v) = patch.gamma {
                p.gamma = Some(v.clamp(0.7, 1.4));
            }
            if let Some(v) = patch.sharpen {
                p.sharpen = Some(v.clamp(0.0, 1.0));
            }
            if let Some(v) = patch.custom_background_image_path {
                p.custom_background_image_path = v;
            }
            if let Some(v) = patch.ui_tone {
                p.ui_tone = Some(v);
            }
            if let Some(v) = patch.dual_page_mode {
                p.dual_page_mode = Some(v);
            }
            if let Some(v) = patch.focus_ruler {
                p.focus_ruler = Some(v);
            }
            if let Some(v) = patch.window_width {
                p.window_width = Some(v);
            }
            if let Some(v) = patch.window_height {
                p.window_height = Some(v);
            }
            if let Some(v) = patch.language {
                p.language = Some(v);
            }
            if let Some(v) = patch.script_subtitle {
                p.script_subtitle = Some(v);
            }
            if let Some(v) = patch.brand_collapsed {
                p.brand_collapsed = Some(v);
            }
            if let Some(v) = patch.single_key_shortcuts {
                p.single_key_shortcuts = Some(v);
            }
            if let Some(v) = patch.timer_rect {
                p.timer_rect = Some(v);
            }
            if let Some(v) = patch.ui_scale
                && v.is_finite()
            {
                p.ui_scale = Some(v.clamp(1.0, 2.0));
            }
            p.updated_at = now_iso8601();

            p.clone()
        })
    }
}

// ============================================================================
// 2. Bookmarks, Multi-Color Highlights, Page/Margin Notes (`annotations.json`)
// ============================================================================

/// Six curated highlight palette colors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HighlightColor {
    #[default]
    Yellow,
    Green,
    Blue,
    Pink,
    Purple,
    Orange,
}

impl HighlightColor {
    pub const ALL: &[Self] = &[
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Pink,
        Self::Purple,
        Self::Orange,
    ];

    pub const fn hex(self) -> &'static str {
        match self {
            Self::Yellow => "#F7D94C",
            Self::Green => "#6BD39B",
            Self::Blue => "#6BB6FF",
            Self::Pink => "#F78FB3",
            Self::Purple => "#B794F4",
            Self::Orange => "#F6AD55",
        }
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Yellow => "暖黄",
            Self::Green => "青绿",
            Self::Blue => "晴蓝",
            Self::Pink => "樱粉",
            Self::Purple => "丁香紫",
            Self::Orange => "琥珀橙",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Yellow => "Warm yellow",
            Self::Green => "Teal green",
            Self::Blue => "Sky blue",
            Self::Pink => "Blossom pink",
            Self::Purple => "Lilac",
            Self::Orange => "Amber",
        }
    }
}

/// User bookmark pinned to a 1-based page number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkEntry {
    pub id: String,
    pub doc_key: String,
    pub page: u32,
    pub title: String,
    pub created_at: String,
}

/// Per-document web navigation state (bookmarks + view rotation) persisted in IndexedDB.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentNavState {
    #[serde(default)]
    pub bookmarks: Vec<BookmarkEntry>,
    #[serde(default)]
    pub rotation: crate::backend::PageRotation,
}

impl DocumentNavState {
    pub fn is_empty(&self) -> bool {
        self.bookmarks.is_empty() && self.rotation == crate::backend::PageRotation::Deg0
    }
}

/// Serialize a [`DocumentNavState`] to compact JSON for browser IndexedDB storage.
pub fn serialize_doc_nav(nav: &DocumentNavState) -> Result<String> {
    Ok(serde_json::to_string(nav)?)
}

/// Deserialize a [`DocumentNavState`] from JSON stored in browser IndexedDB.
pub fn deserialize_doc_nav(json: &str) -> Result<DocumentNavState> {
    Ok(serde_json::from_str(json)?)
}

/// Multi-color text highlight with normalized on-page quads and optional annotation note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HighlightEntry {
    pub id: String,
    pub doc_key: String,
    pub page: u32,
    pub color: HighlightColor,
    pub quote: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub rects: Vec<NormRect>,
    pub created_at: String,
    pub updated_at: String,
}

/// Kind of handwriting stroke.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InkTool {
    /// Opaque pen line whose width follows pen pressure.
    #[default]
    Pen,
    /// Wide translucent marker drawn under the text.
    Highlighter,
}

/// One handwritten stroke (mouse, pen tablet, touch, Apple Pencil) on a page.
///
/// Points are `[x, y, pressure]`: x and y are normalized (0..1, top-left origin) in the
/// page's unrotated frame, so strokes stay on the same words at any zoom or rotation;
/// pressure is 0..1 (0.5 when the device reports none).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InkStroke {
    pub id: String,
    pub page: u32,
    #[serde(default)]
    pub tool: InkTool,
    /// `#RRGGBB`.
    pub color: String,
    /// Nominal line width as a fraction of the page width.
    pub width: f32,
    pub points: Vec<[f32; 3]>,
    #[serde(default)]
    pub created_at: String,
}

impl InkStroke {
    /// A new stroke with a fresh id; coordinates are rounded to keep saved files small.
    pub fn new(
        page: u32,
        tool: InkTool,
        color: impl Into<String>,
        width: f32,
        points: Vec<[f32; 3]>,
    ) -> Self {
        let round = |v: f32, k: f32| (v * k).round() / k;
        Self {
            id: Uuid::new_v4().to_string(),
            page: page.max(1),
            tool,
            color: color.into(),
            width,
            points: points
                .into_iter()
                .map(|[x, y, p]| [round(x, 10_000.0), round(y, 10_000.0), round(p, 100.0)])
                .collect(),
            created_at: now_iso8601(),
        }
    }
}

/// Freeform page or margin reading note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageNoteEntry {
    pub id: String,
    pub doc_key: String,
    pub page: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<NormRect>,
    pub content: String,
    pub created_at: String,
    pub updated_at: String,
}

/// All annotations associated with a single document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentAnnotations {
    pub doc_key: String,
    #[serde(default)]
    pub bookmarks: Vec<BookmarkEntry>,
    #[serde(default)]
    pub highlights: Vec<HighlightEntry>,
    #[serde(default)]
    pub notes: Vec<PageNoteEntry>,
    /// Handwriting, in drawing order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ink: Vec<InkStroke>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnnotationsFileState {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    documents: BTreeMap<String, DocumentAnnotations>,
}

impl Default for AnnotationsFileState {
    fn default() -> Self {
        Self {
            version: 1,
            documents: BTreeMap::new(),
        }
    }
}

impl AnnotationsFileState {
    fn document_mut(&mut self, doc_key: &str) -> &mut DocumentAnnotations {
        self.documents
            .entry(doc_key.to_string())
            .or_insert_with(|| DocumentAnnotations {
                doc_key: doc_key.to_string(),
                ..Default::default()
            })
    }

    fn save_bookmark(&mut self, doc_key: &str, entry: BookmarkEntry) -> bool {
        let doc_ann = self.document_mut(doc_key);
        if doc_ann.bookmarks.iter().any(|b| b.id == entry.id) {
            return false;
        }
        doc_ann.bookmarks.push(entry);
        doc_ann.bookmarks.sort_by_key(|b| b.page);
        true
    }

    fn update_bookmark_title(
        &mut self,
        doc_key: &str,
        bookmark_id: &str,
        title: String,
    ) -> Option<BookmarkEntry> {
        let doc_ann = self.documents.get_mut(doc_key)?;
        let item = doc_ann
            .bookmarks
            .iter_mut()
            .find(|b| b.id == bookmark_id)?;
        item.title = title.trim().to_string();
        Some(item.clone())
    }

    fn remove_bookmark(&mut self, doc_key: &str, bookmark_id: &str) -> bool {
        let Some(doc_ann) = self.documents.get_mut(doc_key) else {
            return false;
        };
        let before = doc_ann.bookmarks.len();
        doc_ann.bookmarks.retain(|b| b.id != bookmark_id);
        doc_ann.bookmarks.len() < before
    }

    fn save_highlight(&mut self, doc_key: &str, entry: HighlightEntry) -> bool {
        let doc_ann = self.document_mut(doc_key);
        if doc_ann.highlights.iter().any(|h| h.id == entry.id) {
            return false;
        }
        doc_ann.highlights.push(entry);
        true
    }

    fn update_highlight_note(
        &mut self,
        doc_key: &str,
        highlight_id: &str,
        note: Option<String>,
    ) -> Option<HighlightEntry> {
        let doc_ann = self.documents.get_mut(doc_key)?;
        let item = doc_ann
            .highlights
            .iter_mut()
            .find(|h| h.id == highlight_id)?;
        item.note = note;
        item.updated_at = now_iso8601();
        Some(item.clone())
    }

    fn remove_highlight(&mut self, doc_key: &str, highlight_id: &str) -> bool {
        let Some(doc_ann) = self.documents.get_mut(doc_key) else {
            return false;
        };
        let before = doc_ann.highlights.len();
        doc_ann.highlights.retain(|h| h.id != highlight_id);
        doc_ann.highlights.len() < before
    }

    fn save_note(&mut self, doc_key: &str, entry: PageNoteEntry) -> bool {
        let doc_ann = self.document_mut(doc_key);
        if doc_ann.notes.iter().any(|n| n.id == entry.id) {
            return false;
        }
        doc_ann.notes.push(entry);
        true
    }

    fn update_note(
        &mut self,
        doc_key: &str,
        note_id: &str,
        content: String,
    ) -> Option<PageNoteEntry> {
        let doc_ann = self.documents.get_mut(doc_key)?;
        let item = doc_ann.notes.iter_mut().find(|n| n.id == note_id)?;
        item.content = content;
        item.updated_at = now_iso8601();
        Some(item.clone())
    }

    fn remove_note(&mut self, doc_key: &str, note_id: &str) -> bool {
        let Some(doc_ann) = self.documents.get_mut(doc_key) else {
            return false;
        };
        let before = doc_ann.notes.len();
        doc_ann.notes.retain(|n| n.id != note_id);
        doc_ann.notes.len() < before
    }

    fn add_ink(&mut self, doc_key: &str, stroke: InkStroke) -> bool {
        let doc_ann = self.document_mut(doc_key);
        if doc_ann.ink.iter().any(|s| s.id == stroke.id) {
            return false;
        }
        doc_ann.ink.push(stroke);
        true
    }

    fn add_ink_batch(&mut self, doc_key: &str, strokes: &[InkStroke]) -> usize {
        if strokes.is_empty() {
            return 0;
        }
        let doc_ann = self.document_mut(doc_key);
        let mut added = 0usize;
        for stroke in strokes {
            if !doc_ann.ink.iter().any(|s| s.id == stroke.id) {
                doc_ann.ink.push(stroke.clone());
                added += 1;
            }
        }
        added
    }

    fn remove_ink(&mut self, doc_key: &str, ids: &[String]) -> usize {
        if ids.is_empty() {
            return 0;
        }
        let Some(doc_ann) = self.documents.get_mut(doc_key) else {
            return 0;
        };
        let before = doc_ann.ink.len();
        if ids.len() > 8 {
            let id_set: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
            doc_ann.ink.retain(|s| !id_set.contains(s.id.as_str()));
        } else {
            doc_ann.ink.retain(|s| !ids.contains(&s.id));
        }
        before - doc_ann.ink.len()
    }
}

/// A single annotation mutation that can be queued and applied in an atomic batch
/// via [`AnnotationStore::apply_batch`].
#[derive(Debug, Clone, PartialEq)]
pub enum AnnotationMutation {
    AddInk {
        doc_key: String,
        stroke: InkStroke,
    },
    AddInkBatch {
        doc_key: String,
        strokes: Vec<InkStroke>,
    },
    RemoveInk {
        doc_key: String,
        ids: Vec<String>,
    },
    SaveBookmark {
        doc_key: String,
        entry: BookmarkEntry,
    },
    UpdateBookmarkTitle {
        doc_key: String,
        bookmark_id: String,
        title: String,
    },
    RemoveBookmark {
        doc_key: String,
        bookmark_id: String,
    },
    SaveHighlight {
        doc_key: String,
        entry: HighlightEntry,
    },
    UpdateHighlightNote {
        doc_key: String,
        highlight_id: String,
        note: Option<String>,
    },
    RemoveHighlight {
        doc_key: String,
        highlight_id: String,
    },
    SaveNote {
        doc_key: String,
        entry: PageNoteEntry,
    },
    UpdateNote {
        doc_key: String,
        note_id: String,
        content: String,
    },
    RemoveNote {
        doc_key: String,
        note_id: String,
    },
}

/// Atomic file-backed store for bookmarks, highlights, and page/margin notes (`annotations.json`).
#[derive(Debug, Clone)]
pub struct AnnotationStore {
    store: JsonFileStore<AnnotationsFileState>,
}

impl AnnotationStore {
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        Self {
            store: JsonFileStore::new(data_dir, "annotations.json"),
        }
    }

    pub fn default_store() -> Self {
        Self {
            store: JsonFileStore::default_store("annotations.json"),
        }
    }

    pub fn storage_path(&self) -> &Path {
        self.store.path()
    }

    pub fn get_document_annotations(&self, doc_key: &str) -> DocumentAnnotations {
        self.store
            .load()
            .documents
            .remove(doc_key)
            .unwrap_or_else(|| DocumentAnnotations {
                doc_key: doc_key.to_string(),
                ..Default::default()
            })
    }

    pub fn add_bookmark(
        &self,
        doc_key: &str,
        page: u32,
        title: impl Into<String>,
    ) -> Result<BookmarkEntry> {
        self.store.update(|state| {
            let entry = BookmarkEntry {
                id: Uuid::new_v4().to_string(),
                doc_key: doc_key.to_string(),
                page: page.max(1),
                title: title.into(),
                created_at: now_iso8601(),
            };
            state.save_bookmark(doc_key, entry.clone());
            entry
        })
    }

    pub fn update_bookmark_title(
        &self,
        doc_key: &str,
        bookmark_id: &str,
        title: impl Into<String>,
    ) -> Result<Option<BookmarkEntry>> {
        let title = title.into();
        self.store.update_if(|state| {
            let updated = state.update_bookmark_title(doc_key, bookmark_id, title.clone());
            (updated.is_some(), updated)
        })
    }

    pub fn remove_bookmark(&self, doc_key: &str, bookmark_id: &str) -> Result<bool> {
        self.store.update_if(|state| {
            let removed = state.remove_bookmark(doc_key, bookmark_id);
            (removed, removed)
        })
    }

    pub fn add_highlight(
        &self,
        doc_key: &str,
        page: u32,
        color: HighlightColor,
        quote: impl Into<String>,
        note: Option<String>,
        rects: Vec<NormRect>,
    ) -> Result<HighlightEntry> {
        self.store.update(|state| {
            let now = now_iso8601();
            let entry = HighlightEntry {
                id: Uuid::new_v4().to_string(),
                doc_key: doc_key.to_string(),
                page: page.max(1),
                color,
                quote: quote.into(),
                note,
                rects,
                created_at: now.clone(),
                updated_at: now,
            };
            state.save_highlight(doc_key, entry.clone());
            entry
        })
    }

    /// Save a finished handwriting stroke.
    pub fn add_ink(&self, doc_key: &str, stroke: InkStroke) -> Result<InkStroke> {
        self.store.update(|state| {
            state.add_ink(doc_key, stroke.clone());
            stroke
        })
    }

    /// Save multiple handwriting strokes in a single atomic write, deduplicating by ID.
    pub fn add_ink_batch(&self, doc_key: &str, strokes: &[InkStroke]) -> Result<usize> {
        if strokes.is_empty() {
            return Ok(0);
        }
        self.store.update_if(|state| {
            let added = state.add_ink_batch(doc_key, strokes);
            (added > 0, added)
        })
    }

    /// Persist or restore an existing bookmark entry (preserving its ID and timestamp).
    pub fn restore_bookmark(&self, doc_key: &str, entry: BookmarkEntry) -> Result<()> {
        self.store.update(|state| {
            state.save_bookmark(doc_key, entry);
        })
    }

    /// Persist or restore an existing highlight entry (preserving its ID, quote, color, and note).
    pub fn restore_highlight(&self, doc_key: &str, entry: HighlightEntry) -> Result<()> {
        self.store.update(|state| {
            state.save_highlight(doc_key, entry);
        })
    }

    /// Persist or restore an existing page note entry (preserving its ID, content, and anchor).
    pub fn restore_note(&self, doc_key: &str, entry: PageNoteEntry) -> Result<()> {
        self.store.update(|state| {
            state.save_note(doc_key, entry);
        })
    }

    /// Delete handwriting strokes by id; returns how many were removed.
    pub fn remove_ink(&self, doc_key: &str, ids: &[String]) -> Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        self.store.update_if(|state| {
            let removed = state.remove_ink(doc_key, ids);
            (removed > 0, removed)
        })
    }

    pub fn update_highlight_note(
        &self,
        doc_key: &str,
        highlight_id: &str,
        note: Option<String>,
    ) -> Result<Option<HighlightEntry>> {
        self.store.update_if(|state| {
            let updated = state.update_highlight_note(doc_key, highlight_id, note);
            (updated.is_some(), updated)
        })
    }

    pub fn remove_highlight(&self, doc_key: &str, highlight_id: &str) -> Result<bool> {
        self.store.update_if(|state| {
            let removed = state.remove_highlight(doc_key, highlight_id);
            (removed, removed)
        })
    }

    pub fn add_note(
        &self,
        doc_key: &str,
        page: u32,
        content: impl Into<String>,
        anchor: Option<NormRect>,
    ) -> Result<PageNoteEntry> {
        self.store.update(|state| {
            let now = now_iso8601();
            let entry = PageNoteEntry {
                id: Uuid::new_v4().to_string(),
                doc_key: doc_key.to_string(),
                page: page.max(1),
                anchor,
                content: content.into(),
                created_at: now.clone(),
                updated_at: now,
            };
            state.save_note(doc_key, entry.clone());
            entry
        })
    }

    pub fn update_note(
        &self,
        doc_key: &str,
        note_id: &str,
        content: impl Into<String>,
    ) -> Result<Option<PageNoteEntry>> {
        self.store.update_if(|state| {
            let updated = state.update_note(doc_key, note_id, content.into());
            (updated.is_some(), updated)
        })
    }

    pub fn remove_note(&self, doc_key: &str, note_id: &str) -> Result<bool> {
        self.store.update_if(|state| {
            let removed = state.remove_note(doc_key, note_id);
            (removed, removed)
        })
    }

    /// Apply a sequence of annotation mutations in strict FIFO order inside a single
    /// sidecar `.lock` acquisition, single JSON parse/pretty-print, and single atomic write.
    ///
    /// Returns `Ok(true)` if at least one mutation modified the persisted state and wrote
    /// `annotations.json`, or `Ok(false)` if `ops` was empty or made no state changes.
    pub fn apply_batch(&self, ops: &[AnnotationMutation]) -> Result<bool> {
        if ops.is_empty() {
            return Ok(false);
        }
        self.store.update_if(|state| {
            let mut changed = false;
            for op in ops {
                match op {
                    AnnotationMutation::AddInk { doc_key, stroke } => {
                        changed |= state.add_ink(doc_key, stroke.clone());
                    }
                    AnnotationMutation::AddInkBatch { doc_key, strokes } => {
                        changed |= state.add_ink_batch(doc_key, strokes) > 0;
                    }
                    AnnotationMutation::RemoveInk { doc_key, ids } => {
                        changed |= state.remove_ink(doc_key, ids) > 0;
                    }
                    AnnotationMutation::SaveBookmark { doc_key, entry } => {
                        changed |= state.save_bookmark(doc_key, entry.clone());
                    }
                    AnnotationMutation::UpdateBookmarkTitle {
                        doc_key,
                        bookmark_id,
                        title,
                    } => {
                        changed |= state
                            .update_bookmark_title(doc_key, bookmark_id, title.clone())
                            .is_some();
                    }
                    AnnotationMutation::RemoveBookmark {
                        doc_key,
                        bookmark_id,
                    } => {
                        changed |= state.remove_bookmark(doc_key, bookmark_id);
                    }
                    AnnotationMutation::SaveHighlight { doc_key, entry } => {
                        changed |= state.save_highlight(doc_key, entry.clone());
                    }
                    AnnotationMutation::UpdateHighlightNote {
                        doc_key,
                        highlight_id,
                        note,
                    } => {
                        changed |= state
                            .update_highlight_note(doc_key, highlight_id, note.clone())
                            .is_some();
                    }
                    AnnotationMutation::RemoveHighlight {
                        doc_key,
                        highlight_id,
                    } => {
                        changed |= state.remove_highlight(doc_key, highlight_id);
                    }
                    AnnotationMutation::SaveNote { doc_key, entry } => {
                        changed |= state.save_note(doc_key, entry.clone());
                    }
                    AnnotationMutation::UpdateNote {
                        doc_key,
                        note_id,
                        content,
                    } => {
                        changed |= state
                            .update_note(doc_key, note_id, content.clone())
                            .is_some();
                    }
                    AnnotationMutation::RemoveNote { doc_key, note_id } => {
                        changed |= state.remove_note(doc_key, note_id);
                    }
                }
            }
            (changed, changed)
        })
    }

    /// Export all bookmarks, highlights, and page/margin notes for `doc_key` as clean Markdown.
    pub fn export_notes_markdown(&self, doc_key: &str, doc_title: &str) -> String {
        let ann = self.get_document_annotations(doc_key);
        export_annotations_to_markdown(&ann, doc_title)
    }
}

/// Format a [`DocumentAnnotations`] collection into structured Markdown grouped by page.
pub fn export_annotations_to_markdown(ann: &DocumentAnnotations, doc_title: &str) -> String {
    let mut md = String::new();
    md.push_str(&format!("# {doc_title} — 阅读笔记与摘录\n\n"));
    md.push_str(&format!(
        "- 文档标识：`{}`\n- 书签数：{} ｜ 高亮数：{} ｜ 批注数：{}\n\n",
        ann.doc_key,
        ann.bookmarks.len(),
        ann.highlights.len(),
        ann.notes.len()
    ));

    if !ann.bookmarks.is_empty() {
        md.push_str("## 书签目录\n\n");
        let mut bms = ann.bookmarks.clone();
        bms.sort_by_key(|b| b.page);
        for bm in bms {
            md.push_str(&format!("- **第 {} 页**：{}\n", bm.page, bm.title.trim()));
        }
        md.push('\n');
    }

    let mut pages = BTreeSet::new();
    for h in &ann.highlights {
        pages.insert(h.page);
    }
    for n in &ann.notes {
        pages.insert(n.page);
    }

    if !pages.is_empty() {
        md.push_str("## 分页摘录与批注\n\n");
        for page in pages {
            md.push_str(&format!("### 第 {page} 页\n\n"));
            for h in ann.highlights.iter().filter(|h| h.page == page) {
                let quote_lines = h
                    .quote
                    .lines()
                    .map(|l| format!("> {l}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                md.push_str(&format!(
                    "- **高亮 [{} `{}`]**\n{}\n",
                    h.color.label_zh(),
                    h.color.hex(),
                    quote_lines
                ));
                if let Some(note) = h.note.as_deref().filter(|s| !s.trim().is_empty()) {
                    md.push_str(&format!("  - 批注：{}\n", note.trim()));
                }
                md.push('\n');
            }
            for n in ann.notes.iter().filter(|n| n.page == page) {
                md.push_str(&format!("- **笔记**：{}\n\n", n.content.trim()));
            }
        }
    }

    md
}

// ============================================================================
// 3. Reading Session History & Statistics (`reading-stats.json`)
// ============================================================================

/// Single recorded reading session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingSession {
    pub id: String,
    pub doc_key: String,
    pub file_name: String,
    pub started_at: String,
    pub ended_at: String,
    pub duration_secs: u64,
    pub pages_read: u32,
    pub start_page: u32,
    pub end_page: u32,
}

/// Aggregated reading statistics for one book/document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookReadingStats {
    pub doc_key: String,
    pub file_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(default)]
    pub total_pages: u32,
    #[serde(default)]
    pub pages_visited: Vec<u32>,
    #[serde(default)]
    pub total_duration_secs: u64,
    #[serde(default)]
    pub session_count: u32,
    pub last_read_at: String,
}

impl BookReadingStats {
    /// Completion ratio in `0.0..=1.0`.
    pub fn progress_ratio(&self) -> f32 {
        if self.total_pages == 0 {
            0.0
        } else {
            (self.pages_visited.len() as f32 / self.total_pages as f32).clamp(0.0, 1.0)
        }
    }

    /// Average seconds spent per visited page.
    pub fn avg_secs_per_page(&self) -> f64 {
        if self.pages_visited.is_empty() {
            0.0
        } else {
            self.total_duration_secs as f64 / self.pages_visited.len() as f64
        }
    }
}

/// Global reading analytics snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingStatsSummary {
    pub total_books: usize,
    pub total_reading_secs: u64,
    pub total_pages_read: usize,
    pub avg_pages_per_hour: f64,
    pub recent_books: Vec<BookReadingStats>,
    pub recent_sessions: Vec<ReadingSession>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadingStatsFileState {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    books: BTreeMap<String, BookReadingStats>,
    #[serde(default)]
    sessions: Vec<ReadingSession>,
}

impl Default for ReadingStatsFileState {
    fn default() -> Self {
        Self {
            version: 1,
            books: BTreeMap::new(),
            sessions: Vec::new(),
        }
    }
}

/// Input payload for recording a reading session.
#[derive(Debug, Clone)]
pub struct NewReadingSession {
    pub doc_key: String,
    pub file_name: String,
    pub file_path: Option<String>,
    pub total_pages: u32,
    pub started_at: String,
    pub ended_at: String,
    pub duration_secs: u64,
    pub start_page: u32,
    pub end_page: u32,
    pub visited_pages: Vec<u32>,
}

/// Atomic file-backed reading session & statistics store (`reading-stats.json`).
#[derive(Debug, Clone)]
pub struct ReadingStatsStore {
    store: JsonFileStore<ReadingStatsFileState>,
}

/// Maximum number of unique visited page numbers persisted per book in `reading-stats.json`.
pub const MAX_TRACKED_VISITED_PAGES: usize = 10_000;

impl ReadingStatsStore {
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        Self {
            store: JsonFileStore::new(data_dir, "reading-stats.json"),
        }
    }

    pub fn default_store() -> Self {
        Self {
            store: JsonFileStore::default_store("reading-stats.json"),
        }
    }

    pub fn storage_path(&self) -> &Path {
        self.store.path()
    }

    /// Record a completed reading session and update book aggregates.
    pub fn record_session(&self, input: NewReadingSession) -> Result<ReadingSession> {
        self.store.update(|state| {
            let mut visited: BTreeSet<u32> = BTreeSet::new();
            if input.start_page >= 1 {
                visited.insert(input.start_page);
            }
            if input.end_page >= 1 {
                visited.insert(input.end_page);
            }
            for p in input.visited_pages {
                if p >= 1 {
                    if visited.len() >= MAX_TRACKED_VISITED_PAGES {
                        break;
                    }
                    visited.insert(p);
                }
            }
            let pages_read = visited.len() as u32;

            let session = ReadingSession {
                id: Uuid::new_v4().to_string(),
                doc_key: input.doc_key.clone(),
                file_name: input.file_name.clone(),
                started_at: input.started_at,
                ended_at: input.ended_at.clone(),
                duration_secs: input.duration_secs,
                pages_read,
                start_page: input.start_page.max(1),
                end_page: input.end_page.max(1),
            };

            let book =
                state
                    .books
                    .entry(input.doc_key.clone())
                    .or_insert_with(|| BookReadingStats {
                        doc_key: input.doc_key.clone(),
                        file_name: input.file_name.clone(),
                        file_path: input.file_path.clone(),
                        total_pages: input.total_pages,
                        pages_visited: Vec::new(),
                        total_duration_secs: 0,
                        session_count: 0,
                        last_read_at: input.ended_at.clone(),
                    });

            if input.file_path.is_some() {
                book.file_path = input.file_path;
            }
            if input.total_pages > 0 {
                book.total_pages = input.total_pages;
            }
            let mut merged_pages: BTreeSet<u32> = book
                .pages_visited
                .iter()
                .copied()
                .take(MAX_TRACKED_VISITED_PAGES)
                .collect();
            for p in visited {
                if merged_pages.len() >= MAX_TRACKED_VISITED_PAGES {
                    break;
                }
                merged_pages.insert(p);
            }
            book.pages_visited = merged_pages.into_iter().collect();
            book.total_duration_secs = book.total_duration_secs.saturating_add(input.duration_secs);
            book.session_count = book.session_count.saturating_add(1);
            book.last_read_at = input.ended_at;

            state.sessions.push(session.clone());
            // Keep the most recent 500 sessions bounded
            if state.sessions.len() > 500 {
                let drain_count = state.sessions.len() - 500;
                state.sessions.drain(0..drain_count);
            }

            session
        })
    }

    pub fn get_book_stats(&self, doc_key: &str) -> Option<BookReadingStats> {
        self.store.load().books.remove(doc_key)
    }

    /// Return recent books sorted by `last_read_at` descending.
    pub fn recent_books(&self, limit: usize) -> Vec<BookReadingStats> {
        let mut books: Vec<_> = self.store.load().books.into_values().collect();
        books.sort_by(|a, b| b.last_read_at.cmp(&a.last_read_at));
        books.truncate(limit);
        books
    }

    /// Compute overall reading analytics summary.
    pub fn summary(&self, recent_limit: usize) -> ReadingStatsSummary {
        let state = self.store.load();
        let total_books = state.books.len();
        let total_reading_secs: u64 = state.books.values().map(|b| b.total_duration_secs).sum();
        let total_pages_read: usize = state.books.values().map(|b| b.pages_visited.len()).sum();
        let avg_pages_per_hour = if total_reading_secs > 0 {
            (total_pages_read as f64) / (total_reading_secs as f64 / 3600.0)
        } else {
            0.0
        };

        let mut recent_books: Vec<_> = state.books.into_values().collect();
        recent_books.sort_by(|a, b| b.last_read_at.cmp(&a.last_read_at));
        recent_books.truncate(recent_limit);

        let mut recent_sessions = state.sessions;
        recent_sessions.sort_by(|a, b| b.ended_at.cmp(&a.ended_at));
        recent_sessions.truncate(recent_limit);

        ReadingStatsSummary {
            total_books,
            total_reading_secs,
            total_pages_read,
            avg_pages_per_hour,
            recent_books,
            recent_sessions,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v110_reading_memory_deserializes_without_smart_diagram_adaptive() {
        let v110_json = r#"{
            "version": 1,
            "preferences": {
                "background": "rice_paper",
                "paperInk": "original",
                "zoom": 100,
                "dimPercent": 0.0,
                "blurPx": 0.0,
                "updatedAt": "2025-01-01T00:00:00.000Z"
            },
            "documents": {
                "paper.pdf::1234": {
                    "docKey": "paper.pdf::1234",
                    "fileName": "paper.pdf",
                    "fileSizeBytes": 1234,
                    "lastPage": 3,
                    "background": "midnight_ink",
                    "paperInk": "obsidian",
                    "updatedAt": "2025-01-01T00:00:00.000Z"
                }
            }
        }"#;

        let state: ReadingMemoryState =
            serde_json::from_str(v110_json).expect("v1.1.0 json parses");
        assert_eq!(state.preferences.smart_diagram_adaptive, None);
        let doc = state.documents.get("paper.pdf::1234").expect("doc present");
        assert_eq!(doc.smart_diagram_adaptive, None);

        // Serializing with None must omit smartDiagramAdaptive for backward compatibility.
        let serialized = serde_json::to_string(&state).expect("serializes");
        assert!(!serialized.contains("smartDiagramAdaptive"));
    }

    #[test]
    fn smart_diagram_adaptive_round_trips_for_preferences_and_documents() {
        let dir = std::env::temp_dir().join(format!("yejian-storage-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let store = ReadingMemoryStore::new(&dir);

        let saved_prefs = store
            .save_preferences(GlobalPreferencesPatch {
                smart_diagram_adaptive: Some(true),
                ui_tone: Some(UiTone::Dark),
                ..Default::default()
            })
            .expect("save prefs");
        assert_eq!(saved_prefs.smart_diagram_adaptive, Some(true));
        assert_eq!(saved_prefs.ui_tone, Some(UiTone::Dark));

        let loaded_prefs = store.get_preferences();
        assert_eq!(loaded_prefs.smart_diagram_adaptive, Some(true));
        assert_eq!(loaded_prefs.ui_tone, Some(UiTone::Dark));

        let saved_doc = store
            .save_document(
                "thesis.pdf::4096",
                DocumentMemoryPatch {
                    file_name: Some("thesis.pdf".to_string()),
                    file_size_bytes: Some(4096),
                    last_page: Some(5),
                    smart_diagram_adaptive: Some(true),
                    ..Default::default()
                },
            )
            .expect("save doc");
        assert_eq!(saved_doc.smart_diagram_adaptive, Some(true));

        let loaded_doc = store.get_document("thesis.pdf::4096").expect("loaded doc");
        assert_eq!(loaded_doc.smart_diagram_adaptive, Some(true));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn batch_ink_and_annotation_restore_preserve_entries() {
        let dir = tempfile::tempdir().unwrap();
        let store = AnnotationStore::new(dir.path());
        let doc = "notes.pdf::1024";

        let s1 = InkStroke::new(4, InkTool::Pen, "#1F2328", 0.0026, vec![[0.1, 0.2, 0.5]]);
        let s2 = InkStroke::new(4, InkTool::Pen, "#C8463A", 0.0026, vec![[0.3, 0.4, 0.5]]);
        assert!(
            store
                .apply_batch(&[AnnotationMutation::AddInkBatch {
                    doc_key: doc.to_string(),
                    strokes: vec![s1.clone(), s2.clone()],
                }])
                .unwrap()
        );
        // Deduplicates on repeat batch restore.
        assert!(
            !store
                .apply_batch(&[AnnotationMutation::AddInkBatch {
                    doc_key: doc.to_string(),
                    strokes: vec![s1.clone(), s2.clone()],
                }])
                .unwrap()
        );
        assert_eq!(store.get_document_annotations(doc).ink.len(), 2);

        // Remove and restore bookmark, highlight, and page note with original metadata.
        let bm = store.add_bookmark(doc, 4, "Stationary States").unwrap();
        assert!(store.remove_bookmark(doc, &bm.id).unwrap());
        assert!(store.get_document_annotations(doc).bookmarks.is_empty());
        assert!(
            store
                .apply_batch(&[AnnotationMutation::SaveBookmark {
                    doc_key: doc.to_string(),
                    entry: bm.clone(),
                }])
                .unwrap()
        );
        assert_eq!(store.get_document_annotations(doc).bookmarks, vec![bm]);

        let hl = store
            .add_highlight(
                doc,
                4,
                HighlightColor::Yellow,
                "discrete spectrum",
                Some("key theorem".into()),
                vec![NormRect {
                    x: 0.1,
                    y: 0.2,
                    width: 0.4,
                    height: 0.05,
                }],
            )
            .unwrap();
        assert!(store.remove_highlight(doc, &hl.id).unwrap());
        assert!(
            store
                .apply_batch(&[AnnotationMutation::SaveHighlight {
                    doc_key: doc.to_string(),
                    entry: hl.clone(),
                }])
                .unwrap()
        );
        assert_eq!(store.get_document_annotations(doc).highlights, vec![hl]);

        let note = store.add_note(doc, 4, "Verify Hermiticity proof", None).unwrap();
        assert!(store.remove_note(doc, &note.id).unwrap());
        assert!(
            store
                .apply_batch(&[AnnotationMutation::SaveNote {
                    doc_key: doc.to_string(),
                    entry: note.clone(),
                }])
                .unwrap()
        );
        assert_eq!(store.get_document_annotations(doc).notes, vec![note]);
    }

    #[cfg(unix)]
    #[test]
    fn readonly_directory_surfaces_error_on_write() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let store = AnnotationStore::new(dir.path());
        let doc = "readonly.pdf::512";
        let s1 = InkStroke::new(1, InkTool::Pen, "#1F2328", 0.0026, vec![[0.1, 0.2, 0.5]]);
        assert!(
            store
                .apply_batch(&[AnnotationMutation::AddInk {
                    doc_key: doc.to_string(),
                    stroke: s1,
                }])
                .unwrap()
        );

        // Make directory read-only so atomic write / lock fails.
        let mut perms = fs::metadata(dir.path()).unwrap().permissions();
        perms.set_mode(0o555);
        fs::set_permissions(dir.path(), perms).unwrap();

        let s2 = InkStroke::new(1, InkTool::Pen, "#C8463A", 0.0026, vec![[0.5, 0.6, 0.5]]);
        let write_result = store.apply_batch(&[AnnotationMutation::AddInk {
            doc_key: doc.to_string(),
            stroke: s2,
        }]);

        // Restore permissions so tempdir cleans up cleanly.
        let mut restore = fs::metadata(dir.path()).unwrap().permissions();
        restore.set_mode(0o755);
        fs::set_permissions(dir.path(), restore).unwrap();

        assert!(write_result.is_err(), "writing to a read-only store must return Err");
    }

    #[test]
    fn language_preference_persists_across_store_reloads() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "yejian_lang_pref_test_{}_{}",
            std::process::id(),
            nanos
        ));
        let _ = fs::create_dir_all(&dir);

        let store = ReadingMemoryStore::new(&dir);
        assert_eq!(store.get_preferences().language, None);

        let saved = store
            .save_preferences(GlobalPreferencesPatch {
                language: Some("en".to_string()),
                ..Default::default()
            })
            .expect("save language preference");
        assert_eq!(saved.language.as_deref(), Some("en"));

        // Reload from disk via a fresh store handle
        let reloaded = ReadingMemoryStore::new(&dir).get_preferences();
        assert_eq!(reloaded.language.as_deref(), Some("en"));

        // Update to zh-CN and verify other fields stay intact
        let updated = store
            .save_preferences(GlobalPreferencesPatch {
                language: Some("zh-CN".to_string()),
                ..Default::default()
            })
            .expect("update language preference");
        assert_eq!(updated.language.as_deref(), Some("zh-CN"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_batch_runs_mixed_mutations_in_fifo_order_with_single_write() {
        let dir = tempfile::tempdir().unwrap();
        let store = AnnotationStore::new(dir.path());
        let doc = "batch.pdf::2048".to_string();

        // Empty batch does not touch disk.
        assert!(!store.apply_batch(&[]).unwrap());
        assert!(!store.storage_path().exists());

        let s1 = InkStroke::new(1, InkTool::Pen, "#1F2328", 0.0026, vec![[0.1, 0.2, 0.5]]);
        let s2 = InkStroke::new(1, InkTool::Pen, "#C8463A", 0.0026, vec![[0.3, 0.4, 0.5]]);
        let s3 = InkStroke::new(2, InkTool::Highlighter, "#F7D94C", 0.01, vec![[0.5, 0.5, 0.5]]);
        let now = now_iso8601();
        let bm = BookmarkEntry {
            id: new_annotation_id(),
            doc_key: doc.clone(),
            page: 3,
            title: "Chapter 3".to_string(),
            created_at: now.clone(),
        };
        let hl = HighlightEntry {
            id: new_annotation_id(),
            doc_key: doc.clone(),
            page: 2,
            color: HighlightColor::Blue,
            quote: "quantum state".to_string(),
            note: None,
            rects: vec![NormRect {
                x: 0.1,
                y: 0.2,
                width: 0.3,
                height: 0.04,
            }],
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let note = PageNoteEntry {
            id: new_annotation_id(),
            doc_key: doc.clone(),
            page: 2,
            anchor: None,
            content: "Initial draft".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };

        let ops = vec![
            AnnotationMutation::AddInk {
                doc_key: doc.clone(),
                stroke: s1.clone(),
            },
            AnnotationMutation::AddInkBatch {
                doc_key: doc.clone(),
                strokes: vec![s1.clone(), s2.clone(), s3.clone()],
            },
            AnnotationMutation::RemoveInk {
                doc_key: doc.clone(),
                ids: vec![s1.id.clone()],
            },
            AnnotationMutation::SaveBookmark {
                doc_key: doc.clone(),
                entry: bm.clone(),
            },
            AnnotationMutation::SaveHighlight {
                doc_key: doc.clone(),
                entry: hl.clone(),
            },
            AnnotationMutation::UpdateHighlightNote {
                doc_key: doc.clone(),
                highlight_id: hl.id.clone(),
                note: Some("Updated note".to_string()),
            },
            AnnotationMutation::SaveNote {
                doc_key: doc.clone(),
                entry: note.clone(),
            },
            AnnotationMutation::UpdateNote {
                doc_key: doc.clone(),
                note_id: note.id.clone(),
                content: "Revised content".to_string(),
            },
        ];

        assert!(store.apply_batch(&ops).unwrap());
        assert!(store.storage_path().exists());

        let loaded = store.get_document_annotations(&doc);
        assert_eq!(loaded.ink.len(), 2);
        assert_eq!(loaded.ink[0].id, s2.id);
        assert_eq!(loaded.ink[1].id, s3.id);
        assert_eq!(loaded.bookmarks, vec![bm.clone()]);
        assert_eq!(loaded.highlights.len(), 1);
        assert_eq!(loaded.highlights[0].note.as_deref(), Some("Updated note"));
        assert_eq!(loaded.notes.len(), 1);
        assert_eq!(loaded.notes[0].content, "Revised content");

        // Second batch removing bookmark, highlight, and note.
        let remove_ops = vec![
            AnnotationMutation::RemoveBookmark {
                doc_key: doc.clone(),
                bookmark_id: bm.id,
            },
            AnnotationMutation::RemoveHighlight {
                doc_key: doc.clone(),
                highlight_id: hl.id,
            },
            AnnotationMutation::RemoveNote {
                doc_key: doc.clone(),
                note_id: note.id,
            },
        ];
        assert!(store.apply_batch(&remove_ops).unwrap());
        let after = store.get_document_annotations(&doc);
        assert!(after.bookmarks.is_empty());
        assert!(after.highlights.is_empty());
        assert!(after.notes.is_empty());
        assert_eq!(after.ink.len(), 2);
    }

    #[test]
    fn single_op_and_apply_batch_share_bookmark_sorting_and_dedup_behavior() {
        let single_dir = tempfile::tempdir().unwrap();
        let batch_dir = tempfile::tempdir().unwrap();
        let single_store = AnnotationStore::new(single_dir.path());
        let batch_store = AnnotationStore::new(batch_dir.path());
        let doc = "parity.pdf::4096";
        let now = now_iso8601();

        let bm_p10 = BookmarkEntry {
            id: "bm-10".to_string(),
            doc_key: doc.to_string(),
            page: 10,
            title: "Page 10".to_string(),
            created_at: now.clone(),
        };
        let bm_p2 = BookmarkEntry {
            id: "bm-2".to_string(),
            doc_key: doc.to_string(),
            page: 2,
            title: "Page 2".to_string(),
            created_at: now.clone(),
        };
        let bm_p5 = BookmarkEntry {
            id: "bm-5".to_string(),
            doc_key: doc.to_string(),
            page: 5,
            title: "Page 5".to_string(),
            created_at: now.clone(),
        };
        let hl = HighlightEntry {
            id: "hl-1".to_string(),
            doc_key: doc.to_string(),
            page: 3,
            color: HighlightColor::Green,
            quote: "eigenvalue".to_string(),
            note: None,
            rects: vec![],
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let note = PageNoteEntry {
            id: "note-1".to_string(),
            doc_key: doc.to_string(),
            page: 3,
            anchor: None,
            content: "Check boundary".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };
        let stroke = InkStroke::new(3, InkTool::Pen, "#1F2328", 0.0026, vec![[0.1, 0.2, 0.5]]);

        // Apply via single-op methods (including duplicate IDs).
        single_store.restore_bookmark(doc, bm_p10.clone()).unwrap();
        single_store.restore_bookmark(doc, bm_p2.clone()).unwrap();
        single_store.restore_bookmark(doc, bm_p5.clone()).unwrap();
        single_store.restore_bookmark(doc, bm_p2.clone()).unwrap();
        single_store.restore_highlight(doc, hl.clone()).unwrap();
        single_store.restore_highlight(doc, hl.clone()).unwrap();
        single_store.restore_note(doc, note.clone()).unwrap();
        single_store.restore_note(doc, note.clone()).unwrap();
        single_store.add_ink(doc, stroke.clone()).unwrap();
        single_store.add_ink(doc, stroke.clone()).unwrap();

        // Apply identical sequence via apply_batch.
        let ops = vec![
            AnnotationMutation::SaveBookmark {
                doc_key: doc.to_string(),
                entry: bm_p10.clone(),
            },
            AnnotationMutation::SaveBookmark {
                doc_key: doc.to_string(),
                entry: bm_p2.clone(),
            },
            AnnotationMutation::SaveBookmark {
                doc_key: doc.to_string(),
                entry: bm_p5.clone(),
            },
            AnnotationMutation::SaveBookmark {
                doc_key: doc.to_string(),
                entry: bm_p2.clone(),
            },
            AnnotationMutation::SaveHighlight {
                doc_key: doc.to_string(),
                entry: hl.clone(),
            },
            AnnotationMutation::SaveHighlight {
                doc_key: doc.to_string(),
                entry: hl.clone(),
            },
            AnnotationMutation::SaveNote {
                doc_key: doc.to_string(),
                entry: note.clone(),
            },
            AnnotationMutation::SaveNote {
                doc_key: doc.to_string(),
                entry: note.clone(),
            },
            AnnotationMutation::AddInk {
                doc_key: doc.to_string(),
                stroke: stroke.clone(),
            },
            AnnotationMutation::AddInk {
                doc_key: doc.to_string(),
                stroke: stroke.clone(),
            },
        ];
        assert!(batch_store.apply_batch(&ops).unwrap());

        // Re-applying only duplicate entries via apply_batch is a no-op.
        let dup_ops = vec![
            AnnotationMutation::SaveBookmark {
                doc_key: doc.to_string(),
                entry: bm_p5,
            },
            AnnotationMutation::SaveHighlight {
                doc_key: doc.to_string(),
                entry: hl,
            },
            AnnotationMutation::SaveNote {
                doc_key: doc.to_string(),
                entry: note,
            },
            AnnotationMutation::AddInk {
                doc_key: doc.to_string(),
                stroke,
            },
        ];
        assert!(!batch_store.apply_batch(&dup_ops).unwrap());

        let single_loaded = single_store.get_document_annotations(doc);
        let batch_loaded = batch_store.get_document_annotations(doc);
        assert_eq!(single_loaded, batch_loaded);
        let pages: Vec<u32> = single_loaded.bookmarks.iter().map(|b| b.page).collect();
        assert_eq!(pages, vec![2, 5, 10]);
        assert_eq!(single_loaded.highlights.len(), 1);
        assert_eq!(single_loaded.notes.len(), 1);
        assert_eq!(single_loaded.ink.len(), 1);
    }

    #[test]
    fn missing_document_and_empty_slice_operations_are_noops_without_creating_entries() {
        let single_dir = tempfile::tempdir().unwrap();
        let batch_dir = tempfile::tempdir().unwrap();
        let single_store = AnnotationStore::new(single_dir.path());
        let batch_store = AnnotationStore::new(batch_dir.path());
        let missing_doc = "missing.pdf::128";

        // Single-op no-ops must not write annotations.json or create empty document entries.
        assert!(!single_store.remove_bookmark(missing_doc, "bm-x").unwrap());
        assert!(
            single_store
                .update_highlight_note(missing_doc, "hl-x", Some("n".into()))
                .unwrap()
                .is_none()
        );
        assert!(!single_store.remove_highlight(missing_doc, "hl-x").unwrap());
        assert!(
            single_store
                .update_note(missing_doc, "note-x", "updated")
                .unwrap()
                .is_none()
        );
        assert!(!single_store.remove_note(missing_doc, "note-x").unwrap());
        assert_eq!(single_store.add_ink_batch(missing_doc, &[]).unwrap(), 0);
        assert_eq!(single_store.remove_ink(missing_doc, &[]).unwrap(), 0);
        assert_eq!(
            single_store
                .remove_ink(missing_doc, &["stroke-x".to_string()])
                .unwrap(),
            0
        );
        assert!(!single_store.storage_path().exists());

        // Equivalent apply_batch no-ops must also return false and skip writing disk.
        let noop_ops = vec![
            AnnotationMutation::RemoveBookmark {
                doc_key: missing_doc.to_string(),
                bookmark_id: "bm-x".to_string(),
            },
            AnnotationMutation::UpdateHighlightNote {
                doc_key: missing_doc.to_string(),
                highlight_id: "hl-x".to_string(),
                note: Some("n".to_string()),
            },
            AnnotationMutation::RemoveHighlight {
                doc_key: missing_doc.to_string(),
                highlight_id: "hl-x".to_string(),
            },
            AnnotationMutation::UpdateNote {
                doc_key: missing_doc.to_string(),
                note_id: "note-x".to_string(),
                content: "updated".to_string(),
            },
            AnnotationMutation::RemoveNote {
                doc_key: missing_doc.to_string(),
                note_id: "note-x".to_string(),
            },
            AnnotationMutation::AddInkBatch {
                doc_key: missing_doc.to_string(),
                strokes: vec![],
            },
            AnnotationMutation::RemoveInk {
                doc_key: missing_doc.to_string(),
                ids: vec![],
            },
            AnnotationMutation::RemoveInk {
                doc_key: missing_doc.to_string(),
                ids: vec!["stroke-x".to_string()],
            },
        ];
        assert!(!batch_store.apply_batch(&noop_ops).unwrap());
        assert!(!batch_store.storage_path().exists());
    }

    #[test]
    fn remove_ink_large_batch_over_threshold_matches_between_single_op_and_apply_batch() {
        let single_dir = tempfile::tempdir().unwrap();
        let batch_dir = tempfile::tempdir().unwrap();
        let single_store = AnnotationStore::new(single_dir.path());
        let batch_store = AnnotationStore::new(batch_dir.path());
        let doc = "ink-large.pdf::8192";

        let strokes: Vec<InkStroke> = (0..12)
            .map(|i| {
                let offset = i as f32 * 0.05;
                InkStroke::new(
                    1,
                    InkTool::Pen,
                    "#1F2328",
                    0.0026,
                    vec![[offset, offset, 0.5]],
                )
            })
            .collect();
        // Select 10 IDs (> 8 threshold) to exercise the BTreeSet lookup path, plus a missing ID.
        let mut remove_ids: Vec<String> = strokes[..10].iter().map(|s| s.id.clone()).collect();
        remove_ids.push("nonexistent-stroke-id".to_string());

        assert_eq!(single_store.add_ink_batch(doc, &strokes).unwrap(), 12);
        assert_eq!(single_store.remove_ink(doc, &remove_ids).unwrap(), 10);

        let batch_ops = vec![
            AnnotationMutation::AddInkBatch {
                doc_key: doc.to_string(),
                strokes: strokes.clone(),
            },
            AnnotationMutation::RemoveInk {
                doc_key: doc.to_string(),
                ids: remove_ids,
            },
        ];
        assert!(batch_store.apply_batch(&batch_ops).unwrap());

        let single_remaining = single_store.get_document_annotations(doc).ink;
        let batch_remaining = batch_store.get_document_annotations(doc).ink;
        assert_eq!(single_remaining.len(), 2);
        assert_eq!(single_remaining, batch_remaining);
        assert_eq!(single_remaining[0].id, strokes[10].id);
        assert_eq!(single_remaining[1].id, strokes[11].id);
    }

    #[test]
    fn update_bookmark_title_trims_persists_clears_and_exports_markdown() {
        let dir = tempfile::tempdir().unwrap();
        let store = AnnotationStore::new(dir.path());
        let doc = "book.pdf::4096";

        let bm = store.add_bookmark(doc, 7, "Page 7").unwrap();
        let updated = store
            .update_bookmark_title(doc, &bm.id, "  Chapter 2: Methods  ")
            .unwrap()
            .expect("existing bookmark should update");
        assert_eq!(updated.id, bm.id);
        assert_eq!(updated.page, 7);
        assert_eq!(updated.title, "Chapter 2: Methods");

        // Persisted across reloads and rendered in Markdown export.
        let reloaded = AnnotationStore::new(dir.path());
        let ann = reloaded.get_document_annotations(doc);
        assert_eq!(ann.bookmarks.len(), 1);
        assert_eq!(ann.bookmarks[0].title, "Chapter 2: Methods");
        let md = reloaded.export_notes_markdown(doc, "Book");
        assert!(md.contains("- **第 7 页**：Chapter 2: Methods"));

        // Clearing to whitespace stores empty string so UI falls back to default label.
        let cleared = reloaded
            .update_bookmark_title(doc, &bm.id, "   ")
            .unwrap()
            .expect("bookmark should clear title");
        assert!(cleared.title.is_empty());

        // Missing bookmark or document returns None without modifying state.
        assert!(
            reloaded
                .update_bookmark_title(doc, "missing-id", "Nope")
                .unwrap()
                .is_none()
        );
        assert!(
            reloaded
                .update_bookmark_title("missing-doc", &bm.id, "Nope")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn apply_batch_handles_update_bookmark_title_and_noop_missing() {
        let dir = tempfile::tempdir().unwrap();
        let store = AnnotationStore::new(dir.path());
        let doc = "batch-bm.pdf::1024";

        // No-op when document/bookmark does not exist -> returns false and does not write file.
        let noop = vec![AnnotationMutation::UpdateBookmarkTitle {
            doc_key: doc.to_string(),
            bookmark_id: "missing".to_string(),
            title: "Ignored".to_string(),
        }];
        assert!(!store.apply_batch(&noop).unwrap());
        assert!(!store.storage_path().exists());

        let entry = BookmarkEntry {
            id: "bm-1".to_string(),
            doc_key: doc.to_string(),
            page: 3,
            title: "Page 3".to_string(),
            created_at: now_iso8601(),
        };
        let ops = vec![
            AnnotationMutation::SaveBookmark {
                doc_key: doc.to_string(),
                entry,
            },
            AnnotationMutation::UpdateBookmarkTitle {
                doc_key: doc.to_string(),
                bookmark_id: "bm-1".to_string(),
                title: "  Key Formula  ".to_string(),
            },
        ];
        assert!(store.apply_batch(&ops).unwrap());

        let ann = store.get_document_annotations(doc);
        assert_eq!(ann.bookmarks.len(), 1);
        assert_eq!(ann.bookmarks[0].id, "bm-1");
        assert_eq!(ann.bookmarks[0].title, "Key Formula");
    }
}
