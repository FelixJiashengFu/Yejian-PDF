//! Native, offline version of MolAstria's pet-3d.js voxel stage.
//! Axis-aligned blocks under one orthographic camera. Submit the visible faces
//! as one egui mesh so wgpu and WebGL can share the exact same scene.
use super::*;
use egui::{Mesh, Painter, Pos2, Shape, Stroke};
use std::collections::HashSet;
use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;

pub(super) type V = [f32; 3];
const GOLD: u32 = 0xd9a53c;
const LIGHT: u32 = 0xf0cb72;
const CREAM: u32 = 0xf8e9bc;
const LEAF: u32 = 0x2f9468;
const DARK: u32 = 0x1c6b4a;
const INK: u32 = 0x17151c;
const RED: u32 = 0xc8402f;
const SNOW: u32 = 0xfbf8f1;

pub(super) fn color(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// A repeatable number in 0..1 for particles and idle choices.
pub(super) fn noise(i: u32) -> f32 {
    let mut h = i.wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995;
    h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65536.
}

#[derive(Clone, Copy, Debug)]
struct Face {
    depth: f32,
    corners: [Pos2; 4],
    tint: Color32,
}

const FACE_POS_X: u8 = 1 << 0;
const FACE_NEG_X: u8 = 1 << 1;
const FACE_POS_Y: u8 = 1 << 2;
const FACE_NEG_Y: u8 = 1 << 3;
const FACE_POS_Z: u8 = 1 << 4;
const FACE_NEG_Z: u8 = 1 << 5;

#[derive(Clone, Copy)]
struct StaticCube {
    pos: V,
    rgb: Color32,
    exposed: u8,
}

#[derive(Clone, Copy)]
struct StaticBlock {
    pos: V,
    size: V,
    rgb: Color32,
}

struct BodyMeshes {
    full: Vec<StaticCube>,
    roofed: Vec<StaticCube>,
}

fn pitch_sin_cos() -> (f32, f32) {
    static PITCH: OnceLock<(f32, f32)> = OnceLock::new();
    *PITCH.get_or_init(|| (0.23_f32).sin_cos())
}

fn quantize_half(pos: V) -> [i32; 3] {
    [
        (pos[0] * 2.).round() as i32,
        (pos[1] * 2.).round() as i32,
        (pos[2] * 2.).round() as i32,
    ]
}

fn cull_unit_cubes(raw: Vec<(V, u32)>) -> Vec<StaticCube> {
    let occupied: HashSet<[i32; 3]> = raw.iter().map(|(p, _)| quantize_half(*p)).collect();
    let mut out = Vec::with_capacity(raw.len());
    for (pos, tint) in raw {
        let [qx, qy, qz] = quantize_half(pos);
        let mut exposed = 0u8;
        if !occupied.contains(&[qx + 2, qy, qz]) {
            exposed |= FACE_POS_X;
        }
        if !occupied.contains(&[qx - 2, qy, qz]) {
            exposed |= FACE_NEG_X;
        }
        if !occupied.contains(&[qx, qy + 2, qz]) {
            exposed |= FACE_POS_Y;
        }
        if !occupied.contains(&[qx, qy - 2, qz]) {
            exposed |= FACE_NEG_Y;
        }
        if !occupied.contains(&[qx, qy, qz + 2]) {
            exposed |= FACE_POS_Z;
        }
        if !occupied.contains(&[qx, qy, qz - 2]) {
            exposed |= FACE_NEG_Z;
        }
        if exposed != 0 {
            out.push(StaticCube {
                pos,
                rgb: color(tint),
                exposed,
            });
        }
    }
    out
}

fn build_body_cubes(kind: Kind, roof: f32) -> Vec<StaticCube> {
    let mut raw = Vec::new();
    if kind == Kind::Astra {
        let inside =
            |x: f32, y: f32, r: f32| x.abs() <= 0.866 * r && y.abs() <= r - x.abs() / 1.732;
        for ix in -7..7 {
            for iy in -8..8 {
                let x = ix as f32 + 0.5;
                let y = iy as f32 + 0.5;
                if !inside(x, y, 7.5) || 10. + y > roof {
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
                    raw.push(([x, 10. + y, z], tint));
                }
                if rim || ring {
                    raw.push(([x, 10. + y, 2.5], LIGHT));
                }
                if rim {
                    raw.push(([x, 10. + y, -2.5], LIGHT));
                }
            }
        }
    } else {
        let (base, stripe, face) = match kind {
            Kind::BudiPlain => (CREAM, CREAM, CREAM),
            Kind::BudiMidnight => (0x361a55, 0xefe4b0, 0xf4ebcb),
            Kind::BudiRose => (0xde3f7c, 0xf383ab, 0xfdf1f4),
            _ => (CREAM, GOLD, CREAM),
        };
        for (i, w) in [8, 8, 8, 8, 8, 8, 8, 7, 6, 5, 4, 3, 2]
            .into_iter()
            .enumerate()
        {
            if i as f32 + 2.5 > roof {
                break;
            }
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
                    raw.push(([x + lean, i as f32 + 2.5, z], tint));
                }
            }
        }
    }
    cull_unit_cubes(raw)
}

fn kind_index(kind: Kind) -> usize {
    match kind {
        Kind::Budi => 0,
        Kind::BudiPlain => 1,
        Kind::BudiMidnight => 2,
        Kind::BudiRose => 3,
        Kind::Astra => 4,
    }
}

fn static_body(kind: Kind, roofed: bool) -> &'static [StaticCube] {
    static BODIES: [OnceLock<BodyMeshes>; 5] = [const { OnceLock::new() }; 5];
    let meshes = BODIES[kind_index(kind)].get_or_init(|| BodyMeshes {
        full: build_body_cubes(kind, f32::INFINITY),
        roofed: build_body_cubes(kind, if kind == Kind::Astra { 15. } else { 11. }),
    });
    if roofed { &meshes.roofed } else { &meshes.full }
}

fn astra_orbit_point(a: f32) -> V {
    [
        11.5 * a.cos(),
        10. + 4.65 * a.cos() - 5.25 * a.sin(),
        4.62 * a.sin(),
    ]
}

fn static_astra_orbit() -> &'static [V; 150] {
    static ORBIT: OnceLock<[V; 150]> = OnceLock::new();
    ORBIT.get_or_init(|| std::array::from_fn(|i| astra_orbit_point(i as f32 * TAU / 150.)))
}

fn build_static_outfit(astra: bool, outfit: Outfit) -> Vec<StaticBlock> {
    let mut blocks = Vec::new();
    let mut push = |pos: V, size: V, tint: u32| {
        blocks.push(StaticBlock {
            pos,
            size,
            rgb: color(tint),
        });
    };
    let (x, y) = if astra { (0., 17.6) } else { (1.5, 15.) };
    match outfit {
        Outfit::Goggles => {
            let (w, z, y) = if astra {
                (6.6, 3.3, 10.45)
            } else {
                (4.15, 4.3, 8.6)
            };
            for side in [-1., 1.] {
                push([side * w, y, 0.], [0.25, 0.5, z * 2.], DARK);
                push([side * (w + 2.55) * 0.5, y, z], [w - 2.55, 0.5, 0.25], DARK);
                for edge in [-1., 1.] {
                    push([side * 1.5, y + edge * 0.95, z], [2.1, 0.3, 0.3], 0xb98428);
                    push([side * 1.5 + edge * 0.9, y, z], [0.3, 2., 0.3], 0xb98428);
                }
            }
            push([0., y, z], [1., 0.4, 0.25], DARK);
            push([0., y, -z], [2. * w, 0.5, 0.25], DARK);
        }
        Outfit::Cap => {
            push([x, y + 0.55, 0.], [2.8, 1.1, 2.8], INK);
            push([x, y + 1.25, 0.], [5.2, 0.32, 5.2], INK);
            for i in 0..6 {
                let k = i as f32 * 0.45;
                push([x + k, y + 1.5, k], [0.35; 3], LIGHT);
            }
            push([x + 2.45, y + 0.3, 2.45], [0.28, 2.2, 0.28], LIGHT);
            push([x + 2.45, y - 0.8, 2.45], [0.55; 3], GOLD);
        }
        Outfit::Bow => {
            let (y, z) = if astra { (5.6, 3.35) } else { (5.4, 4.35) };
            for side in [-1., 1.] {
                push([side * 0.95, y, z], [0.9, 1.1, 0.6], RED);
                push([side * 1.85, y, z], [1., 1.9, 0.6], 0xd9574a);
                push([side * 0.6, y - 1.2, z], [0.7, 1.2, 0.4], RED);
            }
            push([0., y, z + 0.1], [0.9; 3], 0xa92f24);
        }
        Outfit::Scarf => {
            let (w, d, y): (f32, f32, f32) = if astra { (5., 3.2, 5.2) } else { (4.3, 4.3, 5.2) };
            let stripe = |i: i32| if i.rem_euclid(3) == 0 { SNOW } else { 0x2f86a6 };
            let steps = (2. * w).round() as i32;
            for i in 0..steps {
                let x = (i as f32 + 0.5) * 2. * w / steps as f32 - w;
                for z in [-d, d] {
                    push([x, y, z], [2. * w / steps as f32, 1.5, 0.8], stripe(i));
                }
            }
            let steps = (2. * d).round() as i32;
            for i in 0..steps {
                let z = (i as f32 + 0.5) * 2. * d / steps as f32 - d;
                for x in [-w, w] {
                    push([x, y, z], [0.8, 1.5, 2. * d / steps as f32], stripe(i));
                }
            }
            for i in 0..4 {
                push(
                    [w * 0.55, y - 1.1 - i as f32 * 0.8, d + 0.5],
                    [1.7, 0.8, 0.5],
                    stripe(i + 1),
                );
            }
        }
        Outfit::Headphones => {
            let (w, y, top) = if astra {
                (7.1, 10.4, 8.4)
            } else {
                (4.7, 8.8, 7.4)
            };
            for i in 0..=22 {
                let a = PI * i as f32 / 22.;
                push([w * a.cos(), y + top * a.sin(), -0.9], [0.8; 3], 0x39414f);
            }
            for side in [-1., 1.] {
                push([side * w, y, -0.2], [1.1, 3.2, 3.2], 0x39414f);
                push([side * (w + 0.7), y, -0.2], [0.5, 2.2, 2.2], 0xe58a5b);
            }
        }
        Outfit::None | Outfit::Halo | Outfit::Santa => {}
    }
    blocks
}

fn static_outfit_blocks(astra: bool, outfit: Outfit) -> Option<&'static [StaticBlock]> {
    let idx = match outfit {
        Outfit::Goggles => 0,
        Outfit::Cap => 1,
        Outfit::Bow => 2,
        Outfit::Scarf => 3,
        Outfit::Headphones => 4,
        Outfit::None | Outfit::Halo | Outfit::Santa => return None,
    };
    static OUTFITS: [[OnceLock<Vec<StaticBlock>>; 5]; 2] =
        [const { [const { OnceLock::new() }; 5] }; 2];
    let blocks =
        OUTFITS[usize::from(astra)][idx].get_or_init(|| build_static_outfit(astra, outfit));
    Some(blocks.as_slice())
}

pub(super) struct Camera {
    origin: Pos2,
    scale: f32,
    stretch: f32,
    s: f32,
    c: f32,
    sp: f32,
    cp: f32,
    unit_axes: [Vec2; 3],
    normals: [f32; 3],
    lit: [f32; 3],
    face_bits: [u8; 3],
    visible_mask: u8,
    unit_face_offset: [Vec2; 3],
    unit_u: [Vec2; 3],
    unit_v: [Vec2; 3],
    unit_depth_offset: [f32; 3],
    /// A hat covers everything of the head above this height.
    roofed: bool,
    faces: Vec<Face>,
}

impl Camera {
    pub fn new(origin: Pos2, scale: f32, yaw: f32, stretch: f32) -> Self {
        Self::with_buffer(origin, scale, yaw, stretch, Vec::new())
    }

    fn with_buffer(
        origin: Pos2,
        scale: f32,
        yaw: f32,
        stretch: f32,
        mut faces: Vec<Face>,
    ) -> Self {
        faces.clear();
        let (s, c) = yaw.sin_cos();
        let (sp, cp) = pitch_sin_cos();
        let unit_axes = [
            vec2(c, -s * sp),
            vec2(0., -cp) * stretch,
            vec2(s, c * sp),
        ];
        let normals = [-s * cp, sp, c * cp];
        let mut lit = [0.; 3];
        let mut face_bits = [0u8; 3];
        let mut visible_mask = 0u8;
        let mut unit_face_offset = [Vec2::ZERO; 3];
        let mut unit_u = [Vec2::ZERO; 3];
        let mut unit_v = [Vec2::ZERO; 3];
        let mut unit_depth_offset = [0.; 3];
        let unit_dims = [1., stretch, 1.];
        for i in 0..3 {
            let n = normals[i];
            if n.abs() < 0.001 {
                continue;
            }
            let bit = 1u8 << (2 * i + usize::from(n < 0.));
            face_bits[i] = bit;
            visible_mask |= bit;
            lit[i] = if i == 1 {
                1.10
            } else {
                let left = -unit_axes[i].x.signum() * n.signum();
                0.75 + 0.19 * n.abs() + 0.075 * left * (1. - n.abs())
            };
            unit_face_offset[i] = unit_axes[i] * (scale * 0.5 * n.signum());
            unit_u[i] = unit_axes[(i + 1) % 3] * (0.5 * scale);
            unit_v[i] = unit_axes[(i + 2) % 3] * (0.5 * scale);
            unit_depth_offset[i] = n.abs() * unit_dims[i] * 0.5;
        }
        Self {
            origin,
            scale,
            stretch,
            s,
            c,
            sp,
            cp,
            unit_axes,
            normals,
            lit,
            face_bits,
            visible_mask,
            unit_face_offset,
            unit_u,
            unit_v,
            unit_depth_offset,
            roofed: false,
            faces,
        }
    }

    fn into_buffer(self) -> Vec<Face> {
        self.faces
    }

    fn block_rgb(&mut self, [x, y, z]: V, [w, h, d]: V, rgb: Color32) {
        let a = x * self.c + z * self.s;
        let b = z * self.c - x * self.s;
        let y = y * self.stretch;
        let center = self.origin + vec2(a, b * self.sp - y * self.cp) * self.scale;
        let depth = b * self.cp + y * self.sp;
        let axes = [
            self.unit_axes[0] * w,
            self.unit_axes[1] * h,
            self.unit_axes[2] * d,
        ];
        let dims = [w, h * self.stretch, d];
        for i in 0..3 {
            if self.face_bits[i] == 0 {
                continue;
            }
            let n = self.normals[i];
            let middle = center + axes[i] * (self.scale * 0.5 * n.signum());
            let u = axes[(i + 1) % 3] * (0.5 * self.scale);
            let v = axes[(i + 2) % 3] * (0.5 * self.scale);
            let lit = self.lit[i];
            let shade = |channel: u8| (channel as f32 * lit).round() as u8;
            self.faces.push(Face {
                depth: depth + n.abs() * dims[i] * 0.5,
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

    pub fn block(&mut self, pos: V, size: V, tint: u32) {
        self.block_rgb(pos, size, color(tint));
    }

    pub fn cube(&mut self, pos: V, size: f32, tint: u32) {
        self.block(pos, [size; 3], tint);
    }

    fn masked_unit_cube(&mut self, cube: &StaticCube) {
        let visible = cube.exposed & self.visible_mask;
        if visible == 0 {
            return;
        }
        let [x, y, z] = cube.pos;
        let a = x * self.c + z * self.s;
        let b = z * self.c - x * self.s;
        let y = y * self.stretch;
        let center = self.origin + vec2(a, b * self.sp - y * self.cp) * self.scale;
        let depth = b * self.cp + y * self.sp;
        let rgb = cube.rgb;
        for i in 0..3 {
            if visible & self.face_bits[i] == 0 {
                continue;
            }
            let middle = center + self.unit_face_offset[i];
            let u = self.unit_u[i];
            let v = self.unit_v[i];
            let lit = self.lit[i];
            let shade = |channel: u8| (channel as f32 * lit).round() as u8;
            self.faces.push(Face {
                depth: depth + self.unit_depth_offset[i],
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

    /// Every block edge fades out over one physical pixel, so slanted edges stay smooth
    /// at any size without multisampling.
    pub fn paint(&mut self, painter: &Painter) {
        let feather = 1. / painter.pixels_per_point();
        self.faces
            .sort_unstable_by(|a, b| a.depth.total_cmp(&b.depth));
        let mut mesh = Mesh::default();
        mesh.vertices.reserve(8 * self.faces.len());
        mesh.indices.reserve(30 * self.faces.len());
        for face in &self.faces {
            let i = mesh.vertices.len() as u32;
            let [a, b, _, d] = face.corners;
            let (u, v) = (b - a, d - a);
            let area = (u.x * v.y - u.y * v.x).abs();
            if area < 1e-4 {
                continue;
            }
            // Move each edge out by the feather, but keep slivers from growing spikes.
            let out = |along: Vec2, across: Vec2| {
                let height = area / across.length();
                along * (feather / height).min(2. * feather / along.length())
            };
            let (du, dv) = (out(u, v), out(v, u));
            for p in face.corners {
                mesh.colored_vertex(p, face.tint);
            }
            for (p, step) in face
                .corners
                .into_iter()
                .zip([-du - dv, du - dv, du + dv, dv - du])
            {
                mesh.colored_vertex(p + step, Color32::TRANSPARENT);
            }
            mesh.add_triangle(i, i + 1, i + 2);
            mesh.add_triangle(i, i + 2, i + 3);
            for k in 0..4 {
                let n = (k + 1) % 4;
                mesh.add_triangle(i + k, i + 4 + k, i + 4 + n);
                mesh.add_triangle(i + k, i + 4 + n, i + n);
            }
        }
        painter.add(mesh);
        self.faces.clear();
    }

    fn bud(&mut self, kind: Kind, t: f32, cap: bool) {
        for cube in static_body(kind, self.roofed) {
            self.masked_unit_cube(cube);
        }
        let tip = match kind {
            Kind::BudiPlain => GOLD,
            Kind::BudiMidnight => 0xe6d59a,
            Kind::BudiRose => 0x9bc76a,
            _ => 0xe9c36a,
        };
        if !cap {
            let sway = 0.09 * (t * 1.7).sin();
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
                self.cube([1.5 + x + sway * y, 15.3 + y * 0.88, 0.], 0.55, tip);
            }
        }
    }

    fn astra(&mut self, t: f32) {
        for cube in static_body(Kind::Astra, self.roofed) {
            self.masked_unit_cube(cube);
        }
        let light = color(LIGHT);
        for &pos in static_astra_orbit() {
            self.block_rgb(pos, [0.5; 3], light);
        }
        self.cube(astra_orbit_point(PI + t * 0.35), 2., GOLD);
        let q = 0.8 + 0.08 * (t * 3.3).sin();
        for i in -2..=2 {
            self.block_rgb([8.6 + q * i as f32, 18.2, 0.], [q; 3], light);
            if i != 0 {
                self.block_rgb([8.6, 18.2 + q * i as f32, 0.], [q; 3], light);
            }
        }
    }

    fn dress(&mut self, astra: bool, outfit: Outfit, t: f32) {
        if let Some(blocks) = static_outfit_blocks(astra, outfit) {
            for b in blocks {
                self.block_rgb(b.pos, b.size, b.rgb);
            }
            return;
        }
        let (x, y) = if astra { (0., 17.6) } else { (1.5, 15.) };
        match outfit {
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
            Outfit::Santa => {
                let (x, y, w) = if astra { (0., 15.6, 6.4) } else { (0.65, 11.6, 6.4) };
                self.block([x, y, 0.], [w, 1.4, w], SNOW);
                let sway = 0.35 + 0.08 * (t * 1.7).sin();
                for (i, k) in [0.8, 0.66, 0.5, 0.34].into_iter().enumerate() {
                    let lean = i as f32 * sway;
                    self.block(
                        [x + lean, y + 1.35 + i as f32 * 1.3, 0.],
                        [w * k, 1.4, w * k],
                        if i % 2 == 0 { RED } else { 0xb93a2b },
                    );
                }
                let lean = 4.2 * sway;
                self.cube([x + lean, y + 6.5, 0.], 1.6, SNOW);
            }
            _ => {}
        }
    }
}

pub(super) struct Stage {
    yaw: f32,
    zoom: f32,
    suppress_tap: bool,
    /// Start idle actions at their first frame, even after a long reading session.
    idle_from: Option<f64>,
    animation: Option<(Motion, f64)>,
    faces: Vec<Face>,
    scene: scene::SceneCache,
}

const REST_YAW: f32 = -0.34;

impl Default for Stage {
    fn default() -> Self {
        Self {
            yaw: REST_YAW,
            zoom: 1.,
            suppress_tap: false,
            idle_from: None,
            animation: None,
            faces: Vec::new(),
            scene: scene::SceneCache::default(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Motion {
    Act(Action),
    Hello,
    Refuse,
    Level,
    /// Something was finished: a book, a flight, a game, a badge.
    Cheer,
    /// A page was read.
    Page,
    Dance,
    Bubbles,
}

/// Everything about the pet that changes from frame to frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    pub yaw: f32,
    pub jump: f32,
    pub sway: f32,
    pub wave: f32,
    /// Extra lift for the right arm only.
    pub hail: f32,
    pub stretch: f32,
    pub eyes: f32,
    pub mouth: f32,
    /// How far the book is raised.
    pub book: f32,
}

impl Pose {
    /// Breathing, blinking and mood.
    pub fn rest(s: &Pet, t: f32) -> Self {
        let mood = s.mood();
        let blink = 1. - 0.87 * ((t % 4.1 - 3.92) * PI / 0.18).clamp(0., PI).sin();
        let breath = 1. + 0.016 * (t * if s.asleep { 1.4 } else { 2.3 }).sin();
        Self {
            yaw: 0.,
            jump: 0.,
            sway: 0.,
            wave: 0.,
            hail: 0.,
            stretch: breath * if s.asleep { 0.88 } else { 1. },
            eyes: match mood {
                Mood::Sleeping => 0.13,
                Mood::Tired => blink.min(0.5),
                _ => blink,
            },
            mouth: 0.,
            book: 0.,
        }
    }

    /// What the pet does by itself, one thing every few seconds. Returns true while it moves.
    pub fn idle(&mut self, s: &Pet, t: f32) -> bool {
        #[derive(Clone, Copy)]
        enum Habit {
            Look,
            Hop,
            Hail,
            Twirl,
            Stretch,
            Yawn,
            Read,
            Sigh,
        }
        use Habit::*;
        const SLOT: f32 = 8.;
        let habits: &[Habit] = match s.mood() {
            Mood::Sleeping => return false,
            Mood::Happy => &[Hop, Hail, Read, Twirl, Look, Read],
            Mood::Tired => &[Yawn, Look, Yawn, Stretch],
            Mood::Hungry | Mood::Sad => &[Sigh, Look, Sigh],
            Mood::Ok => &[Read, Look, Stretch, Read, Hop, Hail],
        };
        let slot = (t / SLOT) as u32;
        let habit = habits[(noise(slot.wrapping_add(s.born as u32)) * habits.len() as f32) as usize];
        let seconds = match habit {
            Read => 7.2,
            Twirl => 1.4,
            Hop => 1.2,
            _ => 2.6,
        };
        let f = t % SLOT / seconds;
        if f >= 1. {
            return false;
        }
        let arc = (PI * f).sin();
        match habit {
            Look => self.yaw += 0.6 * (TAU * f).sin(),
            Hop => {
                self.jump = 1.7 * (TAU * f).sin().abs();
                self.wave = arc * 0.8;
            }
            Hail => self.hail = arc.min(0.5) * 2. * (1.5 + 0.35 * (t * 11.).sin()),
            Twirl => {
                self.yaw += TAU * (1. - (1. - f).powi(3));
                self.jump = arc;
            }
            Stretch => {
                self.stretch *= 1. + 0.09 * arc;
                self.wave = 1.35 * arc;
                self.eyes = self.eyes.min(1. - 0.8 * arc);
            }
            Yawn => {
                self.mouth = arc;
                self.eyes = self.eyes.min(1. - 0.87 * arc);
                self.stretch *= 1. + 0.04 * arc;
            }
            Read => {
                self.book = (arc * 5.).min(1.);
            }
            Sigh => {
                self.stretch *= 1. - 0.07 * arc;
                self.eyes = self.eyes.min(0.6);
            }
        }
        true
    }
}

impl Motion {
    pub fn seconds(self) -> f32 {
        match self {
            Self::Act(Action::Play) => 1.9,
            Self::Act(Action::Feed(_)) => 1.7,
            Self::Dance => 3.2,
            Self::Bubbles => 3.,
            Self::Level | Self::Cheer => 1.9,
            Self::Hello | Self::Page => 1.1,
            Self::Act(Action::Pat) => 1.,
            _ => 0.7,
        }
    }

    fn pose(self, f: f32, asleep: bool, pose: &mut Pose) {
        let hop = (PI * f).sin();
        pose.wave = hop;
        match self {
            Self::Act(Action::Play) => {
                pose.jump = hop * 3.;
                pose.yaw += TAU * (1. - (1. - f).powi(3));
            }
            Self::Level | Self::Cheer => {
                pose.jump = 3.2 * (TAU * f).sin().abs() * (1. - 0.5 * f);
                pose.yaw += TAU * (1. - (1. - f).powi(3));
                pose.wave = 1.2 * (hop * 2.).min(1.);
            }
            Self::Act(Action::Feed(_)) => {
                if f > 0.53 {
                    let chew = (f * PI * 7.).sin().abs();
                    pose.stretch -= 0.07 * chew;
                    pose.mouth = 0.7 * chew;
                } else {
                    pose.mouth = (f * 3.).min(1.);
                }
            }
            Self::Refuse => {
                pose.yaw += 0.35 * (4. * PI * f).sin() * (1. - f);
                pose.wave = 0.;
            }
            Self::Act(Action::Sleep) => pose.wave = 0.,
            Self::Act(Action::Pat) => {
                if !asleep {
                    pose.jump = hop * 2.;
                    pose.eyes = pose.eyes.min(1. - 0.75 * hop);
                }
            }
            Self::Page => {
                pose.wave = 0.;
                pose.stretch *= 1. - 0.05 * (TAU * f).sin();
            }
            Self::Dance => {
                let ease = (hop * 3.).min(1.);
                let beat = TAU * 4. * f;
                pose.sway = 1.5 * (beat * 0.5).sin() * ease;
                pose.jump = 0.9 * beat.sin().abs() * ease;
                pose.yaw += 0.5 * (beat * 0.5).sin() * ease;
                pose.wave = (0.6 + 0.6 * beat.sin()) * ease;
            }
            Self::Bubbles => {
                pose.jump = 2.6 * (TAU * 1.5 * f).sin().max(0.);
                pose.wave = 1.1 * (hop * 2.).min(1.);
                pose.yaw += 0.4 * (TAU * f).sin();
            }
            _ => pose.jump = hop * 2.,
        }
    }
}

/// Paint the pet and what flies around it. The stage, the companion and the games share this.
pub(super) fn paint_pet(
    p: &Painter,
    ground: Pos2,
    scale: f32,
    s: &Pet,
    pose: Pose,
    motion: Option<(Motion, f32)>,
    t: f32,
) {
    let mut faces = Vec::new();
    paint_pet_into(p, ground, scale, s, pose, motion, t, &mut faces);
}

#[allow(clippy::too_many_arguments)]
fn paint_pet_into(
    p: &Painter,
    ground: Pos2,
    scale: f32,
    s: &Pet,
    mut pose: Pose,
    motion: Option<(Motion, f32)>,
    t: f32,
    faces: &mut Vec<Face>,
) {
    if let Some((motion, f)) = motion {
        motion.pose(f, s.asleep, &mut pose);
    }
    p.add(Shape::ellipse_filled(
        ground + vec2(pose.sway * scale, 0.),
        vec2(5.4, 1.25) * scale * (1. - 0.06 * pose.jump),
        Color32::from_black_alpha(40),
    ));
    if let Some((Motion::Act(Action::Play), f)) = motion {
        let hop = (PI * f).sin();
        let ball = ground + vec2((f - 0.5) * 23., -4. - hop * 17.) * scale;
        p.circle_filled(ball, scale, color(LIGHT));
        p.circle_stroke(ball, scale * 1.45, Stroke::new(1.5, color(0x80c5ed)));
    }
    let astra = s.kind == Kind::Astra;
    let mut cam = Camera::with_buffer(
        ground + vec2(pose.sway, -pose.jump) * scale,
        scale,
        pose.yaw,
        pose.stretch,
        std::mem::take(faces),
    );
    cam.roofed = s.acc == Outfit::Santa;
    if astra {
        cam.astra(t);
    } else {
        cam.bud(s.kind, t, matches!(s.acc, Outfit::Cap | Outfit::Santa));
    }
    let (x, y, eye, z, limb) = if astra {
        (6., 9.5, 10.45, 2.04, 0xb98428)
    } else {
        (4., 3.5, 8.6, 4.04, LEAF)
    };
    for side in [-1., 1.] {
        cam.block([side * 1.5, eye, z], [0.8, 1.15 * pose.eyes, 0.12], INK);
        if pose.eyes > 0.5 {
            // A small catchlight keeps the eyes alive at large sizes.
            cam.block([side * 1.5 - 0.17, eye + 0.3 * pose.eyes, z + 0.08], [0.24, 0.26, 0.04], SNOW);
        }
        if s.kind != Kind::BudiPlain {
            cam.block(
                [side * 2.5, eye - 1.15, z],
                [0.95, 0.44, 0.1],
                if astra { 0xf29c7c } else { 0xff9eb5 },
            );
        }
        // While reading, both arms hold the book.
        let wave = pose.wave + if side > 0. { pose.hail } else { 0. };
        let hold = |free: f32, held: f32| free + (held - free) * pose.book;
        for (u, v) in [(0.5, 0.), (1.5, 0.), (1.5, 1.)] {
            let v = v * (1. - pose.book);
            cam.cube(
                [
                    side * hold(x + u * wave.cos() - v * wave.sin(), 2.5 + 0.5 * u),
                    hold(y + u * wave.sin() + v * wave.cos(), eye - 4.4),
                    hold(0.5, z + 1.6),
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
                side * pose.jump * 0.25,
            ],
            [2., h, 2.],
            if astra { limb } else { DARK },
        );
    }
    if pose.mouth > 0.04 {
        cam.block(
            [0., eye - 1.35, z],
            [0.75, 1.05 * pose.mouth, 0.12],
            0x7a2a2c,
        );
    }
    if pose.book > 0.02 {
        let y = eye - 6.6 + 2.5 * pose.book;
        let z = z + 1.7;
        for side in [-1., 1.] {
            cam.block([side * 1.3, y, z - 0.35], [2.4, 3.1, 0.3], SNOW);
            cam.block([side * 1.35, y, z], [2.5, 3.5, 0.3], RED);
        }
        cam.block([0., y, z + 0.05], [0.35, 3.5, 0.34], 0x9c3226);
        cam.block([1.35, y + 0.55, z + 0.18], [1.3, 0.8, 0.06], LIGHT);
    }
    cam.dress(astra, s.acc, t);
    cam.paint(p);
    *faces = cam.into_buffer();
    if let Some((motion, f)) = motion {
        effects(p, ground, scale, motion, f);
    }
    if s.asleep {
        for i in 0..3 {
            let f = (t * 0.28 + i as f32 / 3.).fract();
            p.text(
                ground + vec2(4.6 + 3.4 * f, -13. - 7.5 * f) * scale,
                egui::Align2::CENTER_CENTER,
                "z",
                egui::FontId::proportional((1.3 + 1.2 * f) * scale),
                color(0x7f9fd0).gamma_multiply((PI * f).sin()),
            );
        }
    }
}

fn effects(p: &Painter, ground: Pos2, scale: f32, motion: Motion, f: f32) {
    let spot = |x: f32, y: f32| ground + vec2(x, y) * scale;
    match motion {
        Motion::Act(Action::Feed(snack)) => {
            let a = (f * 1.9).min(1.);
            if a < 1. {
                snack_icon(
                    p,
                    spot(0., -6. - (1. - a).powi(2) * 15.),
                    scale * 1.75 * (1. - a.powi(6)),
                    snack,
                );
            } else {
                for i in 0..7 {
                    let k = (f - 0.53) / 0.47;
                    p.circle_filled(
                        spot(
                            (noise(i) - 0.5) * 11. * k,
                            -6.5 - 3. * (PI * k).sin() * noise(i + 9) + 3. * k * k,
                        ),
                        scale * 0.24 * (1. - k),
                        color(0xefbd74),
                    );
                }
            }
        }
        Motion::Act(Action::Pat) => {
            for i in 0..5 {
                let k = (f * 1.35 - 0.09 * i as f32).clamp(0., 1.);
                let x = (i as f32 - 2.) * (2.6 + 1.3 * k) + 0.7 * (k * 7. + i as f32).sin();
                heart(
                    p,
                    spot(x, -11. - (6. + 3. * noise(i)) * k),
                    scale * (0.7 + 0.5 * noise(i + 5)) * (PI * k).sin(),
                );
            }
        }
        Motion::Level | Motion::Cheer => {
            for i in 0..34 {
                let a = TAU * noise(i);
                let v = 7. + 11. * noise(i + 70);
                let at = spot(a.cos() * v * f, -11. + a.sin() * v * f * 0.8 - 7. * f + 17. * f * f);
                let (u, w) = (Vec2::angled(a + 9. * f), Vec2::angled(a + 9. * f + 1.57));
                let r = scale * 0.42;
                p.add(Shape::convex_polygon(
                    vec![
                        at + (u + w * 0.55) * r,
                        at + (w * 0.55 - u) * r,
                        at - (u + w * 0.55) * r,
                        at + (u - w * 0.55) * r,
                    ],
                    color([0xe5574a, 0xf5c451, 0x57b79b, 0x6fa7e8, 0xe99ac0][i as usize % 5])
                        .gamma_multiply(((1. - f) * 3.).min(1.)),
                    Stroke::NONE,
                ));
            }
        }
        Motion::Page => drop_icon(
            p,
            spot(5.5, -11. - 6. * f),
            scale * 1.3 * (PI * f).sin().sqrt(),
        ),
        Motion::Dance => {
            for i in 0..5 {
                let k = (f * 2. + i as f32 / 5.).fract();
                let side = if i % 2 == 0 { 1. } else { -1. };
                note(
                    p,
                    spot(side * (6. + 2. * k + noise(i)), -7. - 10. * k),
                    scale,
                    color([0xe5574a, 0x57b79b, 0x6fa7e8, 0xd99a35, 0xa889dd][i as usize])
                        .gamma_multiply((PI * k).sin() * (PI * f).sin().sqrt()),
                );
            }
        }
        Motion::Bubbles => {
            for i in 0..11 {
                let k = (f * 1.5 - 0.5 * noise(i)).clamp(0., 1.);
                if k <= 0. || k >= 1. {
                    continue;
                }
                let x = (noise(i + 20) - 0.5) * 21. + (k * 6. + i as f32).sin();
                let r = scale * (0.7 + 1.1 * noise(i + 40)) * (k * 5.).min(1.);
                let at = spot(x, -1. - 20. * k);
                p.circle(
                    at,
                    r,
                    color(0xbfe6f4).gamma_multiply(0.22),
                    Stroke::new((0.16 * scale).max(1.), color(0xe8f7fc).gamma_multiply(0.9)),
                );
                p.circle_filled(at - Vec2::splat(r * 0.38), r * 0.18, Color32::WHITE);
            }
        }
        _ => {}
    }
}

fn heart(p: &Painter, at: Pos2, r: f32) {
    if r <= 0. {
        return;
    }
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

fn note(p: &Painter, at: Pos2, scale: f32, tint: Color32) {
    let stem = Stroke::new(scale * 0.26, tint);
    let top = at + vec2(0.55, -2.4) * scale;
    p.add(Shape::ellipse_filled(at, vec2(0.72, 0.55) * scale, tint));
    p.line_segment([at + vec2(0.58, 0.) * scale, top], stem);
    p.line_segment([top, top + vec2(1., 0.9) * scale], stem);
}

/// Dew, the garden's currency.
pub(super) fn drop_icon(p: &Painter, at: Pos2, r: f32) {
    drop_shape(p, at, r, color(0x4fb0d6));
}

pub(super) fn drop_shape(p: &Painter, at: Pos2, r: f32, tint: Color32) {
    if r <= 0. {
        return;
    }
    let outline = (0..28)
        .map(|i| {
            let a = TAU * i as f32 / 28.;
            at + vec2(1.02 * a.sin() * (a * 0.5).sin(), -a.cos()) * r
        })
        .collect();
    p.add(Shape::convex_polygon(outline, tint, Stroke::NONE));
    p.circle_filled(at + vec2(-0.26, 0.34) * r, r * 0.17, Color32::from_white_alpha(215));
}

/// The soft plate behind an item in the shop and the wardrobe.
pub(super) fn decor_or_outfit_plate(p: &Painter, rect: Rect, dark: bool) {
    p.rect_filled(
        rect,
        10.,
        if dark {
            Color32::from_white_alpha(12)
        } else {
            Color32::from_white_alpha(190)
        },
    );
}

/// One piece of clothing without the pet, for the wardrobe.
pub(super) fn outfit_icon(p: &Painter, rect: Rect, outfit: Outfit, t: f32) {
    let (centre, size) = match outfit {
        Outfit::None => return,
        Outfit::Goggles => (8.6, 11.),
        Outfit::Cap => (15.4, 7.4),
        Outfit::Halo => (18.5, 7.4),
        Outfit::Bow => (5., 6.4),
        Outfit::Scarf => (3.9, 11.),
        Outfit::Headphones => (12., 13.),
        Outfit::Santa => (14.6, 10.5),
    };
    let scale = rect.width().min(rect.height()) / size;
    let x = match outfit {
        Outfit::Cap | Outfit::Halo | Outfit::Santa => 1.4,
        Outfit::Bow => -1.45,
        _ => 0.,
    };
    let mut cam = Camera::new(
        rect.center() + vec2(-x, centre * 0.973) * scale,
        scale,
        REST_YAW,
        1.,
    );
    cam.dress(false, outfit, t);
    cam.paint(p);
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
        let end = time + f64::from(motion.seconds()) + 1.;
        self.idle_from = Some(self.idle_from.unwrap_or(end).max(end));
    }

    pub fn begin_visit(&mut self) {
        self.suppress_tap = false;
        self.animation = None;
        self.idle_from = None;
    }

    pub fn turn(&mut self, delta: f32, time: f64) {
        self.yaw = if delta == 0. {
            0.
        } else {
            (self.yaw + delta + PI).rem_euclid(TAU) - PI
        };
        self.hold_turn(time);
    }

    fn hold_turn(&mut self, time: f64) {
        self.animation = None;
        self.idle_from = Some(time + 4.);
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        s: &Pet,
        still: bool,
        air: scene::Air,
        height: f32,
    ) -> bool {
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
        if !zooming && resp.dragged_by(egui::PointerButton::Primary) {
            let dx = resp.drag_delta().x;
            if dx != 0. {
                self.turn(dx * 0.012, time);
            } else {
                // Holding still is not a request to face forward.
                self.hold_turn(time);
            }
        }
        let t = if still { 0. } else { (time % 3600.) as f32 };
        let active = !still && ui.input(|i| i.focused);
        if active {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        let p = ui.painter_at(area);
        scene::paint_cached(&p, area, air, Some(&s.life), t, &mut self.scene);
        let (scale, ground) = self.framing(area, s.kind == Kind::Astra);
        let mut pose = Pose::rest(s, t);
        let motion = running(&mut self.animation, time).filter(|_| !still);
        let idle_time = time - *self.idle_from.get_or_insert(time + 2.);
        if active && motion.is_none() && idle_time >= 0. {
            let look = resp.hover_pos().filter(|_| !s.asleep).map_or(0., |m| {
                (m.x - area.center().x) / area.width().max(1.) * 0.55
            });
            let dt = ui.input(|i| i.stable_dt.min(0.1));
            self.yaw += (REST_YAW + look - self.yaw) * (1. - (-3. * dt).exp());
            pose.idle(s, (idle_time % 3600.) as f32);
        }
        pose.yaw += self.yaw;
        paint_pet_into(&p, ground, scale, s, pose, motion, t, &mut self.faces);
        !zooming && resp.on_hover_cursor(egui::CursorIcon::Grab).clicked()
    }
}

/// The motion in progress and how far it is, or nothing once it has ended.
pub(super) fn running(slot: &mut Option<(Motion, f64)>, time: f64) -> Option<(Motion, f32)> {
    let (motion, start) = (*slot)?;
    let f = (time - start) as f32 / motion.seconds();
    if f >= 1. {
        *slot = None;
        return None;
    }
    Some((motion, f.max(0.)))
}

pub(super) fn snack_icon(p: &Painter, at: Pos2, r: f32, snack: Snack) {
    let (bg, line) = match snack {
        Snack::Cookie => (0xefbd74, 0xa47030),
        Snack::Jelly => (0x88c9ec, 0x3878ae),
        Snack::Candy => (0xc5a9ee, 0x7250a2),
        Snack::Cake => (0xf7c6cf, 0xb7566b),
        Snack::Cocoa => (0xe9e2d6, 0x8a6a4f),
        Snack::Star => (0xf7cf5e, 0xb98421),
    };
    if r <= 0. {
        return;
    }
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
        Snack::Cake => {
            let slice = |y: f32, h: f32, tint: u32| {
                p.rect_filled(
                    Rect::from_center_size(at + vec2(0., y) * r, vec2(1.8, h) * r),
                    r * 0.14,
                    color(tint),
                );
            };
            slice(0.42, 0.9, 0xf3dba6);
            slice(0.4, 0.2, line);
            slice(-0.14, 0.36, bg);
            p.circle_filled(at + vec2(0., -0.52) * r, r * 0.3, color(0xd8433f));
        }
        Snack::Cocoa => {
            p.circle_stroke(at + vec2(0.72, 0.2) * r, r * 0.34, Stroke::new(r * 0.2, color(bg)));
            p.rect_filled(
                Rect::from_center_size(at + vec2(-0.08, 0.2) * r, vec2(1.5, 1.4) * r),
                r * 0.3,
                color(bg),
            );
            p.add(Shape::ellipse_filled(
                at + vec2(-0.08, -0.42) * r,
                vec2(0.7, 0.22) * r,
                color(0x6b4128),
            ));
            for x in [-0.32, 0.12] {
                p.add(Shape::ellipse_filled(
                    at + vec2(x, -0.46) * r,
                    vec2(0.19, 0.12) * r,
                    Color32::WHITE,
                ));
            }
        }
        Snack::Star => {
            let mut mesh = Mesh::default();
            mesh.colored_vertex(at, color(0xffe9a0));
            for i in 0..10_u32 {
                let a = TAU * i as f32 / 10.;
                let k = if i % 2 == 0 { 1.08 } else { 0.48 };
                mesh.colored_vertex(at + vec2(a.sin(), -a.cos()) * r * k, color(bg));
                mesh.add_triangle(0, i + 1, (i + 1) % 10 + 1);
            }
            let edge = mesh.vertices[1..].iter().map(|v| v.pos).collect();
            p.add(mesh);
            p.add(Shape::closed_line(edge, stroke));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_drag_blocks_automatic_turns_until_after_release() {
        use egui::{Event, PointerButton, RawInput};
        let ctx = egui::Context::default();
        let mut stage = Stage::default();
        let pet = Pet::new(Kind::Budi, "", false, 0);
        let air = scene::Air::at(0, false);
        let mut frame = |time, events| {
            let raw = RawInput {
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(450., 350.))),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                stage.show(ui, &pet, false, air, 268.);
            });
            output.textures_delta.clear();
            stage.yaw
        };
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        let from = pos2(200., 150.);
        let to = pos2(300., 150.);
        frame(90., vec![Event::PointerMoved(from)]);
        frame(90.1, vec![button(from, true)]);
        let turned = frame(90.2, vec![Event::PointerMoved(to)]);
        assert_ne!(turned, REST_YAW);
        assert_eq!(frame(96., vec![]), turned);
        assert_eq!(frame(96.1, vec![button(to, false)]), turned);
        assert_eq!(frame(99., vec![]), turned);
        assert!(frame(101., vec![]) < turned);
    }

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

    #[allow(clippy::too_many_arguments)]
    fn reference_block(
        faces: &mut Vec<Face>,
        origin: Pos2,
        scale: f32,
        yaw: f32,
        stretch: f32,
        [x, y, z]: V,
        [w, h, d]: V,
        tint: u32,
        exposed: Option<u8>,
    ) {
        let (s, c) = yaw.sin_cos();
        let (sp, cp) = (0.23_f32).sin_cos();
        let a = x * c + z * s;
        let b = z * c - x * s;
        let y = y * stretch;
        let center = origin + vec2(a, b * sp - y * cp) * scale;
        let depth = b * cp + y * sp;
        let axes = [
            vec2(c, -s * sp) * w,
            vec2(0., -cp) * h * stretch,
            vec2(s, c * sp) * d,
        ];
        let normals = [-s * cp, sp, c * cp];
        for i in 0..3 {
            let n = normals[i];
            if n.abs() < 0.001 {
                continue;
            }
            if let Some(mask) = exposed {
                let bit = 1u8 << (2 * i + usize::from(n < 0.));
                if mask & bit == 0 {
                    continue;
                }
            }
            let middle = center + axes[i] * (scale * 0.5 * n.signum());
            let u = axes[(i + 1) % 3] * (0.5 * scale);
            let v = axes[(i + 2) % 3] * (0.5 * scale);
            let lit = if i == 1 {
                1.10
            } else {
                let left = -axes[i].x.signum() * n.signum();
                0.75 + 0.19 * n.abs() + 0.075 * left * (1. - n.abs())
            };
            let shade = |channel: u8| (channel as f32 * lit).round() as u8;
            let rgb = color(tint);
            faces.push(Face {
                depth: depth + n.abs() * [w, h * stretch, d][i] * 0.5,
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

    fn reference_raw_body(kind: Kind, roof: f32) -> Vec<(V, u32)> {
        let mut raw = Vec::new();
        if kind == Kind::Astra {
            let inside =
                |x: f32, y: f32, r: f32| x.abs() <= 0.866 * r && y.abs() <= r - x.abs() / 1.732;
            for ix in -7..7 {
                for iy in -8..8 {
                    let x = ix as f32 + 0.5;
                    let y = iy as f32 + 0.5;
                    if !inside(x, y, 7.5) || 10. + y > roof {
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
                        raw.push(([x, 10. + y, z], tint));
                    }
                    if rim || ring {
                        raw.push(([x, 10. + y, 2.5], LIGHT));
                    }
                    if rim {
                        raw.push(([x, 10. + y, -2.5], LIGHT));
                    }
                }
            }
        } else {
            let (base, stripe, face) = match kind {
                Kind::BudiPlain => (CREAM, CREAM, CREAM),
                Kind::BudiMidnight => (0x361a55, 0xefe4b0, 0xf4ebcb),
                Kind::BudiRose => (0xde3f7c, 0xf383ab, 0xfdf1f4),
                _ => (CREAM, GOLD, CREAM),
            };
            for (i, w) in [8, 8, 8, 8, 8, 8, 8, 7, 6, 5, 4, 3, 2]
                .into_iter()
                .enumerate()
            {
                if i as f32 + 2.5 > roof {
                    break;
                }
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
                            || (i == 2
                                && (ix + iz) % 2 == 0
                                && x.abs().max(z.abs()) > radius - 1.01)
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
                        raw.push(([x + lean, i as f32 + 2.5, z], tint));
                    }
                }
            }
        }
        raw
    }

    #[test]
    fn astra_static_body_culls_all_interior_cubes_and_hidden_faces() {
        let raw = reference_raw_body(Kind::Astra, f32::INFINITY);
        assert_eq!(raw.len(), 676);
        let culled = static_body(Kind::Astra, false);
        assert_eq!(culled.len(), 416);

        let occupied: HashSet<[i32; 3]> = raw.iter().map(|(p, _)| quantize_half(*p)).collect();
        for cube in culled {
            assert_ne!(cube.exposed, 0, "interior cube should be dropped");
            let [qx, qy, qz] = quantize_half(cube.pos);
            let neighbors = [
                (FACE_POS_X, [qx + 2, qy, qz]),
                (FACE_NEG_X, [qx - 2, qy, qz]),
                (FACE_POS_Y, [qx, qy + 2, qz]),
                (FACE_NEG_Y, [qx, qy - 2, qz]),
                (FACE_POS_Z, [qx, qy, qz + 2]),
                (FACE_NEG_Z, [qx, qy, qz - 2]),
            ];
            for (bit, npos) in neighbors {
                let has_neighbor = occupied.contains(&npos);
                assert_eq!(
                    cube.exposed & bit != 0,
                    !has_neighbor,
                    "exposed mask must never emit a hidden shared face"
                );
            }
        }
    }

    #[test]
    fn projected_exterior_faces_match_unoptimized_reference_across_kinds_and_yaws() {
        let origin = pos2(220., 260.);
        let scale = 9.5;
        let stretch = 1.016;
        let yaws = [
            -2.4_f32,
            -1.1,
            REST_YAW,
            0.0,
            0.72,
            std::f32::consts::FRAC_PI_2,
            2.85,
        ];

        for kind in Kind::ALL {
            for roofed in [false, true] {
                let roof = if !roofed {
                    f32::INFINITY
                } else if kind == Kind::Astra {
                    15.
                } else {
                    11.
                };
                let raw = reference_raw_body(kind, roof);
                let occupied: HashSet<[i32; 3]> =
                    raw.iter().map(|(p, _)| quantize_half(*p)).collect();

                for &yaw in &yaws {
                    let mut ref_faces = Vec::new();
                    for &(pos, tint) in &raw {
                        let [qx, qy, qz] = quantize_half(pos);
                        let mut mask = 0u8;
                        if !occupied.contains(&[qx + 2, qy, qz]) {
                            mask |= FACE_POS_X;
                        }
                        if !occupied.contains(&[qx - 2, qy, qz]) {
                            mask |= FACE_NEG_X;
                        }
                        if !occupied.contains(&[qx, qy + 2, qz]) {
                            mask |= FACE_POS_Y;
                        }
                        if !occupied.contains(&[qx, qy - 2, qz]) {
                            mask |= FACE_NEG_Y;
                        }
                        if !occupied.contains(&[qx, qy, qz + 2]) {
                            mask |= FACE_POS_Z;
                        }
                        if !occupied.contains(&[qx, qy, qz - 2]) {
                            mask |= FACE_NEG_Z;
                        }
                        if mask != 0 {
                            reference_block(
                                &mut ref_faces,
                                origin,
                                scale,
                                yaw,
                                stretch,
                                pos,
                                [1.; 3],
                                tint,
                                Some(mask),
                            );
                        }
                    }

                    let mut cam = Camera::new(origin, scale, yaw, stretch);
                    cam.roofed = roofed;
                    for cube in static_body(kind, roofed) {
                        cam.masked_unit_cube(cube);
                    }

                    assert_eq!(
                        cam.faces.len(),
                        ref_faces.len(),
                        "face count mismatch for {kind:?} roofed={roofed} yaw={yaw}"
                    );

                    // Sort both with stable comparator on depth (and coordinates for tie-breaking)
                    // to verify exact parity of colors, vertices, and depth ordering.
                    let key = |f: &Face| {
                        (
                            f.depth.to_bits(),
                            f.corners[0].x.to_bits(),
                            f.corners[0].y.to_bits(),
                        )
                    };
                    ref_faces.sort_by_key(key);
                    cam.faces.sort_by_key(key);

                    for (opt, expected) in cam.faces.iter().zip(ref_faces.iter()) {
                        assert_eq!(opt.tint, expected.tint);
                        assert!((opt.depth - expected.depth).abs() < 1e-4);
                        for (a, b) in opt.corners.iter().zip(expected.corners.iter()) {
                            assert!(
                                (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4,
                                "corner mismatch for {kind:?} yaw={yaw}: {a:?} vs {b:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn stage_reuses_faces_buffer_and_caches_scene_shapes() {
        use egui::RawInput;
        let ctx = egui::Context::default();
        let mut stage = Stage::default();
        let mut pet = Pet::new(Kind::Astra, "", false, 0);
        pet.acc = Outfit::Halo;

        let run_frame = |stage: &mut Stage, time: f64, width: f32, height: f32, dark: bool| {
            let air = scene::Air::at(0, dark);
            let raw = RawInput {
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, height + 80.))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                stage.show(ui, &pet, false, air, height);
            });
            output.textures_delta.clear();
        };

        // Frame 1 populates faces buffer and scene cache.
        run_frame(&mut stage, 1.0, 450., 268., false);
        let initial_cap = stage.faces.capacity();
        let initial_ptr = stage.faces.as_ptr();
        assert!(initial_cap > 0);
        assert_eq!(stage.scene.rebuilds(), 1);

        // Consecutive frames with same area & theme: zero buffer reallocations, zero scene rebuilds.
        for i in 2..=12 {
            run_frame(&mut stage, 1.0 + i as f64 * 0.033, 450., 268., false);
            assert_eq!(stage.faces.capacity(), initial_cap);
            assert_eq!(stage.faces.as_ptr(), initial_ptr);
            assert_eq!(stage.scene.rebuilds(), 1);
        }

        // Switching to dark mode triggers exactly one scene rebuild.
        run_frame(&mut stage, 2.0, 450., 268., true);
        assert_eq!(stage.scene.rebuilds(), 2);
        run_frame(&mut stage, 2.033, 450., 268., true);
        assert_eq!(stage.scene.rebuilds(), 2);

        // Resizing stage area triggers exactly one scene rebuild.
        run_frame(&mut stage, 2.066, 520., 300., true);
        assert_eq!(stage.scene.rebuilds(), 3);
        run_frame(&mut stage, 2.100, 520., 300., true);
        assert_eq!(stage.scene.rebuilds(), 3);
    }

    #[test]
    fn benchmark_stage_frame_generation_before_and_after() {
        use std::time::Instant;
        const FRAMES: usize = 1000;
        let origin = pos2(220., 260.);
        let scale = 9.5;

        for (label, kind, outfit) in [
            ("Astra+Halo", Kind::Astra, Outfit::Halo),
            ("Budi+None", Kind::Budi, Outfit::None),
        ] {
            // Unoptimized reference: fresh Vec::with_capacity(1800), unculled cubes,
            // per-block sin_cos, per-frame atan2 / orbit trig, and full sort.
            let mut before_faces_total = 0usize;
            let mut before_reallocs = 0usize;
            let t0 = Instant::now();
            for frame in 0..FRAMES {
                let t = frame as f32 * 0.033;
                let yaw = REST_YAW + 0.4 * (t * 0.5).sin();
                let stretch = 1. + 0.016 * (t * 2.3).sin();
                let mut faces = Vec::with_capacity(1800);
                let init_cap = faces.capacity();
                for (pos, tint) in reference_raw_body(kind, f32::INFINITY) {
                    reference_block(
                        &mut faces, origin, scale, yaw, stretch, pos, [1.; 3], tint, None,
                    );
                }
                if kind == Kind::Astra {
                    for i in 0..150 {
                        let a = i as f32 * TAU / 150.;
                        reference_block(
                            &mut faces,
                            origin,
                            scale,
                            yaw,
                            stretch,
                            astra_orbit_point(a),
                            [0.5; 3],
                            LIGHT,
                            None,
                        );
                    }
                    reference_block(
                        &mut faces,
                        origin,
                        scale,
                        yaw,
                        stretch,
                        astra_orbit_point(PI + t * 0.35),
                        [2.; 3],
                        GOLD,
                        None,
                    );
                }
                if outfit == Outfit::Halo {
                    for i in 0..24 {
                        let a = i as f32 * TAU / 24. + t * 0.6;
                        reference_block(
                            &mut faces,
                            origin,
                            scale,
                            yaw,
                            stretch,
                            [2.6 * a.cos(), 17.6 + 3.5, 2.6 * a.sin()],
                            [0.56; 3],
                            if i % 6 == 0 { 0xfff4da } else { 0xffc540 },
                            None,
                        );
                    }
                }
                if faces.capacity() > init_cap {
                    before_reallocs += 1;
                }
                faces.sort_unstable_by(|a, b| a.depth.total_cmp(&b.depth));
                before_faces_total += faces.len();
                std::hint::black_box(&faces);
            }
            let before_elapsed = t0.elapsed();

            // Optimized path: precomputed culled meshes, hoisted Camera, reusable faces buffer.
            let mut scratch = Vec::new();
            let mut after_faces_total = 0usize;
            let mut after_reallocs = 0usize;
            let mut settled_cap = 0usize;
            let mut settled_ptr = std::ptr::null();
            let t1 = Instant::now();
            for frame in 0..FRAMES {
                let t = frame as f32 * 0.033;
                let yaw = REST_YAW + 0.4 * (t * 0.5).sin();
                let stretch = 1. + 0.016 * (t * 2.3).sin();
                let mut cam = Camera::with_buffer(
                    origin,
                    scale,
                    yaw,
                    stretch,
                    std::mem::take(&mut scratch),
                );
                if kind == Kind::Astra {
                    cam.astra(t);
                } else {
                    cam.bud(kind, t, false);
                }
                cam.dress(kind == Kind::Astra, outfit, t);
                cam.faces
                    .sort_unstable_by(|a, b| a.depth.total_cmp(&b.depth));
                after_faces_total += cam.faces.len();
                std::hint::black_box(&cam.faces);
                scratch = cam.into_buffer();
                if frame == 0 {
                    settled_cap = scratch.capacity();
                    settled_ptr = scratch.as_ptr();
                } else if scratch.capacity() != settled_cap || scratch.as_ptr() != settled_ptr {
                    after_reallocs += 1;
                    settled_cap = scratch.capacity();
                    settled_ptr = scratch.as_ptr();
                }
            }
            let after_elapsed = t1.elapsed();

            let before_faces = before_faces_total / FRAMES;
            let after_faces = after_faces_total / FRAMES;
            eprintln!(
                "[bench {label}] before: {:.2}ms ({:.1}us/f), {before_faces} faces/f, {before_reallocs} overflows | after: {:.2}ms ({:.1}us/f), {after_faces} faces/f, {after_reallocs} reallocs",
                before_elapsed.as_secs_f64() * 1000.0,
                before_elapsed.as_secs_f64() * 1e6 / FRAMES as f64,
                after_elapsed.as_secs_f64() * 1000.0,
                after_elapsed.as_secs_f64() * 1e6 / FRAMES as f64,
            );
            assert!(
                after_faces < before_faces,
                "{label}: expected fewer faces ({after_faces} vs {before_faces})"
            );
            assert_eq!(after_reallocs, 0, "{label}: expected zero reallocations after frame 0");
        }
    }
}
