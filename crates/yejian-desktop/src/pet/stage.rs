//! Native, offline version of MolAstria's pet-3d.js voxel stage.
//! Axis-aligned blocks under one orthographic camera. Submit the visible faces
//! as one egui mesh so wgpu and WebGL can share the exact same scene.
use super::*;
use egui::{Mesh, Painter, Pos2, Shape, Stroke};
use std::f32::consts::{PI, TAU};

type V = [f32; 3];
const GOLD: u32 = 0xd9a53c;
const LIGHT: u32 = 0xf0cb72;
const CREAM: u32 = 0xf8e9bc;
const LEAF: u32 = 0x2f9468;
const DARK: u32 = 0x1c6b4a;
const INK: u32 = 0x17151c;

fn color(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

struct Face {
    depth: f32,
    corners: [Pos2; 4],
    tint: Color32,
}

struct Camera {
    origin: Pos2,
    scale: f32,
    yaw: f32,
    stretch: f32,
    faces: Vec<Face>,
}

impl Camera {
    fn block(&mut self, [x, y, z]: V, [w, h, d]: V, tint: u32) {
        let (s, c) = self.yaw.sin_cos();
        let (sp, cp) = (0.23_f32).sin_cos();
        let a = x * c + z * s;
        let b = z * c - x * s;
        let y = y * self.stretch;
        let center = self.origin + vec2(a, b * sp - y * cp) * self.scale;
        let depth = b * cp + y * sp;
        let axes = [
            vec2(c, -s * sp) * w,
            vec2(0., -cp) * h * self.stretch,
            vec2(s, c * sp) * d,
        ];
        let normals = [-s * cp, sp, c * cp];
        for i in 0..3 {
            let n = normals[i];
            if n.abs() < 0.001 {
                continue;
            }
            let middle = center + axes[i] * (self.scale * 0.5 * n.signum());
            let u = axes[(i + 1) % 3] * (0.5 * self.scale);
            let v = axes[(i + 2) % 3] * (0.5 * self.scale);
            let lit = if i == 1 {
                1.10
            } else {
                let left = -axes[i].x.signum() * n.signum();
                0.75 + 0.19 * n.abs() + 0.075 * left * (1. - n.abs())
            };
            let shade = |channel: u8| (channel as f32 * lit).round() as u8;
            let rgb = color(tint);
            self.faces.push(Face {
                depth: depth + n.abs() * [w, h * self.stretch, d][i] * 0.5,
                corners: [
                    middle - u - v,
                    middle + u - v,
                    middle + u + v,
                    middle - u + v,
                ],
                tint: Color32::from_rgb(shade(rgb.r()), shade(rgb.g()), shade(rgb.b())),
            });
        }
    }

    fn cube(&mut self, pos: V, size: f32, tint: u32) {
        self.block(pos, [size; 3], tint);
    }

    fn paint(mut self, painter: &Painter) {
        self.faces
            .sort_unstable_by(|a, b| a.depth.total_cmp(&b.depth));
        let mut mesh = Mesh::default();
        mesh.vertices.reserve(4 * self.faces.len());
        mesh.indices.reserve(6 * self.faces.len());
        for face in self.faces {
            let i = mesh.vertices.len() as u32;
            for p in face.corners {
                mesh.colored_vertex(p, face.tint);
            }
            mesh.add_triangle(i, i + 1, i + 2);
            mesh.add_triangle(i, i + 2, i + 3);
        }
        painter.add(mesh);
    }

    fn bud(&mut self, kind: Kind, t: f32, cap: bool) {
        let (base, stripe, face, tip) = match kind {
            Kind::BudiPlain => (CREAM, CREAM, CREAM, GOLD),
            Kind::BudiMidnight => (0x361a55, 0xefe4b0, 0xf4ebcb, 0xe6d59a),
            Kind::BudiRose => (0xde3f7c, 0xf383ab, 0xfdf1f4, 0x9bc76a),
            _ => (CREAM, GOLD, CREAM, 0xe9c36a),
        };
        for (i, w) in [8, 8, 8, 8, 8, 8, 8, 7, 6, 5, 4, 3, 2]
            .into_iter()
            .enumerate()
        {
            let lean = ((i.saturating_sub(5)) / 2) as f32 * 0.5;
            let radius = w as f32 * 0.5;
            for ix in 0..w {
                for iz in 0..w {
                    let x = ix as f32 + 0.5 - radius;
                    let z = iz as f32 + 0.5 - radius;
                    if w >= 5 && x.abs() > radius - 1. && z.abs() > radius - 1. {
                        continue;
                    }
                    if i != 0 && x.abs().max(z.abs()) < radius - 1.5 {
                        continue;
                    }
                    let theta = (z.atan2(x) / PI + i as f32 * 0.11).rem_euclid(1.);
                    let tint = if i < 2
                        || (i == 2 && (ix + iz) % 2 == 0 && x.abs().max(z.abs()) > radius - 1.01)
                    {
                        LEAF
                    } else if (4..=6).contains(&i) && iz == w - 1 {
                        face
                    } else if kind == Kind::BudiRose && i <= 6 {
                        if i == 6 { 0xf6b3ca } else { face }
                    } else if theta < 0.30 {
                        stripe
                    } else {
                        base
                    };
                    self.cube([x + lean, i as f32 + 2.5, z], 1., tint);
                }
            }
        }
        if !cap {
            for (x, y) in [
                (0., 0.),
                (0., 1.),
                (0.5, 1.6),
                (1.1, 2.),
                (1.8, 2.),
                (2.3, 1.6),
                (2.3, 1.),
                (1.8, 0.7),
                (1.3, 0.9),
            ] {
                self.cube(
                    [1.5 + x + 0.09 * y * (t * 1.7).sin(), 15.3 + y * 0.88, 0.],
                    0.55,
                    tip,
                );
            }
        }
    }

    fn astra(&mut self, t: f32) {
        let inside =
            |x: f32, y: f32, r: f32| x.abs() <= 0.866 * r && y.abs() <= r - x.abs() / 1.732;
        for ix in -7..7 {
            for iy in -8..8 {
                let x = ix as f32 + 0.5;
                let y = iy as f32 + 0.5;
                if !inside(x, y, 7.5) {
                    continue;
                }
                let rim = !inside(x, y, 5.75);
                let r = x.hypot(y);
                let ring = (3.25..=4.45).contains(&r);
                for z in [-1.5, -0.5, 0.5, 1.5] {
                    let tint = if rim || ring || (z != 1.5 && z != -1.5) {
                        GOLD
                    } else if z == 1.5 && r < 3.25 {
                        CREAM
                    } else {
                        0x14503a
                    };
                    self.cube([x, 10. + y, z], 1., tint);
                }
                if rim || ring {
                    self.cube([x, 10. + y, 2.5], 1., LIGHT);
                }
                if rim {
                    self.cube([x, 10. + y, -2.5], 1., LIGHT);
                }
            }
        }
        let orbit = |a: f32| {
            [
                11.5 * a.cos(),
                10. + 4.65 * a.cos() - 5.25 * a.sin(),
                4.62 * a.sin(),
            ]
        };
        for i in 0..150 {
            self.cube(orbit(i as f32 * TAU / 150.), 0.5, LIGHT);
        }
        self.cube(orbit(PI + t * 0.35), 2., GOLD);
        let q = 0.8 + 0.08 * (t * 3.3).sin();
        for i in -2..=2 {
            self.cube([8.6 + q * i as f32, 18.2, 0.], q, LIGHT);
            if i != 0 {
                self.cube([8.6, 18.2 + q * i as f32, 0.], q, LIGHT);
            }
        }
    }

    fn dress(&mut self, astra: bool, outfit: Outfit, t: f32) {
        let (x, y) = if astra { (0., 17.6) } else { (1.5, 15.) };
        match outfit {
            Outfit::None => {}
            Outfit::Goggles => {
                let (w, z, y) = if astra {
                    (6.6, 3.3, 10.45)
                } else {
                    (4.15, 4.3, 8.6)
                };
                for side in [-1., 1.] {
                    self.block([side * w, y, 0.], [0.25, 0.5, z * 2.], DARK);
                    self.block([side * (w + 2.55) * 0.5, y, z], [w - 2.55, 0.5, 0.25], DARK);
                    for edge in [-1., 1.] {
                        self.block([side * 1.5, y + edge * 0.95, z], [2.1, 0.3, 0.3], 0xb98428);
                        self.block([side * 1.5 + edge * 0.9, y, z], [0.3, 2., 0.3], 0xb98428);
                    }
                }
                self.block([0., y, z], [1., 0.4, 0.25], DARK);
                self.block([0., y, -z], [2. * w, 0.5, 0.25], DARK);
            }
            Outfit::Cap => {
                self.block([x, y + 0.55, 0.], [2.8, 1.1, 2.8], INK);
                self.block([x, y + 1.25, 0.], [5.2, 0.32, 5.2], INK);
                for i in 0..6 {
                    let k = i as f32 * 0.45;
                    self.cube([x + k, y + 1.5, k], 0.35, LIGHT);
                }
                self.block([x + 2.45, y + 0.3, 2.45], [0.28, 2.2, 0.28], LIGHT);
                self.cube([x + 2.45, y - 0.8, 2.45], 0.55, GOLD);
            }
            Outfit::Halo => {
                for i in 0..24 {
                    let a = i as f32 * TAU / 24. + t * 0.6;
                    self.cube(
                        [x + 2.6 * a.cos(), y + 3.5, 2.6 * a.sin()],
                        0.56,
                        if i % 6 == 0 { 0xfff4da } else { 0xffc540 },
                    );
                }
            }
        }
    }
}

pub(super) struct Stage {
    yaw: f32,
    zoom: f32,
    suppress_tap: bool,
    last_turn: f64,
    animation: Option<(Motion, f64)>,
}

const REST_YAW: f32 = -0.34;

impl Default for Stage {
    fn default() -> Self {
        Self {
            yaw: REST_YAW,
            zoom: 1.,
            suppress_tap: false,
            last_turn: 0.,
            animation: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Motion {
    Act(Action),
    Hello,
    Refuse,
    Level,
}

impl Stage {
    pub const MIN_ZOOM: f32 = 0.5;
    pub const MAX_ZOOM: f32 = 2.5;

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn zoom_by(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0. {
            self.zoom = (self.zoom * factor).clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        }
    }

    pub fn reset_zoom(&mut self) {
        self.zoom = 1.;
    }

    /// Keep the feet on the lawn at small sizes. For close-ups, center the
    /// projected eyes so zooming in doesn't push the face off the top edge.
    fn framing(&self, area: Rect, astra: bool) -> (f32, Pos2) {
        let scale =
            (area.height() / if astra { 29. } else { 25. }).min(area.width() / 29.) * self.zoom;
        let eye_height = if astra { 9.75 } else { 7.5 };
        let ground_y =
            (area.bottom() - area.height() * 0.15).max(area.center().y + eye_height * scale);
        (scale, pos2(area.center().x, ground_y))
    }

    fn handle_zoom(&mut self, ui: &Ui, resp: &egui::Response) -> bool {
        let speed = ui.ctx().options(|o| o.input_options.scroll_zoom_speed);
        let (factor, multi, down) = ui.ctx().input_mut(|i| {
            let touch = i.multi_touch();
            let inside = touch.map_or_else(
                || resp.contains_pointer(),
                |t| resp.interact_rect.contains(t.center_pos),
            );
            let mut factor = 1.;
            if inside {
                factor = i.zoom_delta();
                // Consume wheel input before the garden's outer ScrollArea,
                // even at a zoom limit. Ctrl-wheel is already in zoom_delta.
                let wheel = std::mem::take(&mut i.smooth_scroll_delta);
                if factor == 1. && touch.is_none() {
                    factor = (speed * wheel.y).exp();
                }
            }
            (
                factor,
                touch.is_some(),
                i.pointer.primary_down() || i.any_touches(),
            )
        });
        self.zoom_by(factor);
        // A pinch can end with one finger still down and a synthetic click.
        let suppress = self.suppress_tap || multi || factor != 1.;
        self.suppress_tap = suppress && down;
        suppress
    }

    pub fn play(&mut self, motion: Motion, time: f64) {
        self.animation = Some((motion, time));
    }

    pub fn turn(&mut self, delta: f32, time: f64) {
        self.yaw = if delta == 0. {
            0.
        } else {
            (self.yaw + delta + PI).rem_euclid(TAU) - PI
        };
        self.last_turn = time;
    }

    pub fn show(&mut self, ui: &mut Ui, s: &Pet, still: bool, dark: bool, height: f32) -> bool {
        let (area, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                tr(
                    "拖动转身，滚轮或双指缩放，点击摸摸",
                    "Drag to turn, scroll or pinch to zoom, tap to pat",
                ),
            )
        });
        let time = ui.input(|i| i.time);
        let zooming = self.handle_zoom(ui, &resp);
        if !zooming && resp.dragged() && resp.drag_delta().x != 0. {
            self.turn(resp.drag_delta().x * 0.012, time);
        }
        let t = if still { 0. } else { (time % 3600.) as f32 };
        if !still && ui.input(|i| i.focused) {
            if time - self.last_turn > 4. {
                self.yaw += (REST_YAW - self.yaw) * 0.09;
            }
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        let p = ui.painter_at(area);
        garden(&p, area, dark);
        let astra = s.kind == Kind::Astra;
        let mood = s.mood();
        let (scale, ground) = self.framing(area, astra);
        let look = if !still && !s.asleep && time - self.last_turn > 4. {
            resp.hover_pos()
                .map_or(0., |m| (m.x - area.center().x) / area.width() * 0.55)
        } else {
            0.
        };
        let mut yaw = self.yaw + look;
        let mut snack_in_flight = None;
        let mut hearts = None;
        let mut jump = 0.;
        let mut wave = if mood == Mood::Happy {
            0.26 * (t * 3.1).sin()
        } else {
            0.
        };
        let mut stretch = 1. + 0.016 * (t * if s.asleep { 1.4 } else { 2.3 }).sin();
        if s.asleep {
            stretch *= 0.88;
        }
        if let Some((motion, start)) = self.animation.filter(|_| !still) {
            let duration = match motion {
                Motion::Act(Action::Play) => 1.9,
                Motion::Act(Action::Feed(_)) => 1.7,
                Motion::Level => 1.3,
                Motion::Hello => 1.1,
                _ => 0.7,
            };
            let f = ((time - start) as f32 / duration).clamp(0., 1.);
            let hop = (PI * f).sin();
            wave = hop;
            match motion {
                Motion::Act(Action::Play) | Motion::Level => {
                    jump = hop * 3.0;
                    yaw += TAU * (1. - (1. - f).powi(3));
                    if motion != Motion::Level {
                        let ball = ground + vec2((f - 0.5) * 23., -4. - hop * 17.) * scale;
                        p.circle_filled(ball, scale, color(LIGHT));
                        p.circle_stroke(ball, scale * 1.45, Stroke::new(1.5, color(0x80c5ed)));
                    }
                }
                Motion::Act(Action::Feed(snack)) => {
                    let a = (f * 1.9).min(1.);
                    let at = ground + vec2(0., -6. - (1. - a).powi(2) * 15.) * scale;
                    if a < 1. {
                        snack_in_flight = Some((at, scale * 1.75 * (1. - a.powi(6)), snack));
                    } else {
                        stretch -= 0.07 * (f * PI * 5.).sin().abs();
                    }
                }
                Motion::Refuse => yaw += 0.35 * (4. * PI * f).sin() * (1. - f),
                Motion::Act(Action::Sleep) => wave = 0.,
                Motion::Act(Action::Pat) => {
                    hearts = Some(f);
                    if !s.asleep {
                        jump = hop * 2.;
                    }
                }
                _ => jump = hop * 2.,
            }
            if f >= 1. {
                self.animation = None;
            }
        }
        p.add(Shape::ellipse_filled(
            ground,
            vec2(5.4, 1.25) * scale,
            Color32::from_black_alpha(40),
        ));
        let mut cam = Camera {
            origin: ground - vec2(0., jump * scale),
            scale,
            yaw,
            stretch,
            faces: Vec::with_capacity(1800),
        };
        if astra {
            cam.astra(t);
        } else {
            cam.bud(s.kind, t, s.acc == Outfit::Cap);
        }
        let (x, y, eye, z, limb) = if astra {
            (6., 9.5, 10.45, 2.04, 0xb98428)
        } else {
            (4., 3.5, 8.6, 4.04, LEAF)
        };
        let blink = if s.asleep {
            0.13
        } else {
            1. - 0.87 * ((t % 4.1 - 3.92) * PI / 0.18).clamp(0., PI).sin()
        };
        for side in [-1., 1.] {
            cam.block([side * 1.5, eye, z], [0.8, 1.15 * blink, 0.12], INK);
            if s.kind != Kind::BudiPlain {
                cam.block(
                    [side * 2.5, eye - 1.15, z],
                    [0.95, 0.44, 0.1],
                    if astra { 0xf29c7c } else { 0xff9eb5 },
                );
            }
            for (u, v) in [(0.5, 0.), (1.5, 0.), (1.5, 1.)] {
                cam.cube(
                    [
                        side * (x + u * wave.cos() - v * wave.sin()),
                        y + u * wave.sin() + v * wave.cos(),
                        0.5,
                    ],
                    1.,
                    limb,
                );
            }
            let h = if astra { 4. } else { 2. };
            cam.block(
                [
                    side * (if astra { 2.5 } else { 2. }),
                    h * 0.5,
                    side * jump * 0.25,
                ],
                [2., h, 2.],
                if astra { limb } else { DARK },
            );
        }
        cam.dress(astra, s.acc, t);
        cam.paint(&p);
        if let Some((at, r, snack)) = snack_in_flight {
            snack_icon(&p, at, r, snack);
        }
        if let Some(f) = hearts {
            for i in [-1., 1.] {
                let at = ground + vec2(i * (6. + 3. * f), -10. - 9. * f) * scale;
                let r = scale * (PI * f).sin().max(0.);
                let tint = color(0xe5788f);
                for side in [-1., 1.] {
                    p.circle_filled(at + vec2(side * 0.38, -0.27) * r, r * 0.52, tint);
                }
                p.add(Shape::convex_polygon(
                    vec![
                        at + vec2(-0.8, 0.) * r,
                        at + vec2(0., 0.85) * r,
                        at + vec2(0.8, 0.) * r,
                    ],
                    tint,
                    Stroke::NONE,
                ));
            }
        }
        if s.asleep {
            p.text(
                area.center() + vec2(4.4, -5.) * scale,
                egui::Align2::LEFT_CENTER,
                "z Z",
                egui::FontId::proportional(18.),
                color(if dark { 0xfdf2d6 } else { 0x306c71 }),
            );
        }
        !zooming && resp.on_hover_cursor(egui::CursorIcon::Grab).clicked()
    }
}

fn garden(p: &Painter, rect: Rect, dark: bool) {
    let point = |x: f32, y: f32| rect.min + vec2(rect.width() * x, rect.height() * y);
    let sky = color(if dark { 0x183849 } else { 0xc4e7e8 });
    let sun = point(0.82, 0.20);
    p.rect_filled(rect, 16., sky);
    for (r, a) in [(41., 24), (29., 44), (18., 255)] {
        p.circle_filled(sun, r, Color32::from_rgba_unmultiplied(255, 231, 166, a));
    }
    if dark {
        p.circle_filled(sun + vec2(-6., -5.), 15., sky);
        for (x, y) in [
            (0.13, 0.22),
            (0.27, 0.12),
            (0.68, 0.28),
            (0.9, 0.42),
            (0.39, 0.34),
            (0.08, 0.48),
        ] {
            p.circle_filled(point(x, y), 1.5, color(0xf8e9bc));
        }
    } else {
        for (x, y) in [(0.19, 0.22), (0.73, 0.44)] {
            for (dx, dy, r) in [(-14., 2., 10.), (0., -3., 15.), (14., 2., 10.)] {
                p.circle_filled(
                    point(x, y) + vec2(dx, dy),
                    r,
                    Color32::from_white_alpha(125),
                );
            }
        }
    }
    // A pair of gently undulating hills with rounded lower corners.
    for (level, phase, tint) in [
        (0.61, 0., if dark { 0x235a58 } else { 0x91cec0 }),
        (0.72, 3.4, if dark { 0x266957 } else { 0x63b698 }),
    ] {
        let mut mesh = Mesh::default();
        for i in 0..=64 {
            let x = i as f32 / 64.;
            let edge = (16. - rect.width() * x.min(1. - x)).max(0.);
            let inset = 16. - (256. - edge * edge).sqrt();
            mesh.colored_vertex(point(x, level + 0.04 * (x * 7. + phase).sin()), color(tint));
            mesh.colored_vertex(point(x, 1.) - vec2(0., inset), color(tint));
            if i > 0 {
                let j = 2 * i;
                mesh.add_triangle(j - 2, j - 1, j);
                mesh.add_triangle(j - 1, j, j + 1);
            }
        }
        p.add(mesh);
    }
    for (x, y, size, c) in [
        (0.09, 0.72, 8., 0xb19cef),
        (0.17, 0.79, 6., 0xe4efff),
        (0.83, 0.76, 7., 0x8aa5ed),
        (0.92, 0.68, 9., 0xe6aecc),
        (0.75, 0.89, 5., 0xfff4da),
    ] {
        let at = point(x, y);
        p.line_segment(
            [at, at + vec2(0., size * 3.)],
            Stroke::new(1.6, color(DARK)),
        );
        p.add(Shape::ellipse_filled(
            at + vec2(size * 0.55, size * 2.),
            vec2(size * 0.75, size * 0.36),
            color(DARK),
        ));
        for i in 0..5 {
            let a = i as f32 * TAU / 5.;
            p.circle_filled(
                at + vec2(a.sin(), a.cos()) * size * 0.55,
                size * 0.58,
                color(c),
            );
        }
        p.circle_filled(at, size * 0.34, color(0xffe7a5));
    }
}

pub(super) fn snack_icon(p: &Painter, at: Pos2, r: f32, snack: Snack) {
    let (bg, line) = match snack {
        Snack::Cookie => (0xefbd74, 0xa47030),
        Snack::Jelly => (0x88c9ec, 0x3878ae),
        Snack::Candy => (0xc5a9ee, 0x7250a2),
    };
    let polygon = |n: u32, scale: f32| {
        (0..n)
            .map(|i| {
                let a = TAU * i as f32 / n as f32;
                at + vec2(a.sin(), -a.cos()) * (r * scale)
            })
            .collect::<Vec<_>>()
    };
    let stroke = Stroke::new(1.3, color(line));
    match snack {
        Snack::Cookie => {
            p.add(Shape::convex_polygon(polygon(6, 1.), color(bg), stroke));
            p.circle_stroke(at, r * 0.5, stroke);
        }
        Snack::Jelly => {
            p.add(Shape::convex_polygon(
                vec![
                    at - vec2(0., r),
                    at + vec2(r * 0.65, 0.),
                    at + vec2(0., r * 0.85),
                    at + vec2(-r * 0.65, 0.),
                ],
                color(bg),
                stroke,
            ));
            p.circle_filled(at + vec2(0., r * 0.25), r * 0.75, color(bg));
            p.circle_filled(at + vec2(-0.28, 0.28) * r, r * 0.2, Color32::WHITE);
        }
        Snack::Candy => {
            p.circle(at, r, color(bg), stroke);
            let pentagon = polygon(5, 0.53);
            for (&a, b) in pentagon.iter().zip(polygon(5, 1.)) {
                p.line_segment([a, b], stroke);
            }
            p.add(Shape::closed_line(pentagon, stroke));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_is_bounded_reversible_and_independent_of_rotation() {
        let mut stage = Stage::default();
        stage.turn(0.7, 1.);
        let yaw = stage.yaw;
        stage.zoom_by(1.25);
        assert_eq!(stage.zoom(), 1.25);
        stage.zoom_by(0.8);
        assert_eq!(stage.zoom(), 1.);
        stage.zoom_by(10.);
        assert_eq!(stage.zoom(), Stage::MAX_ZOOM);
        stage.zoom_by(0.01);
        assert_eq!(stage.zoom(), Stage::MIN_ZOOM);
        stage.reset_zoom();
        for invalid in [0., -1., f32::INFINITY, f32::NAN] {
            stage.zoom_by(invalid);
        }
        assert_eq!(stage.zoom(), 1.);
        assert_eq!(stage.yaw, yaw);
    }

    #[test]
    fn closeups_keep_both_mascots_faces_in_the_frame() {
        let mut stage = Stage::default();
        let area = Rect::from_min_size(pos2(27., 43.), vec2(326., 268.));
        for astra in [false, true] {
            stage.reset_zoom();
            let (base, ground) = stage.framing(area, astra);
            assert_eq!(ground.y, area.bottom() - 0.15 * area.height());
            stage.zoom_by(Stage::MAX_ZOOM);
            let (scale, origin) = stage.framing(area, astra);
            assert_eq!(scale, base * Stage::MAX_ZOOM);
            let (eye, z) = if astra { (10.45, 2.04) } else { (8.6, 4.04) };
            let (sp, cp) = 0.23_f32.sin_cos();
            let face_y = origin.y - scale * (eye * cp - z * sp * REST_YAW.cos());
            assert!((face_y - area.center().y).abs() < 1.);
        }
    }
}
