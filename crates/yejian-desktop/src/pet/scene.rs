//! The garden behind the pet: sky by the hour, weather by the season, and the
//! decorations the reader has placed.
use super::stage::{Camera, V, color, noise};
use super::*;
use egui::{Mesh, Painter, Pos2, Shape, Stroke};
use std::f32::consts::{PI, TAU};
use yejian_core::pet::{Decor, Life};

const ROUND: f32 = 16.;
const RED: u32 = 0xc8402f;
const SNOW: u32 = 0xfbf8f1;
const STONE: u32 = 0x9aa5a2;

/// Local month and hour. A dark interface always gets the night garden.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Air {
    month: i8,
    hour: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

impl Air {
    pub fn at(now: i64, dark: bool) -> Self {
        let (month, hour) = yejian_core::pet::local_season(now);
        Self {
            month,
            hour: if dark { 23. } else { hour },
        }
    }

    /// Text that reads well on this sky.
    #[allow(dead_code)]
    pub fn ink(self) -> Color32 {
        if self.sky().2 > 0.35 {
            Color32::WHITE
        } else {
            color(0x1d4a52)
        }
    }

    fn season(self) -> Season {
        match self.month {
            3..=5 => Season::Spring,
            6..=8 => Season::Summer,
            9..=11 => Season::Autumn,
            _ => Season::Winter,
        }
    }

    /// Sky at the top, sky at the horizon, and how much of the night is in it.
    fn sky(self) -> (Color32, Color32, f32) {
        const NIGHT: (u32, u32, f32) = (0x14283d, 0x2b5163, 1.);
        const DAWN: (u32, u32, f32) = (0x93bbda, 0xfad7c0, 0.3);
        const DAY: (u32, u32, f32) = (0x9fd3e8, 0xe4f4ee, 0.);
        const DUSK: (u32, u32, f32) = (0x6f80b6, 0xf7bd94, 0.4);
        let keys = [
            (0., NIGHT),
            (4.8, NIGHT),
            (6.3, DAWN),
            (8., DAY),
            (16.2, DAY),
            (18.2, DUSK),
            (20., NIGHT),
            (24.01, NIGHT),
        ];
        let i = keys
            .iter()
            .rposition(|k| k.0 <= self.hour)
            .unwrap_or(0)
            .min(keys.len() - 2);
        let (from, a) = keys[i];
        let (to, b) = keys[i + 1];
        let t = ((self.hour - from) / (to - from)).clamp(0., 1.);
        (
            mix(color(a.0), color(b.0), t),
            mix(color(a.1), color(b.1), t),
            a.2 + (b.2 - a.2) * t,
        )
    }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t)
}

/// Horizontal steps that follow the rounded corners closely.
fn columns(width: f32) -> Vec<f32> {
    let corner = |i: i32| ROUND * (1. - (PI * 0.5 * i as f32 / 10.).cos());
    let mut xs: Vec<f32> = (0..=10).map(corner).collect();
    xs.extend((1..40).map(|i| ROUND + (width - 2. * ROUND) * i as f32 / 40.));
    xs.extend((0..=10).rev().map(|i| width - corner(i)));
    xs
}

/// Fill between a curve and the bottom of the rounded picture.
fn band_shape(rect: Rect, top: impl Fn(f32) -> f32, high: Color32, low: Color32) -> Shape {
    let mut mesh = Mesh::default();
    for (i, x) in columns(rect.width()).into_iter().enumerate() {
        let edge = (ROUND - x.min(rect.width() - x)).max(0.);
        let inset = ROUND - (ROUND * ROUND - edge * edge).max(0.).sqrt();
        let y = (top(x / rect.width()) * rect.height()).max(inset);
        mesh.colored_vertex(rect.min + vec2(x, y), high);
        mesh.colored_vertex(rect.min + vec2(x, rect.height() - inset), low);
        if i > 0 {
            let j = 2 * i as u32;
            mesh.add_triangle(j - 2, j - 1, j);
            mesh.add_triangle(j - 1, j, j + 1);
        }
    }
    Shape::mesh(mesh)
}

#[derive(Clone, Copy, PartialEq)]
struct StaticKey {
    rect: Rect,
    air: Air,
    rainbow: bool,
}

struct CachedStatic {
    key: StaticKey,
    sky: Shape,
    sun: Vec<Shape>,
    rainbow: Vec<Shape>,
    hills: [Shape; 2],
    border: Shape,
}

/// Caches the static background shapes (sky, sun/moon, rainbow, hills, border)
/// so 30 FPS repaints only re-submit Arc-backed `Shape::Mesh` clones instead of
/// rebuilding hill meshes and trigonometric curves every 33ms.
#[derive(Default)]
pub(super) struct SceneCache {
    cached: Option<CachedStatic>,
    #[cfg(test)]
    rebuilds: usize,
}

impl SceneCache {
    #[cfg(test)]
    pub(super) fn rebuilds(&self) -> usize {
        self.rebuilds
    }

    fn get_or_build(&mut self, rect: Rect, air: Air, rainbow: bool) -> &CachedStatic {
        let key = StaticKey { rect, air, rainbow };
        let stale = self.cached.as_ref().is_none_or(|c| c.key != key);
        if stale {
            let point = |x: f32, y: f32| rect.min + vec2(rect.width() * x, rect.height() * y);
            let unit = rect.height() / 268.;
            let (top, horizon, night) = air.sky();
            let season = air.season();

            let sky = band_shape(rect, |_| 0., top, horizon);

            let sun_pos = point(0.82, 0.2);
            let mut sun = Vec::with_capacity(if night > 0.7 { 4 } else { 3 });
            for (r, a) in [(41., 0.09), (29., 0.17), (18., 1.)] {
                sun.push(Shape::circle_filled(
                    sun_pos,
                    r * unit,
                    color(0xffe9b0).gamma_multiply(a),
                ));
            }
            if night > 0.7 {
                // A crescent: cover the disc with the sky behind it.
                sun.push(Shape::circle_filled(
                    sun_pos + vec2(-7., -5.) * unit,
                    15.5 * unit,
                    mix(top, horizon, 0.2),
                ));
            }

            let mut rainbow_shapes = Vec::new();
            if rainbow {
                rainbow_shapes.reserve(6);
                let (centre, r) = (
                    point(0.42, 0.72),
                    0.4 * rect.width().min(rect.height() * 1.4),
                );
                for (i, c) in [0xe8705f, 0xf2a154, 0xf4d06a, 0x7cc08a, 0x6aa9d8, 0x9a86d2]
                    .into_iter()
                    .enumerate()
                {
                    let r = r - i as f32 * 4.6 * unit;
                    let arc = (0..=48)
                        .map(|k| {
                            let a = PI * k as f32 / 48.;
                            centre + vec2(-a.cos(), -a.sin()) * r
                        })
                        .collect();
                    rainbow_shapes.push(Shape::line(
                        arc,
                        Stroke::new(
                            5. * unit,
                            color(c).gamma_multiply(if night > 0.6 { 0.38 } else { 0.62 }),
                        ),
                    ));
                }
            }

            let hill_colors = match season {
                Season::Spring => [(0x9ad4bd, 0x235a58), (0x6fc096, 0x266957)],
                Season::Summer => [(0x91cec0, 0x235a58), (0x63b698, 0x266957)],
                Season::Autumn => [(0xdccb90, 0x545a48), (0xc3b368, 0x5b6646)],
                Season::Winter => [(0xcfe3ea, 0x4d7286), (0xeef5f6, 0x7295a4)],
            };
            let make_hill = |k: usize, level: f32, phase: f32| {
                let tint = mix(color(hill_colors[k].0), color(hill_colors[k].1), night);
                band_shape(
                    rect,
                    |x| level + 0.04 * (x * 7. + phase).sin(),
                    tint,
                    mix(
                        tint,
                        color(if night > 0.5 { 0x16373a } else { 0x3f9679 }),
                        0.16,
                    ),
                )
            };
            let hills = [make_hill(0, 0.61, 0.), make_hill(1, 0.72, 3.4)];
            let border = Shape::rect_stroke(
                rect,
                ROUND,
                Stroke::new(1., Color32::from_black_alpha(26)),
                egui::StrokeKind::Inside,
            );
            self.cached = Some(CachedStatic {
                key,
                sky,
                sun,
                rainbow: rainbow_shapes,
                hills,
                border,
            });
            #[cfg(test)]
            {
                self.rebuilds += 1;
            }
        }
        self.cached.as_ref().expect("just populated")
    }
}

/// Paint sky, hills, weather and decorations. `t` stands still when motion is reduced.
pub(super) fn paint(p: &Painter, rect: Rect, air: Air, life: Option<&Life>, t: f32) {
    let mut cache = SceneCache::default();
    paint_cached(p, rect, air, life, t, &mut cache);
}

/// Paint sky, hills, weather and decorations, reusing cached static shapes when
/// `rect`, `air`, and rainbow visibility have not changed.
pub(super) fn paint_cached(
    p: &Painter,
    rect: Rect,
    air: Air,
    life: Option<&Life>,
    t: f32,
    cache: &mut SceneCache,
) {
    let point = |x: f32, y: f32| rect.min + vec2(rect.width() * x, rect.height() * y);
    let unit = rect.height() / 268.;
    let (_, _, night) = air.sky();
    let season = air.season();
    let shows = |d: Decor| life.is_some_and(|l| l.shows(d));
    let cached = cache.get_or_build(rect, air, shows(Decor::Rainbow));
    p.add(cached.sky.clone());
    if night > 0.25 {
        for i in 0..26 {
            let at = point(0.03 + 0.94 * noise(i), 0.04 + 0.44 * noise(i + 60));
            let twinkle = 0.55 + 0.45 * (t * (0.7 + noise(i + 9)) + i as f32).sin();
            p.circle_filled(
                at,
                (0.7 + 0.9 * noise(i + 30)) * unit.max(0.8),
                color(0xfdf2d0).gamma_multiply(twinkle * (night - 0.2)),
            );
        }
    }
    for shape in &cached.sun {
        p.add(shape.clone());
    }
    if night < 0.6 {
        for (x, y, k, speed) in [(0.19, 0.2, 1., 0.0021), (0.62, 0.13, 0.7, 0.0034)] {
            let x = (x + t * speed + 0.15).rem_euclid(1.3) - 0.15;
            for (dx, dy, r) in [
                (-15., 3., 9.),
                (-4., -2., 13.),
                (9., -4., 11.),
                (19., 3., 8.),
            ] {
                let at = point(x, y) + vec2(dx, dy) * k * unit;
                if rect.shrink(r * k * unit).contains(at) {
                    p.circle_filled(at, r * k * unit, Color32::from_white_alpha(120));
                }
            }
        }
    }
    for shape in &cached.rainbow {
        p.add(shape.clone());
    }
    for hill in &cached.hills {
        p.add(hill.clone());
    }
    if season != Season::Winter {
        flowers(p, &point, unit, t, &shows);
    }
    for decor in [
        Decor::Windmill,
        Decor::Fir,
        Decor::Lantern,
        Decor::Mushroom,
        Decor::Pond,
        Decor::Campfire,
        Decor::Books,
    ] {
        if shows(decor) {
            let (x, y, size) = place(decor);
            paint_decor(p, decor, point(x, y), size * unit, t, air, night);
        }
    }
    weather(p, rect, season, night, unit, t);
    p.add(cached.border.clone());
}

fn flowers(
    p: &Painter,
    point: &impl Fn(f32, f32) -> Pos2,
    unit: f32,
    t: f32,
    shows: &impl Fn(Decor) -> bool,
) {
    for (i, (x, y, size, c, hidden)) in [
        (0.09, 0.72, 8., 0xb19cef, Decor::Fir),
        (0.17, 0.79, 6., 0xe4efff, Decor::Mushroom),
        (0.83, 0.76, 7., 0x8aa5ed, Decor::Pond),
        (0.92, 0.68, 9., 0xe6aecc, Decor::Lantern),
        (0.75, 0.89, 5., 0xfff4da, Decor::Pond),
    ]
    .into_iter()
    .enumerate()
    {
        if shows(hidden) {
            continue;
        }
        let size = size * unit;
        let foot = point(x, y) + vec2(0., size * 3.);
        let at = foot - vec2(1.5 * unit * (t * 1.3 + i as f32 * 1.7).sin(), size * 3.);
        p.line_segment([at, foot], Stroke::new(1.6 * unit, color(0x1c6b4a)));
        p.add(Shape::ellipse_filled(
            foot + vec2(size * 0.55, -size),
            vec2(size * 0.75, size * 0.36),
            color(0x1c6b4a),
        ));
        for k in 0..5 {
            let a = k as f32 * TAU / 5.;
            p.circle_filled(
                at + vec2(a.sin(), a.cos()) * size * 0.55,
                size * 0.58,
                color(c),
            );
        }
        p.circle_filled(at, size * 0.34, color(0xffe7a5));
    }
}

fn weather(p: &Painter, rect: Rect, season: Season, night: f32, unit: f32, t: f32) {
    let inner = rect.shrink(5.);
    let spot = |i: u32, speed: f32, drift: f32| {
        let fall = (noise(i + 200) + t * speed * (0.7 + 0.6 * noise(i + 300))).fract();
        let x = noise(i + 100) + drift * (t * 0.6 + i as f32).sin();
        inner.min + vec2(inner.width() * x.rem_euclid(1.), inner.height() * fall)
    };
    match season {
        Season::Winter => {
            for i in 0..34 {
                p.circle_filled(
                    spot(i, 0.055, 0.025),
                    (1. + 1.5 * noise(i)) * unit,
                    Color32::from_white_alpha(225),
                );
            }
        }
        Season::Spring | Season::Autumn => {
            let tints = if season == Season::Spring {
                [0xf7bfd0, 0xfad7e0, 0xf3a7bf]
            } else {
                [0xd9793a, 0xe0a13c, 0xb9512e]
            };
            for i in 0..14 {
                let at = spot(i, 0.045, 0.05);
                let a = t * (0.8 + noise(i)) + i as f32;
                let (u, v) = (Vec2::angled(a), Vec2::angled(a + PI * 0.5));
                let r = (2.6 + 1.6 * noise(i + 40)) * unit;
                p.add(Shape::convex_polygon(
                    vec![at + u * r, at + v * r * 0.55, at - u * r, at - v * r * 0.55],
                    color(tints[i as usize % 3]).gamma_multiply(0.9),
                    Stroke::NONE,
                ));
            }
        }
        Season::Summer if night > 0.5 => {
            for i in 0..12 {
                let at = inner.min
                    + vec2(
                        inner.width()
                            * (noise(i) + 0.05 * (t * 0.5 + i as f32).sin()).clamp(0., 1.),
                        inner.height()
                            * (0.5 + 0.4 * noise(i + 50) + 0.04 * (t * 0.8 + i as f32).cos()),
                    );
                let glow = (0.5 + 0.5 * (t * 1.6 + 2.4 * i as f32).sin()).powi(2);
                p.circle_filled(at, 5. * unit, color(0xe9f39a).gamma_multiply(0.22 * glow));
                p.circle_filled(at, 1.5 * unit, color(0xf6fbc4).gamma_multiply(glow));
            }
        }
        Season::Summer => {
            for i in 0..2 {
                let a = t * 0.35 + i as f32 * 2.6;
                let at = rect.min
                    + rect.size() * vec2(0.5 + 0.4 * a.sin(), 0.5 + 0.12 * (a * 2.3).cos());
                let flap = 0.25 + 0.75 * (t * 9. + i as f32).sin().abs();
                let tint = color([0xf4b860, 0xb9a3ee][i]);
                for side in [-1., 1.] {
                    for (dy, k) in [(-1.6, 1.), (1.8, 0.72)] {
                        p.add(Shape::ellipse_filled(
                            at + vec2(side * 3.2 * flap, dy) * unit,
                            vec2(3.4 * flap, 3.) * k * unit,
                            tint,
                        ));
                    }
                }
                p.line_segment(
                    [at - vec2(0., 4.) * unit, at + vec2(0., 4.) * unit],
                    Stroke::new(1.3 * unit, color(0x3b2f2a)),
                );
            }
        }
    }
}

/// Where a decoration stands, and how large one block is.
fn place(decor: Decor) -> (f32, f32, f32) {
    match decor {
        Decor::Windmill => (0.8, 0.73, 4.5),
        Decor::Fir => (0.12, 0.76, 4.8),
        Decor::Lantern => (0.94, 0.8, 3.6),
        Decor::Mushroom => (0.265, 0.8, 4.2),
        Decor::Pond => (0.82, 0.875, 4.),
        Decor::Campfire => (0.15, 0.93, 4.1),
        Decor::Books => (0.655, 0.96, 4.4),
        Decor::Rainbow => (0.42, 0.72, 4.),
    }
}

/// One decoration for the shop, centred in its cell.
pub(super) fn decor_icon(p: &Painter, rect: Rect, decor: Decor, now: i64, t: f32) {
    let (size, foot) = match decor {
        Decor::Windmill => (13.5, 0.98),
        Decor::Fir => (12.5, 0.96),
        Decor::Lantern => (10., 0.96),
        Decor::Mushroom => (9.5, 0.92),
        Decor::Pond => (13.5, 0.56),
        Decor::Campfire => (8., 0.82),
        Decor::Books => (7., 0.78),
        Decor::Rainbow => (1., 0.5),
    };
    let side = rect.width().min(rect.height());
    if decor == Decor::Rainbow {
        let centre = rect.center() + vec2(0., side * 0.3);
        for (i, c) in [0xe8705f, 0xf2a154, 0xf4d06a, 0x7cc08a, 0x6aa9d8]
            .into_iter()
            .enumerate()
        {
            let r = side * (0.5 - 0.075 * i as f32);
            let arc = (0..=28)
                .map(|k| centre + Vec2::angled(PI + PI * k as f32 / 28.) * r)
                .collect();
            p.add(Shape::line(arc, Stroke::new(side * 0.08, color(c))));
        }
        return;
    }
    let at = pos2(rect.center().x, rect.top() + rect.height() * foot);
    paint_decor(p, decor, at, side / size, t, Air::at(now, false), 0.);
}

fn paint_decor(p: &Painter, decor: Decor, at: Pos2, size: f32, t: f32, air: Air, night: f32) {
    let winter = air.season() == Season::Winter;
    if decor == Decor::Pond {
        pond(p, at, size, t, winter);
        return;
    }
    let glow = |y: f32, r: f32, tint: u32| {
        for k in 1..=4 {
            p.circle_filled(
                at - vec2(0., y * size),
                r * size * k as f32 / 4.,
                color(tint).gamma_multiply(0.05 + 0.05 * night),
            );
        }
    };
    p.add(Shape::ellipse_filled(
        at,
        vec2(3.4, 0.9) * size,
        Color32::from_black_alpha(34),
    ));
    match decor {
        Decor::Lantern => glow(4.6, 6., 0xffd98a),
        Decor::Campfire => glow(2.2, 7. + 0.4 * (t * 9.).sin(), 0xffa850),
        _ => {}
    }
    let mut cam = Camera::new(at, size, -0.42, 1.);
    match decor {
        Decor::Books => {
            for (i, (x, w, tint)) in [(0., 5.2, RED), (0.35, 4.7, 0x2f86a6), (-0.2, 4.2, 0xd9a53c)]
                .into_iter()
                .enumerate()
            {
                let y = i as f32 * 1.25;
                cam.block([x, y + 0.14, 0.], [w, 0.28, 3.6], tint);
                cam.block([x + 0.15, y + 0.6, 0.], [w - 0.4, 0.66, 3.3], SNOW);
                cam.block([x, y + 1.08, 0.], [w, 0.28, 3.6], tint);
                cam.block([x - w * 0.5 + 0.12, y + 0.6, 0.], [0.24, 0.7, 3.6], tint);
            }
        }
        Decor::Lantern => {
            let slab: [(V, V, u32); 7] = [
                ([0., 0.4, 0.], [3.6, 0.8, 3.6], STONE),
                ([0., 2., 0.], [1.3, 2.4, 1.3], 0x8b9693),
                ([0., 3.5, 0.], [3., 0.6, 3.], STONE),
                ([0., 4.7, 0.], [2., 1.8, 2.], 0xffdf8a),
                ([0., 5.9, 0.], [4.2, 0.6, 4.2], 0x7d8885),
                ([0., 6.5, 0.], [2.7, 0.6, 2.7], STONE),
                ([0., 7.2, 0.], [0.9, 0.8, 0.9], 0x8b9693),
            ];
            for (pos, size, tint) in slab {
                cam.block(pos, size, tint);
            }
            if winter {
                cam.block([0., 6.3, 0.], [4., 0.25, 4.], SNOW);
            }
        }
        Decor::Mushroom => {
            cam.block([0., 1.7, 0.], [3.2, 3.4, 3.2], 0xf8e9bc);
            cam.block([-0.4, 1., 1.65], [1.2, 2., 0.2], 0x8a5a34);
            cam.block([0.95, 2.1, 1.65], [0.7, 0.7, 0.2], 0xffd98a);
            for (y, w) in [(3.9, 6.8), (5., 5.6), (6., 3.6)] {
                cam.block([0., y, 0.], [w, 1.1, w], RED);
            }
            for dot in [
                [2.1, 4.1, 3.4],
                [-1.7, 3.8, 3.4],
                [0.6, 5.1, 2.8],
                [-2.8, 5., 1.2],
                [-0.5, 6.6, 0.6],
                [1.7, 5.6, 1.6],
            ] {
                cam.cube(dot, 0.85, SNOW);
            }
            if winter {
                cam.block([0., 6.65, 0.], [3.2, 0.3, 3.2], SNOW);
            }
        }
        Decor::Campfire => {
            for i in 0..10 {
                let a = i as f32 * TAU / 10.;
                cam.cube([3.1 * a.cos(), 0.45, 3.1 * a.sin()], 1., STONE);
            }
            cam.block([0., 0.6, -0.3], [4., 0.8, 0.9], 0x7a4e2c);
            cam.block([0.2, 1.1, 0.2], [0.9, 0.8, 4.], 0x6a4325);
            for (i, (y, w, tint)) in [
                (1.9, 2., 0xee6a2c),
                (2.9, 1.5, 0xf79a35),
                (3.8, 1., 0xfcc65a),
                (4.6, 0.55, 0xffeaa6),
            ]
            .into_iter()
            .enumerate()
            {
                let k = i as f32;
                let sway = 0.13 * k * (t * 7. + k).sin();
                let w = w * (1. + 0.12 * (t * 11. + k * 2.).sin());
                cam.block([sway, y, 0.1 * k], [w, 1.1, w], tint);
            }
        }
        Decor::Fir => {
            cam.block([0., 0.9, 0.], [1.3, 1.8, 1.3], 0x7a4e2c);
            for (i, w) in [6.2, 5.2, 4.2, 3.2, 2.1, 1.1].into_iter().enumerate() {
                let y = 2.4 + i as f32 * 1.45;
                cam.block(
                    [0., y, 0.],
                    [w, 1.45, w],
                    if i % 2 == 0 { 0x2a7a58 } else { 0x31896a },
                );
                cam.block([0., y + 0.76, 0.], [w * 0.92, 0.22, w * 0.92], SNOW);
            }
            if air.month == 12 {
                for (i, spot) in [
                    [2., 2.6, 3.1],
                    [-2.2, 3.9, 2.6],
                    [0.6, 4., 2.6],
                    [1.3, 5.4, 2.1],
                    [-1., 6.8, 1.6],
                    [-3.1, 2.5, 1.2],
                ]
                .into_iter()
                .enumerate()
                {
                    let lit = (t * 2.2 + i as f32 * 1.9).sin() > -0.3;
                    let tint = [0xe5574a, 0xf5c451, 0x6fb7e8][i % 3];
                    cam.cube(spot, 0.7, if lit { tint } else { 0x9b8a5a });
                }
                cam.block([0., 11.3, 0.], [0.5, 1.7, 0.5], 0xffd257);
                cam.block([0., 11.4, 0.], [1.6, 0.5, 0.5], 0xffd257);
            }
        }
        Decor::Windmill => {
            for (y, h, w, tint) in [
                (1.4, 2.8, 4., 0xe9dfc8),
                (4., 2.6, 3.4, 0xf4ecd8),
                (6.6, 2.8, 2.9, SNOW),
                (8.5, 1., 3.5, RED),
                (9.4, 0.9, 2.1, 0xb23a2d),
            ] {
                cam.block([0., y, 0.], [w, h, w], tint);
            }
            cam.block([0., 1.1, 2.05], [1.2, 2.2, 0.2], 0x8a5a34);
            cam.block([0., 4.4, 1.75], [0.8, 0.9, 0.2], 0x6aa9c8);
            for arm in 0..4 {
                let a = t * 0.9 + arm as f32 * PI * 0.5;
                for k in 1..=9 {
                    let r = k as f32 * 0.55;
                    let at = [r * a.cos(), 7.4 + r * a.sin(), 2.3];
                    cam.cube(at, 0.55, 0x8a5a34);
                    if k > 2 {
                        let side = [at[0] - 0.55 * a.sin(), at[1] + 0.55 * a.cos(), 2.25];
                        cam.cube(side, 0.62, 0xfdfbf5);
                    }
                }
            }
            cam.cube([0., 7.4, 2.4], 0.9, 0xd9a53c);
        }
        Decor::Pond | Decor::Rainbow => {}
    }
    cam.paint(p);
}

fn pond(p: &Painter, at: Pos2, size: f32, t: f32, frozen: bool) {
    let oval = |k: f32, tint: Color32| Shape::ellipse_filled(at, vec2(9., 3.1) * size * k, tint);
    p.add(oval(1.1, color(if frozen { 0xb9ccd2 } else { 0x4b9b83 })));
    p.add(oval(1., color(if frozen { 0xcfe9f3 } else { 0x74bfd8 })));
    p.add(oval(0.7, color(if frozen { 0xe2f3f8 } else { 0x8bcfe3 })));
    if frozen {
        for (a, b) in [
            ((-4., -0.6), (-1., 0.7)),
            ((-1., 0.7), (2.6, -0.3)),
            ((1., 0.2), (2., 1.6)),
        ] {
            p.line_segment(
                [at + vec2(a.0, a.1) * size, at + vec2(b.0, b.1) * size],
                Stroke::new(0.18 * size, Color32::from_white_alpha(210)),
            );
        }
        return;
    }
    for i in 0..2 {
        let f = (t * 0.3 + i as f32 * 0.5).fract();
        p.add(Shape::ellipse_stroke(
            at + vec2(-2.4, 0.3) * size,
            vec2(3.6, 1.2) * size * f,
            Stroke::new(0.2 * size, Color32::WHITE.gamma_multiply(0.6 * (1. - f))),
        ));
    }
    for (x, y, k) in [(4., -0.6, 1.), (5.6, 0.7, 0.75)] {
        p.add(Shape::ellipse_filled(
            at + vec2(x, y) * size,
            vec2(1.5, 0.65) * size * k,
            color(0x3f9a68),
        ));
    }
    p.circle_filled(at + vec2(4.1, -1.1) * size, 0.55 * size, color(0xf3a7c0));
    p.circle_filled(at + vec2(4.1, -1.2) * size, 0.25 * size, color(0xffe7a5));
}
