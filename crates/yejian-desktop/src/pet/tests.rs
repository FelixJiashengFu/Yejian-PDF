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
fn adoption_preview_keeps_one_idle_action_across_repaints() {
    let mut garden = Garden::default();
    garden.visit();
    let start = 1_797_984_000_000;
    garden.seed = start as usize;
    for kind in Kind::ALL {
        garden.pick = kind;
        let mut holding = false;
        let mut changes = 0;
        for frame in 0..=242 {
            let pet = garden.displayed_pet(start + frame * 33);
            assert_eq!(pet.kind, kind);
            let t = frame as f32 * 0.033;
            let mut pose = stage::Pose::rest(&pet, t);
            pose.idle(&pet, t);
            let book = pose.book > 0.02;
            if book {
                assert_eq!((pose.yaw, pose.wave, pose.hail), (0., 0., 0.));
            }
            changes += usize::from(holding != book);
            holding = book;
        }
        assert_eq!(changes, 2, "one lift and one lowering per reading action");
    }
    assert!(garden.home.pet.is_none());
    let adopted = start + 10_000;
    garden.adopt(Kind::Budi, adopted, 10.);
    let pet = garden.displayed_pet(adopted + 1000);
    assert_eq!(pet.born, adopted);
    assert_eq!(pet, garden.home.pet.as_ref().unwrap().at(adopted + 1000));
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
    test.click("护目镜", "Goggles");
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
        self.drag_with(from, to, egui::PointerButton::Primary);
    }
    fn drag_with(&mut self, from: Pos2, to: Pos2, button: egui::PointerButton) {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button,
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
fn non_primary_drags_do_not_move_or_save_the_buddy() {
    let mut t = TestGarden::with_buddy();
    let initial = t.garden.home.buddy;
    for button in [egui::PointerButton::Secondary, egui::PointerButton::Middle] {
        let start = t.buddy_rect().center();
        t.drag_with(start, pos2(300., 400.), button);
        assert_eq!(t.garden.home.buddy, initial);
        assert_eq!(t.saves, 0);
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

    // Unmodified wheel over the buddy must NOT resize the buddy and must pass
    // through to an underlying document ScrollArea.
    let run_with_scroll = |t: &mut TestGarden, events: Vec<Event>| -> f32 {
        t.time += 0.04;
        let raw = RawInput {
            screen_rect: Some(t.screen),
            time: Some(t.time),
            events,
            ..Default::default()
        };
        let mut scroll_y = 0.0_f32;
        let mut out = t.ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let output = egui::ScrollArea::vertical()
                    .id_salt("underlying-pdf-doc")
                    .show(ui, |ui| {
                        let passthrough = buddy_scroll_passthrough(ui.ctx(), t.screen);
                        if passthrough != Vec2::ZERO {
                            ui.scroll_with_delta(passthrough);
                        }
                        ui.allocate_space(vec2(800., 3000.));
                    });
                scroll_y = output.state.clamped_offset().y;
            });
            t.garden.show(
                ui.ctx(),
                &YejianPalette::for_polarity(false),
                t.screen,
                true,
            );
        });
        out.textures_delta.clear();
        scroll_y
    };

    let before_scroll_y = run_with_scroll(&mut t, vec![Event::PointerMoved(big.center())]);
    let mut scroll_y = run_with_scroll(
        &mut t,
        vec![
            Event::PointerMoved(big.center()),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0., -120.),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    for _ in 0..8 {
        scroll_y = run_with_scroll(&mut t, vec![]);
    }
    assert_eq!(
        t.garden.home.buddy.scale, 2.,
        "Unmodified scroll wheel over buddy must not change buddy scale"
    );
    assert!(
        scroll_y > before_scroll_y + 10.,
        "Unmodified scroll wheel over buddy must scroll underlying viewport (before={before_scroll_y}, after={scroll_y})"
    );

    // Ctrl+wheel over the buddy must resize the buddy while buddy_owns_zoom claims zoom.
    let owns = {
        t.frame(vec![Event::PointerMoved(big.center())]);
        buddy_owns_zoom(&t.ctx)
    };
    assert!(owns, "Hovering over buddy must report buddy_owns_zoom");
    t.frame(vec![
        Event::PointerMoved(big.center()),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0., -100.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::CTRL,
        },
    ]);
    for _ in 0..8 {
        t.frame(vec![]);
    }
    let after = t.garden.home.buddy;
    assert!(
        after.scale < 2. && after.scale > 0.6,
        "Ctrl+wheel over buddy must resize buddy, got scale={}",
        after.scale
    );

    // Zoom outside the buddy leaves buddy unchanged.
    t.frame(vec![Event::PointerMoved(pos2(140., 100.)), Event::Zoom(3.)]);
    assert_eq!(after, t.garden.home.buddy);
    assert!(!t.garden.bubble);
}

#[test]
fn narrow_garden_stage_passes_unmodified_scroll_and_zooms_with_modifier() {
    let mut t = TestGarden::new(420., 460.);
    t.garden.adopt(Kind::Budi, now_ms(), t.time);
    for _ in 0..5 {
        t.frame(vec![]);
    }
    let modal_rect = t
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("yejian-garden")))
        .expect("garden modal rect");
    // Hover over the 3D stage near the upper half of the narrow modal.
    let stage_pos = pos2(modal_rect.center().x, modal_rect.top() + 120.);
    let care_tab_y = |t: &mut TestGarden| -> f32 {
        let out = t.frame(vec![]);
        out.shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(text) if ["照料", "Care"].contains(&text.galley.text()) => {
                    Some(text.visual_bounding_rect().center().y)
                }
                _ => None,
            })
            .expect("Care tab label should be painted in narrow modal")
    };

    let zoom_before = t.garden.stage.zoom();
    let y_before = care_tab_y(&mut t);

    t.frame(vec![
        Event::PointerMoved(stage_pos),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0., -140.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    for _ in 0..8 {
        t.frame(vec![]);
    }

    assert_eq!(
        t.garden.stage.zoom(),
        zoom_before,
        "Unmodified scroll over 3D stage must not change stage zoom"
    );
    let y_after = care_tab_y(&mut t);
    assert!(
        y_after < y_before - 10.,
        "Unmodified scroll over 3D stage must scroll garden-body upward (y_before={y_before}, y_after={y_after})"
    );

    // Scroll back to top and verify Ctrl+wheel zooms the stage.
    t.frame(vec![
        Event::PointerMoved(stage_pos),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0., 200.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    for _ in 0..6 {
        t.frame(vec![]);
    }
    t.frame(vec![
        Event::PointerMoved(stage_pos),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0., 80.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::CTRL,
        },
    ]);
    for _ in 0..4 {
        t.frame(vec![]);
    }
    assert!(
        t.garden.stage.zoom() > zoom_before,
        "Ctrl+wheel over 3D stage must zoom in (before={zoom_before}, after={})",
        t.garden.stage.zoom()
    );
}

#[test]
fn options_bubble_stays_disjoint_from_buddy_up_to_400_percent() {
    let mut t = TestGarden::with_buddy();
    assert_eq!(
        t.garden.home.buddy,
        yejian_core::pet::BuddyLayout::default()
    );
    let first = t.buddy_rect();
    t.click_at(first.center());
    assert!(t.garden.bubble);

    for scale in [1.0_f32, 1.5, 2.0, 3.0, 4.0] {
        t.garden.home.buddy.scale = scale;
        for _ in 0..4 {
            t.frame(vec![]);
        }
        let icon = t
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("yejian-buddy")))
            .expect("buddy icon rect");
        let bubble = t
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("yejian-pet-bubble")))
            .expect("buddy bubble rect");
        assert!(
            t.ctx.content_rect().contains_rect(bubble),
            "Bubble must stay inside viewport at scale={scale}: bubble={bubble:?}, screen={:?}",
            t.ctx.content_rect()
        );
        assert!(
            !bubble.intersects(icon),
            "Bubble must not overlap buddy portrait at scale={scale}: bubble={bubble:?}, icon={icon:?}"
        );
    }

    // In a short viewport where vertical space above/below a 400% buddy is too tight,
    // the bubble must fall back to side placement (left of the bottom-right buddy) without overlap.
    t.screen = Rect::from_min_size(Pos2::ZERO, vec2(900., 360.));
    t.garden.home.buddy.scale = 4.0;
    for _ in 0..5 {
        t.frame(vec![]);
    }
    let icon = t
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("yejian-buddy")))
        .expect("buddy icon rect");
    let bubble = t
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("yejian-pet-bubble")))
        .expect("buddy bubble rect");
    assert!(
        t.ctx.content_rect().contains_rect(bubble),
        "Side-placed bubble must stay inside short viewport: bubble={bubble:?}, screen={:?}",
        t.ctx.content_rect()
    );
    assert!(
        !bubble.intersects(icon),
        "Side-placed bubble must not overlap buddy in short viewport: bubble={bubble:?}, icon={icon:?}"
    );
    assert!(
        bubble.right() <= icon.left(),
        "Bubble should fall back to left side of bottom-right buddy in short viewport: bubble={bubble:?}, icon={icon:?}"
    );
}

fn with_dew(dew: u32) -> TestGarden {
    let mut t = TestGarden::new(1024., 760.);
    t.click("领养", "Adopt");
    t.garden.home.pet.as_mut().unwrap().life.dew = dew;
    t
}

#[test]
fn a_new_pet_can_read_the_same_page_without_inheriting_a_finished_book() {
    let mut t = TestGarden::with_buddy();
    let read = |t: &mut TestGarden, first, last| {
        let pages = Some(OpenPages {
            key: 42,
            first,
            last,
            total: 6,
        });
        for _ in 0..2 {
            t.frame(vec![]);
            t.garden.reading(&t.ctx, pages);
            t.time += 5.1;
        }
    };
    read(&mut t, 1, 2);
    assert_eq!(t.garden.home.pet.as_ref().unwrap().life.pages, 2);
    t.garden.home.pet = None;
    t.garden.adopt(Kind::Budi, now_ms(), t.time);
    read(&mut t, 1, 1);
    read(&mut t, 6, 6);
    let life = &t.garden.home.pet.as_ref().unwrap().life;
    assert_eq!((life.pages, life.books), (2, 0));
}

#[test]
fn reading_counts_pages_that_stay_on_screen() {
    let mut t = TestGarden::with_buddy();
    let ctx = t.ctx.clone();
    let start = t.garden.home.pet.as_ref().unwrap().life.clone();
    let look = |t: &mut TestGarden, page: u32, seconds: f64| {
        for _ in 0..(seconds / 0.04) as usize {
            let pages = OpenPages {
                key: 42,
                first: page,
                last: page,
                total: 6,
            };
            t.garden.reading(&ctx, Some(pages));
            t.frame(vec![]);
        }
    };
    let saves = t.saves;
    look(&mut t, 1, 6.);
    look(&mut t, 1, 6.);
    look(&mut t, 2, 2.);
    let pages = |t: &TestGarden| t.garden.home.pet.as_ref().unwrap().life.pages;
    assert_eq!(pages(&t), 1, "one page, counted once; a glance is not reading");
    assert_eq!(t.saves, saves + 1);
    look(&mut t, 3, 6.);
    look(&mut t, 6, 6.);
    let life = t.garden.home.pet.as_ref().unwrap().life.clone();
    assert_eq!((life.pages, life.books), (3, 1));
    // Three pages, one book and two badges.
    assert_eq!(life.dew, start.dew + 3 + 12 + 30);
    assert!(t.garden.message.as_ref().unwrap().0.lines().count() == 2);
    t.garden.open = true;
    look(&mut t, 5, 8.);
    assert_eq!(pages(&t), 3, "the garden covers the page");
    t.garden.open = false;
    t.garden.focused(&ctx, 25 * 60);
    t.frame(vec![]);
    assert_eq!(t.garden.home.pet.as_ref().unwrap().life.focus_minutes, 25);
}

#[test]
fn the_shop_sells_places_and_puts_away() {
    let mut t = with_dew(40);
    t.click("布置", "Garden");
    t.click("风车", "Windmill");
    let life = |t: &TestGarden| t.garden.home.pet.as_ref().unwrap().life.clone();
    assert_eq!(
        t.garden.preview_item,
        Some(life::PreviewItem::Decor(yejian_core::pet::Decor::Windmill))
    );
    assert!(life(&t).decor.is_empty(), "too expensive");
    assert_eq!(life(&t).dew, 40);
    t.click("书堆", "Book pile");
    assert_eq!(
        t.garden.preview_item,
        Some(life::PreviewItem::Decor(yejian_core::pet::Decor::Books))
    );
    assert!(life(&t).decor.is_empty(), "preview does not buy yet");
    assert_eq!(life(&t).dew, 40);
    t.click("购买", "Buy");
    assert_eq!(t.garden.preview_item, None);
    assert_eq!(life(&t).dew, 20);
    assert!(life(&t).shows(yejian_core::pet::Decor::Books));
    assert!(
        matches!(t.garden.react, Some((Motion::Cheer, _))),
        "buying a decoration should play celebration motion"
    );
    // Owned decorations still toggle placement on a single tap.
    t.click("书堆", "Book pile");
    assert!(!life(&t).shows(yejian_core::pet::Decor::Books));
    assert_eq!(life(&t).dew, 20);
    t.garden.home.pet.as_mut().unwrap().life.dew = 45;
    t.click("装扮", "Dress up");
    t.click("围巾", "Scarf");
    assert_eq!(
        t.garden.preview_item,
        Some(life::PreviewItem::Outfit(Outfit::Scarf))
    );
    assert_eq!(t.garden.home.pet.as_ref().unwrap().acc, Outfit::None);
    assert_eq!(life(&t).dew, 45);
    t.click("购买", "Buy");
    assert_eq!(t.garden.preview_item, None);
    assert_eq!(t.garden.home.pet.as_ref().unwrap().acc, Outfit::Scarf);
    assert_eq!(life(&t).dew, 0);
    assert!(
        matches!(t.garden.react, Some((Motion::Cheer, _))),
        "buying an outfit should play celebration motion"
    );
}

#[test]
fn preview_overlays_stage_without_saving_and_clears_on_cancel_tab_or_close() {
    use yejian_core::pet::Decor;

    let mut t = with_dew(100);
    t.click("装扮", "Dress up");
    let saves_before = t.saves;
    t.click("围巾", "Scarf");
    assert_eq!(t.saves, saves_before, "preview must not trigger a disk save");
    let real = t.garden.home.pet.as_ref().unwrap().clone();
    assert_eq!(real.life.dew, 100);
    assert_eq!(real.acc, Outfit::None);
    assert!(real.life.wardrobe.is_empty());
    let staged = t.garden.stage_pet(&real);
    assert_eq!(staged.acc, Outfit::Scarf);

    // Cancel clears preview and restores real appearance.
    t.click("取消", "Cancel");
    assert_eq!(t.garden.preview_item, None);
    assert_eq!(t.garden.stage_pet(&real).acc, Outfit::None);
    assert_eq!(t.garden.home.pet.as_ref().unwrap().life.dew, 100);

    // Switching tabs clears preview.
    t.click("围巾", "Scarf");
    assert_eq!(t.garden.preview_item, Some(life::PreviewItem::Outfit(Outfit::Scarf)));
    t.click("布置", "Garden");
    assert_eq!(t.garden.preview_item, None);

    // Previewing a decoration overlays stage_pet without mutating pet.life.
    t.click("书堆", "Book pile");
    let real = t.garden.home.pet.as_ref().unwrap().clone();
    assert!(!real.life.decor.contains(&Decor::Books));
    assert!(t.garden.stage_pet(&real).life.shows(Decor::Books));

    // Closing the modal via Escape clears preview and leaves dew unchanged.
    t.frame(vec![Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert!(!t.garden.open);
    assert_eq!(t.garden.preview_item, None);
    assert_eq!(t.garden.home.pet.as_ref().unwrap().life.dew, 100);
}

#[test]
fn unaffordable_preview_shows_shortfall_and_disables_buy() {
    use yejian_core::pet::Decor;

    let mut t = with_dew(40);
    t.click("布置", "Garden");
    t.click("彩虹", "Rainbow");
    assert_eq!(
        t.garden.preview_item,
        Some(life::PreviewItem::Decor(Decor::Rainbow))
    );
    let real = t.garden.home.pet.as_ref().unwrap().clone();
    assert!(t.garden.stage_pet(&real).life.shows(Decor::Rainbow));

    let out = t.frame(vec![]);
    let texts: Vec<String> = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    assert!(
        texts.iter().any(|s| s.contains("140")),
        "expected Dew shortfall (140) in purchase bar, got: {texts:?}"
    );

    // Clicking disabled Buy must not purchase or spend Dew.
    t.click("购买", "Buy");
    let pet = t.garden.home.pet.as_ref().unwrap();
    assert_eq!(pet.life.dew, 40);
    assert!(!pet.life.decor.contains(&Decor::Rainbow));
    assert_eq!(
        t.garden.preview_item,
        Some(life::PreviewItem::Decor(Decor::Rainbow))
    );
}

#[test]
fn badges_tab_renders_all_unlock_rules_visibly_and_formats_accessibility_labels() {
    use yejian_core::pet::Badge;

    let mut t = TestGarden::new(1024., 760.);
    t.click("领养", "Adopt");
    t.click("徽章", "Badges");
    t.ctx.enable_accesskit();
    let mut all_texts = Vec::new();
    let mut all_a11y_labels = Vec::new();
    // Scroll through the badges list so every card is painted and check its unlock rule.
    for step in 0..8 {
        if step > 0 {
            let rect = t
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique("yejian-garden")))
                .unwrap();
            t.frame(vec![
                Event::PointerMoved(rect.center()),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0., -220.),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        let out = t.frame(vec![]);
        for s in &out.shapes {
            if let Shape::Text(text) = &s.shape {
                all_texts.push(text.galley.text().to_owned());
            }
        }
        if let Some(update) = &out.platform_output.accesskit_update {
            for (_, node) in &update.nodes {
                if let Some(label) = node.label() {
                    all_a11y_labels.push(label.to_owned());
                }
                if let Some(value) = node.value() {
                    all_a11y_labels.push(value.to_owned());
                }
            }
        }
    }
    let en = is_en();
    let pet_snapshot = t.garden.home.pet.as_ref().unwrap().clone();
    for badge in Badge::ALL {
        let (name, need) = badge.text(en);
        assert!(
            all_texts.iter().any(|txt| txt.contains(name)),
            "missing visible badge title {name:?}"
        );
        assert!(
            all_texts.iter().any(|txt| txt.contains(need)),
            "missing visible badge unlock rule {need:?}"
        );
        let expected_a11y = badge_label(&pet_snapshot, badge, en);
        assert!(
            all_a11y_labels.iter().any(|lbl| lbl == &expected_a11y),
            "missing AccessKit label {expected_a11y:?}"
        );
    }

    // Verify accessibility labels in both Chinese and English include name, rule, and state.
    let mut pet = t.garden.home.pet.as_ref().unwrap().clone();
    for badge in Badge::ALL {
        let (zh_name, zh_need) = badge.text(false);
        let (en_name, en_need) = badge.text(true);
        let (now, goal) = pet.badge_progress(badge);
        let zh = badge_label(&pet, badge, false);
        let en_lbl = badge_label(&pet, badge, true);
        assert!(zh.contains(zh_name) && zh.contains(zh_need) && zh.contains(&format!("{now} / {goal}")));
        assert!(en_lbl.contains(en_name) && en_lbl.contains(en_need) && en_lbl.contains(&format!("{now} / {goal}")));
    }
    pet.life.badges.insert(Badge::FirstPage);
    assert!(badge_label(&pet, Badge::FirstPage, false).contains("已获得"));
    assert!(badge_label(&pet, Badge::FirstPage, true).contains("Earned"));
}

#[test]
fn purchase_bar_fits_narrow_phone_viewport() {
    let mut t = TestGarden::new(320., 640.);
    t.click("领养", "Adopt");
    t.garden.home.pet.as_mut().unwrap().life.dew = 50;
    t.click("装扮", "Dress up");
    t.garden.preview_item = Some(life::PreviewItem::Outfit(Outfit::Santa));
    for _ in 0..4 {
        t.frame(vec![]);
    }
    let rect = t
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("yejian-garden")))
        .unwrap();
    assert!(
        t.screen.contains_rect(rect),
        "narrow modal with purchase bar was clipped: {rect:?}"
    );
}

#[test]
fn games_start_end_with_a_prize_and_escape_returns_to_the_garden() {
    let escape = |t: &mut TestGarden| {
        t.frame(vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
    };
    let mut t = with_dew(0);
    t.click("游戏", "Games");
    t.click("开始", "Start");
    assert!(t.garden.play.is_some());
    escape(&mut t);
    assert!(t.garden.play.is_none() && t.garden.open);
    assert_eq!(t.garden.home.pet.as_ref().unwrap().life.games, 0);
    t.click("开始", "Start");
    // Thirty seconds of frames, leaf in the middle.
    for _ in 0..900 {
        t.frame(vec![]);
    }
    let pet = t.garden.home.pet.as_ref().unwrap();
    assert_eq!(pet.life.games, 1);
    assert!(t.garden.prize.is_some());
    t.click("再玩一次", "Play again");
    assert!(t.garden.prize.is_none() && t.garden.play.is_some());
    escape(&mut t);
    escape(&mut t);
    assert!(!t.garden.open);
}

#[test]
fn every_tab_fits_a_phone_and_a_laptop() {
    for (w, h) in [(320., 640.), (1024., 700.)] {
        let mut t = TestGarden::new(w, h);
        t.click("领养", "Adopt");
        for tab in 0..6 {
            t.garden.tab = tab;
            for _ in 0..4 {
                t.frame(vec![]);
            }
            let rect = t
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique("yejian-garden")))
                .unwrap();
            assert!(t.screen.contains_rect(rect), "tab {tab} at {w}: {rect:?}");
        }
    }
}
