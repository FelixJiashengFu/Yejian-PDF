//! Two short games in the garden. Their rules run without a window, so tests can play them.
use super::stage::{Pose, color, drop_icon, drop_shape, paint_pet};
use super::*;
use egui::{Align2, FontId, Key, Painter, Pos2, Stroke};
use std::f32::consts::PI;
use yejian_core::pet::Game;

/// Seconds in one round of dew catching.
const ROUND: f32 = 30.;
/// Height of the leaf that catches the dew, as a part of the field.
const LEAF: f32 = 0.66;

pub(super) enum Play {
    Catch(Catch),
    Memory(Box<Memory>),
}

impl Play {
    pub fn new(game: Game, seed: u64) -> Self {
        match game {
            Game::Catch => Self::Catch(Catch::new(seed)),
            Game::Memory => Self::Memory(Box::new(Memory::new(seed))),
        }
    }

    pub fn game(&self) -> Game {
        match self {
            Self::Catch(_) => Game::Catch,
            Self::Memory(_) => Game::Memory,
        }
    }

    /// The score, once the game has ended.
    fn result(&self) -> Option<u32> {
        match self {
            Self::Catch(g) => (g.left <= 0.).then_some(g.score),
            Self::Memory(g) => g.solved().then_some(g.turns),
        }
    }
}

/// xorshift64*: small, fast and the same everywhere.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 40) as f32 / (1_u32 << 24) as f32
    }

    fn below(&mut self, n: usize) -> usize {
        ((self.roll() * n as f32) as usize).min(n - 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fall {
    Dew,
    Gold,
    Stone,
}

struct Drop {
    x: f32,
    y: f32,
    speed: f32,
    kind: Fall,
}

pub(super) struct Catch {
    x: f32,
    goal: f32,
    left: f32,
    next: f32,
    drops: Vec<Drop>,
    /// Where a drop landed, what it brought and how long ago.
    pops: Vec<(f32, i32, f32)>,
    dice: Dice,
    pub score: u32,
    streak: u32,
    lucky: bool,
    hop: f32,
}

impl Catch {
    fn new(seed: u64) -> Self {
        Self {
            x: 0.5,
            goal: 0.5,
            left: ROUND,
            next: 0.5,
            drops: Vec::new(),
            pops: Vec::new(),
            dice: Dice(seed | 1),
            score: 0,
            streak: 0,
            lucky: false,
            hop: 0.,
        }
    }

    /// Keep the whole leaf in view and catch drops at that same visible position.
    fn leaf_x(&self, reach: f32) -> f32 {
        self.x.clamp(reach, 1. - reach)
    }

    /// `reach` is half the width of the leaf, as a part of the field.
    fn step(&mut self, dt: f32, reach: f32) {
        if self.left <= 0. {
            return;
        }
        let dt = dt.min(self.left);
        self.left -= dt;
        self.x += (self.goal - self.x) * (1. - (-14. * dt).exp());
        self.hop = (self.hop - dt * 4.).max(0.);
        for pop in &mut self.pops {
            pop.2 += dt;
        }
        self.pops.retain(|p| p.2 < 0.8);
        let progress = 1. - self.left / ROUND;
        self.next -= dt;
        if self.next <= 0. {
            self.next += 0.62 - 0.32 * progress;
            let roll = self.dice.roll();
            let kind = if std::mem::take(&mut self.lucky) || roll > 0.93 {
                Fall::Gold
            } else if roll < 0.16 {
                Fall::Stone
            } else {
                Fall::Dew
            };
            self.drops.push(Drop {
                x: 0.06 + 0.88 * self.dice.roll(),
                y: -0.05,
                speed: (0.34 + 0.34 * progress) * (0.85 + 0.4 * self.dice.roll()),
                kind,
            });
        }
        let x = self.leaf_x(reach);
        let (score, streak) = (&mut self.score, &mut self.streak);
        let (pops, hop, lucky) = (&mut self.pops, &mut self.hop, &mut self.lucky);
        self.drops.retain_mut(|d| {
            let before = d.y;
            d.y += d.speed * dt;
            if before < LEAF && d.y >= LEAF && (d.x - x).abs() <= reach {
                let gain = match d.kind {
                    Fall::Dew => 1,
                    Fall::Gold => 3,
                    Fall::Stone => -2,
                };
                *score = score.saturating_add_signed(gain);
                pops.push((d.x, gain, 0.));
                if gain > 0 {
                    *hop = 1.;
                    *streak += 1;
                    *lucky |= streak.is_multiple_of(10);
                } else {
                    *streak = 0;
                }
                return false;
            }
            if d.y > 0.97 {
                if d.kind != Fall::Stone {
                    *streak = 0;
                }
                return false;
            }
            true
        });
        if self.left <= 0. {
            self.drops.clear();
            self.pops.clear();
            self.hop = 0.;
            self.goal = self.x;
        }
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        p: &YejianPalette,
        s: &Pet,
        air: scene::Air,
        still: bool,
        height: f32,
    ) {
        let (area, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                tr(
                    "接露珠：移动鼠标、手指或左右方向键",
                    "Dew catch: move the mouse, a finger or the arrow keys",
                ),
            )
        });
        // A long frame, such as a hidden window, pauses the round instead of skipping it.
        let (dt, keys, touched, focused) = ui.input(|i| {
            let side = |a, b| i.key_down(a) || i.key_down(b);
            let keys =
                f32::from(side(Key::ArrowRight, Key::D)) - f32::from(side(Key::ArrowLeft, Key::A));
            let moved = i.pointer.delta() != Vec2::ZERO || i.pointer.any_down();
            (i.stable_dt.min(0.05), keys, moved, i.focused)
        });
        let scale = (area.height() / 44.).min(area.width() / 40.);
        let reach = ((6.6 * scale + 7.) / area.width()).min(0.5);
        if focused && self.left > 0. {
            if keys != 0. {
                self.goal = (self.goal + keys * 1.15 * dt).clamp(0., 1.);
            } else if touched && let Some(at) = resp.hover_pos().or(resp.interact_pointer_pos()) {
                self.goal = ((at.x - area.left()) / area.width()).clamp(0., 1.);
            }
            self.step(dt, reach);
            if self.left > 0. {
                ui.ctx().request_repaint();
            }
        }
        let t = if still { 0. } else { ROUND - self.left };
        let painter = ui.painter_at(area);
        scene::paint(&painter, area, air, None, t);
        let at = |x: f32, y: f32| area.min + vec2(area.width() * x, area.height() * y);
        let ground = at(self.leaf_x(reach), 0.95);
        let mut pose = Pose::rest(s, t);
        pose.yaw = ((self.goal - self.x) * 3.).clamp(-0.7, 0.7) - 0.22;
        pose.wave = 1.35;
        pose.jump = 1.3 * (PI * self.hop).sin();
        pose.eyes = pose.eyes.max(0.6);
        paint_pet(&painter, ground, scale, s, pose, None, t);
        leaf(
            &painter,
            pos2(ground.x, at(0., LEAF).y - pose.jump * scale),
            scale,
        );
        for d in &self.drops {
            let at = at(d.x, d.y);
            match d.kind {
                Fall::Dew => drop_icon(&painter, at, 8.5),
                Fall::Gold => {
                    painter.circle_filled(at, 15., color(0xffe28a).gamma_multiply(0.35));
                    drop_shape(&painter, at, 10., color(0xf2b632));
                }
                Fall::Stone => {
                    painter.circle_filled(at, 7.5, color(0x6f7a78));
                    painter.circle_filled(at - vec2(2.2, 2.4), 2.2, color(0xa3adab));
                }
            }
        }
        for (x, gain, age) in &self.pops {
            painter.text(
                at(*x, LEAF - 0.06 - 0.1 * age),
                Align2::CENTER_BOTTOM,
                format!("{gain:+}"),
                FontId::proportional(19.),
                color(if *gain > 1 {
                    0xd98a12
                } else if *gain > 0 {
                    0x1f7fae
                } else {
                    0xc23b32
                })
                .gamma_multiply((1.6 - 2. * age).clamp(0., 1.)),
            );
        }
        // Top HUD scrim plate guarantees >= 4.5:1 text and >= 3:1 timer contrast over all skies.
        let scrim = Rect::from_min_size(
            at(0., 0.) + vec2(8., 6.),
            vec2((area.width() - 16.).max(40.), 50.),
        );
        painter.rect_filled(scrim, 12., Color32::from_rgba_unmultiplied(20, 40, 61, 215));
        let hud_palette = YejianPalette::for_polarity(true);
        let bar = Rect::from_min_size(
            scrim.min + vec2(10., 8.),
            vec2((scrim.width() - 20.).max(20.), 6.),
        );
        let timer_fill = if self.left < 6. {
            hud_palette.danger // #ff9c94 (6.10:1)
        } else {
            hud_palette.accent // #6edac7 (7.31:1)
        };
        let timer_label = crate::trf!(
            "剩余时间 {:.0} 秒",
            "Time left {:.0}s",
            self.left.max(0.).ceil()
        );
        let mut bar_ui = ui.new_child(egui::UiBuilder::new().max_rect(bar));
        glass_ui::progress_bar(
            &mut bar_ui,
            bar.size(),
            (self.left / ROUND).clamp(0., 1.),
            timer_fill,
            &timer_label,
            &hud_palette,
        );
        painter.text(
            bar.left_bottom() + vec2(0., 5.),
            Align2::LEFT_TOP,
            self.score.to_string(),
            kai(28.),
            Color32::WHITE,
        );
        if self.streak >= 3 {
            let n = self.streak;
            painter.text(
                bar.right_bottom() + vec2(0., 10.),
                Align2::RIGHT_TOP,
                crate::trf!("连击 {n}", "{n} in a row"),
                FontId::proportional(14.),
                Color32::WHITE,
            );
        }
        glass_ui::focus_ring(ui, &resp, area, 16., p);
    }
}

fn leaf(p: &Painter, at: Pos2, scale: f32) {
    let w = 6.6 * scale;
    let rim = |k: f32, dy: f32| {
        (0..=20)
            .map(|i| {
                let x = i as f32 / 10. - 1.;
                at + vec2(x * w * k, dy + (1. - x * x) * 1.9 * scale * k)
            })
            .collect::<Vec<_>>()
    };
    p.add(egui::Shape::convex_polygon(
        rim(1., 0.),
        color(0x2f9468),
        Stroke::NONE,
    ));
    p.add(egui::Shape::line(
        rim(1., 0.),
        Stroke::new(1.6, color(0x1c6b4a)),
    ));
    p.line_segment(
        [at - vec2(w, 0.), at + vec2(w, 0.)],
        Stroke::new(2.4, color(0x7ccb96)),
    );
}

/// Atomic number, symbol, Chinese and English names.
const ELEMENTS: [(u8, &str, &str, &str); 24] = [
    (1, "H", "氢", "Hydrogen"),
    (2, "He", "氦", "Helium"),
    (3, "Li", "锂", "Lithium"),
    (6, "C", "碳", "Carbon"),
    (7, "N", "氮", "Nitrogen"),
    (8, "O", "氧", "Oxygen"),
    (9, "F", "氟", "Fluorine"),
    (10, "Ne", "氖", "Neon"),
    (11, "Na", "钠", "Sodium"),
    (12, "Mg", "镁", "Magnesium"),
    (13, "Al", "铝", "Aluminium"),
    (14, "Si", "硅", "Silicon"),
    (15, "P", "磷", "Phosphorus"),
    (16, "S", "硫", "Sulfur"),
    (17, "Cl", "氯", "Chlorine"),
    (19, "K", "钾", "Potassium"),
    (20, "Ca", "钙", "Calcium"),
    (26, "Fe", "铁", "Iron"),
    (29, "Cu", "铜", "Copper"),
    (30, "Zn", "锌", "Zinc"),
    (47, "Ag", "银", "Silver"),
    (53, "I", "碘", "Iodine"),
    (79, "Au", "金", "Gold"),
    (80, "Hg", "汞", "Mercury"),
];

pub(super) struct Memory {
    /// Element and whether the card shows its name instead of its symbol.
    cards: [(usize, bool); 16],
    found: [bool; 16],
    open: Vec<usize>,
    close_at: Option<f64>,
    turns: u32,
    /// When each card last turned over.
    turned: [f64; 16],
}

impl Memory {
    fn new(seed: u64) -> Self {
        let mut dice = Dice(seed | 1);
        let mut picks: Vec<usize> = (0..ELEMENTS.len()).collect();
        for i in 0..8 {
            let j = i + dice.below(picks.len() - i);
            picks.swap(i, j);
        }
        let mut cards = std::array::from_fn(|i| (picks[i / 2], i % 2 == 1));
        for i in (1..16).rev() {
            cards.swap(i, dice.below(i + 1));
        }
        Self {
            cards,
            found: [false; 16],
            open: Vec::new(),
            close_at: None,
            turns: 0,
            turned: [-9.; 16],
        }
    }

    fn solved(&self) -> bool {
        self.found.iter().all(|f| *f)
    }

    fn close(&mut self, time: f64) {
        for i in self.open.drain(..) {
            if !self.found[i] {
                self.turned[i] = time;
            }
        }
        self.close_at = None;
    }

    fn tick(&mut self, time: f64) {
        if self.close_at.is_some_and(|at| time >= at) {
            self.close(time);
        }
    }

    fn flip(&mut self, i: usize, time: f64) {
        if self.found[i] || (self.open.len() < 2 && self.open.contains(&i)) {
            return;
        }
        if self.open.len() == 2 {
            self.close(time);
        }
        self.turned[i] = time;
        self.open.push(i);
        if let [a, b] = self.open[..] {
            self.turns += 1;
            if self.cards[a].0 == self.cards[b].0 {
                self.found[a] = true;
                self.found[b] = true;
                self.open.clear();
            } else {
                self.close_at = Some(time + 1.1);
            }
        }
    }

    fn show(&mut self, ui: &mut Ui, p: &YejianPalette, still: bool, height: f32) {
        const GAP: f32 = 8.;
        let time = ui.input(|i| i.time);
        self.tick(time);
        if let Some(at) = self.close_at {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64((at - time).max(0.)));
        }
        let turns = self.turns;
        ui.label(
            RichText::new(crate::trf!(
                "把元素符号和名称配成一对 · 已用 {turns} 步",
                "Pair each symbol with its name · {turns} turns"
            ))
            .color(p.text_secondary),
        );
        let size = vec2(
            ((ui.available_width() - 3. * GAP) / 4.).min(132.),
            ((height - 3. * GAP) / 4.).min(92.),
        );
        let (area, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), size.y * 4. + GAP * 3.),
            Sense::hover(),
        );
        let origin = pos2(area.center().x - size.x * 2. - GAP * 1.5, area.top());
        for i in 0..16 {
            let rect = Rect::from_min_size(
                origin + vec2((i % 4) as f32, (i / 4) as f32) * (size + Vec2::splat(GAP)),
                size,
            );
            let r = ui.interact(rect, ui.scope_id().with(("card", i)), Sense::click());
            let up = self.found[i] || self.open.contains(&i);
            let (number, symbol, zh, en) = ELEMENTS[self.cards[i].0];
            let name = tr(zh, en);
            let face = if self.cards[i].1 { name } else { symbol };
            r.widget_info(|| {
                let label = if up {
                    face.to_owned()
                } else {
                    let n = i + 1;
                    crate::trf!("第 {n} 张牌", "Card {n}")
                };
                egui::WidgetInfo::labeled(egui::Role::Button, !self.found[i], label)
            });
            if r.clicked() {
                self.flip(i, time);
                ui.ctx().request_repaint();
            }
            // Turning: narrow to the middle, change side, widen again.
            let f = ((time - self.turned[i]) as f32 / 0.26).clamp(0., 1.);
            let f = if still { 1. } else { f };
            if f < 1. {
                ui.ctx().request_repaint();
            }
            let shown = if f < 0.5 { !up } else { up };
            let width = (size.x * (PI * f).cos().abs()).max(2.);
            let card = Rect::from_center_size(rect.center(), vec2(width, size.y));
            let found = self.found[i];
            let painter = ui.painter_at(card.expand(4.));
            let fill = match (shown, p.is_dark) {
                (false, _) => color(if r.hovered() { 0x2f8a78 } else { 0x26796a }),
                (true, false) => color(if self.cards[i].1 { 0xfff8e6 } else { 0xe8f5f1 }),
                (true, true) => color(if self.cards[i].1 { 0x4a4231 } else { 0x23484b }),
            };
            painter.rect_filled(card, 11., fill);
            if shown {
                painter.rect_stroke(
                    card,
                    11.,
                    if found {
                        Stroke::new(2., p.accent)
                    } else {
                        Stroke::new(1., p.divider)
                    },
                    egui::StrokeKind::Inside,
                );
                let ink = if found { p.accent } else { p.text_primary };
                if self.cards[i].1 {
                    let font = if is_en() {
                        FontId::proportional((size.x * 0.155).min(15.))
                    } else {
                        kai((size.y * 0.46).min(size.x * 0.5))
                    };
                    painter.text(card.center(), Align2::CENTER_CENTER, name, font, ink);
                } else {
                    painter.text(
                        card.center() + vec2(0., size.y * 0.05),
                        Align2::CENTER_CENTER,
                        symbol,
                        FontId::proportional((size.y * 0.42).min(size.x * 0.42)),
                        ink,
                    );
                    painter.text(
                        card.left_top() + vec2(8., 6.),
                        Align2::LEFT_TOP,
                        number.to_string(),
                        FontId::proportional(10.5),
                        p.text_secondary,
                    );
                }
            } else {
                let at = card.center();
                let r = size.y * 0.2;
                let hex = (0..6)
                    .map(|k| at + Vec2::angled(PI * (k as f32 / 3. + 1. / 6.)) * r)
                    .collect();
                painter.add(egui::Shape::closed_line(
                    hex,
                    Stroke::new(1.6, color(0xf0cb72)),
                ));
                painter.circle_stroke(at, r * 0.55, Stroke::new(1.3, color(0xf0cb72)));
            }
            glass_ui::focus_ring(ui, &r, rect, 11., p);
            r.on_hover_cursor(if found {
                egui::CursorIcon::Default
            } else {
                egui::CursorIcon::PointingHand
            });
        }
    }
}

/// What a finished game brought.
#[derive(Clone, Copy)]
pub(super) struct Prize {
    score: u32,
    dew: u32,
    record: bool,
}

impl Garden {
    pub(super) fn start_game(&mut self, game: Game, now: i64, time: f64) {
        let Some(pet) = self.home.pet.as_ref().map(|s| s.at(now)) else {
            return;
        };
        match pet.can_play() {
            Ok(()) => {
                self.prize = None;
                self.play = Some(Play::new(game, now as u64));
            }
            Err(reason) => {
                self.stage.play(Motion::Refuse, time);
                self.say(lines::why(reason).to_owned(), time);
            }
        }
    }

    /// The running game takes the whole panel.
    pub(super) fn game(&mut self, ui: &mut Ui, p: &YejianPalette, s: &Pet, now: i64, room: f32) {
        let Some(play) = &mut self.play else { return };
        let still = self.home.reduce_motion;
        let height = (room - 46.).clamp(150., 400.);
        match play {
            Play::Catch(g) => g.show(ui, p, s, scene::Air::at(now, p.is_dark), still, height),
            Play::Memory(g) => g.show(ui, p, still, height - 22.),
        }
        let game = play.game();
        let time = ui.input(|i| i.time);
        if self.prize.is_none()
            && let Some(score) = play.result()
            && let Some(pet) = &mut self.home.pet
        {
            let (dew, record) = pet.finish_game(game, score, now, &local_day(now));
            self.prize = Some(Prize { score, dew, record });
            self.celebrate(String::new(), Motion::Cheer, time);
        }
        let mut leave = false;
        let mut again = false;
        ui.horizontal_wrapped(|ui| {
            if let Some(Prize { score, dew, record }) = self.prize {
                let text = match game {
                    Game::Catch => crate::trf!("接到 {score} 分", "Score {score}"),
                    Game::Memory => crate::trf!("{score} 步配齐", "Solved in {score} turns"),
                };
                ui.label(RichText::new(text).font(kai(19.)).color(p.text_primary));
                dew_tag(ui, p, &format!("+{dew}"));
                if record {
                    ui.label(
                        RichText::new(tr("新纪录", "New record"))
                            .strong()
                            .color(p.accent_warm),
                    );
                }
                again = glass_ui::button(ui, tr("再玩一次", "Play again"), true, p).clicked();
            }
            leave = glass_ui::button(ui, tr("回花园", "Back to garden"), false, p).clicked();
        });
        if leave {
            self.play = None;
            self.prize = None;
        } else if again {
            self.play = None;
            self.start_game(game, now, time);
        }
    }

    pub(super) fn games(&mut self, ui: &mut Ui, p: &YejianPalette, s: &Pet, now: i64) {
        let time = ui.input(|i| i.time);
        let (catch, memory) = (s.life.catch_best, s.life.memory_best);
        for (game, name, about, best) in [
            (
                Game::Catch,
                tr("接露珠", "Dew catch"),
                tr(
                    "三十秒里接住叶子上方落下的露珠，躲开小石子。",
                    "Catch falling dew for thirty seconds and dodge the pebbles.",
                ),
                (catch > 0).then(|| crate::trf!("最高 {catch} 分", "Best score {catch}")),
            ),
            (
                Game::Memory,
                tr("元素翻牌", "Element pairs"),
                tr(
                    "把八种元素的符号和名称配成对，步数越少越好。",
                    "Match eight element symbols with their names in few turns.",
                ),
                (memory > 0).then(|| crate::trf!("最少 {memory} 步", "Best {memory} turns")),
            ),
        ] {
            egui::Frame::new()
                .fill(p.badge_bg)
                .corner_radius(14)
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(name).font(kai(19.)).color(p.text_primary));
                    ui.label(RichText::new(about).size(12.5).color(p.text_secondary));
                    ui.horizontal(|ui| {
                        if glass_ui::button(ui, tr("开始", "Start"), true, p).clicked() {
                            self.start_game(game, now, time);
                        }
                        if let Some(best) = best {
                            ui.label(RichText::new(best).size(12.5).color(p.accent_warm));
                        }
                    });
                });
        }
        let n = s.life.games;
        ui.label(
            RichText::new(crate::trf!(
                "一共玩过 {n} 局。玩游戏会消耗一点精力，也会让它更开心。",
                "{n} games so far. Games take a little energy and bring joy."
            ))
            .size(12.)
            .color(p.text_secondary),
        );
    }

    #[allow(dead_code)]
    pub(crate) fn start_game_a11y(&mut self, game: Game, now: i64, time: f64) {
        self.start_game(game, now, time);
    }

    #[allow(dead_code)]
    pub(crate) fn leave_game(&mut self) {
        self.play = None;
        self.prize = None;
    }

    #[allow(dead_code)]
    pub(crate) fn play_again(&mut self, now: i64, time: f64) {
        if let Some(game) = self.play.as_ref().map(Play::game) {
            self.play = None;
            self.start_game(game, now, time);
        }
    }

    #[allow(dead_code)]
    pub(crate) fn flip_memory_card(&mut self, index: usize, now: i64, time: f64) {
        if index >= 16 {
            return;
        }
        let Some(Play::Memory(m)) = &mut self.play else {
            return;
        };
        m.tick(time);
        m.flip(index, time);
        if self.prize.is_none()
            && let Some(score) = m.solved().then_some(m.turns)
            && let Some(pet) = &mut self.home.pet
        {
            let (dew, record) = pet.finish_game(Game::Memory, score, now, &local_day(now));
            self.prize = Some(Prize { score, dew, record });
            self.celebrate(String::new(), Motion::Cheer, time);
        }
    }

    #[allow(dead_code)]
    pub(crate) fn nudge_catch_leaf(&mut self, delta: f32) {
        if let Some(Play::Catch(c)) = &mut self.play
            && c.left > 0.
        {
            c.goal = (c.goal + delta).clamp(0., 1.);
        }
    }

    #[allow(dead_code)]
    pub(crate) fn active_game_state(&self) -> Option<ActiveGameState> {
        let prize = self.prize.map(|p| (p.score, p.dew, p.record));
        match self.play.as_ref()? {
            Play::Catch(c) => Some(ActiveGameState::Catch {
                score: c.score,
                remaining_secs: c.left.max(0.).ceil() as u32,
                streak: c.streak,
                leaf_percent: (c.goal * 100.).round() as u32,
                prize,
            }),
            Play::Memory(m) => {
                // Store just the visible cards. A closed card exposes no element
                // and the DOM can localize its position only when it changes.
                let cards = std::array::from_fn(|i| {
                    (m.found[i] || m.open.contains(&i)).then(|| {
                        let (element, show_name) = m.cards[i];
                        VisibleCard {
                            element: u8::try_from(element).expect("element index fits in a byte"),
                            show_name,
                            matched: m.found[i],
                        }
                    })
                });
                let matched_pairs = (m.found.iter().filter(|f| **f).count() / 2) as u8;
                Some(ActiveGameState::Memory {
                    turns: m.turns,
                    matched_pairs,
                    cards,
                    prize,
                })
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VisibleCard {
    element: u8,
    show_name: bool,
    pub(crate) matched: bool,
}

impl VisibleCard {
    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn label(self, en: bool) -> &'static str {
        let (_, symbol, zh, english) = ELEMENTS[usize::from(self.element)];
        match (self.show_name, en) {
            (false, _) => symbol,
            (true, true) => english,
            (true, false) => zh,
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ActiveGameState {
    Catch {
        score: u32,
        remaining_secs: u32,
        streak: u32,
        leaf_percent: u32,
        prize: Option<(u32, u32, bool)>,
    },
    Memory {
        turns: u32,
        matched_pairs: u8,
        cards: [Option<VisibleCard>; 16],
        prize: Option<(u32, u32, bool)>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dew_lands_on_the_visible_leaf_at_both_edges() {
        for edge in [0., 1.] {
            let mut g = Catch::new(7);
            g.x = edge;
            g.goal = edge;
            // At either edge, the leaf covers the first or last 20% of the field.
            for distance in [0.15, 0.21] {
                g.drops.push(Drop {
                    x: (edge - distance).abs(),
                    y: LEAF - 0.01,
                    speed: 1.,
                    kind: Fall::Dew,
                });
            }
            g.step(0.02, 0.1);
            assert_eq!(g.score, 1);
            assert_eq!(g.drops.len(), 1);
            assert_eq!(g.drops[0].x, (edge - 0.21).abs());
        }
    }

    #[test]
    fn last_frame_stops_at_the_deadline_and_clears_effects() {
        let mut g = Catch::new(7);
        g.left = 0.02;
        for distance in [0.01, 0.03] {
            g.drops.push(Drop {
                x: g.x,
                y: LEAF - distance,
                speed: 1.,
                kind: Fall::Dew,
            });
        }
        g.step(0.05, 0.1);
        assert_eq!(g.left, 0.);
        assert_eq!(g.score, 1, "only the first drop landed in time");
        assert!(g.pops.is_empty() && g.drops.is_empty());
        assert_eq!(g.hop, 0.);
    }

    #[test]
    fn finished_round_stops_requesting_frames() {
        let ctx = egui::Context::default();
        crate::style::configure_fonts_and_base_style(&ctx);
        let palette = YejianPalette::for_polarity(false);
        let pet = Pet::new(Kind::Budi, "", false, now_ms());
        let air = scene::Air::at(now_ms(), false);
        let mut g = Catch::new(7);
        g.left = 0.08;
        let mut frame = |i: u32| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640., 480.))),
                time: Some(f64::from(i) * 0.04),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| g.show(ui, &palette, &pet, air, false, 300.));
            out.textures_delta.clear();
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        assert_eq!(frame(0), Duration::ZERO);
        for i in 1..8 {
            frame(i);
        }
        assert!(
            frame(8) > Duration::ZERO,
            "the result screen should be still"
        );
    }

    #[test]
    fn a_round_of_dew_ends_and_rewards_attention() {
        let play = |follow: bool| {
            let mut g = Catch::new(7);
            let mut frames = 0;
            while g.left > 0. {
                if follow {
                    let next = g
                        .drops
                        .iter()
                        .filter(|d| d.kind != Fall::Stone && d.y < LEAF)
                        .max_by(|a, b| a.y.total_cmp(&b.y));
                    if let Some(d) = next {
                        g.goal = d.x;
                    }
                }
                g.step(1. / 60., 0.09);
                frames += 1;
            }
            assert!((1795..=1805).contains(&frames), "{frames}");
            let score = g.score;
            g.step(1., 0.09);
            assert_eq!(g.score, score, "nothing counts after the end");
            score
        };
        let (idle, busy) = (play(false), play(true));
        assert!(busy > idle * 2, "{busy} vs {idle}");
        assert!(
            (30..140).contains(&busy),
            "the badge is within reach: {busy}"
        );
    }

    #[test]
    fn memory_snapshot_only_exposes_open_and_matched_faces() {
        let mut memory = Memory::new(73);
        memory.cards[0] = (0, false);
        memory.cards[1] = (0, true);
        memory.cards[2] = (1, true);
        let mut garden = Garden {
            play: Some(Play::Memory(Box::new(memory))),
            ..Garden::default()
        };
        let snapshot = |garden: &Garden| {
            let Some(ActiveGameState::Memory { cards, .. }) = garden.active_game_state() else {
                panic!("expected a memory game");
            };
            cards
        };
        assert_eq!(snapshot(&garden), [None; 16]);
        garden.flip_memory_card(0, 0, 0.);
        let open = snapshot(&garden);
        assert_eq!(open[0].unwrap().label(true), "H");
        assert!(!open[0].unwrap().matched);
        assert_eq!(open[1], None);
        garden.flip_memory_card(1, 0, 0.1);
        garden.flip_memory_card(2, 0, 0.2);
        let paired = snapshot(&garden);
        assert!(paired[0].unwrap().matched && paired[1].unwrap().matched);
        assert_eq!(paired[1].unwrap().label(false), "氢");
        assert_eq!(paired[1].unwrap().label(true), "Hydrogen");
        assert!(!paired[2].unwrap().matched);
        assert!(paired[3..].iter().all(Option::is_none));
    }

    #[test]
    fn memory_pairs_symbols_with_names() {
        for seed in 1..40 {
            let mut g = Memory::new(seed * 7919);
            for i in 0..16 {
                let twins: Vec<_> = (0..16).filter(|j| g.cards[*j].0 == g.cards[i].0).collect();
                assert_eq!(twins.len(), 2);
                assert_ne!(g.cards[twins[0]].1, g.cards[twins[1]].1);
            }
            // A wrong pair closes by itself or on the next card.
            let wrong = (1..16).find(|j| g.cards[*j].0 != g.cards[0].0).unwrap();
            g.flip(0, 0.);
            g.flip(0, 0.1);
            assert_eq!((g.turns, g.open.len()), (0, 1));
            g.flip(wrong, 0.2);
            assert_eq!((g.turns, g.open.len()), (1, 2));
            g.tick(0.5);
            assert_eq!(g.open.len(), 2);
            g.tick(2.);
            assert!(g.open.is_empty() && !g.solved());
            for i in 0..16 {
                if !g.found[i] {
                    let twin = (0..16)
                        .find(|j| *j != i && g.cards[*j].0 == g.cards[i].0)
                        .unwrap();
                    g.flip(i, 3.);
                    g.flip(twin, 3.);
                }
            }
            assert!(g.solved());
            assert_eq!(g.turns, 9);
        }
    }
}
