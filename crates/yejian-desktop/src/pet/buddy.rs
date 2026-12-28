//! The floating companion shares the reader's logical coordinate system.
//! Only the normalized resting place and size go into the pet save.
use super::stage::{Pose, paint_pet, running};
use super::*;
use egui::{Align2, Context, Id, Order, Pos2};
use yejian_core::pet::BuddyLayout;

const ICON: &str = "yejian-buddy";
const BUBBLE: &str = "yejian-pet-bubble";
const SIDE: f32 = 60.;
const NUDGE_STEP: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BubbleSide {
    Above,
    Below,
    Left,
    Right,
}

#[derive(Default)]
pub(super) struct MotionState {
    grab: Option<Vec2>,
    pinch: bool,
    save_at: Option<f64>,
    bubble_side: Option<BubbleSide>,
    icon_id: Option<Id>,
    /// When the reader last did anything. The companion dozes off after a while.
    awake: f64,
    /// Bounded animation window `(start, end)` in egui `time` seconds.
    anim_window: Option<(f64, f64)>,
    /// Last observed pet mood so mood transitions wake the companion.
    last_mood: Option<Mood>,
    /// Tracks whether the Pet Garden modal was open on the previous frame.
    was_garden_open: bool,
    /// Tracks bubble open/closed transitions (including Escape dismissal).
    was_bubble: bool,
}

/// Seconds without input before the companion takes a nap.
const DOZE: f64 = 240.;
/// Bounded duration of the reading buddy's gentle bobbing window after events.
pub(super) const ANIMATE_WINDOW: f64 = 3.0;
/// Repaint interval while the reading buddy is actively bobbing.
pub(super) const ANIMATE_INTERVAL: Duration = Duration::from_millis(100);

/// Smooth cosine ease-out envelope from `1.0` down to `0.0` across `ANIMATE_WINDOW`.
pub(super) fn bob_envelope(elapsed: f64) -> f32 {
    if elapsed < 0.0 || elapsed >= ANIMATE_WINDOW {
        return 0.0;
    }
    let progress = (elapsed / ANIMATE_WINDOW) as f32;
    0.5 * (1.0 + (std::f32::consts::PI * progress).cos())
}

/// Vertical bobbing offset in logical pixels, easing cleanly to `0.0` at rest.
pub(super) fn buddy_bob_dy(elapsed: f64) -> f32 {
    let env = bob_envelope(elapsed);
    if env == 0.0 {
        return 0.0;
    }
    (elapsed as f32 * 2.2).sin() * 2.0 * env
}

fn hit(ctx: &Context, pos: Pos2, id: &'static str) -> bool {
    ctx.layer_id_at(pos) == Some(egui::LayerId::new(Order::Foreground, Id::unique(id)))
}

/// The reader reads raw zoom before drawing overlays. Lock each two-finger
/// gesture to its original target even if the midpoint later leaves the icon.
pub(crate) fn owns_zoom(ctx: &Context) -> bool {
    let (multi, pointer) = ctx.input(|i| (i.multi_touch(), i.pointer.hover_pos()));
    if let Some(t) = multi {
        let key = Id::unique("yejian-buddy-pinch");
        if let Some((start, owned)) = ctx.data(|d| d.get_temp::<(f64, bool)>(key))
            && start == t.start_time
        {
            return owned;
        }
        let owned = hit(ctx, t.start_pos, ICON) || hit(ctx, t.center_pos, ICON);
        ctx.data_mut(|d| d.insert_temp(key, (t.start_time, owned)));
        return owned;
    }
    pointer.is_some_and(|pos| hit(ctx, pos, ICON) || hit(ctx, pos, BUBBLE))
}

/// Forward unmodified wheel scroll over the foreground buddy icon to the
/// underlying PDF viewport `ScrollArea`, which otherwise ignores wheel events
/// when the pointer is over a foreground `Area`.
pub(crate) fn scroll_passthrough(ctx: &Context, viewport: Rect) -> Vec2 {
    let pos = ctx.input(|i| {
        if i.multi_touch().is_some() || i.zoom_delta() != 1. {
            return None;
        }
        i.pointer.hover_pos()
    });
    if !pos.is_some_and(|p| viewport.contains(p) && hit(ctx, p, ICON)) {
        return Vec2::ZERO;
    }
    ctx.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta))
}

fn icon_rect(bounds: Rect, layout: BuddyLayout) -> Rect {
    let size = Vec2::splat((SIDE * layout.scale).min(bounds.width().min(bounds.height())));
    Rect::from_min_size(
        bounds.min + vec2(layout.x, layout.y) * (bounds.size() - size),
        size,
    )
}

fn move_to(bounds: Rect, layout: &mut BuddyLayout, min: Pos2) {
    let travel = bounds.size() - icon_rect(bounds, *layout).size();
    let relative = (min - bounds.min) / travel.max(Vec2::splat(1.));
    if travel.x > 0. {
        layout.x = relative.x.clamp(0., 1.);
    }
    if travel.y > 0. {
        layout.y = relative.y.clamp(0., 1.);
    }
}

const BUBBLE_GAP: f32 = 6.;

/// On a compact screen a large, centered buddy can leave no room on any
/// side. Fit just the on-screen portrait for the duration of the popover;
/// closing it restores the exact position and scale saved by the reader.
fn fit_beside_bubble(icon: Rect, screen: Rect, bounds: Rect, bubble: Vec2) -> Rect {
    let gap = BUBBLE_GAP + 2.;
    if icon.top() - screen.top() >= bubble.y + gap
        || screen.bottom() - icon.bottom() >= bubble.y + gap
        || icon.left() - screen.left() >= bubble.x + gap
        || screen.right() - icon.right() >= bubble.x + gap
    {
        return icon;
    }
    let mut room = bounds;
    if icon.center().y < screen.center().y {
        room.max.y = room.bottom().min(screen.bottom() - bubble.y - gap);
    } else {
        room.min.y = room.top().max(screen.top() + bubble.y + gap);
    }
    let side = room.height().min(icon.height()).max(1.);
    let left = (icon.center().x - side / 2.).clamp(screen.left(), (screen.right() - side).max(screen.left()));
    let top = icon.top().clamp(room.top(), (room.bottom() - side).max(room.top()));
    Rect::from_min_size(pos2(left, top), Vec2::splat(side))
}

fn place_bubble(
    icon: Rect,
    screen: Rect,
    bubble_size: Vec2,
    current: Option<BubbleSide>,
) -> (BubbleSide, Align2, Pos2) {
    let space_above = icon.top() - screen.top() - BUBBLE_GAP;
    let space_below = screen.bottom() - icon.bottom() - BUBBLE_GAP;
    let space_left = icon.left() - screen.left() - BUBBLE_GAP;
    let space_right = screen.right() - icon.right() - BUBBLE_GAP;

    let fits = |side: BubbleSide| match side {
        BubbleSide::Above => space_above >= bubble_size.y,
        BubbleSide::Below => space_below >= bubble_size.y,
        BubbleSide::Left => space_left >= bubble_size.x,
        BubbleSide::Right => space_right >= bubble_size.x,
    };

    let side = if let Some(side) = current
        && fits(side)
    {
        side
    } else {
        let vertical = if icon.center().y > screen.center().y {
            [BubbleSide::Above, BubbleSide::Below]
        } else {
            [BubbleSide::Below, BubbleSide::Above]
        };
        let horizontal = if icon.center().x > screen.center().x {
            [BubbleSide::Left, BubbleSide::Right]
        } else {
            [BubbleSide::Right, BubbleSide::Left]
        };
        vertical
            .into_iter()
            .chain(horizontal)
            .find(|&s| fits(s))
            .unwrap_or_else(|| {
                [
                    (BubbleSide::Above, space_above - bubble_size.y),
                    (BubbleSide::Below, space_below - bubble_size.y),
                    (BubbleSide::Left, space_left - bubble_size.x),
                    (BubbleSide::Right, space_right - bubble_size.x),
                ]
                .into_iter()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(vertical[0], |(s, _)| s)
            })
    };

    let (pivot, at) = match side {
        BubbleSide::Above => (
            Align2::CENTER_BOTTOM,
            pos2(icon.center().x, icon.top() - BUBBLE_GAP),
        ),
        BubbleSide::Below => (
            Align2::CENTER_TOP,
            pos2(icon.center().x, icon.bottom() + BUBBLE_GAP),
        ),
        BubbleSide::Left => (
            Align2::RIGHT_CENTER,
            pos2(icon.left() - BUBBLE_GAP, icon.center().y),
        ),
        BubbleSide::Right => (
            Align2::LEFT_CENTER,
            pos2(icon.right() + BUBBLE_GAP, icon.center().y),
        ),
    };
    (side, pivot, at)
}

fn scale_at(bounds: Rect, layout: &mut BuddyLayout, factor: f32, anchor: Pos2) {
    if !factor.is_finite() || factor <= 0. || factor == 1. {
        return;
    }
    let old = icon_rect(bounds, *layout);
    let new_scale = (layout.scale * factor).clamp(BuddyLayout::MIN_SCALE, BuddyLayout::MAX_SCALE);
    if new_scale == layout.scale {
        return;
    }
    let anchor = old.clamp(anchor);
    let fraction = (anchor - old.min) / old.size();
    layout.scale = new_scale;
    let next_min = anchor - fraction * icon_rect(bounds, *layout).size();
    move_to(bounds, layout, next_min);
}

/// One gesture gets one write, including the tail of a smooth wheel gesture.
impl MotionState {
    pub(super) fn wake(&mut self, time: f64) {
        self.anim_window = Some((time, time + ANIMATE_WINDOW));
    }

    pub(super) fn elapsed(&mut self, time: f64) -> Option<f64> {
        let (start, end) = self.anim_window?;
        if time >= end {
            self.anim_window = None;
            return None;
        }
        Some((time - start).max(0.0))
    }

    pub(super) fn is_animating(&self, time: f64) -> bool {
        self.anim_window.is_some_and(|(_, end)| time < end)
    }

    pub(super) fn mark_garden_open(&mut self) {
        self.was_garden_open = true;
    }

    pub(super) fn check_garden_closed(&mut self, time: f64) {
        if self.was_garden_open {
            self.was_garden_open = false;
            self.wake(time);
        }
    }

    pub fn save_due(&mut self, ctx: &Context, changed: bool) -> bool {
        let (time, down, scrolling) = ctx.input(|i| {
            (
                i.time,
                i.pointer.primary_down() || i.any_touches(),
                i.is_scrolling(),
            )
        });
        if changed {
            self.save_at = Some(if scrolling { time + 0.18 } else { time });
            ctx.request_repaint();
        }
        if let Some(deadline) = self.save_at
            && !down
        {
            if time >= deadline {
                self.save_at = None;
                return true;
            }
            ctx.request_repaint_after(Duration::from_secs_f64(deadline - time));
        }
        false
    }
}

impl Garden {
    pub(super) fn clear_buddy_focus_target(&mut self) {
        self.motion.icon_id = None;
    }

    pub(super) fn buddy_has_focus(&self, ctx: &Context) -> bool {
        !self.open
            && !self.home.hide_buddy
            && self.home.pet.is_some()
            && self
                .motion
                .icon_id
                .is_some_and(|id| ctx.memory(|m| m.has_focus(id)))
    }

    #[allow(dead_code)] // Browser controls use the same step as arrow keys.
    pub(crate) fn move_buddy(&mut self, dx: i8, dy: i8) {
        self.nudge_buddy(f32::from(dx) * NUDGE_STEP, f32::from(dy) * NUDGE_STEP);
    }

    pub(crate) fn dock_buddy(&mut self, right: bool, bottom: bool) {
        self.home.buddy.x = if right { 1. } else { 0. };
        self.home.buddy.y = if bottom { 1. } else { 0. };
    }

    fn nudge_buddy(&mut self, dx: f32, dy: f32) {
        let layout = &mut self.home.buddy;
        layout.x = (layout.x + dx).clamp(0., 1.);
        layout.y = (layout.y + dy).clamp(0., 1.);
    }

    pub(super) fn consume_buddy_arrows(&mut self, ctx: &Context) -> bool {
        let mut moved = false;
        for (key, dx, dy) in [
            (egui::Key::ArrowLeft, -NUDGE_STEP, 0.),
            (egui::Key::ArrowRight, NUDGE_STEP, 0.),
            (egui::Key::ArrowUp, 0., -NUDGE_STEP),
            (egui::Key::ArrowDown, 0., NUDGE_STEP),
        ] {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
                self.nudge_buddy(dx, dy);
                self.bubble = false;
                moved = true;
            }
        }
        moved
    }

    pub(super) fn buddy(&mut self, ctx: &Context, p: &YejianPalette, space: Rect) {
        let now = now_ms();
        ctx.request_repaint_after(Duration::from_secs(60));
        if self.home.is_hidden_today(now) {
            self.motion.icon_id = None;
            return;
        }
        let Some(s) = self.home.pet.as_ref().map(|s| s.at(now)) else {
            return;
        };
        let time = ctx.input(|i| i.time);
        // Leave the reader's top toolbar and page navigation accessible.
        let mut bounds = space.shrink(8.);
        bounds.min.y = bounds.min.y.max(ctx.content_rect().top() + 58.);
        bounds.max.y -= 54.;
        let (multi, down, anchor) = ctx.input(|i| {
            (
                i.multi_touch(),
                i.any_touches() || i.pointer.primary_down(),
                i.pointer.hover_pos(),
            )
        });
        let pinching = multi.is_some() && owns_zoom(ctx);
        let layout_before_scale = self.home.buddy;
        let active = pinching || multi.is_none() && anchor.is_some_and(|pos| hit(ctx, pos, ICON));
        let (factor, suppress) = read_zoom_gesture(ctx, &mut self.motion.pinch, active, false);
        if active && let Some(at) = multi.map(|t| t.center_pos).or(anchor) {
            scale_at(bounds, &mut self.home.buddy, factor, at);
        }
        if self.home.buddy != layout_before_scale {
            self.motion.wake(time);
        }
        if ctx.input(|i| !i.events.is_empty()) {
            self.motion.awake = time;
        }
        let mood = s.mood();
        if self.motion.last_mood.is_some_and(|prev| prev != mood) {
            self.motion.wake(time);
        }
        self.motion.last_mood = Some(mood);
        if self.motion.was_bubble != self.bubble {
            self.motion.wake(time);
        }
        let still = self.home.reduce_motion;
        let focused = ctx.input(|i| i.focused);
        let dozing = !still && time - self.motion.awake > DOZE;
        let reaction = running(&mut self.react, time);
        let elapsed = if still {
            None
        } else {
            self.motion.elapsed(time)
        };
        let screen = ctx.content_rect().shrink(8.);
        let max_bubble_h = (screen.height() - 112.).max(88.);
        let bubble_size = if self.bubble {
            let mut size = ctx
                .memory(|m| m.area_rect(Id::unique(BUBBLE)))
                .map(|r| r.size())
                .unwrap_or_else(|| vec2(272_f32.min(screen.width()), 236.));
            size.y = size.y.min(max_bubble_h);
            size
        } else {
            Vec2::ZERO
        };
        let layout = &mut self.home.buddy;
        let mut icon = icon_rect(bounds, *layout);
        if self.bubble {
            icon = fit_beside_bubble(icon, screen, bounds, bubble_size);
        }
        let mut dragging_now = false;
        let response = egui::Area::new(Id::unique(ICON))
            .order(Order::Foreground)
            .fixed_pos(icon.min)
            .constrain(false)
            .movable(false)
            .show(ctx, |ui| {
                ui.set_width(icon.width());
                let (rect, r) = ui.allocate_exact_size(icon.size(), Sense::click_and_drag());
                self.motion.icon_id = Some(r.id);
                let label = format!("{} · {}", s.name, mood_name(mood));
                r.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, self.bubble, &label)
                });
                let mut body = s.clone();
                body.asleep |= dozing;
                let dragging = r.dragged_by(egui::PointerButton::Primary);
                dragging_now = dragging;
                let busy = reaction.is_some();
                let active_motion = !still && focused && (busy || dragging);
                let t = if active_motion {
                    (time % 3600.) as f32
                } else {
                    0.
                };
                let mut pose = Pose::rest(&body, t);
                let mut dy = 0.0_f32;
                if !still && focused {
                    // Turn towards the pointer (driven by PointerMoved events, no timer needed).
                    if !body.asleep
                        && let Some(at) = ctx.input(|i| i.pointer.hover_pos())
                    {
                        pose.yaw += ((at.x - rect.center().x) / 420.).clamp(-1., 1.) * 0.55;
                    }
                    if dragging {
                        pose.wave = 1.2;
                        pose.jump = 0.8;
                    }
                    if active_motion {
                        ctx.request_repaint_after(Duration::from_millis(33));
                    } else if let Some(e) = elapsed {
                        let env = bob_envelope(e);
                        dy = buddy_bob_dy(e);
                        pose.stretch *= 1. + 0.016 * (e as f32 * 2.3).sin() * env;
                        ctx.request_repaint_after(ANIMATE_INTERVAL);
                    }
                }
                let (scale, foot) = if s.kind == Kind::Astra {
                    (rect.width() / 25., 0.9)
                } else {
                    (rect.height() / 19.5, 0.93)
                };
                let ground = pos2(rect.center().x, rect.top() + rect.height() * foot + dy);
                paint_pet(
                    ui.painter(),
                    ground,
                    scale,
                    &body,
                    pose,
                    reaction.filter(|_| !still),
                    t,
                );
                if matches!(mood, Mood::Hungry | Mood::Tired | Mood::Sad) {
                    ui.painter().circle(
                        rect.right_top() + vec2(-8., 7.),
                        5.,
                        Color32::from_rgb(223, 141, 52),
                        egui::Stroke::new(1.5, Color32::WHITE),
                    );
                }
                glass_ui::focus_ring(ui, &r, rect, 12., p);
                let cursor = if dragging {
                    egui::CursorIcon::Grabbing
                } else {
                    egui::CursorIcon::Grab
                };
                r.on_hover_cursor(cursor).on_hover_text(format!(
                    "{label}\n{}",
                    tr(
                        "拖动移动 · Ctrl/Cmd+滚轮或双指缩放 · 点击设置",
                        "Drag to move · Ctrl/Cmd+scroll or pinch to resize · Click for options"
                    )
                ))
            })
            .inner;
        if suppress {
            self.motion.grab = None;
            self.bubble = false;
        } else if response.dragged_by(egui::PointerButton::Primary)
            || response.drag_stopped_by(egui::PointerButton::Primary)
        {
            self.bubble = false;
            if let Some(pos) = response.interact_pointer_pos() {
                let grab = *self.motion.grab.get_or_insert_with(|| {
                    ctx.input(|i| i.pointer.press_origin().unwrap_or(icon.center())) - icon.min
                });
                move_to(bounds, layout, pos - grab);
            }
            if response.drag_stopped_by(egui::PointerButton::Primary) {
                self.motion.wake(time);
            }
        } else if response.clicked() {
            self.bubble = !self.bubble;
            self.motion.bubble_side = None;
            self.seed = now as usize;
            self.motion.wake(time);
        }
        if response.has_focus() {
            self.consume_buddy_arrows(ctx);
        }
        if !down {
            self.motion.grab = None;
        }
        if !self.bubble {
            self.motion.bubble_side = None;
            self.motion.was_bubble = false;
            self.speak(ctx, p, icon, time);
            if !still
                && focused
                && !dragging_now
                && reaction.is_none()
                && self.motion.is_animating(time)
            {
                ctx.request_repaint_after(ANIMATE_INTERVAL);
            }
            return;
        }
        let (side, pivot, at) = place_bubble(icon, screen, bubble_size, self.motion.bubble_side);
        self.motion.bubble_side = Some(side);
        let layout_before_bubble = self.home.buddy;
        let bubble = egui::Area::new(Id::unique(BUBBLE))
            .order(Order::Foreground)
            .pivot(pivot)
            .fixed_pos(at)
            .constrain_to(screen)
            .movable(false)
            .show(ctx, |ui| {
                let frame = dialog_frame(p);
                let insets = frame.total_margin().sum();
                frame.show(ui, |ui| {
                    ui.set_width(234_f32.min((screen.width() - insets.x).max(64.)));
                    // Area starts with the previous frame's measured height. Let a
                    // longer greeting grow the popup before deciding it must scroll.
                    ui.set_max_height(max_bubble_h - insets.y);
                    // Keep both actions reachable even on a short screen. Only
                    // the greeting and the size/position controls need to scroll.
                    let footer = glass_ui::BUTTON_HEIGHT + ui.spacing().item_spacing.y;
                    egui::ScrollArea::vertical()
                        .id_salt("buddy-settings")
                        .max_height((ui.available_height() - footer).max(1.))
                        .min_scrolled_height(1.)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!("{} · {}", s.name, mood_name(mood))).strong(),
                            );
                            ui.label(lines::line(&s, self.seed));
                            ui.add_space(3.);
                            self.size_controls(ui, p);
                        });
                    ui.horizontal_wrapped(|ui| {
                        if glass_ui::button(ui, tr("去小窝", "Visit"), true, p).clicked() {
                            self.visit();
                        }
                        if ui.link(tr("今天先收起", "Hide for today")).clicked() {
                            self.hide_buddy_today(now);
                        }
                    });
                });
            });
        if self.home.buddy != layout_before_bubble {
            self.motion.wake(time);
        }
        if ctx.input(|i| i.pointer.any_pressed())
            && let Some(pos) = ctx.pointer_interact_pos()
            && !response.rect.contains(pos)
            && !bubble.response.rect.contains(pos)
        {
            self.bubble = false;
            self.motion.wake(time);
        }
        self.motion.was_bubble = self.bubble;
        if !self.home.is_hidden_today(now)
            && !still
            && focused
            && !dragging_now
            && reaction.is_none()
            && self.motion.is_animating(time)
        {
            ctx.request_repaint_after(ANIMATE_INTERVAL);
        }
    }

    /// A line that floats over the companion for a moment and never takes a click.
    fn speak(&self, ctx: &Context, p: &YejianPalette, icon: Rect, time: f64) {
        let Some((text, until)) = self.message.as_ref().filter(|m| m.1 > time) else {
            return;
        };
        ctx.request_repaint_after(Duration::from_secs_f64(until - time));
        let screen = ctx.content_rect().shrink(8.);
        let above = icon.top() - screen.top() > 90.;
        let (pivot, at) = if above {
            (Align2::CENTER_BOTTOM, icon.center_top() - vec2(0., 4.))
        } else {
            (Align2::CENTER_TOP, icon.center_bottom() + vec2(0., 4.))
        };
        egui::Area::new(Id::unique("yejian-buddy-words"))
            .order(Order::Foreground)
            .pivot(pivot)
            .fixed_pos(at)
            .constrain_to(screen)
            .interactable(false)
            .show(ctx, |ui| {
                dialog_frame(p)
                    .corner_radius(14)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_max_width(230_f32.min(screen.width() - 30.));
                        ui.label(RichText::new(text).size(13.).color(p.text_primary));
                    });
            });
    }

    pub(super) fn size_controls(&mut self, ui: &mut Ui, p: &YejianPalette) {
        let layout = &mut self.home.buddy;
        let mut percent = (layout.scale * 100.).round() as i32;
        let range = (BuddyLayout::MIN_SCALE * 100.) as i32..=(BuddyLayout::MAX_SCALE * 100.) as i32;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.spacing_mut().slider_width = (ui.available_width() - 139.).clamp(36., 176.);
            if glass_ui::icon_button(
                ui,
                IconKind::Minus,
                tr("缩小伙伴", "Shrink buddy"),
                false,
                p,
                26.,
            )
            .clicked()
            {
                percent -= 10;
            }
            let changed = ui
                .add(
                    egui::Slider::new(&mut percent, range.clone())
                        .show_value(false)
                        .text(tr("大小", "Size")),
                )
                .changed();
            if glass_ui::icon_button(
                ui,
                IconKind::Plus,
                tr("放大伙伴", "Enlarge buddy"),
                false,
                p,
                26.,
            )
            .clicked()
            {
                percent += 10;
            }
            percent = percent.clamp(*range.start(), *range.end());
            if changed || percent != (layout.scale * 100.).round() as i32 {
                layout.scale = percent as f32 / 100.;
            }
            ui.label(
                RichText::new(format!("{percent}%"))
                    .color(p.text_secondary)
                    .size(12.),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            for (icon, tip, dx, dy) in [
                (
                    IconKind::ChevronLeft,
                    tr("向左移动伙伴", "Move buddy left"),
                    -NUDGE_STEP,
                    0.,
                ),
                (
                    IconKind::ChevronRight,
                    tr("向右移动伙伴", "Move buddy right"),
                    NUDGE_STEP,
                    0.,
                ),
                (
                    IconKind::ChevronUp,
                    tr("向上移动伙伴", "Move buddy up"),
                    0.,
                    -NUDGE_STEP,
                ),
                (
                    IconKind::ChevronDown,
                    tr("向下移动伙伴", "Move buddy down"),
                    0.,
                    NUDGE_STEP,
                ),
            ] {
                if glass_ui::icon_button(ui, icon, tip, false, p, 24.).clicked() {
                    self.nudge_buddy(dx, dy);
                }
            }
            glass_ui::vdivider(ui, p, 14.);
            for (symbol, label, cx, cy) in [
                ("↖", tr("停靠左上角", "Dock top left"), 0., 0.),
                ("↗", tr("停靠右上角", "Dock top right"), 1., 0.),
                ("↙", tr("停靠左下角", "Dock bottom left"), 0., 1.),
                ("↘", tr("停靠右下角", "Dock bottom right"), 1., 1.),
            ] {
                let active = (self.home.buddy.x - cx).abs() < 0.01
                    && (self.home.buddy.y - cy).abs() < 0.01;
                if glass_ui::chip_labeled(ui, None, symbol, label, active, p, 24.)
                    .on_hover_text(label)
                    .clicked()
                {
                    self.dock_buddy(cx == 1., cy == 1.);
                }
            }
        });
        if ui
            .link(tr("恢复默认位置和大小", "Reset position and size"))
            .clicked()
        {
            self.home.buddy = BuddyLayout::default();
            self.bubble = false;
        }
    }
}
