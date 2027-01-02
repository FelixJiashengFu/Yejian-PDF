//! Synchronized semantic DOM overlay and action bridge for assistive technologies.
//!
//! Screen readers on iPadOS Safari (VoiceOver), macOS (VoiceOver), and Windows (NVDA) read the
//! HTML DOM rather than WebGL canvas internals. This module mirrors active reader controls and
//! lazily extracted PDF page text into stable semantic landmarks (`<header>`, `<main>`, `<aside>`,
//! and a polite live status region) and routes DOM interactions back to `WebReaderApp` via an
//! action queue patterned on [`crate::platform::Inbox`].

use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::i18n::Lang;
use crate::sound::Cue;
use yejian_core::pet::{Action, Decor, Game, Kind, Outfit};
use yejian_core::{FlightStage, FlyerTier, FocusTag, PassportStamp};

#[cfg(target_arch = "wasm32")]
#[path = "a11y_flight.rs"]
mod flight_bridge;


/// Active tab inside the Pet Garden modal mirrored into the semantic DOM overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum A11yGardenTab {
    #[default]
    Care,
    DressUp,
    Garden,
    Games,
    Badges,
    Settings,
}

impl A11yGardenTab {
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub const ALL: [Self; 6] = [
        Self::Care,
        Self::DressUp,
        Self::Garden,
        Self::Games,
        Self::Badges,
        Self::Settings,
    ];

    pub const fn from_index(index: usize) -> Self {
        match index {
            0 => Self::Care,
            1 => Self::DressUp,
            2 => Self::Garden,
            3 => Self::Games,
            4 => Self::Badges,
            _ => Self::Settings,
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Care => 0,
            Self::DressUp => 1,
            Self::Garden => 2,
            Self::Games => 3,
            Self::Badges => 4,
            Self::Settings => 5,
        }
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub const fn tab_id(self) -> &'static str {
        match self {
            Self::Care => "yejian_pet_tab_care",
            Self::DressUp => "yejian_pet_tab_dress",
            Self::Garden => "yejian_pet_tab_garden",
            Self::Games => "yejian_pet_tab_games",
            Self::Badges => "yejian_pet_tab_badges",
            Self::Settings => "yejian_pet_tab_settings",
        }
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub const fn panel_id(self) -> &'static str {
        match self {
            Self::Care => "yejian_pet_panel_care",
            Self::DressUp => "yejian_pet_panel_dress",
            Self::Garden => "yejian_pet_panel_garden",
            Self::Games => "yejian_pet_panel_games",
            Self::Badges => "yejian_pet_panel_badges",
            Self::Settings => "yejian_pet_panel_settings",
        }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq)]
pub enum PetControl {
    Toggle,
    Escape,
    SelectTab(A11yGardenTab),
    SelectKind(Kind),
    AdoptWithName(String),
    Rename(String),
    Care(Action),
    Wear(Outfit),
    Decorate(Decor),
    ConfirmPurchase,
    CancelPurchase,
    MoveBuddy(i8, i8),
    DockBuddy(bool, bool),
    Collect(usize),
    StageTurnLeft,
    StageFaceForward,
    StageTurnRight,
    StageZoomOut,
    StageZoomReset,
    StageZoomIn,
    Buddy(bool),
    HideBuddyToday,
    RestoreBuddyToday,
    SetBuddyScale(u32),
    StepBuddyScale(i32),
    ResetBuddy,
    ReduceMotion(bool),
    ExportModel,
    RequestReset,
    ConfirmReset,
    CancelReset,
    StartGame(Game),
    LeaveGame,
    PlayAgain,
    FlipMemoryCard(usize),
    CatchMoveLeft,
    CatchMoveRight,
}

#[cfg(target_arch = "wasm32")]
fn tone_buttons() -> [(&'static str, yejian_core::UiTone, &'static str, &'static str); 3] {
    use yejian_core::UiTone;
    [
        ("yejian_tone_auto", UiTone::Auto, "自动界面", "Automatic interface"),
        ("yejian_tone_light", UiTone::Light, "浅色界面", "Light interface"),
        ("yejian_tone_dark", UiTone::Dark, "深色界面", "Dark interface"),
    ]
}

#[cfg(target_arch = "wasm32")]
fn buddy_controls() -> [(&'static str, &'static str, &'static str, PetControl); 8] {
    use PetControl::{DockBuddy, MoveBuddy};
    [
        ("yejian_pet_left", "向左移动伙伴", "Move buddy left", MoveBuddy(-1, 0)),
        ("yejian_pet_right", "向右移动伙伴", "Move buddy right", MoveBuddy(1, 0)),
        ("yejian_pet_up", "向上移动伙伴", "Move buddy up", MoveBuddy(0, -1)),
        ("yejian_pet_down", "向下移动伙伴", "Move buddy down", MoveBuddy(0, 1)),
        ("yejian_pet_nw", "停靠左上角", "Dock top left", DockBuddy(false, false)),
        ("yejian_pet_ne", "停靠右上角", "Dock top right", DockBuddy(true, false)),
        ("yejian_pet_sw", "停靠左下角", "Dock bottom left", DockBuddy(false, true)),
        ("yejian_pet_se", "停靠右下角", "Dock bottom right", DockBuddy(true, true)),
    ]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadgeSnapshot {
    pub name: String,
    pub need: String,
    pub earned: bool,
    pub progress: String,
}

pub(crate) use crate::pet::ActiveGameState as GardenGameSnapshot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GardenSnapshot {
    pub preview: Option<(String, u32, u32)>,
    pub buddy_position: (u8, u8),
    pub pet: Option<PetSnapshot>,
    pub tab: A11yGardenTab,
    pub pick: Kind,
    pub stage_zoom_percent: u32,
    pub buddy: bool,
    pub buddy_enabled: bool,
    pub hidden_today: bool,
    pub buddy_scale_percent: u32,
    pub reduced: bool,
    pub save_failed: bool,
    pub confirm_reset: bool,
    pub message: Option<(u64, String)>,
    pub active_game: Option<GardenGameSnapshot>,
}

#[cfg(any(test, target_arch = "wasm32"))]
fn garden_focus_target(before: &GardenSnapshot, after: &GardenSnapshot) -> Option<&'static str> {
    use GardenGameSnapshot::{Catch, Memory};
    match (&before.active_game, &after.active_game) {
        (None, Some(Catch { .. })) => Some("yejian_pet_catch_left"),
        (None, Some(Memory { .. })) => Some("yejian_pet_memory_card_0"),
        (Some(Catch { .. }), None) => Some("yejian_pet_start_catch"),
        (Some(Memory { .. }), None) => Some("yejian_pet_start_memory"),
        _ if before.confirm_reset != after.confirm_reset => Some(if after.confirm_reset {
            "yejian_pet_reset_cancel"
        } else { "yejian_pet_reset_request" }),
        _ if before.preview.is_none() && after.preview.is_some() => Some("yejian_pet_cancel"),
        _ if before.preview.is_some() && after.preview.is_none() => Some(after.tab.tab_id()),
        _ if before.pet.is_none() && after.pet.is_some() => Some(after.tab.tab_id()),
        _ => None,
    }
}

/// Each entry is the item, its label and whether it is available (or on display).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PetSnapshot {
    pub name: String,
    pub kind: Kind,
    pub stats: String,
    pub counts_summary: String,
    pub asleep: bool,
    pub outfit: Outfit,
    pub outfits: [(Outfit, String, bool); 8],
    pub decor: [(Decor, String, bool); 8],
    pub wishes: [(String, bool); 3],
    pub badges_summary: String,
    pub badges: Vec<BadgeSnapshot>,
    pub catch_best: u32,
    pub memory_best: u32,
    pub games_played: u32,
}

/// Drawer tab mirrored between `WebReaderApp` and the semantic DOM overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A11yDrawerTab {
    Backdrop,
    Ink,
    Clarity,
    Interface,
}

/// Navigator drawer tab mirrored between `WebReaderApp` and the semantic DOM overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A11yNavTab {
    Outline,
    Bookmarks,
}

/// Active tab inside the Focus Flight modal mirrored into the semantic DOM overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum A11yFlightTab {
    #[default]
    Flight,
    Passport,
    Log,
    Sound,
}

/// Which modal dialog (if any) currently holds focus in the semantic DOM overlay.
#[cfg(any(test, target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A11yModalKind {
    Password,
    Print,
    ClearPage,
    Flight,
    Garden,
}

/// Focus transition derived from consecutive `A11ySnapshot::active_modal()` values.
#[cfg(any(test, target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalFocusTransition {
    None,
    FocusDialog(A11yModalKind),
    RestoreFocus { closed: A11yModalKind },
}

/// Compute whether focus should move into a newly opened dialog or return to the trigger control.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn modal_focus_transition(
    prev: Option<A11yModalKind>,
    next: Option<A11yModalKind>,
) -> ModalFocusTransition {
    match (prev, next) {
        (p, Some(n)) if p != Some(n) => ModalFocusTransition::FocusDialog(n),
        (Some(closed), None) => ModalFocusTransition::RestoreFocus { closed },
        _ => ModalFocusTransition::None,
    }
}

/// Fallback DOM element ID to focus when a modal closes and the original trigger is unavailable.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn fallback_focus_target(closed: A11yModalKind, ink_active: bool) -> &'static str {
    match closed {
        A11yModalKind::Password => "yejian_a11y_open_btn",
        A11yModalKind::Print => "yejian_a11y_print_btn",
        A11yModalKind::ClearPage => {
            if ink_active {
                "yejian_a11y_ink_clear"
            } else {
                "yejian_a11y_ink_toggle"
            }
        }
        A11yModalKind::Flight => "yejian_a11y_flight_btn",
        A11yModalKind::Garden => "yejian_pet_toggle",
    }
}

/// Initial DOM element ID to focus when a modal dialog opens.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn dialog_initial_focus_target(kind: A11yModalKind) -> &'static str {
    match kind {
        A11yModalKind::Password => "yejian_a11y_password_input",
        A11yModalKind::Print => "yejian_a11y_print_now",
        A11yModalKind::ClearPage => "yejian_a11y_clear_page_cancel",
        A11yModalKind::Flight => "yejian_a11y_flight_close",
        A11yModalKind::Garden => "yejian_pet_close",
    }
}

/// Focus transition derived from consecutive open states of a non-modal panel
/// (`#yejian_a11y_drawer`, `#yejian_a11y_nav`, `#yejian_a11y_search`).
#[cfg(any(test, target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelFocusTransition {
    None,
    FocusOpen,
    RestoreTrigger,
}

/// Compute whether focus should move into a newly opened non-modal panel or return to its trigger.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn panel_focus_transition(prev_open: Option<bool>, next_open: bool) -> PanelFocusTransition {
    match (prev_open, next_open) {
        (Some(false), true) => PanelFocusTransition::FocusOpen,
        (Some(true), false) => PanelFocusTransition::RestoreTrigger,
        _ => PanelFocusTransition::None,
    }
}

/// User actions triggered from semantic DOM controls and dispatched to `WebReaderApp`.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub enum A11yAction {
    Pet(PetControl),
    ToggleBrandCollapsed,
    OpenPdf,
    OpenPrint,
    ClosePrint,
    PrintNow,
    ExportPrintPdf,
    CancelPrint,
    CloseDocument,
    OpenSample,
    ToggleFlight,
    OpenFlightBoarding,
    ToggleNavDrawer,
    CloseNavDrawer,
    SelectNavTab(A11yNavTab),
    ToggleOutlineExpanded(String),
    RenameBookmark { id: String, title: String },
    RemoveBookmark(String),
    UndoBookmarkDelete,
    DismissBookmarkUndo,
    ToggleSearch,
    CloseSearch,
    SetSearchQuery(String),
    SearchSubmit { reverse: bool },
    ToggleSearchCaseSensitive,
    ToggleSearchRegex,
    PrevSearchHit,
    NextSearchHit,
    ToggleSearchSnippets,
    JumpToSearchHit(usize),
    ToggleBookmark,
    RotateCw,
    CloseFlight,
    SelectFlightTab(A11yFlightTab),
    FlightSetFrom(String),
    FlightSetTo(String),
    FlightSwapRoute,
    FlightRandomRoute,
    FlightToggleMystery,
    FlightMatchDuration,
    FlightSetDuration(u32),
    FlightSetTag(FocusTag),
    FlightSetSeatsOpen(bool),
    FlightSetSeat(String),
    FlightSetAutoHide(bool),
    FlightTakeoff,
    FlightSetWindowView(bool),
    FlightTogglePause,
    FlightRequestAbort,
    FlightCancelAbort,
    FlightConfirmDivert,
    FlightConfirmDiscard,
    #[allow(dead_code)]
    FlightEnd,
    FlightLandedCollect,
    FlightLandedOpenPassport,
    FlightDeleteRecord(String),
    FlightExportMarkdown,
    FlightSetSoundEnabled(bool),
    FlightSetSoundVolume(u32),
    FlightSetSoundCabin(bool),
    FlightSetSoundReading(bool),
    FlightPreviewCue(Cue),
    ToggleDrawer,
    CloseDrawer,
    SelectDrawerTab(A11yDrawerTab),
    SelectBackground(String),
    SelectInk(String),
    PreserveImages(bool),
    AdaptDiagrams(bool),
    SetContrast(u32),
    SetGamma(u32),
    SetSharpen(u32),
    ResetClarity,
    SelectTone(yejian_core::UiTone),
    SelectLang(Lang),
    SetUiScalePercent(u32),
    SetScriptSubtitle(bool),
    SetPencilWrites(bool),
    SetSingleKeyShortcuts(bool),
    PrevPage,
    NextPage,
    JumpToPage(u32),
    ToggleInk,
    SelectInkBrush(usize),
    ToggleInkEraser,
    SelectInkSize(usize),
    InkUndo,
    InkRedo,
    RequestClearPage,
    ConfirmClearPage,
    CancelClearPage,
    CloseInk,
    ZoomOut,
    ZoomIn,
    ZoomFit,
    SetZoomPercent(u32),
    SubmitPassword(String),
    CancelPassword,
    RetryStorageSave,
    ExportInkBackup,
    ImportInkBackup,
    DismissStorageError,
    RetryPageRender(u32),
}

/// Thread-safe action queue patterned on [`crate::platform::Inbox`].
#[derive(Clone, Default)]
pub struct A11yInbox {
    queue: Arc<Mutex<Vec<A11yAction>>>,
    repaint_ctx: Arc<Mutex<Option<egui::Context>>>,
}

impl A11yInbox {
    pub fn set_repaint_ctx(&self, ctx: egui::Context) {
        if let Ok(mut guard) = self.repaint_ctx.lock() {
            *guard = Some(ctx);
        }
    }

    #[cfg(any(test, target_arch = "wasm32"))]
    pub fn push(&self, action: A11yAction) {
        if let Ok(mut q) = self.queue.lock() {
            q.push(action);
        }
        if let Ok(guard) = self.repaint_ctx.lock()
            && let Some(ctx) = guard.as_ref()
        {
            ctx.request_repaint();
        }
    }

    pub fn drain(&self) -> Vec<A11yAction> {
        self.queue
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}

/// One visible PDF page's extracted text for the `<main>` document landmark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageTextSection {
    pub page: u32,
    pub text: String,
}

/// Structured snapshot for the encrypted-PDF password modal (never stores password input).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasswordModalSnapshot {
    pub file_name: String,
    pub error_message: Option<String>,
}

/// Structured snapshot for the floating handwriting toolbar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InkToolbarSnapshot {
    pub brush: usize,
    pub erasing: bool,
    pub size: usize,
    pub can_undo: bool,
    pub can_redo: bool,
    pub page_stroke_count: usize,
}

/// Structured snapshot for the Clear Page destructive confirmation modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClearPageConfirmSnapshot {
    pub page: u32,
    pub stroke_count: usize,
}

/// Structured snapshot for the IndexedDB storage error alert banner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageErrorSnapshot {
    pub idb_unavailable: bool,
    pub detail: String,
}

/// Structured snapshot for a PDF page in `PageRenderState::Failed`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedPageSnapshot {
    pub page: u32,
    pub error: String,
}

/// Snapshot of a landed Focus Flight celebration screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlightLandedSnapshot {
    pub flight_number: String,
    pub from_iata: String,
    pub to_iata: String,
    pub seat: String,
    pub mystery: bool,
    pub distance_km_rounded: u32,
    pub actual_mins: u64,
    pub pages_read: u32,
    pub is_new_city: bool,
    pub upgraded_tier: Option<FlyerTier>,
}

/// Snapshot of the Frequent-Flyer Passport tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlightPassportSnapshot {
    pub tier: FlyerTier,
    pub next_tier_remaining_km: Option<u32>,
    pub total_distance_km_rounded: u32,
    pub total_focus_secs: u64,
    pub completed_flights: u32,
    pub unique_cities: usize,
    pub stamps: Vec<PassportStamp>,
}

impl Default for FlightPassportSnapshot {
    fn default() -> Self {
        Self {
            tier: FlyerTier::Bronze,
            next_tier_remaining_km: None,
            total_distance_km_rounded: 0,
            total_focus_secs: 0,
            completed_flights: 0,
            unique_cities: 0,
            stamps: Vec::new(),
        }
    }
}

/// Snapshot of one logged Focus Flight record for the Log tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlightRecordSnapshot {
    pub id: String,
    pub flight_number: String,
    pub from_iata: String,
    pub to_iata: String,
    pub seat: String,
    pub tag: FocusTag,
    pub date: String,
    pub actual_mins: u64,
    pub distance_km_rounded: u32,
    pub pages_read: u32,
    pub completed: bool,
    pub doc_title: Option<String>,
}

/// Snapshot of the Focus Flight Sound tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlightSoundSnapshot {
    pub enabled: bool,
    pub volume: u8,
    pub cabin: bool,
    pub reading: bool,
    pub audio_unavailable: bool,
}

/// Structured snapshot for the Focus Flight modal dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlightModalSnapshot {
    pub tab: A11yFlightTab,
    pub from_iata: String,
    pub to_iata: String,
    pub duration_mins: u32,
    pub seat: String,
    pub tag: FocusTag,
    pub mystery_mode: bool,
    pub auto_hide_on_takeoff: bool,
    pub seats_open: bool,
    pub recommended_mins: u32,
    pub window_view: bool,
    pub paused: bool,
    pub confirm_abort: bool,
    pub remaining_secs: u64,
    pub active_flight_number: String,
    pub active_seat: String,
    pub active_mystery: bool,
    pub active_stage: Option<FlightStage>,
    pub altitude_m: u32,
    pub flight_level: u32,
    pub ground_speed_kmh: u32,
    pub flown_km_rounded: u32,
    pub total_km_rounded: u32,
    pub pages_read: usize,
    pub active_doc_title: Option<String>,
    pub has_landed: bool,
    pub landed: Option<FlightLandedSnapshot>,
    pub record_count: usize,
    pub passport: FlightPassportSnapshot,
    pub records: Vec<FlightRecordSnapshot>,
    pub sound: FlightSoundSnapshot,
}

/// One search hit mirrored into the `#yejian_a11y_search` results list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHitSnapshot {
    pub page: u32,
    pub snippet: String,
    pub page_matches: usize,
}

/// Structured snapshot for the full-text search overlay (`#yejian_a11y_search`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchSnapshot {
    pub query: String,
    pub case_sensitive: bool,
    pub regex: bool,
    pub searching: bool,
    pub searched_pages: u32,
    pub total_pages: u32,
    pub completed: bool,
    pub total_matches: usize,
    pub active_hit_idx: usize,
    pub show_snippets: bool,
    pub error: Option<String>,
    pub hits: Vec<SearchHitSnapshot>,
}

/// One visible outline node mirrored into `#yejian_a11y_nav_panel_outline`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineItemSnapshot {
    /// Stable hierarchical path key (e.g. `"0"`, `"0.1"`).
    pub path: String,
    pub title: String,
    pub page: Option<u32>,
    pub depth: usize,
    pub has_children: bool,
    pub expanded: bool,
    pub is_current: bool,
}

/// One bookmark row mirrored into `#yejian_a11y_nav_panel_bookmarks`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookmarkItemSnapshot {
    /// Stable unique bookmark identifier.
    pub id: String,
    pub page: u32,
    pub title: String,
    pub is_current: bool,
}

/// Pending bookmark deletion surfaced in the semantic DOM so keyboard and screen-reader users
/// can restore a deleted bookmark within the 8-second undo window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookmarkUndoSnapshot {
    pub page: u32,
    pub title: String,
}

/// Structured snapshot for the navigator drawer (`#yejian_a11y_nav`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NavSnapshot {
    pub has_outline: bool,
    pub outline_items: Vec<OutlineItemSnapshot>,
    pub bookmarks: Vec<BookmarkItemSnapshot>,
}

/// Monotonic screen-reader live-region announcement owned by `WebReaderApp` and mirrored
/// exclusively by [`A11yBridge`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusAnnouncement {
    /// Strictly increasing sequence number; `0` means nothing has been announced yet.
    pub seq: u64,
    /// Localized announcement text.
    pub text: String,
    /// When `true`, announces urgently (`role="alert"`, `aria-live="assertive"` — ARIA19);
    /// when `false`, announces politely (`role="status"`, `aria-live="polite"` — ARIA22).
    pub assertive: bool,
}

impl StatusAnnouncement {
    /// Record a new announcement, incrementing `seq` even when `text` repeats verbatim.
    pub fn enqueue(&mut self, text: impl Into<String>, assertive: bool) {
        let text = text.into();
        if text.trim().is_empty() {
            return;
        }
        self.seq = self.seq.saturating_add(1);
        self.text = text;
        self.assertive = assertive;
    }
}

/// Format live-region text so repeating an identical message produces a distinct DOM mutation
/// (alternating a trailing zero-width space) that browser engines cannot coalesce away.
pub fn format_live_region_text(text: &str, previous_rendered: Option<&str>) -> String {
    if previous_rendered == Some(text) {
        format!("{text}\u{200B}")
    } else {
        text.to_string()
    }
}

/// Target DOM ID for a live-region announcement (`#yejian_a11y_alert` for assertive,
/// `#yejian_a11y_status` for polite) so `role` and `aria-live` never mutate at runtime.
pub const fn live_region_target_id(assertive: bool) -> &'static str {
    if assertive {
        "yejian_a11y_alert"
    } else {
        "yejian_a11y_status"
    }
}

/// Tracks the last rendered text independently for the polite and assertive live regions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveRegionTracker {
    last_polite_rendered: Option<String>,
    last_assertive_rendered: Option<String>,
}

impl LiveRegionTracker {
    /// Route an announcement to its persistent live region and compute its deduplicated text.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn route(&mut self, announcement: &StatusAnnouncement) -> (&'static str, String) {
        let target_id = live_region_target_id(announcement.assertive);
        let slot = if announcement.assertive {
            &mut self.last_assertive_rendered
        } else {
            &mut self.last_polite_rendered
        };
        let rendered = format_live_region_text(&announcement.text, slot.as_deref());
        *slot = Some(rendered.clone());
        (target_id, rendered)
    }
}

/// Compute `(aria_checked, tabindex)` for an Ink toolbar brush radio button.
///
/// While `erasing` is true, no brush is checked (`aria-checked="false"`), but the last selected
/// brush retains `tabindex="0"` so keyboard users can always re-enter `#yejian_a11y_ink_brushes`.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn ink_brush_roving_state(
    brush: usize,
    erasing: bool,
    index: usize,
    count: usize,
) -> (bool, &'static str) {
    let active = if count == 0 {
        0
    } else {
        brush.min(count - 1)
    };
    let checked = !erasing && index == active;
    (checked, roving_tabindex(index, active))
}

/// Keyboard navigation intent inside an ARIA `tablist` or `radiogroup`.
#[cfg(any(test, target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RovingKey {
    Prev,
    Next,
    First,
    Last,
}

/// Map a DOM `KeyboardEvent.key` value to a roving-focus navigation intent.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn parse_roving_key(key: &str) -> Option<RovingKey> {
    match key {
        "ArrowLeft" | "ArrowUp" => Some(RovingKey::Prev),
        "ArrowRight" | "ArrowDown" => Some(RovingKey::Next),
        "Home" => Some(RovingKey::First),
        "End" => Some(RovingKey::Last),
        _ => None,
    }
}

/// Compute the next focused/selected index for a roving-tabindex widget, wrapping on arrows.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn next_roving_index(current: usize, len: usize, key: RovingKey) -> Option<usize> {
    if len == 0 || current >= len {
        return None;
    }
    Some(match key {
        RovingKey::Prev => (current + len - 1) % len,
        RovingKey::Next => (current + 1) % len,
        RovingKey::First => 0,
        RovingKey::Last => len - 1,
    })
}

/// Roving `tabindex` attribute value for item `index` when `active` is selected.
#[cfg(any(test, target_arch = "wasm32"))]
pub const fn roving_tabindex(index: usize, active: usize) -> &'static str {
    if index == active { "0" } else { "-1" }
}

/// DOM element ID for a drawer `role="tab"` button.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub const fn drawer_tab_element_id(tab: A11yDrawerTab) -> &'static str {
    match tab {
        A11yDrawerTab::Backdrop => "yejian_a11y_tab_backdrop",
        A11yDrawerTab::Ink => "yejian_a11y_tab_ink",
        A11yDrawerTab::Clarity => "yejian_a11y_tab_clarity",
        A11yDrawerTab::Interface => "yejian_a11y_tab_interface",
    }
}

/// DOM element ID for a navigator `role="tab"` button.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub const fn nav_tab_element_id(tab: A11yNavTab) -> &'static str {
    match tab {
        A11yNavTab::Outline => "yejian_a11y_nav_tab_outline",
        A11yNavTab::Bookmarks => "yejian_a11y_nav_tab_bookmarks",
    }
}

/// Immutable snapshot of reader state mirrored into the semantic DOM overlay.
///
/// The reconciler compares consecutive snapshots and updates only the DOM nodes whose fields
/// actually changed, preserving DOM node identity so screen readers keep virtual cursor focus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A11ySnapshot {
    pub garden: Option<GardenSnapshot>,
    pub lang: Lang,
    pub brand_collapsed: bool,
    pub has_doc: bool,
    pub doc_name: String,
    pub page_count: u32,
    pub current_page: u32,
    pub zoom_percent: u32,
    pub ink_active: bool,
    pub nav_drawer_open: bool,
    pub nav_tab: A11yNavTab,
    pub nav: NavSnapshot,
    pub search_open: bool,
    pub search: SearchSnapshot,
    pub current_page_bookmarked: bool,
    pub rotation_degrees: u16,
    pub ink_toolbar: InkToolbarSnapshot,
    pub clear_page_confirm: Option<ClearPageConfirmSnapshot>,
    pub drawer_open: bool,
    pub drawer_tab: A11yDrawerTab,
    pub background_id: String,
    pub ink_id: String,
    pub preserve_images: bool,
    pub adapt_diagrams: bool,
    pub clarity_percent: [u32; 3],
    pub tone: yejian_core::UiTone,
    pub ui_scale_percent: u32,
    pub script_subtitle: bool,
    pub pencil_writes: bool,
    pub single_key_shortcuts: bool,
    pub backup_stroke_count: usize,
    pub flight_open: bool,
    pub flight_flying: bool,
    pub flight_modal: FlightModalSnapshot,
    pub password_modal: Option<PasswordModalSnapshot>,
    pub print_open: bool,
    pub print_busy: bool,
    pub storage_error: Option<StorageErrorSnapshot>,
    pub bookmark_undo: Option<BookmarkUndoSnapshot>,
    pub failed_pages: Vec<FailedPageSnapshot>,
    pub loading: bool,
    pub status_announcement: StatusAnnouncement,
    pub visible_pages: Vec<PageTextSection>,
}

#[cfg(any(test, target_arch = "wasm32"))]
impl A11ySnapshot {
    /// Returns the highest-priority open modal dialog, matching visual stacking in `WebReaderApp`.
    pub fn active_modal(&self) -> Option<A11yModalKind> {
        if self.password_modal.is_some() {
            Some(A11yModalKind::Password)
        } else if self.print_open {
            Some(A11yModalKind::Print)
        } else if self.clear_page_confirm.is_some() {
            Some(A11yModalKind::ClearPage)
        } else if self.flight_open {
            Some(A11yModalKind::Flight)
        } else if self.garden.is_some() {
            Some(A11yModalKind::Garden)
        } else {
            None
        }
    }
}

/// Normalize extracted PDF page text for screen reader output, collapsing redundant whitespace
/// while keeping paragraph breaks intact.
pub fn normalize_page_text(raw: &str) -> String {
    let mut paragraphs = Vec::new();
    let mut current = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !current.is_empty() {
                paragraphs.push(current.join(" "));
                current.clear();
            }
        } else {
            current.push(trimmed);
        }
    }
    if !current.is_empty() {
        paragraphs.push(current.join(" "));
    }
    paragraphs.join("\n\n")
}

/// Localized fallback description when a PDF page yields no extractable text (e.g. scanned page).
#[cfg(any(test, target_arch = "wasm32"))]
pub fn empty_page_fallback(page: u32, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("第 {page} 页（未提取到可选文字，可能是扫描图片页面）"),
        Lang::En => format!("Page {page} (no extractable text; this page may be a scanned image)"),
    }
}

/// Localized accessible label for a PDF page `<section>` landmark.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn page_section_label(page: u32, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("第 {page} 页"),
        Lang::En => format!("Page {page}"),
    }
}

/// Resolve the text rendered inside a page `<section>`, substituting the fallback if empty.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn resolved_page_text(section: &PageTextSection, lang: Lang) -> String {
    if section.text.trim().is_empty() {
        empty_page_fallback(section.page, lang)
    } else {
        section.text.clone()
    }
}

/// Localized summary text for the search overlay (`#yejian_a11y_search_summary`).
#[cfg(any(test, target_arch = "wasm32"))]
pub fn format_search_summary(search: &SearchSnapshot, lang: Lang) -> String {
    if search.searching {
        return match lang {
            Lang::Zh => format!(
                "正在查找… {} / {} 页",
                search.searched_pages, search.total_pages
            ),
            Lang::En => format!(
                "Searching… {} / {} pages",
                search.searched_pages, search.total_pages
            ),
        };
    }
    if !search.hits.is_empty() {
        let hit_count = search.hits.len();
        let active_idx = search.active_hit_idx.min(hit_count - 1);
        let page = search.hits[active_idx].page;
        return match lang {
            Lang::Zh => {
                if search.total_matches > hit_count {
                    format!(
                        "第 {} / {} 处（共 {} 处），第 {} 页",
                        active_idx + 1,
                        hit_count,
                        search.total_matches,
                        page
                    )
                } else {
                    format!("第 {} / {} 处，第 {} 页", active_idx + 1, hit_count, page)
                }
            }
            Lang::En => {
                if search.total_matches > hit_count {
                    format!(
                        "Match {} of {} ({} total), page {}",
                        active_idx + 1,
                        hit_count,
                        search.total_matches,
                        page
                    )
                } else {
                    format!("Match {} of {}, page {}", active_idx + 1, hit_count, page)
                }
            }
        };
    }
    if search.completed && search.error.is_none() {
        return match lang {
            Lang::Zh => "未找到匹配项，试试更短的关键词。".to_string(),
            Lang::En => "No matches. Try a shorter phrase.".to_string(),
        };
    }
    String::new()
}

/// Localized accessible label for a search snippet result button.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn format_search_hit_label(hit: &SearchHitSnapshot, index: usize, total: usize, lang: Lang) -> String {
    match lang {
        Lang::Zh => {
            if hit.page_matches > 1 {
                format!(
                    "第 {} / {} 处，第 {} 页（本页 {} 处）：{}",
                    index + 1,
                    total,
                    hit.page,
                    hit.page_matches,
                    hit.snippet
                )
            } else {
                format!("第 {} / {} 处，第 {} 页：{}", index + 1, total, hit.page, hit.snippet)
            }
        }
        Lang::En => {
            if hit.page_matches > 1 {
                format!(
                    "Match {} of {}, page {} ({} on page): {}",
                    index + 1,
                    total,
                    hit.page,
                    hit.page_matches,
                    hit.snippet
                )
            } else {
                format!(
                    "Match {} of {}, page {}: {}",
                    index + 1,
                    total,
                    hit.page,
                    hit.snippet
                )
            }
        }
    }
}

/// Localized accessible label for an outline chapter jump button, including heading depth context.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn format_outline_jump_label(item: &OutlineItemSnapshot, lang: Lang) -> String {
    let level = item.depth + 1;
    match (lang, item.page) {
        (Lang::Zh, Some(page)) => format!("第 {level} 级，{}，第 {page} 页", item.title),
        (Lang::Zh, None) => format!("第 {level} 级，{}", item.title),
        (Lang::En, Some(page)) => format!("Level {level}, {}, page {page}", item.title),
        (Lang::En, None) => format!("Level {level}, {}", item.title),
    }
}

/// Localized accessible label for an outline node expand/collapse button.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn format_outline_toggle_label(item: &OutlineItemSnapshot, lang: Lang) -> String {
    match (lang, item.expanded) {
        (Lang::Zh, true) => format!("收起 {}", item.title),
        (Lang::Zh, false) => format!("展开 {}", item.title),
        (Lang::En, true) => format!("Collapse {}", item.title),
        (Lang::En, false) => format!("Expand {}", item.title),
    }
}

#[cfg(any(test, target_arch = "wasm32"))]
fn bookmark_has_custom_title(bm: &BookmarkItemSnapshot) -> bool {
    let trimmed = bm.title.trim();
    !trimmed.is_empty()
        && trimmed != format!("第 {} 页", bm.page)
        && trimmed != format!("Page {}", bm.page)
}

/// Localized accessible label for a bookmark page-jump button.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn format_bookmark_jump_label(bm: &BookmarkItemSnapshot, lang: Lang) -> String {
    if bookmark_has_custom_title(bm) {
        match lang {
            Lang::Zh => format!("跳转到第 {} 页：{}", bm.page, bm.title.trim()),
            Lang::En => format!("Go to page {}: {}", bm.page, bm.title.trim()),
        }
    } else {
        match lang {
            Lang::Zh => format!("跳转到第 {} 页", bm.page),
            Lang::En => format!("Go to page {}", bm.page),
        }
    }
}

/// Localized accessible label for a bookmark delete button naming both page and title.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn format_bookmark_delete_label(bm: &BookmarkItemSnapshot, lang: Lang) -> String {
    if bookmark_has_custom_title(bm) {
        match lang {
            Lang::Zh => format!("删除第 {} 页书签：{}", bm.page, bm.title.trim()),
            Lang::En => format!("Delete bookmark for page {}: {}", bm.page, bm.title.trim()),
        }
    } else {
        match lang {
            Lang::Zh => format!("删除第 {} 页书签", bm.page),
            Lang::En => format!("Delete bookmark for page {}", bm.page),
        }
    }
}

/// Localized accessible label for a bookmark rename text input.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn format_bookmark_rename_input_label(bm: &BookmarkItemSnapshot, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("第 {} 页书签名称", bm.page),
        Lang::En => format!("Bookmark title for page {}", bm.page),
    }
}

/// Localized accessible label for a bookmark rename save button.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn format_bookmark_rename_button_label(bm: &BookmarkItemSnapshot, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("保存第 {} 页书签名称", bm.page),
        Lang::En => format!("Save title for page {} bookmark", bm.page),
    }
}

/// Localized message shown in the semantic bookmark undo notice.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn format_bookmark_undo_message(undo: &BookmarkUndoSnapshot, lang: Lang) -> String {
    let trimmed = undo.title.trim();
    let has_custom = !trimmed.is_empty()
        && trimmed != format!("第 {} 页", undo.page)
        && trimmed != format!("Page {}", undo.page);
    if has_custom {
        match lang {
            Lang::Zh => format!("已移除第 {} 页书签：{}", undo.page, trimmed),
            Lang::En => format!("Removed bookmark on page {}: {}", undo.page, trimmed),
        }
    } else {
        match lang {
            Lang::Zh => format!("已移除第 {} 页书签", undo.page),
            Lang::En => format!("Removed bookmark on page {}", undo.page),
        }
    }
}

/// Localized polite live-region announcement when a search completes.
pub fn format_search_completed_announcement(
    hit_count: usize,
    total_matches: usize,
    first_page: Option<u32>,
    lang: Lang,
) -> String {
    if hit_count == 0 {
        return match lang {
            Lang::Zh => "未找到匹配项".to_string(),
            Lang::En => "No matches found".to_string(),
        };
    }
    let page = first_page.unwrap_or(1);
    match lang {
        Lang::Zh => {
            if total_matches > hit_count {
                format!("找到 {total_matches} 处匹配（显示 {hit_count} 条），当前第 1 条，第 {page} 页")
            } else {
                format!("找到 {hit_count} 处匹配，当前第 1 处，第 {page} 页")
            }
        }
        Lang::En => {
            if total_matches > hit_count {
                format!(
                    "Found {total_matches} matches ({hit_count} shown), match 1 on page {page}"
                )
            } else if hit_count == 1 {
                format!("Found 1 match, on page {page}")
            } else {
                format!("Found {hit_count} matches, match 1 on page {page}")
            }
        }
    }
}

/// Localized polite live-region announcement when stepping to a search hit.
pub fn format_search_hit_announcement(idx: usize, total: usize, page: u32, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("第 {} / {total} 处匹配，第 {page} 页", idx + 1),
        Lang::En => format!("Match {} of {total}, page {page}", idx + 1),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub struct A11yBridge {
    inbox: A11yInbox,
    last: Option<A11ySnapshot>,
    sync_count: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl A11yBridge {
    pub fn noop() -> Self {
        Self {
            inbox: A11yInbox::default(),
            last: None,
            sync_count: 0,
        }
    }

    pub fn bind_context(&self, ctx: egui::Context) {
        self.inbox.set_repaint_ctx(ctx);
    }

    pub fn drain_actions(&self) -> Vec<A11yAction> {
        self.inbox.drain()
    }

    pub fn sync(&mut self, snapshot: &A11ySnapshot) -> bool {
        if self.last.as_ref() == Some(snapshot) {
            return false;
        }
        self.last = Some(snapshot.clone());
        self.sync_count += 1;
        true
    }

    #[cfg(test)]
    pub fn sync_count(&self) -> usize {
        self.sync_count
    }

    #[cfg(test)]
    pub fn last_snapshot(&self) -> Option<&A11ySnapshot> {
        self.last.as_ref()
    }
}

#[cfg(target_arch = "wasm32")]
pub struct A11yBridge {
    document: web_sys::Document,
    inbox: A11yInbox,
    last: Option<A11ySnapshot>,
    live_regions: LiveRegionTracker,
    last_pet_reply_seq: u64,
    last_pet_reply_rendered: Option<String>,
    last_game_status_rendered: Option<String>,
    last_catch_announced_milestone: u32,
    last_catch_announced_secs: u32,
    last_memory_announced: Option<(u32, u8, bool)>,
    initialized: bool,
    return_focus_id: Option<String>,
}

#[cfg(target_arch = "wasm32")]
impl A11yBridge {
    pub fn new(document: web_sys::Document) -> Self {
        Self {
            document,
            inbox: A11yInbox::default(),
            last: None,
            live_regions: LiveRegionTracker::default(),
            last_pet_reply_seq: 0,
            last_pet_reply_rendered: None,
            last_game_status_rendered: None,
            last_catch_announced_milestone: 0,
            last_catch_announced_secs: 0,
            last_memory_announced: None,
            initialized: false,
            return_focus_id: None,
        }
    }

    pub fn bind_context(&self, ctx: egui::Context) {
        self.inbox.set_repaint_ctx(ctx);
    }

    pub fn drain_actions(&self) -> Vec<A11yAction> {
        self.inbox.drain()
    }

    pub fn sync(&mut self, snapshot: &A11ySnapshot) -> bool {
        if !self.initialized {
            self.init_dom();
            self.initialized = true;
        }
        if self.last.as_ref() == Some(snapshot) {
            return false;
        }
        let prev_modal = self.last.as_ref().and_then(A11ySnapshot::active_modal);
        let next_modal = snapshot.active_modal();
        let focus_transition = modal_focus_transition(prev_modal, next_modal);

        let from_overlay = self.focus_in_overlay();

        // Capture the triggering element before any dialog opens or landmarks become inert.
        if prev_modal.is_none() && next_modal.is_some() {
            self.return_focus_id = self
                .document
                .active_element()
                .map(|el| el.id())
                .filter(|id| !id.is_empty());
        }

        let garden_changed = self
            .last
            .as_ref()
            .is_none_or(|p| p.lang != snapshot.lang || p.garden != snapshot.garden);
        if garden_changed {
            self.sync_garden(snapshot);
        }
        let prev = self.last.as_ref();
        if prev.is_none_or(|p| p.lang != snapshot.lang) {
            self.sync_lang(snapshot.lang);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.brand_collapsed != snapshot.brand_collapsed
                || p.has_doc != snapshot.has_doc
                || p.doc_name != snapshot.doc_name
                || p.page_count != snapshot.page_count
                || p.nav_drawer_open != snapshot.nav_drawer_open
                || p.search_open != snapshot.search_open
                || p.current_page_bookmarked != snapshot.current_page_bookmarked
                || p.flight_open != snapshot.flight_open
                || p.flight_flying != snapshot.flight_flying
                || p.drawer_open != snapshot.drawer_open
        }) {
            self.sync_header(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.has_doc != snapshot.has_doc
                || p.nav_drawer_open != snapshot.nav_drawer_open
                || p.nav_tab != snapshot.nav_tab
                || p.nav != snapshot.nav
                || p.current_page_bookmarked != snapshot.current_page_bookmarked
        }) {
            self.sync_nav_drawer(
                snapshot,
                prev.map(|p| p.has_doc && p.nav_drawer_open),
                from_overlay,
            );
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.has_doc != snapshot.has_doc
                || p.search_open != snapshot.search_open
                || p.search != snapshot.search
        }) {
            self.sync_search(
                snapshot,
                prev.map(|p| p.has_doc && p.search_open),
                from_overlay,
            );
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.has_doc != snapshot.has_doc
                || p.doc_name != snapshot.doc_name
                || p.page_count != snapshot.page_count
                || p.current_page != snapshot.current_page
                || p.zoom_percent != snapshot.zoom_percent
                || p.ink_active != snapshot.ink_active
                || p.rotation_degrees != snapshot.rotation_degrees
                || p.loading != snapshot.loading
        }) {
            self.sync_main_controls(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.has_doc != snapshot.has_doc
                || p.visible_pages != snapshot.visible_pages
                || p.failed_pages != snapshot.failed_pages
        }) {
            self.sync_pages(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.drawer_open != snapshot.drawer_open
                || p.drawer_tab != snapshot.drawer_tab
                || p.background_id != snapshot.background_id
                || p.ink_id != snapshot.ink_id
                || p.preserve_images != snapshot.preserve_images
                || p.adapt_diagrams != snapshot.adapt_diagrams
                || p.clarity_percent != snapshot.clarity_percent
                || p.tone != snapshot.tone
                || p.ui_scale_percent != snapshot.ui_scale_percent
                || p.script_subtitle != snapshot.script_subtitle
                || p.pencil_writes != snapshot.pencil_writes
                || p.single_key_shortcuts != snapshot.single_key_shortcuts
                || p.backup_stroke_count != snapshot.backup_stroke_count
        }) {
            self.sync_drawer(snapshot, prev.map(|p| p.drawer_open), from_overlay);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.has_doc != snapshot.has_doc
                || p.ink_active != snapshot.ink_active
                || p.ink_toolbar != snapshot.ink_toolbar
        }) {
            self.sync_ink_toolbar(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang || p.storage_error != snapshot.storage_error
        }) {
            self.sync_storage_error(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang || p.bookmark_undo != snapshot.bookmark_undo
        }) {
            self.sync_bookmark_undo(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang || p.password_modal != snapshot.password_modal
        }) {
            self.sync_password_modal(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.print_open != snapshot.print_open
                || p.print_busy != snapshot.print_busy
        }) {
            self.sync_print_dialog(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang || p.clear_page_confirm != snapshot.clear_page_confirm
        }) {
            self.sync_clear_page_dialog(snapshot);
        }
        if prev.is_none_or(|p| {
            p.lang != snapshot.lang
                || p.flight_open != snapshot.flight_open
                || p.flight_flying != snapshot.flight_flying
                || p.flight_modal != snapshot.flight_modal
        }) {
            self.sync_flight_modal(snapshot);
        }

        let covered = |s: &A11ySnapshot| s.active_modal().is_some();
        if prev.is_none_or(|p| covered(p) != covered(snapshot)) {
            self.set_inert_siblings(covered(snapshot));
        }
        // Follow only a reader who already works in this overlay. For everyone else the canvas
        // keeps the keyboard, or typing would land in an invisible field.
        match focus_transition {
            ModalFocusTransition::FocusDialog(kind) if from_overlay => {
                self.focus_el(dialog_initial_focus_target(kind));
            }
            ModalFocusTransition::RestoreFocus { closed } if from_overlay => {
                let target = self.return_focus_id.take();
                if !target.as_deref().is_some_and(|id| self.focus_el_if_focusable(id)) {
                    let _ = self.focus_el_if_focusable(fallback_focus_target(
                        closed,
                        snapshot.ink_active,
                    ));
                }
            }
            _ => {}
        }

        if from_overlay && prev_modal == next_modal && let Some(previous) = self.last.as_ref() {
            let target = match next_modal {
                Some(A11yModalKind::Flight)
                    if previous.flight_modal.confirm_abort != snapshot.flight_modal.confirm_abort => {
                    Some(if snapshot.flight_modal.confirm_abort {
                        "yejian_a11y_flight_abort_cancel"
                    } else { "yejian_a11y_flight_end" })
                }
                Some(A11yModalKind::Garden) => {
                    previous.garden.as_ref().zip(snapshot.garden.as_ref())
                        .and_then(|(a, b)| garden_focus_target(a, b))
                }
                _ => None,
            };
            if let Some(id) = target {
                self.focus_el_if_focusable(id);
            }
        }
        if snapshot.status_announcement.seq != 0
            && self
                .last
                .as_ref()
                .is_none_or(|p| p.status_announcement.seq != snapshot.status_announcement.seq)
        {
            self.sync_status(&snapshot.status_announcement);
        }

        self.last = Some(snapshot.clone());
        true
    }

    fn init_dom(&self) {
        if let Some(header) = self.el("yejian_a11y_header") {
            let _ = self.ensure_button(&header, "yejian_a11y_brand_toggle", A11yAction::ToggleBrandCollapsed);
            let _ = self.ensure_el(&header, "span", "yejian_a11y_doc_meta", Some("a11y-sr"));
            if let Some(btn) = self.ensure_button(&header, "yejian_a11y_nav_btn", A11yAction::ToggleNavDrawer) {
                let _ = btn.set_attribute("aria-controls", "yejian_a11y_nav");
            }
            if let Some(btn) = self.ensure_button(&header, "yejian_a11y_search_btn", A11yAction::ToggleSearch) {
                let _ = btn.set_attribute("aria-controls", "yejian_a11y_search");
            }
            let _ = self.ensure_button(&header, "yejian_a11y_bookmark_btn", A11yAction::ToggleBookmark);
            let _ = self.ensure_button(&header, "yejian_a11y_print_btn", A11yAction::OpenPrint);
            let _ = self.ensure_button(&header, "yejian_a11y_open_btn", A11yAction::OpenPdf);
            let _ = self.ensure_button(&header, "yejian_a11y_close_doc", A11yAction::CloseDocument);
            let _ = self.ensure_button(&header, "yejian_a11y_flight_btn", A11yAction::ToggleFlight);
            if let Some(btn) = self.ensure_button(
                &header,
                "yejian_pet_toggle",
                A11yAction::Pet(PetControl::Toggle),
            ) {
                let _ = btn.set_attribute("aria-controls", "yejian_pet_dialog");
            }
            if let Some(btn) = self.ensure_button(&header, "yejian_a11y_drawer_btn", A11yAction::ToggleDrawer) {
                let _ = btn.set_attribute("aria-controls", "yejian_a11y_drawer");
            }
        }

        if let Some(nav) = self.el("yejian_a11y_nav") {
            self.attach_escape(&nav, A11yAction::CloseNavDrawer);
            let _ = self.ensure_el(&nav, "h2", "yejian_a11y_nav_h2", Some("a11y-sr"));
            let _ = self.ensure_button(&nav, "yejian_a11y_nav_close", A11yAction::CloseNavDrawer);
            if let Some(tabs) = self.ensure_el(&nav, "div", "yejian_a11y_nav_tabs", None) {
                let _ = tabs.set_attribute("role", "tablist");
                let nav_tab_items = [
                    (
                        "yejian_a11y_nav_tab_outline",
                        "yejian_a11y_nav_panel_outline",
                        A11yNavTab::Outline,
                    ),
                    (
                        "yejian_a11y_nav_tab_bookmarks",
                        "yejian_a11y_nav_panel_bookmarks",
                        A11yNavTab::Bookmarks,
                    ),
                ];
                let mut roving = Vec::with_capacity(nav_tab_items.len());
                for (id, panel_id, tab) in nav_tab_items {
                    let action = A11yAction::SelectNavTab(tab);
                    if let Some(btn) = self.ensure_button(&tabs, id, action.clone()) {
                        let _ = btn.set_attribute("role", "tab");
                        let _ = btn.set_attribute("aria-controls", panel_id);
                    }
                    roving.push((id.to_string(), action));
                }
                self.attach_roving_keydown(&tabs, roving);
            }
            if let Some(outline_panel) =
                self.ensure_el(&nav, "div", "yejian_a11y_nav_panel_outline", None)
            {
                let _ = outline_panel.set_attribute("role", "tabpanel");
                let _ = outline_panel
                    .set_attribute("aria-labelledby", "yejian_a11y_nav_tab_outline");
                if let Some(empty) =
                    self.ensure_el(&outline_panel, "div", "yejian_a11y_outline_empty", None)
                {
                    let _ = self.ensure_el(
                        &empty,
                        "p",
                        "yejian_a11y_outline_empty_note",
                        Some("a11y-sr"),
                    );
                    let _ = self.ensure_button(
                        &empty,
                        "yejian_a11y_outline_to_bookmarks",
                        A11yAction::SelectNavTab(A11yNavTab::Bookmarks),
                    );
                }
                if let Some(list) =
                    self.ensure_el(&outline_panel, "div", "yejian_a11y_outline_list", None)
                {
                    let _ = list.set_attribute("role", "list");
                }
            }
            if let Some(bm_panel) =
                self.ensure_el(&nav, "div", "yejian_a11y_nav_panel_bookmarks", None)
            {
                let _ = bm_panel.set_attribute("role", "tabpanel");
                let _ = bm_panel
                    .set_attribute("aria-labelledby", "yejian_a11y_nav_tab_bookmarks");
                let _ = self.ensure_button(
                    &bm_panel,
                    "yejian_a11y_nav_toggle_bookmark",
                    A11yAction::ToggleBookmark,
                );
                let _ = self.ensure_el(
                    &bm_panel,
                    "p",
                    "yejian_a11y_bookmarks_count",
                    Some("a11y-sr"),
                );
                let _ = self.ensure_el(
                    &bm_panel,
                    "p",
                    "yejian_a11y_bookmarks_empty",
                    Some("a11y-sr"),
                );
                if let Some(list) =
                    self.ensure_el(&bm_panel, "div", "yejian_a11y_bookmarks_list", None)
                {
                    let _ = list.set_attribute("role", "list");
                }
            }
        }

        if let Some(search) = self.el("yejian_a11y_search") {
            self.attach_escape(&search, A11yAction::CloseSearch);
            let _ = self.ensure_el(&search, "h2", "yejian_a11y_search_h2", Some("a11y-sr"));
            let _ = self.ensure_button(&search, "yejian_a11y_search_close", A11yAction::CloseSearch);
            if let Some(input) =
                self.ensure_text_input(&search, "yejian_a11y_search_input", "search")
            {
                let _ = input.set_attribute("autocomplete", "off");
                let inbox_input = self.inbox.clone();
                let on_input = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                    move |ev: web_sys::Event| {
                        if let Some(target) = ev.target()
                            && let Ok(inp) =
                                wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(target)
                        {
                            inbox_input.push(A11yAction::SetSearchQuery(inp.value()));
                        }
                    },
                );
                let _ = input.add_event_listener_with_callback(
                    "input",
                    wasm_bindgen::JsCast::unchecked_ref(on_input.as_ref()),
                );
                on_input.forget();

                let inbox_key = self.inbox.clone();
                let on_keydown =
                    wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
                        move |ev: web_sys::KeyboardEvent| {
                            if !ev.is_composing() && ev.key() == "Enter"
                                && !ev.alt_key()
                                && !ev.ctrl_key()
                                && !ev.meta_key()
                                && let Some(target) = ev.target()
                                && let Ok(inp) = wasm_bindgen::JsCast::dyn_into::<
                                    web_sys::HtmlInputElement,
                                >(target)
                            {
                                ev.prevent_default();
                                inbox_key.push(A11yAction::SetSearchQuery(inp.value()));
                                inbox_key.push(A11yAction::SearchSubmit {
                                    reverse: ev.shift_key(),
                                });
                            }
                        },
                    );
                let _ = input.add_event_listener_with_callback(
                    "keydown",
                    wasm_bindgen::JsCast::unchecked_ref(on_keydown.as_ref()),
                );
                on_keydown.forget();
            }
            let _ = self.ensure_button(
                &search,
                "yejian_a11y_search_find",
                A11yAction::SearchSubmit { reverse: false },
            );
            let _ = self.ensure_button(
                &search,
                "yejian_a11y_search_case",
                A11yAction::ToggleSearchCaseSensitive,
            );
            let _ = self.ensure_button(
                &search,
                "yejian_a11y_search_regex",
                A11yAction::ToggleSearchRegex,
            );
            let _ = self.ensure_el(&search, "p", "yejian_a11y_search_summary", Some("a11y-sr"));
            let _ = self.ensure_button(
                &search,
                "yejian_a11y_search_prev",
                A11yAction::PrevSearchHit,
            );
            let _ = self.ensure_button(
                &search,
                "yejian_a11y_search_next",
                A11yAction::NextSearchHit,
            );
            if let Some(btn) = self.ensure_button(
                &search,
                "yejian_a11y_search_snippets_toggle",
                A11yAction::ToggleSearchSnippets,
            ) {
                let _ = btn.set_attribute("aria-controls", "yejian_a11y_search_results");
            }
            if let Some(err) = self.ensure_alert(&search, "yejian_a11y_search_error") {
                let _ = err.set_attribute("class", "a11y-sr");
                set_hidden(&err, true);
            }
            if let Some(results) =
                self.ensure_el(&search, "div", "yejian_a11y_search_results", None)
            {
                let _ = results.set_attribute("role", "list");
            }
        }

        if let Some(main) = self.el("yejian_a11y_main") {
            if let Some(welcome) = self.ensure_el(&main, "section", "yejian_a11y_welcome", None) {
                let _ = self.ensure_el(&welcome, "h1", "yejian_a11y_welcome_h1", Some("a11y-sr"));
                let _ = self.ensure_el(&welcome, "p", "yejian_a11y_welcome_note", Some("a11y-sr"));
                let _ = self.ensure_button(&welcome, "yejian_a11y_welcome_open", A11yAction::OpenPdf);
                let _ = self.ensure_button(&welcome, "yejian_a11y_welcome_sample", A11yAction::OpenSample);
                let _ = self.ensure_button(&welcome, "yejian_a11y_welcome_flight", A11yAction::OpenFlightBoarding);
            }
            if let Some(reader) = self.ensure_el(&main, "div", "yejian_a11y_reader", None) {
                let _ = self.ensure_el(&reader, "h1", "yejian_a11y_doc_h1", Some("a11y-sr"));
                if let Some(tb) = self.ensure_el(&reader, "div", "yejian_a11y_reader_controls", None) {
                    let _ = tb.set_attribute("role", "toolbar");
                    let _ = self.ensure_button(&tb, "yejian_a11y_prev_page", A11yAction::PrevPage);
                    let _ = self.ensure_el(&tb, "span", "yejian_a11y_page_info", Some("a11y-sr"));
                    if let Some(jump) = self.ensure_text_input(&tb, "yejian_a11y_page_jump", "number") {
                        let _ = jump.set_attribute("min", "1");
                        let _ = jump.set_attribute("step", "1");
                        let _ = jump.set_attribute("inputmode", "numeric");
                        let inbox = self.inbox.clone();
                        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                            move |ev: web_sys::Event| {
                                if let Some(target) = ev.target()
                                    && let Ok(input) = wasm_bindgen::JsCast::dyn_into::<
                                        web_sys::HtmlInputElement,
                                    >(target)
                                    && let Ok(page) = input.value().trim().parse::<u32>()
                                {
                                    inbox.push(A11yAction::JumpToPage(page));
                                }
                            },
                        );
                        let _ = jump.add_event_listener_with_callback(
                            "change",
                            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                        );
                        cb.forget();
                    }
                    let _ = self.ensure_button(&tb, "yejian_a11y_next_page", A11yAction::NextPage);
                    let _ = self.ensure_button(&tb, "yejian_a11y_ink_toggle", A11yAction::ToggleInk);
                    let _ = self.ensure_button(&tb, "yejian_a11y_rotate_cw", A11yAction::RotateCw);
                    let _ = self.ensure_button(&tb, "yejian_a11y_zoom_out", A11yAction::ZoomOut);
                    let _ = self.ensure_range(
                        &tb,
                        "yejian_a11y_zoom_slider",
                        50,
                        400,
                        10,
                        A11yAction::SetZoomPercent,
                    );
                    let _ = self.ensure_button(&tb, "yejian_a11y_zoom_in", A11yAction::ZoomIn);
                    let _ = self.ensure_button(&tb, "yejian_a11y_zoom_fit", A11yAction::ZoomFit);
                }
                let _ = self.ensure_el(&reader, "div", "yejian_a11y_pages", Some("a11y-sr"));
            }
        }

        if let Some(drawer) = self.el("yejian_a11y_drawer") {
            self.attach_escape(&drawer, A11yAction::CloseDrawer);
            let _ = self.ensure_el(&drawer, "h2", "yejian_a11y_drawer_h2", Some("a11y-sr"));
            let _ = self.ensure_button(&drawer, "yejian_a11y_drawer_close", A11yAction::CloseDrawer);

            if let Some(tabs) = self.ensure_el(&drawer, "div", "yejian_a11y_drawer_tabs", None) {
                let _ = tabs.set_attribute("role", "tablist");
                let tab_items = [
                    (
                        "yejian_a11y_tab_backdrop",
                        "yejian_a11y_panel_backdrop",
                        A11yDrawerTab::Backdrop,
                    ),
                    (
                        "yejian_a11y_tab_ink",
                        "yejian_a11y_panel_ink",
                        A11yDrawerTab::Ink,
                    ),
                    (
                        "yejian_a11y_tab_clarity",
                        "yejian_a11y_panel_clarity",
                        A11yDrawerTab::Clarity,
                    ),
                    (
                        "yejian_a11y_tab_interface",
                        "yejian_a11y_panel_interface",
                        A11yDrawerTab::Interface,
                    ),
                ];
                let mut roving = Vec::with_capacity(tab_items.len());
                for (id, panel_id, tab) in tab_items {
                    let action = A11yAction::SelectDrawerTab(tab);
                    if let Some(btn) = self.ensure_button(&tabs, id, action.clone()) {
                        let _ = btn.set_attribute("role", "tab");
                        let _ = btn.set_attribute("aria-controls", panel_id);
                    }
                    roving.push((id.to_string(), action));
                }
                self.attach_roving_keydown(&tabs, roving);
            }

            if let Some(bg_panel) = self.ensure_el(&drawer, "div", "yejian_a11y_panel_backdrop", None) {
                let _ = bg_panel.set_attribute("role", "tabpanel");
                let _ = bg_panel.set_attribute("aria-labelledby", "yejian_a11y_tab_backdrop");
                if let Some(bg_group) =
                    self.ensure_el(&bg_panel, "div", "yejian_a11y_bg_group", None)
                {
                    let _ = bg_group.set_attribute("role", "radiogroup");
                    let mut roving = Vec::with_capacity(yejian_core::BACKGROUNDS.len());
                    for preset in yejian_core::BACKGROUNDS {
                        let id = format!("yejian_a11y_bg_{}", preset.id);
                        let action = A11yAction::SelectBackground(preset.id.to_string());
                        if let Some(btn) = self.ensure_button(&bg_group, &id, action.clone()) {
                            let _ = btn.set_attribute("role", "radio");
                        }
                        roving.push((id, action));
                    }
                    self.attach_roving_keydown(&bg_group, roving);
                }
            }

            if let Some(ink_panel) = self.ensure_el(&drawer, "div", "yejian_a11y_panel_ink", None) {
                let _ = ink_panel.set_attribute("role", "tabpanel");
                let _ = ink_panel.set_attribute("aria-labelledby", "yejian_a11y_tab_ink");
                if let Some(ink_group) =
                    self.ensure_el(&ink_panel, "div", "yejian_a11y_ink_group", None)
                {
                    let _ = ink_group.set_attribute("role", "radiogroup");
                    let mut roving = Vec::with_capacity(yejian_core::PAPER_INKS.len());
                    for preset in yejian_core::PAPER_INKS {
                        let id = format!("yejian_a11y_ink_{}", preset.id);
                        let action = A11yAction::SelectInk(preset.id.to_string());
                        if let Some(btn) = self.ensure_button(&ink_group, &id, action.clone()) {
                            let _ = btn.set_attribute("role", "radio");
                        }
                        roving.push((id, action));
                    }
                    self.attach_roving_keydown(&ink_group, roving);
                }
            }

            if let Some(clarity_panel) =
                self.ensure_el(&drawer, "div", "yejian_a11y_panel_clarity", None)
            {
                let _ = clarity_panel.set_attribute("role", "tabpanel");
                let _ = clarity_panel.set_attribute("aria-labelledby", "yejian_a11y_tab_clarity");
                let _ = self.ensure_switch(&clarity_panel, "yejian_keep_images", A11yAction::PreserveImages);
                let _ = self.ensure_switch(&clarity_panel, "yejian_adapt_diagrams", A11yAction::AdaptDiagrams);
                let _ = self.ensure_range(&clarity_panel, "yejian_contrast", 70, 150, 1, A11yAction::SetContrast);
                let _ = self.ensure_range(&clarity_panel, "yejian_gamma", 70, 140, 1, A11yAction::SetGamma);
                let _ = self.ensure_range(&clarity_panel, "yejian_sharpen", 0, 100, 1, A11yAction::SetSharpen);
                let _ = self.ensure_button(&clarity_panel, "yejian_reset_clarity", A11yAction::ResetClarity);
            }

            if let Some(iface) = self.ensure_el(&drawer, "div", "yejian_a11y_panel_interface", None) {
                let _ = iface.set_attribute("role", "tabpanel");
                let _ = iface.set_attribute("aria-labelledby", "yejian_a11y_tab_interface");
                for (id, tone, _, _) in tone_buttons() {
                    let _ = self.ensure_button(&iface, id, A11yAction::SelectTone(tone));
                }
                if let Some(lang_group) = self.ensure_el(&iface, "div", "yejian_a11y_lang_group", None) {
                    let _ = lang_group.set_attribute("role", "radiogroup");
                    let lang_items = [
                        ("yejian_a11y_lang_zh", Lang::Zh, "简体中文"),
                        ("yejian_a11y_lang_en", Lang::En, "English"),
                    ];
                    let mut roving = Vec::with_capacity(lang_items.len());
                    for (id, lang, label) in lang_items {
                        let action = A11yAction::SelectLang(lang);
                        if let Some(btn) = self.ensure_button(&lang_group, id, action.clone()) {
                            let _ = btn.set_attribute("role", "radio");
                            btn.set_text_content(Some(label));
                        }
                        roving.push((id.to_string(), action));
                    }
                    self.attach_roving_keydown(&lang_group, roving);
                }
                if let Some(scale_group) =
                    self.ensure_el(&iface, "div", "yejian_a11y_ui_scale_group", None)
                {
                    let _ = scale_group.set_attribute("role", "radiogroup");
                    let scale_items = [
                        ("yejian_a11y_ui_scale_100", 100, "100%"),
                        ("yejian_a11y_ui_scale_125", 125, "125%"),
                        ("yejian_a11y_ui_scale_150", 150, "150%"),
                        ("yejian_a11y_ui_scale_200", 200, "200%"),
                    ];
                    let mut roving = Vec::with_capacity(scale_items.len());
                    for (id, pct, label) in scale_items {
                        let action = A11yAction::SetUiScalePercent(pct);
                        if let Some(btn) = self.ensure_button(&scale_group, id, action.clone()) {
                            let _ = btn.set_attribute("role", "radio");
                            btn.set_text_content(Some(label));
                        }
                        roving.push((id.to_string(), action));
                    }
                    self.attach_roving_keydown(&scale_group, roving);
                }
                let _ = self.ensure_switch(
                    &iface,
                    "yejian_a11y_switch_subtitle",
                    A11yAction::SetScriptSubtitle,
                );
                let _ = self.ensure_switch(
                    &iface,
                    "yejian_a11y_switch_pencil",
                    A11yAction::SetPencilWrites,
                );
                let _ = self.ensure_switch(
                    &iface,
                    "yejian_a11y_switch_single_key",
                    A11yAction::SetSingleKeyShortcuts,
                );
                let _ = self.ensure_el(&iface, "p", "yejian_a11y_backup_info", Some("a11y-sr"));
                let _ = self.ensure_button(&iface, "yejian_a11y_export_backup", A11yAction::ExportInkBackup);
                let _ = self.ensure_button(&iface, "yejian_a11y_import_backup", A11yAction::ImportInkBackup);
            }
        }

        if let Some(ink_tb) = self.el("yejian_a11y_ink_toolbar") {
            let brush_items: Vec<(String, A11yAction)> = (0..crate::ink::BRUSHES.len())
                .map(|i| (format!("yejian_a11y_ink_brush_{i}"), A11yAction::SelectInkBrush(i)))
                .collect();
            let _ = self.ensure_roving_radiogroup(&ink_tb, "yejian_a11y_ink_brushes", &brush_items);
            let _ = self.ensure_button(&ink_tb, "yejian_a11y_ink_eraser", A11yAction::ToggleInkEraser);
            let size_items: Vec<(String, A11yAction)> = (0..crate::ink::SIZES.len())
                .map(|i| (format!("yejian_a11y_ink_size_{i}"), A11yAction::SelectInkSize(i)))
                .collect();
            let _ = self.ensure_roving_radiogroup(&ink_tb, "yejian_a11y_ink_sizes", &size_items);
            let _ = self.ensure_button(&ink_tb, "yejian_a11y_ink_undo", A11yAction::InkUndo);
            let _ = self.ensure_button(&ink_tb, "yejian_a11y_ink_redo", A11yAction::InkRedo);
            let _ = self.ensure_button(&ink_tb, "yejian_a11y_ink_clear", A11yAction::RequestClearPage);
            let _ = self.ensure_button(&ink_tb, "yejian_a11y_ink_close", A11yAction::CloseInk);
        }

        if let Some(alerts) = self.el("yejian_a11y_alerts") {
            if let Some(storage) = self.ensure_alert(&alerts, "yejian_a11y_storage_alert") {
                set_hidden(&storage, true);
                let _ = self.ensure_el(&storage, "p", "yejian_a11y_storage_msg", Some("a11y-sr"));
                let _ = self.ensure_button(&storage, "yejian_a11y_storage_retry", A11yAction::RetryStorageSave);
                let _ = self.ensure_button(&storage, "yejian_a11y_storage_export", A11yAction::ExportInkBackup);
                let _ = self.ensure_button(&storage, "yejian_a11y_storage_dismiss", A11yAction::DismissStorageError);
            }
            if let Some(undo) = self.ensure_el(&alerts, "div", "yejian_a11y_bookmark_undo", None) {
                let _ = undo.set_attribute("role", "region");
                set_hidden(&undo, true);
                let _ = self.ensure_el(&undo, "p", "yejian_a11y_bookmark_undo_msg", Some("a11y-sr"));
                let _ = self.ensure_button(
                    &undo,
                    "yejian_a11y_bookmark_undo_btn",
                    A11yAction::UndoBookmarkDelete,
                );
                let _ = self.ensure_button(
                    &undo,
                    "yejian_a11y_bookmark_undo_dismiss",
                    A11yAction::DismissBookmarkUndo,
                );
            }
        }

        if let Some(dialogs) = self.el("yejian_a11y_dialogs") {
            // Print modal
            if let Some(dlg) = self.ensure_dialog(
                &dialogs,
                "yejian_a11y_print_dialog",
                "yejian_a11y_print_title",
                A11yAction::ClosePrint,
            ) {
                let _ = self.ensure_el(&dlg, "h2", "yejian_a11y_print_title", Some("a11y-sr"));
                let _ = self.ensure_button(&dlg, "yejian_a11y_print_now", A11yAction::PrintNow);
                let _ = self.ensure_button(&dlg, "yejian_a11y_print_save_pdf", A11yAction::ExportPrintPdf);
                let _ = self.ensure_button(&dlg, "yejian_a11y_print_cancel", A11yAction::CancelPrint);
                let _ = self.ensure_button(&dlg, "yejian_a11y_print_close", A11yAction::ClosePrint);
            }

            // Password unlock modal
            if let Some(dlg) = self.ensure_dialog(
                &dialogs,
                "yejian_a11y_password_dialog",
                "yejian_a11y_password_title",
                A11yAction::CancelPassword,
            ) {
                let _ = self.ensure_el(&dlg, "h2", "yejian_a11y_password_title", Some("a11y-sr"));
                let _ = self.ensure_el(&dlg, "p", "yejian_a11y_password_file", Some("a11y-sr"));
                if let Some(input) =
                    self.ensure_text_input(&dlg, "yejian_a11y_password_input", "password")
                {
                    let _ = input.set_attribute("autocomplete", "off");
                    let inbox = self.inbox.clone();
                    let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
                        move |ev: web_sys::KeyboardEvent| {
                            if !ev.is_composing() && ev.key() == "Enter"
                                && let Some(target) = ev.target()
                                && let Ok(inp) = wasm_bindgen::JsCast::dyn_into::<
                                    web_sys::HtmlInputElement,
                                >(target)
                            {
                                ev.prevent_default();
                                let val = inp.value();
                                inp.set_value("");
                                inbox.push(A11yAction::SubmitPassword(val));
                            }
                        },
                    );
                    let _ = input.add_event_listener_with_callback(
                        "keydown",
                        wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                    );
                    cb.forget();
                }
                if let Some(err) = self.ensure_alert(&dlg, "yejian_a11y_password_error") {
                    let _ = err.set_attribute("class", "a11y-sr");
                    set_hidden(&err, true);
                }
                // Unlock button reads & immediately clears the password input before dispatching.
                if self.el("yejian_a11y_password_submit").is_none()
                    && let Ok(btn) = self.document.create_element("button")
                {
                    let _ = btn.set_attribute("id", "yejian_a11y_password_submit");
                    let _ = btn.set_attribute("type", "button");
                    let _ = btn.set_attribute("class", "a11y-sr");
                    let doc = self.document.clone();
                    let inbox = self.inbox.clone();
                    let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                        move |_| {
                            let val = doc
                                .get_element_by_id("yejian_a11y_password_input")
                                .and_then(|el| {
                                    wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(el)
                                        .ok()
                                })
                                .map(|inp| {
                                    let v = inp.value();
                                    inp.set_value("");
                                    v
                                })
                                .unwrap_or_default();
                            inbox.push(A11yAction::SubmitPassword(val));
                        },
                    );
                    let _ = btn.add_event_listener_with_callback(
                        "click",
                        wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                    );
                    cb.forget();
                    let _ = dlg.append_child(&btn);
                }
                // Cancel button clears the password input before dispatching CancelPassword.
                if self.el("yejian_a11y_password_cancel").is_none()
                    && let Ok(btn) = self.document.create_element("button")
                {
                    let _ = btn.set_attribute("id", "yejian_a11y_password_cancel");
                    let _ = btn.set_attribute("type", "button");
                    let _ = btn.set_attribute("class", "a11y-sr");
                    let doc = self.document.clone();
                    let inbox = self.inbox.clone();
                    let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                        move |_| {
                            clear_input_value(&doc, "yejian_a11y_password_input");
                            inbox.push(A11yAction::CancelPassword);
                        },
                    );
                    let _ = btn.add_event_listener_with_callback(
                        "click",
                        wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                    );
                    cb.forget();
                    let _ = dlg.append_child(&btn);
                }
            }

            // Clear Page confirmation modal
            if let Some(dlg) = self.ensure_dialog(
                &dialogs,
                "yejian_a11y_clear_page_dialog",
                "yejian_a11y_clear_page_title",
                A11yAction::CancelClearPage,
            ) {
                let _ = self.ensure_el(&dlg, "h2", "yejian_a11y_clear_page_title", Some("a11y-sr"));
                let _ = self.ensure_el(&dlg, "p", "yejian_a11y_clear_page_desc", Some("a11y-sr"));
                let _ = self.ensure_button(&dlg, "yejian_a11y_clear_page_cancel", A11yAction::CancelClearPage);
                let _ = self.ensure_button(&dlg, "yejian_a11y_clear_page_confirm", A11yAction::ConfirmClearPage);
            }

            // Focus Flight modal
            if let Some(dlg) = self.ensure_dialog(
                &dialogs,
                "yejian_a11y_flight_dialog",
                "yejian_a11y_flight_title",
                A11yAction::CloseFlight,
            ) {
                self.init_flight_dom(&dlg);
            }

            // Pet Garden modal
            if let Some(dlg) = self.ensure_dialog(
                &dialogs,
                "yejian_pet_dialog",
                "yejian_pet_title",
                A11yAction::Pet(PetControl::Escape),
            ) {
                let _ = self.ensure_el(&dlg, "h2", "yejian_pet_title", Some("a11y-sr"));
                let _ = self.ensure_button(
                    &dlg,
                    "yejian_pet_close",
                    A11yAction::Pet(PetControl::Toggle),
                );
                if let Some(alert) = self.ensure_alert(&dlg, "yejian_pet_save_alert") {
                    let _ = alert.set_attribute("class", "a11y-sr");
                    set_hidden(&alert, true);
                }
                if let Some(reply) = self.ensure_el(&dlg, "div", "yejian_pet_reply", Some("a11y-sr"))
                {
                    let _ = reply.set_attribute("role", "status");
                    let _ = reply.set_attribute("aria-live", "polite");
                    let _ = reply.set_attribute("aria-atomic", "true");
                }
                if let Some(stage_tb) =
                    self.ensure_el(&dlg, "div", "yejian_pet_stage_controls", None)
                {
                    let _ = stage_tb.set_attribute("role", "toolbar");
                    for (id, ctrl) in [
                        ("yejian_pet_turn_left", PetControl::StageTurnLeft),
                        ("yejian_pet_face_forward", PetControl::StageFaceForward),
                        ("yejian_pet_turn_right", PetControl::StageTurnRight),
                        ("yejian_pet_zoom_out", PetControl::StageZoomOut),
                        ("yejian_pet_zoom_reset", PetControl::StageZoomReset),
                        ("yejian_pet_zoom_in", PetControl::StageZoomIn),
                    ] {
                        let _ = self.ensure_button(&stage_tb, id, A11yAction::Pet(ctrl));
                    }
                }

                // Adoption view (when no pet is adopted yet)
                if let Some(adopt) = self.ensure_el(&dlg, "div", "yejian_pet_adopt_section", None) {
                    if let Some(group) =
                        self.ensure_el(&adopt, "div", "yejian_pet_adopt_species", None)
                    {
                        let _ = group.set_attribute("role", "radiogroup");
                        let mut roving = Vec::with_capacity(Kind::ALL.len());
                        for (i, kind) in Kind::ALL.into_iter().enumerate() {
                            let id = format!("yejian_pet_adopt_kind_{i}");
                            let action = A11yAction::Pet(PetControl::SelectKind(kind));
                            if let Some(btn) = self.ensure_button(&group, &id, action.clone()) {
                                let _ = btn.set_attribute("role", "radio");
                            }
                            roving.push((id, action));
                        }
                        self.attach_roving_keydown(&group, roving);
                    }
                    if let Some(input) =
                        self.ensure_text_input(&adopt, "yejian_pet_adopt_name", "text")
                    {
                        let _ = input.set_attribute("maxlength", "12");
                        let inbox = self.inbox.clone();
                        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
                            move |ev: web_sys::KeyboardEvent| {
                                if !ev.is_composing() && ev.key() == "Enter"
                                    && let Some(target) = ev.target()
                                    && let Ok(inp) = wasm_bindgen::JsCast::dyn_into::<
                                        web_sys::HtmlInputElement,
                                    >(target)
                                {
                                    ev.prevent_default();
                                    inbox.push(A11yAction::Pet(PetControl::AdoptWithName(
                                        inp.value(),
                                    )));
                                }
                            },
                        );
                        let _ = input.add_event_listener_with_callback(
                            "keydown",
                            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                        );
                        cb.forget();
                    }
                    if self.el("yejian_pet_adopt_submit").is_none()
                        && let Ok(btn) = self.document.create_element("button")
                    {
                        let _ = btn.set_attribute("id", "yejian_pet_adopt_submit");
                        let _ = btn.set_attribute("type", "button");
                        let _ = btn.set_attribute("class", "a11y-sr");
                        let doc = self.document.clone();
                        let inbox = self.inbox.clone();
                        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                            move |_| {
                                let name = doc
                                    .get_element_by_id("yejian_pet_adopt_name")
                                    .and_then(|el| {
                                        wasm_bindgen::JsCast::dyn_into::<
                                            web_sys::HtmlInputElement,
                                        >(el)
                                        .ok()
                                    })
                                    .map(|inp| inp.value())
                                    .unwrap_or_default();
                                inbox.push(A11yAction::Pet(PetControl::AdoptWithName(name)));
                            },
                        );
                        let _ = btn.add_event_listener_with_callback(
                            "click",
                            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                        );
                        cb.forget();
                        let _ = adopt.append_child(&btn);
                    }
                }

                // Active mini-game view (replaces tabs while a game is running)
                if let Some(game_view) = self.ensure_el(&dlg, "div", "yejian_pet_game_view", None) {
                    set_hidden(&game_view, true);
                    let _ = self.ensure_el(&game_view, "h3", "yejian_pet_game_title", Some("a11y-sr"));
                    if let Some(status) =
                        self.ensure_el(&game_view, "div", "yejian_pet_game_status", Some("a11y-sr"))
                    {
                        let _ = status.set_attribute("role", "status");
                        let _ = status.set_attribute("aria-live", "polite");
                        let _ = status.set_attribute("aria-atomic", "true");
                    }
                    if let Some(grid) =
                        self.ensure_el(&game_view, "div", "yejian_pet_memory_grid", None)
                    {
                        for i in 0..16 {
                            let _ = self.ensure_button(
                                &grid,
                                &format!("yejian_pet_memory_card_{i}"),
                                A11yAction::Pet(PetControl::FlipMemoryCard(i)),
                            );
                        }
                    }
                    if let Some(catch) =
                        self.ensure_el(&game_view, "div", "yejian_pet_catch_controls", None)
                    {
                        let _ = self.ensure_button(
                            &catch,
                            "yejian_pet_catch_left",
                            A11yAction::Pet(PetControl::CatchMoveLeft),
                        );
                        let _ = self.ensure_button(
                            &catch,
                            "yejian_pet_catch_right",
                            A11yAction::Pet(PetControl::CatchMoveRight),
                        );
                        let inbox = self.inbox.clone();
                        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
                            move |ev: web_sys::KeyboardEvent| {
                                if ev.alt_key() || ev.ctrl_key() || ev.meta_key() {
                                    return;
                                }
                                match ev.key().as_str() {
                                    "ArrowLeft" | "a" | "A" => {
                                        ev.prevent_default();
                                        inbox.push(A11yAction::Pet(PetControl::CatchMoveLeft));
                                    }
                                    "ArrowRight" | "d" | "D" => {
                                        ev.prevent_default();
                                        inbox.push(A11yAction::Pet(PetControl::CatchMoveRight));
                                    }
                                    _ => {}
                                }
                            },
                        );
                        let _ = catch.add_event_listener_with_callback(
                            "keydown",
                            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                        );
                        cb.forget();
                    }
                    let _ = self.ensure_el(&game_view, "p", "yejian_pet_game_prize", Some("a11y-sr"));
                    let _ = self.ensure_button(
                        &game_view,
                        "yejian_pet_game_again",
                        A11yAction::Pet(PetControl::PlayAgain),
                    );
                    let _ = self.ensure_button(
                        &game_view,
                        "yejian_pet_game_back",
                        A11yAction::Pet(PetControl::LeaveGame),
                    );
                }

                // Adopted pet tabbed view
                if let Some(tabs_box) =
                    self.ensure_el(&dlg, "div", "yejian_pet_tabs_container", None)
                {
                    let _ = self.ensure_el(&tabs_box, "p", "yejian_pet_stats", Some("a11y-sr"));
                    if let Some(tablist) =
                        self.ensure_el(&tabs_box, "div", "yejian_pet_tablist", None)
                    {
                        let _ = tablist.set_attribute("role", "tablist");
                        let mut roving = Vec::with_capacity(A11yGardenTab::ALL.len());
                        for tab in A11yGardenTab::ALL {
                            let id = tab.tab_id();
                            let action = A11yAction::Pet(PetControl::SelectTab(tab));
                            if let Some(btn) = self.ensure_button(&tablist, id, action.clone()) {
                                let _ = btn.set_attribute("role", "tab");
                                let _ = btn.set_attribute("aria-controls", tab.panel_id());
                            }
                            roving.push((id.to_string(), action));
                        }
                        self.attach_roving_keydown(&tablist, roving);
                    }

                    if let Some(row) = self.ensure_el(&tabs_box, "div", "yejian_pet_preview", None) {
                        let _ = self.ensure_el(&row, "p", "yejian_pet_price", Some("a11y-sr"));
                        let _ = self.ensure_button(&row, "yejian_pet_buy", A11yAction::Pet(PetControl::ConfirmPurchase));
                        let _ = self.ensure_button(&row, "yejian_pet_cancel", A11yAction::Pet(PetControl::CancelPurchase));
                    }

                    // Tabpanel 0: Care
                    if let Some(care) = self.ensure_el(
                        &tabs_box,
                        "div",
                        A11yGardenTab::Care.panel_id(),
                        None,
                    ) {
                        let _ = care.set_attribute("role", "tabpanel");
                        let _ = care.set_attribute("aria-labelledby", A11yGardenTab::Care.tab_id());
                        use yejian_core::pet::Snack;
                        for (id, action) in [
                            ("yejian_pet_pat", Action::Pat),
                            ("yejian_pet_cookie", Action::Feed(Snack::Cookie)),
                            ("yejian_pet_jelly", Action::Feed(Snack::Jelly)),
                            ("yejian_pet_candy", Action::Feed(Snack::Candy)),
                            ("yejian_pet_cake", Action::Feed(Snack::Cake)),
                            ("yejian_pet_cocoa", Action::Feed(Snack::Cocoa)),
                            ("yejian_pet_star", Action::Feed(Snack::Star)),
                            ("yejian_pet_play", Action::Play),
                            ("yejian_pet_sleep", Action::Sleep),
                            ("yejian_pet_wake", Action::Wake),
                        ] {
                            let _ = self.ensure_button(
                                &care,
                                id,
                                A11yAction::Pet(PetControl::Care(action)),
                            );
                        }
                        for i in 0..3 {
                            let _ = self.ensure_button(
                                &care,
                                &format!("yejian_pet_wish_{i}"),
                                A11yAction::Pet(PetControl::Collect(i)),
                            );
                        }
                    }

                    // Tabpanel 1: Dress up
                    if let Some(dress) = self.ensure_el(
                        &tabs_box,
                        "div",
                        A11yGardenTab::DressUp.panel_id(),
                        None,
                    ) {
                        let _ = dress.set_attribute("role", "tabpanel");
                        let _ =
                            dress.set_attribute("aria-labelledby", A11yGardenTab::DressUp.tab_id());
                        for (i, outfit) in Outfit::ALL.into_iter().enumerate() {
                            let _ = self.ensure_button(
                                &dress,
                                &format!("yejian_pet_wear_{i}"),
                                A11yAction::Pet(PetControl::Wear(outfit)),
                            );
                        }
                        if let Some(group) =
                            self.ensure_el(&dress, "div", "yejian_pet_dress_species", None)
                        {
                            let _ = group.set_attribute("role", "radiogroup");
                            let mut roving = Vec::with_capacity(Kind::ALL.len());
                            for (i, kind) in Kind::ALL.into_iter().enumerate() {
                                let id = format!("yejian_pet_dress_kind_{i}");
                                let action = A11yAction::Pet(PetControl::SelectKind(kind));
                                if let Some(btn) = self.ensure_button(&group, &id, action.clone()) {
                                    let _ = btn.set_attribute("role", "radio");
                                }
                                roving.push((id, action));
                            }
                            self.attach_roving_keydown(&group, roving);
                        }
                    }

                    // Tabpanel 2: Garden (Decor)
                    if let Some(garden_panel) = self.ensure_el(
                        &tabs_box,
                        "div",
                        A11yGardenTab::Garden.panel_id(),
                        None,
                    ) {
                        let _ = garden_panel.set_attribute("role", "tabpanel");
                        let _ = garden_panel
                            .set_attribute("aria-labelledby", A11yGardenTab::Garden.tab_id());
                        for (i, decor) in Decor::ALL.into_iter().enumerate() {
                            let _ = self.ensure_button(
                                &garden_panel,
                                &format!("yejian_pet_decor_{i}"),
                                A11yAction::Pet(PetControl::Decorate(decor)),
                            );
                        }
                    }

                    // Tabpanel 3: Games
                    if let Some(games_panel) = self.ensure_el(
                        &tabs_box,
                        "div",
                        A11yGardenTab::Games.panel_id(),
                        None,
                    ) {
                        let _ = games_panel.set_attribute("role", "tabpanel");
                        let _ = games_panel
                            .set_attribute("aria-labelledby", A11yGardenTab::Games.tab_id());
                        let _ = self.ensure_el(
                            &games_panel,
                            "p",
                            "yejian_pet_game_catch_info",
                            Some("a11y-sr"),
                        );
                        let _ = self.ensure_button(
                            &games_panel,
                            "yejian_pet_start_catch",
                            A11yAction::Pet(PetControl::StartGame(Game::Catch)),
                        );
                        let _ = self.ensure_el(
                            &games_panel,
                            "p",
                            "yejian_pet_game_memory_info",
                            Some("a11y-sr"),
                        );
                        let _ = self.ensure_button(
                            &games_panel,
                            "yejian_pet_start_memory",
                            A11yAction::Pet(PetControl::StartGame(Game::Memory)),
                        );
                        let _ = self.ensure_el(
                            &games_panel,
                            "p",
                            "yejian_pet_games_total",
                            Some("a11y-sr"),
                        );
                    }

                    // Tabpanel 4: Badges
                    if let Some(badges_panel) = self.ensure_el(
                        &tabs_box,
                        "div",
                        A11yGardenTab::Badges.panel_id(),
                        None,
                    ) {
                        let _ = badges_panel.set_attribute("role", "tabpanel");
                        let _ = badges_panel
                            .set_attribute("aria-labelledby", A11yGardenTab::Badges.tab_id());
                        let _ = self.ensure_el(
                            &badges_panel,
                            "p",
                            "yejian_pet_badges_summary",
                            Some("a11y-sr"),
                        );
                        if let Some(list) = self.ensure_el(
                            &badges_panel,
                            "ul",
                            "yejian_pet_badges_list",
                            Some("a11y-sr"),
                        ) {
                            for i in 0..yejian_core::pet::Badge::ALL.len() {
                                let _ = self.ensure_el(
                                    &list,
                                    "li",
                                    &format!("yejian_pet_badge_{i}"),
                                    Some("a11y-sr"),
                                );
                            }
                        }
                    }

                    // Tabpanel 5: Settings
                    if let Some(settings_panel) = self.ensure_el(
                        &tabs_box,
                        "div",
                        A11yGardenTab::Settings.panel_id(),
                        None,
                    ) {
                        let _ = settings_panel.set_attribute("role", "tabpanel");
                        let _ = settings_panel
                            .set_attribute("aria-labelledby", A11yGardenTab::Settings.tab_id());
                        if let Some(input) =
                            self.ensure_text_input(&settings_panel, "yejian_pet_rename_input", "text")
                        {
                            let _ = input.set_attribute("maxlength", "12");
                            let inbox = self.inbox.clone();
                            let cb =
                                wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
                                    move |ev: web_sys::KeyboardEvent| {
                                        if !ev.is_composing() && ev.key() == "Enter"
                                            && let Some(target) = ev.target()
                                            && let Ok(inp) = wasm_bindgen::JsCast::dyn_into::<
                                                web_sys::HtmlInputElement,
                                            >(target)
                                        {
                                            ev.prevent_default();
                                            inbox.push(A11yAction::Pet(PetControl::Rename(
                                                inp.value(),
                                            )));
                                        }
                                    },
                                );
                            let _ = input.add_event_listener_with_callback(
                                "keydown",
                                wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                            );
                            cb.forget();
                        }
                        if self.el("yejian_pet_rename_submit").is_none()
                            && let Ok(btn) = self.document.create_element("button")
                        {
                            let _ = btn.set_attribute("id", "yejian_pet_rename_submit");
                            let _ = btn.set_attribute("type", "button");
                            let _ = btn.set_attribute("class", "a11y-sr");
                            let doc = self.document.clone();
                            let inbox = self.inbox.clone();
                            let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                                move |_| {
                                    let name = doc
                                        .get_element_by_id("yejian_pet_rename_input")
                                        .and_then(|el| {
                                            wasm_bindgen::JsCast::dyn_into::<
                                                web_sys::HtmlInputElement,
                                            >(el)
                                            .ok()
                                        })
                                        .map(|inp| inp.value())
                                        .unwrap_or_default();
                                    inbox.push(A11yAction::Pet(PetControl::Rename(name)));
                                },
                            );
                            let _ = btn.add_event_listener_with_callback(
                                "click",
                                wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                            );
                            cb.forget();
                            let _ = settings_panel.append_child(&btn);
                        }
                        let _ = self.ensure_switch(&settings_panel, "yejian_pet_buddy", |v| {
                            A11yAction::Pet(PetControl::Buddy(v))
                        });
                        let _ = self.ensure_button(
                            &settings_panel,
                            "yejian_pet_hide_today",
                            A11yAction::Pet(PetControl::HideBuddyToday),
                        );
                        let _ = self.ensure_button(
                            &settings_panel,
                            "yejian_pet_restore_today",
                            A11yAction::Pet(PetControl::RestoreBuddyToday),
                        );
                        if let Some(size_group) = self.ensure_el(
                            &settings_panel,
                            "div",
                            "yejian_pet_buddy_size_group",
                            None,
                        ) {
                            for (id, _, _, action) in buddy_controls() {
                                let _ = self.ensure_button(&size_group, id, A11yAction::Pet(action));
                            }
                            let _ = self.ensure_button(
                                &size_group,
                                "yejian_pet_buddy_shrink",
                                A11yAction::Pet(PetControl::StepBuddyScale(-10)),
                            );
                            let _ = self.ensure_range(
                                &size_group,
                                "yejian_pet_buddy_scale",
                                60,
                                400,
                                10,
                                |v| A11yAction::Pet(PetControl::SetBuddyScale(v)),
                            );
                            let _ = self.ensure_button(
                                &size_group,
                                "yejian_pet_buddy_enlarge",
                                A11yAction::Pet(PetControl::StepBuddyScale(10)),
                            );
                            let _ = self.ensure_button(
                                &size_group,
                                "yejian_pet_buddy_reset",
                                A11yAction::Pet(PetControl::ResetBuddy),
                            );
                        }
                        let _ = self.ensure_switch(&settings_panel, "yejian_pet_still", |v| {
                            A11yAction::Pet(PetControl::ReduceMotion(v))
                        });
                        let _ = self.ensure_el(
                            &settings_panel,
                            "p",
                            "yejian_pet_counts",
                            Some("a11y-sr"),
                        );
                        let _ = self.ensure_button(
                            &settings_panel,
                            "yejian_pet_export_glb",
                            A11yAction::Pet(PetControl::ExportModel),
                        );
                        let _ = self.ensure_button(
                            &settings_panel,
                            "yejian_pet_reset_request",
                            A11yAction::Pet(PetControl::RequestReset),
                        );
                        if let Some(confirm_group) = self.ensure_el(
                            &settings_panel,
                            "div",
                            "yejian_pet_reset_confirm_group",
                            None,
                        ) {
                            let _ = self.ensure_el(
                                &confirm_group,
                                "p",
                                "yejian_pet_reset_warn",
                                Some("a11y-sr"),
                            );
                            let _ = self.ensure_button(
                                &confirm_group,
                                "yejian_pet_reset_confirm",
                                A11yAction::Pet(PetControl::ConfirmReset),
                            );
                            let _ = self.ensure_button(
                                &confirm_group,
                                "yejian_pet_reset_cancel",
                                A11yAction::Pet(PetControl::CancelReset),
                            );
                        }
                    }
                }
            }
        }
    }

    fn sync_lang(&self, lang: Lang) {
        let code = crate::platform::html_lang_tag(lang);
        if let Some(root) = self.document.document_element() {
            let _ = root.set_attribute("lang", code);
        }
        if let Some(h) = self.el("yejian_a11y_header") {
            let _ = h.set_attribute("aria-label", pick(lang, "页间 PDF 工具栏", "Yejian PDF toolbar"));
        }
        if let Some(n) = self.el("yejian_a11y_nav") {
            let _ = n.set_attribute("aria-label", pick(lang, "阅读导航", "Navigator"));
        }
        if let Some(s) = self.el("yejian_a11y_search") {
            let _ = s.set_attribute("aria-label", pick(lang, "全文搜索", "Search full text"));
        }
        if let Some(m) = self.el("yejian_a11y_main") {
            let _ = m.set_attribute("aria-label", pick(lang, "阅读区域", "Reading area"));
        }
        if let Some(d) = self.el("yejian_a11y_drawer") {
            let _ = d.set_attribute("aria-label", pick(lang, "阅读外观", "Reading appearance"));
        }
        if let Some(tb) = self.el("yejian_a11y_ink_toolbar") {
            let _ = tb.set_attribute("aria-label", pick(lang, "手写工具栏", "Handwriting toolbar"));
        }
    }

    fn sync_header(&self, s: &A11ySnapshot) {
        let l = s.lang;
        if let Some(btn) = self.el("yejian_a11y_brand_toggle") {
            let label = if s.brand_collapsed {
                pick(l, "展开品牌条", "Show the brand bar")
            } else {
                pick(l, "收起品牌条", "Fold the brand bar")
            };
            btn.set_text_content(Some(label));
            let _ = btn.set_attribute("aria-pressed", bool_str(!s.brand_collapsed));
        }
        if let Some(meta) = self.el("yejian_a11y_doc_meta") {
            if s.has_doc {
                let text = match l {
                    Lang::Zh => format!("{}，共 {} 页", s.doc_name, s.page_count),
                    Lang::En => format!("{}, {} pages", s.doc_name, s.page_count),
                };
                meta.set_text_content(Some(&text));
                set_hidden(&meta, false);
            } else {
                meta.set_text_content(Some(""));
                set_hidden(&meta, true);
            }
        }
        if let Some(btn) = self.el("yejian_a11y_nav_btn") {
            btn.set_text_content(Some(pick(l, "目录与书签导航", "Outline and bookmarks navigator")));
            let _ = btn.set_attribute("aria-expanded", bool_str(s.nav_drawer_open));
            set_hidden(&btn, !s.has_doc);
        }
        if let Some(btn) = self.el("yejian_a11y_search_btn") {
            btn.set_text_content(Some(pick(l, "全文搜索", "Search full text")));
            let _ = btn.set_attribute("aria-expanded", bool_str(s.has_doc && s.search_open));
            set_hidden(&btn, !s.has_doc);
        }
        if let Some(btn) = self.el("yejian_a11y_bookmark_btn") {
            let label = if s.current_page_bookmarked {
                pick(l, "取消当前页书签", "Remove bookmark on this page")
            } else {
                pick(l, "收藏当前页书签", "Bookmark this page")
            };
            btn.set_text_content(Some(label));
            let _ = btn.set_attribute("aria-pressed", bool_str(s.current_page_bookmarked));
            set_hidden(&btn, !s.has_doc);
        }
        if let Some(btn) = self.el("yejian_a11y_print_btn") {
            btn.set_text_content(Some(pick(l, "打印文档", "Print document")));
            set_hidden(&btn, !s.has_doc);
        }
        if let Some(btn) = self.el("yejian_a11y_open_btn") {
            btn.set_text_content(Some(pick(l, "打开文件", "Open file")));
        }
        if let Some(btn) = self.el("yejian_a11y_close_doc") {
            btn.set_text_content(Some(pick(l, "关闭文档", "Close document")));
            set_hidden(&btn, !s.has_doc);
        }
        if let Some(btn) = self.el("yejian_a11y_flight_btn") {
            let label = if s.flight_flying {
                pick(l, "专注飞行中：查看航图", "Focus Flight airborne: view map")
            } else {
                pick(
                    l,
                    "专注飞行：登机牌与护照",
                    "Focus Flight: boarding pass & passport",
                )
            };
            btn.set_text_content(Some(label));
            let _ = btn.set_attribute("aria-pressed", bool_str(s.flight_open || s.flight_flying));
        }
        if let Some(btn) = self.el("yejian_a11y_drawer_btn") {
            btn.set_text_content(Some(pick(l, "阅读外观", "Reading appearance")));
            let _ = btn.set_attribute("aria-expanded", bool_str(s.drawer_open));
        }
    }

    fn sync_nav_drawer(
        &self,
        s: &A11ySnapshot,
        prev_nav_open: Option<bool>,
        from_overlay: bool,
    ) {
        let l = s.lang;
        let nav_open = s.has_doc && s.nav_drawer_open;
        if let Some(nav) = self.el("yejian_a11y_nav") {
            set_hidden(&nav, !nav_open);
        }
        if let Some(h2) = self.el("yejian_a11y_nav_h2") {
            h2.set_text_content(Some(pick(l, "阅读导航", "Navigator")));
        }
        if let Some(btn) = self.el("yejian_a11y_nav_close") {
            btn.set_text_content(Some(pick(l, "关闭导航", "Close navigator")));
        }
        if let Some(tabs) = self.el("yejian_a11y_nav_tabs") {
            let _ = tabs.set_attribute("aria-label", pick(l, "导航分类", "Navigator sections"));
        }
        let tab_specs = [
            ("yejian_a11y_nav_tab_outline", A11yNavTab::Outline, "目录", "Outline"),
            ("yejian_a11y_nav_tab_bookmarks", A11yNavTab::Bookmarks, "书签", "Bookmarks"),
        ];
        let active_tab_idx = tab_specs
            .iter()
            .position(|(_, tab, _, _)| *tab == s.nav_tab)
            .unwrap_or(0);
        for (idx, (id, tab, zh, en)) in tab_specs.iter().enumerate() {
            if let Some(btn) = self.el(id) {
                btn.set_text_content(Some(pick(l, zh, en)));
                let _ = btn.set_attribute("aria-selected", bool_str(s.nav_tab == *tab));
                let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_tab_idx));
            }
        }

        if let Some(outline_panel) = self.el("yejian_a11y_nav_panel_outline") {
            set_hidden(&outline_panel, s.nav_tab != A11yNavTab::Outline);
        }
        if let Some(empty) = self.el("yejian_a11y_outline_empty") {
            set_hidden(&empty, s.nav.has_outline);
        }
        if let Some(note) = self.el("yejian_a11y_outline_empty_note") {
            note.set_text_content(Some(pick(
                l,
                "此文档没有内嵌目录。按 ⌘D / Ctrl+D 收藏当前页，在书签中快速返回。",
                "No embedded outline. Press ⌘D / Ctrl+D to bookmark pages for quick return.",
            )));
        }
        if let Some(btn) = self.el("yejian_a11y_outline_to_bookmarks") {
            btn.set_text_content(Some(pick(l, "查看书签", "View bookmarks")));
        }
        if let Some(list) = self.el("yejian_a11y_outline_list") {
            set_hidden(&list, !s.nav.has_outline);
            self.reconcile_outline_list(&list, &s.nav.outline_items, l);
        }

        if let Some(bm_panel) = self.el("yejian_a11y_nav_panel_bookmarks") {
            set_hidden(&bm_panel, s.nav_tab != A11yNavTab::Bookmarks);
        }
        if let Some(btn) = self.el("yejian_a11y_nav_toggle_bookmark") {
            let label = if s.current_page_bookmarked {
                pick(l, "已收藏本页", "Bookmarked")
            } else {
                pick(l, "收藏当前页", "Bookmark page")
            };
            btn.set_text_content(Some(label));
            let _ = btn.set_attribute("aria-pressed", bool_str(s.current_page_bookmarked));
        }
        if let Some(count_el) = self.el("yejian_a11y_bookmarks_count") {
            let count_text = match l {
                Lang::Zh => format!("共 {} 条书签", s.nav.bookmarks.len()),
                Lang::En => format!("{} saved", s.nav.bookmarks.len()),
            };
            if count_el.text_content().as_deref() != Some(count_text.as_str()) {
                count_el.set_text_content(Some(&count_text));
            }
        }
        if let Some(empty_el) = self.el("yejian_a11y_bookmarks_empty") {
            empty_el.set_text_content(Some(pick(
                l,
                "还没有书签。点击上方按钮或按 ⌘D / Ctrl+D 收藏页面。",
                "No bookmarks yet. Tap above or press ⌘D / Ctrl+D to save a page.",
            )));
            set_hidden(&empty_el, !s.nav.bookmarks.is_empty());
        }
        if let Some(list) = self.el("yejian_a11y_bookmarks_list") {
            set_hidden(&list, s.nav.bookmarks.is_empty());
            self.reconcile_bookmarks_list(&list, &s.nav.bookmarks, l);
        }

        self.apply_panel_focus_transition(
            from_overlay,
            prev_nav_open,
            nav_open,
            nav_tab_element_id(s.nav_tab),
            Some("yejian_a11y_nav_close"),
            "yejian_a11y_nav_btn",
        );
    }

    fn reconcile_outline_list(
        &self,
        container: &web_sys::Element,
        items: &[OutlineItemSnapshot],
        lang: Lang,
    ) {
        let mut existing = std::collections::HashMap::new();
        let mut child = container.first_element_child();
        while let Some(el) = child {
            let next = el.next_element_sibling();
            if let Some(key) = el.get_attribute("data-key")
                && items.iter().any(|item| item.path == key)
            {
                existing.insert(key, el);
            } else {
                let _ = container.remove_child(&el);
            }
            child = next;
        }

        let mut cursor = container.first_element_child();
        for item in items {
            let row = match existing.remove(&item.path) {
                Some(el) => el,
                None => {
                    let Ok(row) = self.document.create_element("div") else {
                        continue;
                    };
                    let _ = row.set_attribute("role", "listitem");
                    let _ = row.set_attribute("data-key", &item.path);

                    if let Ok(jump_btn) = self.document.create_element("button") {
                        let _ = jump_btn.set_attribute("type", "button");
                        let _ = jump_btn.set_attribute("class", "a11y-sr");
                        let _ = jump_btn.set_attribute("data-role", "jump");
                        let inbox = self.inbox.clone();
                        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                            move |ev: web_sys::Event| {
                                if let Some(target) = ev.current_target()
                                    && let Ok(el) =
                                        wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(target)
                                    && let Some(page_str) = el.get_attribute("data-page")
                                    && let Ok(page) = page_str.parse::<u32>()
                                {
                                    inbox.push(A11yAction::JumpToPage(page));
                                }
                            },
                        );
                        let _ = jump_btn.add_event_listener_with_callback(
                            "click",
                            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                        );
                        cb.forget();
                        let _ = row.append_child(&jump_btn);
                    }

                    if let Ok(toggle_btn) = self.document.create_element("button") {
                        let _ = toggle_btn.set_attribute("type", "button");
                        let _ = toggle_btn.set_attribute("class", "a11y-sr");
                        let _ = toggle_btn.set_attribute("data-role", "toggle");
                        let inbox = self.inbox.clone();
                        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                            move |ev: web_sys::Event| {
                                if let Some(target) = ev.current_target()
                                    && let Ok(el) =
                                        wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(target)
                                    && let Some(path) = el.get_attribute("data-path")
                                {
                                    inbox.push(A11yAction::ToggleOutlineExpanded(path));
                                }
                            },
                        );
                        let _ = toggle_btn.add_event_listener_with_callback(
                            "click",
                            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                        );
                        cb.forget();
                        let _ = row.append_child(&toggle_btn);
                    }

                    row
                }
            };

            if let Some(jump_btn) = row.first_element_child() {
                let jump_label = format_outline_jump_label(item, lang);
                if jump_btn.text_content().as_deref() != Some(jump_label.as_str()) {
                    jump_btn.set_text_content(Some(&jump_label));
                }
                if let Some(page) = item.page {
                    let _ = jump_btn.set_attribute("data-page", &page.to_string());
                    set_disabled(&jump_btn, false);
                } else {
                    let _ = jump_btn.remove_attribute("data-page");
                    set_disabled(&jump_btn, true);
                }
                if item.is_current {
                    let _ = jump_btn.set_attribute("aria-current", "location");
                } else {
                    let _ = jump_btn.remove_attribute("aria-current");
                }

                if let Some(toggle_btn) = jump_btn.next_element_sibling() {
                    set_hidden(&toggle_btn, !item.has_children);
                    if item.has_children {
                        let _ = toggle_btn.set_attribute("data-path", &item.path);
                        let _ = toggle_btn.set_attribute("aria-expanded", bool_str(item.expanded));
                        let toggle_label = format_outline_toggle_label(item, lang);
                        if toggle_btn.text_content().as_deref() != Some(toggle_label.as_str()) {
                            toggle_btn.set_text_content(Some(&toggle_label));
                        }
                    }
                }
            }

            if cursor.as_ref() == Some(&row) {
                cursor = row.next_element_sibling();
            } else {
                let _ = container
                    .insert_before(&row, cursor.as_ref().map(AsRef::<web_sys::Node>::as_ref));
            }
        }
    }

    fn reconcile_bookmarks_list(
        &self,
        container: &web_sys::Element,
        bookmarks: &[BookmarkItemSnapshot],
        lang: Lang,
    ) {
        let mut existing = std::collections::HashMap::new();
        let mut child = container.first_element_child();
        while let Some(el) = child {
            let next = el.next_element_sibling();
            if let Some(key) = el.get_attribute("data-key")
                && bookmarks.iter().any(|bm| bm.id == key)
            {
                existing.insert(key, el);
            } else {
                let _ = container.remove_child(&el);
            }
            child = next;
        }

        let mut cursor = container.first_element_child();
        for bm in bookmarks {
            let row = match existing.remove(&bm.id) {
                Some(el) => el,
                None => {
                    let Ok(row) = self.document.create_element("div") else {
                        continue;
                    };
                    let _ = row.set_attribute("role", "listitem");
                    let _ = row.set_attribute("data-key", &bm.id);

                    if let Ok(jump_btn) = self.document.create_element("button") {
                        let _ = jump_btn.set_attribute("type", "button");
                        let _ = jump_btn.set_attribute("class", "a11y-sr");
                        let _ = jump_btn.set_attribute("data-role", "jump");
                        let inbox = self.inbox.clone();
                        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                            move |ev: web_sys::Event| {
                                if let Some(target) = ev.current_target()
                                    && let Ok(el) =
                                        wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(target)
                                    && let Some(page_str) = el.get_attribute("data-page")
                                    && let Ok(page) = page_str.parse::<u32>()
                                {
                                    inbox.push(A11yAction::JumpToPage(page));
                                }
                            },
                        );
                        let _ = jump_btn.add_event_listener_with_callback(
                            "click",
                            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                        );
                        cb.forget();
                        let _ = row.append_child(&jump_btn);
                    }

                    if let Ok(rename_input) = self.document.create_element("input") {
                        let _ = rename_input.set_attribute("type", "text");
                        let _ = rename_input.set_attribute("class", "a11y-sr");
                        let _ = rename_input.set_attribute("data-role", "rename-input");
                        let _ = rename_input.set_attribute("autocomplete", "off");
                        let inbox = self.inbox.clone();
                        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
                            move |ev: web_sys::KeyboardEvent| {
                                if ev.key() == "Enter"
                                    && let Some(target) = ev.current_target()
                                    && let Ok(inp) = wasm_bindgen::JsCast::dyn_into::<
                                        web_sys::HtmlInputElement,
                                    >(target)
                                    && let Some(bm_id) = inp.get_attribute("data-bookmark-id")
                                {
                                    ev.prevent_default();
                                    inbox.push(A11yAction::RenameBookmark {
                                        id: bm_id,
                                        title: inp.value(),
                                    });
                                }
                            },
                        );
                        let _ = rename_input.add_event_listener_with_callback(
                            "keydown",
                            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                        );
                        cb.forget();
                        let _ = row.append_child(&rename_input);
                    }

                    if let Ok(rename_btn) = self.document.create_element("button") {
                        let _ = rename_btn.set_attribute("type", "button");
                        let _ = rename_btn.set_attribute("class", "a11y-sr");
                        let _ = rename_btn.set_attribute("data-role", "rename-save");
                        let inbox = self.inbox.clone();
                        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                            move |ev: web_sys::Event| {
                                if let Some(target) = ev.current_target()
                                    && let Ok(el) =
                                        wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(target)
                                    && let Some(bm_id) = el.get_attribute("data-bookmark-id")
                                    && let Some(prev) = el.previous_element_sibling()
                                    && let Ok(inp) = wasm_bindgen::JsCast::dyn_into::<
                                        web_sys::HtmlInputElement,
                                    >(prev)
                                {
                                    inbox.push(A11yAction::RenameBookmark {
                                        id: bm_id,
                                        title: inp.value(),
                                    });
                                }
                            },
                        );
                        let _ = rename_btn.add_event_listener_with_callback(
                            "click",
                            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                        );
                        cb.forget();
                        let _ = row.append_child(&rename_btn);
                    }

                    if let Ok(del_btn) = self.document.create_element("button") {
                        let _ = del_btn.set_attribute("type", "button");
                        let _ = del_btn.set_attribute("class", "a11y-sr");
                        let _ = del_btn.set_attribute("data-role", "delete");
                        let inbox = self.inbox.clone();
                        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                            move |ev: web_sys::Event| {
                                if let Some(target) = ev.current_target()
                                    && let Ok(el) =
                                        wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(target)
                                    && let Some(bm_id) = el.get_attribute("data-bookmark-id")
                                {
                                    inbox.push(A11yAction::RemoveBookmark(bm_id));
                                }
                            },
                        );
                        let _ = del_btn.add_event_listener_with_callback(
                            "click",
                            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                        );
                        cb.forget();
                        let _ = row.append_child(&del_btn);
                    }

                    row
                }
            };

            if let Some(jump_btn) = row.first_element_child() {
                let jump_label = format_bookmark_jump_label(bm, lang);
                if jump_btn.text_content().as_deref() != Some(jump_label.as_str()) {
                    jump_btn.set_text_content(Some(&jump_label));
                }
                let _ = jump_btn.set_attribute("data-page", &bm.page.to_string());
                if bm.is_current {
                    let _ = jump_btn.set_attribute("aria-current", "location");
                } else {
                    let _ = jump_btn.remove_attribute("aria-current");
                }

                if let Some(rename_input) = jump_btn.next_element_sibling() {
                    let input_label = format_bookmark_rename_input_label(bm, lang);
                    let _ = rename_input.set_attribute("aria-label", &input_label);
                    let _ = rename_input.set_attribute("data-bookmark-id", &bm.id);
                    let is_focused = self
                        .document
                        .active_element()
                        .is_some_and(|active| active == rename_input);
                    if !is_focused
                        && let Ok(inp) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(
                            rename_input.clone(),
                        )
                    {
                        let expected = if bookmark_has_custom_title(bm) {
                            bm.title.trim()
                        } else {
                            ""
                        };
                        if inp.value() != expected {
                            inp.set_value(expected);
                        }
                    }

                    if let Some(rename_btn) = rename_input.next_element_sibling() {
                        let rename_label = format_bookmark_rename_button_label(bm, lang);
                        if rename_btn.text_content().as_deref() != Some(rename_label.as_str()) {
                            rename_btn.set_text_content(Some(&rename_label));
                        }
                        let _ = rename_btn.set_attribute("data-bookmark-id", &bm.id);

                        if let Some(del_btn) = rename_btn.next_element_sibling() {
                            let del_label = format_bookmark_delete_label(bm, lang);
                            if del_btn.text_content().as_deref() != Some(del_label.as_str()) {
                                del_btn.set_text_content(Some(&del_label));
                            }
                            let _ = del_btn.set_attribute("data-bookmark-id", &bm.id);
                        }
                    }
                }
            }

            if cursor.as_ref() == Some(&row) {
                cursor = row.next_element_sibling();
            } else {
                let _ = container
                    .insert_before(&row, cursor.as_ref().map(AsRef::<web_sys::Node>::as_ref));
            }
        }
    }

    fn sync_search(
        &self,
        s: &A11ySnapshot,
        prev_search_open: Option<bool>,
        from_overlay: bool,
    ) {
        let l = s.lang;
        let search_open = s.has_doc && s.search_open;
        if let Some(panel) = self.el("yejian_a11y_search") {
            set_hidden(&panel, !search_open);
        }
        if let Some(h2) = self.el("yejian_a11y_search_h2") {
            h2.set_text_content(Some(pick(l, "全文搜索", "Search full text")));
        }
        if let Some(btn) = self.el("yejian_a11y_search_close") {
            btn.set_text_content(Some(pick(l, "关闭搜索", "Close search")));
        }
        if let Some(el) = self.el("yejian_a11y_search_input") {
            let _ = el.set_attribute("aria-label", pick(l, "搜索全文", "Search document"));
            let is_focused = self
                .document
                .active_element()
                .is_some_and(|active| active.id() == "yejian_a11y_search_input");
            if !is_focused
                && let Ok(input) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(el)
                && input.value() != s.search.query
            {
                input.set_value(&s.search.query);
            }
        }
        if let Some(btn) = self.el("yejian_a11y_search_find") {
            btn.set_text_content(Some(pick(l, "查找", "Find")));
            set_disabled(&btn, s.search.query.trim().is_empty());
        }
        if let Some(btn) = self.el("yejian_a11y_search_case") {
            btn.set_text_content(Some(pick(l, "区分大小写 (Aa)", "Match case (Aa)")));
            let _ = btn.set_attribute("aria-pressed", bool_str(s.search.case_sensitive));
        }
        if let Some(btn) = self.el("yejian_a11y_search_regex") {
            btn.set_text_content(Some(pick(l, "正则表达式 (.*)", "Regular expression (.*)")));
            let _ = btn.set_attribute("aria-pressed", bool_str(s.search.regex));
        }
        if let Some(summary_el) = self.el("yejian_a11y_search_summary") {
            let summary = format_search_summary(&s.search, l);
            set_hidden(&summary_el, summary.is_empty());
            if summary_el.text_content().as_deref() != Some(summary.as_str()) {
                summary_el.set_text_content(Some(&summary));
            }
        }
        let has_hits = !s.search.hits.is_empty();
        if let Some(btn) = self.el("yejian_a11y_search_prev") {
            btn.set_text_content(Some(pick(l, "上一处匹配", "Previous match")));
            set_disabled(&btn, !has_hits);
        }
        if let Some(btn) = self.el("yejian_a11y_search_next") {
            btn.set_text_content(Some(pick(l, "下一处匹配", "Next match")));
            set_disabled(&btn, !has_hits);
        }
        if let Some(btn) = self.el("yejian_a11y_search_snippets_toggle") {
            btn.set_text_content(Some(pick(l, "展开或收起匹配列表", "Show or hide matches")));
            let _ = btn.set_attribute("aria-expanded", bool_str(s.search.show_snippets));
            set_hidden(&btn, !has_hits);
        }
        if let Some(err_el) = self.el("yejian_a11y_search_error") {
            if let Some(err) = &s.search.error {
                set_hidden(&err_el, false);
                if err_el.text_content().as_deref() != Some(err.as_str()) {
                    err_el.set_text_content(Some(err));
                }
            } else {
                if err_el.text_content().as_deref() != Some("") {
                    err_el.set_text_content(Some(""));
                }
                set_hidden(&err_el, true);
            }
        }
        if let Some(results) = self.el("yejian_a11y_search_results") {
            let show_list = has_hits && s.search.show_snippets;
            set_hidden(&results, !show_list);
            self.reconcile_search_hits(&results, &s.search, l);
        }

        self.apply_panel_focus_transition(
            from_overlay,
            prev_search_open,
            search_open,
            "yejian_a11y_search_input",
            Some("yejian_a11y_search_close"),
            "yejian_a11y_search_btn",
        );
    }

    fn reconcile_search_hits(
        &self,
        container: &web_sys::Element,
        search: &SearchSnapshot,
        lang: Lang,
    ) {
        let total = search.hits.len();
        let mut existing = std::collections::HashMap::new();
        let mut child = container.first_element_child();
        while let Some(el) = child {
            let next = el.next_element_sibling();
            if let Some(idx) = el
                .get_attribute("data-key")
                .and_then(|v| v.parse::<usize>().ok())
                && idx < total
            {
                existing.insert(idx, el);
            } else {
                let _ = container.remove_child(&el);
            }
            child = next;
        }

        let mut cursor = container.first_element_child();
        for (idx, hit) in search.hits.iter().enumerate() {
            let row = match existing.remove(&idx) {
                Some(el) => el,
                None => {
                    let Ok(row) = self.document.create_element("div") else {
                        continue;
                    };
                    let _ = row.set_attribute("role", "listitem");
                    let _ = row.set_attribute("data-key", &idx.to_string());
                    if let Ok(btn) = self.document.create_element("button") {
                        let _ = btn.set_attribute("id", &format!("yejian_a11y_search_hit_{idx}"));
                        let _ = btn.set_attribute("type", "button");
                        let _ = btn.set_attribute("class", "a11y-sr");
                        let inbox = self.inbox.clone();
                        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                            move |_| {
                                inbox.push(A11yAction::JumpToSearchHit(idx));
                            },
                        );
                        let _ = btn.add_event_listener_with_callback(
                            "click",
                            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                        );
                        cb.forget();
                        let _ = row.append_child(&btn);
                    }
                    row
                }
            };

            if let Some(btn) = row.first_element_child() {
                let label = format_search_hit_label(hit, idx, total, lang);
                if btn.text_content().as_deref() != Some(label.as_str()) {
                    btn.set_text_content(Some(&label));
                }
                if idx == search.active_hit_idx {
                    let _ = btn.set_attribute("aria-current", "true");
                } else {
                    let _ = btn.remove_attribute("aria-current");
                }
            }

            if cursor.as_ref() == Some(&row) {
                cursor = row.next_element_sibling();
            } else {
                let _ = container
                    .insert_before(&row, cursor.as_ref().map(AsRef::<web_sys::Node>::as_ref));
            }
        }
    }

    fn sync_main_controls(&self, s: &A11ySnapshot) {
        let l = s.lang;
        if let Some(welcome) = self.el("yejian_a11y_welcome") {
            set_hidden(&welcome, s.has_doc);
        }
        if let Some(h1) = self.el("yejian_a11y_welcome_h1") {
            h1.set_text_content(Some(pick(
                l,
                "页间 PDF — 把时间还给文字",
                "Yejian PDF — Time for the written word",
            )));
        }
        if let Some(note) = self.el("yejian_a11y_welcome_note") {
            note.set_text_content(Some(pick(
                l,
                "支持 PDF、EPUB、Word、Markdown、图片与漫画。文件只在本机打开，不会上传。iPad 上可通过「分享 → 添加到主屏幕」离线阅读。",
                "Opens PDF, EPUB, Word, Markdown, pictures and comics. Files stay on this device. On iPad, use Share → Add to Home Screen for offline reading.",
            )));
        }
        if let Some(btn) = self.el("yejian_a11y_welcome_open") {
            btn.set_text_content(Some(pick(l, "打开文件", "Open file")));
        }
        if let Some(btn) = self.el("yejian_a11y_welcome_sample") {
            btn.set_text_content(Some(pick(l, "阅读示例", "Sample")));
        }
        if let Some(btn) = self.el("yejian_a11y_welcome_flight") {
            btn.set_text_content(Some(pick(l, "专注飞行", "Focus Flight")));
        }

        if let Some(reader) = self.el("yejian_a11y_reader") {
            set_hidden(&reader, !s.has_doc);
        }
        if let Some(h1) = self.el("yejian_a11y_doc_h1") {
            h1.set_text_content(Some(&s.doc_name));
        }
        if let Some(tb) = self.el("yejian_a11y_reader_controls") {
            let _ = tb.set_attribute("aria-label", pick(l, "阅读控制", "Reading controls"));
        }
        if let Some(btn) = self.el("yejian_a11y_prev_page") {
            btn.set_text_content(Some(pick(l, "上一页", "Previous page")));
            set_disabled(&btn, s.current_page <= 1);
        }
        if let Some(info) = self.el("yejian_a11y_page_info") {
            let text = match l {
                Lang::Zh => format!("第 {} / {} 页", s.current_page, s.page_count),
                Lang::En => format!("Page {} of {}", s.current_page, s.page_count),
            };
            info.set_text_content(Some(&text));
        }
        if let Some(el) = self.el("yejian_a11y_page_jump") {
            let _ = el.set_attribute("aria-label", pick(l, "跳转到页码", "Jump to page"));
            let _ = el.set_attribute("max", &s.page_count.max(1).to_string());
            let is_focused = self
                .document
                .active_element()
                .is_some_and(|active| active.id() == "yejian_a11y_page_jump");
            if !is_focused
                && let Ok(input) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(el)
            {
                let v = s.current_page.to_string();
                if input.value() != v {
                    input.set_value(&v);
                }
            }
        }
        if let Some(btn) = self.el("yejian_a11y_next_page") {
            btn.set_text_content(Some(pick(l, "下一页", "Next page")));
            set_disabled(&btn, s.current_page >= s.page_count);
        }
        if let Some(btn) = self.el("yejian_a11y_ink_toggle") {
            btn.set_text_content(Some(pick(
                l,
                "手写：手指、鼠标或 Apple Pencil 书写",
                "Handwriting: write with a finger, mouse or Apple Pencil",
            )));
            let _ = btn.set_attribute("aria-pressed", bool_str(s.ink_active));
        }
        if let Some(btn) = self.el("yejian_a11y_rotate_cw") {
            let label = match l {
                Lang::Zh => format!("顺时针旋转 90°（当前 {}°）", s.rotation_degrees),
                Lang::En => format!("Rotate 90° clockwise (now {}°)", s.rotation_degrees),
            };
            btn.set_text_content(Some(&label));
            let _ = btn.set_attribute("aria-pressed", bool_str(s.rotation_degrees != 0));
        }
        if let Some(btn) = self.el("yejian_a11y_zoom_out") {
            btn.set_text_content(Some(pick(l, "缩小", "Zoom out")));
        }
        if let Some(el) = self.el("yejian_a11y_zoom_slider") {
            let _ = el.set_attribute("aria-label", pick(l, "缩放比例", "Zoom level"));
            let pct = format!("{}%", s.zoom_percent);
            let _ = el.set_attribute("aria-valuetext", &pct);
            if let Ok(input) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(el) {
                let v = s.zoom_percent.to_string();
                if input.value() != v {
                    input.set_value(&v);
                }
            }
        }
        if let Some(btn) = self.el("yejian_a11y_zoom_in") {
            btn.set_text_content(Some(pick(l, "放大", "Zoom in")));
        }
        if let Some(btn) = self.el("yejian_a11y_zoom_fit") {
            btn.set_text_content(Some(pick(l, "适合宽度", "Fit width")));
        }
    }

    fn sync_pages(&self, s: &A11ySnapshot) {
        let Some(container) = self.el("yejian_a11y_pages") else {
            return;
        };
        if !s.has_doc {
            while let Some(child) = container.first_child() {
                let _ = container.remove_child(&child);
            }
            return;
        }

        // Remove page sections no longer in the visible set.
        let mut child = container.first_element_child();
        while let Some(el) = child {
            let next = el.next_element_sibling();
            let keep = el
                .get_attribute("data-page")
                .and_then(|v| v.parse::<u32>().ok())
                .is_some_and(|p| s.visible_pages.iter().any(|vp| vp.page == p));
            if !keep {
                let _ = container.remove_child(&el);
            }
            child = next;
        }

        // Create or update visible page sections in order, keeping DOM identity stable.
        for section in &s.visible_pages {
            let id = format!("yejian_a11y_page_{}", section.page);
            let label = page_section_label(section.page, s.lang);
            let body = resolved_page_text(section, s.lang);
            let sec_el = match self.el(&id) {
                Some(existing) => existing,
                None => {
                    let Ok(created) = self.document.create_element("section") else {
                        continue;
                    };
                    let _ = created.set_attribute("id", &id);
                    let _ = created.set_attribute("data-page", &section.page.to_string());
                    let _ = container.append_child(&created);
                    created
                }
            };
            let _ = sec_el.set_attribute("aria-label", &label);
            let h_id = format!("{id}_h");
            if let Some(h) = self.ensure_el(&sec_el, "h2", &h_id, None)
                && h.text_content().as_deref() != Some(label.as_str())
            {
                h.set_text_content(Some(&label));
            }
            let p_id = format!("{id}_p");
            if let Some(p) = self.ensure_el(&sec_el, "p", &p_id, None)
                && p.text_content().as_deref() != Some(body.as_str())
            {
                p.set_text_content(Some(&body));
            }

            let err_id = format!("{id}_err");
            let retry_id = format!("yejian_a11y_retry_page_{}", section.page);
            if let Some(failed) = s.failed_pages.iter().find(|f| f.page == section.page) {
                let err_msg = match s.lang {
                    Lang::Zh => format!("第 {} 页渲染失败：{}", section.page, failed.error),
                    Lang::En => format!("Page {} failed to render: {}", section.page, failed.error),
                };
                if let Some(err_el) = self.ensure_alert(&sec_el, &err_id) {
                    set_hidden(&err_el, false);
                    if err_el.text_content().as_deref() != Some(err_msg.as_str()) {
                        err_el.set_text_content(Some(&err_msg));
                    }
                }
                if let Some(btn) = self.ensure_button(
                    &sec_el,
                    &retry_id,
                    A11yAction::RetryPageRender(section.page),
                ) {
                    set_hidden(&btn, false);
                    let retry_label = match s.lang {
                        Lang::Zh => format!("重试渲染第 {} 页", section.page),
                        Lang::En => format!("Retry page {}", section.page),
                    };
                    if btn.text_content().as_deref() != Some(retry_label.as_str()) {
                        btn.set_text_content(Some(&retry_label));
                    }
                }
            } else {
                if let Some(err_el) = self.el(&err_id) {
                    err_el.set_text_content(Some(""));
                    set_hidden(&err_el, true);
                }
                if let Some(btn) = self.el(&retry_id) {
                    set_hidden(&btn, true);
                }
            }
        }
    }

    fn sync_drawer(
        &self,
        s: &A11ySnapshot,
        prev_drawer_open: Option<bool>,
        from_overlay: bool,
    ) {
        let l = s.lang;
        if let Some(drawer) = self.el("yejian_a11y_drawer") {
            set_hidden(&drawer, !s.drawer_open);
        }
        if let Some(h2) = self.el("yejian_a11y_drawer_h2") {
            h2.set_text_content(Some(pick(l, "阅读外观", "Reading appearance")));
        }
        if let Some(btn) = self.el("yejian_a11y_drawer_close") {
            btn.set_text_content(Some(pick(l, "关闭阅读外观", "Close reading appearance")));
        }
        if let Some(tabs) = self.el("yejian_a11y_drawer_tabs") {
            let _ = tabs.set_attribute("aria-label", pick(l, "外观分类", "Appearance sections"));
        }
        let tab_specs = [
            ("yejian_a11y_tab_backdrop", A11yDrawerTab::Backdrop, "背景", "Backdrop"),
            ("yejian_a11y_tab_ink", A11yDrawerTab::Ink, "纸墨", "Ink"),
            ("yejian_a11y_tab_clarity", A11yDrawerTab::Clarity, "清晰", "Clarity"),
            ("yejian_a11y_tab_interface", A11yDrawerTab::Interface, "界面", "Interface"),
        ];
        let active_tab_idx = tab_specs
            .iter()
            .position(|(_, tab, _, _)| *tab == s.drawer_tab)
            .unwrap_or(0);
        for (idx, (id, tab, zh, en)) in tab_specs.iter().enumerate() {
            if let Some(btn) = self.el(id) {
                btn.set_text_content(Some(pick(l, zh, en)));
                let _ = btn.set_attribute("aria-selected", bool_str(s.drawer_tab == *tab));
                let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_tab_idx));
            }
        }

        if let Some(bg_panel) = self.el("yejian_a11y_panel_backdrop") {
            set_hidden(&bg_panel, s.drawer_tab != A11yDrawerTab::Backdrop);
        }
        if let Some(bg_group) = self.el("yejian_a11y_bg_group") {
            let _ = bg_group.set_attribute("aria-label", pick(l, "背景主题", "Backdrop theme"));
            let active_bg_idx = yejian_core::BACKGROUNDS
                .iter()
                .position(|p| p.id == s.background_id)
                .unwrap_or(0);
            for (idx, preset) in yejian_core::BACKGROUNDS.iter().enumerate() {
                let id = format!("yejian_a11y_bg_{}", preset.id);
                if let Some(btn) = self.el(&id) {
                    btn.set_text_content(Some(pick(l, preset.name_zh, preset.name_en)));
                    let _ = btn.set_attribute("aria-checked", bool_str(s.background_id == preset.id));
                    let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_bg_idx));
                }
            }
        }

        if let Some(ink_panel) = self.el("yejian_a11y_panel_ink") {
            set_hidden(&ink_panel, s.drawer_tab != A11yDrawerTab::Ink);
        }
        if let Some(ink_group) = self.el("yejian_a11y_ink_group") {
            let _ = ink_group.set_attribute("aria-label", pick(l, "纸墨主题", "Paper and ink theme"));
            let active_ink_idx = yejian_core::PAPER_INKS
                .iter()
                .position(|p| p.id == s.ink_id)
                .unwrap_or(0);
            for (idx, preset) in yejian_core::PAPER_INKS.iter().enumerate() {
                let id = format!("yejian_a11y_ink_{}", preset.id);
                if let Some(btn) = self.el(&id) {
                    btn.set_text_content(Some(pick(l, preset.name_zh, preset.name_en)));
                    let _ = btn.set_attribute("aria-checked", bool_str(s.ink_id == preset.id));
                    let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_ink_idx));
                }
            }
        }

        if let Some(clarity_panel) = self.el("yejian_a11y_panel_clarity") {
            set_hidden(&clarity_panel, s.drawer_tab != A11yDrawerTab::Clarity);
            self.sync_switch("yejian_keep_images", pick(l, "保留图片原色", "Preserve images"), s.preserve_images);
            self.sync_switch("yejian_adapt_diagrams", pick(l, "自适应图表", "Adapt diagrams"), s.adapt_diagrams);
            if let Some(el) = self.el("yejian_adapt_diagrams") {
                set_disabled(&el, !s.preserve_images);
            }
            for ((id, zh, en), percent) in [
                ("yejian_contrast", "对比度", "Contrast"),
                ("yejian_gamma", "伽马曲线", "Gamma"),
                ("yejian_sharpen", "边缘锐化", "Sharpen"),
            ].into_iter().zip(s.clarity_percent) {
                if let Some(el) = self.el(id) {
                    let _ = el.set_attribute("aria-label", pick(l, zh, en));
                    let _ = el.set_attribute("aria-valuetext", &format!("{:.2}", percent as f32 / 100.));
                    if let Ok(input) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(el) {
                        input.set_value(&percent.to_string());
                    }
                }
            }
            if let Some(btn) = self.el("yejian_reset_clarity") {
                btn.set_text_content(Some(pick(l, "重置清晰度参数", "Reset clarity")));
            }
        }

        if let Some(iface) = self.el("yejian_a11y_panel_interface") {
            set_hidden(&iface, s.drawer_tab != A11yDrawerTab::Interface);
            for (id, tone, zh, en) in tone_buttons() {
                if let Some(btn) = self.el(id) {
                    btn.set_text_content(Some(pick(l, zh, en)));
                    let _ = btn.set_attribute("aria-pressed", bool_str(tone == s.tone));
                }
            }
            if let Some(lg) = self.el("yejian_a11y_lang_group") {
                let _ = lg.set_attribute("aria-label", pick(l, "界面语言", "Language"));
            }
            let active_lang_idx = usize::from(s.lang != Lang::Zh);
            for (idx, (id, lang)) in [
                ("yejian_a11y_lang_zh", Lang::Zh),
                ("yejian_a11y_lang_en", Lang::En),
            ]
            .into_iter()
            .enumerate()
            {
                if let Some(btn) = self.el(id) {
                    let _ = btn.set_attribute("aria-checked", bool_str(s.lang == lang));
                    let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_lang_idx));
                }
            }
            if let Some(sg) = self.el("yejian_a11y_ui_scale_group") {
                let _ = sg.set_attribute("aria-label", pick(l, "界面缩放", "Interface scale"));
            }
            let scale_specs = [
                ("yejian_a11y_ui_scale_100", 100u32),
                ("yejian_a11y_ui_scale_125", 125),
                ("yejian_a11y_ui_scale_150", 150),
                ("yejian_a11y_ui_scale_200", 200),
            ];
            let active_scale = scale_specs
                .iter()
                .map(|(_, pct)| *pct)
                .min_by_key(|pct| pct.abs_diff(s.ui_scale_percent))
                .unwrap_or(100);
            let active_scale_idx = scale_specs
                .iter()
                .position(|(_, pct)| *pct == active_scale)
                .unwrap_or(0);
            for (idx, (id, pct)) in scale_specs.into_iter().enumerate() {
                if let Some(btn) = self.el(id) {
                    let _ = btn.set_attribute("aria-checked", bool_str(active_scale == pct));
                    let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_scale_idx));
                }
            }
            self.sync_switch(
                "yejian_a11y_switch_subtitle",
                pick(l, "品牌花体英文", "Script subtitle in brand"),
                s.script_subtitle,
            );
            self.sync_switch(
                "yejian_a11y_switch_pencil",
                pick(l, "Apple Pencil 直接书写", "Apple Pencil writes right away"),
                s.pencil_writes,
            );
            self.sync_switch(
                "yejian_a11y_switch_single_key",
                pick(l, "单键快捷键 (P / G)", "Single-key shortcuts (P / G)"),
                s.single_key_shortcuts,
            );
            if let Some(info) = self.el("yejian_a11y_backup_info") {
                let text = match l {
                    Lang::Zh => format!("手写数据备份：当前共 {} 条笔迹", s.backup_stroke_count),
                    Lang::En => format!("Handwriting backup: {} strokes saved", s.backup_stroke_count),
                };
                info.set_text_content(Some(&text));
            }
            if let Some(btn) = self.el("yejian_a11y_export_backup") {
                btn.set_text_content(Some(pick(l, "导出 JSON 备份", "Export JSON")));
            }
            if let Some(btn) = self.el("yejian_a11y_import_backup") {
                btn.set_text_content(Some(pick(l, "导入 JSON 备份", "Import JSON")));
            }
        }

        self.apply_panel_focus_transition(
            from_overlay,
            prev_drawer_open,
            s.drawer_open,
            drawer_tab_element_id(s.drawer_tab),
            Some("yejian_a11y_drawer_close"),
            "yejian_a11y_drawer_btn",
        );
    }

    // The WebGL canvas is aria-hidden. Mirror the garden inside `#yejian_pet_dialog`
    // using the shared modal dialog framework and APG tablist helpers.
    fn sync_garden(&mut self, snapshot: &A11ySnapshot) {
        let lang = snapshot.lang;
        let open = snapshot.garden.is_some();
        if let Some(toggle) = self.el("yejian_pet_toggle") {
            toggle.set_text_content(Some(if open {
                pick(lang, "关闭宠物花园", "Close pet garden")
            } else {
                pick(lang, crate::pet::GARDEN_TITLE.0, crate::pet::GARDEN_TITLE.1)
            }));
            let _ = toggle.set_attribute("aria-expanded", bool_str(open));
        }
        let Some(dlg) = self.el("yejian_pet_dialog") else {
            return;
        };
        let Some(garden) = &snapshot.garden else {
            set_dialog_open(&dlg, false);
            self.last_catch_announced_milestone = 0;
            self.last_catch_announced_secs = 0;
            self.last_memory_announced = None;
            return;
        };

        if let Some(title) = self.el("yejian_pet_title") {
            title.set_text_content(Some(pick(lang, crate::pet::GARDEN_TITLE.0, crate::pet::GARDEN_TITLE.1)));
        }
        if let Some(btn) = self.el("yejian_pet_close") {
            btn.set_text_content(Some(pick(lang, "关闭花园", "Close garden")));
        }

        // Storage persistence failure alert (ARIA19)
        if let Some(alert) = self.el("yejian_pet_save_alert") {
            set_hidden(&alert, !garden.save_failed);
            alert.set_text_content(Some(if garden.save_failed {
                pick(
                    lang,
                    "进度未能保存，当前仍可互动。",
                    "Could not save progress. You can still play for now.",
                )
            } else {
                ""
            }));
        }

        // Polite pet reply live region (ARIA22) with monotonic sequence + ZWSP alternation
        if let Some((seq, text)) = &garden.message
            && *seq != self.last_pet_reply_seq
            && let Some(reply) = self.el("yejian_pet_reply")
        {
            let rendered = format_live_region_text(text, self.last_pet_reply_rendered.as_deref());
            if reply.text_content().as_deref() == Some(text.as_str()) {
                reply.set_text_content(Some(""));
            }
            reply.set_text_content(Some(&rendered));
            self.last_pet_reply_seq = *seq;
            self.last_pet_reply_rendered = Some(rendered);
        }

        // Stage turn and zoom controls (hidden during active mini-games, matching canvas)
        let in_game = garden.active_game.is_some();
        if let Some(stage_tb) = self.el("yejian_pet_stage_controls") {
            set_hidden(&stage_tb, in_game);
            let _ = stage_tb.set_attribute(
                "aria-label",
                pick(lang, "宠物舞台视角与缩放", "Pet stage view and zoom"),
            );
        }
        if !in_game {
            if let Some(btn) = self.el("yejian_pet_turn_left") {
                btn.set_text_content(Some(pick(lang, "向左转", "Turn left")));
            }
            if let Some(btn) = self.el("yejian_pet_face_forward") {
                btn.set_text_content(Some(pick(lang, "回正", "Face forward")));
            }
            if let Some(btn) = self.el("yejian_pet_turn_right") {
                btn.set_text_content(Some(pick(lang, "向右转", "Turn right")));
            }
            if let Some(btn) = self.el("yejian_pet_zoom_out") {
                btn.set_text_content(Some(pick(lang, "缩小舞台", "Zoom out stage")));
            }
            if let Some(btn) = self.el("yejian_pet_zoom_reset") {
                let label = match lang {
                    Lang::Zh => format!("恢复原始大小，当前 {}%", garden.stage_zoom_percent),
                    Lang::En => format!("Reset stage zoom, {}%", garden.stage_zoom_percent),
                };
                btn.set_text_content(Some(&label));
            }
            if let Some(btn) = self.el("yejian_pet_zoom_in") {
                btn.set_text_content(Some(pick(lang, "放大舞台", "Zoom in stage")));
            }
        }

        let adopted = garden.pet.is_some();

        // Adoption form (only when no pet is adopted)
        if let Some(adopt) = self.el("yejian_pet_adopt_section") {
            set_hidden(&adopt, adopted || in_game);
        }
        if !adopted && !in_game {
            if let Some(group) = self.el("yejian_pet_adopt_species") {
                let _ = group.set_attribute(
                    "aria-label",
                    pick(lang, "选择宠物种类", "Choose pet species"),
                );
            }
            let active_kind_idx = Kind::ALL
                .iter()
                .position(|k| *k == garden.pick)
                .unwrap_or(0);
            for (i, kind) in Kind::ALL.into_iter().enumerate() {
                if let Some(btn) = self.el(&format!("yejian_pet_adopt_kind_{i}")) {
                    btn.set_text_content(Some(kind.name(lang == Lang::En)));
                    let _ = btn.set_attribute("aria-checked", bool_str(garden.pick == kind));
                    let _ = btn.set_attribute("tabindex", roving_tabindex(i, active_kind_idx));
                }
            }
            if let Some(input) = self.el("yejian_pet_adopt_name") {
                let _ = input.set_attribute(
                    "aria-label",
                    pick(lang, "给它起个名字", "Give it a name"),
                );
                let _ = input.set_attribute("placeholder", garden.pick.name(lang == Lang::En));
            }
            if let Some(btn) = self.el("yejian_pet_adopt_submit") {
                let label = format!(
                    "{} {}",
                    pick(lang, "领养", "Adopt"),
                    garden.pick.name(lang == Lang::En)
                );
                btn.set_text_content(Some(&label));
            }
        }

        // Active mini-game view
        if let Some(game_view) = self.el("yejian_pet_game_view") {
            set_hidden(&game_view, !in_game);
        }
        if let Some(game) = &garden.active_game {
            self.sync_garden_game(lang, game);
        } else {
            self.last_catch_announced_milestone = 0;
            self.last_catch_announced_secs = 0;
            self.last_memory_announced = None;
        }

        // Six-tab interface (only when adopted and not in a mini-game)
        if let Some(tabs_box) = self.el("yejian_pet_tabs_container") {
            set_hidden(&tabs_box, !adopted || in_game);
        }
        if let Some(pet) = &garden.pet
            && !in_game
        {
            if let Some(stats) = self.el("yejian_pet_stats") {
                stats.set_text_content(Some(&pet.stats));
            }
            if let Some(tablist) = self.el("yejian_pet_tablist") {
                let _ = tablist.set_attribute(
                    "aria-label",
                    pick(lang, "宠物花园标签页", "Pet garden tabs"),
                );
            }
            let active_tab_idx = garden.tab.index();
            for (idx, (tab, zh, en)) in [
                (A11yGardenTab::Care, "照料", "Care"),
                (A11yGardenTab::DressUp, "装扮", "Dress up"),
                (A11yGardenTab::Garden, "布置", "Garden"),
                (A11yGardenTab::Games, "游戏", "Games"),
                (A11yGardenTab::Badges, "徽章", "Badges"),
                (A11yGardenTab::Settings, "设置", "Settings"),
            ]
            .into_iter()
            .enumerate()
            {
                let selected = garden.tab == tab;
                if let Some(btn) = self.el(tab.tab_id()) {
                    btn.set_text_content(Some(pick(lang, zh, en)));
                    let _ = btn.set_attribute("aria-selected", bool_str(selected));
                    let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_tab_idx));
                }
                if let Some(panel) = self.el(tab.panel_id()) {
                    set_hidden(&panel, !selected);
                }
            }

            // Tab 0: Care
            let sleeping = pet.asleep;
            for (id, zh, en, visible) in [
                ("yejian_pet_pat", "摸摸", "Pat", true),
                ("yejian_pet_cookie", "苯环饼干", "Benzene cookie", !sleeping),
                ("yejian_pet_jelly", "水分子果冻", "Water jelly", !sleeping),
                ("yejian_pet_candy", "富勒烯糖球", "Buckyball candy", !sleeping),
                (
                    "yejian_pet_cake",
                    "草莓蛋糕，3 露珠",
                    "Strawberry cake, 3 dew",
                    !sleeping,
                ),
                (
                    "yejian_pet_cocoa",
                    "热可可，4 露珠",
                    "Hot cocoa, 4 dew",
                    !sleeping,
                ),
                (
                    "yejian_pet_star",
                    "星星糖，6 露珠",
                    "Star candy, 6 dew",
                    !sleeping,
                ),
                ("yejian_pet_play", "玩耍", "Play", !sleeping),
                ("yejian_pet_sleep", "睡觉", "Sleep", !sleeping),
                ("yejian_pet_wake", "叫醒", "Wake", sleeping),
            ] {
                if let Some(btn) = self.el(id) {
                    btn.set_text_content(Some(pick(lang, zh, en)));
                    set_hidden(&btn, !visible);
                }
            }
            for (i, (label, ready)) in pet.wishes.iter().enumerate() {
                if let Some(btn) = self.el(&format!("yejian_pet_wish_{i}")) {
                    btn.set_text_content(Some(label));
                    set_disabled(&btn, !ready);
                }
            }

            if let Some(row) = self.el("yejian_pet_preview") {
                set_hidden(&row, garden.preview.is_none());
            }
            if let Some((name, price, dew)) = &garden.preview {
                let label = match lang {
                    Lang::Zh => format!("预览{name}，需要 {price} 露珠，现有 {dew}"),
                    Lang::En => format!("Preview {name}, costs {price} dew, balance {dew}"),
                };
                if let Some(info) = self.el("yejian_pet_price") {
                    info.set_text_content(Some(&label));
                }
                for (id, text) in [
                    ("yejian_pet_buy", pick(lang, "确认购买", "Confirm purchase")),
                    ("yejian_pet_cancel", pick(lang, "取消预览", "Cancel preview")),
                ] {
                    if let Some(btn) = self.el(id) {
                        btn.set_text_content(Some(text));
                        let _ = btn.set_attribute("aria-describedby", "yejian_pet_price");
                        set_disabled(&btn, id == "yejian_pet_buy" && dew < price);
                    }
                }
            }
            // Tab 1: Dress up
            for (i, (outfit, label, open_item)) in pet.outfits.iter().enumerate() {
                if let Some(btn) = self.el(&format!("yejian_pet_wear_{i}")) {
                    btn.set_text_content(Some(label));
                    set_disabled(&btn, !open_item);
                    let _ = btn.set_attribute("aria-pressed", bool_str(pet.outfit == *outfit));
                }
            }
            if let Some(group) = self.el("yejian_pet_dress_species") {
                let _ = group.set_attribute(
                    "aria-label",
                    pick(lang, "更换宠物造型", "Switch pet species"),
                );
            }
            let active_species_idx = Kind::ALL
                .iter()
                .position(|k| *k == pet.kind)
                .unwrap_or(0);
            for (i, kind) in Kind::ALL.into_iter().enumerate() {
                if let Some(btn) = self.el(&format!("yejian_pet_dress_kind_{i}")) {
                    btn.set_text_content(Some(kind.name(lang == Lang::En)));
                    let _ = btn.set_attribute("aria-checked", bool_str(pet.kind == kind));
                    let _ = btn.set_attribute("tabindex", roving_tabindex(i, active_species_idx));
                }
            }

            // Tab 2: Garden (Decor)
            for (i, (_, label, shown)) in pet.decor.iter().enumerate() {
                if let Some(btn) = self.el(&format!("yejian_pet_decor_{i}")) {
                    btn.set_text_content(Some(label));
                    let _ = btn.set_attribute("aria-pressed", bool_str(*shown));
                }
            }

            // Tab 3: Games
            if let Some(el) = self.el("yejian_pet_game_catch_info") {
                let best = if pet.catch_best > 0 {
                    match lang {
                        Lang::Zh => format!("，最高 {} 分", pet.catch_best),
                        Lang::En => format!(", best score {}", pet.catch_best),
                    }
                } else {
                    String::new()
                };
                let text = match lang {
                    Lang::Zh => format!(
                        "接露珠：三十秒里接住叶子上方落下的露珠，躲开小石子{best}"
                    ),
                    Lang::En => format!(
                        "Dew catch: Catch falling dew for thirty seconds and dodge the pebbles{best}"
                    ),
                };
                el.set_text_content(Some(&text));
            }
            if let Some(btn) = self.el("yejian_pet_start_catch") {
                btn.set_text_content(Some(pick(lang, "开始接露珠", "Start Dew catch")));
            }
            if let Some(el) = self.el("yejian_pet_game_memory_info") {
                let best = if pet.memory_best > 0 {
                    match lang {
                        Lang::Zh => format!("，最少 {} 步", pet.memory_best),
                        Lang::En => format!(", best {} turns", pet.memory_best),
                    }
                } else {
                    String::new()
                };
                let text = match lang {
                    Lang::Zh => format!(
                        "元素翻牌：把八种元素的符号和名称配成对，步数越少越好{best}"
                    ),
                    Lang::En => format!(
                        "Element pairs: Match eight element symbols with their names in few turns{best}"
                    ),
                };
                el.set_text_content(Some(&text));
            }
            if let Some(btn) = self.el("yejian_pet_start_memory") {
                btn.set_text_content(Some(pick(lang, "开始元素翻牌", "Start Element pairs")));
            }
            if let Some(el) = self.el("yejian_pet_games_total") {
                let text = match lang {
                    Lang::Zh => format!(
                        "一共玩过 {} 局。玩游戏会消耗一点精力，也会让它更开心。",
                        pet.games_played
                    ),
                    Lang::En => format!(
                        "{} games so far. Games take a little energy and bring joy.",
                        pet.games_played
                    ),
                };
                el.set_text_content(Some(&text));
            }

            // Tab 4: Badges
            if let Some(summary) = self.el("yejian_pet_badges_summary") {
                summary.set_text_content(Some(&pet.badges_summary));
            }
            for (i, badge) in pet.badges.iter().enumerate() {
                if let Some(li) = self.el(&format!("yejian_pet_badge_{i}")) {
                    let status = if badge.earned {
                        pick(lang, "已获得", "Earned").to_string()
                    } else {
                        badge.progress.clone()
                    };
                    let text = format!("{} — {} ({status})", badge.name, badge.need);
                    li.set_text_content(Some(&text));
                }
            }

            // Tab 5: Settings
            if let Some(input) = self.el("yejian_pet_rename_input") {
                let _ = input.set_attribute(
                    "aria-label",
                    pick(lang, "宠物名字", "Pet name"),
                );
                let focused_here = self
                    .document
                    .active_element()
                    .map(|el| el.id())
                    .as_deref()
                    == Some("yejian_pet_rename_input");
                if !focused_here
                    && let Ok(inp) =
                        wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(input)
                    && inp.value() != pet.name
                {
                    inp.set_value(&pet.name);
                }
            }
            if let Some(btn) = self.el("yejian_pet_rename_submit") {
                btn.set_text_content(Some(pick(lang, "改名", "Rename")));
            }
            self.sync_switch(
                "yejian_pet_buddy",
                pick(
                    lang,
                    crate::pet::SHOW_BUDDY_LABEL.0,
                    crate::pet::SHOW_BUDDY_LABEL.1,
                ),
                garden.buddy_enabled,
            );
            if let Some(btn) = self.el("yejian_pet_hide_today") {
                btn.set_text_content(Some(pick(lang, "今天先收起伙伴", "Hide buddy for today")));
                set_hidden(&btn, !garden.buddy);
            }
            if let Some(btn) = self.el("yejian_pet_restore_today") {
                btn.set_text_content(Some(pick(lang, "恢复今天的陪读", "Show buddy again today")));
                set_hidden(&btn, !garden.hidden_today);
            }
            if let Some(size_group) = self.el("yejian_pet_buddy_size_group") {
                set_hidden(&size_group, !garden.buddy_enabled);
            }
            if garden.buddy_enabled {
                for (id, zh, en, _) in buddy_controls() {
                    if let Some(btn) = self.el(id) {
                        let (x, y) = garden.buddy_position;
                        let text = format!("{} ({x}%, {y}%)", pick(lang, zh, en));
                        btn.set_text_content(Some(&text));
                    }
                }
                if let Some(btn) = self.el("yejian_pet_buddy_shrink") {
                    btn.set_text_content(Some(pick(lang, "缩小伙伴", "Shrink buddy")));
                }
                if let Some(slider) = self.el("yejian_pet_buddy_scale") {
                    let _ = slider.set_attribute(
                        "aria-label",
                        pick(lang, "陪读伙伴大小", "Reading buddy size"),
                    );
                    let pct_str = format!("{}%", garden.buddy_scale_percent);
                    let _ = slider.set_attribute("aria-valuetext", &pct_str);
                    if let Ok(inp) =
                        wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(slider)
                    {
                        let val_str = garden.buddy_scale_percent.to_string();
                        if inp.value() != val_str {
                            inp.set_value(&val_str);
                        }
                    }
                }
                if let Some(btn) = self.el("yejian_pet_buddy_enlarge") {
                    btn.set_text_content(Some(pick(lang, "放大伙伴", "Enlarge buddy")));
                }
                if let Some(btn) = self.el("yejian_pet_buddy_reset") {
                    btn.set_text_content(Some(pick(
                        lang,
                        "恢复默认位置和大小",
                        "Reset position and size",
                    )));
                }
            }
            self.sync_switch(
                "yejian_pet_still",
                pick(lang, crate::pet::REDUCE_MOTION_LABEL.0, crate::pet::REDUCE_MOTION_LABEL.1),
                garden.reduced,
            );
            if let Some(counts) = self.el("yejian_pet_counts") {
                counts.set_text_content(Some(&pet.counts_summary));
            }
            if let Some(btn) = self.el("yejian_pet_export_glb") {
                btn.set_text_content(Some(pick(lang, "保存 3D 模型 (.glb)", "Save 3D model (.glb)")));
            }
            if let Some(btn) = self.el("yejian_pet_reset_request") {
                btn.set_text_content(Some(pick(lang, "重新领养", "Start over")));
                set_hidden(&btn, garden.confirm_reset);
            }
            if let Some(grp) = self.el("yejian_pet_reset_confirm_group") {
                set_hidden(&grp, !garden.confirm_reset);
            }
            if garden.confirm_reset {
                if let Some(warn) = self.el("yejian_pet_reset_warn") {
                    warn.set_text_content(Some(pick(
                        lang,
                        "这会清除名字、等级和互动记录。",
                        "This clears the name, level and history.",
                    )));
                }
                if let Some(btn) = self.el("yejian_pet_reset_confirm") {
                    btn.set_text_content(Some(pick(lang, "确认重新领养", "Confirm start over")));
                }
                if let Some(btn) = self.el("yejian_pet_reset_cancel") {
                    btn.set_text_content(Some(pick(lang, "取消", "Cancel")));
                }
            }
        }

        set_dialog_open(&dlg, true);
    }

    fn announce_game_status(&mut self, text: &str) {
        let Some(status) = self.el("yejian_pet_game_status") else {
            return;
        };
        let rendered =
            format_live_region_text(text, self.last_game_status_rendered.as_deref());
        if status.text_content().as_deref() == Some(text) {
            status.set_text_content(Some(""));
        }
        status.set_text_content(Some(&rendered));
        self.last_game_status_rendered = Some(rendered);
    }

    fn sync_garden_game(&mut self, lang: Lang, game: &GardenGameSnapshot) {
        let mut announce: Option<String> = None;
        let prize = match game {
            GardenGameSnapshot::Catch {
                score,
                remaining_secs,
                streak,
                leaf_percent,
                prize,
            } => {
                if let Some(title) = self.el("yejian_pet_game_title") {
                    title.set_text_content(Some(pick(lang, "接露珠", "Dew catch")));
                }
                if let Some(grid) = self.el("yejian_pet_memory_grid") {
                    set_hidden(&grid, true);
                }
                if let Some(catch) = self.el("yejian_pet_catch_controls") {
                    set_hidden(&catch, false);
                }
                if let Some(btn) = self.el("yejian_pet_catch_left") {
                    let label = match lang {
                        Lang::Zh => format!("向左移叶子（当前位置 {leaf_percent}%）"),
                        Lang::En => format!("Move leaf left (position {leaf_percent}%)"),
                    };
                    btn.set_text_content(Some(&label));
                    set_disabled(&btn, prize.is_some());
                }
                if let Some(btn) = self.el("yejian_pet_catch_right") {
                    let label = match lang {
                        Lang::Zh => format!("向右移叶子（当前位置 {leaf_percent}%）"),
                        Lang::En => format!("Move leaf right (position {leaf_percent}%)"),
                    };
                    btn.set_text_content(Some(&label));
                    set_disabled(&btn, prize.is_some());
                }
                let milestone = (*score / 5) * 5;
                if let Some((final_score, dew, record)) = prize {
                    if self.last_catch_announced_secs != u32::MAX {
                        self.last_catch_announced_secs = u32::MAX;
                        let rec = if *record {
                            pick(lang, "，新纪录！", ", new record!")
                        } else {
                            ""
                        };
                        announce = Some(match lang {
                            Lang::Zh => format!(
                                "接露珠结束：接到 {final_score} 分，获得 +{dew} 露珠{rec}"
                            ),
                            Lang::En => format!(
                                "Dew catch finished: score {final_score}, +{dew} dew{rec}"
                            ),
                        });
                    }
                } else if self.last_catch_announced_secs == 0 {
                    self.last_catch_announced_secs = *remaining_secs;
                    announce = Some(match lang {
                        Lang::Zh => format!(
                            "接露珠开始，剩余 {remaining_secs} 秒。使用左右按钮或方向键移动叶子。"
                        ),
                        Lang::En => format!(
                            "Dew catch started, {remaining_secs} seconds left. Use Left and Right buttons or arrow keys."
                        ),
                    });
                } else if milestone > 0 && milestone > self.last_catch_announced_milestone {
                    self.last_catch_announced_milestone = milestone;
                    announce = Some(match lang {
                        Lang::Zh => format!(
                            "当前 {score} 分，连击 {streak}，剩余 {remaining_secs} 秒"
                        ),
                        Lang::En => format!(
                            "Score {score}, streak {streak}, {remaining_secs} seconds left"
                        ),
                    });
                } else if (*remaining_secs == 10 || *remaining_secs == 5)
                    && *remaining_secs != self.last_catch_announced_secs
                {
                    self.last_catch_announced_secs = *remaining_secs;
                    announce = Some(match lang {
                        Lang::Zh => format!("剩余 {remaining_secs} 秒，当前 {score} 分"),
                        Lang::En => format!("{remaining_secs} seconds left, score {score}"),
                    });
                }
                *prize
            }
            GardenGameSnapshot::Memory {
                turns,
                matched_pairs,
                cards,
                prize,
            } => {
                if let Some(title) = self.el("yejian_pet_game_title") {
                    title.set_text_content(Some(pick(lang, "元素翻牌", "Element pairs")));
                }
                if let Some(grid) = self.el("yejian_pet_memory_grid") {
                    set_hidden(&grid, false);
                }
                if let Some(catch) = self.el("yejian_pet_catch_controls") {
                    set_hidden(&catch, true);
                }
                let previous = self.last.as_ref().and_then(|last| {
                    if last.lang == lang
                        && let Some(GardenGameSnapshot::Memory { cards, .. }) =
                            last.garden.as_ref()?.active_game.as_ref()
                    {
                        return Some(cards);
                    }
                    None
                });
                for (i, card) in cards.iter().enumerate() {
                    if previous.is_some_and(|old| old[i] == *card) {
                        continue;
                    }
                    if let Some(btn) = self.el(&format!("yejian_pet_memory_card_{i}")) {
                        if let Some(face) = card {
                            btn.set_text_content(Some(face.label(lang == Lang::En)));
                        } else {
                            let n = i + 1;
                            let label = match lang {
                                Lang::Zh => format!("第 {n} 张牌"),
                                Lang::En => format!("Card {n}"),
                            };
                            btn.set_text_content(Some(&label));
                        }
                        let _ = btn.set_attribute("aria-pressed", bool_str(card.is_some()));
                        set_disabled(&btn, card.is_some_and(|face| face.matched));
                    }
                }
                let state_key = (*turns, *matched_pairs, prize.is_some());
                if self.last_memory_announced != Some(state_key) {
                    self.last_memory_announced = Some(state_key);
                    if let Some((final_turns, dew, record)) = prize {
                        let rec = if *record {
                            pick(lang, "，新纪录！", ", new record!")
                        } else {
                            ""
                        };
                        announce = Some(match lang {
                            Lang::Zh => format!(
                                "元素翻牌完成：{final_turns} 步配齐，获得 +{dew} 露珠{rec}"
                            ),
                            Lang::En => format!(
                                "Element pairs solved in {final_turns} turns, +{dew} dew{rec}"
                            ),
                        });
                    } else if *turns == 0 && *matched_pairs == 0 {
                        announce = Some(
                            pick(
                                lang,
                                "元素翻牌开始，共 16 张牌，把元素符号和名称配成 8 对。",
                                "Element pairs started. 16 cards; match 8 element symbols with their names.",
                            )
                            .to_string(),
                        );
                    } else {
                        announce = Some(match lang {
                            Lang::Zh => {
                                format!("已配对 {matched_pairs}/8 组，已用 {turns} 步")
                            }
                            Lang::En => {
                                format!("{matched_pairs} of 8 pairs matched, {turns} turns")
                            }
                        });
                    }
                }
                *prize
            }
        };

        if let Some(msg) = announce {
            self.announce_game_status(&msg);
        }

        if let Some(prize_el) = self.el("yejian_pet_game_prize") {
            if let Some((score, dew, record)) = prize {
                let rec = if record {
                    pick(lang, " · 新纪录", " · New record")
                } else {
                    ""
                };
                let text = match game {
                    GardenGameSnapshot::Catch { .. } => match lang {
                        Lang::Zh => format!("接到 {score} 分 · 露珠 +{dew}{rec}"),
                        Lang::En => format!("Score {score} · +{dew} dew{rec}"),
                    },
                    GardenGameSnapshot::Memory { .. } => match lang {
                        Lang::Zh => format!("{score} 步配齐 · 露珠 +{dew}{rec}"),
                        Lang::En => format!("Solved in {score} turns · +{dew} dew{rec}"),
                    },
                };
                prize_el.set_text_content(Some(&text));
                set_hidden(&prize_el, false);
            } else {
                prize_el.set_text_content(Some(""));
                set_hidden(&prize_el, true);
            }
        }
        if let Some(btn) = self.el("yejian_pet_game_again") {
            btn.set_text_content(Some(pick(lang, "再玩一次", "Play again")));
            set_hidden(&btn, prize.is_none());
        }
        if let Some(btn) = self.el("yejian_pet_game_back") {
            btn.set_text_content(Some(pick(lang, "回花园", "Back to garden")));
        }
    }

    fn sync_ink_toolbar(&self, s: &A11ySnapshot) {
        let l = s.lang;
        let visible = s.has_doc && s.ink_active;
        if let Some(tb) = self.el("yejian_a11y_ink_toolbar") {
            set_hidden(&tb, !visible);
            let _ = tb.set_attribute("aria-label", pick(l, "手写工具栏", "Handwriting toolbar"));
        }
        if !visible {
            return;
        }
        let ink = &s.ink_toolbar;
        let brush_count = crate::ink::BRUSHES.len();
        let active_brush = ink.brush.min(brush_count.saturating_sub(1));
        let brush_entries: Vec<(String, &str, bool)> = crate::ink::BRUSHES
            .iter()
            .enumerate()
            .map(|(i, brush)| {
                let (checked, _) = ink_brush_roving_state(ink.brush, ink.erasing, i, brush_count);
                (
                    format!("yejian_a11y_ink_brush_{i}"),
                    pick(l, brush.name_zh, brush.name_en),
                    checked,
                )
            })
            .collect();
        let brush_refs: Vec<(&str, &str, bool)> = brush_entries
            .iter()
            .map(|(id, label, checked)| (id.as_str(), *label, *checked))
            .collect();
        self.sync_roving_radiogroup(
            "yejian_a11y_ink_brushes",
            pick(l, "画笔颜色", "Brush color"),
            &brush_refs,
            active_brush,
        );
        if let Some(btn) = self.el("yejian_a11y_ink_eraser") {
            btn.set_text_content(Some(pick(l, "橡皮擦", "Eraser")));
            let _ = btn.set_attribute("aria-pressed", bool_str(ink.erasing));
        }
        let active_size = ink.size.min(crate::ink::SIZES.len().saturating_sub(1));
        let size_items = [
            ("yejian_a11y_ink_size_0", pick(l, "细", "S"), active_size == 0),
            ("yejian_a11y_ink_size_1", pick(l, "中", "M"), active_size == 1),
            ("yejian_a11y_ink_size_2", pick(l, "粗", "L"), active_size == 2),
        ];
        self.sync_roving_radiogroup(
            "yejian_a11y_ink_sizes",
            pick(l, "笔迹粗细", "Stroke size"),
            &size_items,
            active_size,
        );
        if let Some(btn) = self.el("yejian_a11y_ink_undo") {
            btn.set_text_content(Some(pick(l, "撤销本页操作", "Undo on this page")));
            set_disabled(&btn, !ink.can_undo);
        }
        if let Some(btn) = self.el("yejian_a11y_ink_redo") {
            btn.set_text_content(Some(pick(l, "重做本页操作", "Redo on this page")));
            set_disabled(&btn, !ink.can_redo);
        }
        if let Some(btn) = self.el("yejian_a11y_ink_clear") {
            btn.set_text_content(Some(pick(l, "清除本页手写", "Clear handwriting on this page")));
            set_disabled(&btn, ink.page_stroke_count == 0);
        }
        if let Some(btn) = self.el("yejian_a11y_ink_close") {
            btn.set_text_content(Some(pick(l, "结束手写", "Done writing")));
        }
    }

    fn sync_storage_error(&self, s: &A11ySnapshot) {
        let l = s.lang;
        let Some(alert) = self.el("yejian_a11y_storage_alert") else {
            return;
        };
        let Some(err) = &s.storage_error else {
            if let Some(msg) = self.el("yejian_a11y_storage_msg") {
                msg.set_text_content(Some(""));
            }
            set_hidden(&alert, true);
            return;
        };
        set_hidden(&alert, false);
        let summary = if err.idb_unavailable {
            pick(
                l,
                "浏览器存储不可用，手写仅暂存于内存",
                "Browser storage unavailable — export a backup",
            )
        } else {
            pick(l, "无法保存最新更改", "Could not save latest changes")
        };
        let full_msg = if err.detail.is_empty() {
            summary.to_string()
        } else {
            format!("{summary}: {}", err.detail)
        };
        if let Some(msg) = self.el("yejian_a11y_storage_msg")
            && msg.text_content().as_deref() != Some(full_msg.as_str())
        {
            msg.set_text_content(Some(&full_msg));
        }
        if let Some(btn) = self.el("yejian_a11y_storage_retry") {
            btn.set_text_content(Some(pick(l, "重试", "Retry")));
        }
        if let Some(btn) = self.el("yejian_a11y_storage_export") {
            btn.set_text_content(Some(pick(l, "导出备份", "Export backup")));
        }
        if let Some(btn) = self.el("yejian_a11y_storage_dismiss") {
            btn.set_text_content(Some(pick(l, "关闭提示", "Dismiss")));
        }
    }

    fn sync_bookmark_undo(&self, s: &A11ySnapshot) {
        let l = s.lang;
        let Some(region) = self.el("yejian_a11y_bookmark_undo") else {
            return;
        };
        let Some(undo) = &s.bookmark_undo else {
            if let Some(msg) = self.el("yejian_a11y_bookmark_undo_msg") {
                msg.set_text_content(Some(""));
            }
            set_hidden(&region, true);
            return;
        };
        set_hidden(&region, false);
        let _ = region.set_attribute("aria-label", pick(l, "撤销删除书签", "Undo bookmark deletion"));
        let msg_text = format_bookmark_undo_message(undo, l);
        if let Some(msg) = self.el("yejian_a11y_bookmark_undo_msg")
            && msg.text_content().as_deref() != Some(msg_text.as_str())
        {
            msg.set_text_content(Some(&msg_text));
        }
        if let Some(btn) = self.el("yejian_a11y_bookmark_undo_btn") {
            btn.set_text_content(Some(pick(l, "撤销", "Undo")));
        }
        if let Some(btn) = self.el("yejian_a11y_bookmark_undo_dismiss") {
            btn.set_text_content(Some(pick(l, "关闭提示", "Dismiss")));
        }
    }

    fn sync_password_modal(&self, s: &A11ySnapshot) {
        let l = s.lang;
        let Some(dlg) = self.el("yejian_a11y_password_dialog") else {
            return;
        };
        let Some(modal) = &s.password_modal else {
            clear_input_value(&self.document, "yejian_a11y_password_input");
            if let Some(err) = self.el("yejian_a11y_password_error") {
                err.set_text_content(Some(""));
                set_hidden(&err, true);
            }
            set_dialog_open(&dlg, false);
            return;
        };
        if let Some(title) = self.el("yejian_a11y_password_title") {
            title.set_text_content(Some(pick(l, "受密码保护的 PDF", "Password-protected PDF")));
        }
        if let Some(file) = self.el("yejian_a11y_password_file") {
            file.set_text_content(Some(&modal.file_name));
        }
        if let Some(input) = self.el("yejian_a11y_password_input") {
            let _ = input.set_attribute("aria-label", pick(l, "输入打开密码", "Enter the PDF password"));
        }
        if let Some(err_el) = self.el("yejian_a11y_password_error") {
            if let Some(err) = &modal.error_message {
                set_hidden(&err_el, false);
                if err_el.text_content().as_deref() != Some(err.as_str()) {
                    err_el.set_text_content(Some(err));
                }
            } else {
                err_el.set_text_content(Some(""));
                set_hidden(&err_el, true);
            }
        }
        if let Some(btn) = self.el("yejian_a11y_password_submit") {
            btn.set_text_content(Some(pick(l, "解锁打开", "Unlock")));
        }
        if let Some(btn) = self.el("yejian_a11y_password_cancel") {
            btn.set_text_content(Some(pick(l, "取消", "Cancel")));
        }
        set_dialog_open(&dlg, true);
    }

    fn sync_print_dialog(&self, s: &A11ySnapshot) {
        let l = s.lang;
        let Some(dlg) = self.el("yejian_a11y_print_dialog") else {
            return;
        };
        if !s.print_open {
            set_dialog_open(&dlg, false);
            return;
        }
        if let Some(title) = self.el("yejian_a11y_print_title") {
            title.set_text_content(Some(pick(l, "打印文档", "Print document")));
        }
        if let Some(btn) = self.el("yejian_a11y_print_now") {
            btn.set_text_content(Some(pick(l, "打印", "Print")));
            set_hidden(&btn, s.print_busy);
        }
        if let Some(btn) = self.el("yejian_a11y_print_save_pdf") {
            btn.set_text_content(Some(pick(l, "另存为打印 PDF", "Save as PDF")));
            set_hidden(&btn, s.print_busy);
        }
        if let Some(btn) = self.el("yejian_a11y_print_cancel") {
            btn.set_text_content(Some(pick(l, "取消打印", "Cancel print")));
            set_hidden(&btn, !s.print_busy);
        }
        if let Some(btn) = self.el("yejian_a11y_print_close") {
            btn.set_text_content(Some(pick(l, "关闭打印窗口", "Close print dialog")));
        }
        set_dialog_open(&dlg, true);
    }

    fn sync_clear_page_dialog(&self, s: &A11ySnapshot) {
        let l = s.lang;
        let Some(dlg) = self.el("yejian_a11y_clear_page_dialog") else {
            return;
        };
        let Some(confirm) = &s.clear_page_confirm else {
            set_dialog_open(&dlg, false);
            return;
        };
        if let Some(title) = self.el("yejian_a11y_clear_page_title") {
            let text = match l {
                Lang::Zh => format!("清除第 {} 页的手写笔记？", confirm.page),
                Lang::En => format!("Clear handwriting on page {}?", confirm.page),
            };
            title.set_text_content(Some(&text));
        }
        if let Some(desc) = self.el("yejian_a11y_clear_page_desc") {
            let text = match (l, confirm.stroke_count) {
                (Lang::Zh, 1) => "将移除本页的 1 条手写笔迹。你仍可通过撤销恢复它。".to_string(),
                (Lang::Zh, n) => format!("将移除本页的 {n} 条手写笔迹。你仍可通过撤销恢复它们。"),
                (Lang::En, 1) => {
                    "1 handwritten stroke will be removed. You can restore it with Undo.".to_string()
                }
                (Lang::En, n) => format!(
                    "{n} handwritten strokes will be removed. You can restore them with Undo."
                ),
            };
            desc.set_text_content(Some(&text));
        }
        if let Some(btn) = self.el("yejian_a11y_clear_page_confirm") {
            btn.set_text_content(Some(pick(l, "清除本页", "Clear page")));
        }
        if let Some(btn) = self.el("yejian_a11y_clear_page_cancel") {
            btn.set_text_content(Some(pick(l, "取消", "Cancel")));
        }
        set_dialog_open(&dlg, true);
    }

    fn sync_switch(&self, id: &str, label: &str, checked: bool) {
        let Some(el) = self.el(id) else { return };
        let _ = el.set_attribute("aria-label", label);
        let _ = el.set_attribute("aria-checked", bool_str(checked));
        if let Ok(input) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(el)
            && input.checked() != checked
        {
            input.set_checked(checked);
        }
    }

    fn sync_status(&mut self, announcement: &StatusAnnouncement) {
        let (target_id, rendered) = self.live_regions.route(announcement);
        let Some(region) = self.el(target_id) else {
            return;
        };
        if region.text_content().as_deref() == Some(announcement.text.as_str()) {
            region.set_text_content(Some(""));
        }
        region.set_text_content(Some(&rendered));
    }

    fn set_inert_siblings(&self, modal_open: bool) {
        for id in [
            "yejian_a11y_header",
            "yejian_a11y_nav",
            "yejian_a11y_search",
            "yejian_a11y_main",
            "yejian_a11y_drawer",
            "yejian_a11y_ink_toolbar",
            "yejian_a11y_alerts",
        ] {
            if let Some(el) = self.el(id) {
                if modal_open {
                    let _ = el.set_attribute("inert", "");
                    let _ = el.set_attribute("aria-hidden", "true");
                } else {
                    let _ = el.remove_attribute("inert");
                    let _ = el.remove_attribute("aria-hidden");
                }
            }
        }
    }

    fn focus_in_overlay(&self) -> bool {
        self.document
            .active_element()
            .is_some_and(|el| matches!(el.closest("#yejian_a11y_root"), Ok(Some(_))))
    }

    fn focus_el(&self, id: &str) {
        if let Some(el) = self.el(id)
            && let Ok(html_el) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlElement>(el)
        {
            let _ = html_el.focus();
        }
    }

    fn focus_el_if_focusable(&self, id: &str) -> bool {
        let Some(el) = self.el(id) else {
            return false;
        };
        if el.has_attribute("hidden") || el.has_attribute("disabled") {
            return false;
        }
        if let Ok(html_el) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlElement>(el) {
            let _ = html_el.focus();
            return true;
        }
        false
    }

    fn apply_panel_focus_transition(
        &self,
        from_overlay: bool,
        prev_open: Option<bool>,
        next_open: bool,
        open_target_id: &str,
        open_fallback_id: Option<&str>,
        close_target_id: &str,
    ) {
        if !from_overlay {
            return;
        }
        match panel_focus_transition(prev_open, next_open) {
            PanelFocusTransition::FocusOpen => {
                if !self.focus_el_if_focusable(open_target_id)
                    && let Some(fallback) = open_fallback_id
                {
                    self.focus_el(fallback);
                }
            }
            PanelFocusTransition::RestoreTrigger => {
                let _ = self.focus_el_if_focusable(close_target_id);
            }
            PanelFocusTransition::None => {}
        }
    }

    fn attach_escape(&self, container: &web_sys::Element, action: A11yAction) {
        let inbox = self.inbox.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
            move |ev: web_sys::KeyboardEvent| {
                if ev.key() == "Escape" && !ev.alt_key() && !ev.ctrl_key() && !ev.meta_key() {
                    ev.prevent_default();
                    ev.stop_propagation();
                    inbox.push(action.clone());
                }
            },
        );
        let _ = container.add_event_listener_with_callback(
            "keydown",
            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
        );
        cb.forget();
    }

    fn attach_roving_keydown(&self, container: &web_sys::Element, items: Vec<(String, A11yAction)>) {
        let document = self.document.clone();
        let inbox = self.inbox.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
            move |ev: web_sys::KeyboardEvent| {
                if ev.alt_key() || ev.ctrl_key() || ev.meta_key() {
                    return;
                }
                let Some(roving_key) = parse_roving_key(&ev.key()) else {
                    return;
                };
                let Some(target) = ev.target() else {
                    return;
                };
                let Ok(target_el) = wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(target)
                else {
                    return;
                };
                let target_id = target_el.id();
                let Some(current_idx) = items.iter().position(|(id, _)| *id == target_id) else {
                    return;
                };
                let Some(next_idx) = next_roving_index(current_idx, items.len(), roving_key) else {
                    return;
                };
                ev.prevent_default();
                ev.stop_propagation();
                for (idx, (id, _)) in items.iter().enumerate() {
                    if let Some(el) = document.get_element_by_id(id) {
                        let _ = el.set_attribute("tabindex", roving_tabindex(idx, next_idx));
                        if idx == next_idx
                            && let Ok(html_el) =
                                wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlElement>(el)
                        {
                            let _ = html_el.focus();
                        }
                    }
                }
                inbox.push(items[next_idx].1.clone());
            },
        );
        let _ = container.add_event_listener_with_callback(
            "keydown",
            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
        );
        cb.forget();
    }

    fn el(&self, id: &str) -> Option<web_sys::Element> {
        self.document.get_element_by_id(id)
    }

    fn ensure_el(
        &self,
        parent: &web_sys::Element,
        tag: &str,
        id: &str,
        class_name: Option<&str>,
    ) -> Option<web_sys::Element> {
        if let Some(existing) = self.el(id) {
            return Some(existing);
        }
        let el = self.document.create_element(tag).ok()?;
        let _ = el.set_attribute("id", id);
        if let Some(cls) = class_name {
            let _ = el.set_attribute("class", cls);
        }
        let _ = parent.append_child(&el);
        Some(el)
    }

    fn ensure_dialog(
        &self,
        parent: &web_sys::Element,
        id: &str,
        labelledby: &str,
        on_cancel: A11yAction,
    ) -> Option<web_sys::Element> {
        if let Some(existing) = self.el(id) {
            return Some(existing);
        }
        let el = self.document.create_element("dialog").ok()?;
        let _ = el.set_attribute("id", id);
        let _ = el.set_attribute("aria-modal", "true");
        let _ = el.set_attribute("aria-labelledby", labelledby);
        set_hidden(&el, true);
        let doc = self.document.clone();
        let inbox = self.inbox.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
            move |ev: web_sys::KeyboardEvent| {
                if ev.key() != "Escape" {
                    return;
                }
                ev.prevent_default();
                ev.stop_propagation();
                if matches!(on_cancel, A11yAction::CancelPassword) {
                    clear_input_value(&doc, "yejian_a11y_password_input");
                }
                inbox.push(on_cancel.clone());
            },
        );
        let _ = el.add_event_listener_with_callback(
            "keydown",
            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
        );
        cb.forget();
        let _ = parent.append_child(&el);
        Some(el)
    }

    fn ensure_alert(&self, parent: &web_sys::Element, id: &str) -> Option<web_sys::Element> {
        if let Some(existing) = self.el(id) {
            return Some(existing);
        }
        let el = self.document.create_element("div").ok()?;
        let _ = el.set_attribute("id", id);
        let _ = el.set_attribute("role", "alert");
        let _ = el.set_attribute("aria-live", "assertive");
        let _ = el.set_attribute("aria-atomic", "true");
        let _ = parent.append_child(&el);
        Some(el)
    }

    fn ensure_text_input(
        &self,
        parent: &web_sys::Element,
        id: &str,
        input_type: &str,
    ) -> Option<web_sys::Element> {
        if let Some(existing) = self.el(id) {
            return Some(existing);
        }
        let el = self.document.create_element("input").ok()?;
        let _ = el.set_attribute("id", id);
        let _ = el.set_attribute("type", input_type);
        let _ = el.set_attribute("class", "a11y-sr");
        let _ = parent.append_child(&el);
        Some(el)
    }

    fn ensure_button(
        &self,
        parent: &web_sys::Element,
        id: &str,
        action: A11yAction,
    ) -> Option<web_sys::Element> {
        if let Some(existing) = self.el(id) {
            return Some(existing);
        }
        let el = self.document.create_element("button").ok()?;
        let _ = el.set_attribute("id", id);
        let _ = el.set_attribute("type", "button");
        let _ = el.set_attribute("class", "a11y-sr");
        let inbox = self.inbox.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
            inbox.push(action.clone());
        });
        let _ = el.add_event_listener_with_callback("click", wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()));
        cb.forget();
        let _ = parent.append_child(&el);
        Some(el)
    }

    fn ensure_switch(
        &self,
        parent: &web_sys::Element,
        id: &str,
        make_action: fn(bool) -> A11yAction,
    ) -> Option<web_sys::Element> {
        if let Some(existing) = self.el(id) {
            return Some(existing);
        }
        let el = self.document.create_element("input").ok()?;
        let _ = el.set_attribute("id", id);
        let _ = el.set_attribute("type", "checkbox");
        let _ = el.set_attribute("role", "switch");
        let _ = el.set_attribute("class", "a11y-sr");
        let inbox = self.inbox.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
            move |ev: web_sys::Event| {
                if let Some(target) = ev.target()
                    && let Ok(input) =
                        wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(target)
                {
                    inbox.push(make_action(input.checked()));
                }
            },
        );
        let _ = el.add_event_listener_with_callback("change", wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()));
        cb.forget();
        let _ = parent.append_child(&el);
        Some(el)
    }

    fn ensure_range(
        &self,
        parent: &web_sys::Element,
        id: &str,
        min: u32,
        max: u32,
        step: u32,
        make_action: fn(u32) -> A11yAction,
    ) -> Option<web_sys::Element> {
        if let Some(existing) = self.el(id) {
            return Some(existing);
        }
        let el = self.document.create_element("input").ok()?;
        let _ = el.set_attribute("id", id);
        let _ = el.set_attribute("type", "range");
        let _ = el.set_attribute("min", &min.to_string());
        let _ = el.set_attribute("max", &max.to_string());
        let _ = el.set_attribute("step", &step.to_string());
        let _ = el.set_attribute("class", "a11y-sr");
        let inbox = self.inbox.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
            move |ev: web_sys::Event| {
                if let Some(target) = ev.target()
                    && let Ok(input) =
                        wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(target)
                    && let Ok(val) = input.value().parse::<u32>()
                {
                    inbox.push(make_action(val));
                }
            },
        );
        let _ = el.add_event_listener_with_callback("input", wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()));
        cb.forget();
        let _ = parent.append_child(&el);
        Some(el)
    }

    fn ensure_select(
        &self,
        parent: &web_sys::Element,
        id: &str,
        make_action: fn(String) -> A11yAction,
    ) -> Option<web_sys::Element> {
        if let Some(existing) = self.el(id) {
            return Some(existing);
        }
        let el = self.document.create_element("select").ok()?;
        let _ = el.set_attribute("id", id);
        let _ = el.set_attribute("class", "a11y-sr");
        let inbox = self.inbox.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
            move |ev: web_sys::Event| {
                if let Some(target) = ev.target()
                    && let Ok(select) =
                        wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlSelectElement>(target)
                {
                    inbox.push(make_action(select.value()));
                }
            },
        );
        let _ = el.add_event_listener_with_callback(
            "change",
            wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
        );
        cb.forget();
        let _ = parent.append_child(&el);
        Some(el)
    }

    fn sync_select_flat_options(
        &self,
        id: &str,
        label: &str,
        options: &[(String, String)],
        selected: &str,
    ) {
        let Some(el) = self.el(id) else {
            return;
        };
        let _ = el.set_attribute("aria-label", label);
        let mut needs_rebuild = el.child_element_count() as usize != options.len();
        if !needs_rebuild {
            let mut child = el.first_element_child();
            for (val, text) in options {
                let Some(opt) = child else {
                    needs_rebuild = true;
                    break;
                };
                if opt.get_attribute("value").as_deref() != Some(val.as_str())
                    || opt.text_content().as_deref() != Some(text.as_str())
                {
                    needs_rebuild = true;
                    break;
                }
                child = opt.next_element_sibling();
            }
        }
        if needs_rebuild {
            while let Some(child) = el.first_child() {
                let _ = el.remove_child(&child);
            }
            for (val, text) in options {
                if let Ok(opt) = self.document.create_element("option") {
                    let _ = opt.set_attribute("value", val);
                    opt.set_text_content(Some(text));
                    let _ = el.append_child(&opt);
                }
            }
        }
        if let Ok(select) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlSelectElement>(el)
            && select.value() != selected
        {
            select.set_value(selected);
        }
    }

    fn sync_select_grouped_options(
        &self,
        id: &str,
        label: &str,
        groups: &[(String, Vec<(String, String)>)],
        selected: &str,
    ) {
        let Some(el) = self.el(id) else {
            return;
        };
        let _ = el.set_attribute("aria-label", label);
        let mut needs_rebuild = el.child_element_count() as usize != groups.len();
        if !needs_rebuild {
            let mut grp_child = el.first_element_child();
            for (grp_label, opts) in groups {
                let Some(grp_el) = grp_child else {
                    needs_rebuild = true;
                    break;
                };
                if grp_el.get_attribute("label").as_deref() != Some(grp_label.as_str())
                    || grp_el.child_element_count() as usize != opts.len()
                {
                    needs_rebuild = true;
                    break;
                }
                let mut opt_child = grp_el.first_element_child();
                for (val, text) in opts {
                    let Some(opt_el) = opt_child else {
                        needs_rebuild = true;
                        break;
                    };
                    if opt_el.get_attribute("value").as_deref() != Some(val.as_str())
                        || opt_el.text_content().as_deref() != Some(text.as_str())
                    {
                        needs_rebuild = true;
                        break;
                    }
                    opt_child = opt_el.next_element_sibling();
                }
                if needs_rebuild {
                    break;
                }
                grp_child = grp_el.next_element_sibling();
            }
        }
        if needs_rebuild {
            while let Some(child) = el.first_child() {
                let _ = el.remove_child(&child);
            }
            for (grp_label, opts) in groups {
                if let Ok(grp_el) = self.document.create_element("optgroup") {
                    let _ = grp_el.set_attribute("label", grp_label);
                    for (val, text) in opts {
                        if let Ok(opt_el) = self.document.create_element("option") {
                            let _ = opt_el.set_attribute("value", val);
                            opt_el.set_text_content(Some(text));
                            let _ = grp_el.append_child(&opt_el);
                        }
                    }
                    let _ = el.append_child(&grp_el);
                }
            }
        }
        if let Ok(select) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlSelectElement>(el)
            && select.value() != selected
        {
            select.set_value(selected);
        }
    }

    fn ensure_roving_radiogroup(
        &self,
        parent: &web_sys::Element,
        id: &str,
        items: &[(String, A11yAction)],
    ) -> Option<web_sys::Element> {
        if let Some(existing) = self.el(id) {
            return Some(existing);
        }
        let group = self.ensure_el(parent, "div", id, None)?;
        let _ = group.set_attribute("role", "radiogroup");
        let mut roving = Vec::with_capacity(items.len());
        for (item_id, action) in items {
            if let Some(btn) = self.ensure_button(&group, item_id, action.clone()) {
                let _ = btn.set_attribute("role", "radio");
            }
            roving.push((item_id.clone(), action.clone()));
        }
        self.attach_roving_keydown(&group, roving);
        Some(group)
    }

    fn sync_roving_radiogroup(
        &self,
        group_id: &str,
        group_label: &str,
        items: &[(&str, &str, bool)],
        active_tabindex_idx: usize,
    ) {
        if let Some(group) = self.el(group_id) {
            let _ = group.set_attribute("aria-label", group_label);
        }
        for (idx, (id, label, checked)) in items.iter().enumerate() {
            if let Some(btn) = self.el(id) {
                btn.set_text_content(Some(label));
                let _ = btn.set_attribute("aria-checked", bool_str(*checked));
                let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_tabindex_idx));
            }
        }
    }

    fn ensure_tablist_with_panels(
        &self,
        parent: &web_sys::Element,
        tablist_id: &str,
        tabs: &[(&str, &str, A11yAction)],
    ) -> Vec<Option<web_sys::Element>> {
        let already_exists = self.el(tablist_id).is_some();
        if let Some(tablist) = self.ensure_el(parent, "div", tablist_id, None) {
            let _ = tablist.set_attribute("role", "tablist");
            let mut roving = Vec::with_capacity(tabs.len());
            for (tab_id, panel_id, action) in tabs {
                if let Some(btn) = self.ensure_button(&tablist, tab_id, action.clone()) {
                    let _ = btn.set_attribute("role", "tab");
                    let _ = btn.set_attribute("aria-controls", panel_id);
                }
                roving.push(((*tab_id).to_string(), action.clone()));
            }
            if !already_exists {
                self.attach_roving_keydown(&tablist, roving);
            }
        }
        tabs.iter()
            .map(|(tab_id, panel_id, _)| {
                let panel = self.ensure_el(parent, "div", panel_id, None)?;
                let _ = panel.set_attribute("role", "tabpanel");
                let _ = panel.set_attribute("aria-labelledby", tab_id);
                Some(panel)
            })
            .collect()
    }

    fn sync_tablist_with_panels(
        &self,
        tablist_id: &str,
        tablist_label: &str,
        tabs: &[(&str, &str, &str)],
        active_idx: usize,
    ) {
        if let Some(tablist) = self.el(tablist_id) {
            let _ = tablist.set_attribute("aria-label", tablist_label);
        }
        for (idx, (tab_id, panel_id, label)) in tabs.iter().enumerate() {
            let is_active = idx == active_idx;
            if let Some(btn) = self.el(tab_id) {
                btn.set_text_content(Some(label));
                let _ = btn.set_attribute("aria-selected", bool_str(is_active));
                let _ = btn.set_attribute("tabindex", roving_tabindex(idx, active_idx));
            }
            if let Some(panel) = self.el(panel_id) {
                set_hidden(&panel, !is_active);
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn pick<'a>(lang: Lang, zh: &'a str, en: &'a str) -> &'a str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

#[cfg(target_arch = "wasm32")]
fn bool_str(v: bool) -> &'static str {
    if v { "true" } else { "false" }
}

#[cfg(target_arch = "wasm32")]
fn set_hidden(el: &web_sys::Element, hidden: bool) {
    if hidden {
        let _ = el.set_attribute("hidden", "");
    } else {
        let _ = el.remove_attribute("hidden");
    }
}

#[cfg(target_arch = "wasm32")]
fn set_disabled(el: &web_sys::Element, disabled: bool) {
    if disabled {
        let _ = el.set_attribute("disabled", "");
    } else {
        let _ = el.remove_attribute("disabled");
    }
}

#[cfg(target_arch = "wasm32")]
fn set_dialog_open(el: &web_sys::Element, open: bool) {
    // Never `showModal()`: it would make the canvas inert, and the visible dialog is drawn there.
    // The landmarks beside this one are made inert by `set_inert_siblings` instead.
    set_hidden(el, !open);
    if open {
        let _ = el.set_attribute("open", "");
    } else {
        let _ = el.remove_attribute("open");
    }
}

#[cfg(target_arch = "wasm32")]
fn clear_input_value(doc: &web_sys::Document, id: &str) {
    if let Some(el) = doc.get_element_by_id(id)
        && let Ok(inp) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(el)
    {
        inp.set_value("");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_snapshot() -> A11ySnapshot {
        A11ySnapshot {
            garden: None,
            lang: Lang::En,
            brand_collapsed: false,
            has_doc: true,
            doc_name: "sample.pdf".into(),
            page_count: 5,
            current_page: 1,
            zoom_percent: 100,
            ink_active: false,
            nav_drawer_open: false,
            nav_tab: A11yNavTab::Outline,
            nav: NavSnapshot::default(),
            search_open: false,
            search: SearchSnapshot::default(),
            current_page_bookmarked: false,
            rotation_degrees: 0,
            ink_toolbar: InkToolbarSnapshot::default(),
            clear_page_confirm: None,
            drawer_open: false,
            drawer_tab: A11yDrawerTab::Backdrop,
            background_id: "sea_salt".into(),
            ink_id: "original".into(),
            preserve_images: true,
            adapt_diagrams: false,
            clarity_percent: [100, 100, 0],
            tone: yejian_core::UiTone::Auto,
            ui_scale_percent: 100,
            script_subtitle: true,
            pencil_writes: true,
            single_key_shortcuts: true,
            backup_stroke_count: 0,
            flight_open: false,
            flight_flying: false,
            flight_modal: FlightModalSnapshot::default(),
            password_modal: None,
            print_open: false,
            print_busy: false,
            storage_error: None,
            bookmark_undo: None,
            failed_pages: Vec::new(),
            loading: false,
            status_announcement: StatusAnnouncement::default(),
            visible_pages: vec![PageTextSection {
                page: 1,
                text: "Hello world".into(),
            }],
        }
    }

    #[test]
    fn inbox_pushes_and_drains_in_order() {
        let inbox = A11yInbox::default();
        inbox.push(A11yAction::OpenSample);
        inbox.push(A11yAction::NextPage);
        inbox.push(A11yAction::SetZoomPercent(150));

        let drained = inbox.drain();
        assert_eq!(
            drained,
            vec![
                A11yAction::OpenSample,
                A11yAction::NextPage,
                A11yAction::SetZoomPercent(150),
            ]
        );
        assert!(inbox.drain().is_empty());
    }

    #[test]
    fn noop_bridge_diffs_identical_snapshots() {
        let mut bridge = A11yBridge::noop();
        let snap = sample_snapshot();
        bridge.sync(&snap);
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 1);

        let mut updated = snap.clone();
        updated.current_page = 2;
        bridge.sync(&updated);
        assert_eq!(bridge.sync_count(), 2);
        assert_eq!(bridge.last_snapshot().unwrap().current_page, 2);
    }

    #[test]
    fn normalize_page_text_preserves_paragraphs_and_collapses_lines() {
        let raw = "  Line one  \n  line two\n\n\n  Second paragraph  \n";
        assert_eq!(normalize_page_text(raw), "Line one line two\n\nSecond paragraph");
    }

    #[test]
    fn empty_page_uses_localized_fallback_description() {
        let sec = PageTextSection {
            page: 3,
            text: "   ".into(),
        };
        assert!(resolved_page_text(&sec, Lang::En).contains("Page 3"));
        assert!(resolved_page_text(&sec, Lang::En).contains("scanned"));
        assert!(resolved_page_text(&sec, Lang::Zh).contains("第 3 页"));
        assert_eq!(page_section_label(3, Lang::En), "Page 3");
        assert_eq!(page_section_label(3, Lang::Zh), "第 3 页");
    }

    #[test]
    fn hayro_extract_page_text_produces_section_text_for_sample_pdf() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../media/demo/nahan-luxun.pdf"
        );
        let bytes = std::fs::read(path).expect("sample PDF should exist");
        let engine = yejian_core::PdfEngine::hayro_only();
        let doc = engine
            .open_bytes(bytes, "nahan-luxun.pdf", None)
            .expect("sample PDF should open with Hayro");
        assert!(doc.page_count() >= 1);
        let extracted = doc
            .extract_page_text(1)
            .expect("extract_page_text should succeed on page 1");
        let normalized = normalize_page_text(&extracted.text);
        let sec = PageTextSection {
            page: 1,
            text: normalized,
        };
        assert!(!resolved_page_text(&sec, Lang::Zh).is_empty());
    }

    #[test]
    fn inbox_preserves_order_for_all_new_overlay_and_modal_actions() {
        let inbox = A11yInbox::default();
        let expected = vec![
            A11yAction::SubmitPassword("secret".into()),
            A11yAction::CancelPassword,
            A11yAction::SelectInkBrush(2),
            A11yAction::ToggleInkEraser,
            A11yAction::SelectInkSize(0),
            A11yAction::InkUndo,
            A11yAction::InkRedo,
            A11yAction::RequestClearPage,
            A11yAction::ConfirmClearPage,
            A11yAction::CancelClearPage,
            A11yAction::CloseInk,
            A11yAction::RetryStorageSave,
            A11yAction::ExportInkBackup,
            A11yAction::ImportInkBackup,
            A11yAction::DismissStorageError,
            A11yAction::RetryPageRender(3),
            A11yAction::JumpToPage(4),
            A11yAction::CloseDocument,
            A11yAction::SetSingleKeyShortcuts(false),
            A11yAction::SelectFlightTab(A11yFlightTab::Log),
            A11yAction::FlightTakeoff,
            A11yAction::FlightTogglePause,
            A11yAction::FlightEnd,
            A11yAction::FlightExportMarkdown,
            A11yAction::CloseFlight,
        ];
        for act in &expected {
            inbox.push(act.clone());
        }
        assert_eq!(inbox.drain(), expected);
        assert!(inbox.drain().is_empty());
    }

    #[test]
    fn noop_bridge_diffs_every_new_overlay_and_setting_field() {
        let mut bridge = A11yBridge::noop();
        let mut snap = sample_snapshot();
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 1);

        // Password modal open + error update
        snap.password_modal = Some(PasswordModalSnapshot {
            file_name: "locked.pdf".into(),
            error_message: None,
        });
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 2);
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 2);

        snap.password_modal.as_mut().unwrap().error_message = Some("Wrong password".into());
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 3);
        snap.password_modal = None;
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 4);

        // Ink toolbar & Clear Page confirmation
        snap.ink_active = true;
        snap.ink_toolbar = InkToolbarSnapshot {
            brush: 4,
            erasing: false,
            size: 2,
            can_undo: true,
            can_redo: false,
            page_stroke_count: 3,
        };
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 5);

        snap.clear_page_confirm = Some(ClearPageConfirmSnapshot {
            page: 1,
            stroke_count: 3,
        });
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 6);
        snap.clear_page_confirm = None;
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 7);

        // Storage error banner
        snap.storage_error = Some(StorageErrorSnapshot {
            idb_unavailable: false,
            detail: "QuotaExceededError".into(),
        });
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 8);
        snap.storage_error = None;
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 9);

        // Failed page render
        snap.failed_pages = vec![FailedPageSnapshot {
            page: 2,
            error: "decode error".into(),
        }];
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 10);

        // Single-key shortcuts & backup stroke count
        snap.single_key_shortcuts = false;
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 11);
        snap.backup_stroke_count = 12;
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 12);

        // Focus Flight modal
        snap.flight_open = true;
        snap.flight_modal = FlightModalSnapshot {
            tab: A11yFlightTab::Flight,
            from_iata: "PVG".into(),
            to_iata: "NRT".into(),
            duration_mins: 45,
            paused: false,
            remaining_secs: 2700,
            has_landed: false,
            record_count: 2,
            ..Default::default()
        };
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 13);
    }

    #[test]
    fn modal_state_transitions_prioritize_and_restore_focus() {
        let mut snap = sample_snapshot();
        assert_eq!(snap.active_modal(), None);

        // Opening Focus Flight moves focus to Flight dialog.
        snap.flight_open = true;
        assert_eq!(snap.active_modal(), Some(A11yModalKind::Flight));
        assert_eq!(
            modal_focus_transition(None, snap.active_modal()),
            ModalFocusTransition::FocusDialog(A11yModalKind::Flight)
        );
        // Same modal staying open produces no focus transition.
        assert_eq!(
            modal_focus_transition(Some(A11yModalKind::Flight), snap.active_modal()),
            ModalFocusTransition::None
        );

        // Clear Page takes precedence over Flight; Password takes precedence over both.
        snap.clear_page_confirm = Some(ClearPageConfirmSnapshot {
            page: 1,
            stroke_count: 2,
        });
        assert_eq!(snap.active_modal(), Some(A11yModalKind::ClearPage));
        assert_eq!(
            modal_focus_transition(Some(A11yModalKind::Flight), snap.active_modal()),
            ModalFocusTransition::FocusDialog(A11yModalKind::ClearPage)
        );

        snap.password_modal = Some(PasswordModalSnapshot {
            file_name: "secret.pdf".into(),
            error_message: None,
        });
        assert_eq!(snap.active_modal(), Some(A11yModalKind::Password));
        assert_eq!(
            modal_focus_transition(Some(A11yModalKind::ClearPage), snap.active_modal()),
            ModalFocusTransition::FocusDialog(A11yModalKind::Password)
        );

        // Closing all modals restores focus to the closed modal's trigger.
        snap.password_modal = None;
        snap.clear_page_confirm = None;
        snap.flight_open = false;
        assert_eq!(snap.active_modal(), None);
        assert_eq!(
            modal_focus_transition(Some(A11yModalKind::Password), snap.active_modal()),
            ModalFocusTransition::RestoreFocus {
                closed: A11yModalKind::Password
            }
        );

        assert_eq!(
            fallback_focus_target(A11yModalKind::Password, false),
            "yejian_a11y_open_btn"
        );
        assert_eq!(
            fallback_focus_target(A11yModalKind::ClearPage, true),
            "yejian_a11y_ink_clear"
        );
        assert_eq!(
            fallback_focus_target(A11yModalKind::ClearPage, false),
            "yejian_a11y_ink_toggle"
        );
        assert_eq!(
            fallback_focus_target(A11yModalKind::Flight, false),
            "yejian_a11y_flight_btn"
        );
        assert_eq!(
            fallback_focus_target(A11yModalKind::Print, false),
            "yejian_a11y_print_btn"
        );
        assert_eq!(
            dialog_initial_focus_target(A11yModalKind::Print),
            "yejian_a11y_print_now"
        );
        snap.print_open = true;
        assert_eq!(snap.active_modal(), Some(A11yModalKind::Print));
        snap.print_open = false;
    }

    #[test]
    fn roving_keyboard_navigation_wraps_and_jumps_endpoints() {
        assert_eq!(parse_roving_key("ArrowLeft"), Some(RovingKey::Prev));
        assert_eq!(parse_roving_key("ArrowUp"), Some(RovingKey::Prev));
        assert_eq!(parse_roving_key("ArrowRight"), Some(RovingKey::Next));
        assert_eq!(parse_roving_key("ArrowDown"), Some(RovingKey::Next));
        assert_eq!(parse_roving_key("Home"), Some(RovingKey::First));
        assert_eq!(parse_roving_key("End"), Some(RovingKey::Last));
        assert_eq!(parse_roving_key("Tab"), None);

        assert_eq!(next_roving_index(0, 3, RovingKey::Prev), Some(2));
        assert_eq!(next_roving_index(2, 3, RovingKey::Next), Some(0));
        assert_eq!(next_roving_index(1, 4, RovingKey::First), Some(0));
        assert_eq!(next_roving_index(1, 4, RovingKey::Last), Some(3));
        assert_eq!(next_roving_index(0, 0, RovingKey::Next), None);

        assert_eq!(roving_tabindex(1, 1), "0");
        assert_eq!(roving_tabindex(0, 1), "-1");
    }

    #[test]
    fn status_announcement_increments_seq_for_repeated_messages_and_alternates_zwsp() {
        let mut ann = StatusAnnouncement::default();
        assert_eq!(ann.seq, 0);

        // Blank messages do not advance the sequence.
        ann.enqueue("   ", false);
        assert_eq!(ann.seq, 0);

        ann.enqueue("Zoom 120%", false);
        assert_eq!(ann.seq, 1);
        assert_eq!(ann.text, "Zoom 120%");
        assert!(!ann.assertive);

        // Repeating the exact same text still increments `seq`.
        ann.enqueue("Zoom 120%", false);
        assert_eq!(ann.seq, 2);
        assert_eq!(ann.text, "Zoom 120%");

        ann.enqueue("Wrong password.", true);
        assert_eq!(ann.seq, 3);
        assert!(ann.assertive);

        let first = format_live_region_text("Zoom 120%", None);
        assert_eq!(first, "Zoom 120%");
        let second = format_live_region_text("Zoom 120%", Some(&first));
        assert_eq!(second, "Zoom 120%\u{200B}");
        let third = format_live_region_text("Zoom 120%", Some(&second));
        assert_eq!(third, "Zoom 120%");
    }

    #[test]
    fn noop_bridge_diffs_search_and_nav_snapshots() {
        let mut bridge = A11yBridge::noop();
        let mut snap = sample_snapshot();
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 1);

        // Opening search and populating hits increments sync count.
        snap.search_open = true;
        snap.search = SearchSnapshot {
            query: "rust".into(),
            case_sensitive: true,
            regex: false,
            searching: false,
            searched_pages: 5,
            total_pages: 5,
            completed: true,
            total_matches: 2,
            active_hit_idx: 0,
            show_snippets: true,
            error: None,
            hits: vec![
                SearchHitSnapshot {
                    page: 1,
                    snippet: "Hello rust world".into(),
                    page_matches: 1,
                },
                SearchHitSnapshot {
                    page: 4,
                    snippet: "More rust text".into(),
                    page_matches: 1,
                },
            ],
        };
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 2);
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 2);

        snap.search.active_hit_idx = 1;
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 3);

        snap.search.error = Some("invalid regex".into());
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 4);

        // Opening navigator and updating outline / bookmarks increments sync count.
        snap.nav_drawer_open = true;
        snap.nav = NavSnapshot {
            has_outline: true,
            outline_items: vec![OutlineItemSnapshot {
                path: "0".into(),
                title: "Chapter 1".into(),
                page: Some(1),
                depth: 0,
                has_children: true,
                expanded: true,
                is_current: true,
            }],
            bookmarks: vec![BookmarkItemSnapshot {
                id: "bm-1".into(),
                page: 2,
                title: "Key passage".into(),
                is_current: false,
            }],
        };
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 5);
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 5);

        snap.nav.outline_items[0].expanded = false;
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 6);

        snap.nav.bookmarks.clear();
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 7);
    }

    #[test]
    fn inbox_preserves_order_for_search_and_navigator_actions() {
        let inbox = A11yInbox::default();
        let expected = vec![
            A11yAction::ToggleSearch,
            A11yAction::SetSearchQuery("chapter".into()),
            A11yAction::ToggleSearchCaseSensitive,
            A11yAction::ToggleSearchRegex,
            A11yAction::SearchSubmit { reverse: false },
            A11yAction::NextSearchHit,
            A11yAction::PrevSearchHit,
            A11yAction::ToggleSearchSnippets,
            A11yAction::JumpToSearchHit(1),
            A11yAction::CloseSearch,
            A11yAction::ToggleNavDrawer,
            A11yAction::SelectNavTab(A11yNavTab::Outline),
            A11yAction::ToggleOutlineExpanded("0.1".into()),
            A11yAction::SelectNavTab(A11yNavTab::Bookmarks),
            A11yAction::RemoveBookmark("bm-42".into()),
            A11yAction::CloseNavDrawer,
        ];
        for act in &expected {
            inbox.push(act.clone());
        }
        assert_eq!(inbox.drain(), expected);
        assert!(inbox.drain().is_empty());
    }

    #[test]
    fn bookmark_rename_and_undo_a11y_labels_and_actions_localize_zh_and_en() {
        let bm = BookmarkItemSnapshot {
            id: "bm-9".into(),
            page: 9,
            title: "Methodology".into(),
            is_current: false,
        };
        assert_eq!(
            format_bookmark_rename_input_label(&bm, Lang::En),
            "Bookmark title for page 9"
        );
        assert_eq!(
            format_bookmark_rename_input_label(&bm, Lang::Zh),
            "第 9 页书签名称"
        );
        assert_eq!(
            format_bookmark_rename_button_label(&bm, Lang::En),
            "Save title for page 9 bookmark"
        );
        assert_eq!(
            format_bookmark_rename_button_label(&bm, Lang::Zh),
            "保存第 9 页书签名称"
        );

        let custom_undo = BookmarkUndoSnapshot {
            page: 9,
            title: "Methodology".into(),
        };
        assert_eq!(
            format_bookmark_undo_message(&custom_undo, Lang::En),
            "Removed bookmark on page 9: Methodology"
        );
        assert_eq!(
            format_bookmark_undo_message(&custom_undo, Lang::Zh),
            "已移除第 9 页书签：Methodology"
        );

        let default_undo = BookmarkUndoSnapshot {
            page: 9,
            title: "Page 9".into(),
        };
        assert_eq!(
            format_bookmark_undo_message(&default_undo, Lang::En),
            "Removed bookmark on page 9"
        );
        assert_eq!(
            format_bookmark_undo_message(&default_undo, Lang::Zh),
            "已移除第 9 页书签"
        );

        let inbox = A11yInbox::default();
        inbox.push(A11yAction::RenameBookmark {
            id: "bm-9".into(),
            title: "Results".into(),
        });
        inbox.push(A11yAction::UndoBookmarkDelete);
        inbox.push(A11yAction::DismissBookmarkUndo);
        assert_eq!(
            inbox.drain(),
            vec![
                A11yAction::RenameBookmark {
                    id: "bm-9".into(),
                    title: "Results".into(),
                },
                A11yAction::UndoBookmarkDelete,
                A11yAction::DismissBookmarkUndo,
            ]
        );
    }

    #[test]
    fn panel_focus_transition_handles_open_close_and_steady_states() {
        assert_eq!(panel_focus_transition(None, false), PanelFocusTransition::None);
        assert_eq!(panel_focus_transition(None, true), PanelFocusTransition::None);
        assert_eq!(panel_focus_transition(Some(false), false), PanelFocusTransition::None);
        assert_eq!(panel_focus_transition(Some(true), true), PanelFocusTransition::None);
        assert_eq!(
            panel_focus_transition(Some(false), true),
            PanelFocusTransition::FocusOpen
        );
        assert_eq!(
            panel_focus_transition(Some(true), false),
            PanelFocusTransition::RestoreTrigger
        );

        assert_eq!(
            nav_tab_element_id(A11yNavTab::Outline),
            "yejian_a11y_nav_tab_outline"
        );
        assert_eq!(
            nav_tab_element_id(A11yNavTab::Bookmarks),
            "yejian_a11y_nav_tab_bookmarks"
        );
        // Roving tabindex over 2 navigator tabs wraps on arrows and respects Home/End.
        assert_eq!(next_roving_index(0, 2, RovingKey::Next), Some(1));
        assert_eq!(next_roving_index(1, 2, RovingKey::Next), Some(0));
        assert_eq!(next_roving_index(0, 2, RovingKey::Prev), Some(1));
        assert_eq!(next_roving_index(1, 2, RovingKey::First), Some(0));
        assert_eq!(next_roving_index(0, 2, RovingKey::Last), Some(1));
    }

    #[test]
    fn search_and_navigator_label_formatters_localize_zh_and_en() {
        let mut search = SearchSnapshot {
            searching: true,
            searched_pages: 16,
            total_pages: 48,
            ..Default::default()
        };
        assert_eq!(format_search_summary(&search, Lang::Zh), "正在查找… 16 / 48 页");
        assert_eq!(
            format_search_summary(&search, Lang::En),
            "Searching… 16 / 48 pages"
        );

        search.searching = false;
        search.completed = true;
        assert!(format_search_summary(&search, Lang::Zh).contains("未找到"));
        assert!(format_search_summary(&search, Lang::En).contains("No matches"));

        let hit = SearchHitSnapshot {
            page: 3,
            snippet: "sample snippet".into(),
            page_matches: 2,
        };
        search.hits = vec![hit.clone()];
        search.total_matches = 2;
        assert!(format_search_summary(&search, Lang::Zh).contains("第 1 / 1 处"));
        assert!(format_search_summary(&search, Lang::En).contains("Match 1 of 1"));
        assert!(format_search_hit_label(&hit, 0, 1, Lang::Zh).contains("第 3 页"));
        assert!(format_search_hit_label(&hit, 0, 1, Lang::En).contains("page 3"));

        assert_eq!(
            format_search_completed_announcement(0, 0, None, Lang::En),
            "No matches found"
        );
        assert_eq!(
            format_search_completed_announcement(0, 0, None, Lang::Zh),
            "未找到匹配项"
        );
        assert_eq!(
            format_search_completed_announcement(1, 1, Some(3), Lang::En),
            "Found 1 match, on page 3"
        );
        assert!(
            format_search_completed_announcement(5, 8, Some(2), Lang::Zh)
                .contains("找到 8 处匹配")
        );
        assert_eq!(
            format_search_hit_announcement(1, 4, 7, Lang::En),
            "Match 2 of 4, page 7"
        );
        assert_eq!(
            format_search_hit_announcement(1, 4, 7, Lang::Zh),
            "第 2 / 4 处匹配，第 7 页"
        );

        let outline_item = OutlineItemSnapshot {
            path: "0.1".into(),
            title: "Section A".into(),
            page: Some(5),
            depth: 1,
            has_children: true,
            expanded: false,
            is_current: true,
        };
        assert_eq!(
            format_outline_jump_label(&outline_item, Lang::En),
            "Level 2, Section A, page 5"
        );
        assert_eq!(
            format_outline_jump_label(&outline_item, Lang::Zh),
            "第 2 级，Section A，第 5 页"
        );
        assert_eq!(
            format_outline_toggle_label(&outline_item, Lang::En),
            "Expand Section A"
        );
        assert_eq!(
            format_outline_toggle_label(&outline_item, Lang::Zh),
            "展开 Section A"
        );

        let bm_custom = BookmarkItemSnapshot {
            id: "b1".into(),
            page: 9,
            title: "Preface".into(),
            is_current: false,
        };
        assert_eq!(
            format_bookmark_jump_label(&bm_custom, Lang::En),
            "Go to page 9: Preface"
        );
        assert_eq!(
            format_bookmark_delete_label(&bm_custom, Lang::En),
            "Delete bookmark for page 9: Preface"
        );
        assert_eq!(
            format_bookmark_delete_label(&bm_custom, Lang::Zh),
            "删除第 9 页书签：Preface"
        );

        let bm_default = BookmarkItemSnapshot {
            id: "b2".into(),
            page: 4,
            title: "Page 4".into(),
            is_current: true,
        };
        assert_eq!(
            format_bookmark_jump_label(&bm_default, Lang::En),
            "Go to page 4"
        );
        assert_eq!(
            format_bookmark_delete_label(&bm_default, Lang::Zh),
            "删除第 4 页书签"
        );
    }

    #[test]
    fn dual_live_region_routes_polite_and_assertive_independently() {
        assert_eq!(live_region_target_id(false), "yejian_a11y_status");
        assert_eq!(live_region_target_id(true), "yejian_a11y_alert");

        let mut tracker = LiveRegionTracker::default();
        let mut ann = StatusAnnouncement::default();

        ann.enqueue("Page 2", false);
        assert_eq!(
            tracker.route(&ann),
            ("yejian_a11y_status", "Page 2".to_string())
        );

        // Assertive announcement routes to #yejian_a11y_alert without disturbing polite history.
        ann.enqueue("Wrong password.", true);
        assert_eq!(
            tracker.route(&ann),
            ("yejian_a11y_alert", "Wrong password.".to_string())
        );

        // Repeating the same polite message still alternates ZWSP because polite state is tracked separately.
        ann.enqueue("Page 2", false);
        assert_eq!(
            tracker.route(&ann),
            ("yejian_a11y_status", "Page 2\u{200B}".to_string())
        );

        // Repeating the same assertive message alternates ZWSP independently.
        ann.enqueue("Wrong password.", true);
        assert_eq!(
            tracker.route(&ann),
            ("yejian_a11y_alert", "Wrong password.\u{200B}".to_string())
        );
    }

    #[test]
    fn ink_brush_roving_state_preserves_tabindex_while_erasing() {
        let count = crate::ink::BRUSHES.len();
        assert!(count >= 3);

        // Drawing mode: brush 2 is checked and focusable.
        assert_eq!(ink_brush_roving_state(2, false, 2, count), (true, "0"));
        assert_eq!(ink_brush_roving_state(2, false, 0, count), (false, "-1"));

        // Eraser mode: no brush is checked, yet brush 2 remains tabindex="0" for keyboard re-entry.
        for i in 0..count {
            let (checked, tabindex) = ink_brush_roving_state(2, true, i, count);
            assert!(!checked, "no brush should be aria-checked while erasing");
            assert_eq!(tabindex, if i == 2 { "0" } else { "-1" });
        }

        // Out-of-bounds brush index clamps to the last brush.
        assert_eq!(
            ink_brush_roving_state(99, true, count - 1, count),
            (false, "0")
        );
    }

    #[test]
    fn flight_modal_snapshot_equality_and_action_dispatch_coverage() {
        let inbox = A11yInbox::default();
        let flight_actions = vec![
            A11yAction::SelectFlightTab(A11yFlightTab::Flight),
            A11yAction::FlightSetFrom("PEK".into()),
            A11yAction::FlightSetTo("LHR".into()),
            A11yAction::FlightSwapRoute,
            A11yAction::FlightRandomRoute,
            A11yAction::FlightToggleMystery,
            A11yAction::FlightMatchDuration,
            A11yAction::FlightSetDuration(60),
            A11yAction::FlightSetTag(FocusTag::Research),
            A11yAction::FlightSetSeatsOpen(true),
            A11yAction::FlightSetSeat("1A".into()),
            A11yAction::FlightSetAutoHide(false),
            A11yAction::FlightTakeoff,
            A11yAction::FlightSetWindowView(true),
            A11yAction::FlightTogglePause,
            A11yAction::FlightRequestAbort,
            A11yAction::FlightCancelAbort,
            A11yAction::FlightConfirmDivert,
            A11yAction::FlightConfirmDiscard,
            A11yAction::FlightLandedCollect,
            A11yAction::FlightLandedOpenPassport,
            A11yAction::FlightDeleteRecord("rec-1".into()),
            A11yAction::FlightExportMarkdown,
            A11yAction::FlightSetSoundEnabled(true),
            A11yAction::FlightSetSoundVolume(70),
            A11yAction::FlightSetSoundCabin(true),
            A11yAction::FlightSetSoundReading(false),
            A11yAction::FlightPreviewCue(Cue::Boarding),
            A11yAction::FlightPreviewCue(Cue::Timer),
        ];
        for act in &flight_actions {
            inbox.push(act.clone());
        }
        assert_eq!(inbox.drain(), flight_actions);

        let mut bridge = A11yBridge::noop();
        let mut snap = sample_snapshot();
        snap.flight_open = true;
        bridge.sync(&snap);
        let base_count = bridge.sync_count();

        snap.flight_modal.seat = "1A".into();
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), base_count + 1);

        snap.flight_modal.mystery_mode = true;
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), base_count + 2);

        snap.flight_modal.confirm_abort = true;
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), base_count + 3);

        snap.flight_modal.sound.enabled = true;
        snap.flight_modal.sound.volume = 55;
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), base_count + 4);

        snap.flight_modal.records.push(FlightRecordSnapshot {
            id: "rec-1".into(),
            flight_number: "YJ101".into(),
            from_iata: "PVG".into(),
            to_iata: "NRT".into(),
            seat: "3A".into(),
            tag: FocusTag::DeepRead,
            date: "2026-12-23".into(),
            actual_mins: 45,
            distance_km_rounded: 1794,
            pages_read: 12,
            completed: true,
            doc_title: Some("Sample".into()),
        });
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), base_count + 5);

        // Identical snapshot does not trigger a resync.
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), base_count + 5);
    }

    fn sample_garden_snapshot() -> GardenSnapshot {
        GardenSnapshot {
            preview: None,
            buddy_position: (100, 100),
            pet: None,
            tab: A11yGardenTab::Care,
            pick: Kind::Budi,
            stage_zoom_percent: 100,
            buddy: true,
            buddy_enabled: true,
            hidden_today: false,
            buddy_scale_percent: 100,
            reduced: false,
            save_failed: false,
            confirm_reset: false,
            message: None,
            active_game: None,
        }
    }

    #[test]
    fn garden_focus_transfers_only_when_controls_change() {
        let start = sample_garden_snapshot();
        let mut current = start.clone();
        current.active_game = Some(GardenGameSnapshot::Catch {
            score: 0, remaining_secs: 30, streak: 0, leaf_percent: 50, prize: None,
        });
        assert_eq!(garden_focus_target(&start, &current), Some("yejian_pet_catch_left"));
        assert_eq!(garden_focus_target(&current, &current), None);
        assert_eq!(garden_focus_target(&current, &start), Some("yejian_pet_start_catch"));
        current.active_game = None;
        current.preview = Some(("Scarf".into(), 10, 2));
        assert_eq!(garden_focus_target(&start, &current), Some("yejian_pet_cancel"));
    }

    #[test]
    fn garden_modal_priority_focus_transitions_and_targets() {
        let mut snap = sample_snapshot();
        assert_eq!(snap.active_modal(), None);

        // Opening Pet Garden makes Garden the active modal.
        snap.garden = Some(sample_garden_snapshot());
        assert_eq!(snap.active_modal(), Some(A11yModalKind::Garden));
        assert_eq!(
            modal_focus_transition(None, snap.active_modal()),
            ModalFocusTransition::FocusDialog(A11yModalKind::Garden)
        );
        assert_eq!(
            dialog_initial_focus_target(A11yModalKind::Garden),
            "yejian_pet_close"
        );
        assert_eq!(
            fallback_focus_target(A11yModalKind::Garden, false),
            "yejian_pet_toggle"
        );
        assert_eq!(
            fallback_focus_target(A11yModalKind::Garden, true),
            "yejian_pet_toggle"
        );

        // Flight, ClearPage, and Password all take priority over Garden.
        snap.flight_open = true;
        assert_eq!(snap.active_modal(), Some(A11yModalKind::Flight));
        assert_eq!(
            modal_focus_transition(Some(A11yModalKind::Garden), snap.active_modal()),
            ModalFocusTransition::FocusDialog(A11yModalKind::Flight)
        );

        snap.clear_page_confirm = Some(ClearPageConfirmSnapshot {
            page: 1,
            stroke_count: 1,
        });
        assert_eq!(snap.active_modal(), Some(A11yModalKind::ClearPage));

        snap.password_modal = Some(PasswordModalSnapshot {
            file_name: "locked.pdf".into(),
            error_message: None,
        });
        assert_eq!(snap.active_modal(), Some(A11yModalKind::Password));

        // Closing higher-priority modals falls back to Garden, then None restores focus to toggle.
        snap.password_modal = None;
        snap.clear_page_confirm = None;
        snap.flight_open = false;
        assert_eq!(snap.active_modal(), Some(A11yModalKind::Garden));

        snap.garden = None;
        assert_eq!(snap.active_modal(), None);
        assert_eq!(
            modal_focus_transition(Some(A11yModalKind::Garden), snap.active_modal()),
            ModalFocusTransition::RestoreFocus {
                closed: A11yModalKind::Garden
            }
        );
    }

    #[test]
    fn noop_bridge_diffs_garden_snapshot_state() {
        let mut bridge = A11yBridge::noop();
        let mut snap = sample_snapshot();
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 1);

        // Open Pet Garden
        snap.garden = Some(sample_garden_snapshot());
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 2);
        // Identical snapshot does not re-sync
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 2);

        // Tab switch
        snap.garden.as_mut().unwrap().tab = A11yGardenTab::Badges;
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 3);

        // Pet reply message sequence update (even if text repeats, new seq triggers sync)
        snap.garden.as_mut().unwrap().message = Some((1, "Yum!".into()));
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 4);
        snap.garden.as_mut().unwrap().message = Some((2, "Yum!".into()));
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 5);

        // Storage save failure alert
        snap.garden.as_mut().unwrap().save_failed = true;
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 6);

        // Throttled Dew catch state
        snap.garden.as_mut().unwrap().active_game = Some(GardenGameSnapshot::Catch {
            score: 5,
            remaining_secs: 20,
            streak: 3,
            leaf_percent: 50,
            prize: None,
        });
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 7);
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 7);

        // Close Garden
        snap.garden = None;
        bridge.sync(&snap);
        assert_eq!(bridge.sync_count(), 8);
    }

    #[test]
    fn garden_tab_index_roundtrip() {
        for (i, tab) in A11yGardenTab::ALL.into_iter().enumerate() {
            assert_eq!(tab.index(), i);
            assert_eq!(A11yGardenTab::from_index(i), tab);
            assert!(!tab.tab_id().is_empty());
            assert!(!tab.panel_id().is_empty());
        }
    }
}
