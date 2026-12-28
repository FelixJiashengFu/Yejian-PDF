//! Focus Flight modal DOM initialization and state synchronization for [`A11yBridge`].
//!
//! Mirrors every interactive control and summary from `panels/flight.rs` and
//! `panels/flight/listening.rs` into `#yejian_a11y_flight_dialog` using four ARIA
//! `role="tabpanel"` containers bound to `#yejian_a11y_flight_tabs`.

use yejian_core::{AIRPORTS, CABIN_SEATS, CabinClass, FocusTag, find_airport};

use super::{
    A11yAction, A11yBridge, A11yFlightTab, A11ySnapshot, FlightModalSnapshot, bool_str, pick,
    set_dialog_open, set_disabled, set_hidden,
};
use crate::i18n::Lang;
use crate::sound::Cue;

const DURATION_PRESETS: [u32; 6] = [15, 25, 45, 60, 90, 120];

const SOUND_PREVIEW_CUES: [(&str, &str, &str, Cue); 7] = [
    ("yejian_a11y_flight_cue_boarding", "登机", "Boarding", Cue::Boarding),
    ("yejian_a11y_flight_cue_takeoff", "起飞", "Takeoff", Cue::Takeoff),
    ("yejian_a11y_flight_cue_cruise", "巡航", "Cruise", Cue::Cruise),
    ("yejian_a11y_flight_cue_cabin", "机舱", "Cabin", Cue::Cabin),
    ("yejian_a11y_flight_cue_landing", "降落", "Landing", Cue::Landing),
    ("yejian_a11y_flight_cue_page", "翻页", "Page", Cue::Page),
    ("yejian_a11y_flight_cue_timer", "计时结束", "Timer", Cue::Timer),
];

fn focus_tag_id(tag: FocusTag) -> &'static str {
    match tag {
        FocusTag::DeepRead => "yejian_a11y_flight_tag_deep_read",
        FocusTag::Research => "yejian_a11y_flight_tag_research",
        FocusTag::Study => "yejian_a11y_flight_tag_study",
        FocusTag::Writing => "yejian_a11y_flight_tag_writing",
        FocusTag::Leisure => "yejian_a11y_flight_tag_leisure",
    }
}

impl A11yBridge {
    pub(super) fn init_flight_dom(&self, dlg: &web_sys::Element) {
        let _ = self.ensure_el(dlg, "h2", "yejian_a11y_flight_title", Some("a11y-sr"));
        let _ = self.ensure_el(dlg, "p", "yejian_a11y_flight_summary", Some("a11y-sr"));
        let _ = self.ensure_button(dlg, "yejian_a11y_flight_close", A11yAction::CloseFlight);

        let panels = self.ensure_tablist_with_panels(
            dlg,
            "yejian_a11y_flight_tabs",
            &[
                (
                    "yejian_a11y_flight_tab_flight",
                    "yejian_a11y_flight_panel_flight",
                    A11yAction::SelectFlightTab(A11yFlightTab::Flight),
                ),
                (
                    "yejian_a11y_flight_tab_passport",
                    "yejian_a11y_flight_panel_passport",
                    A11yAction::SelectFlightTab(A11yFlightTab::Passport),
                ),
                (
                    "yejian_a11y_flight_tab_log",
                    "yejian_a11y_flight_panel_log",
                    A11yAction::SelectFlightTab(A11yFlightTab::Log),
                ),
                (
                    "yejian_a11y_flight_tab_sound",
                    "yejian_a11y_flight_panel_sound",
                    A11yAction::SelectFlightTab(A11yFlightTab::Sound),
                ),
            ],
        );

        // Panel 1: Flight (Boarding / In-flight / Landed)
        if let Some(Some(flight_panel)) = panels.first() {
            // Boarding container
            if let Some(boarding) =
                self.ensure_el(flight_panel, "div", "yejian_a11y_flight_boarding", None)
            {
                let _ = self.ensure_select(&boarding, "yejian_a11y_flight_from", A11yAction::FlightSetFrom);
                let _ = self.ensure_button(&boarding, "yejian_a11y_flight_swap", A11yAction::FlightSwapRoute);
                let _ = self.ensure_select(&boarding, "yejian_a11y_flight_to", A11yAction::FlightSetTo);
                let _ = self.ensure_el(
                    &boarding,
                    "p",
                    "yejian_a11y_flight_mystery_label",
                    Some("a11y-sr"),
                );
                let _ = self.ensure_button(&boarding, "yejian_a11y_flight_random", A11yAction::FlightRandomRoute);
                let _ = self.ensure_button(&boarding, "yejian_a11y_flight_mystery", A11yAction::FlightToggleMystery);
                let _ = self.ensure_button(
                    &boarding,
                    "yejian_a11y_flight_match_duration",
                    A11yAction::FlightMatchDuration,
                );

                let duration_items: Vec<(String, A11yAction)> = DURATION_PRESETS
                    .iter()
                    .map(|&m| {
                        (
                            format!("yejian_a11y_flight_dur_{m}"),
                            A11yAction::FlightSetDuration(m),
                        )
                    })
                    .collect();
                let _ = self.ensure_roving_radiogroup(
                    &boarding,
                    "yejian_a11y_flight_duration_presets",
                    &duration_items,
                );
                let _ = self.ensure_range(
                    &boarding,
                    "yejian_a11y_flight_duration_slider",
                    5,
                    180,
                    5,
                    A11yAction::FlightSetDuration,
                );

                let tag_items: Vec<(String, A11yAction)> = FocusTag::ALL
                    .iter()
                    .map(|&t| (focus_tag_id(t).to_string(), A11yAction::FlightSetTag(t)))
                    .collect();
                let _ = self.ensure_roving_radiogroup(&boarding, "yejian_a11y_flight_tags", &tag_items);

                let _ = self.ensure_roving_radiogroup(
                    &boarding,
                    "yejian_a11y_flight_boarding_view",
                    &[
                        (
                            "yejian_a11y_flight_view_map".to_string(),
                            A11yAction::FlightSetSeatsOpen(false),
                        ),
                        (
                            "yejian_a11y_flight_view_seats".to_string(),
                            A11yAction::FlightSetSeatsOpen(true),
                        ),
                    ],
                );
                let _ = self.ensure_select(&boarding, "yejian_a11y_flight_seat", A11yAction::FlightSetSeat);
                let _ = self.ensure_switch(
                    &boarding,
                    "yejian_a11y_flight_auto_hide",
                    A11yAction::FlightSetAutoHide,
                );
                let _ = self.ensure_button(&boarding, "yejian_a11y_flight_takeoff", A11yAction::FlightTakeoff);
            }

            // In-flight container
            if let Some(inflight) =
                self.ensure_el(flight_panel, "div", "yejian_a11y_flight_inflight", None)
            {
                let _ = self.ensure_roving_radiogroup(
                    &inflight,
                    "yejian_a11y_flight_inflight_view",
                    &[
                        (
                            "yejian_a11y_flight_inflight_map".to_string(),
                            A11yAction::FlightSetWindowView(false),
                        ),
                        (
                            "yejian_a11y_flight_inflight_window".to_string(),
                            A11yAction::FlightSetWindowView(true),
                        ),
                    ],
                );
                let _ = self.ensure_el(&inflight, "p", "yejian_a11y_flight_telemetry", Some("a11y-sr"));

                if let Some(controls) =
                    self.ensure_el(&inflight, "div", "yejian_a11y_flight_inflight_controls", None)
                {
                    let _ = self.ensure_button(
                        &controls,
                        "yejian_a11y_flight_pause",
                        A11yAction::FlightTogglePause,
                    );
                    let _ = self.ensure_button(&controls, "yejian_a11y_flight_hide", A11yAction::CloseFlight);
                    let _ = self.ensure_button(
                        &controls,
                        "yejian_a11y_flight_end",
                        A11yAction::FlightRequestAbort,
                    );
                }

                if let Some(abort) =
                    self.ensure_el(&inflight, "div", "yejian_a11y_flight_abort_confirm", None)
                {
                    let _ = self.ensure_el(&abort, "p", "yejian_a11y_flight_abort_msg", Some("a11y-sr"));
                    let _ = self.ensure_button(
                        &abort,
                        "yejian_a11y_flight_abort_cancel",
                        A11yAction::FlightCancelAbort,
                    );
                    let _ = self.ensure_button(
                        &abort,
                        "yejian_a11y_flight_abort_divert",
                        A11yAction::FlightConfirmDivert,
                    );
                    let _ = self.ensure_button(
                        &abort,
                        "yejian_a11y_flight_abort_discard",
                        A11yAction::FlightConfirmDiscard,
                    );
                }
            }

            // Landed celebration container
            if let Some(landed) =
                self.ensure_el(flight_panel, "div", "yejian_a11y_flight_landed", None)
            {
                let _ = self.ensure_el(
                    &landed,
                    "p",
                    "yejian_a11y_flight_landed_summary",
                    Some("a11y-sr"),
                );
                let _ = self.ensure_button(
                    &landed,
                    "yejian_a11y_flight_landed_collect",
                    A11yAction::FlightLandedCollect,
                );
                let _ = self.ensure_button(
                    &landed,
                    "yejian_a11y_flight_landed_passport",
                    A11yAction::FlightLandedOpenPassport,
                );
            }
        }

        // Panel 2: Passport
        if let Some(Some(passport_panel)) = panels.get(1) {
            let _ = self.ensure_el(
                passport_panel,
                "p",
                "yejian_a11y_flight_passport_summary",
                Some("a11y-sr"),
            );
            let _ = self.ensure_el(
                passport_panel,
                "h3",
                "yejian_a11y_flight_stamps_h3",
                Some("a11y-sr"),
            );
            let _ = self.ensure_el(
                passport_panel,
                "p",
                "yejian_a11y_flight_stamps_empty",
                Some("a11y-sr"),
            );
            let _ = self.ensure_el(
                passport_panel,
                "ul",
                "yejian_a11y_flight_stamps_list",
                Some("a11y-sr"),
            );
        }

        // Panel 3: Log
        if let Some(Some(log_panel)) = panels.get(2) {
            let _ = self.ensure_el(log_panel, "h3", "yejian_a11y_flight_log_h3", Some("a11y-sr"));
            let _ = self.ensure_button(
                log_panel,
                "yejian_a11y_flight_export_md",
                A11yAction::FlightExportMarkdown,
            );
            if let Some(empty) = self.ensure_el(log_panel, "div", "yejian_a11y_flight_log_empty", None) {
                let _ = self.ensure_el(&empty, "p", "yejian_a11y_flight_log_empty_msg", Some("a11y-sr"));
                let _ = self.ensure_button(
                    &empty,
                    "yejian_a11y_flight_log_view_flight",
                    A11yAction::SelectFlightTab(A11yFlightTab::Flight),
                );
            }
            let _ = self.ensure_el(log_panel, "ul", "yejian_a11y_flight_log_list", None);
        }

        // Panel 4: Sound
        if let Some(Some(sound_panel)) = panels.get(3) {
            let _ = self.ensure_switch(
                sound_panel,
                "yejian_a11y_flight_sound_enabled",
                A11yAction::FlightSetSoundEnabled,
            );
            let _ = self.ensure_range(
                sound_panel,
                "yejian_a11y_flight_sound_volume",
                0,
                100,
                1,
                A11yAction::FlightSetSoundVolume,
            );
            let _ = self.ensure_switch(
                sound_panel,
                "yejian_a11y_flight_sound_cabin",
                A11yAction::FlightSetSoundCabin,
            );
            let _ = self.ensure_switch(
                sound_panel,
                "yejian_a11y_flight_sound_reading",
                A11yAction::FlightSetSoundReading,
            );
            if let Some(alert) = self.ensure_alert(sound_panel, "yejian_a11y_flight_sound_unavailable") {
                let _ = alert.set_attribute("class", "a11y-sr");
                set_hidden(&alert, true);
            }
            let _ = self.ensure_el(
                sound_panel,
                "h3",
                "yejian_a11y_flight_sound_preview_h3",
                Some("a11y-sr"),
            );
            for (id, _, _, cue) in SOUND_PREVIEW_CUES {
                let _ = self.ensure_button(sound_panel, id, A11yAction::FlightPreviewCue(cue));
            }
        }
    }

    pub(super) fn sync_flight_modal(&self, s: &A11ySnapshot) {
        let l = s.lang;
        let Some(dlg) = self.el("yejian_a11y_flight_dialog") else {
            return;
        };
        if !s.flight_open {
            set_dialog_open(&dlg, false);
            return;
        }
        let fm = &s.flight_modal;
        if let Some(title) = self.el("yejian_a11y_flight_title") {
            title.set_text_content(Some(pick(l, "专注飞行", "Focus Flight")));
        }
        if let Some(summary) = self.el("yejian_a11y_flight_summary") {
            let text = if s.flight_flying {
                let mins = fm.remaining_secs / 60;
                let secs = fm.remaining_secs % 60;
                let dest = if fm.active_mystery { "???" } else { fm.to_iata.as_str() };
                match (l, fm.paused) {
                    (Lang::Zh, true) => format!(
                        "航线 {} → {}，已暂停，剩余 {:02}:{:02}",
                        fm.from_iata, dest, mins, secs
                    ),
                    (Lang::Zh, false) => format!(
                        "航线 {} → {}，飞行中，剩余 {:02}:{:02}",
                        fm.from_iata, dest, mins, secs
                    ),
                    (Lang::En, true) => format!(
                        "Route {} to {}, paused, {:02}:{:02} remaining",
                        fm.from_iata, dest, mins, secs
                    ),
                    (Lang::En, false) => format!(
                        "Route {} to {}, airborne, {:02}:{:02} remaining",
                        fm.from_iata, dest, mins, secs
                    ),
                }
            } else if fm.has_landed {
                match l {
                    Lang::Zh => format!("已完成航程 {} → {}", fm.from_iata, fm.to_iata),
                    Lang::En => format!("Landed {} to {}", fm.from_iata, fm.to_iata),
                }
            } else {
                match l {
                    Lang::Zh => format!(
                        "航线 {} → {}，计划专注 {} 分钟，已记录 {} 次航程",
                        fm.from_iata, fm.to_iata, fm.duration_mins, fm.record_count
                    ),
                    Lang::En => format!(
                        "Route {} to {}, {} min focus, {} flights logged",
                        fm.from_iata, fm.to_iata, fm.duration_mins, fm.record_count
                    ),
                }
            };
            summary.set_text_content(Some(&text));
        }
        if let Some(btn) = self.el("yejian_a11y_flight_close") {
            btn.set_text_content(Some(pick(l, "关闭专注飞行", "Close Focus Flight")));
        }

        let active_tab_idx = match fm.tab {
            A11yFlightTab::Flight => 0,
            A11yFlightTab::Passport => 1,
            A11yFlightTab::Log => 2,
            A11yFlightTab::Sound => 3,
        };
        self.sync_tablist_with_panels(
            "yejian_a11y_flight_tabs",
            pick(l, "专注飞行标签页", "Focus Flight sections"),
            &[
                (
                    "yejian_a11y_flight_tab_flight",
                    "yejian_a11y_flight_panel_flight",
                    pick(l, "航班", "Flight"),
                ),
                (
                    "yejian_a11y_flight_tab_passport",
                    "yejian_a11y_flight_panel_passport",
                    pick(l, "护照", "Passport"),
                ),
                (
                    "yejian_a11y_flight_tab_log",
                    "yejian_a11y_flight_panel_log",
                    pick(l, "日志", "Log"),
                ),
                (
                    "yejian_a11y_flight_tab_sound",
                    "yejian_a11y_flight_panel_sound",
                    pick(l, "声景", "Sound"),
                ),
            ],
            active_tab_idx,
        );

        self.sync_flight_boarding(l, s.flight_flying, fm);
        self.sync_flight_inflight(l, s.flight_flying, fm);
        self.sync_flight_landed(l, s.flight_flying, fm);
        // Removing the focused Delete button on each tick drops keyboard focus.
        // Opening or changing language refreshes all panels, but telemetry alone
        // must leave the history rows, stamps and sound controls intact.
        let previous = self.last.as_ref()
            .filter(|old| old.flight_open && old.lang == l)
            .map(|old| &old.flight_modal);
        if previous.is_none_or(|old| old.passport != fm.passport) {
            self.sync_flight_passport(l, fm);
        }
        if previous.is_none_or(|old| old.records != fm.records) {
            self.sync_flight_log(l, fm);
        }
        if previous.is_none_or(|old| old.sound != fm.sound) {
            self.sync_flight_sound(l, fm);
        }

        set_dialog_open(&dlg, true);
    }

    fn sync_flight_boarding(&self, l: Lang, flying: bool, fm: &FlightModalSnapshot) {
        let show = !flying && !fm.has_landed;
        if let Some(el) = self.el("yejian_a11y_flight_boarding") {
            set_hidden(&el, !show);
        }
        if !show {
            return;
        }

        let from_options: Vec<(String, String)> = AIRPORTS
            .iter()
            .map(|a| {
                let city = pick(l, a.city_zh, a.city_en);
                (a.iata.to_string(), format!("{} · {city}", a.iata))
            })
            .collect();
        self.sync_select_flat_options(
            "yejian_a11y_flight_from",
            pick(l, "出发机场", "Departure airport"),
            &from_options,
            &fm.from_iata,
        );

        if let Some(btn) = self.el("yejian_a11y_flight_swap") {
            btn.set_text_content(Some(pick(l, "交换起降城市", "Swap departure & arrival")));
        }

        if let Some(to_el) = self.el("yejian_a11y_flight_to") {
            set_hidden(&to_el, fm.mystery_mode);
        }
        if !fm.mystery_mode {
            let to_options: Vec<(String, String)> = AIRPORTS
                .iter()
                .filter(|a| a.iata != fm.from_iata)
                .map(|a| {
                    let city = pick(l, a.city_zh, a.city_en);
                    (a.iata.to_string(), format!("{} · {city}", a.iata))
                })
                .collect();
            self.sync_select_flat_options(
                "yejian_a11y_flight_to",
                pick(l, "目的地机场", "Arrival airport"),
                &to_options,
                &fm.to_iata,
            );
        }
        if let Some(lbl) = self.el("yejian_a11y_flight_mystery_label") {
            set_hidden(&lbl, !fm.mystery_mode);
            lbl.set_text_content(Some(pick(l, "??? 盲盒目的地", "??? Mystery destination")));
        }

        if let Some(btn) = self.el("yejian_a11y_flight_random") {
            btn.set_text_content(Some(pick(l, "随机航线", "Random")));
        }
        if let Some(btn) = self.el("yejian_a11y_flight_mystery") {
            btn.set_text_content(Some(pick(l, "盲盒航线", "Mystery")));
            let _ = btn.set_attribute("aria-pressed", bool_str(fm.mystery_mode));
        }
        if let Some(btn) = self.el("yejian_a11y_flight_match_duration") {
            set_hidden(&btn, fm.mystery_mode);
            let label = match l {
                Lang::Zh => format!("匹配建议时长 {} 分钟", fm.recommended_mins),
                Lang::En => format!("Match {}m", fm.recommended_mins),
            };
            btn.set_text_content(Some(&label));
        }

        let dur_ids_and_labels: Vec<(String, String, bool)> = DURATION_PRESETS
            .iter()
            .map(|&m| {
                let label = match l {
                    Lang::Zh => format!("{m} 分钟"),
                    Lang::En => format!("{m} min"),
                };
                (format!("yejian_a11y_flight_dur_{m}"), label, fm.duration_mins == m)
            })
            .collect();
        let dur_active_idx = DURATION_PRESETS
            .iter()
            .position(|&m| m == fm.duration_mins)
            .unwrap_or(0);
        let dur_refs: Vec<(&str, &str, bool)> = dur_ids_and_labels
            .iter()
            .map(|(id, lbl, checked)| (id.as_str(), lbl.as_str(), *checked))
            .collect();
        self.sync_roving_radiogroup(
            "yejian_a11y_flight_duration_presets",
            pick(l, "专注时长预设", "Focus duration presets"),
            &dur_refs,
            dur_active_idx,
        );

        if let Some(el) = self.el("yejian_a11y_flight_duration_slider") {
            let _ = el.set_attribute("aria-label", pick(l, "飞行时长（分钟）", "Flight duration (minutes)"));
            let val_text = match l {
                Lang::Zh => format!("{} 分钟", fm.duration_mins),
                Lang::En => format!("{} min", fm.duration_mins),
            };
            let _ = el.set_attribute("aria-valuetext", &val_text);
            if let Ok(input) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(el) {
                let v = fm.duration_mins.to_string();
                if input.value() != v {
                    input.set_value(&v);
                }
            }
        }

        let tag_items: Vec<(&str, &str, bool)> = FocusTag::ALL
            .iter()
            .map(|&t| (focus_tag_id(t), pick(l, t.label_zh(), t.label_en()), fm.tag == t))
            .collect();
        let tag_active_idx = FocusTag::ALL
            .iter()
            .position(|&t| t == fm.tag)
            .unwrap_or(0);
        self.sync_roving_radiogroup(
            "yejian_a11y_flight_tags",
            pick(l, "专注任务标签", "Focus Tag"),
            &tag_items,
            tag_active_idx,
        );

        let seat_tab_label = match l {
            Lang::Zh => format!("选座 {}", fm.seat),
            Lang::En => format!("Seat {}", fm.seat),
        };
        let boarding_view_idx = usize::from(fm.seats_open);
        self.sync_roving_radiogroup(
            "yejian_a11y_flight_boarding_view",
            pick(l, "航线地图或选座视图", "Route map or seat view"),
            &[
                (
                    "yejian_a11y_flight_view_map",
                    pick(l, "航线地图", "Route map"),
                    !fm.seats_open,
                ),
                (
                    "yejian_a11y_flight_view_seats",
                    seat_tab_label.as_str(),
                    fm.seats_open,
                ),
            ],
            boarding_view_idx,
        );

        let seat_groups: Vec<(String, Vec<(String, String)>)> = CabinClass::ALL
            .iter()
            .map(|&cabin| {
                let group_lbl = pick(l, cabin.label_zh(), cabin.label_en()).to_string();
                let opts = CABIN_SEATS
                    .iter()
                    .filter(|seat| seat.cabin == cabin)
                    .map(|seat| {
                        let pos = if seat.is_window {
                            pick(l, "靠窗", "Window")
                        } else {
                            pick(l, "过道 / 中座", "Aisle / middle")
                        };
                        (
                            seat.code.to_string(),
                            format!("{} · {group_lbl} · {pos}", seat.code),
                        )
                    })
                    .collect();
                (group_lbl, opts)
            })
            .collect();
        self.sync_select_grouped_options(
            "yejian_a11y_flight_seat",
            pick(l, "选座与舱位", "Seat & Cabin"),
            &seat_groups,
            &fm.seat,
        );

        self.sync_switch(
            "yejian_a11y_flight_auto_hide",
            pick(l, "起飞后收起面板，专注阅读", "Minimize on takeoff"),
            fm.auto_hide_on_takeoff,
        );

        if let Some(btn) = self.el("yejian_a11y_flight_takeoff") {
            btn.set_text_content(Some(pick(l, "登机起飞", "Board & Take Off")));
        }
    }

    fn sync_flight_inflight(&self, l: Lang, flying: bool, fm: &FlightModalSnapshot) {
        if let Some(el) = self.el("yejian_a11y_flight_inflight") {
            set_hidden(&el, !flying);
        }
        if !flying {
            return;
        }

        let inflight_view_idx = usize::from(fm.window_view);
        self.sync_roving_radiogroup(
            "yejian_a11y_flight_inflight_view",
            pick(l, "飞行视图", "In-flight view"),
            &[
                (
                    "yejian_a11y_flight_inflight_map",
                    pick(l, "航线地图", "Route map"),
                    !fm.window_view,
                ),
                (
                    "yejian_a11y_flight_inflight_window",
                    pick(l, "舷窗视角", "Window view"),
                    fm.window_view,
                ),
            ],
            inflight_view_idx,
        );

        if let Some(tel) = self.el("yejian_a11y_flight_telemetry") {
            let stage = fm
                .active_stage
                .map(|st| pick(l, st.label_zh(), st.label_en()))
                .unwrap_or("");
            let alt = if fm.flight_level > 0 {
                format!("{} m (FL{:03})", fm.altitude_m, fm.flight_level)
            } else {
                "0 m".to_string()
            };
            let dist = if fm.active_mystery {
                format!("{} km / ???", fm.flown_km_rounded)
            } else {
                format!("{} / {} km", fm.flown_km_rounded, fm.total_km_rounded)
            };
            let mut text = match l {
                Lang::Zh => format!(
                    "{} · 座位 {} · 状态 {} · 高度 {} · 地速 {} km/h · 里程 {} · 已读 {} 页",
                    fm.active_flight_number,
                    fm.active_seat,
                    stage,
                    alt,
                    fm.ground_speed_kmh,
                    dist,
                    fm.pages_read
                ),
                Lang::En => format!(
                    "{} · Seat {} · {} · Altitude {} · Speed {} km/h · Distance {} · {} pages read",
                    fm.active_flight_number,
                    fm.active_seat,
                    stage,
                    alt,
                    fm.ground_speed_kmh,
                    dist,
                    fm.pages_read
                ),
            };
            if let Some(doc_title) = &fm.active_doc_title {
                let doc_part = match l {
                    Lang::Zh => format!(" · 携卷同行：{doc_title}"),
                    Lang::En => format!(" · Reading: {doc_title}"),
                };
                text.push_str(&doc_part);
            }
            tel.set_text_content(Some(&text));
        }

        if let Some(controls) = self.el("yejian_a11y_flight_inflight_controls") {
            set_hidden(&controls, fm.confirm_abort);
        }
        if let Some(btn) = self.el("yejian_a11y_flight_pause") {
            let label = if fm.paused {
                pick(l, "继续飞行", "Resume")
            } else {
                pick(l, "暂停航程", "Pause")
            };
            btn.set_text_content(Some(label));
        }
        if let Some(btn) = self.el("yejian_a11y_flight_hide") {
            btn.set_text_content(Some(pick(l, "收起面板去阅读", "Hide & Read")));
        }
        if let Some(btn) = self.el("yejian_a11y_flight_end") {
            btn.set_text_content(Some(pick(l, "提前结束", "End Early")));
        }

        if let Some(abort) = self.el("yejian_a11y_flight_abort_confirm") {
            set_hidden(&abort, !fm.confirm_abort);
        }
        if fm.confirm_abort {
            if let Some(msg) = self.el("yejian_a11y_flight_abort_msg") {
                msg.set_text_content(Some(pick(
                    l,
                    "确定要提前结束本次专注飞行吗？未完成航程不会发放目的地护照印章。",
                    "End this focus flight early? Unfinished flights will not earn a destination passport stamp.",
                )));
            }
            if let Some(btn) = self.el("yejian_a11y_flight_abort_cancel") {
                btn.set_text_content(Some(pick(l, "继续飞行", "Keep Flying")));
            }
            if let Some(btn) = self.el("yejian_a11y_flight_abort_divert") {
                btn.set_text_content(Some(pick(l, "记为备降", "Log Diversion")));
            }
            if let Some(btn) = self.el("yejian_a11y_flight_abort_discard") {
                btn.set_text_content(Some(pick(l, "直接取消", "Discard")));
            }
        }
    }

    fn sync_flight_landed(&self, l: Lang, flying: bool, fm: &FlightModalSnapshot) {
        let landed = if flying { None } else { fm.landed.as_ref() };
        if let Some(el) = self.el("yejian_a11y_flight_landed") {
            set_hidden(&el, landed.is_none());
        }
        let Some(landed) = landed else {
            return;
        };

        if let Some(summary) = self.el("yejian_a11y_flight_landed_summary") {
            let to_city = find_airport(&landed.to_iata)
                .map(|a| pick(l, a.city_zh, a.city_en))
                .unwrap_or(landed.to_iata.as_str());
            let mut text = match (l, landed.mystery) {
                (Lang::Zh, true) => format!(
                    "盲盒揭晓 · 已安全降落 {to_city} ({}) · {} · {} → {} · 座位 {} · +{} km · {} 分钟 · {} 页",
                    landed.to_iata,
                    landed.flight_number,
                    landed.from_iata,
                    landed.to_iata,
                    landed.seat,
                    landed.distance_km_rounded,
                    landed.actual_mins,
                    landed.pages_read
                ),
                (Lang::Zh, false) => format!(
                    "安全降落 · 欢迎抵达 {to_city} ({}) · {} · {} → {} · 座位 {} · +{} km · {} 分钟 · {} 页",
                    landed.to_iata,
                    landed.flight_number,
                    landed.from_iata,
                    landed.to_iata,
                    landed.seat,
                    landed.distance_km_rounded,
                    landed.actual_mins,
                    landed.pages_read
                ),
                (Lang::En, true) => format!(
                    "Mystery Revealed · Landed in {to_city} ({}) · {} · {} to {} · Seat {} · +{} km · {} min · {} pages",
                    landed.to_iata,
                    landed.flight_number,
                    landed.from_iata,
                    landed.to_iata,
                    landed.seat,
                    landed.distance_km_rounded,
                    landed.actual_mins,
                    landed.pages_read
                ),
                (Lang::En, false) => format!(
                    "Touchdown · Welcome to {to_city} ({}) · {} · {} to {} · Seat {} · +{} km · {} min · {} pages",
                    landed.to_iata,
                    landed.flight_number,
                    landed.from_iata,
                    landed.to_iata,
                    landed.seat,
                    landed.distance_km_rounded,
                    landed.actual_mins,
                    landed.pages_read
                ),
            };
            if landed.is_new_city {
                text.push_str(pick(
                    l,
                    " · 已解锁全新城市护照印章",
                    " · New city passport stamp unlocked",
                ));
            }
            if let Some(new_tier) = landed.upgraded_tier {
                let tier_lbl = pick(l, new_tier.label_zh(), new_tier.label_en());
                let upgrade = match l {
                    Lang::Zh => format!(" · 常客等级晋升：{tier_lbl}"),
                    Lang::En => format!(" · Frequent Flyer Tier Upgraded: {tier_lbl}"),
                };
                text.push_str(&upgrade);
            }
            summary.set_text_content(Some(&text));
        }

        if let Some(btn) = self.el("yejian_a11y_flight_landed_collect") {
            btn.set_text_content(Some(pick(l, "收下印章 · 规划下一班", "Collect & Plan Next")));
        }
        if let Some(btn) = self.el("yejian_a11y_flight_landed_passport") {
            btn.set_text_content(Some(pick(l, "查看护照", "Open Passport")));
        }
    }

    fn sync_flight_passport(&self, l: Lang, fm: &FlightModalSnapshot) {
        let p = &fm.passport;
        if let Some(summary) = self.el("yejian_a11y_flight_passport_summary") {
            let tier_lbl = pick(l, p.tier.label_zh(), p.tier.label_en());
            let next_str = match p.next_tier_remaining_km {
                Some(rem) => match l {
                    Lang::Zh => format!("距下一等级还差 {rem} km"),
                    Lang::En => format!("{rem} km to next tier"),
                },
                None => pick(l, "已达最高星海领航员等级", "Highest Celestial tier reached").to_string(),
            };
            let hours = p.total_focus_secs as f64 / 3600.0;
            let text = match l {
                Lang::Zh => format!(
                    "页间飞行护照 · {tier_lbl} · {next_str} · 累计里程 {} km · 专注时长 {hours:.1} 小时 · 安全降落 {} 次 · 解锁城市 {} / {}",
                    p.total_distance_km_rounded,
                    p.completed_flights,
                    p.unique_cities,
                    AIRPORTS.len()
                ),
                Lang::En => format!(
                    "Yejian Passport · {tier_lbl} · {next_str} · Distance {} km · Focus hours {hours:.1} h · Landings {} · Cities {} / {}",
                    p.total_distance_km_rounded,
                    p.completed_flights,
                    p.unique_cities,
                    AIRPORTS.len()
                ),
            };
            summary.set_text_content(Some(&text));
        }

        if let Some(h3) = self.el("yejian_a11y_flight_stamps_h3") {
            let text = match l {
                Lang::Zh => format!("目的地签证印章 ({})", p.stamps.len()),
                Lang::En => format!("Destination Stamps ({})", p.stamps.len()),
            };
            h3.set_text_content(Some(&text));
        }

        if let Some(empty) = self.el("yejian_a11y_flight_stamps_empty") {
            set_hidden(&empty, !p.stamps.is_empty());
            empty.set_text_content(Some(pick(
                l,
                "还没有护照印章。完成一次专注飞行，即可点亮第一座城市。",
                "No passport stamps yet. Complete your first Focus Flight to light up a city.",
            )));
        }

        if let Some(list) = self.el("yejian_a11y_flight_stamps_list") {
            set_hidden(&list, p.stamps.is_empty());
            while let Some(child) = list.first_child() {
                let _ = list.remove_child(&child);
            }
            for stamp in &p.stamps {
                if let Ok(li) = self.document.create_element("li") {
                    let city = find_airport(&stamp.iata)
                        .map(|a| pick(l, a.city_zh, a.city_en))
                        .unwrap_or(stamp.iata.as_str());
                    let text = match l {
                        Lang::Zh => format!("{} · {city} · 到访 {} 次", stamp.iata, stamp.visits),
                        Lang::En => format!("{} · {city} · {} visits", stamp.iata, stamp.visits),
                    };
                    li.set_text_content(Some(&text));
                    let _ = list.append_child(&li);
                }
            }
        }
    }

    fn sync_flight_log(&self, l: Lang, fm: &FlightModalSnapshot) {
        if let Some(h3) = self.el("yejian_a11y_flight_log_h3") {
            let text = match l {
                Lang::Zh => format!("历史航程记录（共 {} 条）", fm.records.len()),
                Lang::En => format!("Flight History ({} flights)", fm.records.len()),
            };
            h3.set_text_content(Some(&text));
        }

        if let Some(btn) = self.el("yejian_a11y_flight_export_md") {
            btn.set_text_content(Some(pick(l, "导出 Markdown 日志", "Export Markdown")));
            set_disabled(&btn, fm.records.is_empty());
        }

        if let Some(empty) = self.el("yejian_a11y_flight_log_empty") {
            set_hidden(&empty, !fm.records.is_empty());
        }
        if let Some(msg) = self.el("yejian_a11y_flight_log_empty_msg") {
            msg.set_text_content(Some(pick(
                l,
                "还没有航程记录。结束飞行后，可以在这里回顾阅读页数、专注时长与航线。",
                "No flights yet. Your routes, reading time and pages read will appear here after your first trip.",
            )));
        }
        if let Some(btn) = self.el("yejian_a11y_flight_log_view_flight") {
            btn.set_text_content(Some(pick(l, "返回航班", "View flight")));
        }

        if let Some(list) = self.el("yejian_a11y_flight_log_list") {
            set_hidden(&list, fm.records.is_empty());
            while let Some(child) = list.first_child() {
                let _ = list.remove_child(&child);
            }
            for rec in fm.records.iter().rev() {
                let Ok(li) = self.document.create_element("li") else {
                    continue;
                };
                let from_name = find_airport(&rec.from_iata)
                    .map(|a| pick(l, a.city_zh, a.city_en))
                    .unwrap_or(rec.from_iata.as_str());
                let to_name = find_airport(&rec.to_iata)
                    .map(|a| pick(l, a.city_zh, a.city_en))
                    .unwrap_or(rec.to_iata.as_str());
                let status_str = if rec.completed {
                    pick(l, "已降落", "Landed")
                } else {
                    pick(l, "备降", "Diverted")
                };
                let tag_lbl = pick(l, rec.tag.label_zh(), rec.tag.label_en());
                let mut detail = match l {
                    Lang::Zh => format!(
                        "{} → {} ({from_name} → {to_name}) · {} · {} · {status_str} · {} 分钟 · {} km · 座位 {} · {tag_lbl} · {} 页",
                        rec.from_iata,
                        rec.to_iata,
                        rec.flight_number,
                        rec.date,
                        rec.actual_mins,
                        rec.distance_km_rounded,
                        rec.seat,
                        rec.pages_read
                    ),
                    Lang::En => format!(
                        "{} to {} ({from_name} to {to_name}) · {} · {} · {status_str} · {} min · {} km · Seat {} · {tag_lbl} · {} pg",
                        rec.from_iata,
                        rec.to_iata,
                        rec.flight_number,
                        rec.date,
                        rec.actual_mins,
                        rec.distance_km_rounded,
                        rec.seat,
                        rec.pages_read
                    ),
                };
                if let Some(doc_title) = &rec.doc_title {
                    detail.push_str(" · ");
                    detail.push_str(doc_title);
                }

                if let Ok(span) = self.document.create_element("span") {
                    let _ = span.set_attribute("class", "a11y-sr");
                    span.set_text_content(Some(&detail));
                    let _ = li.append_child(&span);
                }

                if let Ok(btn) = self.document.create_element("button") {
                    let _ = btn.set_attribute("type", "button");
                    let _ = btn.set_attribute("class", "a11y-sr");
                    let del_label = match l {
                        Lang::Zh => format!("删除记录：{} → {} ({})", rec.from_iata, rec.to_iata, rec.flight_number),
                        Lang::En => format!("Delete record: {} to {} ({})", rec.from_iata, rec.to_iata, rec.flight_number),
                    };
                    btn.set_text_content(Some(&del_label));
                    let inbox = self.inbox.clone();
                    let rec_id = rec.id.clone();
                    let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                        inbox.push(A11yAction::FlightDeleteRecord(rec_id.clone()));
                    });
                    let _ = btn.add_event_listener_with_callback(
                        "click",
                        wasm_bindgen::JsCast::unchecked_ref(cb.as_ref()),
                    );
                    cb.forget();
                    let _ = li.append_child(&btn);
                }

                let _ = list.append_child(&li);
            }
        }
    }

    fn sync_flight_sound(&self, l: Lang, fm: &FlightModalSnapshot) {
        let snd = &fm.sound;
        self.sync_switch(
            "yejian_a11y_flight_sound_enabled",
            pick(l, "阅读与飞行音效", "Reader & flight sounds"),
            snd.enabled,
        );

        if let Some(el) = self.el("yejian_a11y_flight_sound_volume") {
            let _ = el.set_attribute("aria-label", pick(l, "音量", "Volume"));
            let pct = format!("{}%", snd.volume);
            let _ = el.set_attribute("aria-valuetext", &pct);
            if let Ok(input) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(el) {
                let v = snd.volume.to_string();
                if input.value() != v {
                    input.set_value(&v);
                }
            }
        }

        self.sync_switch(
            "yejian_a11y_flight_sound_cabin",
            pick(l, "机舱环境声", "Cabin ambience"),
            snd.cabin,
        );
        self.sync_switch(
            "yejian_a11y_flight_sound_reading",
            pick(l, "翻页声", "Page turns"),
            snd.reading,
        );

        if let Some(alert) = self.el("yejian_a11y_flight_sound_unavailable") {
            let show_err = snd.audio_unavailable && snd.enabled;
            set_hidden(&alert, !show_err);
            if show_err {
                alert.set_text_content(Some(pick(
                    l,
                    "音频暂不可用，请检查输出设备后再次试听。",
                    "Audio unavailable. Check your output device and try a preview again.",
                )));
            } else {
                alert.set_text_content(Some(""));
            }
        }

        if let Some(h3) = self.el("yejian_a11y_flight_sound_preview_h3") {
            h3.set_text_content(Some(pick(l, "试听", "Preview sounds")));
        }

        let effective_zero = !snd.enabled || snd.volume == 0;
        for (id, zh, en, _) in SOUND_PREVIEW_CUES {
            if let Some(btn) = self.el(id) {
                btn.set_text_content(Some(pick(l, zh, en)));
                set_disabled(&btn, effective_zero);
            }
        }
    }
}
