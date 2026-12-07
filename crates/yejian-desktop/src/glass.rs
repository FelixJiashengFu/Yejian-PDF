//! Liquid Glass for egui.
//!
//! A mesh port of the look of Liquid Glass UI (<https://github.com/bilalgursen/liquid-glass>,
//! MIT) to `egui` shapes:
//!
//! - **Frost**: the scene backdrop under a heavy blur, sampled through the glass, with the
//!   reference shader's edge refraction (samples pulled towards the centre near the rim).
//! - **Body tint**: `frostCenter` → `frostEdge` radial gradient from the kit's light/dark tokens.
//! - **Light**: fresnel band along the rim, a top reflection, and the press light
//!   (`LIGHT`: 0.30 on light glass / 0.16 on dark, radius 0.9 × the longer side within
//!   36–180 pt, rising in ~0.24 s with a small overshoot, fading in ~0.42 s).
//! - **Rim**: a hairline lit from the top-left, whose far side keeps `MIRROR.bounce` = 0.6 of the
//!   lit side, over a soft dark outline.
//! - **Shadow**: a wide ambient drop shadow plus a tight contact shadow.
//! - **Springs**: the kit's analytic damped spring (`stepSpring`) and its `SPRINGS` constants.
//!
//! Additive light uses premultiplied colours with zero alpha, so it brightens what is beneath
//! without veiling it, as the kit's GLOW does.

use std::f32::consts::{FRAC_PI_2, PI};

use eframe::egui::{
    self, Color32, Context, CornerRadius, Id, Mesh, Pos2, Rect, Response, Shape, TextureId, Vec2,
    epaint::Vertex, pos2, vec2,
};

/// The textures glass samples when it rests on the scene backdrop.
#[derive(Clone, Copy, Debug)]
pub struct Backdrop {
    /// Heavily blurred, slightly saturated copy of the backdrop.
    pub frost: TextureId,
    /// The screen rect both textures are stretched over.
    pub screen: Rect,
}

fn backdrop_id() -> Id {
    Id::unique("yejian_glass_backdrop")
}

/// Publish (or clear) the backdrop for this frame's glass.
pub fn set_backdrop(ctx: &Context, backdrop: Option<Backdrop>) {
    ctx.data_mut(|d| match backdrop {
        Some(b) => {
            d.insert_temp(backdrop_id(), b);
        }
        None => {
            d.remove::<Backdrop>(backdrop_id());
        }
    });
}

/// The backdrop published for this frame, if a scene texture exists.
pub fn backdrop(ctx: &Context) -> Option<Backdrop> {
    ctx.data(|d| d.get_temp::<Backdrop>(backdrop_id()))
}

/// Which kind of glass a surface is. Each has its own tint cover, light and shadow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// Large resting surfaces (sidebars, drawers, dialogs): frosted and strongly tinted.
    Panel,
    /// Floating capsules and HUDs over pages or the backdrop.
    Float,
    /// Small glass inside glass: a selected segment, a thumb, a hovered button.
    Lens,
    /// A recessed track inside glass.
    Well,
}

/// One glass surface, ready to be turned into a [`Shape`] for a rect.
#[derive(Clone, Copy, Debug)]
pub struct Glass {
    pub surface: Surface,
    pub dark: bool,
    pub radius: f32,
    /// Tinted glass (in its own colour) instead of clear glass.
    pub tint: Option<Color32>,
    /// Shadow strength (0 = none, 1 = the surface's default).
    pub elevation: f32,
    /// Sample the frosted backdrop (only where a backdrop is published).
    pub frost: bool,
    /// Multiplies every layer: used to fade glass in and out.
    pub opacity: f32,
    /// 0..1 hover glow.
    pub hover: f32,
    /// 0..1 press light and where it landed.
    pub light: f32,
    pub light_at: Option<Pos2>,
    /// Override of how much of the backdrop the tint covers (dialogs over dense text).
    pub cover: Option<f32>,
}

impl Glass {
    pub fn new(surface: Surface, dark: bool) -> Self {
        let (radius, elevation, frost) = match surface {
            Surface::Panel => (22.0, 1.0, true),
            Surface::Float => (20.0, 1.0, false),
            Surface::Lens => (12.0, 0.6, false),
            Surface::Well => (10.0, 0.0, false),
        };
        Self {
            surface,
            dark,
            radius,
            tint: None,
            elevation,
            frost,
            opacity: 1.0,
            hover: 0.0,
            light: 0.0,
            light_at: None,
            cover: None,
        }
    }

    pub fn cover(mut self, c: f32) -> Self {
        self.cover = Some(c);
        self
    }

    pub fn radius(mut self, r: f32) -> Self {
        self.radius = r;
        self
    }

    pub fn tint(mut self, c: Color32) -> Self {
        self.tint = Some(c);
        self
    }

    pub fn elevation(mut self, e: f32) -> Self {
        self.elevation = e;
        self
    }

    pub fn frost(mut self, on: bool) -> Self {
        self.frost = on;
        self
    }

    pub fn opacity(mut self, o: f32) -> Self {
        self.opacity = o;
        self
    }

    pub fn hover(mut self, h: f32) -> Self {
        self.hover = h;
        self
    }

    pub fn lit(mut self, amount: f32, at: Option<Pos2>) -> Self {
        self.light = amount;
        self.light_at = at;
        self
    }

    /// All layers of this glass over `rect`, back to front.
    pub fn shape(&self, ctx: &Context, rect: Rect) -> Shape {
        if !rect.is_finite() || rect.width() < 1.0 || rect.height() < 1.0 || self.opacity <= 0.003 {
            return Shape::Noop;
        }
        let o = self.opacity.clamp(0.0, 1.0);
        let ppp = ctx.pixels_per_point().max(0.5);
        let aa = 1.0 / ppp;
        let min_half = 0.5 * rect.width().min(rect.height());
        let radius = self.radius.clamp(0.0, min_half);
        let band = (min_half * 0.5).clamp(3.0, 16.0);
        let mut out: Vec<Shape> = Vec::with_capacity(8);

        if self.elevation > 0.0 {
            self.shadows(rect, radius, o, &mut out);
        }

        // Ring insets for the body: anti-aliased edge, a dense rim band, then the interior.
        let mut ds: Vec<f32> = vec![
            -0.5 * aa,
            0.5 * aa,
            band * 0.25,
            band * 0.55,
            band,
            band * 1.6,
        ];
        let mut x = band * 1.6 + 22.0;
        while x < min_half && ds.len() < 16 {
            ds.push(x);
            x += 22.0;
        }
        ds.push(min_half);
        let mut insets: Vec<f32> = Vec::with_capacity(ds.len());
        for d in ds {
            let d = d.min(min_half);
            if insets.last().is_none_or(|last| d - *last > 0.2) {
                insets.push(d);
            }
        }
        let rings: Vec<Vec<(Pos2, Vec2)>> = insets.iter().map(|&d| ring(rect, radius, d)).collect();
        let edge = |i: usize| if i == 0 { 0.0 } else { 1.0 };
        let center = rect.center();

        // 1. Frost: the blurred backdrop, bent towards the centre at the rim.
        let bd = if self.frost && self.surface != Surface::Well && self.tint.is_none() {
            backdrop(ctx)
        } else {
            None
        };
        if let Some(b) = bd {
            let strength = (min_half * 0.22).clamp(2.0, 12.0);
            let sz = b.screen.size().max(vec2(1.0, 1.0));
            let mut mesh = Mesh::with_texture(b.frost);
            build_mesh(
                &mut mesh,
                &rings,
                |i, _p, _n| {
                    let a = (edge(i) * o * 255.0).round() as u8;
                    Color32::from_rgba_premultiplied(a, a, a, a)
                },
                |i, p, _n| {
                    let d = insets[i].max(0.0);
                    let e = (1.0 - d / band).clamp(0.0, 1.0).powi(3);
                    let to_c = center - p;
                    let len = to_c.length().max(1e-3);
                    let q = p + to_c / len * strength * e;
                    pos2((q.x - b.screen.min.x) / sz.x, (q.y - b.screen.min.y) / sz.y)
                },
            );
            out.push(Shape::mesh(mesh));
        }

        // 2. Body tint.
        let (c_center, c_edge, cover) = self.tint_colors(bd.is_some());
        let cover = self.cover.unwrap_or(cover);
        // The frostCenter → frostEdge gradient is tuned for small controls; large glass keeps
        // it to a band along the rim so its middle stays an even, clean sheet.
        let tint_span = match self.surface {
            Surface::Lens | Surface::Well => min_half,
            Surface::Panel | Surface::Float => min_half.min(band * 2.0),
        };
        {
            let mut mesh = Mesh::default();
            build_mesh(
                &mut mesh,
                &rings,
                |i, _p, _n| {
                    let t = smoothstep(0.0, 1.0, (insets[i].max(0.0) / tint_span).clamp(0.0, 1.0));
                    let c = lerp_rgb(c_edge, c_center, t);
                    let a = cover * edge(i) * o;
                    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], (a * 255.0).round() as u8)
                },
                |_, _, _| egui::epaint::WHITE_UV,
            );
            out.push(Shape::mesh(mesh));
        }

        // 3. Light: fresnel band, top reflection, hover glow and press light (additive).
        if self.surface == Surface::Well {
            // A recessed well is shaded from above instead.
            let mut mesh = Mesh::default();
            let shade = if self.dark { 0.20 } else { 0.07 };
            build_mesh(
                &mut mesh,
                &rings,
                |i, p, _n| {
                    let d = insets[i].max(0.0);
                    let rim = (1.0 - d / band).clamp(0.0, 1.0).powi(2);
                    let top = (1.0 - (p.y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
                    let a = shade * rim * (0.35 + 0.65 * top) * edge(i) * o;
                    Color32::from_black_alpha((a * 255.0).round() as u8)
                },
                |_, _, _| egui::epaint::WHITE_UV,
            );
            out.push(Shape::mesh(mesh));
        } else {
            let (fres_k, top_k) = self.light_constants();
            let hover_k = if self.dark { 0.05 } else { 0.07 } * self.hover.clamp(0.0, 1.0);
            let press_k = if self.dark { 0.16 } else { 0.30 } * self.light.clamp(0.0, 1.2);
            let press_r = (0.9 * rect.width().max(rect.height())).clamp(36.0, 180.0);
            let top_h = (rect.height() * 0.55).clamp(1.0, 140.0);
            let at = self.light_at.unwrap_or(center);
            let mut mesh = Mesh::default();
            build_mesh(
                &mut mesh,
                &rings,
                |i, p, _n| {
                    let d = insets[i].max(0.0);
                    let fres = (1.0 - d / band).clamp(0.0, 1.0).powi(2) * fres_k;
                    let top = (1.0 - (p.y - rect.top()) / top_h).clamp(0.0, 1.0).powf(1.6) * top_k;
                    let press = if press_k > 0.0 {
                        let l = (1.0 - (p - at).length() / press_r).clamp(0.0, 1.0);
                        press_k * l * l * (3.0 - 2.0 * l)
                    } else {
                        0.0
                    };
                    let v = ((fres + top + hover_k + press) * edge(i) * o).clamp(0.0, 0.9);
                    let c = (v * 255.0).round() as u8;
                    Color32::from_rgba_premultiplied(c, c, c, 0)
                },
                |_, _, _| egui::epaint::WHITE_UV,
            );
            out.push(Shape::mesh(mesh));
        }

        // 4. Outline: a soft dark hairline just outside the glass, heavier underneath.
        let outline_k = self.outline_alpha();
        if outline_k > 0.0 {
            let ds = [-1.1 - 0.5 * aa, -0.3, 0.45];
            let rs: Vec<_> = ds.iter().map(|&d| ring(rect, radius, d)).collect();
            let mut mesh = Mesh::default();
            build_mesh(
                &mut mesh,
                &rs,
                |i, _p, n| {
                    let k = n.dot(LIGHT_DIR);
                    let under = 1.0 + 0.6 * (-k).max(0.0);
                    let a = if i == 1 { outline_k * under * o } else { 0.0 };
                    Color32::from_black_alpha((a.clamp(0.0, 1.0) * 255.0).round() as u8)
                },
                |_, _, _| egui::epaint::WHITE_UV,
            );
            out.push(Shape::mesh(mesh));
        }

        // 5. Rim: lit from the top-left, the far side at 0.6 of the lit side (MIRROR.bounce).
        let rim_k = self.rim_alpha();
        if rim_k > 0.0 {
            let rim_w = 1.15;
            let ds = [-0.5 * aa, 0.5 * aa, rim_w, rim_w + 1.2 * aa + 0.4];
            let rs: Vec<_> = ds.iter().map(|&d| ring(rect, radius, d)).collect();
            let well = self.surface == Surface::Well;
            let mut mesh = Mesh::default();
            build_mesh(
                &mut mesh,
                &rs,
                |i, _p, n| {
                    let mut k = n.dot(LIGHT_DIR);
                    if well {
                        k = -k;
                    }
                    let lit = if k > 0.0 {
                        k.powf(0.7)
                    } else {
                        0.6 * (-k).powf(0.7)
                    };
                    let shape_a = match i {
                        1 => 1.0,
                        2 => 0.55,
                        _ => 0.0,
                    };
                    let a = (0.16 + 0.84 * lit) * rim_k * shape_a * o;
                    Color32::from_white_alpha((a.clamp(0.0, 1.0) * 255.0).round() as u8)
                },
                |_, _, _| egui::epaint::WHITE_UV,
            );
            out.push(Shape::mesh(mesh));
        }

        Shape::Vec(out)
    }

    fn shadows(&self, rect: Rect, radius: f32, o: f32, out: &mut Vec<Shape>) {
        let e = self.elevation.clamp(0.0, 2.0);
        let (off, blur) = match self.surface {
            Surface::Panel => (12.0, 38.0),
            Surface::Float => (10.0, 30.0),
            Surface::Lens => (3.0, 10.0),
            Surface::Well => return,
        };
        let (wide, contact) = match (self.surface, self.dark) {
            (Surface::Lens, false) => (0.22, 0.16),
            (_, false) => (0.15, 0.10),
            (_, true) => (0.46, 0.34),
        };
        let cr = CornerRadius::same(radius.round().clamp(0.0, 255.0) as u8);
        let wide_shadow = egui::Shadow {
            offset: [0, (off * e).round().clamp(0.0, 127.0) as i8],
            blur: (blur * e.sqrt()).round().clamp(0.0, 255.0) as u8,
            spread: 0,
            color: Color32::from_black_alpha((wide * e.min(1.4) * o * 255.0).round() as u8),
        };
        let contact_shadow = egui::Shadow {
            offset: [0, 1],
            blur: if self.surface == Surface::Lens { 2 } else { 4 },
            spread: 0,
            color: Color32::from_black_alpha((contact * e.min(1.0) * o * 255.0).round() as u8),
        };
        out.push(wide_shadow.as_shape(rect, cr).into());
        out.push(contact_shadow.as_shape(rect, cr).into());
    }

    /// Centre colour, edge colour and how much of the backdrop the tint covers.
    fn tint_colors(&self, frosted: bool) -> ([u8; 3], [u8; 3], f32) {
        if let Some(t) = self.tint {
            let base = [t.r(), t.g(), t.b()];
            return (lerp_rgb(base, [255, 255, 255], 0.12), base, 0.94);
        }
        match (self.surface, self.dark) {
            // Light tokens: frostCenter #f9fafc, frostEdge #e2e4e9 (brightened for large glass).
            (Surface::Panel, false) => (
                [251, 251, 253],
                [238, 239, 243],
                if frosted { 0.74 } else { 0.88 },
            ),
            (Surface::Float, false) => (
                [246, 246, 249],
                [232, 233, 238],
                if frosted { 0.62 } else { 0.78 },
            ),
            (Surface::Lens, false) => ([255, 255, 255], [246, 247, 250], 0.92),
            (Surface::Well, false) => ([0, 0, 0], [0, 0, 0], 0.055),
            // Dark tokens: frostCenter #2a2c31, frostEdge #1c1d21.
            (Surface::Panel, true) => (
                [44, 46, 52],
                [26, 27, 31],
                if frosted { 0.64 } else { 0.88 },
            ),
            (Surface::Float, true) => (
                [46, 48, 54],
                [28, 29, 34],
                if frosted { 0.55 } else { 0.78 },
            ),
            (Surface::Lens, true) => ([104, 106, 116], [74, 76, 86], 0.46),
            (Surface::Well, true) => ([255, 255, 255], [255, 255, 255], 0.06),
        }
    }

    fn light_constants(&self) -> (f32, f32) {
        if self.tint.is_some() {
            return (0.16, 0.20);
        }
        match (self.surface, self.dark) {
            (Surface::Panel, false) => (0.16, 0.14),
            (Surface::Panel, true) => (0.07, 0.045),
            (Surface::Float, false) => (0.22, 0.26),
            (Surface::Float, true) => (0.09, 0.07),
            (Surface::Lens, false) => (0.28, 0.30),
            (Surface::Lens, true) => (0.12, 0.10),
            (Surface::Well, _) => (0.0, 0.0),
        }
    }

    fn rim_alpha(&self) -> f32 {
        if self.tint.is_some() {
            return if self.dark { 0.42 } else { 0.55 };
        }
        match (self.surface, self.dark) {
            (Surface::Panel, false) => 0.92,
            (Surface::Panel, true) => 0.30,
            (Surface::Float, false) => 0.95,
            (Surface::Float, true) => 0.36,
            (Surface::Lens, false) => 1.0,
            (Surface::Lens, true) => 0.42,
            (Surface::Well, false) => 0.75,
            (Surface::Well, true) => 0.10,
        }
    }

    fn outline_alpha(&self) -> f32 {
        if self.tint.is_some() {
            return if self.dark { 0.38 } else { 0.14 };
        }
        match (self.surface, self.dark) {
            (Surface::Panel, false) => 0.08,
            (Surface::Panel, true) => 0.50,
            (Surface::Float, false) => 0.10,
            (Surface::Float, true) => 0.55,
            (Surface::Lens, false) => 0.13,
            (Surface::Lens, true) => 0.45,
            (Surface::Well, _) => 0.0,
        }
    }
}

/// Light falls from the top-left (outward normals facing it are lit).
const LIGHT_DIR: Vec2 = Vec2 {
    x: -0.420_084,
    y: -0.907_484,
};

/// Points per rounded corner; every ring has `4 * CORNER_POINTS` points so rings line up.
const CORNER_POINTS: usize = 10;

/// The outline of `rect` with corner `radius`, inset by `d` (negative = outset), with outward normals.
fn ring(rect: Rect, radius: f32, d: f32) -> Vec<(Pos2, Vec2)> {
    let max_inset = 0.5 * rect.width().min(rect.height());
    let d = d.min(max_inset);
    let rr = rect.shrink(d);
    let r = (radius - d)
        .max(0.0)
        .min(0.5 * rr.width().max(0.0))
        .min(0.5 * rr.height().max(0.0));
    let corners = [
        (pos2(rr.left() + r, rr.top() + r), PI),
        (pos2(rr.right() - r, rr.top() + r), 1.5 * PI),
        (pos2(rr.right() - r, rr.bottom() - r), 0.0),
        (pos2(rr.left() + r, rr.bottom() - r), FRAC_PI_2),
    ];
    let mut out = Vec::with_capacity(4 * CORNER_POINTS);
    for (c, a0) in corners {
        for i in 0..CORNER_POINTS {
            let a = a0 + FRAC_PI_2 * i as f32 / (CORNER_POINTS - 1) as f32;
            let n = vec2(a.cos(), a.sin());
            out.push((c + n * r, n));
        }
    }
    out
}

/// Triangulate consecutive rings into `mesh`, colouring and mapping each vertex.
fn build_mesh(
    mesh: &mut Mesh,
    rings: &[Vec<(Pos2, Vec2)>],
    color: impl Fn(usize, Pos2, Vec2) -> Color32,
    uv: impl Fn(usize, Pos2, Vec2) -> Pos2,
) {
    let Some(first) = rings.first() else {
        return;
    };
    let n = first.len();
    let base = mesh.vertices.len() as u32;
    mesh.reserve_vertices(n * rings.len());
    mesh.reserve_triangles(2 * n * rings.len().saturating_sub(1));
    for (i, ring) in rings.iter().enumerate() {
        for &(p, nrm) in ring {
            mesh.vertices.push(Vertex {
                pos: p,
                uv: uv(i, p, nrm),
                color: color(i, p, nrm),
            });
        }
    }
    for i in 0..rings.len().saturating_sub(1) {
        let r0 = base + (i * n) as u32;
        let r1 = base + ((i + 1) * n) as u32;
        for j in 0..n {
            let j1 = (j + 1) % n;
            let (a, b) = (r0 + j as u32, r0 + j1 as u32);
            let (c, d) = (r1 + j1 as u32, r1 + j as u32);
            mesh.add_triangle(a, b, c);
            mesh.add_triangle(a, c, d);
        }
    }
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let l = |x: u8, y: u8| {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [l(a[0], b[0]), l(a[1], b[1]), l(a[2], b[2])]
}

/// Mix two colours in gamma space (alpha included).
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        l(a.r(), b.r()),
        l(a.g(), b.g()),
        l(a.b(), b.b()),
        l(a.a(), b.a()),
    )
}

// ---------------------------------------------------------------------------------------------
// Springs
// ---------------------------------------------------------------------------------------------

/// Damped spring: `omega` = speed (rad/s), `zeta` = damping ratio (< 1 bounces).
#[derive(Clone, Copy, Debug)]
pub struct SpringParams {
    pub omega: f32,
    pub zeta: f32,
}

/// The kit's springs (`SPRINGS` in its engine), plus the press light's rise and fade.
pub mod springs {
    use super::SpringParams;

    pub const PRESS: SpringParams = SpringParams {
        omega: 16.0,
        zeta: 0.6,
    };
    /// Hover width and height bounce out of phase: the glass wobbles like a drop.
    pub const HOVER_X: SpringParams = SpringParams {
        omega: 17.0,
        zeta: 0.42,
    };
    pub const HOVER_Y: SpringParams = SpringParams {
        omega: 12.0,
        zeta: 0.34,
    };
    /// A lens sliding to the newly selected option.
    pub const SLIDE: SpringParams = SpringParams {
        omega: 14.0,
        zeta: 0.75,
    };
    /// A dragged lens following the pointer.
    pub const DRAG: SpringParams = SpringParams {
        omega: 40.0,
        zeta: 0.999,
    };
    /// Press light: peaks in ~0.24 s with a ~20 % overshoot.
    pub const LIGHT_RISE: SpringParams = SpringParams {
        omega: 14.7,
        zeta: 0.46,
    };
    /// Press light: sinks back in ~0.42 s without bounce.
    pub const LIGHT_FADE: SpringParams = SpringParams {
        omega: 11.3,
        zeta: 1.0,
    };
}

#[derive(Clone, Copy, Debug)]
struct SpringState {
    x: f32,
    v: f32,
    t: f64,
}

/// Port of the kit's `stepSpring`: exact for any `dt`. Returns true while moving.
fn step_spring(s: &mut SpringState, target: f32, p: SpringParams, dt: f32) -> bool {
    let d = s.x - target;
    if p.zeta > 0.9995 {
        let b = s.v + p.omega * d;
        let e = (-p.omega * dt).exp();
        s.x = target + (d + b * dt) * e;
        s.v = (s.v - p.omega * b * dt) * e;
    } else {
        let wd = p.omega * (1.0 - p.zeta * p.zeta).sqrt();
        let b = (s.v + p.zeta * p.omega * d) / wd;
        let e = (-p.zeta * p.omega * dt).exp();
        let (sin, cos) = (wd * dt).sin_cos();
        let x = (d * cos + b * sin) * e;
        s.x = target + x;
        s.v = e * wd * (b * cos - d * sin) - p.zeta * p.omega * x;
    }
    // Thresholds scale with the target so pixel springs do not idle on an invisible tail.
    let scale = target.abs().max(1.0);
    let settled = (s.x - target).abs() < 5e-4 * scale && s.v.abs() < 0.005 * scale;
    if settled {
        s.x = target;
        s.v = 0.0;
    }
    !settled
}

/// Drive the spring stored under `id` towards `target` and return its value this frame.
/// The first call starts at rest on the target. Requests repaints while the spring moves.
pub fn spring(ctx: &Context, id: Id, target: f32, params: SpringParams) -> f32 {
    let now = ctx.input(|i| i.time);
    let mut s = ctx
        .data(|d| d.get_temp::<SpringState>(id))
        .unwrap_or(SpringState {
            x: target,
            v: 0.0,
            t: now,
        });
    let dt = ((now - s.t) as f32).clamp(0.0, 0.5);
    s.t = now;
    let moving = if dt > 0.0 {
        step_spring(&mut s, target, params, dt)
    } else {
        (s.x - target).abs() > 1e-4 || s.v.abs() > 1e-4
    };
    ctx.data_mut(|d| d.insert_temp(id, s));
    if moving {
        ctx.request_repaint();
    }
    s.x
}

/// The press light of an interactive glass: how much (0..~1.2) and where it landed.
pub fn press_light(ctx: &Context, resp: &Response) -> (f32, Option<Pos2>) {
    let id = resp.id.with("glass_press_at");
    let pressed = resp.is_pointer_button_down_on();
    if pressed && let Some(p) = resp.interact_pointer_pos() {
        ctx.data_mut(|d| d.insert_temp(id, p));
    }
    let at = ctx.data(|d| d.get_temp::<Pos2>(id));
    let amount = spring(
        ctx,
        resp.id.with("glass_press_light"),
        if pressed { 1.0 } else { 0.0 },
        if pressed {
            springs::LIGHT_RISE
        } else {
            springs::LIGHT_FADE
        },
    );
    (amount.max(0.0), at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_settles_on_target() {
        let mut s = SpringState {
            x: 0.0,
            v: 0.0,
            t: 0.0,
        };
        let mut moving = true;
        for _ in 0..600 {
            moving = step_spring(&mut s, 1.0, springs::SLIDE, 1.0 / 60.0);
            if !moving {
                break;
            }
        }
        assert!(!moving);
        assert_eq!(s.x, 1.0);
    }

    #[test]
    fn underdamped_spring_overshoots() {
        let mut s = SpringState {
            x: 0.0,
            v: 0.0,
            t: 0.0,
        };
        let mut peak = 0.0f32;
        for _ in 0..120 {
            step_spring(&mut s, 1.0, springs::HOVER_Y, 1.0 / 60.0);
            peak = peak.max(s.x);
        }
        assert!(
            peak > 1.05,
            "hover spring should wobble past its target, peak {peak}"
        );
    }

    #[test]
    fn rings_line_up() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(120.0, 40.0));
        let a = ring(r, 20.0, 0.0);
        let b = ring(r, 20.0, 20.0);
        assert_eq!(a.len(), b.len());
        // The innermost ring of a 40-high capsule collapses onto its centre line.
        assert!(b.iter().all(|(p, _)| (p.y - 20.0).abs() < 1e-3));
        // Points of the outer ring stay on the rect.
        assert!(a.iter().all(|(p, _)| r.expand(1e-3).contains(*p)));
    }

    #[test]
    fn glass_shape_is_empty_for_degenerate_rects() {
        let ctx = Context::default();
        let g = Glass::new(Surface::Float, false);
        let shape = g.shape(&ctx, Rect::from_min_size(pos2(0.0, 0.0), vec2(0.5, 10.0)));
        assert!(matches!(shape, Shape::Noop));
    }
}
