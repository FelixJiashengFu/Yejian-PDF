//! One set of output-only controls for the whole reader.
use super::{FlightUiAction, FocusFlightController};
use crate::{
    glass_ui,
    i18n::tr,
    icons::IconKind,
    sound::{Cue, Soundscape},
    style::YejianPalette,
};
use eframe::egui::{self, Margin, RichText, Ui};

impl FocusFlightController {
    /// Process once after the UI, so enabling a cue and playing it works in the same gesture.
    pub fn sync_sound(&mut self, sound: &mut Soundscape) {
        let prefs = self.log.sound;
        let flight = self.active.as_ref().map(|f| {
            (
                yejian_core::compute_flight_telemetry(f.distance_km, f.progress()).stage,
                f.paused,
            )
        });
        sound.update(prefs.level(), prefs.cabin, flight, self.landed.is_some());
        if let Some(cue) = self.preview.take() {
            sound.play(cue);
        }
        self.audio_unavailable = sound.unavailable();
    }
}

pub(super) fn panel(
    ui: &mut Ui,
    ctrl: &mut FocusFlightController,
    palette: &YejianPalette,
    actions: &mut Vec<FlightUiAction>,
) {
    let prefs = &mut ctrl.log.sound;
    let before = *prefs;
    let inner = (ui.available_width() - 32.0).max(170.0);
    let mut persist_level = false;
    glass_ui::section(ui, palette, Margin::same(16), |ui| {
        ui.set_width(inner);
        let label = RichText::new(tr("阅读与飞行音效", "Reader & flight sounds"))
            .strong()
            .size(16.0);
        if glass_ui::switch_row(ui, &mut prefs.enabled, label, palette).changed() && prefs.enabled {
            if prefs.volume == 0 {
                prefs.volume = 35;
            }
            ctrl.preview = Some(Cue::Boarding);
        }
        ui.label(RichText::new(tr("音效在本机合成。关闭后，阅读和飞行都将保持安静。", "Sounds are generated on this device. Switch off to silence all cues and cabin ambience.")).size(12.0).color(palette.text_secondary));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(tr("音量", "Volume"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{}%", prefs.volume))
                        .monospace()
                        .color(palette.accent),
                );
            });
        });
        let mut level = prefs.volume as f32;
        let slider = glass_ui::slider_labeled(ui, &mut level, 0.0..=100.0, tr("音量", "Volume"), palette);
        if slider.changed() {
            prefs.volume = level.round() as u8;
        }
        persist_level = slider.drag_stopped() || (slider.changed() && !slider.dragged());
        if slider.drag_stopped() && prefs.enabled {
            ctrl.preview = Some(Cue::Boarding);
        }
        ui.add_space(6.0);
        glass_ui::hdivider(ui, palette);
        ui.add_space(6.0);
        glass_ui::switch_row(
            ui,
            &mut prefs.cabin,
            tr("机舱环境声", "Cabin ambience"),
            palette,
        );
        ui.label(
            RichText::new(tr(
                "起飞后渐入，巡航时减弱，暂停或降落时淡出。",
                "Soft airflow during flight. It quiets at cruise and fades on pause or landing.",
            ))
            .size(12.0)
            .color(palette.text_secondary),
        );
        ui.add_space(5.0);
        let reading = if cfg!(target_arch = "wasm32") {
            tr("翻页声", "Page turns")
        } else {
            tr("翻页与书签声", "Page turns and bookmarks")
        };
        glass_ui::switch_row(ui, &mut prefs.reading, reading, palette);
    });
    ui.add_space(6.0);
    glass_ui::section(ui, palette, Margin::same(16), |ui| {
        ui.set_width(inner);
        ui.label(
            RichText::new(tr("试听", "Preview sounds"))
                .strong()
                .size(14.0),
        );
        if prefs.level() <= 0.0 {
            ui.label(
                RichText::new(tr(
                    "打开音效并调高音量后即可试听。",
                    "Enable sounds and raise the volume to listen.",
                ))
                .size(12.0)
                .color(palette.text_secondary),
            );
        }
        ui.add_enabled_ui(prefs.level() > 0.0, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (label, cue) in [
                    (tr("登机", "Boarding"), Cue::Boarding),
                    (tr("起飞", "Takeoff"), Cue::Takeoff),
                    (tr("巡航", "Cruise"), Cue::Cruise),
                    (tr("机舱", "Cabin"), Cue::Cabin),
                    (tr("降落", "Landing"), Cue::Landing),
                    (tr("翻页", "Page"), Cue::Page),
                    (tr("计时结束", "Timer"), Cue::Timer),
                ] {
                    if glass_ui::chip(ui, Some(IconKind::Sound), label, false, palette, 29.0)
                        .clicked()
                    {
                        ctrl.preview = Some(cue);
                    }
                }
            });
        });
        if ctrl.audio_unavailable && prefs.enabled {
            ui.colored_label(
                palette.danger,
                tr(
                    "音频暂不可用，请检查输出设备后再次试听。",
                    "Audio unavailable. Check your output device and try a preview again.",
                ),
            );
        }
    });
    if ctrl.preview.is_some() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(500));
    }
    if persist_level
        || before.enabled != prefs.enabled
        || before.reading != prefs.reading
        || before.cabin != prefs.cabin
    {
        actions.push(FlightUiAction::PersistLog);
    }
}
