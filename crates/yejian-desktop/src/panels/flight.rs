//! Focus Flight (专注飞行) — Liquid Glass boarding pass, interactive offline vector
//! world route map, cabin seat picker, live flight telemetry HUD, passport stamps,
//! and flight log.
//!
//! Shared file-for-file between `yejian-desktop` and `yejian-web` (zero `std::time::Instant`,
//! zero direct filesystem / dialog calls — all persistence and exports flow through
//! [`FlightUiAction`]).

use std::collections::BTreeSet;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};
use yejian_core::{
    AIRPORTS, Airport, CABIN_SEATS, CabinClass, FlightLogState, FlightRecord, FlyerTier, FocusTag,
    NewFlightRecord, PassportStamp, cabin_for_seat, compute_flight_telemetry,
    current_flight_timestamp, current_unix_secs_f64, default_arrival_airport,
    default_departure_airport, export_flight_log_markdown, find_airport, find_seat,
    generate_flight_number, great_circle_distance_km, recommended_focus_minutes,
    suggest_destination_for_duration,
};

use crate::glass::Surface;
use crate::i18n::tr;
use crate::style::art::Panorama;
#[path = "flight/listening.rs"]
mod listening;
use crate::glass_ui;
use crate::icons::{IconKind, draw_yejian_seal, paint_icon};
use crate::style::{YejianPalette, floating_glass, kai};

/// Active tab inside the Focus Flight modal (`G`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FlightModalTab {
    #[default]
    Flight,
    Passport,
    Log,
    Sound,
}

/// Active document context attached to a newly boarded Focus Flight.
#[derive(Debug, Clone, Default)]
pub struct FlightDocContext {
    pub doc_key: Option<String>,
    pub doc_title: Option<String>,
    pub current_page: Option<u32>,
}

/// Live in-flight focus session.
#[derive(Debug, Clone)]
pub struct ActiveFlight {
    pub flight_number: String,
    pub from_iata: String,
    pub to_iata: String,
    pub seat: String,
    pub cabin: CabinClass,
    pub tag: FocusTag,
    pub doc_key: Option<String>,
    pub doc_title: Option<String>,
    pub started_at_iso: String,
    pub planned_secs: f64,
    pub accumulated_secs: f64,
    pub last_tick_unix: Option<f64>,
    pub paused: bool,
    pub mystery: bool,
    pub distance_km: f64,
    pub visited_pages: BTreeSet<u32>,
    pub confirm_abort: bool,
}

impl ActiveFlight {
    pub fn progress(&self) -> f64 {
        if self.planned_secs <= 0.0 {
            1.0
        } else {
            (self.accumulated_secs / self.planned_secs).clamp(0.0, 1.0)
        }
    }

    pub fn remaining_secs(&self) -> u64 {
        (self.planned_secs - self.accumulated_secs).max(0.0).ceil() as u64
    }

    #[allow(clippy::wrong_self_convention)]
    pub fn from_airport(&self) -> &'static Airport {
        find_airport(&self.from_iata).unwrap_or_else(default_departure_airport)
    }

    pub fn to_airport(&self) -> &'static Airport {
        find_airport(&self.to_iata).unwrap_or_else(default_arrival_airport)
    }
}

/// Arrival celebration state shown immediately after completing a Focus Flight.
#[derive(Debug, Clone)]
pub struct LandedSummary {
    pub record: FlightRecord,
    pub is_new_city: bool,
    pub prev_tier: FlyerTier,
    pub new_tier: FlyerTier,
}

/// Actions emitted by Focus Flight UI for the host (`yejian-desktop` or `yejian-web`) to persist.
#[derive(Debug, Clone)]
pub enum FlightUiAction {
    PersistLog,
    ExportMarkdown(String),
    Toast(String),
}

/// Viewport corner where the floating Focus Flight mini HUD docks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudDockCorner {
    BottomLeft,
    TopLeft,
    TopRight,
    BottomRight,
}

impl HudDockCorner {
    /// Minimum top clearance so the HUD never overlaps the 58 px floating top bar.
    pub const TOP_CLEARANCE: f32 = 68.0;
    /// Horizontal margin from the viewport edges.
    pub const EDGE_INSET: f32 = 16.0;
    /// Bottom clearance on narrow viewports so the navigation pill stays reachable.
    pub const NARROW_BOTTOM_CLEARANCE: f32 = 86.0;
    /// Bottom clearance on wide viewports.
    pub const WIDE_BOTTOM_CLEARANCE: f32 = 20.0;

    pub fn default_for(with_timer: bool) -> Self {
        if with_timer {
            Self::BottomRight
        } else {
            Self::BottomLeft
        }
    }

    /// Cycle clockwise around the four viewport corners.
    pub fn next_cw(self) -> Self {
        match self {
            Self::BottomLeft => Self::TopLeft,
            Self::TopLeft => Self::TopRight,
            Self::TopRight => Self::BottomRight,
            Self::BottomRight => Self::BottomLeft,
        }
    }

    /// Compute the `egui::Area` pivot and anchor position for this corner inside `viewport_rect`.
    pub fn anchor(self, viewport_rect: Rect) -> (Align2, Pos2) {
        let bottom_pad = if viewport_rect.width() < 1110.0 {
            Self::NARROW_BOTTOM_CLEARANCE
        } else {
            Self::WIDE_BOTTOM_CLEARANCE
        };
        let left_x = (viewport_rect.left() + Self::EDGE_INSET).min(viewport_rect.right());
        let right_x = (viewport_rect.right() - Self::EDGE_INSET).max(viewport_rect.left());
        let top_y = (viewport_rect.top() + Self::TOP_CLEARANCE).min(viewport_rect.bottom());
        let bottom_y = (viewport_rect.bottom() - bottom_pad).max(viewport_rect.top());

        match self {
            Self::BottomLeft => (Align2::LEFT_BOTTOM, pos2(left_x, bottom_y)),
            Self::TopLeft => (Align2::LEFT_TOP, pos2(left_x, top_y)),
            Self::TopRight => (Align2::RIGHT_TOP, pos2(right_x, top_y)),
            Self::BottomRight => (Align2::RIGHT_BOTTOM, pos2(right_x, bottom_y)),
        }
    }
}

/// Complete cross-platform Focus Flight controller owned by the application.
#[derive(Debug, Clone)]
pub struct FocusFlightController {
    pub open: bool,
    pub tab: FlightModalTab,
    pub log: FlightLogState,
    pub from_iata: String,
    pub to_iata: String,
    pub seat: String,
    pub tag: FocusTag,
    pub duration_mins: u32,
    pub mystery_mode: bool,
    pub auto_hide_on_takeoff: bool,
    pub random_salt: u64,
    pub active: Option<ActiveFlight>,
    pub landed: Option<LandedSummary>,
    pub seats_open: bool,
    pub window_view: bool,
    mini_collapsed: bool,
    mini_dock: Option<HudDockCorner>,
    mini_snap_pending: bool,
    preview: Option<crate::sound::Cue>,
    audio_unavailable: bool,
}

impl Default for FocusFlightController {
    fn default() -> Self {
        Self::from_log(FlightLogState::default())
    }
}

impl FocusFlightController {
    pub fn from_log(mut log: FlightLogState) -> Self {
        log.sound.volume = log.sound.volume.min(100);
        let from_iata = find_airport(&log.last_from_iata)
            .map(|a| a.iata.to_string())
            .unwrap_or_else(|| default_departure_airport().iata.to_string());
        let mut to_iata = find_airport(&log.last_to_iata)
            .map(|a| a.iata.to_string())
            .unwrap_or_else(|| default_arrival_airport().iata.to_string());
        if to_iata == from_iata {
            to_iata = AIRPORTS
                .iter()
                .find(|a| a.iata != from_iata)
                .map(|a| a.iata.to_string())
                .unwrap_or_else(|| "NRT".to_string());
        }
        let seat = find_seat(&log.last_seat)
            .map(|s| s.code.to_string())
            .unwrap_or_else(|| CabinClass::Business.default_seat().to_string());
        let duration_mins = log.last_duration_mins.clamp(5, 180);
        let tag = log.last_tag;
        let mystery_mode = log.mystery_mode;
        let auto_hide_on_takeoff = log.auto_hide_on_takeoff;
        let random_salt = (log.records.len() as u64).wrapping_add(7);

        Self {
            open: false,
            tab: FlightModalTab::Flight,
            log,
            from_iata,
            to_iata,
            seat,
            tag,
            duration_mins,
            mystery_mode,
            auto_hide_on_takeoff,
            random_salt,
            active: None,
            landed: None,
            seats_open: false,
            window_view: false,
            mini_collapsed: false,
            mini_dock: None,
            mini_snap_pending: false,
            preview: None,
            audio_unavailable: false,
        }
    }

    pub fn mini_dock_corner(&self, with_timer: bool) -> HudDockCorner {
        self.mini_dock
            .unwrap_or_else(|| HudDockCorner::default_for(with_timer))
    }

    pub fn cycle_mini_dock(&mut self, with_timer: bool) -> HudDockCorner {
        let next = self.mini_dock_corner(with_timer).next_cw();
        self.mini_dock = Some(next);
        self.mini_snap_pending = true;
        next
    }

    pub fn open_boarding(&mut self) {
        self.tab = FlightModalTab::Flight;
        self.open = true;
    }

    pub fn is_flying(&self) -> bool {
        self.active.is_some()
    }

    pub fn is_running(&self) -> bool {
        self.active.as_ref().is_some_and(|f| !f.paused)
    }

    /// Pause an airborne Focus Flight if it is currently running.
    pub fn pause_active_flight(&mut self) -> bool {
        if let Some(flight) = &mut self.active
            && !flight.paused
        {
            flight.paused = true;
            flight.last_tick_unix = None;
            return true;
        }
        false
    }

    /// Resume a paused airborne Focus Flight.
    pub fn resume_active_flight(&mut self) -> bool {
        if let Some(flight) = &mut self.active
            && flight.paused
        {
            flight.paused = false;
            flight.last_tick_unix = Some(current_unix_secs_f64());
            return true;
        }
        false
    }

    #[allow(clippy::wrong_self_convention)]
    pub fn from_airport(&self) -> &'static Airport {
        find_airport(&self.from_iata).unwrap_or_else(default_departure_airport)
    }

    pub fn to_airport(&self) -> &'static Airport {
        find_airport(&self.to_iata).unwrap_or_else(default_arrival_airport)
    }

    pub fn sync_prefs_to_log(&mut self) {
        self.log.last_from_iata = self.from_iata.clone();
        self.log.last_to_iata = self.to_iata.clone();
        self.log.last_seat = self.seat.clone();
        self.log.last_tag = self.tag;
        self.log.last_duration_mins = self.duration_mins;
        self.log.mystery_mode = self.mystery_mode;
        self.log.auto_hide_on_takeoff = self.auto_hide_on_takeoff;
    }

    /// Record a page visit while a flight is airborne.
    pub fn note_page_visit(&mut self, page: u32) {
        if let Some(flight) = &mut self.active
            && page >= 1
        {
            flight.visited_pages.insert(page);
        }
    }

    /// Board & start a new focus flight immediately.
    pub fn start_flight(&mut self, doc: &FlightDocContext) -> bool {
        let from = self.from_airport();
        let to = if self.mystery_mode {
            self.random_salt = self.random_salt.wrapping_add(1);
            suggest_destination_for_duration(from, self.duration_mins, self.random_salt)
        } else {
            self.to_airport()
        };
        if from.iata == to.iata {
            return false;
        }
        let distance_km = great_circle_distance_km(from, to);
        let cabin = cabin_for_seat(&self.seat);
        let seq = self.log.records.len() as u32 + 1;
        let flight_number = generate_flight_number(from.iata, to.iata, seq);
        let mut visited_pages = BTreeSet::new();
        if let Some(p) = doc.current_page
            && p >= 1
        {
            visited_pages.insert(p);
        }

        self.to_iata = to.iata.to_string();
        self.sync_prefs_to_log();
        self.landed = None;
        self.active = Some(ActiveFlight {
            flight_number,
            from_iata: from.iata.to_string(),
            to_iata: to.iata.to_string(),
            seat: self.seat.clone(),
            cabin,
            tag: self.tag,
            doc_key: doc.doc_key.clone(),
            doc_title: doc.doc_title.clone(),
            started_at_iso: current_flight_timestamp(),
            planned_secs: (self.duration_mins.clamp(5, 180) as f64) * 60.0,
            accumulated_secs: 0.0,
            last_tick_unix: Some(current_unix_secs_f64()),
            paused: false,
            mystery: self.mystery_mode,
            distance_km,
            visited_pages,
            confirm_abort: false,
        });
        if self.auto_hide_on_takeoff {
            self.open = false;
        }
        true
    }

    /// Seed a deterministic mid-flight state (used by CLI QA screenshots & tests).
    pub fn seed_demo_in_flight(&mut self, doc: &FlightDocContext, progress: f64) {
        let prev_auto = self.auto_hide_on_takeoff;
        self.auto_hide_on_takeoff = false;
        if self.start_flight(doc)
            && let Some(f) = &mut self.active
        {
            f.accumulated_secs = f.planned_secs * progress.clamp(0.05, 0.92);
            f.paused = true;
            f.last_tick_unix = None;
        }
        self.auto_hide_on_takeoff = prev_auto;
    }

    /// Advance the active flight clock using wall-clock timestamps; returns `Some(record)` upon landing.
    pub fn tick(&mut self, now_unix: f64) -> Option<FlightRecord> {
        let finished = {
            let flight = self.active.as_mut()?;
            if flight.paused {
                flight.last_tick_unix = None;
                return None;
            }
            if let Some(prev) = flight.last_tick_unix {
                let dt = (now_unix - prev).clamp(0.0, 3_600.0);
                flight.accumulated_secs += dt;
            }
            flight.last_tick_unix = Some(now_unix);
            flight.accumulated_secs >= flight.planned_secs
        };

        if finished {
            return self.complete_active_flight(true);
        }
        None
    }

    /// Complete (`completed = true`) or divert (`completed = false`) the active flight and save it to log.
    pub fn complete_active_flight(&mut self, completed: bool) -> Option<FlightRecord> {
        let flight = self.active.take()?;
        let prev_summary = self.log.summary();
        let had_city = prev_summary.stamps.iter().any(|s| s.iata == flight.to_iata);
        let prev_tier = prev_summary.tier;

        let actual_secs = if completed {
            flight.planned_secs.round() as u64
        } else {
            flight.accumulated_secs.round().max(1.0) as u64
        };
        let flown_distance = if completed {
            flight.distance_km
        } else {
            flight.distance_km * flight.progress()
        };

        let rec = self.log.push_record(NewFlightRecord {
            flight_number: flight.flight_number,
            from_iata: flight.from_iata,
            to_iata: flight.to_iata,
            seat: flight.seat,
            cabin: flight.cabin,
            tag: flight.tag,
            doc_key: flight.doc_key,
            doc_title: flight.doc_title,
            started_at: flight.started_at_iso,
            ended_at: current_flight_timestamp(),
            planned_secs: flight.planned_secs.round() as u64,
            actual_secs,
            distance_km: flown_distance,
            pages_read: flight.visited_pages.len() as u32,
            completed,
            mystery: flight.mystery,
        });

        if completed {
            let new_summary = self.log.summary();
            self.landed = Some(LandedSummary {
                record: rec.clone(),
                is_new_city: !had_city,
                prev_tier,
                new_tier: new_summary.tier,
            });
            self.tab = FlightModalTab::Flight;
            self.open = true;
        }
        Some(rec)
    }

    /// Cancel the active flight without recording it in the log.
    pub fn discard_active_flight(&mut self) {
        self.active = None;
    }

    /// Queue a one-shot sound cue preview (used by web A11yBridge).
    #[allow(dead_code)]
    pub fn request_preview(&mut self, cue: crate::sound::Cue) {
        self.preview = Some(cue);
    }

    /// Whether the audio output backend reported being unavailable.
    #[allow(dead_code)]
    pub fn audio_unavailable(&self) -> bool {
        self.audio_unavailable
    }
}

// ============================================================================
// Public UI Entry Points
// ============================================================================

/// Main Liquid Glass Focus Flight modal (Boarding Pass / World Route Map / Passport / Log).
pub fn show_focus_flight_modal(
    ctx: &egui::Context,
    ctrl: &mut FocusFlightController,
    doc: &FlightDocContext,
    palette: &YejianPalette,
) -> Vec<FlightUiAction> {
    let mut actions = Vec::new();
    if !ctrl.open {
        return actions;
    }

    let screen = ctx.content_rect();
    let compact = screen.width() < 588.0;
    let pad = if compact { 10 } else { 18 };
    let modal_w = (screen.width() - if compact { 32.0 } else { 72.0 }).clamp(226.0, 816.0);
    let show_boarding_footer =
        ctrl.tab == FlightModalTab::Flight && ctrl.active.is_none() && ctrl.landed.is_none();
    let reserved_chrome = if show_boarding_footer { 210.0 } else { 156.0 };
    let target_body_h = (screen.height() - reserved_chrome).clamp(80.0, 650.0);
    let mut open_flag = ctrl.open;

    let shown = egui::Modal::new(egui::Id::unique("yejian_focus_flight_modal"))
        .frame(egui::Frame::NONE)
        .backdrop_color(glass_ui::scrim(palette))
        .show(ctx, |ui| {
            glass_ui::card(
                ui,
                palette
                    .glass(Surface::Panel)
                    .radius(28.0)
                    .frost(true)
                    .cover(if palette.is_dark { 0.94 } else { 0.985 }),
                Margin::same(pad),
                |ui| {
                    ui.set_width(modal_w);
                    ui.spacing_mut().item_spacing.y = 5.0;
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                        ui.painter()
                            .circle_filled(ir.center(), 15.0, palette.accent);
                        paint_icon(
                            ui.painter(),
                            ir.shrink(6.5),
                            IconKind::Airplane,
                            palette.accent_fg,
                        );
                        ui.label(
                            RichText::new(tr("专注飞行", "Focus Flight"))
                                .font(kai(22.0))
                                .color(palette.text_primary),
                        );
                        if !compact {
                            glass_ui::vdivider(ui, palette, 14.0);
                            ui.label(
                                RichText::new("Y E J I A N    A I R")
                                    .size(10.0)
                                    .color(palette.text_secondary),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if glass_ui::close_button(
                                ui,
                                tr("关闭专注飞行 (Esc)", "Close Focus Flight (Esc)"),
                                palette,
                            )
                            .clicked()
                            {
                                open_flag = false;
                            }
                            if !compact {
                                let status = if ctrl.log.sound.level() > 0.0 {
                                    tr("声音已开启", "Sound on")
                                } else {
                                    tr("静音", "Silent")
                                };
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(status)
                                                .color(palette.text_secondary)
                                                .size(12.0),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    ctrl.tab = FlightModalTab::Sound;
                                }
                            }
                        });
                    });
                    ui.add_space(5.0);
                    let summary = ctrl.log.summary();
                    let flight_badge = ctrl
                        .active
                        .as_ref()
                        .map(|f| format_mm_ss(f.remaining_secs()));
                    let passport_badge = format!("{}/{}", summary.unique_cities, AIRPORTS.len());
                    let log_badge = ctrl.log.records.len().to_string();
                    let title = if ctrl.landed.is_some() {
                        tr("抵达", "Arrival")
                    } else if ctrl.is_flying() {
                        tr("航行中", "In flight")
                    } else {
                        tr("值机", "Boarding")
                    };
                    let segs = if compact {
                        [
                            glass_ui::Seg::text(title),
                            glass_ui::Seg::text(tr("护照", "Passport")),
                            glass_ui::Seg::text(tr("日志", "Log")),
                            glass_ui::Seg::text(tr("声音", "Audio")),
                        ]
                    } else {
                        let mut flight = glass_ui::Seg::icon(IconKind::Airplane, title);
                        if let Some(ref b) = flight_badge {
                            flight = flight.badge(b);
                        }
                        [
                            flight,
                            glass_ui::Seg::icon(IconKind::DualPage, tr("飞行护照", "Passport"))
                                .badge(&passport_badge),
                            glass_ui::Seg::icon(IconKind::Outline, tr("航程日志", "Flight log"))
                                .badge(&log_badge),
                            glass_ui::Seg::icon(
                                if ctrl.log.sound.level() > 0.0 {
                                    IconKind::Sound
                                } else {
                                    IconKind::Muted
                                },
                                tr("声音", "Sound"),
                            ),
                        ]
                    };
                    let current_tab = match ctrl.tab {
                        FlightModalTab::Flight => 0,
                        FlightModalTab::Passport => 1,
                        FlightModalTab::Log => 2,
                        FlightModalTab::Sound => 3,
                    };
                    if let Some(i) = glass_ui::segmented(
                        ui,
                        "yejian_flight_modal_tabs",
                        &segs,
                        current_tab,
                        palette,
                        35.0,
                        true,
                    ) {
                        ctrl.tab = match i {
                            0 => FlightModalTab::Flight,
                            1 => FlightModalTab::Passport,
                            2 => FlightModalTab::Log,
                            _ => FlightModalTab::Sound,
                        };
                    }

                    ui.add_space(6.0);

                    egui::ScrollArea::vertical()
                        .id_salt((
                            "yejian_flight_modal_scroll",
                            ctrl.tab as u8,
                            ctrl.is_flying(),
                            ctrl.landed.is_some(),
                        ))
                        .min_scrolled_height(target_body_h)
                        .max_height(target_body_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| match ctrl.tab {
                            FlightModalTab::Flight => {
                                show_flight_tab(ui, ctrl, doc, palette, &mut actions);
                            }
                            FlightModalTab::Passport => {
                                show_passport_tab(ui, ctrl, &summary, palette);
                            }
                            FlightModalTab::Sound => {
                                listening::panel(ui, ctrl, palette, &mut actions)
                            }
                            FlightModalTab::Log => {
                                show_log_tab(ui, ctrl, palette, &mut actions);
                            }
                        });

                    if show_boarding_footer {
                        ui.add_space(4.0);
                        glass_ui::hdivider(ui, palette);
                        ui.add_space(3.0);
                        show_boarding_takeoff_bar(ui, ctrl, doc, palette, &mut actions);
                    }
                },
            );
        });

    if shown.should_close() {
        open_flag = false;
    }
    if !open_flag {
        ctrl.open = false;
    }

    actions
}

/// Compact floating in-flight mini pill HUD shown while reading with the modal closed.
pub fn show_flight_mini_hud(
    ctx: &egui::Context,
    ctrl: &mut FocusFlightController,
    viewport_rect: Rect,
    with_timer: bool,
    palette: &YejianPalette,
) {
    if ctrl.open {
        return;
    }
    let Some(flight) = ctrl.active.as_mut() else {
        return;
    };

    let screen = ctx.content_rect();
    let rem_secs = flight.remaining_secs();
    let progress = flight.progress();
    let from = flight.from_airport();
    let to = flight.to_airport();
    let telemetry = compute_flight_telemetry(flight.distance_km, progress);
    let dest_code = if flight.mystery { "???" } else { to.iata };

    let mut reopen = false;
    let mut cycle_corner = false;
    // Use the opposite corner from the Pomodoro card by default, or the user's chosen
    // dock corner. Separate area ids preserve a dragged position in both layouts.
    let dock_corner = ctrl
        .mini_dock
        .unwrap_or_else(|| HudDockCorner::default_for(with_timer));
    let (pivot, anchor_pos) = dock_corner.anchor(viewport_rect);
    let mut area = egui::Area::new(egui::Id::unique((
        "yejian_focus_flight_mini_hud",
        with_timer,
    )))
    .pivot(pivot)
    .default_pos(anchor_pos)
    .default_size(vec2(272.0, 130.0))
    .movable(true)
    .constrain_to(screen)
    .order(egui::Order::Foreground);
    if ctrl.mini_snap_pending {
        area = area.current_pos(anchor_pos);
        ctrl.mini_snap_pending = false;
    }
    area.show(ctx, |ui| {
        ui.style_mut().interaction.selectable_labels = false;
        if ctrl.mini_collapsed {
            floating_glass(ui, palette, 20.0, Margin::symmetric(10, 5), |ui| {
                ui.horizontal(|ui| {
                    if glass_ui::icon_button(
                        ui,
                        IconKind::Airplane,
                        tr("展开飞行卡片", "Expand flight"),
                        true,
                        palette,
                        27.0,
                    )
                    .clicked()
                    {
                        ctrl.mini_collapsed = false;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(format_mm_ss(rem_secs)).monospace().size(14.0),
                            )
                            .frame(false),
                        )
                        .on_hover_text(tr("打开航图", "View flight"))
                        .clicked()
                    {
                        reopen = true;
                    }
                    if glass_ui::icon_button(
                        ui,
                        IconKind::DockCorner,
                        tr("切换停靠角落", "Move to next corner"),
                        false,
                        palette,
                        27.0,
                    )
                    .clicked()
                    {
                        cycle_corner = true;
                    }
                });
            });
            return;
        }
        floating_glass(ui, palette, 20.0, Margin::symmetric(14, 11), |ui| {
            ui.set_width(244.0);
            ui.spacing_mut().item_spacing = vec2(5.0, 3.0);
            // Top header: route + flight number + expand button
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
                paint_icon(ui.painter(), ir, IconKind::Airplane, palette.accent);
                let route_label = format!("{} → {}", from.iata, dest_code);
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(route_label)
                                .size(13.0)
                                .strong()
                                .monospace()
                                .color(palette.text_primary),
                        )
                        .frame(false),
                    )
                    .on_hover_text(crate::i18n::tr(
                        "点击展开航线地图与登机牌 (G)",
                        "Open route map & boarding pass (G)",
                    ))
                    .clicked()
                {
                    reopen = true;
                }
                ui.label(
                    RichText::new(&flight.flight_number)
                        .size(11.0)
                        .monospace()
                        .color(palette.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if glass_ui::icon_button(
                        ui,
                        IconKind::Minus,
                        tr("只显示倒计时", "Show countdown only"),
                        false,
                        palette,
                        24.0,
                    )
                    .clicked()
                    {
                        ctrl.mini_collapsed = true;
                    }
                    if glass_ui::icon_button(
                        ui,
                        IconKind::DockCorner,
                        tr("切换停靠角落", "Move to next corner"),
                        false,
                        palette,
                        24.0,
                    )
                    .clicked()
                    {
                        cycle_corner = true;
                    }
                    if glass_ui::chip(ui, None, tr("航图", "Map"), false, palette, 23.0).clicked()
                    {
                        reopen = true;
                    }
                });
            });

            ui.add_space(3.0);

            // Countdown + Pause/Resume
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format_mm_ss(rem_secs))
                        .size(26.0)
                        .monospace()
                        .strong()
                        .color(palette.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if glass_ui::chip(
                        ui,
                        None,
                        if flight.paused {
                            crate::i18n::tr("继续", "Resume")
                        } else {
                            crate::i18n::tr("暂停", "Pause")
                        },
                        false,
                        palette,
                        25.0,
                    )
                    .clicked()
                    {
                        flight.paused = !flight.paused;
                        flight.last_tick_unix = (!flight.paused).then(current_unix_secs_f64);
                    }
                });
            });

            ui.add_space(6.0);

            flight_track(ui, progress, palette);

            let stage_str = if crate::i18n::is_en() {
                telemetry.stage.label_en()
            } else {
                telemetry.stage.label_zh()
            };
            let alt_str = if telemetry.flight_level > 0 {
                format!("FL{:03}", telemetry.flight_level)
            } else {
                "GND".to_string()
            };
            let pages_n = flight.visited_pages.len();
            ui.label(
                RichText::new(crate::trf!(
                    "{stage_str} · {alt_str} · 座位 {} · 已读 {pages_n} 页",
                    "{stage_str} · {alt_str} · Seat {} · {pages_n} pg",
                    flight.seat
                ))
                .size(10.5)
                .color(palette.text_secondary),
            );
        });
    });

    if cycle_corner {
        ctrl.cycle_mini_dock(with_timer);
        ctx.request_repaint();
    }

    if reopen {
        ctrl.window_view = false;
        ctrl.tab = FlightModalTab::Flight;
        ctrl.open = true;
    }
}

// ============================================================================
// Tab 1: Boarding / In-Flight / Landed
// ============================================================================

fn show_flight_tab(
    ui: &mut Ui,
    ctrl: &mut FocusFlightController,
    doc: &FlightDocContext,
    palette: &YejianPalette,
    actions: &mut Vec<FlightUiAction>,
) {
    if ctrl.landed.is_some() {
        show_landed_celebration(ui, ctrl, palette);
        return;
    }
    if ctrl.active.is_some() {
        show_in_flight_view(ui, ctrl, palette, actions);
        return;
    }
    show_boarding_view(ui, ctrl, doc, palette, actions);
}

fn show_boarding_view(
    ui: &mut Ui,
    ctrl: &mut FocusFlightController,
    doc: &FlightDocContext,
    palette: &YejianPalette,
    actions: &mut Vec<FlightUiAction>,
) {
    let from = ctrl.from_airport();
    let to = ctrl.to_airport();
    let distance_km = great_circle_distance_km(from, to);

    let seq = ctrl.log.records.len() as u32 + 1;
    let preview_num = generate_flight_number(from.iata, to.iata, seq);
    if paint_boarding_pass(
        ui,
        BoardingPassSpec {
            flight_number: &preview_num,
            from,
            to,
            mystery: ctrl.mystery_mode,
            seat: &ctrl.seat,
            cabin: cabin_for_seat(&ctrl.seat),
            tag: ctrl.tag,
            duration_mins: ctrl.duration_mins,
            distance_km,
            doc_title: doc.doc_title.as_deref(),
        },
        palette,
    ) {
        ctrl.seats_open = !ctrl.seats_open;
    }
    ui.add_space(8.0);
    if ui.available_width() >= 675.0 {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.columns(2, |cols| {
            show_route_and_duration_controls(&mut cols[0], ctrl, distance_km, palette, actions);
            show_chart_or_seats(&mut cols[1], ctrl, palette, actions);
        });
    } else {
        show_route_and_duration_controls(ui, ctrl, distance_km, palette, actions);
        ui.add_space(6.0);
        show_chart_or_seats(ui, ctrl, palette, actions);
    }
}

fn show_chart_or_seats(
    ui: &mut Ui,
    ctrl: &mut FocusFlightController,
    palette: &YejianPalette,
    actions: &mut Vec<FlightUiAction>,
) {
    let seat_label = crate::trf!("选座  {}", "Seat  {}", ctrl.seat);
    if let Some(idx) = glass_ui::segmented(
        ui,
        "flight_chart_or_seats",
        &[
            glass_ui::Seg::text(tr("航线地图", "Route map")),
            glass_ui::Seg::text(&seat_label),
        ],
        usize::from(ctrl.seats_open),
        palette,
        32.0,
        true,
    ) {
        ctrl.seats_open = idx == 1;
    }
    ui.add_space(2.0);
    if ctrl.seats_open {
        show_cabin_seat_picker(ui, ctrl, palette, actions);
        return;
    }
    let from = ctrl.from_airport();
    let to = ctrl.to_airport();
    let map_h = (ui.available_width() * 0.67).clamp(175.0, 249.0);
    let map_click = paint_world_map(
        ui,
        map_h,
        MapMode::Preview {
            from,
            to,
            mystery: ctrl.mystery_mode,
        },
        palette,
    );
    if let Some((clicked_iata, is_departure)) = map_click {
        if is_departure {
            if clicked_iata == ctrl.to_iata {
                ctrl.to_iata = ctrl.from_iata.clone();
            }
            ctrl.from_iata = clicked_iata.to_string();
        } else {
            if clicked_iata == ctrl.from_iata {
                ctrl.from_iata = ctrl.to_iata.clone();
            }
            ctrl.to_iata = clicked_iata.to_string();
            ctrl.mystery_mode = false;
        }
        ctrl.sync_prefs_to_log();
        actions.push(FlightUiAction::PersistLog);
    }

    ui.add_space(2.0);
    ui.label(
        RichText::new(crate::i18n::tr(
            "点击机场选目的地 · 右键或 Shift 点击选出发地",
            "Click for arrival  ·  Shift-click or right-click for departure",
        ))
        .size(11.5)
        .color(palette.text_muted),
    );
    ui.add_space(5.0);
}

fn show_boarding_takeoff_bar(
    ui: &mut Ui,
    ctrl: &mut FocusFlightController,
    doc: &FlightDocContext,
    palette: &YejianPalette,
    actions: &mut Vec<FlightUiAction>,
) {
    let compact = ui.available_width() < 390.0;
    ui.horizontal(|ui| {
        if glass_ui::switch_labeled(
            ui,
            &mut ctrl.auto_hide_on_takeoff,
            tr("起飞后收起面板，专注阅读", "Minimize on takeoff"),
            palette,
        )
        .changed()
        {
            ctrl.sync_prefs_to_log();
            actions.push(FlightUiAction::PersistLog);
        }
        ui.label(
            RichText::new(if compact {
                tr("自动收起", "Minimize")
            } else {
                tr("起飞后收起面板，专注阅读", "Minimize on takeoff")
            })
            .size(11.5)
            .color(palette.text_secondary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if glass_ui::chip(
                ui,
                Some(IconKind::Airplane),
                if compact {
                    tr("起飞", "Fly")
                } else {
                    tr("登机起飞", "Board & Take Off")
                },
                true,
                palette,
                34.0,
            )
            .clicked()
                && ctrl.start_flight(doc)
            {
                actions.push(FlightUiAction::PersistLog);
                let msg = if ctrl.mystery_mode {
                    crate::trf!(
                        "航班已起飞：{} → 盲盒目的地 ({} 分钟)",
                        "Flight departed: {} → Mystery ({} min)",
                        ctrl.from_iata,
                        ctrl.duration_mins
                    )
                } else {
                    crate::trf!(
                        "航班已起飞：{} → {} ({} 分钟)",
                        "Flight departed: {} → {} ({} min)",
                        ctrl.from_iata,
                        ctrl.to_iata,
                        ctrl.duration_mins
                    )
                };
                actions.push(FlightUiAction::Toast(msg));
            }
        });
    });
}

fn show_route_and_duration_controls(
    ui: &mut Ui,
    ctrl: &mut FocusFlightController,
    distance_km: f64,
    palette: &YejianPalette,
    actions: &mut Vec<FlightUiAction>,
) {
    let section_w = (ui.available_width() - 22.0).max(200.0);
    glass_ui::section(ui, palette, Margin::same(10), |ui| {
        ui.set_width(section_w);
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        ui.label(
            RichText::new(crate::i18n::tr("航线与专注时长", "Route & Focus Duration"))
                .size(12.5)
                .strong()
                .color(palette.text_primary),
        );
        ui.add_space(4.0);

        // Departure & Arrival pickers
        let city_width = ((section_w - 48.0) / 2.0).max(74.0);
        let mut route_changed = false;
        ui.horizontal(|ui| {
            let from = ctrl.from_airport();
            let from_text = format!(
                "{} {}",
                from.iata,
                if crate::i18n::is_en() {
                    from.city_en
                } else {
                    from.city_zh
                }
            );
            let from_resp = egui::ComboBox::from_id_salt("yejian_flight_from")
                .width(city_width)
                .truncate()
                .selected_text(from_text)
                .show_ui(ui, |ui| {
                    for a in AIRPORTS {
                        let lbl = format!(
                            "{} · {}",
                            a.iata,
                            if crate::i18n::is_en() {
                                a.city_en
                            } else {
                                a.city_zh
                            }
                        );
                        if ui.selectable_label(ctrl.from_iata == a.iata, lbl).clicked() {
                            if ctrl.to_iata == a.iata {
                                ctrl.to_iata = ctrl.from_iata.clone();
                            }
                            ctrl.from_iata = a.iata.to_string();
                            route_changed = true;
                        }
                    }
                });
            let _ = from_resp
                .response
                .accessible_name(crate::i18n::tr("出发机场", "Departure airport"));

            let swap_label = crate::i18n::tr("交换起降城市", "Swap departure & arrival");
            if glass_ui::chip_labeled(ui, None, "↔", swap_label, false, palette, 24.0)
                .on_hover_text(swap_label)
                .clicked()
            {
                std::mem::swap(&mut ctrl.from_iata, &mut ctrl.to_iata);
                route_changed = true;
            }

            if ctrl.mystery_mode {
                ui.label(
                    RichText::new(crate::i18n::tr("??? 盲盒", "??? Mystery"))
                        .size(12.0)
                        .strong()
                        .color(palette.accent_warm),
                );
            } else {
                let to = ctrl.to_airport();
                let to_text = format!(
                    "{} {}",
                    to.iata,
                    if crate::i18n::is_en() {
                        to.city_en
                    } else {
                        to.city_zh
                    }
                );
                let to_resp = egui::ComboBox::from_id_salt("yejian_flight_to")
                    .width(city_width)
                    .truncate()
                    .selected_text(to_text)
                    .show_ui(ui, |ui| {
                        for a in AIRPORTS {
                            if a.iata == ctrl.from_iata {
                                continue;
                            }
                            let lbl = format!(
                                "{} · {}",
                                a.iata,
                                if crate::i18n::is_en() {
                                    a.city_en
                                } else {
                                    a.city_zh
                                }
                            );
                            if ui.selectable_label(ctrl.to_iata == a.iata, lbl).clicked() {
                                ctrl.to_iata = a.iata.to_string();
                                route_changed = true;
                            }
                        }
                    });
                let _ = to_resp
                    .response
                    .accessible_name(crate::i18n::tr("目的地机场", "Arrival airport"));
            }
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
            if glass_ui::chip(
                ui,
                Some(IconKind::Sparkles),
                crate::i18n::tr("随机航线", "Random"),
                false,
                palette,
                24.0,
            )
            .clicked()
            {
                ctrl.random_salt = ctrl.random_salt.wrapping_add(1);
                let origin = ctrl.from_airport();
                let dest =
                    suggest_destination_for_duration(origin, ctrl.duration_mins, ctrl.random_salt);
                ctrl.to_iata = dest.iata.to_string();
                ctrl.mystery_mode = false;
                route_changed = true;
            }

            if glass_ui::chip(
                ui,
                None,
                crate::i18n::tr("盲盒航线", "Mystery"),
                ctrl.mystery_mode,
                palette,
                24.0,
            )
            .on_hover_text(crate::i18n::tr(
                "飞行期间隐藏目的地，降落后揭晓并盖章",
                "Hide destination in flight and reveal the city on landing",
            ))
            .clicked()
            {
                ctrl.mystery_mode = !ctrl.mystery_mode;
                route_changed = true;
            }

            let rec_mins = recommended_focus_minutes(distance_km);
            if !ctrl.mystery_mode
                && glass_ui::chip(
                    ui,
                    None,
                    &crate::trf!("匹配 {rec_mins}m", "Match {rec_mins}m"),
                    false,
                    palette,
                    24.0,
                )
                .on_hover_text(crate::i18n::tr(
                    "根据大圆航距自动匹配建议专注时长",
                    "Match focus duration to great-circle distance",
                ))
                .clicked()
            {
                ctrl.duration_mins = rec_mins;
                route_changed = true;
            }
        });

        ui.add_space(5.0);
        glass_ui::hdivider(ui, palette);
        ui.add_space(4.0);

        // Focus Duration quick chips + glass slider
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(crate::trf!(
                    "飞行时长：{} 分钟",
                    "Flight time: {} min",
                    ctrl.duration_mins
                ))
                .size(12.0)
                .strong()
                .color(palette.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let dist_label = if ctrl.mystery_mode {
                    crate::i18n::tr("航距待揭晓", "Distance hidden").to_string()
                } else {
                    format!("{:.0} km", distance_km)
                };
                ui.label(
                    RichText::new(dist_label)
                        .size(11.0)
                        .monospace()
                        .color(palette.text_muted),
                );
            });
        });

        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0, 3.0);
            for mins in [15u32, 25, 45, 60, 90, 120] {
                let lbl = format!("{mins}m");
                if glass_ui::chip(ui, None, &lbl, ctrl.duration_mins == mins, palette, 22.0)
                    .clicked()
                {
                    ctrl.duration_mins = mins;
                    route_changed = true;
                }
            }
        });
        ui.add_space(2.0);
        let mut mins_f = ctrl.duration_mins as f32;
        let slider_changed = ui
            .allocate_ui(vec2(section_w, 22.0), |ui| {
                glass_ui::slider_labeled(
                    ui,
                    &mut mins_f,
                    5.0..=180.0,
                    crate::i18n::tr("飞行时长（分钟）", "Flight duration (minutes)"),
                    palette,
                )
                .changed()
            })
            .inner;
        if slider_changed {
            ctrl.duration_mins = ((mins_f / 5.0).round() as u32 * 5).clamp(5, 180);
            route_changed = true;
        }

        ui.add_space(4.0);
        glass_ui::hdivider(ui, palette);
        ui.add_space(4.0);

        // Focus purpose tag (compact single-row chips)
        ui.label(
            RichText::new(crate::i18n::tr("专注任务标签", "Focus Tag"))
                .size(11.0)
                .color(palette.text_secondary),
        );
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for tag in FocusTag::ALL {
                let lbl = short_tag_label(*tag);
                if glass_ui::chip(ui, None, lbl, ctrl.tag == *tag, palette, 22.0)
                    .on_hover_text(if crate::i18n::is_en() {
                        tag.label_en()
                    } else {
                        tag.label_zh()
                    })
                    .clicked()
                {
                    ctrl.tag = *tag;
                    route_changed = true;
                }
            }
        });

        if route_changed {
            ctrl.sync_prefs_to_log();
            actions.push(FlightUiAction::PersistLog);
        }
    });
}

const SEAT_ROW_HEIGHT: f32 = 28.0;
const CABIN_FUSELAGE_MIN_WIDTH: f32 = 208.0;
const CABIN_FUSELAGE_HEIGHT: f32 = 258.0;

const fn seat_size(cabin: CabinClass) -> (f32, f32) {
    match cabin {
        CabinClass::First => (43.0, 24.0),
        CabinClass::Business => (32.0, 24.0),
        CabinClass::Economy => (24.0, 24.0),
    }
}

fn show_cabin_seat_picker(
    ui: &mut Ui,
    ctrl: &mut FocusFlightController,
    palette: &YejianPalette,
    actions: &mut Vec<FlightUiAction>,
) {
    let section_w = (ui.available_width() - 22.0).max(200.0);
    glass_ui::section(ui, palette, Margin::same(10), |ui| {
        ui.set_width(section_w);
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        let cabin = cabin_for_seat(&ctrl.seat);
        let seat_meta = find_seat(&ctrl.seat);
        let pos_lbl = if seat_meta.is_some_and(|s| s.is_window) {
            crate::i18n::tr("靠窗", "Window")
        } else {
            crate::i18n::tr("过道 / 中座", "Aisle / middle")
        };
        let cabin_lbl = if crate::i18n::is_en() {
            cabin.label_en()
        } else {
            cabin.label_zh()
        };

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(crate::i18n::tr("选座与舱位", "Seat & Cabin"))
                    .size(12.5)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{} · {cabin_lbl} · {pos_lbl}", ctrl.seat))
                        .size(11.0)
                        .strong()
                        .color(palette.accent_warm),
                );
            });
        });

        let subtitle = if crate::i18n::is_en() {
            cabin.subtitle_en()
        } else {
            cabin.subtitle_zh()
        };
        ui.label(RichText::new(subtitle).size(10.0).color(palette.text_muted));
        ui.add_space(4.0);

        // Stylized interactive aircraft fuselage cabin chart
        let fuselage_w = ui.available_width().max(CABIN_FUSELAGE_MIN_WIDTH);
        let fuselage_h = CABIN_FUSELAGE_HEIGHT;
        let (rect, _) = ui.allocate_exact_size(vec2(fuselage_w, fuselage_h), Sense::hover());

        // Place seats inside a cabin cutaway with swept wings and cockpit glazing.
        let brush = ui.painter_at(rect);
        let hull_w = rect.width().min(219.0);
        let cabin_rect = Rect::from_center_size(rect.center(), vec2(hull_w, rect.height()));
        let nose = CornerRadius {
            nw: 68,
            ne: 68,
            sw: 24,
            se: 24,
        };
        let hull_fill = if palette.is_dark {
            Color32::from_rgb(23, 40, 49)
        } else {
            Color32::from_rgb(233, 241, 241)
        };
        for side in [-1.0, 1.0] {
            let point = |x: f32, y: f32| pos2(rect.center().x + x * side, rect.top() + y);
            let span = rect.width() * 0.49;
            if span > 122.0 {
                brush.add(egui::Shape::convex_polygon(
                    vec![
                        point(97.0, 76.0),
                        point(span, 127.0),
                        point(span - 2.0, 142.0),
                        point(97.0, 124.0),
                    ],
                    palette.accent.gamma_multiply(0.12),
                    Stroke::new(1.0, palette.border_subtle),
                ));
                brush.line_segment(
                    [point(107.0, 115.0), point(span - 6.0, 134.0)],
                    Stroke::new(1.0, palette.border_subtle),
                );
                brush.rect_filled(
                    Rect::from_center_size(point((span + 108.0) * 0.5, 100.0), vec2(14.0, 33.0)),
                    5.0,
                    palette.track,
                );
            }
        }
        brush.rect_filled(cabin_rect, nose, hull_fill);
        brush.rect_stroke(
            cabin_rect,
            nose,
            Stroke::new(1.0, palette.border_subtle),
            StrokeKind::Inside,
        );
        for side in [-1.0, 1.0] {
            let point = |x: f32, y: f32| pos2(rect.center().x + x * side, rect.top() + y);
            for (x0, x1, y0, y1) in [(2.0, 20.0, 7.5, 9.0), (22.0, 38.0, 9.5, 14.0)] {
                brush.add(egui::Shape::convex_polygon(
                    vec![
                        point(x0, y0),
                        point(x1, y1),
                        point(x1 - 3.0, y1 + 5.0),
                        point(x0, y0 + 6.0),
                    ],
                    palette.text_secondary,
                    Stroke::NONE,
                ));
            }
        }
        let rect = cabin_rect;
        let rows_top = rect.top() + 25.0;
        let row_h = SEAT_ROW_HEIGHT;
        let mut newly_picked: Option<&'static str> = None;

        for row in 1u8..=8 {
            let y = rows_top + (row as f32 - 1.0) * row_h;
            let row_seats: Vec<_> = CABIN_SEATS.iter().filter(|s| s.row == row).collect();
            let row_cabin = row_seats
                .first()
                .map(|s| s.cabin)
                .unwrap_or(CabinClass::Economy);
            let (seat_w, seat_h) = seat_size(row_cabin);
            let row_center_y = y + seat_h * 0.5;

            // Row number in the center aisle
            ui.painter().text(
                pos2(rect.center().x, row_center_y),
                Align2::CENTER_CENTER,
                format!("{row}"),
                FontId::monospace(9.0),
                palette.text_muted,
            );

            // Window markers follow the curve at the nose.
            let inset = match row {
                1 => 17.0,
                2 => 8.0,
                _ => 6.0,
            };
            let window_half_h = 4.0;
            ui.painter().line_segment(
                [
                    pos2(rect.left() + inset, row_center_y - window_half_h),
                    pos2(rect.left() + inset, row_center_y + window_half_h),
                ],
                Stroke::new(2.0, palette.accent_warm.gamma_multiply(0.45)),
            );
            ui.painter().line_segment(
                [
                    pos2(rect.right() - inset, row_center_y - window_half_h),
                    pos2(rect.right() - inset, row_center_y + window_half_h),
                ],
                Stroke::new(2.0, palette.accent_warm.gamma_multiply(0.45)),
            );

            let aisle_half = match row_cabin {
                CabinClass::First => 22.0,
                CabinClass::Business => 13.0,
                CabinClass::Economy => 10.0,
            };

            let left_seats: Vec<_> = row_seats
                .iter()
                .copied()
                .filter(|s| matches!(s.col, 'A' | 'B' | 'C'))
                .collect();
            let right_seats: Vec<_> = row_seats
                .iter()
                .copied()
                .filter(|s| matches!(s.col, 'D' | 'E' | 'F'))
                .collect();

            let gap = 4.0;
            // Paint left side from aisle outward
            for (i, seat) in left_seats.iter().rev().enumerate() {
                let right_x = rect.center().x - aisle_half - (i as f32) * (seat_w + gap);
                let srect = Rect::from_min_size(pos2(right_x - seat_w, y), vec2(seat_w, seat_h));
                if paint_seat_cell(ui, srect, seat, ctrl.seat == seat.code, palette) {
                    newly_picked = Some(seat.code);
                }
            }
            // Paint right side from aisle outward
            for (i, seat) in right_seats.iter().enumerate() {
                let left_x = rect.center().x + aisle_half + (i as f32) * (seat_w + gap);
                let srect = Rect::from_min_size(pos2(left_x, y), vec2(seat_w, seat_h));
                if paint_seat_cell(ui, srect, seat, ctrl.seat == seat.code, palette) {
                    newly_picked = Some(seat.code);
                }
            }
        }

        if let Some(code) = newly_picked {
            ctrl.seat = code.to_string();
            ctrl.sync_prefs_to_log();
            actions.push(FlightUiAction::PersistLog);
        }

        ui.add_space(4.0);
        ui.label(
            RichText::new(crate::i18n::tr(
                "1–2 排头等 · 3–5 排商务 · 6–8 排经济",
                "Rows 1–2 First · 3–5 Business · 6–8 Economy",
            ))
            .size(10.0)
            .color(palette.text_muted),
        );
    });
}

fn paint_seat_cell(
    ui: &mut Ui,
    rect: Rect,
    seat: &yejian_core::CabinSeat,
    selected: bool,
    palette: &YejianPalette,
) -> bool {
    let id = ui.make_persistent_id(("yejian_seat", seat.code));
    let resp = ui.interact(rect, id, Sense::click());
    let hovered = resp.hovered() || resp.has_focus();
    let fill = if selected {
        palette.accent
    } else if hovered {
        palette.card_active
    } else {
        match seat.cabin {
            CabinClass::First => {
                palette
                    .accent_warm
                    .gamma_multiply(if palette.is_dark { 0.28 } else { 0.22 })
            }
            CabinClass::Business => palette.card_hover,
            CabinClass::Economy => palette.card_bg,
        }
    };
    let fg = if selected {
        palette.accent_fg
    } else if hovered {
        palette.text_primary
    } else {
        palette.text_secondary
    };
    ui.painter().rect_filled(rect, CornerRadius::same(5), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(
            if selected { 1.2 } else { 0.8 },
            if selected {
                palette.accent_fg.gamma_multiply(0.5)
            } else {
                palette.border_subtle
            },
        ),
        StrokeKind::Inside,
    );
    ui.painter().line_segment(
        [
            rect.left_bottom() + vec2(4.0, -2.0),
            rect.right_bottom() - vec2(4.0, 2.0),
        ],
        Stroke::new(1.4, fg.gamma_multiply(0.32)),
    );
    ui.painter().text(
        rect.center() - vec2(0.0, 1.0),
        Align2::CENTER_CENTER,
        seat.code,
        FontId::monospace(9.5),
        fg,
    );
    glass_ui::focus_ring(ui, &resp, rect, 5.0, palette);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let tip = format!(
        "{} · {} · {}",
        seat.code,
        if crate::i18n::is_en() {
            seat.cabin.label_en()
        } else {
            seat.cabin.label_zh()
        },
        if seat.is_window {
            crate::i18n::tr("靠窗", "Window")
        } else {
            crate::i18n::tr("过道 / 中座", "Aisle / middle")
        }
    );
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, &tip)
    });
    resp.on_hover_text(tip).clicked()
}

fn show_in_flight_view(
    ui: &mut Ui,
    ctrl: &mut FocusFlightController,
    palette: &YejianPalette,
    actions: &mut Vec<FlightUiAction>,
) {
    let Some(flight) = ctrl.active.as_ref() else {
        return;
    };
    let from = flight.from_airport();
    let to = flight.to_airport();
    let progress = flight.progress();
    let rem_secs = flight.remaining_secs();
    let telemetry = compute_flight_telemetry(flight.distance_km, progress);
    let dest_iata = if flight.mystery { "???" } else { to.iata };
    let dest_city = if flight.mystery {
        crate::i18n::tr("盲盒目的地", "Mystery City")
    } else if crate::i18n::is_en() {
        to.city_en
    } else {
        to.city_zh
    };
    let from_city = if crate::i18n::is_en() {
        from.city_en
    } else {
        from.city_zh
    };

    // The optional window view is a local illustration. Telemetry stays live in either view.
    let narrow = ui.available_width() < 540.0;
    ui.horizontal(|ui| {
        if let Some(i) = glass_ui::segmented(
            ui,
            "flight_view",
            &[
                glass_ui::Seg::text(tr("航线地图", "Route map")),
                glass_ui::Seg::text(tr("舷窗视角", "Window view")),
            ],
            usize::from(ctrl.window_view),
            palette,
            29.0,
            narrow,
        ) {
            ctrl.window_view = i == 1;
        }
        if !narrow {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{}   /   {} {}   /   {:.0}%",
                        flight.flight_number,
                        tr("座位", "SEAT"),
                        flight.seat,
                        progress * 100.0
                    ))
                    .monospace()
                    .size(12.0)
                    .color(palette.text_secondary),
                );
            });
        }
    });
    let h = (ui.available_width() * 0.36).clamp(163.0, 288.0);
    if ctrl.window_view {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        let scene = if palette.is_dark {
            Panorama::WindowNight
        } else {
            Panorama::WindowDay
        };
        scene.paint(ui, r, CornerRadius::same(14), Color32::WHITE);
    } else {
        let _ = paint_world_map(
            ui,
            h,
            MapMode::ActiveFlight {
                from,
                to,
                progress,
                mystery: flight.mystery,
            },
            palette,
        );
    }
    ui.add_space(5.0);

    // 2. Live Flight Telemetry Dashboard
    let section_w = (ui.available_width() - 28.0).max(200.0);
    glass_ui::section(ui, palette, Margin::same(14), |ui| {
        ui.set_width(section_w);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{} → {}", from.iata, dest_iata))
                    .size(if narrow { 17.0 } else { 23.0 })
                    .monospace()
                    .strong()
                    .color(palette.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format_mm_ss(rem_secs))
                        .size(if narrow { 20.0 } else { 28.0 })
                        .monospace()
                        .strong()
                        .color(palette.text_primary),
                );
            });
        });
        ui.horizontal_wrapped(|ui| {
            let stage = if crate::i18n::is_en() {
                telemetry.stage.label_en()
            } else {
                telemetry.stage.label_zh()
            };
            ui.label(
                RichText::new(format!("{from_city} → {dest_city}"))
                    .size(12.5)
                    .color(palette.text_secondary),
            );
            if narrow {
                ui.label(
                    RichText::new(format!("{}  ·  {}", flight.flight_number, flight.seat))
                        .size(12.0)
                        .color(palette.text_secondary),
                );
            }
            let status = if flight.paused {
                format!("{stage}  ·  {}", tr("已暂停", "Paused"))
            } else {
                stage.to_string()
            };
            let color = if flight.paused {
                palette.accent_warm
            } else {
                palette.accent
            };
            ui.label(RichText::new(status).size(12.5).color(color));
        });
        ui.add_space(6.0);
        flight_track(ui, progress, palette);
        ui.add_space(6.0);
        // 4 telemetry KPIs
        let alt_text = if telemetry.flight_level > 0 {
            format!(
                "{} m (FL{:03})",
                telemetry.altitude_m, telemetry.flight_level
            )
        } else {
            "0 m".to_string()
        };
        let speed_text = format!("{} km/h", telemetry.ground_speed_kmh);
        let dist_text = if flight.mystery {
            format!("{:.0} km / ???", telemetry.flown_km)
        } else {
            format!("{:.0} / {:.0} km", telemetry.flown_km, flight.distance_km)
        };
        let pages_text = crate::trf!("{} 页", "{} pages", flight.visited_pages.len());

        metrics(
            ui,
            &[
                (tr("飞行高度", "Altitude"), alt_text),
                (tr("当前地速", "Speed"), speed_text),
                (tr("已飞里程", "Distance"), dist_text),
                (tr("本航程阅读", "Pages"), pages_text),
            ],
            palette,
        );

        if let Some(title) = &flight.doc_title {
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    RichText::new(crate::trf!("携卷同行  ·  {title}", "Reading  ·  {title}"))
                        .size(12.0)
                        .color(palette.text_muted),
                )
                .truncate(),
            )
            .on_hover_text(title);
        }
    });

    ui.add_space(10.0);

    // 3. Controls
    let mut toggle_pause = false;
    let mut hide_modal = false;
    let mut ask_abort = false;
    let mut confirm_divert = false;
    let mut confirm_discard = false;
    let mut cancel_abort = false;

    let (paused, confirming_abort) = ctrl
        .active
        .as_ref()
        .map(|f| (f.paused, f.confirm_abort))
        .unwrap_or((false, false));

    if confirming_abort {
        glass_ui::section(ui, palette, Margin::same(12), |ui| {
            ui.label(
                RichText::new(crate::i18n::tr(
                    "确定要提前结束本次专注飞行吗？未完成航程不会发放目的地护照印章。",
                    "End this focus flight early? Unfinished flights will not earn a destination passport stamp.",
                ))
                .size(12.0)
                .color(palette.accent_warm),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if glass_ui::button(
                    ui,
                    crate::i18n::tr("继续飞行", "Keep Flying"),
                    true,
                    palette,
                )
                .clicked()
                {
                    cancel_abort = true;
                }
                if glass_ui::button(
                    ui,
                    crate::i18n::tr("记为备降", "Log Diversion"),
                    false,
                    palette,
                )
                .clicked()
                {
                    confirm_divert = true;
                }
                if glass_ui::button(ui, crate::i18n::tr("直接取消", "Discard"), false, palette)
                    .clicked()
                {
                    confirm_discard = true;
                }
            });
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            if glass_ui::button(
                ui,
                if paused {
                    crate::i18n::tr("继续飞行", "Resume")
                } else {
                    crate::i18n::tr("暂停航程", "Pause")
                },
                paused,
                palette,
            )
            .clicked()
            {
                toggle_pause = true;
            }

            if glass_ui::button(
                ui,
                crate::i18n::tr("收起面板去阅读", "Hide & Read"),
                !paused,
                palette,
            )
            .clicked()
            {
                hide_modal = true;
            }

            ui.scope(|ui| {
                if glass_ui::button(ui, crate::i18n::tr("提前结束", "End Early"), false, palette)
                    .clicked()
                {
                    ask_abort = true;
                }
            });
        });
    }

    if toggle_pause && let Some(f) = &mut ctrl.active {
        f.paused = !f.paused;
        f.last_tick_unix = (!f.paused).then(current_unix_secs_f64);
    }
    if hide_modal {
        ctrl.open = false;
    }
    if ask_abort && let Some(f) = &mut ctrl.active {
        f.confirm_abort = true;
    }
    if cancel_abort && let Some(f) = &mut ctrl.active {
        f.confirm_abort = false;
    }
    if confirm_divert && ctrl.complete_active_flight(false).is_some() {
        actions.push(FlightUiAction::PersistLog);
        actions.push(FlightUiAction::Toast(
            crate::i18n::tr("航班已记为备降", "Flight logged as diverted").to_string(),
        ));
    }
    if confirm_discard {
        ctrl.discard_active_flight();
        actions.push(FlightUiAction::Toast(
            crate::i18n::tr("已取消本次航程", "Flight discarded").to_string(),
        ));
    }
}

fn show_landed_celebration(ui: &mut Ui, ctrl: &mut FocusFlightController, palette: &YejianPalette) {
    let Some(landed) = ctrl.landed.clone() else {
        return;
    };
    let rec = &landed.record;
    let from = find_airport(&rec.from_iata).unwrap_or_else(default_departure_airport);
    let to = find_airport(&rec.to_iata).unwrap_or_else(default_arrival_airport);
    let to_city = if crate::i18n::is_en() {
        to.city_en
    } else {
        to.city_zh
    };

    glass_ui::section(ui, palette, Margin::same(18), |ui| {
        ui.vertical_centered(|ui| {
            let headline = if rec.mystery {
                crate::trf!(
                    "盲盒揭晓 · 已安全降落 {to_city} ({})",
                    "Mystery Revealed · Landed in {to_city} ({})",
                    to.iata
                )
            } else {
                crate::trf!(
                    "安全降落 · 欢迎抵达 {to_city} ({})",
                    "Touchdown · Welcome to {to_city} ({})",
                    to.iata
                )
            };
            ui.label(
                RichText::new(headline)
                    .font(kai(21.0))
                    .color(palette.text_primary),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!(
                    "{} · {} → {} · {} {}",
                    rec.flight_number,
                    from.iata,
                    to.iata,
                    crate::i18n::tr("座位", "Seat"),
                    rec.seat
                ))
                .size(12.0)
                .monospace()
                .color(palette.text_secondary),
            );

            ui.add_space(12.0);
            // Vector passport arrival ink stamp
            let stamp = PassportStamp {
                iata: to.iata.to_string(),
                visits: ctrl
                    .log
                    .summary()
                    .stamps
                    .iter()
                    .find(|s| s.iata == to.iata)
                    .map(|s| s.visits)
                    .unwrap_or(1),
                first_visited_at: rec.ended_at.clone(),
                last_visited_at: rec.ended_at.clone(),
            };
            paint_passport_stamp_badge(ui, &stamp, 136.0, palette);

            ui.add_space(10.0);
            if landed.is_new_city {
                ui.label(
                    RichText::new(crate::i18n::tr(
                        "已解锁全新城市护照印章",
                        "New city passport stamp unlocked",
                    ))
                    .size(12.5)
                    .strong()
                    .color(palette.accent),
                );
            }
            if landed.new_tier != landed.prev_tier {
                let tier_lbl = if crate::i18n::is_en() {
                    landed.new_tier.label_en()
                } else {
                    landed.new_tier.label_zh()
                };
                ui.label(
                    RichText::new(crate::trf!(
                        "常客等级晋升：{tier_lbl}",
                        "Frequent Flyer Tier Upgraded: {tier_lbl}"
                    ))
                    .size(12.5)
                    .strong()
                    .color(palette.accent_warm),
                );
            }

            ui.add_space(10.0);
            ui.columns(3, |cols| {
                metric_tile(
                    &mut cols[0],
                    crate::i18n::tr("本次里程", "Distance"),
                    &format!("+{:.0} km", rec.distance_km),
                    palette,
                );
                metric_tile(
                    &mut cols[1],
                    crate::i18n::tr("专注时长", "Focus Time"),
                    &crate::trf!("{} 分钟", "{} min", (rec.actual_secs / 60).max(1)),
                    palette,
                );
                metric_tile(
                    &mut cols[2],
                    crate::i18n::tr("本航程阅读", "Pages Read"),
                    &crate::trf!("{} 页", "{} pages", rec.pages_read),
                    palette,
                );
            });

            ui.add_space(14.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(((ui.available_width() - 280.0) * 0.5).max(0.0));
                if glass_ui::button(
                    ui,
                    crate::i18n::tr("收下印章 · 规划下一班", "Collect & Plan Next"),
                    true,
                    palette,
                )
                .clicked()
                {
                    ctrl.landed = None;
                }
                if glass_ui::button(
                    ui,
                    crate::i18n::tr("查看护照", "Open Passport"),
                    false,
                    palette,
                )
                .clicked()
                {
                    ctrl.landed = None;
                    ctrl.tab = FlightModalTab::Passport;
                }
            });
        });
    });
}

// ============================================================================
// Tab 2: Frequent-Flyer Passport & Stamps
// ============================================================================

fn show_passport_tab(
    ui: &mut Ui,
    _ctrl: &FocusFlightController,
    summary: &yejian_core::FlightLogSummary,
    palette: &YejianPalette,
) {
    // 1. Frequent-flyer tier card
    let section_w = (ui.available_width() - 28.0).max(200.0);
    glass_ui::section(ui, palette, Margin::same(14), |ui| {
        ui.set_width(section_w);
        let tier_lbl = if crate::i18n::is_en() {
            summary.tier.label_en()
        } else {
            summary.tier.label_zh()
        };
        ui.horizontal(|ui| {
            let (seal, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
            draw_yejian_seal(ui.painter(), seal);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(
                    RichText::new(crate::trf!(
                        "页间飞行护照 · {tier_lbl}",
                        "Yejian Passport · {tier_lbl}"
                    ))
                    .font(kai(16.0))
                    .color(palette.text_primary),
                );
                let next_str = match summary.next_tier_km {
                    Some(next) => crate::trf!(
                        "距下一等级还差 {:.0} km",
                        "{:.0} km to next tier",
                        (next - summary.total_distance_km).max(0.0)
                    ),
                    None => {
                        crate::i18n::tr("已达最高星海领航员等级", "Highest Celestial tier reached")
                            .to_string()
                    }
                };
                ui.label(RichText::new(next_str).size(11.0).color(palette.text_muted));
            });
        });

        ui.add_space(8.0);
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
        ui.painter()
            .rect_filled(bar, CornerRadius::same(3), palette.track);
        ui.painter().rect_filled(
            Rect::from_min_size(
                bar.min,
                vec2(bar.width() * summary.tier_progress, bar.height()),
            ),
            CornerRadius::same(3),
            palette.accent_warm,
        );

        ui.add_space(10.0);
        let hours = summary.total_focus_secs as f64 / 3600.0;
        metrics(
            ui,
            &[
                (
                    tr("累计里程", "Distance"),
                    format!("{:.0} km", summary.total_distance_km),
                ),
                (tr("专注时长", "Focus hours"), format!("{hours:.1} h")),
                (
                    tr("安全降落", "Landings"),
                    summary.completed_flights.to_string(),
                ),
                (
                    tr("解锁城市", "Cities"),
                    format!("{} / {}", summary.unique_cities, AIRPORTS.len()),
                ),
            ],
            palette,
        );
    });

    ui.add_space(10.0);

    // 2. Global Footprint Map showing all completed geodesic arcs
    let _ = paint_world_map(
        ui,
        (ui.available_width() * 0.38).clamp(190.0, 290.0),
        MapMode::Footprint {
            routes: &summary.completed_routes,
            stamps: &summary.stamps,
        },
        palette,
    );

    ui.add_space(10.0);

    // 3. Passport Stamps Grid
    ui.label(
        RichText::new(crate::trf!(
            "目的地签证印章 ({})",
            "Destination Stamps ({})",
            summary.stamps.len()
        ))
        .size(12.5)
        .strong()
        .color(palette.text_primary),
    );
    ui.add_space(6.0);

    if summary.stamps.is_empty() {
        glass_ui::section(ui, palette, Margin::same(16), |ui| {
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(crate::i18n::tr(
                        "还没有护照印章。完成一次专注飞行，即可点亮第一座城市。",
                        "No passport stamps yet. Complete your first Focus Flight to light up a city.",
                    ))
                    .size(12.0)
                    .color(palette.text_muted),
                );
            });
        });
    } else {
        let cols = ((ui.available_width() + 10.0) / 136.0)
            .floor()
            .clamp(1.0, 6.0) as usize;
        for row in summary.stamps.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for stamp in row {
                    paint_passport_stamp_badge(ui, stamp, 126.0, palette);
                }
            });
            ui.add_space(8.0);
        }
    }
}

// ============================================================================
// Tab 3: Flight Log
// ============================================================================

fn show_log_tab(
    ui: &mut Ui,
    ctrl: &mut FocusFlightController,
    palette: &YejianPalette,
    actions: &mut Vec<FlightUiAction>,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(crate::trf!(
                "历史航程记录（共 {} 条）",
                "Flight History ({} flights)",
                ctrl.log.records.len()
            ))
            .size(12.5)
            .strong()
            .color(palette.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !ctrl.log.records.is_empty()
                && glass_ui::chip(
                    ui,
                    None,
                    crate::i18n::tr("导出 Markdown 日志", "Export Markdown"),
                    false,
                    palette,
                    26.0,
                )
                .clicked()
            {
                let md = export_flight_log_markdown(&ctrl.log, crate::i18n::is_en());
                actions.push(FlightUiAction::ExportMarkdown(md));
            }
        });
    });

    ui.add_space(8.0);

    if ctrl.log.records.is_empty() {
        let (r, _) = ui.allocate_exact_size(
            vec2(
                ui.available_width(),
                (ui.available_width() / 3.0).clamp(96.0, 210.0),
            ),
            Sense::hover(),
        );
        let scene = if palette.is_dark {
            Panorama::WindowNight
        } else {
            Panorama::WindowDay
        };
        scene.paint(ui, r, CornerRadius::same(14), Color32::WHITE);
        ui.add_space(6.0);
        glass_ui::section(ui, palette, Margin::same(18), |ui| {
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(crate::i18n::tr(
                        "还没有航程记录。结束飞行后，可以在这里回顾阅读页数、专注时长与航线。",
                        "No flights yet. Your routes, reading time and pages read will appear here after your first trip.",
                    ))
                    .size(12.0)
                    .color(palette.text_muted),
                );
                ui.add_space(8.0);
                if glass_ui::button(ui, tr("返回航班", "View flight"), true, palette).clicked() {
                    ctrl.open_boarding();
                }
            });
        });
        return;
    }

    let mut delete_id: Option<String> = None;
    let row_w = (ui.available_width() - 24.0).max(170.0);
    for rec in ctrl.log.records.iter().rev() {
        glass_ui::section(ui, palette, Margin::symmetric(12, 9), |ui| {
            ui.set_width(row_w);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width((row_w-38.0).max(140.0));
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let from_name = find_airport(&rec.from_iata)
                        .map(|a| if crate::i18n::is_en() { a.city_en } else { a.city_zh })
                        .unwrap_or(rec.from_iata.as_str());
                    let to_name = find_airport(&rec.to_iata)
                        .map(|a| if crate::i18n::is_en() { a.city_en } else { a.city_zh })
                        .unwrap_or(rec.to_iata.as_str());
                    let date = rec.ended_at.get(..10).unwrap_or(&rec.ended_at);
                    let tag_lbl = if crate::i18n::is_en() {
                        rec.tag.label_en()
                    } else {
                        rec.tag.label_zh()
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("{} → {}", rec.from_iata, rec.to_iata))
                                .size(13.5)
                                .strong()
                                .monospace()
                                .color(palette.text_primary),
                        );
                        ui.label(
                            RichText::new(format!("{from_name} → {to_name}"))
                                .size(12.0)
                                .color(palette.text_secondary),
                        );
                        ui.label(
                            RichText::new(&rec.flight_number)
                                .size(10.5)
                                .monospace()
                                .color(palette.text_muted),
                        );
                    });
                    let mins = (rec.actual_secs / 60).max(1);
                    let status_str = if rec.completed {
                        crate::i18n::tr("已降落", "Landed")
                    } else {
                        crate::i18n::tr("备降", "Diverted")
                    };
                    ui.label(
                        RichText::new(crate::trf!(
                            "{date} · {status_str} · {mins} 分钟 · {:.0} km · 座位 {} · {tag_lbl} · {} 页",
                            "{date} · {status_str} · {mins} min · {:.0} km · Seat {} · {tag_lbl} · {} pg",
                            rec.distance_km,
                            rec.seat,
                            rec.pages_read
                        ))
                        .size(11.0)
                        .color(palette.text_muted),
                    );
                    if let Some(doc_title) = &rec.doc_title {
                        ui.label(
                            RichText::new(doc_title)
                                .size(10.5)
                                .color(palette.text_secondary),
                        );
                    }
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if glass_ui::icon_button(
                        ui,
                        IconKind::Trash,
                        crate::i18n::tr("删除记录", "Delete record"),
                        false,
                        palette,
                        24.0,
                    )
                    .clicked()
                    {
                        delete_id = Some(rec.id.clone());
                    }
                });
            });
        });
        ui.add_space(6.0);
    }

    if let Some(id) = delete_id
        && ctrl.log.remove_record(&id)
    {
        actions.push(FlightUiAction::PersistLog);
    }
}

// ============================================================================
// Vector Boarding Pass Renderer
// ============================================================================

struct BoardingPassSpec<'a> {
    flight_number: &'a str,
    from: &'static Airport,
    to: &'static Airport,
    mystery: bool,
    seat: &'a str,
    cabin: CabinClass,
    tag: FocusTag,
    duration_mins: u32,
    distance_km: f64,
    doc_title: Option<&'a str>,
}

#[path = "flight/ticket.rs"]
mod ticket;
use ticket::paint_boarding_pass;

#[path = "flight/atlas.rs"]
mod atlas;
use atlas::{MapMode, paint_rotated_plane, paint_world_map};

fn paint_dashed_line(p: &egui::Painter, a: Pos2, b: Pos2, dash: f32, gap: f32, stroke: Stroke) {
    let delta = b - a;
    let len = delta.length();
    if len <= 1.0 {
        return;
    }
    let dir = delta / len;
    let step = (dash + gap).max(2.0);
    let mut d = 0.0;
    while d < len {
        let d1 = (d + dash).min(len);
        p.line_segment([a + dir * d, a + dir * d1], stroke);
        d += step;
    }
}

// ============================================================================
// Vector Passport Entry Stamp Badge
// ============================================================================

fn paint_passport_stamp_badge(
    ui: &mut Ui,
    stamp: &PassportStamp,
    width: f32,
    palette: &YejianPalette,
) {
    let h = 114.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter();
    let airport = find_airport(&stamp.iata);
    let hash = stamp
        .iata
        .bytes()
        .fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32));
    let ink = match hash % 3 {
        0 => palette.accent,
        1 => palette.accent_warm,
        _ => Color32::from_rgb(
            if palette.is_dark { 114 } else { 54 },
            if palette.is_dark { 172 } else { 114 },
            if palette.is_dark { 236 } else { 188 },
        ),
    };

    p.rect_filled(
        rect,
        CornerRadius::same(14),
        ink.gamma_multiply(if palette.is_dark { 0.11 } else { 0.08 }),
    );
    p.rect_stroke(
        rect,
        CornerRadius::same(14),
        Stroke::new(1.4, ink.gamma_multiply(0.7)),
        StrokeKind::Inside,
    );
    p.rect_stroke(
        rect.shrink(4.0),
        CornerRadius::same(10),
        Stroke::new(0.8, ink.gamma_multiply(0.45)),
        StrokeKind::Inside,
    );

    let city = airport
        .map(|a| {
            if crate::i18n::is_en() {
                a.city_en
            } else {
                a.city_zh
            }
        })
        .unwrap_or(stamp.iata.as_str());
    let motto = airport
        .map(|a| {
            if crate::i18n::is_en() {
                a.stamp_motto_en
            } else {
                a.stamp_motto_zh
            }
        })
        .unwrap_or("YEJIAN");
    let date = stamp
        .last_visited_at
        .get(..10)
        .unwrap_or(&stamp.last_visited_at);

    p.text(
        pos2(rect.center().x, rect.top() + 18.0),
        Align2::CENTER_CENTER,
        format!("ARRIVED · x{}", stamp.visits),
        FontId::monospace(9.0),
        ink.gamma_multiply(0.85),
    );
    p.text(
        pos2(rect.center().x, rect.top() + 42.0),
        Align2::CENTER_CENTER,
        &stamp.iata,
        FontId::monospace(21.0),
        ink,
    );
    p.text(
        pos2(rect.center().x, rect.top() + 64.0),
        Align2::CENTER_CENTER,
        city,
        FontId::proportional(11.5),
        palette.text_primary,
    );
    p.text(
        pos2(rect.center().x, rect.top() + 80.0),
        Align2::CENTER_CENTER,
        motto,
        FontId::proportional(9.5),
        palette.text_muted,
    );
    p.text(
        pos2(rect.center().x, rect.bottom() - 10.0),
        Align2::CENTER_CENTER,
        date,
        FontId::monospace(8.5),
        ink.gamma_multiply(0.75),
    );
}

// ============================================================================
// Small UI Helpers
// ============================================================================

fn metrics(ui: &mut Ui, items: &[(&str, String)], palette: &YejianPalette) {
    let columns = if ui.available_width() < 550.0 { 2 } else { 4 };
    for row in items.chunks(columns) {
        ui.columns(columns, |cols| {
            for ((label, value), col) in row.iter().zip(cols) {
                metric_tile(col, label, value, palette);
            }
        });
    }
}

fn flight_track(ui: &mut Ui, progress: f64, p: &YejianPalette) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 19.0), Sense::hover());
    let y = r.center().y;
    let a = pos2(r.left() + 9.0, y);
    let b = pos2(r.right() - 9.0, y);
    let center = a + (b - a) * progress.clamp(0.0, 1.0) as f32;
    let painter = ui.painter();
    paint_dashed_line(painter, center, b, 4.0, 4.0, Stroke::new(1.6, p.track));
    painter.line_segment([a, center], Stroke::new(2.0, p.accent));
    painter.circle_filled(a, 3.0, p.accent);
    painter.circle_stroke(b, 3.0, Stroke::new(1.5, p.accent));
    paint_rotated_plane(painter, center, 0.0, 10.0, p.accent);
}

fn metric_tile(ui: &mut Ui, label: &str, value: &str, palette: &YejianPalette) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(label).size(11.5).color(palette.text_muted));
        ui.label(
            RichText::new(value)
                .size(13.0)
                .strong()
                .monospace()
                .color(palette.text_primary),
        );
    });
}

fn short_tag_label(tag: FocusTag) -> &'static str {
    if crate::i18n::is_en() {
        match tag {
            FocusTag::DeepRead => "Read",
            FocusTag::Research => "Paper",
            FocusTag::Study => "Study",
            FocusTag::Writing => "Write",
            FocusTag::Leisure => "Flow",
        }
    } else {
        match tag {
            FocusTag::DeepRead => "精读",
            FocusTag::Research => "科研",
            FocusTag::Study => "备考",
            FocusTag::Writing => "写作",
            FocusTag::Leisure => "闲读",
        }
    }
}

fn format_mm_ss(total_secs: u64) -> String {
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins:02}:{secs:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_flight_controller_full_lifecycle() {
        let mut ctrl = FocusFlightController {
            from_iata: "PVG".to_string(),
            to_iata: "NRT".to_string(),
            seat: "1A".to_string(),
            duration_mins: 10,
            auto_hide_on_takeoff: true,
            open: true,
            ..Default::default()
        };

        let doc = FlightDocContext {
            doc_key: Some("book.pdf::1024".into()),
            doc_title: Some("book.pdf".into()),
            current_page: Some(3),
        };
        assert!(ctrl.start_flight(&doc));
        assert!(ctrl.is_flying());
        assert!(!ctrl.open, "auto_hide_on_takeoff should close the modal");

        ctrl.note_page_visit(4);
        ctrl.note_page_visit(5);

        let start = ctrl.active.as_ref().unwrap().last_tick_unix.unwrap();
        // Halfway through 10 minutes
        assert!(ctrl.tick(start + 300.0).is_none());
        let active = ctrl.active.as_ref().unwrap();
        assert!((active.progress() - 0.5).abs() < 0.01);
        assert_eq!(active.visited_pages.len(), 3);

        // Complete flight
        let rec = ctrl
            .tick(start + 605.0)
            .expect("flight should land once elapsed >= planned");
        assert!(!ctrl.is_flying());
        assert!(rec.completed);
        assert_eq!(rec.from_iata, "PVG");
        assert_eq!(rec.to_iata, "NRT");
        assert_eq!(rec.seat, "1A");
        assert_eq!(rec.cabin, CabinClass::First);
        assert_eq!(rec.pages_read, 3);
        assert!(ctrl.landed.is_some());
        assert!(ctrl.landed.as_ref().unwrap().is_new_city);
        assert!(ctrl.open, "modal should reopen on landing");
        assert_eq!(ctrl.log.records.len(), 1);
    }

    #[test]
    fn focus_flight_mystery_and_diversion() {
        let mut ctrl = FocusFlightController {
            from_iata: "YYZ".to_string(),
            mystery_mode: true,
            duration_mins: 45,
            ..Default::default()
        };
        let doc = FlightDocContext::default();
        assert!(ctrl.start_flight(&doc));
        let active = ctrl.active.as_ref().unwrap();
        assert!(active.mystery);
        assert_ne!(active.to_iata, "YYZ");

        let rec = ctrl
            .complete_active_flight(false)
            .expect("diversion should record a diverted entry");
        assert!(!rec.completed);
        assert_eq!(ctrl.log.summary().completed_flights, 0);
        assert_eq!(ctrl.log.summary().diverted_flights, 1);
    }

    #[test]
    fn hud_dock_corner_defaults_and_clockwise_wraparound() {
        let mut ctrl = FocusFlightController::default();
        assert_eq!(ctrl.mini_dock, None);
        assert!(!ctrl.mini_snap_pending);
        assert_eq!(ctrl.mini_dock_corner(false), HudDockCorner::BottomLeft);
        assert_eq!(ctrl.mini_dock_corner(true), HudDockCorner::BottomRight);

        // Full 4-corner clockwise cycle starting from BottomLeft (with_timer = false).
        assert_eq!(ctrl.cycle_mini_dock(false), HudDockCorner::TopLeft);
        assert!(ctrl.mini_snap_pending);
        ctrl.mini_snap_pending = false;

        assert_eq!(ctrl.cycle_mini_dock(false), HudDockCorner::TopRight);
        assert!(ctrl.mini_snap_pending);
        ctrl.mini_snap_pending = false;

        assert_eq!(ctrl.cycle_mini_dock(false), HudDockCorner::BottomRight);
        assert!(ctrl.mini_snap_pending);
        ctrl.mini_snap_pending = false;

        assert_eq!(ctrl.cycle_mini_dock(false), HudDockCorner::BottomLeft);
        assert!(ctrl.mini_snap_pending);

        // Full 4-corner clockwise cycle starting from BottomRight (with_timer = true).
        let mut with_timer_ctrl = FocusFlightController::default();
        assert_eq!(
            with_timer_ctrl.cycle_mini_dock(true),
            HudDockCorner::BottomLeft
        );
        assert!(with_timer_ctrl.mini_snap_pending);
        assert_eq!(with_timer_ctrl.cycle_mini_dock(true), HudDockCorner::TopLeft);
        assert_eq!(
            with_timer_ctrl.cycle_mini_dock(true),
            HudDockCorner::TopRight
        );
        assert_eq!(
            with_timer_ctrl.cycle_mini_dock(true),
            HudDockCorner::BottomRight
        );
    }

    #[test]
    fn hud_dock_corner_anchor_clearance_wide_and_narrow() {
        let wide = Rect::from_min_max(pos2(10.0, 20.0), pos2(1310.0, 820.0)); // 1300 x 800
        let narrow = Rect::from_min_max(pos2(0.0, 0.0), pos2(900.0, 700.0)); // 900 x 700

        // Wide viewport: 20 px bottom clearance, 68 px top clearance, 16 px horizontal inset.
        assert_eq!(
            HudDockCorner::BottomLeft.anchor(wide),
            (Align2::LEFT_BOTTOM, pos2(26.0, 800.0))
        );
        assert_eq!(
            HudDockCorner::BottomRight.anchor(wide),
            (Align2::RIGHT_BOTTOM, pos2(1294.0, 800.0))
        );
        assert_eq!(
            HudDockCorner::TopLeft.anchor(wide),
            (Align2::LEFT_TOP, pos2(26.0, 88.0))
        );
        assert_eq!(
            HudDockCorner::TopRight.anchor(wide),
            (Align2::RIGHT_TOP, pos2(1294.0, 88.0))
        );

        // Narrow viewport (< 1110 px): 86 px bottom clearance, >= 68 px top clearance.
        let (bl_pivot, bl_pos) = HudDockCorner::BottomLeft.anchor(narrow);
        assert_eq!(bl_pivot, Align2::LEFT_BOTTOM);
        assert_eq!(bl_pos, pos2(16.0, 700.0 - 86.0));

        let (br_pivot, br_pos) = HudDockCorner::BottomRight.anchor(narrow);
        assert_eq!(br_pivot, Align2::RIGHT_BOTTOM);
        assert_eq!(br_pos, pos2(900.0 - 16.0, 700.0 - 86.0));

        for corner in [HudDockCorner::TopLeft, HudDockCorner::TopRight] {
            let (_, pos) = corner.anchor(narrow);
            assert!(
                pos.y - narrow.top() >= 68.0,
                "top corner {corner:?} must clear the 58 px floating top bar"
            );
            assert!(narrow.contains(pos));
        }
    }

    #[test]
    fn show_flight_mini_hud_snaps_and_clears_pending_flag() {
        let ctx = egui::Context::default();
        let viewport = Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0));
        let palette = crate::style::YejianPalette::for_polarity(false);

        let mut ctrl = FocusFlightController {
            auto_hide_on_takeoff: true,
            ..Default::default()
        };
        assert!(ctrl.start_flight(&FlightDocContext::default()));
        assert!(!ctrl.open);

        let area_id = egui::Id::unique(("yejian_focus_flight_mini_hud", false));
        let run_frame = |ctrl: &mut FocusFlightController| {
            let input = egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                show_flight_mini_hud(ui.ctx(), ctrl, viewport, false, &palette);
            });
            output.textures_delta.clear();
            egui::AreaState::load(&ctx, area_id).map(|s| s.rect())
        };

        // Initial frame docks at BottomLeft.
        let r0 = run_frame(&mut ctrl).expect("HUD area should render");
        assert!(r0.left() < viewport.center().x);
        assert!(r0.bottom() > viewport.center().y);

        // Cycle to TopLeft and render: snap flag activates and is cleared after the snap frame.
        ctrl.cycle_mini_dock(false);
        assert!(ctrl.mini_snap_pending);
        let r1 = run_frame(&mut ctrl).expect("HUD area should render at TopLeft");
        assert!(!ctrl.mini_snap_pending);
        assert!(r1.left() < viewport.center().x);
        assert!(r1.top() >= 68.0 - 1.0 && r1.top() < viewport.center().y);

        // Cycle to TopRight.
        ctrl.cycle_mini_dock(false);
        let r2 = run_frame(&mut ctrl).expect("HUD area should render at TopRight");
        assert!(!ctrl.mini_snap_pending);
        assert!(r2.right() > viewport.center().x);
        assert!(r2.top() >= 68.0 - 1.0 && r2.top() < viewport.center().y);

        // Cycle to BottomRight and verify collapsed pill stays snapped on subsequent frames.
        ctrl.mini_collapsed = true;
        ctrl.cycle_mini_dock(false);
        let r3 = run_frame(&mut ctrl).expect("Collapsed HUD pill should render at BottomRight");
        assert!(!ctrl.mini_snap_pending);
        assert!(r3.right() > viewport.center().x);
        assert!(r3.bottom() > viewport.center().y);

        let r4 = run_frame(&mut ctrl).expect("Subsequent frame should preserve docked position");
        assert!(!ctrl.mini_snap_pending);
        assert!(r4.right() > viewport.center().x);
        assert!(r4.bottom() > viewport.center().y);
    }

    #[test]
    fn cabin_seat_targets_meet_wcag_minimum_size_and_fit_fuselage() {
        const {
            assert!(SEAT_ROW_HEIGHT >= 26.0);
        }
        assert_eq!(SEAT_ROW_HEIGHT, 28.0);

        for cabin in [CabinClass::First, CabinClass::Business, CabinClass::Economy] {
            let (w, h) = seat_size(cabin);
            assert!(
                w >= 24.0 && h >= 24.0,
                "{cabin:?} seat target {w}x{h}px must be at least 24x24px (WCAG 2.2 SC 2.5.8)"
            );
            assert!(
                SEAT_ROW_HEIGHT >= h,
                "SEAT_ROW_HEIGHT ({SEAT_ROW_HEIGHT}px) must not overlap {cabin:?} seat height ({h}px)"
            );
        }

        // All 8 rows must fit vertically inside CABIN_FUSELAGE_HEIGHT.
        let (_, econ_h) = seat_size(CabinClass::Economy);
        let rows_bottom = 25.0 + 7.0 * SEAT_ROW_HEIGHT + econ_h;
        assert!(
            rows_bottom < CABIN_FUSELAGE_HEIGHT,
            "8 cabin rows extend to {rows_bottom}px, exceeding fuselage height {CABIN_FUSELAGE_HEIGHT}px"
        );

        // 6 Economy columns (10px aisle half, 4px gap) must clear the 6px-inset window markers.
        let (econ_w, _) = seat_size(CabinClass::Economy);
        let econ_span = 2.0 * (10.0 + 3.0 * econ_w + 2.0 * 4.0);
        let usable_hull_w = CABIN_FUSELAGE_MIN_WIDTH - 2.0 * 6.0;
        assert!(
            econ_span < usable_hull_w,
            "Economy row width {econ_span}px must fit inside usable hull width {usable_hull_w}px"
        );
    }

    #[test]
    fn dark_duration_slider_track_meets_wcag_non_text_contrast() {
        fn srgb_to_linear(c: u8) -> f64 {
            let s = f64::from(c) / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        }
        fn luminance(c: Color32) -> f64 {
            let [r, g, b, _] = c.to_srgba_unmultiplied();
            0.2126 * srgb_to_linear(r) + 0.7152 * srgb_to_linear(g) + 0.0722 * srgb_to_linear(b)
        }
        fn composite_over(fg: Color32, bg: Color32) -> Color32 {
            let [fr, fg_c, fb, fa] = fg.to_srgba_unmultiplied();
            let [br, bg_c, bb, _] = bg.to_srgba_unmultiplied();
            let a = f64::from(fa) / 255.0;
            let mix = |f: u8, b: u8| (f64::from(f) * a + f64::from(b) * (1.0 - a)).round() as u8;
            Color32::from_rgb(mix(fr, br), mix(fg_c, bg_c), mix(fb, bb))
        }
        fn contrast_ratio(fg: Color32, bg: Color32) -> f64 {
            let l1 = luminance(composite_over(fg, bg));
            let l2 = luminance(bg);
            let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
            (hi + 0.05) / (lo + 0.05)
        }

        let dark = crate::style::YejianPalette::for_polarity(true);
        let panel_center = Color32::from_rgb(32, 46, 52);
        let lens_over_panel = composite_over(
            Color32::from_rgba_unmultiplied(80, 105, 111, (0.46 * 255.0_f64).round() as u8),
            panel_center,
        );
        let dark_surfaces = [
            ("Surface::Panel edge", Color32::from_rgb(16, 29, 36)),
            ("pill_bg / popup_fill", Color32::from_rgb(24, 38, 43)),
            ("Surface::Panel center", panel_center),
            ("Surface::Lens over Panel", lens_over_panel),
        ];

        for (surface_name, bg) in dark_surfaces {
            let ratio = contrast_ratio(dark.track, bg);
            assert!(
                ratio >= 3.0,
                "dark duration slider track on {surface_name} contrast {ratio:.2}:1 < 3.0:1 (WCAG 2.2 SC 1.4.11)"
            );
        }
    }

    #[test]
    fn flight_and_listening_controls_expose_accessible_names() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let palette = crate::style::YejianPalette::for_polarity(false);
        let viewport = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 900.0));
        let mut ctrl = FocusFlightController::default();
        let doc = FlightDocContext::default();
        let mut actions = Vec::new();

        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    show_boarding_takeoff_bar(ui, &mut ctrl, &doc, &palette, &mut actions);
                    show_route_and_duration_controls(ui, &mut ctrl, 1200.0, &palette, &mut actions);
                    listening::panel(ui, &mut ctrl, &palette, &mut actions);
                });
            },
        );
        output.textures_delta.clear();
        let update = output
            .platform_output
            .accesskit_update
            .expect("AccessKit tree update expected");
        let has = |role: egui::accesskit::Role, label: &str| {
            update
                .nodes
                .iter()
                .any(|(_, n)| n.role() == role && n.label() == Some(label))
        };

        assert!(has(
            egui::accesskit::Role::Switch,
            tr("起飞后收起面板，专注阅读", "Minimize on takeoff")
        ));
        assert!(has(
            egui::accesskit::Role::ComboBox,
            tr("出发机场", "Departure airport")
        ));
        assert!(has(
            egui::accesskit::Role::ComboBox,
            tr("目的地机场", "Arrival airport")
        ));
        assert!(has(
            egui::accesskit::Role::Button,
            tr("交换起降城市", "Swap departure & arrival")
        ));
        assert!(has(
            egui::accesskit::Role::Slider,
            tr("飞行时长（分钟）", "Flight duration (minutes)")
        ));
        assert!(has(
            egui::accesskit::Role::Slider,
            tr("音量", "Volume")
        ));
    }

    #[test]
    fn seat_cell_paints_focus_ring_for_selected_and_unselected_seats() {
        let seat = &CABIN_SEATS[0];
        for is_dark in [false, true] {
            for selected in [false, true] {
                let ctx = egui::Context::default();
                let palette = crate::style::YejianPalette::for_polarity(is_dark);
                let viewport = Rect::from_min_size(Pos2::ZERO, vec2(200.0, 100.0));
                let seat_rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(43.0, 19.0));
                let mut seat_id = None;

                let mut init = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(viewport),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            seat_id = Some(ui.make_persistent_id(("yejian_seat", seat.code)));
                            paint_seat_cell(ui, seat_rect, seat, selected, &palette);
                        });
                    },
                );
                init.textures_delta.clear();

                ctx.memory_mut(|m| m.request_focus(seat_id.unwrap()));
                let mut focused = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(viewport),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            paint_seat_cell(ui, seat_rect, seat, selected, &palette);
                        });
                    },
                );
                focused.textures_delta.clear();

                fn has_accent_stroke(shape: &egui::Shape, accent: Color32) -> bool {
                    match shape {
                        egui::Shape::Rect(r) => {
                            r.stroke.color == accent && (r.stroke.width - 2.0).abs() < 0.01
                        }
                        egui::Shape::Vec(v) => v.iter().any(|s| has_accent_stroke(s, accent)),
                        _ => false,
                    }
                }
                assert!(
                    focused
                        .shapes
                        .iter()
                        .any(|cs| has_accent_stroke(&cs.shape, palette.accent)),
                    "paint_seat_cell must paint two-color focus ring (is_dark={is_dark}, selected={selected})"
                );
            }
        }
    }
}
