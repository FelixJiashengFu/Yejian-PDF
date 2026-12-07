//! Focus Flight (专注飞行) — Liquid Glass boarding pass, interactive offline vector
//! world route map, cabin seat picker, live flight telemetry HUD, passport stamps,
//! and flight log.
//!
//! Shared file-for-file between `yejian-desktop` and `yejian-web` (zero `std::time::Instant`,
//! zero direct filesystem / dialog calls — all persistence and exports flow through
//! [`FlightUiAction`]).

use std::collections::BTreeSet;
use std::sync::OnceLock;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, RichText, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use yejian_core::{
    AIRPORTS, Airport, CABIN_SEATS, CabinClass, FlightLogState, FlightRecord, FlyerTier, FocusTag,
    NewFlightRecord, PassportStamp, WORLD_CONTINENTS, cabin_for_seat, compute_flight_telemetry, current_flight_timestamp, current_unix_secs_f64,
    default_arrival_airport, default_departure_airport, derive_gate_code,
    export_flight_log_markdown, find_airport, find_seat, generate_flight_number,
    great_circle_distance_km, interpolate_great_circle, recommended_focus_minutes,
    sample_great_circle_segments, screen_heading_radians, suggest_destination_for_duration,
};

use crate::glass::Surface;
use crate::glass_ui;
use crate::icons::{IconKind, draw_yejian_seal, paint_icon};
use crate::style::{YejianPalette, floating_glass, kai};

/// Active tab inside the Focus Flight modal (`P`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FlightModalTab {
    #[default]
    Flight,
    Passport,
    Log,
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
        (self.planned_secs - self.accumulated_secs)
            .max(0.0)
            .ceil() as u64
    }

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
}

impl Default for FocusFlightController {
    fn default() -> Self {
        Self::from_log(FlightLogState::default())
    }
}

impl FocusFlightController {
    pub fn from_log(log: FlightLogState) -> Self {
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
        }
    }

    pub fn is_flying(&self) -> bool {
        self.active.is_some()
    }

    pub fn is_running(&self) -> bool {
        self.active.as_ref().is_some_and(|f| !f.paused)
    }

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
        let had_city = prev_summary
            .stamps
            .iter()
            .any(|s| s.iata == flight.to_iata);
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
    let modal_w = (screen.width() - 48.0).clamp(320.0, 680.0);
    let show_boarding_footer =
        ctrl.tab == FlightModalTab::Flight && ctrl.active.is_none() && ctrl.landed.is_none();
    let reserved_chrome = if show_boarding_footer { 222.0 } else { 196.0 };
    let target_body_h = (screen.height() - reserved_chrome).clamp(320.0, 595.0);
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
                Margin::same(18),
                |ui| {
                    ui.set_width(modal_w);

                    // Header row
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                        ui.painter().add(
                            palette
                                .glass(Surface::Lens)
                                .radius(15.0)
                                .tint(palette.accent)
                                .shape(ui.ctx(), ir),
                        );
                        paint_icon(
                            ui.painter(),
                            ir.shrink(7.0),
                            IconKind::Airplane,
                            palette.accent_fg,
                        );
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(
                                RichText::new(crate::i18n::tr("专注飞行", "Focus Flight"))
                                    .font(kai(19.0))
                                    .color(palette.text_primary),
                            );
                            ui.label(
                                RichText::new(crate::i18n::tr(
                                    "YEJIAN AIRLINES · 把每一段阅读化作一次静心航程",
                                    "YEJIAN AIRLINES · Turn each reading session into a quiet flight",
                                ))
                                .size(10.5)
                                .color(palette.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                            if glass_ui::close_button(
                                ui,
                                crate::i18n::tr("关闭专注飞行 (Esc)", "Close Focus Flight (Esc)"),
                                palette,
                            )
                            .clicked()
                            {
                                open_flag = false;
                            }
                        });
                    });

                    ui.add_space(10.0);

                    // Segmented tabs: Flight / Passport / Log
                    let summary = ctrl.log.summary();
                    let flight_badge = ctrl
                        .active
                        .as_ref()
                        .map(|f| format_mm_ss(f.remaining_secs()));
                    let passport_badge = format!("{}/{}", summary.unique_cities, AIRPORTS.len());
                    let log_badge = ctrl.log.records.len().to_string();

                    let tab_flight_label = if ctrl.is_flying() {
                        crate::i18n::tr("航行中", "In Flight")
                    } else {
                        crate::i18n::tr("值机与登机牌", "Boarding")
                    };
                    let segs = [
                        {
                            let mut s = glass_ui::Seg::text(tab_flight_label);
                            if let Some(ref b) = flight_badge {
                                s = s.badge(b.as_str());
                            }
                            s
                        },
                        glass_ui::Seg::text(crate::i18n::tr("飞行护照", "Passport"))
                            .badge(passport_badge.as_str()),
                        glass_ui::Seg::text(crate::i18n::tr("航程日志", "Flight Log"))
                            .badge(log_badge.as_str()),
                    ];
                    let current_tab = match ctrl.tab {
                        FlightModalTab::Flight => 0,
                        FlightModalTab::Passport => 1,
                        FlightModalTab::Log => 2,
                    };
                    if let Some(i) = glass_ui::segmented(
                        ui,
                        "yejian_flight_modal_tabs",
                        &segs,
                        current_tab,
                        palette,
                        32.0,
                        true,
                    ) {
                        ctrl.tab = match i {
                            0 => FlightModalTab::Flight,
                            1 => FlightModalTab::Passport,
                            _ => FlightModalTab::Log,
                        };
                    }

                    ui.add_space(12.0);

                    egui::ScrollArea::vertical()
                        .id_salt("yejian_flight_modal_scroll")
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
                            FlightModalTab::Log => {
                                show_log_tab(ui, ctrl, palette, &mut actions);
                            }
                        });

                    if show_boarding_footer {
                        ui.add_space(10.0);
                        glass_ui::hdivider(ui, palette);
                        ui.add_space(8.0);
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
    bottom_offset_extra: f32,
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
    egui::Area::new(egui::Id::unique("yejian_focus_flight_mini_hud"))
        .anchor(
            Align2::LEFT_BOTTOM,
            vec2(
                viewport_rect.left() - screen.left() + 18.0,
                viewport_rect.bottom() - screen.bottom() - 22.0 - bottom_offset_extra,
            ),
        )
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            floating_glass(ui, palette, 22.0, Margin::symmetric(14, 11), |ui| {
                ui.set_width(244.0);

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
                            "点击展开航线地图与登机牌 (P)",
                            "Open route map & boarding pass (P)",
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
                        if glass_ui::chip(
                            ui,
                            None,
                            crate::i18n::tr("航图", "Map"),
                            false,
                            palette,
                            22.0,
                        )
                        .clicked()
                        {
                            reopen = true;
                        }
                    });
                });

                ui.add_space(5.0);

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
                            flight.last_tick_unix =
                                (!flight.paused).then(current_unix_secs_f64);
                        }
                    });
                });

                ui.add_space(6.0);

                // Mini curved flight track bar with tiny airplane dot
                let (track_rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::hover());
                let p = ui.painter();
                let y = track_rect.center().y;
                let x0 = track_rect.left() + 4.0;
                let x1 = track_rect.right() - 4.0;
                let cur_x = x0 + (x1 - x0) * (progress as f32);
                p.line_segment([pos2(x0, y), pos2(x1, y)], Stroke::new(2.0, palette.track));
                p.line_segment(
                    [pos2(x0, y), pos2(cur_x, y)],
                    Stroke::new(2.4, palette.accent),
                );
                p.circle_filled(pos2(x0, y), 2.5, palette.accent);
                p.circle_filled(pos2(x1, y), 2.5, palette.text_muted);
                paint_rotated_plane(p, pos2(cur_x, y), 0.0, 5.5, palette.accent);

                ui.add_space(4.0);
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

    if reopen {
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

    // 1. Interactive World Route Map
    let map_h = if ui.available_width() >= 540.0 {
        126.0
    } else {
        120.0
    };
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
            "点击地图上的城市设为目的地 · 右键设为出发地",
            "Click any city on the map for destination · Right-click for departure",
        ))
        .size(10.0)
        .color(palette.text_muted),
    );
    ui.add_space(5.0);

    // 2. Two-column check-in controls (Route + Duration + Tag | Cabin Seat Map)
    let wide = ui.available_width() >= 540.0;
    if wide {
        ui.columns(2, |cols| {
            cols[0].set_min_width(310.0);
            show_route_and_duration_controls(&mut cols[0], ctrl, distance_km, palette, actions);
            show_cabin_seat_picker(&mut cols[1], ctrl, palette, actions);
        });
    } else {
        show_route_and_duration_controls(ui, ctrl, distance_km, palette, actions);
        ui.add_space(6.0);
        show_cabin_seat_picker(ui, ctrl, palette, actions);
    }

    ui.add_space(7.0);

    // 3. Perforated Boarding Pass Preview (Takeoff CTA bar is pinned outside ScrollArea)
    let from = ctrl.from_airport();
    let to = ctrl.to_airport();
    let distance_km = great_circle_distance_km(from, to);
    let seq = ctrl.log.records.len() as u32 + 1;
    let preview_num = generate_flight_number(from.iata, to.iata, seq);
    paint_boarding_pass(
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
    );
}

fn show_boarding_takeoff_bar(
    ui: &mut Ui,
    ctrl: &mut FocusFlightController,
    doc: &FlightDocContext,
    palette: &YejianPalette,
    actions: &mut Vec<FlightUiAction>,
) {
    ui.horizontal(|ui| {
        if glass_ui::switch(ui, &mut ctrl.auto_hide_on_takeoff, palette).changed() {
            ctrl.sync_prefs_to_log();
            actions.push(FlightUiAction::PersistLog);
        }
        ui.label(
            RichText::new(crate::i18n::tr(
                "起飞后收起面板，专注阅读",
                "Minimize panel on takeoff",
            ))
            .size(11.5)
            .color(palette.text_secondary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if glass_ui::chip(
                ui,
                Some(IconKind::Airplane),
                crate::i18n::tr("登机起飞", "Board & Take Off"),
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
        ui.set_min_height(206.0);
        ui.label(
            RichText::new(crate::i18n::tr("航线与专注时长", "Route & Focus Duration"))
                .size(12.5)
                .strong()
                .color(palette.text_primary),
        );
        ui.add_space(4.0);

        // Departure & Arrival pickers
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
            egui::ComboBox::from_id_salt("yejian_flight_from")
                .width(114.0)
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

            if glass_ui::chip(ui, None, "↔", false, palette, 24.0)
                .on_hover_text(crate::i18n::tr("交换起降城市", "Swap departure & arrival"))
                .clicked()
            {
                std::mem::swap(&mut ctrl.from_iata, &mut ctrl.to_iata);
                route_changed = true;
            }

            if ctrl.mystery_mode {
                ui.label(
                    RichText::new(crate::i18n::tr("??? 盲盒目的地", "??? Mystery"))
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
                egui::ComboBox::from_id_salt("yejian_flight_to")
                    .width(114.0)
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
                crate::i18n::tr("盲盒航线 ???", "Mystery ???"),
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
        let mut slider_pal = *palette;
        if slider_pal.is_dark {
            slider_pal.track = Color32::from_rgba_unmultiplied(255, 255, 255, 48);
        }
        let slider_changed = ui
            .allocate_ui(vec2(section_w, 22.0), |ui| {
                glass_ui::slider(ui, &mut mins_f, 5.0..=180.0, &slider_pal).changed()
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

fn show_cabin_seat_picker(
    ui: &mut Ui,
    ctrl: &mut FocusFlightController,
    palette: &YejianPalette,
    actions: &mut Vec<FlightUiAction>,
) {
    let section_w = (ui.available_width() - 22.0).max(200.0);
    glass_ui::section(ui, palette, Margin::same(10), |ui| {
        ui.set_width(section_w);
        ui.set_min_height(206.0);
        let cabin = cabin_for_seat(&ctrl.seat);
        let seat_meta = find_seat(&ctrl.seat);
        let pos_lbl = if seat_meta.is_some_and(|s| s.is_window) {
            crate::i18n::tr("靠窗", "Window")
        } else {
            crate::i18n::tr("过道/中座", "Aisle")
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
        let fuselage_w = ui.available_width().clamp(200.0, 290.0);
        let fuselage_h = 166.0;
        let (rect, _) = ui.allocate_exact_size(vec2(fuselage_w, fuselage_h), Sense::hover());

        // Cabin hull outline
        let hull_fill = if palette.is_dark {
            Color32::from_rgba_unmultiplied(18, 22, 32, 160)
        } else {
            Color32::from_rgba_unmultiplied(244, 246, 250, 210)
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::same(22), hull_fill);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(22),
            Stroke::new(1.0, palette.border_subtle),
            StrokeKind::Inside,
        );

        // Subtle cabin nose arc & wing hints
        let nose_y = rect.top() + 11.0;
        ui.painter().text(
            pos2(rect.center().x, nose_y),
            Align2::CENTER_CENTER,
            crate::i18n::tr("机头 · COCKPIT", "NOSE · COCKPIT"),
            FontId::monospace(8.5),
            palette.text_muted,
        );

        let rows_top = rect.top() + 21.0;
        let row_h = 17.5;
        let mut newly_picked: Option<&'static str> = None;

        for row in 1u8..=8 {
            let y = rows_top + (row as f32 - 1.0) * row_h;
            let row_seats: Vec<_> = CABIN_SEATS.iter().filter(|s| s.row == row).collect();
            let row_cabin = row_seats
                .first()
                .map(|s| s.cabin)
                .unwrap_or(CabinClass::Economy);

            // Row number in the center aisle
            ui.painter().text(
                pos2(rect.center().x, y + 7.0),
                Align2::CENTER_CENTER,
                format!("{row}"),
                FontId::monospace(9.0),
                palette.text_muted,
            );

            // Tiny window ticks along fuselage left & right walls
            ui.painter().line_segment(
                [pos2(rect.left() + 4.0, y + 3.0), pos2(rect.left() + 4.0, y + 10.5)],
                Stroke::new(2.0, palette.accent_warm.gamma_multiply(0.45)),
            );
            ui.painter().line_segment(
                [
                    pos2(rect.right() - 4.0, y + 3.0),
                    pos2(rect.right() - 4.0, y + 10.5),
                ],
                Stroke::new(2.0, palette.accent_warm.gamma_multiply(0.45)),
            );

            let (seat_w, seat_h) = match row_cabin {
                CabinClass::First => (36.0, 14.0),
                CabinClass::Business => (26.0, 14.0),
                CabinClass::Economy => (20.0, 13.5),
            };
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
    let hovered = resp.hovered();
    let fill = if selected {
        palette.accent
    } else if hovered {
        palette.card_active
    } else {
        match seat.cabin {
            CabinClass::First => palette.accent_warm.gamma_multiply(if palette.is_dark { 0.28 } else { 0.22 }),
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
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        seat.code,
        FontId::monospace(9.5),
        fg,
    );
    if hovered {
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
            crate::i18n::tr("过道/中座", "Aisle")
        }
    );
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

    // 1. Live Animated World Route Map
    let _ = paint_world_map(
        ui,
        214.0,
        MapMode::ActiveFlight {
            from,
            to,
            progress,
            mystery: flight.mystery,
        },
        palette,
    );

    ui.add_space(10.0);

    // 2. Live Flight Telemetry Dashboard
    let section_w = (ui.available_width() - 28.0).max(260.0);
    glass_ui::section(ui, palette, Margin::same(14), |ui| {
        ui.set_width(section_w);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    RichText::new(format!("{} → {}", from.iata, dest_iata))
                        .size(22.0)
                        .strong()
                        .monospace()
                        .color(palette.text_primary),
                );
                ui.label(
                    RichText::new(format!(
                        "{from_city} → {dest_city} · {} · {} {}",
                        flight.flight_number,
                        crate::i18n::tr("座位", "Seat"),
                        flight.seat
                    ))
                    .size(11.5)
                    .color(palette.text_secondary),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(
                        RichText::new(format_mm_ss(rem_secs))
                            .size(28.0)
                            .strong()
                            .monospace()
                            .color(palette.text_primary),
                    );
                    let stage_lbl = if crate::i18n::is_en() {
                        telemetry.stage.label_en()
                    } else {
                        telemetry.stage.label_zh()
                    };
                    let paused_suffix = if flight.paused {
                        crate::i18n::tr(" · 已暂停", " · Paused")
                    } else {
                        ""
                    };
                    ui.label(
                        RichText::new(format!("{stage_lbl}{paused_suffix}"))
                            .size(11.0)
                            .color(if flight.paused {
                                palette.accent_warm
                            } else {
                                palette.accent
                            }),
                    );
                });
            });
        });

        ui.add_space(8.0);
        // Progress bar
        let (bar_rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
        ui.painter()
            .rect_filled(bar_rect, CornerRadius::same(4), palette.track);
        let fill_w = (bar_rect.width() * progress as f32).max(8.0);
        ui.painter().rect_filled(
            Rect::from_min_size(bar_rect.min, vec2(fill_w, bar_rect.height())),
            CornerRadius::same(4),
            palette.accent,
        );

        ui.add_space(10.0);
        // 4 telemetry KPIs
        let alt_text = if telemetry.flight_level > 0 {
            format!("{} m (FL{:03})", telemetry.altitude_m, telemetry.flight_level)
        } else {
            "0 m".to_string()
        };
        let speed_text = format!("{} km/h", telemetry.ground_speed_kmh);
        let dist_text = if flight.mystery {
            format!("{:.0} km / ???", telemetry.flown_km)
        } else {
            format!("{:.0} / {:.0} km", telemetry.flown_km, flight.distance_km)
        };
        let pages_text = crate::trf!(
            "{} 页",
            "{} pages",
            flight.visited_pages.len()
        );

        ui.columns(4, |cols| {
            metric_tile(
                &mut cols[0],
                crate::i18n::tr("巡航高度", "Altitude"),
                &alt_text,
                palette,
            );
            metric_tile(
                &mut cols[1],
                crate::i18n::tr("当前地速", "Speed"),
                &speed_text,
                palette,
            );
            metric_tile(
                &mut cols[2],
                crate::i18n::tr("已飞里程", "Distance"),
                &dist_text,
                palette,
            );
            metric_tile(
                &mut cols[3],
                crate::i18n::tr("本航程阅读", "Pages"),
                &pages_text,
                palette,
            );
        });

        if let Some(title) = &flight.doc_title {
            ui.add_space(8.0);
            ui.label(
                RichText::new(crate::trf!("携卷同行：{title}", "Reading: {title}"))
                    .size(11.0)
                    .color(palette.text_muted),
            );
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
            ui.horizontal(|ui| {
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
                if glass_ui::button(
                    ui,
                    crate::i18n::tr("直接取消", "Discard"),
                    false,
                    palette,
                )
                .clicked()
                {
                    confirm_discard = true;
                }
            });
        });
    } else {
        ui.horizontal(|ui| {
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

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if glass_ui::button(
                    ui,
                    crate::i18n::tr("提前结束", "End Early"),
                    false,
                    palette,
                )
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

fn show_landed_celebration(
    ui: &mut Ui,
    ctrl: &mut FocusFlightController,
    palette: &YejianPalette,
) {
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
            ui.horizontal(|ui| {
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
    let section_w = (ui.available_width() - 28.0).max(260.0);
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
                    None => crate::i18n::tr("已达最高星海领航员等级", "Highest Celestial tier reached")
                        .to_string(),
                };
                ui.label(RichText::new(next_str).size(11.0).color(palette.text_muted));
            });
        });

        ui.add_space(8.0);
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
        ui.painter()
            .rect_filled(bar, CornerRadius::same(3), palette.track);
        ui.painter().rect_filled(
            Rect::from_min_size(bar.min, vec2(bar.width() * summary.tier_progress, bar.height())),
            CornerRadius::same(3),
            palette.accent_warm,
        );

        ui.add_space(10.0);
        let hours = summary.total_focus_secs as f64 / 3600.0;
        ui.columns(4, |cols| {
            metric_tile(
                &mut cols[0],
                crate::i18n::tr("累计里程", "Total Miles"),
                &format!("{:.0} km", summary.total_distance_km),
                palette,
            );
            metric_tile(
                &mut cols[1],
                crate::i18n::tr("专注时长", "Focus Hours"),
                &format!("{hours:.1} h"),
                palette,
            );
            metric_tile(
                &mut cols[2],
                crate::i18n::tr("安全降落", "Landings"),
                &format!("{}", summary.completed_flights),
                palette,
            );
            metric_tile(
                &mut cols[3],
                crate::i18n::tr("解锁城市", "Cities"),
                &format!("{} / {}", summary.unique_cities, AIRPORTS.len()),
                palette,
            );
        });
    });

    ui.add_space(10.0);

    // 2. Global Footprint Map showing all completed geodesic arcs
    let _ = paint_world_map(
        ui,
        178.0,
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
        let cols = (ui.available_width() / 138.0).floor().clamp(2.0, 4.0) as usize;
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
        glass_ui::section(ui, palette, Margin::same(18), |ui| {
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(crate::i18n::tr(
                        "暂无飞行日志。切回「值机与登机牌」起飞你的第一趟专注阅读航班吧。",
                        "No flights logged yet. Head to Boarding to launch your first focus flight.",
                    ))
                    .size(12.0)
                    .color(palette.text_muted),
                );
            });
        });
        return;
    }

    let mut delete_id: Option<String> = None;
    let row_w = (ui.available_width() - 24.0).max(260.0);
    for rec in ctrl.log.records.iter().rev() {
        glass_ui::section(ui, palette, Margin::symmetric(12, 9), |ui| {
            ui.set_width(row_w);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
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
                    ui.horizontal(|ui| {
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

fn paint_boarding_pass(ui: &mut Ui, spec: BoardingPassSpec<'_>, palette: &YejianPalette) {
    let w = ui.available_width();
    let h = 116.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let p = ui.painter();
    let card_bg = if palette.is_dark {
        Color32::from_rgba_unmultiplied(30, 34, 44, 232)
    } else {
        Color32::from_rgba_unmultiplied(253, 250, 245, 242)
    };
    p.rect_filled(rect, CornerRadius::same(16), card_bg);
    p.rect_stroke(
        rect,
        CornerRadius::same(16),
        Stroke::new(1.0, palette.border_subtle),
        StrokeKind::Inside,
    );

    // Top vermilion airline header band
    let header_h = 25.0;
    let header_rect = Rect::from_min_size(rect.min, vec2(rect.width(), header_h));
    p.rect_filled(
        header_rect,
        CornerRadius {
            nw: 16,
            ne: 16,
            sw: 0,
            se: 0,
        },
        palette.accent,
    );
    p.text(
        pos2(header_rect.left() + 14.0, header_rect.center().y),
        Align2::LEFT_CENTER,
        crate::i18n::tr("页间航空 · 专注登机牌", "YEJIAN AIRLINES · BOARDING PASS"),
        FontId::proportional(11.0),
        palette.accent_fg,
    );
    let cabin_lbl = if crate::i18n::is_en() {
        spec.cabin.label_en()
    } else {
        spec.cabin.label_zh()
    };
    p.text(
        pos2(header_rect.right() - 14.0, header_rect.center().y),
        Align2::RIGHT_CENTER,
        format!("{} · {cabin_lbl}", spec.flight_number),
        FontId::monospace(10.5),
        palette.accent_fg,
    );

    // Main route section (left 74% of ticket) & barcode stub (right 26% on wide layouts)
    let has_stub = rect.width() >= 440.0;
    let perf_x = if has_stub {
        rect.right() - 118.0
    } else {
        rect.right()
    };

    // Route IATA codes
    let mid_y = rect.top() + header_h + 24.0;
    let left_x = rect.left() + 18.0;
    let right_x = perf_x - 18.0;
    let dest_iata = if spec.mystery { "???" } else { spec.to.iata };
    let from_city = if crate::i18n::is_en() {
        spec.from.city_en
    } else {
        spec.from.city_zh
    };
    let to_city = if spec.mystery {
        crate::i18n::tr("盲盒目的地", "Mystery City")
    } else if crate::i18n::is_en() {
        spec.to.city_en
    } else {
        spec.to.city_zh
    };

    p.text(
        pos2(left_x, mid_y),
        Align2::LEFT_CENTER,
        spec.from.iata,
        FontId::monospace(23.0),
        palette.text_primary,
    );
    p.text(
        pos2(left_x, mid_y + 18.0),
        Align2::LEFT_CENTER,
        from_city,
        FontId::proportional(10.5),
        palette.text_secondary,
    );

    p.text(
        pos2(right_x, mid_y),
        Align2::RIGHT_CENTER,
        dest_iata,
        FontId::monospace(23.0),
        if spec.mystery {
            palette.accent_warm
        } else {
            palette.text_primary
        },
    );
    p.text(
        pos2(right_x, mid_y + 18.0),
        Align2::RIGHT_CENTER,
        to_city,
        FontId::proportional(10.5),
        palette.text_secondary,
    );

    // Center dashed flight arc + vector airplane
    let cx = (left_x + right_x) * 0.5;
    let line_l = (left_x + 68.0).min(cx - 18.0);
    let line_r = (right_x - 68.0).max(cx + 18.0);
    if line_r > line_l + 20.0 {
        paint_dashed_line(
            p,
            pos2(line_l, mid_y),
            pos2(line_r, mid_y),
            5.0,
            4.0,
            Stroke::new(1.2, palette.divider),
        );
        paint_rotated_plane(p, pos2(cx, mid_y), 0.0, 6.2, palette.accent);
    }
    let dur_dist = if spec.mystery {
        format!("{} min · ??? km", spec.duration_mins)
    } else {
        format!("{} min · {:.0} km", spec.duration_mins, spec.distance_km)
    };
    p.text(
        pos2(cx, mid_y + 18.0),
        Align2::CENTER_CENTER,
        dur_dist,
        FontId::monospace(10.0),
        palette.text_muted,
    );

    // Metadata footer strip inside ticket
    let meta_y = rect.bottom() - 17.0;
    let gate = derive_gate_code(spec.from.iata, spec.seat);
    let tag_lbl = if crate::i18n::is_en() {
        spec.tag.label_en()
    } else {
        spec.tag.label_zh()
    };
    let doc_short = spec
        .doc_title
        .map(|s| truncate_chars(s, 22))
        .unwrap_or_else(|| crate::i18n::tr("自由阅读", "Open Reading").to_string());
    let meta_line = crate::trf!(
        "座位 {}   ·   登机口 {gate}   ·   任务 {tag_lbl}   ·   {doc_short}",
        "SEAT {}   ·   GATE {gate}   ·   TAG {tag_lbl}   ·   {doc_short}",
        spec.seat
    );
    p.text(
        pos2(left_x, meta_y),
        Align2::LEFT_CENTER,
        meta_line,
        FontId::proportional(10.5),
        palette.text_secondary,
    );

    // Perforation tear line + notches + barcode stub
    if has_stub {
        let notch_bg = if palette.is_dark {
            Color32::from_rgb(24, 26, 33)
        } else {
            Color32::from_rgb(244, 246, 250)
        };
        let perf_stroke = Stroke::new(
            1.1,
            if palette.is_dark {
                Color32::from_rgba_unmultiplied(245, 245, 247, 56)
            } else {
                Color32::from_rgba_unmultiplied(29, 29, 31, 44)
            },
        );
        paint_dashed_line(
            p,
            pos2(perf_x, rect.top() + header_h + 4.0),
            pos2(perf_x, rect.bottom() - 6.0),
            4.0,
            3.5,
            perf_stroke,
        );
        // Die-cut semicircles centered on the outer top and bottom ticket edges
        p.circle_filled(pos2(perf_x, rect.top()), 5.0, notch_bg);
        p.circle_filled(pos2(perf_x, rect.bottom()), 5.0, notch_bg);

        // Stub seat highlight & stylized barcode
        let stub_cx = (perf_x + rect.right()) * 0.5;
        p.text(
            pos2(stub_cx, rect.top() + header_h + 18.0),
            Align2::CENTER_CENTER,
            spec.seat,
            FontId::monospace(17.5),
            palette.accent,
        );
        p.text(
            pos2(stub_cx, rect.top() + header_h + 34.0),
            Align2::CENTER_CENTER,
            format!("GATE {gate}"),
            FontId::monospace(9.0),
            palette.text_muted,
        );

        // Crisp vector barcode
        let bc_left = perf_x + 14.0;
        let bc_top = rect.bottom() - 36.0;
        let bc_h = 22.0;
        let pattern: &[f32] = &[
            2.0, 1.0, 3.0, 1.0, 1.5, 2.5, 1.0, 2.0, 3.0, 1.0, 1.5, 2.0, 1.0, 2.5, 1.5, 3.0, 1.0,
            2.0,
        ];
        let mut bx = bc_left;
        let bar_color = palette.text_primary.gamma_multiply(0.68);
        for (idx, &bw) in pattern.iter().enumerate() {
            if bx + bw > rect.right() - 12.0 {
                break;
            }
            if idx % 2 == 0 {
                p.rect_filled(
                    Rect::from_min_size(pos2(bx, bc_top), vec2(bw, bc_h)),
                    CornerRadius::ZERO,
                    bar_color,
                );
            }
            bx += bw + 1.4;
        }
    }
}

// ============================================================================
// Offline Dot-Matrix + Coastline Vector World Map
// ============================================================================

enum MapMode<'a> {
    Preview {
        from: &'static Airport,
        to: &'static Airport,
        mystery: bool,
    },
    ActiveFlight {
        from: &'static Airport,
        to: &'static Airport,
        progress: f64,
        mystery: bool,
    },
    Footprint {
        routes: &'a [(String, String)],
        stamps: &'a [PassportStamp],
    },
}

/// Precomputed dot-matrix landmass coordinates `(lon_deg, lat_deg)` inside `WORLD_CONTINENTS`.
fn land_dots() -> &'static [(f32, f32)] {
    static DOTS: OnceLock<Vec<(f32, f32)>> = OnceLock::new();
    DOTS.get_or_init(|| {
        let mut pts = Vec::with_capacity(1400);
        let mut lat = -54.0f32;
        while lat <= 80.0 {
            let mut lon = -176.0f32;
            while lon <= 178.0 {
                if WORLD_CONTINENTS
                    .iter()
                    .any(|poly| point_in_polygon(lon, lat, poly))
                {
                    pts.push((lon, lat));
                }
                lon += 3.6;
            }
            lat += 3.4;
        }
        pts
    })
}

fn point_in_polygon(x: f32, y: f32, poly: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        let intersects = ((yi > y) != (yj > y))
            && (x < (xj - xi) * (y - yi) / (yj - yi + 1e-6) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn project_lat_lon(rect: Rect, lat: f64, lon: f64) -> Pos2 {
    let min_lat = -58.0;
    let max_lat = 82.0;
    let pad_x = 12.0;
    let pad_y = 10.0;
    let u = ((lon + 180.0) / 360.0).clamp(0.0, 1.0) as f32;
    let v = (1.0 - (lat - min_lat) / (max_lat - min_lat)).clamp(0.0, 1.0) as f32;
    pos2(
        rect.left() + pad_x + u * (rect.width() - pad_x * 2.0),
        rect.top() + pad_y + v * (rect.height() - pad_y * 2.0),
    )
}

/// Paint the interactive offline vector world map.
/// In Preview mode, returns `Some((iata, is_departure))` when the user clicks an airport pin.
fn paint_world_map(
    ui: &mut Ui,
    height: f32,
    mode: MapMode<'_>,
    palette: &YejianPalette,
) -> Option<(&'static str, bool)> {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, height), Sense::click());
    if !ui.is_rect_visible(rect) {
        return None;
    }

    let p = ui.painter_at(rect);

    // Cartographic ocean backdrop
    let ocean = if palette.is_dark {
        Color32::from_rgba_unmultiplied(15, 21, 34, 224)
    } else {
        Color32::from_rgba_unmultiplied(233, 240, 248, 228)
    };
    p.rect_filled(rect, CornerRadius::same(16), ocean);
    p.rect_stroke(
        rect,
        CornerRadius::same(16),
        Stroke::new(1.0, palette.border_subtle),
        StrokeKind::Inside,
    );

    // Subtle lat/lon graticule
    let grid_color = if palette.is_dark {
        Color32::from_rgba_unmultiplied(148, 174, 214, 20)
    } else {
        Color32::from_rgba_unmultiplied(70, 96, 128, 22)
    };
    for &lat in &[-30.0, 0.0, 30.0, 60.0] {
        let a = project_lat_lon(rect, lat, -180.0);
        let b = project_lat_lon(rect, lat, 180.0);
        p.line_segment([a, b], Stroke::new(0.7, grid_color));
    }
    for &lon in &[-120.0, -60.0, 0.0, 60.0, 120.0] {
        let a = project_lat_lon(rect, -58.0, lon);
        let b = project_lat_lon(rect, 82.0, lon);
        p.line_segment([a, b], Stroke::new(0.7, grid_color));
    }

    // Stippled dot-matrix landmasses + crisp coastline contours
    let dot_color = if palette.is_dark {
        Color32::from_rgba_unmultiplied(136, 162, 198, 66)
    } else {
        Color32::from_rgba_unmultiplied(96, 122, 152, 68)
    };
    let dot_r = (rect.width() / 460.0).clamp(1.0, 1.55);
    for &(lon, lat) in land_dots() {
        p.circle_filled(project_lat_lon(rect, lat as f64, lon as f64), dot_r, dot_color);
    }
    let coast_stroke = Stroke::new(
        0.85,
        if palette.is_dark {
            Color32::from_rgba_unmultiplied(150, 178, 214, 62)
        } else {
            Color32::from_rgba_unmultiplied(84, 110, 140, 74)
        },
    );
    for poly in WORLD_CONTINENTS {
        let mut pts: Vec<Pos2> = poly
            .iter()
            .map(|&(lon, lat)| project_lat_lon(rect, lat as f64, lon as f64))
            .collect();
        if let Some(&first) = pts.first() {
            pts.push(first);
            p.add(Shape::line(pts, coast_stroke));
        }
    }

    // All 29 airport base dots + hit-testing in Preview mode
    let mut hovered_airport: Option<(&'static Airport, Pos2)> = None;
    let pointer = resp.hover_pos();
    for a in AIRPORTS {
        let pos = project_lat_lon(rect, a.lat, a.lon);
        let is_hover = pointer.is_some_and(|mp| mp.distance(pos) <= 9.0);
        if is_hover {
            hovered_airport = Some((a, pos));
        }
        p.circle_filled(
            pos,
            if is_hover { 3.5 } else { 2.0 },
            if is_hover {
                palette.accent_warm
            } else {
                palette.text_muted.gamma_multiply(0.55)
            },
        );
    }

    // Mode-specific route arcs, beacons & aircraft
    match mode {
        MapMode::Preview { from, to, mystery } => {
            let from_pos = project_lat_lon(rect, from.lat, from.lon);
            if !mystery {
                let to_pos = project_lat_lon(rect, to.lat, to.lon);
                let segs = sample_great_circle_segments(from, to, 64);
                paint_geodesic_segments(&p, rect, &segs, palette.accent.gamma_multiply(0.28), 4.5);
                paint_geodesic_segments(&p, rect, &segs, palette.accent, 1.8);

                let (mid_lat, mid_lon) = interpolate_great_circle(from, to, 0.5);
                let mid_pos = project_lat_lon(rect, mid_lat, mid_lon);
                let heading = screen_heading_radians(from, to, 0.5);
                paint_rotated_plane(&p, mid_pos, heading, 7.5, palette.accent);

                paint_airport_pin(&p, from_pos, from.iata, palette.accent_warm, palette);
                paint_airport_pin(&p, to_pos, to.iata, palette.accent, palette);
            } else {
                // Mystery pulse around departure
                p.circle_stroke(
                    from_pos,
                    16.0,
                    Stroke::new(1.2, palette.accent_warm.gamma_multiply(0.45)),
                );
                paint_airport_pin(&p, from_pos, from.iata, palette.accent, palette);
                p.text(
                    pos2(rect.center().x, rect.bottom() - 18.0),
                    Align2::CENTER_CENTER,
                    crate::i18n::tr("盲盒航线 · 降落时揭晓目的地", "MYSTERY ROUTE · REVEALED ON LANDING"),
                    FontId::monospace(10.5),
                    palette.accent_warm,
                );
            }
        }
        MapMode::ActiveFlight {
            from,
            to,
            progress,
            mystery,
        } => {
            let from_pos = project_lat_lon(rect, from.lat, from.lon);
            if !mystery {
                let to_pos = project_lat_lon(rect, to.lat, to.lon);
                let segs = sample_great_circle_segments(from, to, 72);
                // Full planned route (soft muted trail)
                paint_geodesic_segments(
                    &p,
                    rect,
                    &segs,
                    palette.text_muted.gamma_multiply(0.42),
                    1.4,
                );
                // Flown portion (glowing vermilion arc)
                let flown_steps = ((72.0 * progress).round() as usize).max(2);
                let flown_segs = sample_partial_great_circle(from, to, progress, flown_steps);
                paint_geodesic_segments(
                    &p,
                    rect,
                    &flown_segs,
                    palette.accent.gamma_multiply(0.32),
                    5.2,
                );
                paint_geodesic_segments(&p, rect, &flown_segs, palette.accent, 2.2);

                let (cur_lat, cur_lon) = interpolate_great_circle(from, to, progress);
                let plane_pos = project_lat_lon(rect, cur_lat, cur_lon);
                let heading = screen_heading_radians(from, to, progress);
                p.circle_filled(plane_pos, 11.0, palette.accent.gamma_multiply(0.22));
                paint_rotated_plane(&p, plane_pos, heading, 8.5, palette.accent);

                paint_airport_pin(&p, from_pos, from.iata, palette.accent_warm, palette);
                paint_airport_pin(&p, to_pos, to.iata, palette.accent, palette);
            } else {
                // Mystery airborne radar beacon
                p.circle_stroke(
                    from_pos,
                    12.0 + (progress as f32) * 32.0,
                    Stroke::new(1.4, palette.accent.gamma_multiply(0.55)),
                );
                paint_airport_pin(&p, from_pos, from.iata, palette.accent_warm, palette);
                p.text(
                    pos2(rect.center().x, rect.bottom() - 18.0),
                    Align2::CENTER_CENTER,
                    crate::trf!(
                        "盲盒航行中 · {:.0}% · 降落后揭晓目的地",
                        "MYSTERY FLIGHT · {:.0}% · REVEALED ON LANDING",
                        progress * 100.0
                    ),
                    FontId::monospace(10.5),
                    palette.accent_warm,
                );
            }
        }
        MapMode::Footprint { routes, stamps } => {
            for (f_code, t_code) in routes {
                if let (Some(f), Some(t)) = (find_airport(f_code), find_airport(t_code)) {
                    let segs = sample_great_circle_segments(f, t, 48);
                    paint_geodesic_segments(
                        &p,
                        rect,
                        &segs,
                        palette.accent_warm.gamma_multiply(0.25),
                        4.0,
                    );
                    paint_geodesic_segments(
                        &p,
                        rect,
                        &segs,
                        palette.accent_warm.gamma_multiply(0.88),
                        1.5,
                    );
                }
            }
            for s in stamps {
                if let Some(a) = find_airport(&s.iata) {
                    let pos = project_lat_lon(rect, a.lat, a.lon);
                    paint_airport_pin(&p, pos, a.iata, palette.accent, palette);
                }
            }
        }
    }

    // Hover callout & click handling
    if let Some((airport, pos)) = hovered_airport {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let tip = format!(
            "{} · {}",
            airport.iata,
            if crate::i18n::is_en() {
                airport.city_en
            } else {
                airport.city_zh
            }
        );
        let galley = p.layout_no_wrap(tip, FontId::proportional(11.0), palette.text_primary);
        let bg_sz = galley.size() + vec2(12.0, 6.0);
        let mut tip_pos = pos + vec2(8.0, -bg_sz.y - 6.0);
        if tip_pos.x + bg_sz.x > rect.right() - 6.0 {
            tip_pos.x = pos.x - bg_sz.x - 8.0;
        }
        if tip_pos.y < rect.top() + 6.0 {
            tip_pos.y = pos.y + 8.0;
        }
        let tip_rect = Rect::from_min_size(tip_pos, bg_sz);
        p.rect_filled(tip_rect, CornerRadius::same(7), palette.pill_bg);
        p.rect_stroke(
            tip_rect,
            CornerRadius::same(7),
            Stroke::new(0.8, palette.border_subtle),
            StrokeKind::Inside,
        );
        p.galley(tip_rect.min + vec2(6.0, 3.0), galley, palette.text_primary);

        if resp.clicked() {
            let shift = ui.input(|i| i.modifiers.shift);
            return Some((airport.iata, shift));
        }
        if resp.secondary_clicked() {
            return Some((airport.iata, true));
        }
    }

    None
}

fn sample_partial_great_circle(
    from: &Airport,
    to: &Airport,
    max_t: f64,
    steps: usize,
) -> Vec<Vec<(f64, f64)>> {
    let max_t = max_t.clamp(0.0, 1.0);
    if max_t <= 0.001 {
        return Vec::new();
    }
    let steps = steps.max(2);
    let mut segments: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut current: Vec<(f64, f64)> = Vec::with_capacity(steps + 1);
    let mut prev: Option<(f64, f64)> = None;

    for i in 0..=steps {
        let t = (i as f64 / steps as f64) * max_t;
        let pt = interpolate_great_circle(from, to, t);
        if let Some((prev_lat, prev_lon)) = prev
            && (pt.1 - prev_lon).abs() > 180.0
        {
            let (edge_a, edge_b, span) = if prev_lon > 0.0 {
                let to_edge = 180.0 - prev_lon;
                let total = to_edge + (pt.1 + 180.0);
                (180.0, -180.0, (to_edge / total.max(1e-6)).clamp(0.0, 1.0))
            } else {
                let to_edge = prev_lon + 180.0;
                let total = to_edge + (180.0 - pt.1);
                (-180.0, 180.0, (to_edge / total.max(1e-6)).clamp(0.0, 1.0))
            };
            let cross_lat = prev_lat + (pt.0 - prev_lat) * span;
            current.push((cross_lat, edge_a));
            if current.len() >= 2 {
                segments.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            current.push((cross_lat, edge_b));
        }
        current.push(pt);
        prev = Some(pt);
    }
    if current.len() >= 2 {
        segments.push(current);
    }
    segments
}

fn paint_geodesic_segments(
    p: &egui::Painter,
    rect: Rect,
    segments: &[Vec<(f64, f64)>],
    color: Color32,
    width: f32,
) {
    let stroke = Stroke::new(width, color);
    for seg in segments {
        if seg.len() < 2 {
            continue;
        }
        let pts: Vec<Pos2> = seg
            .iter()
            .map(|&(lat, lon)| project_lat_lon(rect, lat, lon))
            .collect();
        p.add(Shape::line(pts, stroke));
    }
}

fn paint_airport_pin(
    p: &egui::Painter,
    pos: Pos2,
    iata: &str,
    color: Color32,
    palette: &YejianPalette,
) {
    p.circle_filled(pos, 6.5, color.gamma_multiply(0.24));
    p.circle_filled(pos, 3.2, color);
    p.circle_stroke(pos, 3.2, Stroke::new(1.0, palette.accent_fg), );
    p.text(
        pos + vec2(0.0, -10.5),
        Align2::CENTER_CENTER,
        iata,
        FontId::monospace(9.5),
        palette.text_primary,
    );
}

/// Paint a crisp rotated vector airplane centered at `center`, oriented along `angle_rad`
/// (`0.0` = pointing right `+X`).
fn paint_rotated_plane(
    p: &egui::Painter,
    center: Pos2,
    angle_rad: f32,
    scale: f32,
    color: Color32,
) {
    let (s, c) = angle_rad.sin_cos();
    let xform = |x: f32, y: f32| -> Pos2 {
        pos2(
            center.x + (x * c - y * s) * scale,
            center.y + (x * s + y * c) * scale,
        )
    };
    // Fuselage + swept wings + tail (two clean convex polygons)
    let fuselage = vec![
        xform(1.25, 0.0),
        xform(0.25, 0.24),
        xform(-1.05, 0.14),
        xform(-1.05, -0.14),
        xform(0.25, -0.24),
    ];
    let wings = vec![
        xform(0.28, 0.0),
        xform(-0.32, 1.15),
        xform(-0.58, 1.05),
        xform(-0.18, 0.0),
    ];
    let wings_r = vec![
        xform(0.28, 0.0),
        xform(-0.18, 0.0),
        xform(-0.58, -1.05),
        xform(-0.32, -1.15),
    ];
    let tail = vec![
        xform(-0.68, 0.0),
        xform(-1.08, 0.52),
        xform(-1.18, 0.44),
        xform(-0.96, 0.0),
    ];
    let tail_r = vec![
        xform(-0.68, 0.0),
        xform(-0.96, 0.0),
        xform(-1.18, -0.44),
        xform(-1.08, -0.52),
    ];
    p.add(Shape::convex_polygon(fuselage, color, Stroke::NONE));
    p.add(Shape::convex_polygon(wings, color, Stroke::NONE));
    p.add(Shape::convex_polygon(wings_r, color, Stroke::NONE));
    p.add(Shape::convex_polygon(tail, color, Stroke::NONE));
    p.add(Shape::convex_polygon(tail_r, color, Stroke::NONE));
}

fn paint_dashed_line(
    p: &egui::Painter,
    a: Pos2,
    b: Pos2,
    dash: f32,
    gap: f32,
    stroke: Stroke,
) {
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
    let h = 104.0;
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
        .map(|a| if crate::i18n::is_en() { a.city_en } else { a.city_zh })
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

fn metric_tile(ui: &mut Ui, label: &str, value: &str, palette: &YejianPalette) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(label).size(10.5).color(palette.text_muted));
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

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let head: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_flight_controller_full_lifecycle() {
        let mut ctrl = FocusFlightController::default();
        ctrl.from_iata = "PVG".to_string();
        ctrl.to_iata = "NRT".to_string();
        ctrl.seat = "1A".to_string();
        ctrl.duration_mins = 10;
        ctrl.auto_hide_on_takeoff = true;
        ctrl.open = true;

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
        let mut ctrl = FocusFlightController::default();
        ctrl.from_iata = "YYZ".to_string();
        ctrl.mystery_mode = true;
        ctrl.duration_mins = 45;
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
}
