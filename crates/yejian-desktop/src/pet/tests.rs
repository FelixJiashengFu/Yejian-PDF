use super::*;
use egui::{Event, Pos2, RawInput, Shape};

struct TestGarden {
    ctx: egui::Context,
    garden: Garden,
    screen: Rect,
    time: f64,
    saves: usize,
}

impl TestGarden {
    fn new(w: f32, h: f32) -> Self {
        let ctx = egui::Context::default();
        crate::style::configure_fonts_and_base_style(&ctx);
        let mut garden = Garden::default();
        garden.visit();
        Self {
            ctx,
            garden,
            screen: Rect::from_min_size(Pos2::ZERO, vec2(w, h)),
            time: 0.,
            saves: 0,
        }
    }
    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.time += 0.04;
        let raw = RawInput {
            screen_rect: Some(self.screen),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(raw, |ui| {
            if self.garden.show(
                ui.ctx(),
                &YejianPalette::for_polarity(false),
                self.screen,
                true,
            ) {
                self.saves += 1;
            }
        });
        out.textures_delta.clear();
        out
    }
    fn click(&mut self, zh: &str, en: &str) {
        // Wait for the modal's sizing pass before hit testing its actual painted labels.
        for _ in 0..3 {
            self.frame(vec![]);
        }
        let out = self.frame(vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(t) if [zh, en].contains(&t.galley.text()) => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing action {en} (garden open: {})", self.garden.open));
        assert!(
            self.screen.contains(pos),
            "{en} is outside the screen at {pos:?}"
        );
        self.click_at(pos);
    }

    fn click_at(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
    }
}

#[test]
fn adopt_care_and_confirm_reset_in_real_panel() {
    let mut test = TestGarden::new(1024., 760.);
    test.click("领养", "Adopt");
    assert!(test.garden.home.pet.is_some());
    test.click("摸摸", "Pat");
    test.click("喂食", "Feed");
    test.click("水分子果冻", "Water jelly");
    test.click("玩耍", "Play");
    let s = test.garden.home.pet.as_ref().unwrap();
    assert_eq!(
        (s.count.pet, s.count.feed, s.count.play, s.xp),
        (1, 1, 1, 8)
    );
    test.click("睡觉", "Sleep");
    assert!(test.garden.home.pet.as_ref().unwrap().asleep);
    test.click("叫醒", "Wake");
    assert!(!test.garden.home.pet.as_ref().unwrap().asleep);
    test.click("设置", "Settings");
    test.click("重新领养", "Start over");
    assert!(test.garden.home.pet.is_some());
    test.click("取消", "Cancel");
    assert!(test.garden.home.pet.is_some());
    test.click("重新领养", "Start over");
    test.click("确认重新领养", "Start over");
    assert!(test.garden.home.pet.is_none());
}

#[test]
fn narrow_garden_fits_and_escape_closes_it() {
    let mut test = TestGarden::new(360., 740.);
    test.click("领养", "Adopt");
    test.click("装扮", "Dress up");
    assert_eq!(test.garden.tab, 1);
    // Disabled accessory chips must wrap inside the same narrow modal.
    test.screen.max.x = 320.;
    for _ in 0..4 {
        test.frame(vec![]);
    }
    let rect = test
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("yejian-garden")))
        .unwrap();
    assert!(
        test.screen.contains_rect(rect),
        "garden was clipped: {rect:?}"
    );
    test.frame(vec![Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert!(!test.garden.open);
}

#[test]
fn every_portrait_and_model_is_bundled() {
    for kind in Kind::ALL {
        let (_, portrait, model) = assets(kind);
        assert!(image::load_from_memory(portrait).is_ok());
        assert_eq!(&model[..4], b"glTF");
        assert_eq!(
            u32::from_le_bytes(model[8..12].try_into().unwrap()) as usize,
            model.len()
        );
    }
}

#[test]
fn buddy_can_visit_hide_and_resume_without_losing_progress() {
    let mut test = TestGarden::new(1024., 760.);
    test.click("领养", "Adopt");
    test.garden.open = false;
    let pet = test.garden.home.pet.clone();
    let open_bubble = |test: &mut TestGarden| {
        for _ in 0..4 {
            test.frame(vec![]);
        }
        let rect = test
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("yejian-buddy")))
            .unwrap();
        test.click_at(rect.center());
        assert!(test.garden.bubble);
    };
    open_bubble(&mut test);
    test.click("去小窝", "Visit");
    assert!(test.garden.open);
    test.garden.open = false;
    open_bubble(&mut test);
    test.click("今天先收起", "Hide for today");
    assert_eq!(test.garden.home.hidden_on, Some(local_day(now_ms())));
    test.garden = Garden::new(test.garden.home.clone());
    test.garden.visit();
    test.click("设置", "Settings");
    test.click("恢复今天的陪读", "Show buddy again today");
    assert_eq!(test.garden.home.hidden_on, None);
    assert_eq!(test.garden.home.pet, pet);
}

#[test]
fn choosing_an_outfit_obeys_bond_thresholds() {
    let mut test = TestGarden::new(1024., 760.);
    test.click("领养", "Adopt");
    test.click("装扮", "Dress up");
    test.click("护目镜  Lv.2", "Goggles  Lv.2");
    assert_eq!(test.garden.home.pet.as_ref().unwrap().acc, Outfit::None);
    test.garden.home.pet.as_mut().unwrap().xp = 20;
    test.click("护目镜", "Goggles");
    assert_eq!(test.garden.home.pet.as_ref().unwrap().acc, Outfit::Goggles);
}

impl TestGarden {
    fn with_buddy() -> Self {
        let mut t = Self::new(1024., 760.);
        t.garden.adopt(Kind::Astra, now_ms(), t.time);
        t.garden.open = false;
        t
    }
    fn buddy_rect(&mut self) -> Rect {
        for _ in 0..3 {
            self.frame(vec![]);
        }
        self.ctx
            .memory(|m| m.area_rect(egui::Id::unique("yejian-buddy")))
            .unwrap()
    }
    fn drag(&mut self, from: Pos2, to: Pos2) {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(from)]);
        self.frame(vec![button(from, true)]);
        self.frame(vec![Event::PointerMoved(from.lerp(to, 0.3))]);
        self.frame(vec![Event::PointerMoved(to)]);
        assert!(!self.garden.bubble);
        self.frame(vec![button(to, false)]);
    }
}

#[test]
fn drag_preserves_grab_offset_and_only_saves_on_release() {
    let mut t = TestGarden::with_buddy();
    let first = t.buddy_rect();
    let grip = vec2(14., -10.);
    let target = pos2(390., 365.);
    t.drag(first.center() + grip, target + grip);
    assert!(t.buddy_rect().center().distance(target) < 1.5);
    assert!(!t.garden.bubble);
    assert_eq!(t.saves, 1);
    let pet = t.garden.home.pet.clone();
    let layout = t.garden.home.buddy;
    t.garden = Garden::new(t.garden.home.clone());
    t.screen.max = pos2(360., 670.);
    let next = t.buddy_rect();
    assert!(t.screen.contains_rect(next));
    assert_eq!(t.garden.home.buddy, layout);
    t.drag(next.center(), pos2(-110., -150.));
    let moved = t.buddy_rect();
    assert!(t.screen.contains_rect(moved));
    assert!(moved.top() >= 55.);
    assert_eq!(t.garden.home.pet, pet);
    t.click_at(moved.center());
    t.click("恢复默认位置和大小", "Reset position and size");
    assert_eq!(t.garden.home.buddy, Default::default());
}

#[test]
fn wheel_and_zoom_only_resize_the_hovered_pet() {
    let mut t = TestGarden::with_buddy();
    let first = t.buddy_rect();
    let at = first.center();
    t.frame(vec![Event::PointerMoved(at), Event::Zoom(2.)]);
    assert_eq!(t.garden.home.buddy.scale, 2.);
    let big = t.buddy_rect();
    assert!(big.contains(at));
    assert_eq!(big.width(), 120.);
    t.frame(vec![
        Event::PointerMoved(big.center()),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0., -100.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    for _ in 0..24 {
        t.frame(vec![]);
    }
    let after = t.garden.home.buddy;
    assert!(after.scale < 2. && after.scale > 0.6);
    t.frame(vec![Event::PointerMoved(pos2(140., 100.)), Event::Zoom(3.)]);
    assert_eq!(after, t.garden.home.buddy);
    assert!(!t.garden.bubble);
}
