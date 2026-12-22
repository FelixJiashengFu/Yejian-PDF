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

use std::collections::HashMap;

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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
        let min_half = 0.5 * rect.width().min(rect.height());
        let radius = self.radius.clamp(0.0, min_half);
        let bd = if self.frost && self.surface != Surface::Well && self.tint.is_none() {
            backdrop(ctx)
        } else {
            None
        };
        let key = self.cache_key(rect, ppp, radius, o, bd);
        let pass = ctx.cumulative_pass_nr();

        if let Some(cached) = ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<GlassMeshCache>(mesh_cache_id())
                .get(&key, pass)
        }) {
            return cached;
        }

        let built = self.build_shape(rect, ppp, min_half, radius, o, bd);
        ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<GlassMeshCache>(mesh_cache_id())
                .insert(key, built.clone(), pass);
        });
        built
    }

    fn cache_key(
        &self,
        rect: Rect,
        ppp: f32,
        radius: f32,
        o: f32,
        bd: Option<Backdrop>,
    ) -> GlassCacheKey {
        let elevation_q = if self.elevation <= 0.0 {
            0
        } else {
            quantize(self.elevation.clamp(0.0, 2.0), 1024.0).max(1)
        };
        let (hover_q, light_q, light_at_q) = if self.surface == Surface::Well {
            (0, 0, None)
        } else {
            let hover_q = quantize(self.hover.clamp(0.0, 1.0), 1024.0);
            let light_q = if self.light <= 0.0 {
                0
            } else {
                quantize(self.light.clamp(0.0, 1.2), 1024.0).max(1)
            };
            let light_at_q = if light_q > 0 {
                self.light_at
                    .map(|p| [quantize(p.x, 16.0), quantize(p.y, 16.0)])
            } else {
                None
            };
            (hover_q, light_q, light_at_q)
        };
        GlassCacheKey {
            rect: quantize_rect(rect),
            ppp: quantize(ppp, 256.0),
            surface: self.surface,
            dark: self.dark,
            radius: quantize(radius, 16.0),
            tint: self.tint,
            elevation: elevation_q,
            frost: self.frost,
            backdrop: bd.map(|b| BackdropKey {
                frost: b.frost,
                screen: quantize_rect(b.screen),
            }),
            opacity: quantize(o, 1024.0),
            hover: hover_q,
            light: light_q,
            light_at: light_at_q,
            cover: self.cover.map(|c| quantize(c, 1024.0)),
        }
    }

    fn build_shape(
        &self,
        rect: Rect,
        ppp: f32,
        min_half: f32,
        radius: f32,
        o: f32,
        bd: Option<Backdrop>,
    ) -> Shape {
        let aa = 1.0 / ppp;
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
        let rings: Vec<[(Pos2, Vec2); RING_POINTS]> =
            insets.iter().map(|&d| ring(rect, radius, d)).collect();
        let edge = |i: usize| if i == 0 { 0.0 } else { 1.0 };
        let center = rect.center();

        // 1. Frost: the blurred backdrop, bent towards the centre at the rim.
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
            let rs = [-1.1 - 0.5 * aa, -0.3, 0.45].map(|d| ring(rect, radius, d));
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
            let rs =
                [-0.5 * aa, 0.5 * aa, rim_w, rim_w + 1.2 * aa + 0.4].map(|d| ring(rect, radius, d));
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
            return (lerp_rgb(base, [255, 255, 255], 0.045), base, 0.98);
        }
        match (self.surface, self.dark) {
            // Porcelain and a very subtle green edge.
            (Surface::Panel, false) => (
                [253, 252, 247],
                [231, 238, 235],
                if frosted { 0.74 } else { 0.88 },
            ),
            (Surface::Float, false) => (
                [251, 251, 246],
                [231, 238, 234],
                if frosted { 0.76 } else { 0.86 },
            ),
            (Surface::Lens, false) => ([255, 255, 255], [246, 247, 250], 0.92),
            (Surface::Well, false) => ([0, 0, 0], [0, 0, 0], 0.055),
            // Deep blue-green glass in low light.
            (Surface::Panel, true) => (
                [32, 46, 52],
                [16, 29, 36],
                if frosted { 0.64 } else { 0.88 },
            ),
            (Surface::Float, true) => (
                [33, 47, 53],
                [17, 30, 36],
                if frosted { 0.80 } else { 0.90 },
            ),
            (Surface::Lens, true) => ([80, 105, 111], [55, 76, 82], 0.46),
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

/// Maximum number of cached Liquid Glass shapes retained per `egui::Context`.
const MAX_CACHE_ENTRIES: usize = 128;
/// Evict unused cached shapes after this many egui passes without a hit.
const MAX_IDLE_PASSES: u64 = 120;

fn mesh_cache_id() -> Id {
    Id::unique("yejian_glass_mesh_cache")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct BackdropKey {
    frost: TextureId,
    screen: [i32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GlassCacheKey {
    rect: [i32; 4],
    ppp: i32,
    surface: Surface,
    dark: bool,
    radius: i32,
    tint: Option<Color32>,
    elevation: i32,
    frost: bool,
    backdrop: Option<BackdropKey>,
    opacity: i32,
    hover: i32,
    light: i32,
    light_at: Option<[i32; 2]>,
    cover: Option<i32>,
}

#[derive(Clone)]
struct CachedGlassShape {
    shape: Shape,
    last_used_seq: u64,
    last_used_pass: u64,
}

#[derive(Clone, Default)]
struct GlassMeshCache {
    entries: HashMap<GlassCacheKey, CachedGlassShape>,
    access_seq: u64,
    last_prune_pass: u64,
    #[cfg(test)]
    hits: usize,
    #[cfg(test)]
    misses: usize,
}

impl GlassMeshCache {
    fn get(&mut self, key: &GlassCacheKey, pass: u64) -> Option<Shape> {
        if let Some(entry) = self.entries.get_mut(key) {
            self.access_seq = self.access_seq.wrapping_add(1);
            entry.last_used_seq = self.access_seq;
            entry.last_used_pass = pass;
            #[cfg(test)]
            {
                self.hits += 1;
            }
            Some(entry.shape.clone())
        } else {
            #[cfg(test)]
            {
                self.misses += 1;
            }
            None
        }
    }

    fn insert(&mut self, key: GlassCacheKey, shape: Shape, pass: u64) {
        if pass > self.last_prune_pass {
            self.last_prune_pass = pass;
            self.entries
                .retain(|_, entry| pass.saturating_sub(entry.last_used_pass) <= MAX_IDLE_PASSES);
        }
        if !self.entries.contains_key(&key) {
            while self.entries.len() >= MAX_CACHE_ENTRIES {
                let Some(evict_key) = self
                    .entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.last_used_seq)
                    .map(|(k, _)| *k)
                else {
                    break;
                };
                self.entries.remove(&evict_key);
            }
        }
        self.access_seq = self.access_seq.wrapping_add(1);
        self.entries.insert(
            key,
            CachedGlassShape {
                shape,
                last_used_seq: self.access_seq,
                last_used_pass: pass,
            },
        );
    }
}

fn quantize(v: f32, scale: f32) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    (v * scale).round() as i32
}

fn quantize_rect(rect: Rect) -> [i32; 4] {
    [
        quantize(rect.min.x, 16.0),
        quantize(rect.min.y, 16.0),
        quantize(rect.max.x, 16.0),
        quantize(rect.max.y, 16.0),
    ]
}

/// Light falls from the top-left (outward normals facing it are lit).
const LIGHT_DIR: Vec2 = Vec2 {
    x: -0.420_084,
    y: -0.907_484,
};

/// Points per rounded corner; every ring has `4 * CORNER_POINTS` points so rings line up.
const CORNER_POINTS: usize = 10;
const RING_POINTS: usize = 4 * CORNER_POINTS;

/// Compile-time `sin` and `cos` on `[0, FRAC_PI_2]` using a Taylor series in `f64`.
const fn const_sin_cos_q1(x: f64) -> (f64, f64) {
    let x2 = x * x;
    let mut sin = x;
    let mut cos = 1.0;
    let mut sin_term = x;
    let mut cos_term = 1.0;
    let mut k = 1u32;
    while k <= 12 {
        let k2 = (2 * k) as f64;
        cos_term = -cos_term * x2 / ((k2 - 1.0) * k2);
        cos += cos_term;
        sin_term = -sin_term * x2 / (k2 * (k2 + 1.0));
        sin += sin_term;
        k += 1;
    }
    (sin, cos)
}

/// Precomputed unit-circle outward normals for the four rounded corners:
/// top-left (`PI..1.5*PI`), top-right (`1.5*PI..2*PI`),
/// bottom-right (`0..0.5*PI`), bottom-left (`0.5*PI..PI`).
const CORNER_NORMALS: [[Vec2; CORNER_POINTS]; 4] = {
    let mut table = [[Vec2 { x: 0.0, y: 0.0 }; CORNER_POINTS]; 4];
    let mut i = 0;
    while i < CORNER_POINTS {
        let (s, c) = if i == 0 {
            (0.0, 1.0)
        } else if i + 1 == CORNER_POINTS {
            (1.0, 0.0)
        } else {
            let theta = std::f64::consts::FRAC_PI_2 * (i as f64) / ((CORNER_POINTS - 1) as f64);
            const_sin_cos_q1(theta)
        };
        let s = s as f32;
        let c = c as f32;
        table[0][i] = Vec2 { x: -c, y: -s };
        table[1][i] = Vec2 { x: s, y: -c };
        table[2][i] = Vec2 { x: c, y: s };
        table[3][i] = Vec2 { x: -s, y: c };
        i += 1;
    }
    table
};

/// The outline of `rect` with corner `radius`, inset by `d` (negative = outset), with outward normals.
fn ring(rect: Rect, radius: f32, d: f32) -> [(Pos2, Vec2); RING_POINTS] {
    let max_inset = 0.5 * rect.width().min(rect.height());
    let d = d.min(max_inset);
    let rr = rect.shrink(d);
    let r = (radius - d)
        .max(0.0)
        .min(0.5 * rr.width().max(0.0))
        .min(0.5 * rr.height().max(0.0));
    let corners = [
        pos2(rr.left() + r, rr.top() + r),
        pos2(rr.right() - r, rr.top() + r),
        pos2(rr.right() - r, rr.bottom() - r),
        pos2(rr.left() + r, rr.bottom() - r),
    ];
    let mut out = [(Pos2::ZERO, Vec2::ZERO); RING_POINTS];
    for (corner_idx, c) in corners.into_iter().enumerate() {
        let base = corner_idx * CORNER_POINTS;
        for (i, n) in CORNER_NORMALS[corner_idx].into_iter().enumerate() {
            out[base + i] = (c + n * r, n);
        }
    }
    out
}

/// Triangulate consecutive rings into `mesh`, colouring and mapping each vertex.
fn build_mesh(
    mesh: &mut Mesh,
    rings: &[[(Pos2, Vec2); RING_POINTS]],
    color: impl Fn(usize, Pos2, Vec2) -> Color32,
    uv: impl Fn(usize, Pos2, Vec2) -> Pos2,
) {
    if rings.is_empty() {
        return;
    }
    let n = RING_POINTS;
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

    fn sample_25_widget_scene() -> Vec<(Glass, Rect)> {
        let mut widgets = Vec::with_capacity(25);
        // 2 large frosted panels (sidebar + appearance drawer)
        widgets.push((
            Glass::new(Surface::Panel, false),
            Rect::from_min_size(pos2(16.0, 64.0), vec2(280.0, 680.0)),
        ));
        widgets.push((
            Glass::new(Surface::Panel, false),
            Rect::from_min_size(pos2(860.0, 64.0), vec2(300.0, 520.0)),
        ));
        // 5 floating capsules / pills (top bar + bottom pill)
        for i in 0..5 {
            widgets.push((
                Glass::new(Surface::Float, false),
                Rect::from_min_size(pos2(24.0 + i as f32 * 180.0, 12.0), vec2(160.0, 40.0)),
            ));
        }
        // 10 small lens controls (chips, buttons, segmented thumbs)
        for i in 0..10 {
            widgets.push((
                Glass::new(Surface::Lens, false),
                Rect::from_min_size(pos2(880.0, 88.0 + i as f32 * 40.0), vec2(110.0, 30.0)),
            ));
        }
        // 4 recessed wells (segmented tracks, switches)
        for i in 0..4 {
            widgets.push((
                Glass::new(Surface::Well, false),
                Rect::from_min_size(pos2(880.0, 100.0 + i as f32 * 44.0), vec2(260.0, 34.0)),
            ));
        }
        // 4 dark-mode / tinted controls
        for i in 0..4 {
            let mut g = Glass::new(Surface::Float, i % 2 == 0).radius(14.0);
            if i == 3 {
                g = g.tint(Color32::from_rgb(46, 125, 110));
            }
            widgets.push((
                g,
                Rect::from_min_size(pos2(32.0, 80.0 + i as f32 * 48.0), vec2(248.0, 36.0)),
            ));
        }
        assert_eq!(widgets.len(), 25);
        widgets
    }

    #[test]
    #[ignore = "repeatable performance benchmark; run with --release -- --ignored --nocapture"]
    fn bench_glass_25_widget_scene() {
        let ctx = Context::default();
        set_backdrop(
            &ctx,
            Some(Backdrop {
                frost: TextureId::Managed(1),
                screen: Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0)),
            }),
        );
        let widgets = sample_25_widget_scene();
        let frames = 200u32;

        // Warm-up 1 frame
        for (g, r) in &widgets {
            let _ = std::hint::black_box(g.shape(&ctx, *r));
        }

        // Scenario A: 25 resting widgets across 200 frames
        let start = std::time::Instant::now();
        for _ in 0..frames {
            for (g, r) in &widgets {
                let _ = std::hint::black_box(g.shape(&ctx, *r));
            }
        }
        let resting_us = start.elapsed().as_secs_f64() * 1e6 / f64::from(frames);

        // Scenario B: 24 resting widgets + 1 animating widget (hover + press light)
        let start = std::time::Instant::now();
        for frame in 0..frames {
            let t = frame as f32 / frames as f32;
            for (idx, (g, r)) in widgets.iter().enumerate() {
                if idx == 7 {
                    let animating = g
                        .hover(t)
                        .lit(t * 0.8, Some(r.center() + vec2(t * 8.0, 0.0)));
                    let _ = std::hint::black_box(animating.shape(&ctx, *r));
                } else {
                    let _ = std::hint::black_box(g.shape(&ctx, *r));
                }
            }
        }
        let one_animating_us = start.elapsed().as_secs_f64() * 1e6 / f64::from(frames);

        // Scenario C: all 25 widgets shifting slightly every frame (100% cache misses)
        let start = std::time::Instant::now();
        for frame in 0..frames {
            let shift = vec2(frame as f32 * 0.5, 0.0);
            for (g, r) in &widgets {
                let _ = std::hint::black_box(g.shape(&ctx, r.translate(shift)));
            }
        }
        let all_miss_us = start.elapsed().as_secs_f64() * 1e6 / f64::from(frames);

        eprintln!(
            "25-widget glass benchmark ({frames} frames): resting={resting_us:.1} us/frame, 1-animating={one_animating_us:.1} us/frame, all-miss={all_miss_us:.1} us/frame"
        );
    }

    fn cache_stats(ctx: &Context) -> (usize, usize, usize) {
        ctx.data_mut(|d| {
            let c = d.get_temp_mut_or_default::<GlassMeshCache>(mesh_cache_id());
            (c.entries.len(), c.hits, c.misses)
        })
    }

    fn mesh_ptrs(shape: &Shape) -> Vec<*const Mesh> {
        match shape {
            Shape::Vec(shapes) => shapes
                .iter()
                .filter_map(|s| match s {
                    Shape::Mesh(m) => Some(std::sync::Arc::as_ptr(m)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn corner_normals_match_runtime_trig() {
        use std::f32::consts::{FRAC_PI_2, PI};
        let starts = [PI, 1.5 * PI, 0.0, FRAC_PI_2];
        for (corner, &a0) in starts.iter().enumerate() {
            for (i, &actual) in CORNER_NORMALS[corner].iter().enumerate() {
                let a = a0 + FRAC_PI_2 * i as f32 / (CORNER_POINTS - 1) as f32;
                let expected = vec2(a.cos(), a.sin());
                assert!(
                    (actual.x - expected.x).abs() < 1e-6 && (actual.y - expected.y).abs() < 1e-6,
                    "corner {corner} idx {i}: expected {expected:?}, got {actual:?}"
                );
            }
        }
    }

    #[test]
    fn mesh_cache_reuses_arc_meshes_on_hit() {
        let ctx = Context::default();
        set_backdrop(
            &ctx,
            Some(Backdrop {
                frost: TextureId::Managed(7),
                screen: Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0)),
            }),
        );
        let g = Glass::new(Surface::Panel, false);
        let r = Rect::from_min_size(pos2(20.0, 40.0), vec2(260.0, 400.0));

        let s1 = g.shape(&ctx, r);
        let (len1, hits1, misses1) = cache_stats(&ctx);
        assert_eq!((len1, hits1, misses1), (1, 0, 1));

        let s2 = g.shape(&ctx, r);
        let (len2, hits2, misses2) = cache_stats(&ctx);
        assert_eq!((len2, hits2, misses2), (1, 1, 1));

        let ptrs1 = mesh_ptrs(&s1);
        let ptrs2 = mesh_ptrs(&s2);
        assert!(!ptrs1.is_empty());
        assert_eq!(
            ptrs1, ptrs2,
            "cache hit must reuse the same Arc<Mesh> handles"
        );
    }

    #[test]
    fn mesh_cache_invalidates_on_state_changes() {
        let ctx = Context::default();
        set_backdrop(
            &ctx,
            Some(Backdrop {
                frost: TextureId::Managed(1),
                screen: Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0)),
            }),
        );
        let base_rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(200.0, 120.0));
        let base = Glass::new(Surface::Panel, false);

        let s_base = base.shape(&ctx, base_rect);
        let base_ptrs = mesh_ptrs(&s_base);
        let (_, _, mut prev_misses) = cache_stats(&ctx);
        assert_eq!(prev_misses, 1);

        let mut assert_rebuilt = |label: &str, shape: Shape| {
            let (_, _, misses) = cache_stats(&ctx);
            assert_eq!(
                misses,
                prev_misses + 1,
                "{label} should trigger a cache miss and rebuild"
            );
            assert_ne!(
                mesh_ptrs(&shape),
                base_ptrs,
                "{label} should produce distinct Arc<Mesh> handles"
            );
            prev_misses = misses;
        };

        assert_rebuilt(
            "rect change",
            base.shape(&ctx, base_rect.translate(vec2(10.0, 0.0))),
        );
        assert_rebuilt(
            "dark theme change",
            Glass::new(Surface::Panel, true).shape(&ctx, base_rect),
        );
        assert_rebuilt("hover change", base.hover(0.5).shape(&ctx, base_rect));
        assert_rebuilt(
            "light change",
            base.lit(0.6, Some(pos2(40.0, 50.0))).shape(&ctx, base_rect),
        );
        assert_rebuilt(
            "light_at change",
            base.lit(0.6, Some(pos2(90.0, 50.0))).shape(&ctx, base_rect),
        );
        assert_rebuilt("opacity change", base.opacity(0.65).shape(&ctx, base_rect));
        assert_rebuilt("radius change", base.radius(8.0).shape(&ctx, base_rect));
        assert_rebuilt(
            "tint change",
            base.tint(Color32::from_rgb(20, 120, 100))
                .shape(&ctx, base_rect),
        );
        assert_rebuilt(
            "elevation change",
            base.elevation(0.25).shape(&ctx, base_rect),
        );
        assert_rebuilt("cover change", base.cover(0.95).shape(&ctx, base_rect));
        assert_rebuilt("frost toggle", base.frost(false).shape(&ctx, base_rect));

        // Backdrop texture ID change
        set_backdrop(
            &ctx,
            Some(Backdrop {
                frost: TextureId::Managed(2),
                screen: Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0)),
            }),
        );
        assert_rebuilt("backdrop texture change", base.shape(&ctx, base_rect));

        // Backdrop screen rect change
        set_backdrop(
            &ctx,
            Some(Backdrop {
                frost: TextureId::Managed(2),
                screen: Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0)),
            }),
        );
        assert_rebuilt("backdrop screen change", base.shape(&ctx, base_rect));

        // pixels_per_point change (applied on the next egui pass)
        ctx.set_pixels_per_point(2.0);
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        assert!((ctx.pixels_per_point() - 2.0).abs() < 1e-6);
        assert_rebuilt("pixels_per_point change", base.shape(&ctx, base_rect));
    }

    #[test]
    fn mesh_cache_stays_bounded_and_skips_degenerate_rects() {
        let ctx = Context::default();
        let g = Glass::new(Surface::Float, false);

        // Degenerate rects must not be cached.
        let noop = g.shape(&ctx, Rect::from_min_size(pos2(0.0, 0.0), vec2(0.5, 10.0)));
        assert!(matches!(noop, Shape::Noop));
        assert_eq!(cache_stats(&ctx).0, 0);

        // Continuous resizing and animation must never exceed MAX_CACHE_ENTRIES.
        for i in 0..(MAX_CACHE_ENTRIES * 3) {
            let r = Rect::from_min_size(pos2(i as f32, 0.0), vec2(120.0 + (i % 40) as f32, 36.0));
            let _ = g.hover((i % 100) as f32 / 100.0).shape(&ctx, r);
            assert!(
                cache_stats(&ctx).0 <= MAX_CACHE_ENTRIES,
                "cache size exceeded MAX_CACHE_ENTRIES at iteration {i}"
            );
        }
        assert_eq!(cache_stats(&ctx).0, MAX_CACHE_ENTRIES);
    }

    #[test]
    fn mesh_cache_evicts_idle_entries_across_passes() {
        let mut cache = GlassMeshCache::default();
        let g = Glass::new(Surface::Float, false);
        let r1 = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 40.0));
        let r2 = Rect::from_min_size(pos2(0.0, 50.0), vec2(100.0, 40.0));
        let k1 = g.cache_key(r1, 1.0, 20.0, 1.0, None);
        let k2 = g.cache_key(r2, 1.0, 20.0, 1.0, None);

        cache.insert(k1, Shape::Noop, 0);
        assert_eq!(cache.entries.len(), 1);

        // Touch k1 before it expires; it stays alive.
        assert!(cache.get(&k1, MAX_IDLE_PASSES).is_some());
        cache.insert(k2, Shape::Noop, MAX_IDLE_PASSES);
        assert_eq!(cache.entries.len(), 2);

        // Advance well past MAX_IDLE_PASSES without touching k1 or k2; inserting a new entry prunes them.
        let r3 = Rect::from_min_size(pos2(0.0, 100.0), vec2(100.0, 40.0));
        let k3 = g.cache_key(r3, 1.0, 20.0, 1.0, None);
        cache.insert(k3, Shape::Noop, MAX_IDLE_PASSES * 3);
        assert_eq!(cache.entries.len(), 1);
        assert!(cache.entries.contains_key(&k3));
    }
}
