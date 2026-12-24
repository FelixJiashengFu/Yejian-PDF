//! Shared desktop / tablet garden. The pet belongs to the reader, never a PDF.
#[path = "pet/buddy.rs"]
mod buddy;
pub(crate) use buddy::owns_zoom as buddy_owns_zoom;
#[path = "pet/games.rs"]
mod games;
#[allow(unused_imports)]
pub(crate) use games::ActiveGameState;
#[path = "pet/life.rs"]
mod life;
pub use life::OpenPages;
use life::dew_tag;
#[allow(unused_imports)] // The browser mirrors these for screen readers.
pub(crate) use life::{outfit_name, wish_text};
#[path = "pet/lines.rs"]
mod lines;
#[path = "pet/scene.rs"]
mod scene;
#[path = "pet/stage.rs"]
mod stage;

use crate::{
    glass_ui::{self, Seg},
    i18n::{is_en, tr},
    icons::IconKind,
    style::{YejianPalette, kai},
};
use eframe::egui::{self, Color32, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};
use stage::{Motion, Stage};
use std::time::Duration;
use yejian_core::pet::{
    Action, DAILY_LIMIT, Home, Kind, Mood, Outfit, Pet, Refusal, Snack, local_day,
};

#[derive(Default)]
pub struct Garden {
    pub home: Home,
    pub open: bool,
    pub save_failed: bool,
    stage: Stage,
    pick: Kind,
    name: String,
    tab: usize,
    feeding: bool,
    confirm_reset: bool,
    bubble: bool,
    motion: buddy::MotionState,
    message: Option<(String, f64)>,
    message_seq: u64,
    seed: usize,
    /// What the companion is doing right now.
    react: Option<(Motion, f64)>,
    play: Option<games::Play>,
    prize: Option<games::Prize>,
    track: life::Track,
    greeted: Option<f64>,
    /// Progress from outside the panel that still has to be saved.
    dirty: bool,
}

fn now_ms() -> i64 {
    (yejian_core::current_unix_secs_f64() * 1000.) as i64
}

fn assets(kind: Kind) -> (&'static str, &'static [u8], &'static [u8]) {
    macro_rules! mascot {
        ($name:literal) => {
            (
                $name,
                include_bytes!(concat!("../assets/pet/", $name, ".webp")),
                include_bytes!(concat!("../assets/pet/", $name, ".glb")),
            )
        };
    }
    match kind {
        Kind::Budi => mascot!("budi"),
        Kind::BudiPlain => mascot!("budi-plain"),
        Kind::BudiMidnight => mascot!("budi-midnight"),
        Kind::BudiRose => mascot!("budi-rose"),
        Kind::Astra => mascot!("astra"),
    }
}

fn portrait(ui: &Ui, rect: Rect, kind: Kind) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let (name, bytes, _) = assets(kind);
    let id = egui::Id::unique(("yejian-pet", name));
    let texture = ui
        .ctx()
        .data_mut(|d| d.get_temp::<egui::TextureHandle>(id))
        .unwrap_or_else(|| {
            let image = image::load_from_memory(bytes)
                .expect("bundled portrait")
                .to_rgba8();
            let pixels = egui::ColorImage::from_rgba_unmultiplied(
                [image.width() as usize, image.height() as usize],
                image.as_raw(),
            );
            let texture = ui
                .ctx()
                .load_texture(name, pixels, egui::TextureOptions::LINEAR);
            ui.ctx().data_mut(|d| d.insert_temp(id, texture.clone()));
            texture
        });
    let size = texture.resolution_vec2() * (rect.size() / texture.resolution_vec2()).min_elem();
    egui::Image::new(&texture).paint_at(ui, Rect::from_center_size(rect.center(), size));
}

fn export_model(kind: Kind) -> Result<(), String> {
    let (id, _, bytes) = assets(kind);
    let name = format!("{id}.glb");
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = rfd::FileDialog::new()
        .add_filter("glTF", &["glb"])
        .set_file_name(&name)
        .save_file()
    {
        yejian_core::atomic_write_file(&path, bytes).map_err(|e| e.to_string())?;
    }
    #[cfg(target_arch = "wasm32")]
    crate::platform::download(&name, bytes, "model/gltf-binary")
        .map_err(|_| tr("模型保存失败", "Could not download the model").to_owned())?;
    Ok(())
}

fn mood_name(mood: Mood) -> &'static str {
    match mood {
        Mood::Sleeping => tr("在睡觉", "Sleeping"),
        Mood::Hungry => tr("饿了", "Hungry"),
        Mood::Tired => tr("困了", "Sleepy"),
        Mood::Sad => tr("想你了", "Missing you"),
        Mood::Happy => tr("很开心", "Happy"),
        Mood::Ok => tr("在陪你读书", "Reading along"),
    }
}

fn dialog_frame(p: &YejianPalette) -> egui::Frame {
    egui::Frame::new()
        .fill(if p.is_dark {
            Color32::from_rgb(24, 41, 46)
        } else {
            Color32::from_rgb(250, 250, 246)
        })
        .corner_radius(22)
        .inner_margin(18)
        .stroke(egui::Stroke::new(1., p.divider))
        .shadow(egui::Shadow {
            offset: [0, 10],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(52),
        })
}

impl Garden {
    pub fn new(home: Home) -> Self {
        Self {
            home,
            ..Default::default()
        }
    }

    pub fn visit(&mut self) {
        self.open = true;
        self.stage.begin_visit();
        self.bubble = false;
        self.tab = 0;
        self.feeding = false;
        self.confirm_reset = false;
        self.play = None;
        self.prize = None;
        self.name = self
            .home
            .pet
            .as_ref()
            .map(|s| s.name.clone())
            .unwrap_or_default();
        self.pick = self.home.pet.as_ref().map(|s| s.kind).unwrap_or_default();
        self.message = None;
        self.seed = now_ms() as usize;
    }

    /// Open one tab or one game directly, for screenshots.
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(dead_code)]
    pub fn preview(&mut self, view: &str) {
        match view {
            "catch" => self.start_game(yejian_core::pet::Game::Catch, now_ms(), 0.),
            "memory" => self.start_game(yejian_core::pet::Game::Memory, now_ms(), 0.),
            tab => self.tab = tab.parse().unwrap_or(0),
        }
    }

    fn displayed_pet(&self, now: i64) -> Pet {
        self.home
            .pet
            .as_ref()
            .map(|s| s.at(now))
            // Idle actions are keyed by birth time. The unsaved preview keeps
            // one seed for the whole visit, even when the wall clock changes.
            .unwrap_or_else(|| Pet::new(self.pick, "", is_en(), self.seed as i64))
    }

    /// Suppress reader shortcuts for the whole time the garden is open.
    /// Escape should dismiss a buddy bubble before it can close other controls.
    pub fn handles_keyboard(&mut self, ctx: &egui::Context) -> bool {
        if self.open {
            return true;
        }
        if self.bubble && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.bubble = false;
            return true;
        }
        false
    }

    /// Return true only for deliberate changes, so a repaint never writes a save.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        p: &YejianPalette,
        space: Rect,
        allow_buddy: bool,
    ) -> bool {
        let before = self.home.buddy;
        self.greet(now_ms(), ctx.input(|i| i.time));
        let due = std::mem::take(&mut self.dirty);
        if !self.open {
            let mut visibility_changed = false;
            if allow_buddy
                && !self.home.hide_buddy
                && space.width() >= 260.
                && space.height() >= 270.
                && self.home.pet.is_some()
            {
                let was_hidden = self.home.hidden_on.clone();
                self.buddy(ctx, p, space);
                visibility_changed = self.home.hidden_on != was_hidden;
            } else {
                self.bubble = false;
            }
            return self.motion.save_due(ctx, self.home.buddy != before)
                || visibility_changed
                || due;
        }
        let mut old = self.home.clone();
        let screen = ctx.content_rect();
        let width = (screen.width() - 60.).clamp(120., 736.);
        let now = now_ms();
        let modal = egui::Modal::new(egui::Id::unique("yejian-garden"))
            .frame(dialog_frame(p))
            .backdrop_color(Color32::from_black_alpha(86))
            .show(ctx, |ui| {
                ui.set_width(width);
                // A centered Area inherits the previous frame's height. Give the
                // scroll area room to grow when the snack list opens or columns stack.
                ui.set_max_height((screen.height() - 64.).max(110.));
                ui.spacing_mut().item_spacing = vec2(8., 8.);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr("宠物花园", "Pet garden"))
                            .font(kai(23.))
                            .color(p.text_primary),
                    );
                    if width > 300. {
                        ui.label(
                            RichText::new("MOLASTRIA")
                                .size(10.5)
                                .strong()
                                .color(p.accent),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if glass_ui::close_button(ui, tr("关闭花园", "Close garden"), p).clicked()
                        {
                            self.open = false;
                        }
                    });
                });
                if self.save_failed {
                    ui.colored_label(
                        p.danger,
                        tr(
                            "进度未能保存，当前仍可互动。",
                            "Could not save progress. You can still play for now.",
                        ),
                    );
                }
                let s = self.displayed_pet(now);
                if self.play.is_some() {
                    self.game(ui, p, &s, now, screen.height() - 124.);
                    return;
                }
                egui::ScrollArea::vertical()
                    .id_salt("garden-body")
                    .max_height((screen.height() - 124.).max(70.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if width >= 565. {
                            ui.spacing_mut().item_spacing.x = 20.;
                            ui.columns(2, |cols| {
                                for col in cols.iter_mut() {
                                    col.spacing_mut().item_spacing.x = 6.;
                                }
                                self.scene(&mut cols[0], p, &s, now, 268.);
                                self.panel(&mut cols[1], p, &s, now);
                            });
                        } else {
                            self.scene(ui, p, &s, now, (width * 0.59).clamp(125., 208.));
                            self.panel(ui, p, &s, now);
                        }
                    });
            });
        if modal.should_close() {
            // Escape leaves a game first, then the garden.
            if self.play.take().is_none() {
                self.open = false;
            }
            self.prize = None;
        }
        if self.home.reduce_motion || !ctx.input(|i| i.focused) {
            ctx.request_repaint_after(Duration::from_secs(30));
        }
        old.buddy = self.home.buddy;
        self.motion.save_due(ctx, self.home.buddy != before) || self.home != old || due
    }

    fn scene(&mut self, ui: &mut Ui, p: &YejianPalette, s: &Pet, now: i64, h: f32) {
        let time = ui.input(|i| i.time);
        if self
            .stage
            .show(
                ui,
                s,
                self.home.reduce_motion,
                scene::Air::at(now, p.is_dark),
                h,
            )
        {
            if self.home.pet.is_some() {
                self.act(Action::Pat, now, time);
            } else {
                self.stage.play(Motion::Hello, time);
            }
        }
        ui.horizontal_wrapped(|ui| {
            for (icon, tip, angle) in [
                (IconKind::ChevronLeft, tr("向左转", "Turn left"), -0.52),
                (IconKind::RotateCw, tr("回正", "Face forward"), 0.),
                (IconKind::ChevronRight, tr("向右转", "Turn right"), 0.52),
            ] {
                if glass_ui::icon_button(ui, icon, tip, false, p, 28.).clicked() {
                    self.stage.turn(angle, time);
                }
            }
            ui.add_space(4.);
            glass_ui::vdivider(ui, p, 16.);
            if glass_ui::icon_button(ui, IconKind::Minus, tr("缩小", "Zoom out"), false, p, 28.)
                .clicked()
            {
                self.stage.zoom_by(1. / 1.2);
            }
            if ui
                .add(egui::Button::new(format!("{:.0}%", self.stage.zoom() * 100.)).frame(false))
                .on_hover_text(tr("恢复原始大小", "Reset zoom"))
                .clicked()
            {
                self.stage.reset_zoom();
            }
            if glass_ui::icon_button(ui, IconKind::Plus, tr("放大", "Zoom in"), false, p, 28.)
                .clicked()
            {
                self.stage.zoom_by(1.2);
            }
        });
        if let Some((msg, until)) = &self.message
            && *until > time
        {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(until - time));
            ui.label(RichText::new(msg).color(p.accent).strong());
        } else if self.home.pet.is_some() {
            ui.label(
                RichText::new(format!("“{}”", lines::line(s, self.seed)))
                    .color(p.text_secondary)
                    .size(14.),
            );
        } else {
            ui.label(
                RichText::new(match self.pick {
                    Kind::Budi => tr(
                        "香槟色的牵牛花苞，绕着金色螺旋纹。",
                        "A champagne morning glory bud with golden swirls.",
                    ),
                    Kind::BudiPlain => tr(
                        "素色的花苞，披着一圈绿萼。",
                        "A simple bud wrapped in green sepals.",
                    ),
                    Kind::BudiMidnight => tr(
                        "深紫花冠配奶金色花纹，灵感来自午夜金矮牵牛。",
                        "Violet and cream, inspired by Midnight Gold petunias.",
                    ),
                    Kind::BudiRose => tr(
                        "玫红花冠，雪白花喉，像一朵清晨的牵牛花。",
                        "Rose petals with a snowy white center.",
                    ),
                    Kind::Astra => tr(
                        "金色六边形，带着一颗绕轨道旅行的小行星。",
                        "A golden hexagon with a tiny planet in orbit.",
                    ),
                })
                .color(p.text_secondary),
            );
        }
    }

    fn panel(&mut self, ui: &mut Ui, p: &YejianPalette, s: &Pet, now: i64) {
        if self.home.pet.is_none() {
            ui.add_space(6.);
            ui.label(RichText::new(tr("领养一只小宠物", "Adopt a little pet")).font(kai(21.)));
            ui.label(
                RichText::new(tr(
                    "选一个陪你读书的伙伴，之后也可以换。",
                    "Choose a reading buddy. You can switch at any time.",
                ))
                .color(p.text_secondary),
            );
            ui.add_space(4.);
            self.choose(ui, p);
            ui.label(
                RichText::new(self.pick.name(is_en()))
                    .strong()
                    .color(p.accent),
            );
            ui.add_space(3.);
            ui.label(tr("给它起个名字", "Give it a name"));
            let enter = self.edit_name(ui);
            if primary(ui, p, tr("领养", "Adopt")) || enter {
                self.adopt(self.pick, now, ui.input(|i| i.time));
            }
            ui.label(
                RichText::new(tr(
                    "进度保存在本机。忙的时候也不用担心，它会等你回来。",
                    "Saved on this device. Your pet will wait for you while you’re away.",
                ))
                .size(12.)
                .color(p.text_secondary),
            );
            return;
        }
        let day = s.days(now);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&s.name).font(kai(21.)).color(p.text_primary));
            ui.label(
                RichText::new(format!("Lv. {}", s.level()))
                    .strong()
                    .color(p.accent_warm),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                dew_tag(ui, p, &s.life.dew.to_string());
            });
        });
        ui.label(
            RichText::new(crate::trf!(
                "相伴第 {day} 天  ·  {}",
                "Day {day} together  ·  {}",
                mood_name(s.mood())
            ))
            .size(12.5)
            .color(p.text_secondary),
        );
        let ready = s.wishes_ready(&local_day(now)).to_string();
        let care = Seg::text(tr("照料", "Care"));
        let tabs = [
            if ready == "0" { care } else { care.badge(&ready) },
            Seg::text(tr("装扮", "Dress up")),
            Seg::text(tr("布置", "Garden")),
            Seg::text(tr("游戏", "Games")),
            Seg::text(tr("徽章", "Badges")),
            Seg::text(tr("设置", "Settings")),
        ];
        // Six tabs need two rows in a narrow window or in English.
        let narrow = ui.available_width() < if is_en() { 420. } else { 300. };
        let per_row = if narrow { 3 } else { tabs.len() };
        let mut picked = None;
        for (k, row) in tabs.chunks(per_row).enumerate() {
            let start = k * per_row;
            // An index past the row's end selects nothing there.
            let shown = self.tab.checked_sub(start).unwrap_or(usize::MAX);
            if let Some(i) = glass_ui::segmented(
                ui,
                ("pet-tabs", k),
                row,
                shown,
                p,
                32.,
                true,
            ) {
                picked = Some(start + i);
            }
        }
        if let Some(i) = picked {
            self.tab = i;
            self.feeding = false;
            self.confirm_reset = false;
        }
        match self.tab {
            0 => self.care(ui, p, s, now),
            1 => self.dress(ui, p, s),
            2 => self.shop(ui, p, s, now),
            3 => self.games(ui, p, s, now),
            4 => self.badges(ui, p, s),
            _ => self.settings(ui, p, s),
        }
    }

    pub(crate) fn adopt(&mut self, kind: Kind, now: i64, time: f64) {
        if self.home.pet.is_some() {
            return;
        }
        self.pick = kind;
        self.track = life::Track::default();
        self.react = None;
        let pet = Pet::new(self.pick, &self.name, is_en(), now);
        self.name = pet.name.clone();
        self.home.pet = Some(pet);
        if let Some(pet) = &mut self.home.pet {
            pet.check_in(&local_day(now));
        }
        self.home.hide_buddy = false;
        self.home.hidden_on = None;
        self.stage.play(Motion::Hello, time);
        self.say(
            tr("你好呀！以后一起读书吧。", "Hello! Let's read together.").to_owned(),
            time,
        );
    }

    fn edit_name(&mut self, ui: &mut Ui) -> bool {
        let response = ui.add(
            egui::TextEdit::singleline(&mut self.name)
                .desired_width(ui.available_width())
                .char_limit(12)
                .hint_text(self.pick.name(is_en()))
                .margin(egui::Margin::symmetric(10, 7)),
        );
        response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
    }

    fn choose(&mut self, ui: &mut Ui, p: &YejianPalette) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            let size = ((ui.available_width() - 20.) / 5.).clamp(18., 64.);
            for kind in Kind::ALL {
                let selected = self.pick == kind;
                let (rect, r) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
                let name = kind.name(is_en());
                r.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, selected, name)
                });
                ui.painter().rect_filled(
                    rect,
                    12.,
                    if selected {
                        p.accent.gamma_multiply(0.15)
                    } else if r.hovered() {
                        p.card_hover
                    } else {
                        p.badge_bg
                    },
                );
                if selected {
                    ui.painter().rect_stroke(
                        rect,
                        12.,
                        egui::Stroke::new(1.5, p.accent),
                        egui::StrokeKind::Inside,
                    );
                }
                portrait(ui, rect.shrink(3.), kind);
                glass_ui::focus_ring(ui, &r, rect, 12., p);
                if r.on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(name)
                    .clicked()
                {
                    self.pick = kind;
                    if let Some(s) = &mut self.home.pet {
                        s.kind = kind;
                    }
                    let zoom = self.stage.zoom();
                    self.stage = Stage::default();
                    self.stage.zoom_by(zoom);
                    self.stage.play(Motion::Hello, ui.input(|i| i.time));
                    self.message = None;
                }
            }
        });
    }

    fn care(&mut self, ui: &mut Ui, p: &YejianPalette, s: &Pet, now: i64) {
        let (from, to) = s.thresholds();
        let progress = (s.xp as f64 - from as f64) / (to - from) as f64;
        let today = s.today(&local_day(now));
        for (name, value, color, label) in [
            (
                tr("饱腹", "Fullness"),
                s.full,
                Color32::from_rgb(218, 153, 62),
                format!("{:.0}", s.full),
            ),
            (
                tr("心情", "Joy"),
                s.joy,
                Color32::from_rgb(218, 114, 146),
                format!("{:.0}", s.joy),
            ),
            (
                tr("精力", "Energy"),
                s.energy,
                Color32::from_rgb(49, 167, 151),
                format!("{:.0}", s.energy),
            ),
            (
                tr("亲密度", "Bond"),
                progress * 100.,
                Color32::from_rgb(132, 129, 215),
                format!("{} / {to}", s.xp),
            ),
        ] {
            ui.horizontal(|ui| {
                ui.add_sized(
                    [54., 19.],
                    egui::Label::new(RichText::new(name).size(13.).color(p.text_secondary)),
                );
                let (rect, r) = ui.allocate_exact_size(
                    vec2((ui.available_width() - 70.).max(24.), 7.),
                    Sense::hover(),
                );
                ui.painter().rect_filled(rect, 4., p.divider);
                let filled = Rect::from_min_size(
                    rect.min,
                    vec2(rect.width() * value as f32 / 100., rect.height()),
                );
                if filled.is_positive() {
                    ui.painter().rect_filled(filled, 4., color);
                }
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::ProgressIndicator,
                        true,
                        format!("{name} {label}"),
                    )
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(label).size(12.5).strong());
                });
            });
        }
        ui.label(
            RichText::new(crate::trf!(
                "今日亲密度  {today} / {DAILY_LIMIT}",
                "Bond earned today  {today} / {DAILY_LIMIT}"
            ))
            .color(p.text_secondary)
            .size(12.),
        );
        let time = ui.input(|i| i.time);
        ui.horizontal_wrapped(|ui| {
            let sleep = if s.asleep {
                tr("叫醒", "Wake")
            } else {
                tr("睡觉", "Sleep")
            };
            for (text, act) in [
                (tr("摸摸", "Pat"), Some(Action::Pat)),
                (tr("喂食", "Feed"), None),
                (tr("玩耍", "Play"), Some(Action::Play)),
                (
                    sleep,
                    Some(if s.asleep {
                        Action::Wake
                    } else {
                        Action::Sleep
                    }),
                ),
            ] {
                let enabled = !(s.asleep && matches!(act, None | Some(Action::Play)));
                if ui
                    .add_enabled(enabled, |ui: &mut Ui| {
                        glass_ui::chip(ui, None, text, self.feeding && act.is_none(), p, 33.)
                    })
                    .clicked()
                {
                    if let Some(action) = act {
                        self.act(action, now, time);
                    } else {
                        self.feeding = !self.feeding;
                    }
                }
            }
        });
        if self.feeding {
            for (snack, label) in [
                (Snack::Cookie, tr("苯环饼干", "Benzene cookie")),
                (Snack::Jelly, tr("水分子果冻", "Water jelly")),
                (Snack::Candy, tr("富勒烯糖球", "Buckyball candy")),
                (Snack::Cake, tr("草莓蛋糕", "Strawberry cake")),
                (Snack::Cocoa, tr("热可可", "Hot cocoa")),
                (Snack::Star, tr("星星糖", "Star candy")),
            ] {
                let price = snack.price();
                let (food, joy, energy) = snack.benefits();
                let (area, r) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 31.), Sense::click());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
                ui.painter().rect_filled(
                    area,
                    9.,
                    if r.hovered() {
                        p.card_hover
                    } else {
                        p.badge_bg
                    },
                );
                stage::snack_icon(ui.painter(), area.left_center() + vec2(17., 0.), 10., snack);
                ui.painter().text(
                    area.left_center() + vec2(35., 0.),
                    egui::Align2::LEFT_CENTER,
                    label,
                    egui::FontId::proportional(13.),
                    p.text_primary,
                );
                if area.width() > 205. {
                    ui.painter().text(
                        area.right_center() - vec2(12., 0.),
                        egui::Align2::RIGHT_CENTER,
                        if price > 0 {
                            price.to_string()
                        } else {
                            crate::trf!("饱腹 +{food}", "Fullness +{food}")
                        },
                        egui::FontId::proportional(12.),
                        if price > s.life.dew {
                            p.text_muted
                        } else {
                            p.accent
                        },
                    );
                    if price > 0 {
                        stage::drop_icon(ui.painter(), area.right_center() - vec2(28., 0.), 5.);
                    }
                }
                glass_ui::focus_ring(ui, &r, area, 9., p);
                if r.on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(crate::trf!(
                        "饱腹 +{food}  心情 +{joy}  精力 +{energy}",
                        "Fullness +{food}  Joy +{joy}  Energy +{energy}"
                    ))
                    .clicked()
                {
                    self.act(Action::Feed(snack), now, time);
                }
            }
        } else {
            self.wishes(ui, p, s, now);
        }
    }

    fn say(&mut self, text: String, time: f64) {
        self.message_seq = self.message_seq.saturating_add(1);
        self.message = Some((text, time + 5.));
    }

    #[allow(dead_code)]
    pub(crate) fn tab(&self) -> usize {
        self.tab
    }

    #[allow(dead_code)]
    pub(crate) fn set_tab(&mut self, tab: usize) {
        self.tab = tab.min(5);
        self.feeding = false;
        self.confirm_reset = false;
    }

    #[allow(dead_code)]
    pub(crate) fn pick(&self) -> Kind {
        self.pick
    }

    #[allow(dead_code)]
    pub(crate) fn select_kind(&mut self, kind: Kind, time: f64) {
        self.pick = kind;
        if let Some(s) = &mut self.home.pet {
            s.kind = kind;
        }
        let zoom = self.stage.zoom();
        self.stage = Stage::default();
        self.stage.zoom_by(zoom);
        self.stage.play(Motion::Hello, time);
        self.message = None;
    }

    #[allow(dead_code)]
    pub(crate) fn adopt_with_name(&mut self, kind: Kind, name: Option<String>, now: i64, time: f64) {
        if let Some(n) = name {
            self.name = n.chars().take(12).collect();
        }
        self.adopt(kind, now, time);
    }

    #[allow(dead_code)]
    pub(crate) fn rename_pet(&mut self, name: &str) {
        self.name = name.chars().take(12).collect();
        if let Some(pet) = &mut self.home.pet {
            pet.rename(&self.name, is_en());
            self.name = pet.name.clone();
        }
    }

    #[allow(dead_code)]
    pub(crate) fn stage_turn(&mut self, angle: f32, time: f64) {
        self.stage.turn(angle, time);
    }

    #[allow(dead_code)]
    pub(crate) fn stage_zoom_by(&mut self, factor: f32) {
        self.stage.zoom_by(factor);
    }

    #[allow(dead_code)]
    pub(crate) fn stage_reset_zoom(&mut self) {
        self.stage.reset_zoom();
    }

    #[allow(dead_code)]
    pub(crate) fn stage_zoom_percent(&self) -> u32 {
        (self.stage.zoom() * 100.).round() as u32
    }

    #[allow(dead_code)]
    pub(crate) fn set_buddy_scale_percent(&mut self, percent: u32) {
        let min = (yejian_core::pet::BuddyLayout::MIN_SCALE * 100.) as u32;
        let max = (yejian_core::pet::BuddyLayout::MAX_SCALE * 100.) as u32;
        let clamped = percent.clamp(min, max);
        self.home.buddy.scale = clamped as f32 / 100.;
    }

    #[allow(dead_code)]
    pub(crate) fn step_buddy_scale(&mut self, delta: i32) {
        let current = (self.home.buddy.scale * 100.).round() as i32;
        let next = (current + delta).max(0) as u32;
        self.set_buddy_scale_percent(next);
    }

    #[allow(dead_code)]
    pub(crate) fn reset_buddy(&mut self) {
        self.home.buddy = Default::default();
        self.bubble = false;
    }

    #[allow(dead_code)]
    pub(crate) fn hide_buddy_today(&mut self, now: i64) {
        self.home.hidden_on = Some(local_day(now));
        self.bubble = false;
    }

    #[allow(dead_code)]
    pub(crate) fn restore_buddy_today(&mut self) {
        self.home.hidden_on = None;
    }

    #[allow(dead_code)]
    pub(crate) fn export_current_model(&mut self, time: f64) {
        let Some(kind) = self.home.pet.as_ref().map(|p| p.kind) else {
            return;
        };
        match export_model(kind) {
            Ok(()) => self.say(
                tr("已保存 3D 模型。", "Saved 3D model.").to_owned(),
                time,
            ),
            Err(error) => self.say(error, time),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn confirm_reset(&self) -> bool {
        self.confirm_reset
    }

    #[allow(dead_code)]
    pub(crate) fn request_reset(&mut self) {
        self.confirm_reset = true;
    }

    #[allow(dead_code)]
    pub(crate) fn cancel_reset(&mut self) {
        self.confirm_reset = false;
    }

    #[allow(dead_code)]
    pub(crate) fn confirm_start_over(&mut self) {
        self.home.pet = None;
        self.home.buddy = Default::default();
        self.visit();
        self.stage = Stage::default();
    }

    #[allow(dead_code)]
    pub(crate) fn active_message(&self) -> Option<(u64, &str)> {
        self.message
            .as_ref()
            .filter(|(m, _)| !m.trim().is_empty())
            .map(|(m, _)| (self.message_seq, m.as_str()))
    }

    #[allow(dead_code)]
    pub(crate) fn handle_escape(&mut self) {
        if self.play.take().is_none() {
            self.open = false;
        }
        self.prize = None;
    }

    pub(crate) fn act(&mut self, action: Action, now: i64, time: f64) {
        let Some(s) = &mut self.home.pet else {
            return;
        };
        self.feeding = false;
        self.seed = self.seed.wrapping_add(1);
        let level = s.level();
        let (motion, msg) = match s.act(action, now, &local_day(now)) {
            Err(reason) => (Motion::Refuse, lines::why(reason).to_owned()),
            Ok(_) if s.level() > level => {
                let n = s.level();
                let text = match n {
                    2 => tr("解锁护目镜！", "Goggles unlocked!"),
                    3 => tr("解锁学位帽！", "Graduation cap unlocked!"),
                    5 => tr("解锁星光环！", "Star halo unlocked!"),
                    _ => tr("谢谢你陪我！", "Thanks for being here!"),
                };
                (Motion::Level, format!("Lv. {n}   {text}"))
            }
            Ok(gain) => {
                let text = match action {
                    Action::Pat => lines::line(s, self.seed),
                    Action::Feed(_) => tr("好吃！谢谢你的零食。", "Yum! Thanks for the snack."),
                    Action::Play => match s.count.play % 3 {
                        1 => tr("接住啦！再玩一次吗？", "Caught it! One more round?"),
                        2 => tr("跟着节拍跳一跳！", "Dance with me!"),
                        _ => tr("好多泡泡！", "So many bubbles!"),
                    },
                    Action::Sleep => tr("呼……呼……", "Zzz…"),
                    Action::Wake => tr("睡醒啦，读到哪里了？", "I’m up! Where did we leave off?"),
                };
                let msg = if gain > 0 {
                    crate::trf!("{text}  亲密度 +{gain}", "{text}  Bond +{gain}")
                } else {
                    text.to_owned()
                };
                // Three ways to play, one after another.
                let motion = match (action, s.count.play % 3) {
                    (Action::Play, 2) => Motion::Dance,
                    (Action::Play, 0) => Motion::Bubbles,
                    _ => Motion::Act(action),
                };
                (motion, msg)
            }
        };
        self.celebrate(msg, motion, time);
    }

    fn dress(&mut self, ui: &mut Ui, p: &YejianPalette, s: &Pet) {
        self.wardrobe(ui, p, s);
        ui.separator();
        ui.label(RichText::new(self.pick.name(is_en())).strong());
        self.choose(ui, p);
        ui.label(
            RichText::new(tr(
                "更换造型会保留名字、等级和配饰。",
                "Switching keeps the name, level and outfit.",
            ))
            .size(12.)
            .color(p.text_secondary),
        );
    }

    fn settings(&mut self, ui: &mut Ui, p: &YejianPalette, s: &Pet) {
        ui.horizontal_wrapped(|ui| {
            let enter = ui
                .allocate_ui(vec2((ui.available_width() - 98.).max(90.), 32.), |ui| {
                    ui.set_width(ui.available_width());
                    self.edit_name(ui)
                })
                .inner;
            if (glass_ui::button(ui, tr("改名", "Rename"), false, p).clicked() || enter)
                && let Some(pet) = &mut self.home.pet
            {
                pet.rename(&self.name, is_en());
                self.name = pet.name.clone();
            }
        });
        let mut enabled = !self.home.hide_buddy;
        if ui
            .checkbox(&mut enabled, tr("显示陪读伙伴", "Show reading buddy"))
            .changed()
        {
            self.home.hide_buddy = !enabled;
            self.home.hidden_on = None;
        }
        if self
            .home
            .hidden_on
            .as_ref()
            .is_some_and(|day| *day == local_day(now_ms()))
            && ui
                .link(tr("恢复今天的陪读", "Show buddy again today"))
                .clicked()
        {
            self.home.hidden_on = None;
        }
        if enabled {
            self.size_controls(ui, p);
            ui.label(
                RichText::new(tr(
                    "拖动伙伴移动，滚轮或双指缩放。",
                    "Drag to move. Scroll or pinch to resize.",
                ))
                .size(12.)
                .color(p.text_secondary),
            );
        }
        ui.checkbox(
            &mut self.home.reduce_motion,
            tr("减少动态效果", "Reduce motion"),
        );
        let c = &s.count;
        ui.label(
            RichText::new(crate::trf!(
                "摸摸 {} 次 · 喂食 {} 次 · 玩耍 {} 次",
                "{} pats · {} snacks · {} games",
                c.pet,
                c.feed,
                c.play
            ))
            .size(12.5)
            .color(p.text_secondary),
        );
        if ui
            .link(tr("保存 3D 模型 (.glb)", "Save 3D model (.glb)"))
            .clicked()
            && let Err(error) = export_model(s.kind)
        {
            self.say(error, ui.input(|i| i.time));
        }
        ui.separator();
        if self.confirm_reset {
            ui.colored_label(
                p.danger,
                tr(
                    "这会清除名字、等级和互动记录。",
                    "This clears the name, level and history.",
                ),
            );
            ui.horizontal_wrapped(|ui| {
                if glass_ui::button(ui, tr("确认重新领养", "Start over"), false, p).clicked()
                {
                    self.home.pet = None;
                    self.home.buddy = Default::default();
                    self.visit();
                    self.stage = Stage::default();
                }
                if glass_ui::button(ui, tr("取消", "Cancel"), true, p).clicked() {
                    self.confirm_reset = false;
                }
            });
        } else if ui
            .link(RichText::new(tr("重新领养", "Start over")).color(p.danger))
            .clicked()
        {
            self.confirm_reset = true;
        }
    }
}

fn primary(ui: &mut Ui, p: &YejianPalette, text: &str) -> bool {
    let btn = egui::Button::new(RichText::new(text).color(p.accent_fg).strong().size(14.))
        .fill(p.accent)
        .corner_radius(16.);
    ui.add_sized([ui.available_width(), 36.], btn).clicked()
}

#[cfg(test)]
#[path = "pet/tests.rs"]
mod tests;
