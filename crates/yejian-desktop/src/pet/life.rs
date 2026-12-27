//! What reading brings to the garden, and the panels that spend and show it.
use super::*;
use stage::{color, decor_or_outfit_plate, drop_icon, outfit_icon};
use std::collections::HashSet;
use yejian_core::pet::{Badge, Decor, Wish};

/// Seconds on one page before it counts as read.
const DWELL: f64 = 5.;
/// Shorter documents, such as one picture, are not a finished book.
const BOOK: u32 = 5;

/// The pages on screen: a stable document key, the first and last visible page, and the total.
#[derive(Clone, Copy, PartialEq)]
pub struct OpenPages {
    pub key: u64,
    pub first: u32,
    pub last: u32,
    pub total: u32,
}

#[derive(Default)]
pub(super) struct Track {
    at: Option<(OpenPages, f64)>,
    day: String,
    checked_second: Option<i64>,
    read: HashSet<(u64, u32)>,
}

impl Track {
    fn check_day(&mut self, now: i64) {
        // Check before deduplicating pages, without formatting a date on every frame.
        let second = now.div_euclid(1000);
        if self.checked_second == Some(second) {
            return;
        }
        self.checked_second = Some(second);
        let day = local_day(now);
        if self.day != day {
            self.day = day;
            self.at = None;
            self.read.clear();
        }
    }
}

/// Transient in-memory selection for previewing an unowned outfit or decoration on the 3D stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PreviewItem {
    Outfit(Outfit),
    Decor(Decor),
}

impl PreviewItem {
    pub(super) fn is_owned(self, pet: &Pet) -> bool {
        match self {
            Self::Outfit(outfit) => pet.can_wear(outfit),
            Self::Decor(decor) => pet.life.decor.contains(&decor),
        }
    }

    fn price(self) -> u32 {
        match self {
            Self::Outfit(outfit) => outfit.price(),
            Self::Decor(decor) => decor.price(),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Outfit(outfit) => outfit.name(is_en()),
            Self::Decor(decor) => decor.name(is_en()),
        }
    }
}

impl Garden {
    /// Call once a frame with what is on screen. Quick page turns do not count.
    pub fn reading(&mut self, ctx: &egui::Context, pages: Option<OpenPages>) {
        if self.home.pet.is_none() {
            return;
        }
        let (time, focused) = ctx.input(|i| (i.time, i.focused));
        let Some(pages) = pages.filter(|_| focused && !self.open) else {
            self.track.at = None;
            return;
        };
        self.track.check_day(now_ms());
        let since = match self.track.at {
            Some((seen, since)) if seen == pages => since,
            _ => {
                self.track.at = Some((pages, time));
                time
            }
        };
        if (pages.first..=pages.last).all(|n| self.track.read.contains(&(pages.key, n))) {
            return;
        }
        let left = DWELL - (time - since);
        if left > 0. {
            ctx.request_repaint_after(Duration::from_secs_f64(left));
            return;
        }
        let day = &self.track.day;
        let Some(pet) = &mut self.home.pet else {
            return;
        };
        let mut dew = 0;
        for n in pages.first..=pages.last {
            if self.track.read.insert((pages.key, n)) {
                dew += pet.read_page(day);
            }
        }
        self.dirty = true;
        let count = self.track.read.iter().filter(|r| r.0 == pages.key).count();
        let finished = pages.last == pages.total && pages.total >= BOOK && count >= 3;
        let book = if finished {
            pet.finish_book(pages.key, day)
        } else {
            0
        };
        if book > 0 {
            let text = crate::trf!(
                "读完啦！恭喜你。露珠 +{book}",
                "You finished it! Dew +{book}"
            );
            self.celebrate(text, Motion::Cheer, time);
        } else {
            if dew > 0 && self.react.is_none() {
                self.react = Some((Motion::Page, time));
            }
            self.badges_due(time);
        }
    }

    /// A Pomodoro or a flight has ended.
    pub fn focused(&mut self, ctx: &egui::Context, seconds: u64) {
        let minutes = (seconds / 60) as u32;
        let Some(pet) = self.home.pet.as_mut().filter(|_| minutes > 0) else {
            return;
        };
        let dew = pet.focused(minutes, &local_day(now_ms()));
        self.dirty = true;
        let text = crate::trf!(
            "专注了 {minutes} 分钟，真棒！露珠 +{dew}",
            "{minutes} focused minutes. Well done! Dew +{dew}"
        );
        self.celebrate(text, Motion::Cheer, ctx.input(|i| i.time));
    }

    /// The first look at the pet each day.
    pub(super) fn greet(&mut self, now: i64, time: f64) {
        if self.greeted.is_some_and(|at| time - at < 30.) {
            return;
        }
        self.greeted = Some(time);
        let Some(pet) = &mut self.home.pet else {
            return;
        };
        if let Some((streak, dew)) = pet.check_in(&local_day(now)) {
            self.dirty = true;
            let text = if streak > 1 {
                crate::trf!(
                    "你来啦！连续第 {streak} 天，露珠 +{dew}",
                    "You’re back! Day {streak} in a row, dew +{dew}"
                )
            } else {
                crate::trf!("今天也见面啦！露珠 +{dew}", "Good to see you! Dew +{dew}")
            };
            self.celebrate(text, Motion::Hello, time);
        }
    }

    /// Show a line and a motion, and add any badges that are now due.
    pub(super) fn celebrate(&mut self, text: String, motion: Motion, time: f64) {
        self.stage.play(motion, time);
        self.react = Some((motion, time));
        if !text.is_empty() {
            self.say(text, time);
        }
        self.badges_due(time);
    }

    pub(super) fn badges_due(&mut self, time: f64) {
        let new = self.home.pet.as_mut().map(Pet::award).unwrap_or_default();
        if new.is_empty() {
            return;
        }
        self.dirty = true;
        let names: Vec<_> = new.iter().map(|b| b.text(is_en()).0).collect();
        let names = names.join(tr("、", ", "));
        let badge = crate::trf!("获得徽章「{names}」", "New badge: {names}");
        let text = match self.message.take().filter(|m| m.1 > time) {
            Some((text, _)) => format!("{text}\n{badge}"),
            None => badge,
        };
        self.stage.play(Motion::Cheer, time);
        self.react = Some((Motion::Cheer, time));
        self.message_seq = self.message_seq.saturating_add(1);
        self.message = Some((text, time + 6.));
    }

    pub(super) fn wishes(&mut self, ui: &mut Ui, p: &YejianPalette, s: &Pet, now: i64) {
        let day = local_day(now);
        ui.add_space(2.);
        ui.label(
            RichText::new(tr("今天的小愿望", "Today’s wishes"))
                .size(13.)
                .strong()
                .color(p.text_primary),
        );
        for (i, wish) in s.wishes(&day).into_iter().enumerate() {
            let (done, goal) = (s.wish_progress(wish, &day), wish.goal());
            let text = wish_text(wish);
            ui.horizontal(|ui| {
                ui.set_min_height(26.);
                let granted = s.wish_granted(i, &day);
                ui.label(RichText::new(text).size(13.).color(if granted {
                    p.text_muted
                } else {
                    p.text_primary
                }));
                ui.label(
                    RichText::new(format!("{done} / {goal}"))
                        .size(12.)
                        .color(p.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let reward = wish.reward();
                    if granted {
                        ui.label(
                            RichText::new(tr("已领取", "Collected"))
                                .size(12.)
                                .color(p.text_muted),
                        );
                    } else if done >= goal {
                        if glass_ui::chip(ui, None, tr("领取", "Collect"), true, p, 26.).clicked()
                        {
                            self.collect(i, now, ui.input(|i| i.time));
                        }
                    } else {
                        dew_tag(ui, p, &format!("+{reward}"));
                    }
                });
            });
        }
    }

    /// Collect a wish that has come true.
    pub(crate) fn collect(&mut self, wish: usize, now: i64, time: f64) {
        let Some(pet) = &mut self.home.pet else {
            return;
        };
        let dew = pet.grant(wish, &local_day(now));
        if dew > 0 {
            let text = crate::trf!("愿望成真！露珠 +{dew}", "Wish granted! Dew +{dew}");
            self.celebrate(text, Motion::Dance, time);
        }
    }

    /// Canvas and keyboard/DOM controls must use the same two-step purchase.
    pub(crate) fn select_outfit(&mut self, outfit: Outfit, time: f64) {
        let Some(pet) = &self.home.pet else { return };
        if outfit.price() > 0 && !pet.can_wear(outfit) && pet.level() >= outfit.unlock_at() {
            self.preview_item = Some(PreviewItem::Outfit(outfit));
        } else {
            self.preview_item = None;
            self.wear(outfit, time);
        }
    }

    pub(crate) fn select_decor(&mut self, decor: Decor, time: f64) {
        let Some(pet) = &self.home.pet else { return };
        if pet.life.decor.contains(&decor) {
            self.preview_item = None;
            self.decorate(decor, time);
        } else {
            self.preview_item = Some(PreviewItem::Decor(decor));
        }
    }

    #[allow(dead_code)] // Used by the browser's semantic controls.
    pub(crate) fn purchase_preview(&self) -> Option<(&'static str, u32, u32)> {
        let item = self.preview_item?;
        Some((item.name(), item.price(), self.home.pet.as_ref()?.life.dew))
    }

    pub(crate) fn cancel_preview(&mut self) {
        self.preview_item = None;
    }

    pub(crate) fn confirm_preview(&mut self, time: f64) {
        let Some(item) = self.preview_item else { return };
        let Some(pet) = &self.home.pet else { return };
        if pet.life.dew < item.price() || item.is_owned(pet) {
            return;
        }
        self.preview_item = None;
        match item {
            PreviewItem::Outfit(outfit) => self.wear(outfit, time),
            PreviewItem::Decor(decor) => self.decorate(decor, time),
        }
    }

    /// Put something on, buying it first if needed.
    pub(crate) fn wear(&mut self, outfit: Outfit, time: f64) {
        let name = outfit.name(is_en());
        let Some(pet) = &mut self.home.pet else {
            return;
        };
        if pet.level() < outfit.unlock_at() {
            let level = outfit.unlock_at();
            self.say(
                crate::trf!(
                    "亲密度到 Lv. {level} 就能戴上{name}。",
                    "{name} unlocks at level {level}."
                ),
                time,
            );
            return;
        }
        let new = !pet.can_wear(outfit);
        match pet.buy_outfit(outfit) {
            Ok(()) => {
                pet.wear(outfit);
                let motion = if new { Motion::Cheer } else { Motion::Hello };
                let text = if new {
                    crate::trf!("买到{name}啦，好看吗？", "{name}! How do I look?")
                } else {
                    String::new()
                };
                self.celebrate(text, motion, time);
            }
            Err(reason) => self.refuse(reason, time),
        }
    }

    /// Buy a decoration, or put an owned one out or away.
    pub(crate) fn decorate(&mut self, decor: Decor, time: f64) {
        let Some(pet) = &mut self.home.pet else {
            return;
        };
        if pet.life.decor.contains(&decor) {
            if !pet.life.stored.remove(&decor) {
                pet.life.stored.insert(decor);
            }
            return;
        }
        match pet.buy_decor(decor) {
            Ok(()) => {
                let name = decor.name(is_en());
                let text = crate::trf!("{name}摆好啦！", "{name} is in the garden!");
                self.celebrate(text, Motion::Cheer, time);
            }
            Err(reason) => self.refuse(reason, time),
        }
    }

    /// Return a frame-local `Pet` for the 3D stage with any active preview overlaid.
    pub(super) fn stage_pet(&self, s: &Pet) -> Pet {
        let mut stage = s.clone();
        match self.preview_item {
            Some(PreviewItem::Outfit(outfit)) => {
                stage.acc = outfit;
            }
            Some(PreviewItem::Decor(decor)) => {
                stage.life.decor.insert(decor);
                stage.life.stored.remove(&decor);
            }
            None => {}
        }
        stage
    }

    fn purchase_bar(&mut self, ui: &mut Ui, p: &YejianPalette, s: &Pet, item: PreviewItem) {
        let name = item.name();
        let price = item.price();
        let dew = s.life.dew;
        let can_afford = dew >= price;
        let frame = egui::Frame::new()
            .fill(p.badge_bg)
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .stroke(egui::Stroke::new(1., p.accent.gamma_multiply(0.4)));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(crate::trf!("预览：{name}", "Preview: {name}"))
                        .size(13.)
                        .strong()
                        .color(p.text_primary),
                );
                dew_tag(ui, p, &price.to_string());
            });
            let balance_text = if can_afford {
                let after = dew - price;
                crate::trf!(
                    "当前 {dew} 露珠 · 购买后剩余 {after} 露珠",
                    "Balance: {dew} dew · {after} dew left after purchase"
                )
            } else {
                let need = price - dew;
                crate::trf!(
                    "当前 {dew} 露珠 · 还差 {need} 露珠",
                    "Balance: {dew} dew · Need {need} more dew"
                )
            };
            ui.add(
                egui::Label::new(
                    RichText::new(balance_text)
                        .size(12.)
                        .color(if can_afford {
                            p.text_secondary
                        } else {
                            p.danger
                        }),
                )
                .wrap(),
            );
            let time = ui.input(|i| i.time);
            ui.horizontal_wrapped(|ui| {
                let buy = ui.add_enabled(can_afford, |ui: &mut Ui| {
                    glass_ui::button(ui, tr("购买", "Buy"), can_afford, p)
                });
                if buy.clicked() {
                    self.confirm_preview(time);
                    ui.ctx().request_repaint();
                }
                if glass_ui::button(ui, tr("取消", "Cancel"), false, p).clicked() {
                    self.cancel_preview();
                    ui.ctx().request_repaint();
                }
            });
        });
    }

    pub(super) fn wardrobe(&mut self, ui: &mut Ui, p: &YejianPalette, s: &Pet) {
        if let Some(item @ PreviewItem::Outfit(_)) = self.preview_item {
            self.purchase_bar(ui, p, s, item);
        }
        let t = self.clock(ui);
        let previewed_outfit = match self.preview_item {
            Some(PreviewItem::Outfit(o)) => Some(o),
            _ => None,
        };
        let picked = cells(ui, Outfit::ALL.len(), |ui, i, size| {
            let outfit = Outfit::ALL[i];
            let name = outfit.name(is_en());
            let level = outfit.unlock_at();
            let tag = if s.acc == outfit {
                Tag::Now(tr("戴着", "On"))
            } else if s.can_wear(outfit) {
                Tag::Free(tr("换上", "Wear"))
            } else if outfit.price() > 0 {
                Tag::Price(outfit.price(), s.life.dew >= outfit.price())
            } else {
                Tag::Locked(format!("Lv. {level}"))
            };
            cell(
                ui,
                p,
                size,
                name,
                tag,
                previewed_outfit == Some(outfit),
                |painter, rect| {
                    decor_or_outfit_plate(painter, rect, p.is_dark);
                    if outfit == Outfit::None {
                        painter.line_segment(
                            [rect.center() - vec2(7., 0.), rect.center() + vec2(7., 0.)],
                            egui::Stroke::new(2., p.text_muted),
                        );
                    }
                    outfit_icon(painter, rect.shrink(5.), outfit, t);
                },
            )
        });
        if let Some(i) = picked {
            self.select_outfit(Outfit::ALL[i], ui.input(|i| i.time));
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn shop(&mut self, ui: &mut Ui, p: &YejianPalette, s: &Pet, now: i64) {
        let t = self.clock(ui);
        ui.label(
            RichText::new(tr(
                "读书、专注和玩游戏都能攒露珠，用来布置花园。",
                "Reading, focusing and games bring dew for the garden.",
            ))
            .size(12.5)
            .color(p.text_secondary),
        );
        if let Some(item @ PreviewItem::Decor(_)) = self.preview_item {
            self.purchase_bar(ui, p, s, item);
        }
        let previewed_decor = match self.preview_item {
            Some(PreviewItem::Decor(d)) => Some(d),
            _ => None,
        };
        let picked = cells(ui, Decor::ALL.len(), |ui, i, size| {
            let decor = Decor::ALL[i];
            let tag = if s.life.shows(decor) {
                Tag::Now(tr("已摆放", "Placed"))
            } else if s.life.decor.contains(&decor) {
                Tag::Free(tr("摆上", "Place"))
            } else {
                Tag::Price(decor.price(), s.life.dew >= decor.price())
            };
            cell(
                ui,
                p,
                size,
                decor.name(is_en()),
                tag,
                previewed_decor == Some(decor),
                |painter, rect| {
                    decor_or_outfit_plate(painter, rect, p.is_dark);
                    scene::decor_icon(painter, rect.shrink(5.), decor, now, t);
                },
            )
        });
        if let Some(i) = picked {
            self.select_decor(Decor::ALL[i], ui.input(|i| i.time));
            ui.ctx().request_repaint();
        }
    }

    fn refuse(&mut self, reason: Refusal, time: f64) {
        self.stage.play(Motion::Refuse, time);
        self.say(lines::why(reason).to_owned(), time);
    }

    fn clock(&self, ui: &Ui) -> f32 {
        if self.home.reduce_motion {
            0.
        } else {
            (ui.input(|i| i.time) % 3600.) as f32
        }
    }

    pub(super) fn badges(&mut self, ui: &mut Ui, p: &YejianPalette, s: &Pet) {
        let l = &s.life;
        let (pages, books) = (l.pages, l.books);
        let (hours, streak) = (f64::from(l.focus_minutes) / 60., l.streak);
        ui.add(
            egui::Label::new(
                RichText::new(crate::trf!(
                    "读了 {pages} 页 · 读完 {books} 份 · 专注 {hours:.1} 小时 · 连续 {streak} 天",
                    "{pages} pages · {books} finished · {hours:.1} h focused · {streak}-day streak"
                ))
                .size(12.5)
                .color(p.text_secondary),
            )
            .wrap(),
        );
        let en = is_en();
        for (i, badge) in Badge::ALL.into_iter().enumerate() {
            let (name, need) = badge.text(en);
            let (now, goal) = s.badge_progress(badge);
            let own = l.badges.contains(&badge);
            let status = if own {
                tr("已获得", "Earned").to_owned()
            } else {
                format!("{now} / {goal}")
            };
            let fill = if own {
                p.accent.gamma_multiply(0.13)
            } else {
                p.badge_bg
            };
            let inner = egui::Frame::new()
                .fill(fill)
                .corner_radius(12)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.;
                        let (medal_rect, _) =
                            ui.allocate_exact_size(vec2(38., 38.), Sense::hover());
                        if ui.is_rect_visible(medal_rect) {
                            medal(&ui.painter_at(medal_rect), medal_rect, badge, own, p);
                        }
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 2.;
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(name)
                                        .size(13.)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(&status)
                                                .size(12.)
                                                .strong()
                                                .color(if own { p.accent } else { p.text_muted }),
                                        );
                                    },
                                );
                            });
                            ui.add(
                                egui::Label::new(
                                    RichText::new(need).size(12.).color(p.text_secondary),
                                )
                                .wrap(),
                            );
                        });
                    });
                });
            let rect = inner.response.rect;
            let r = ui.interact(
                rect,
                ui.scope_id().with(("pet-badge-card", i)),
                Sense::focusable_noninteractive(),
            );
            r.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Label,
                    true,
                    badge_label(s, badge, en),
                )
            });
            glass_ui::focus_ring(ui, &r, rect, 12., p);
        }
    }
}

pub(crate) fn badge_label(pet: &Pet, badge: Badge, en: bool) -> String {
    let (name, need) = badge.text(en);
    if pet.life.badges.contains(&badge) {
        if en {
            format!("{name}, {need}, Earned")
        } else {
            format!("{name}，{need}，已获得")
        }
    } else {
        let (now, goal) = pet.badge_progress(badge);
        if en {
            format!("{name}, {need}, {now} / {goal}")
        } else {
            format!("{name}，{need}，{now} / {goal}")
        }
    }
}

pub(crate) fn wish_text(wish: Wish) -> String {
    match wish {
        Wish::Read(n) => crate::trf!("读 {n} 页", "Read {n} pages"),
        Wish::Focus(n) => crate::trf!("专注 {n} 分钟", "Focus for {n} minutes"),
        Wish::Pat(n) => crate::trf!("摸摸 {n} 次", "Pat {n} times"),
        Wish::Feed(n) => crate::trf!("喂食 {n} 次", "Feed {n} times"),
        Wish::Games(n) => crate::trf!("一起玩 {n} 次", "Play {n} times"),
    }
}

fn medal(p: &egui::Painter, rect: Rect, badge: Badge, own: bool, palette: &YejianPalette) {
    let mark = match badge {
        Badge::FirstPage => tr("翻", "1p"),
        Badge::HundredPages => tr("百", "100"),
        Badge::ThousandPages => tr("千", "1k"),
        Badge::FirstBook => tr("卷", "End"),
        Badge::TenBooks => tr("架", "×10"),
        Badge::FocusHour => tr("静", "1h"),
        Badge::FocusDay => tr("定", "24h"),
        Badge::Week => tr("七", "7d"),
        Badge::Month => tr("月", "30d"),
        Badge::Friend => tr("知", "Lv5"),
        Badge::Gardener => tr("园", "×5"),
        Badge::DewCatcher => tr("露", "30"),
        Badge::SharpMemory => tr("记", "14"),
        Badge::Playmate => tr("伴", "×20"),
        Badge::Stylist => tr("衣", "×4"),
        Badge::Gourmet => tr("食", "×50"),
    };
    let r = rect.width().min(rect.height()) * 0.46;
    let hex = |k: f32| {
        (0..6)
            .map(|i| {
                let a = std::f32::consts::PI * (i as f32 / 3. + 1. / 6.);
                rect.center() + Vec2::angled(a) * r * k
            })
            .collect::<Vec<_>>()
    };
    let (fill, line, ink) = if own {
        (color(0xd9a53c), color(0xf6dc97), color(0x2b1d06))
    } else {
        (palette.divider, palette.divider, palette.text_muted)
    };
    p.add(egui::Shape::convex_polygon(
        hex(1.),
        fill,
        egui::Stroke::NONE,
    ));
    p.add(egui::Shape::closed_line(
        hex(0.82),
        egui::Stroke::new(1.3, line),
    ));
    let size = if mark.is_ascii() || mark.starts_with('×') {
        r * 0.62
    } else {
        r * 1.02
    };
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        mark,
        kai(size),
        ink,
    );
}

/// The line under an item's name.
enum Tag<'a> {
    Now(&'a str),
    Free(&'a str),
    Locked(String),
    Price(u32, bool),
}

/// A grid that fits three to five square-ish cells in a row. Returns the one clicked.
fn cells(
    ui: &mut Ui,
    count: usize,
    mut draw: impl FnMut(&mut Ui, usize, Vec2) -> egui::Response,
) -> Option<usize> {
    const GAP: f32 = 7.;
    let room = ui.available_width();
    let columns = ((room / 84.) as usize).clamp(2, 5);
    let size = vec2(
        ((room - GAP * (columns - 1) as f32) / columns as f32).floor(),
        92.,
    );
    let mut picked = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(GAP);
        for row in 0..count.div_ceil(columns) {
            ui.horizontal(|ui| {
                for i in row * columns..count.min((row + 1) * columns) {
                    if draw(ui, i, size).clicked() {
                        picked = Some(i);
                    }
                }
            });
        }
    });
    picked
}

fn cell(
    ui: &mut Ui,
    p: &YejianPalette,
    size: Vec2,
    name: &str,
    tag: Tag,
    previewed: bool,
    draw: impl FnOnce(&egui::Painter, Rect),
) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    let current = matches!(tag, Tag::Now(_));
    let note = match &tag {
        Tag::Now(s) | Tag::Free(s) => (*s).to_owned(),
        Tag::Locked(s) => s.clone(),
        Tag::Price(n, _) => n.to_string(),
    };
    r.widget_info(|| {
        let price = if matches!(tag, Tag::Price(..)) {
            tr(" 露珠", " dew")
        } else {
            ""
        };
        let preview_note = if previewed {
            tr("，预览中", ", previewing")
        } else {
            ""
        };
        egui::WidgetInfo::selected(
            egui::Role::Button,
            true,
            current || previewed,
            format!("{name}, {note}{price}{preview_note}"),
        )
    });
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(
            rect,
            12.,
            if current {
                p.accent.gamma_multiply(0.13)
            } else if previewed {
                p.accent.gamma_multiply(0.10)
            } else if r.hovered() {
                p.card_hover
            } else {
                p.badge_bg
            },
        );
        if previewed {
            painter.rect_stroke(
                rect,
                12.,
                egui::Stroke::new(1.5, p.accent),
                egui::StrokeKind::Inside,
            );
        }
        let picture = Rect::from_center_size(
            pos2(rect.center().x, rect.top() + 29.),
            vec2((size.x - 14.).min(74.), 46.),
        );
        draw(&painter, picture);
        let small = egui::FontId::proportional(12.);
        let label = painter.layout(
            name.to_owned(),
            small.clone(),
            p.text_primary,
            f32::INFINITY,
        );
        // Long English names shrink to the cell instead of running out of it.
        let label = if label.size().x > size.x - 6. {
            let fit = 12. * (size.x - 6.) / label.size().x;
            painter.layout(
                name.to_owned(),
                egui::FontId::proportional(fit.max(8.5)),
                p.text_primary,
                f32::INFINITY,
            )
        } else {
            label
        };
        painter.galley(
            pos2(rect.center().x - label.size().x * 0.5, rect.top() + 55.),
            label,
            p.text_primary,
        );
        let tint = match tag {
            Tag::Now(_) => p.accent,
            Tag::Free(_) => p.text_secondary,
            Tag::Locked(_) | Tag::Price(_, false) => p.text_muted,
            Tag::Price(_, true) => p.accent_warm,
        };
        let galley = painter.layout_no_wrap(note, small, tint);
        let drop = if matches!(tag, Tag::Price(..)) {
            12.
        } else {
            0.
        };
        let left = rect.center().x - (galley.size().x + drop) * 0.5;
        if drop > 0. {
            drop_icon(&painter, pos2(left + 4., rect.top() + 79.5), 5.);
        }
        painter.galley(pos2(left + drop, rect.top() + 72.), galley, tint);
        glass_ui::focus_ring(ui, &r, rect, 12., p);
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A drop and a number.
pub(super) fn dew_tag(ui: &mut Ui, p: &YejianPalette, text: &str) {
    let font = egui::FontId::proportional(13.);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, p.text_primary);
    let (rect, r) = ui.allocate_exact_size(vec2(galley.size().x + 15., 20.), Sense::hover());
    r.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Label,
            true,
            crate::trf!("{text} 露珠", "{text} dew"),
        )
    });
    drop_icon(ui.painter(), rect.left_center() + vec2(5., 0.), 6.);
    ui.painter().galley(
        pos2(rect.left() + 15., rect.center().y - galley.size().y * 0.5),
        galley,
        p.text_primary,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_a_page_again_on_a_new_day_requires_a_fresh_dwell() {
        let mut track = Track::default();
        let now = 1_797_984_000_000;
        let page = OpenPages {
            key: 12,
            first: 1,
            last: 1,
            total: 6,
        };
        track.check_day(now);
        track.at = Some((page, 10.));
        track.read.insert((page.key, 1));
        track.check_day(now + 1000);
        assert!(track.at.is_some() && !track.read.is_empty());
        track.check_day(now + 86_400_000);
        assert!(track.at.is_none() && track.read.is_empty());
    }
}
