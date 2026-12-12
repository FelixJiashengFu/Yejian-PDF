//! A self-contained, offline chart for the flight planner, live view and passport.
//! The camera is fixed for the trip. The aircraft moves in map space and turns
//! along the projected great circle, even when the route crosses the date line.

use std::sync::{Arc, OnceLock};

use eframe::egui::{
    self, Align2, Color32, FontId, Mesh, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};
use yejian_core::{
    AIRPORTS, Airport, PassportStamp, compute_flight_telemetry, find_airport,
    great_circle_distance_km, interpolate_great_circle, sample_great_circle_segments,
};

use crate::{i18n, style::YejianPalette};

#[derive(Clone, Copy)]
pub(super) enum MapMode<'a> {
    Preview {
        from: &'static Airport,
        to: &'static Airport,
        mystery: bool,
    },
    ActiveFlight {
        from: &'static Airport,
        to: &'static Airport,
        progress: f64,
        mystery: bool,
    },
    Footprint {
        routes: &'a [(String, String)],
        stamps: &'a [PassportStamp],
    },
}

#[derive(Clone, Copy, PartialEq)]
struct View {
    frame: Rect,
    // The chart's central meridian and parallel, in degrees.
    lon: f32,
    lat: f32,
    sx: f32,
    sy: f32,
}

fn wrap(lon: f32) -> f32 {
    (lon + 180.0).rem_euclid(360.0) - 180.0
}

impl View {
    fn world(frame: Rect, lon: f32) -> Self {
        Self {
            frame,
            lon,
            lat: 11.0,
            sx: (frame.width() - 18.0).max(1.0) / 360.0,
            sy: (frame.height() - 12.0).max(1.0) / 158.0,
        }
    }

    fn route(frame: Rect, from: &Airport, to: &Airport, global: bool) -> Self {
        let delta = wrap((to.lon - from.lon) as f32);
        let lon = wrap(from.lon as f32 + 0.5 * delta);
        if global {
            return Self::world(frame, lon);
        }
        // Include the apex of polar routes in the fit, not just the endpoints.
        let mut north = -90.0_f32;
        let mut south = 90.0_f32;
        for i in 0..=48 {
            let lat = interpolate_great_circle(from, to, f64::from(i) / 48.0).0 as f32;
            north = north.max(lat);
            south = south.min(lat);
        }
        let lat = (south + north) * 0.5;
        let aspect = lat.to_radians().cos().max(0.56);
        let fit_x = frame.width() * 0.60 / delta.abs().max(1.0);
        let fit_y = (frame.height() - 70.0).max(48.0) / (north - south).max(1.0);
        let scale = fit_y.min(fit_x / aspect).min(21.0);
        Self {
            frame,
            lon,
            lat,
            sx: (scale * aspect).max(frame.width() / 360.0),
            sy: scale,
        }
    }

    fn raw(self, lon: f32, lat: f32) -> Pos2 {
        self.frame.center() + vec2(self.sx * (lon - self.lon), self.sy * (self.lat - lat))
    }

    fn project(self, lat: f64, lon: f64) -> Pos2 {
        self.raw(self.lon + wrap(lon as f32 - self.lon), lat as f32)
    }

    fn airport(self, airport: &Airport) -> Pos2 {
        self.project(airport.lat, airport.lon)
    }

    fn at(self, from: &Airport, to: &Airport, t: f64) -> Pos2 {
        let (lat, lon) = interpolate_great_circle(from, to, t);
        self.project(lat, lon)
    }
}

// Public-domain Natural Earth 1:50m physical data (land + lakes).
// https://www.naturalearthdata.com/about/terms-of-use/
// https://github.com/nvkelso/natural-earth-vector/tree/ca96624a56bd078437bca8184e78163e5039ad19/geojson
// ne_50m_land and ne_50m_lakes, rounded to 0.01°, Douglas-Peucker at 0.12°,
// then triangulated with odd winding. No GIS or tessellation dependency at runtime.
// Little endian per polygon: u16 vertex/triangle/ring counts (bit 15 of ring
// count flags lakes), u16 lengths of the boundary rings, (i16 lon, i16 lat)
// vertices in hundredths of a degree, then triplets of u16 vertex indices.
struct Landform {
    lake: bool,
    bounds: Rect,
    vertices: Vec<Pos2>,
    indices: Vec<u32>,
    rings: Vec<usize>,
}

fn geography() -> &'static [Landform] {
    static LAND: OnceLock<Vec<Landform>> = OnceLock::new();
    LAND.get_or_init(|| {
        let mut words = include_bytes!("ne_50m_land.mesh")
            .chunks_exact(2)
            .map(|v| u16::from_le_bytes([v[0], v[1]]));
        let mut all = Vec::new();
        while let Some(count) = words.next() {
            let triangles = words.next().unwrap() as usize;
            let flags = words.next().unwrap();
            let rings = words
                .by_ref()
                .take((flags & 0x7fff) as usize)
                .map(usize::from)
                .collect();
            let mut bounds = Rect::NOTHING;
            let vertices = (0..count)
                .map(|_| {
                    let lon = words.next().unwrap() as i16 as f32 / 100.0;
                    let lat = words.next().unwrap() as i16 as f32 / 100.0;
                    let point = pos2(lon, lat);
                    bounds.extend_with(point);
                    point
                })
                .collect();
            let indices = words.by_ref().take(triangles * 3).map(u32::from).collect();
            all.push(Landform {
                lake: flags & 0x8000 != 0,
                bounds,
                vertices,
                indices,
                rings,
            });
        }
        all
    })
}

struct Inks {
    water: [Color32; 2],
    land: [Color32; 2],
    coast: Color32,
    axis: Color32,
    label: Color32,
    track: Color32,
    gold: Color32,
}

impl Inks {
    fn new(dark: bool) -> Self {
        let rgb = Color32::from_rgb;
        if dark {
            Self {
                water: [rgb(10, 28, 47), rgb(18, 54, 69)],
                land: [rgb(49, 83, 94), rgb(33, 68, 78)],
                coast: rgb(83, 134, 143),
                axis: rgb(181, 218, 224),
                label: rgb(19, 44, 55),
                track: rgb(115, 245, 219),
                gold: rgb(255, 197, 105),
            }
        } else {
            Self {
                water: [rgb(187, 216, 223), rgb(216, 237, 238)],
                land: [rgb(247, 244, 226), rgb(212, 221, 201)],
                coast: rgb(117, 161, 156),
                axis: rgb(43, 79, 87),
                label: rgb(250, 252, 248),
                track: rgb(0, 105, 103),
                gold: rgb(178, 93, 27),
            }
        }
    }
}

// Store only the current base chart. Mouse hover and live telemetry should
// neither project all 12k points again nor grow a cache for each route.
struct Chart {
    view: View,
    coast: Color32,
    mesh: Arc<Mesh>,
    shores: Vec<Vec<Pos2>>,
}

fn base_chart(view: View, ink: &Inks) -> Chart {
    let frame = view.frame;
    let mut mesh = Mesh::default();
    let mut coasts = Vec::new();
    for pt in [
        frame.left_top(),
        frame.right_top(),
        frame.right_bottom(),
        frame.left_bottom(),
    ] {
        mesh.colored_vertex(
            pt,
            if pt.y == frame.top() {
                ink.water[0]
            } else {
                ink.water[1]
            },
        );
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    let blend = |point: Pos2, colors: [Color32; 2]| {
        colors[0].lerp_to_gamma(
            colors[1],
            ((point.y - frame.top()) / frame.height()).clamp(0., 1.),
        )
    };
    // Wrap the land as well as the aircraft. Keep only the visible copies.
    for offset in [0., -360., 360.] {
        let screen = |v: Pos2| view.raw(v.x + offset, v.y);
        if screen(pos2(-180., 0.)).x >= frame.right() || screen(pos2(180., 0.)).x <= frame.left() {
            continue;
        }
        for feature in geography() {
            let bounds = Rect::from_two_pos(screen(feature.bounds.min), screen(feature.bounds.max));
            if !frame.intersects(bounds) || bounds.area() < 1.6 {
                continue;
            }
            let start = mesh.vertices.len() as u32;
            let colors = if feature.lake { ink.water } else { ink.land };
            for &v in &feature.vertices {
                let pt = screen(v);
                mesh.colored_vertex(pt, blend(pt, colors));
            }
            mesh.indices
                .extend(feature.indices.iter().map(|&i| start + i));
            let mut boundary = &feature.vertices[..];
            for &n in &feature.rings {
                let (ring, rest) = boundary.split_at(n);
                boundary = rest;
                // Skip the artificial ±180° cut and offscreen coastlines.
                let mut path = Vec::new();
                let mut prev = ring[n - 1];
                for &point in ring {
                    let a = screen(prev);
                    let b = screen(point);
                    let seam = point.x.abs() > 179.98 && prev.x.abs() > 179.98;
                    prev = point;
                    if seam || !frame.expand(2.).intersects(Rect::from_two_pos(a, b)) {
                        if path.len() > 1 {
                            coasts.push(std::mem::take(&mut path));
                        }
                        path.clear();
                        continue;
                    }
                    let last = path.last().copied().unwrap_or(a);
                    if last.distance_sq(b) < 0.38 {
                        continue;
                    }
                    if path.is_empty() {
                        path.push(a);
                    }
                    path.push(b);
                }
                if path.len() > 1 {
                    coasts.push(path);
                }
            }
        }
    }
    Chart {
        view,
        coast: ink.coast,
        mesh: Arc::new(mesh),
        shores: coasts,
    }
}

fn backdrop(p: &Painter, view: View, ink: &Inks) {
    let frame = view.frame;
    let id = egui::Id::unique("yejian-base-chart");
    let chart = p
        .ctx()
        .data(|d| d.get_temp::<Arc<Chart>>(id))
        .filter(|old| old.view == view && old.coast == ink.coast)
        .unwrap_or_else(|| {
            let chart = Arc::new(base_chart(view, ink));
            p.ctx().data_mut(|d| d.insert_temp(id, chart.clone()));
            chart
        });
    p.add(Shape::mesh(chart.mesh.clone()));
    for line in &chart.shores {
        if view.sx > 5.0 {
            p.line(
                line.clone(),
                Stroke::new(3.6, ink.coast.gamma_multiply(0.17)),
            );
        }
        p.line(
            line.clone(),
            Stroke::new(0.8, ink.coast.gamma_multiply(0.83)),
        );
    }
    let step = [1., 2., 5., 10., 15., 30., 60., 90.]
        .into_iter()
        .find(|s| s * view.sx >= 50.)
        .unwrap_or(90.);
    let grid = Stroke::new(0.65, ink.axis.gamma_multiply(0.18));
    let tick = Stroke::new(1.0, ink.axis.gamma_multiply(0.44));
    let left = view.lon - frame.width() * 0.5 / view.sx;
    let mut lon = (left / step).ceil() * step;
    while lon < 2.0 * view.lon - left {
        let x = view.raw(lon, view.lat).x;
        p.vline(x, frame.y_range(), grid);
        p.vline(x, frame.top()..=frame.top() + 4., tick);
        p.vline(x, frame.bottom() - 4.0..=frame.bottom(), tick);
        lon += step;
    }
    let mut lat = -90.;
    while lat <= 90. {
        let y = view.raw(view.lon, lat).y;
        if frame.y_range().contains(y) {
            p.hline(frame.x_range(), y, grid);
            p.hline(frame.left()..=frame.left() + 4., y, tick);
            p.hline(frame.right() - 4.0..=frame.right(), y, tick);
        }
        lat += step;
    }
    p.rect_stroke(
        frame,
        2,
        Stroke::new(1., ink.axis.gamma_multiply(0.25)),
        StrokeKind::Inside,
    );
}

// Reserve space for the aircraft, control and previous callouts. Dense
// passport stamps keep their dots and hover details if labels cannot fit.
fn callout(
    p: &Painter,
    frame: Rect,
    anchor: Pos2,
    text: &str,
    color: Color32,
    ink: &Inks,
    occupied: &mut Vec<Rect>,
) {
    let galley = p.layout_no_wrap(text.to_owned(), FontId::monospace(11.5), ink.axis);
    let size = galley.size() + vec2(14., 6.);
    let side = if anchor.x < frame.center().x { -1. } else { 1. };
    let mut candidate = None;
    for gap in [10., 25., 42.] {
        let offset = size * 0.5 + Vec2::splat(gap);
        for (x, y) in [
            (side, 0.),
            (0., -1.),
            (0., 1.),
            (-side, 0.),
            (side, -1.),
            (side, 1.),
            (-side, -1.),
            (-side, 1.),
        ] {
            let center = anchor + offset * vec2(x, y);
            let r = Rect::from_center_size(center, size);
            if frame.shrink(4.).contains_rect(r) && !occupied.iter().any(|o| o.intersects(r)) {
                candidate = Some(r);
                break;
            }
        }
        if candidate.is_some() {
            break;
        }
    }
    if let Some(r) = candidate {
        let target = r.clamp(anchor);
        p.line_segment(
            [anchor, target],
            Stroke::new(1.0, color.gamma_multiply(0.78)),
        );
        p.rect_filled(r.translate(vec2(0., 1.5)), 5, Color32::from_black_alpha(28));
        p.rect_filled(r, 5, ink.label);
        p.rect_stroke(
            r,
            5,
            Stroke::new(1., color.gamma_multiply(0.6)),
            StrokeKind::Inside,
        );
        p.galley(r.min + vec2(7., 3.), galley, ink.axis);
        occupied.push(r.expand(2.));
    }
}

fn beacon(p: &Painter, point: Pos2, ink: &Inks, color: Color32) {
    p.circle_filled(point, 9., color.gamma_multiply(0.16));
    p.circle(point, 4.6, ink.label, Stroke::new(1.8, color));
    p.circle_filled(point, 1.8, color);
}

fn track(p: &Painter, points: Vec<Pos2>, color: Color32) {
    p.line(points.clone(), Stroke::new(8., color.gamma_multiply(0.12)));
    p.line(points.clone(), Stroke::new(4.4, color.gamma_multiply(0.26)));
    p.line(points, Stroke::new(1.85, color));
}

fn flight_path(
    p: &Painter,
    view: View,
    ink: &Inks,
    from: &Airport,
    to: &Airport,
    progress: Option<f64>,
    occupied: &mut Vec<Rect>,
) {
    let t = progress.unwrap_or(0.5).clamp(0., 1.);
    let a = view.airport(from);
    let b = view.airport(to);
    let pos = view.at(from, to, t);
    let heading =
        (view.at(from, to, (t + 0.001).min(1.)) - view.at(from, to, (t - 0.001).max(0.))).angle();
    let path = |start: f64, end: f64| -> Vec<Pos2> {
        (0..=96)
            .map(|i| view.at(from, to, start + (end - start) * f64::from(i) / 96.))
            .collect()
    };
    if progress.is_some() {
        if t < 1. {
            let planned = path(t, 1.);
            p.line(
                planned.clone(),
                Stroke::new(1., ink.axis.gamma_multiply(0.30)),
            );
            p.extend(Shape::dashed_line(
                &planned,
                Stroke::new(1.65, ink.axis.gamma_multiply(0.85)),
                5.,
                4.,
            ));
        }
        if t > 0. {
            track(p, path(0., t), ink.track);
        }
    } else {
        track(p, path(0., 1.), ink.track);
    }

    let altitude =
        compute_flight_telemetry(great_circle_distance_km(from, to), t).altitude_m as f32 / 11580.;
    let cruise = if progress.is_some() { 30.0 } else { 23.0 };
    let radius = (cruise * (0.79 + 0.21 * altitude)).min((a.distance(b) * 0.32).max(7.5));
    occupied.push(Rect::from_center_size(pos, Vec2::splat(2. * radius + 3.)));
    occupied.push(Rect::from_center_size(a, Vec2::splat(13.)));
    occupied.push(Rect::from_center_size(b, Vec2::splat(13.)));
    callout(p, view.frame, a, from.iata, ink.gold, ink, occupied);
    callout(p, view.frame, b, to.iata, ink.track, ink, occupied);
    beacon(p, a, ink, ink.gold);
    beacon(p, b, ink, ink.track);
    // Two exhaust plumes follow the actual track, tapering into the wake.
    if radius > 10.0 && altitude > 0.5 {
        let mut last = pos;
        let mut distance = 0.;
        for i in 1..=72 {
            let next = view.at(from, to, t * (1.0 - f64::from(i) / 72.));
            let normal = (next - last).normalized().rot90() * (radius * 0.32);
            let fade = (1.0_f32 - distance / (radius * 2.4)).max(0.);
            let plume = Stroke::new(
                1.0 + 1.35 * (1. - fade),
                Color32::WHITE.gamma_multiply(0.84 * fade * altitude),
            );
            for d in [-normal, normal] {
                p.line_segment([last + d, next + d], plume);
            }
            distance += next.distance(last);
            if distance >= radius * 2.4 {
                break;
            }
            last = next;
        }
    }
    let shadow = pos + vec2(1.7, 4.1) * (0.35 + altitude);
    for (scale, alpha) in [(1.12, 12), (1.06, 15), (1., 32)] {
        paint_rotated_plane(
            p,
            shadow,
            heading,
            radius * scale,
            Color32::from_black_alpha(alpha),
        );
    }
    airframe(p, pos, heading, radius, None);
    // Keep secondary labels and the north arrow away from the route.
    for pair in path(0., 1.).windows(2) {
        occupied.push(Rect::from_two_pos(pair[0], pair[1]).expand(4.));
    }
}

/// Positive x points to the aircraft nose. The same silhouette is used on
/// the travel document, mini HUD and as the aircraft's cast shadow.
pub(super) fn paint_rotated_plane(
    p: &Painter,
    center: Pos2,
    angle_rad: f32,
    scale: f32,
    color: Color32,
) {
    airframe(p, center, angle_rad, scale, Some(color));
}

fn airframe(p: &Painter, center: Pos2, angle: f32, scale: f32, solid: Option<Color32>) {
    let (s, c) = angle.sin_cos();
    let tip = |x: f32, y: f32| center + vec2(x * c - y * s, x * s + y * c) * scale;
    let rgb = Color32::from_rgb;
    let silver = rgb(188, 209, 220);
    let white = rgb(251, 253, 255);
    let teal = rgb(9, 113, 118);
    let edge = rgb(47, 85, 104);
    let detail = solid.is_none() && scale >= 11.;
    let panel = |vertices: &[(f32, f32)], color: Color32, border: bool| {
        let outline = if border && solid.is_none() {
            Stroke::new(0.72, edge)
        } else {
            Stroke::NONE
        };
        p.add(Shape::convex_polygon(
            vertices.iter().map(|&(x, y)| tip(x, y)).collect(),
            solid.unwrap_or(color),
            outline,
        ));
    };
    for side in [-1., 1.] {
        let y = |offset: f32| side * offset;
        if detail {
            // Turbofan nacelle, intake lip and dark exhaust cone.
            panel(
                &[
                    (0.29, y(0.25)),
                    (0.29, y(0.396)),
                    (0.13, y(0.40)),
                    (0.00, y(0.37)),
                    (0.00, y(0.27)),
                    (0.13, y(0.243)),
                ],
                teal,
                true,
            );
            panel(
                &[
                    (0.30, y(0.25)),
                    (0.30, y(0.397)),
                    (0.24, y(0.397)),
                    (0.24, y(0.25)),
                ],
                white,
                false,
            );
            p.line_segment(
                [tip(0.24, y(0.28)), tip(0.08, y(0.28))],
                Stroke::new(0.7, silver),
            );
        }
        // Swept, tapered wing with a separate trailing flap and raked tip.
        panel(
            &[
                (0.29, y(0.065)),
                (-0.32, y(0.97)),
                (-0.39, y(0.96)),
                (-0.20, y(0.06)),
            ],
            white,
            true,
        );
        if detail {
            panel(
                &[
                    (0.06, y(0.10)),
                    (-0.34, y(0.89)),
                    (-0.37, y(0.89)),
                    (-0.18, y(0.10)),
                ],
                silver,
                false,
            );
            panel(
                &[
                    (-0.225, y(0.82)),
                    (-0.365, y(1.02)),
                    (-0.41, y(1.01)),
                    (-0.34, y(0.82)),
                ],
                teal,
                false,
            );
            let nav = if side < 0. {
                rgb(250, 86, 56)
            } else {
                rgb(9, 179, 105)
            };
            p.circle_filled(tip(-0.34, y(0.99)), 0.94, nav);
        }
        panel(
            &[
                (-0.58, y(0.04)),
                (-0.90, y(0.38)),
                (-1.00, y(0.37)),
                (-0.86, y(0.03)),
            ],
            white,
            true,
        );
    }
    let half = if scale < 10. { 0.155 } else { 0.102 };
    panel(
        &[
            (1.07, 0.),
            (1.01, half * 0.70),
            (0.90, half),
            (-0.48, half),
            (-0.92, half * 0.53),
            (-1.04, 0.),
            (-0.92, -half * 0.53),
            (-0.48, -half),
            (0.90, -half),
            (1.01, -half * 0.70),
        ],
        white,
        true,
    );
    if detail {
        panel(
            &[
                (0.93, half * 0.32),
                (0.84, half * 0.94),
                (-0.45, half * 0.94),
                (-0.87, half * 0.40),
            ],
            silver,
            false,
        );
        panel(
            &[
                (0.95, -0.054),
                (0.986, 0.),
                (0.95, 0.054),
                (0.878, 0.062),
                (0.878, -0.062),
            ],
            edge,
            false,
        );
        panel(
            &[(-0.49, 0.), (-0.97, 0.073), (-1.08, 0.), (-0.97, -0.073)],
            teal,
            false,
        );
        p.line_segment(
            [tip(-0.72, -0.014), tip(-0.99, -0.015)],
            Stroke::new(0.72, rgb(255, 189, 97)),
        );
    }
}

// Printed chart furniture takes the lowest priority. Omit each element
// independently when even one airport or route label would be covered.
fn cartouche(p: &Painter, view: View, ink: &Inks, occupied: &[Rect]) {
    let frame = view.frame;
    let clear = |r: Rect| !occupied.iter().any(|other| other.intersects(r));
    let color = ink.axis.gamma_multiply(0.82);
    let rose = [
        frame.left_top() + vec2(23., 30.),
        frame.right_top() - vec2(23., -30.),
        frame.left_bottom() - vec2(-23., 45.),
        frame.right_bottom() - vec2(23., 45.),
    ]
    .into_iter()
    .find(|&at| clear(Rect::from_center_size(at, vec2(36., 52.))));
    if let Some(rose) = rose {
        p.text(
            rose - vec2(0., 16.),
            Align2::CENTER_CENTER,
            "N",
            FontId::monospace(9.),
            color,
        );
        p.circle_stroke(rose, 9., Stroke::new(0.8, ink.axis.gamma_multiply(0.36)));
        p.hline(
            rose.x - 12.0..=rose.x + 12.0,
            rose.y,
            Stroke::new(0.9, color),
        );
        for (direction, fill) in [(-1., ink.gold), (1., ink.axis)] {
            p.add(Shape::convex_polygon(
                vec![
                    rose - vec2(3.2, 0.),
                    rose + vec2(0., direction * 10.),
                    rose + vec2(3.2, 0.),
                ],
                fill,
                Stroke::NONE,
            ));
        }
    }

    let left = [
        frame.left_bottom() + vec2(14., -13.),
        frame.right_bottom() - vec2(77., 13.),
    ]
    .into_iter()
    .find(|&at| {
        let rect = Rect::from_min_size(at - vec2(2., 20.), vec2(70., 25.));
        clear(rect) && !rose.is_some_and(|pt| rect.expand(24.).contains(pt))
    });
    let Some(left) = left else {
        return;
    };
    let lat = view.lat - (left.y - frame.center().y) / view.sy;
    let km_per_pt = 111.195 * lat.to_radians().cos() / view.sx;
    if lat.abs() < 75. {
        let km = [100., 200., 500., 1000., 2000., 5000., 10000.]
            .into_iter()
            .rev()
            .find(|&km| km / km_per_pt < 65.)
            .unwrap_or(50.);
        let end = left + vec2(km / km_per_pt, 0.);
        p.line_segment([left, end], Stroke::new(1.25, color));
        for at in [left, left.lerp(end, 0.5), end] {
            p.vline(at.x, at.y - 3.0..=at.y + 1., Stroke::new(1., color));
        }
        p.text(
            left - vec2(0., 4.),
            Align2::LEFT_BOTTOM,
            format!("{km:.0} km"),
            FontId::monospace(9.5),
            color,
        );
    }
}

fn city_name(airport: &Airport) -> &'static str {
    if i18n::is_en() {
        airport.city_en
    } else {
        airport.city_zh
    }
}

fn nearby_names(
    p: &Painter,
    view: View,
    airports: &[(&Airport, Pos2)],
    ink: &Inks,
    occupied: &mut Vec<Rect>,
) {
    if view.sx < 4.0 {
        return;
    }
    let mut budget = if view.frame.width() < 450. { 3 } else { 6 };
    for &(airport, point) in airports {
        if budget == 0 {
            break;
        }
        if occupied
            .iter()
            .any(|o| o.width() >= 12. && o.contains(point))
        {
            continue;
        }
        let text = p.layout_no_wrap(
            city_name(airport).to_string(),
            FontId::proportional(10.5),
            ink.axis.gamma_multiply(0.89),
        );
        let half = text.size() * 0.5;
        for delta in [
            vec2(half.x + 7., 0.),
            vec2(-half.x - 7., 0.),
            vec2(0., half.y + 7.),
            vec2(0., -half.y - 7.),
        ] {
            let r = Rect::from_center_size(point + delta, text.size());
            if view.frame.shrink(6.).contains_rect(r)
                && !occupied.iter().any(|o| o.intersects(r.expand(1.)))
            {
                p.galley(r.min, text, ink.axis);
                occupied.push(r.expand(5.));
                budget -= 1;
                break;
            }
        }
    }
}

fn chart_toggle(ui: &Ui, p: &Painter, bounds: Rect, id: egui::Id, global: bool, ink: &Inks) {
    let label = if global {
        i18n::tr("航线", "Route")
    } else {
        i18n::tr("全球", "World")
    };
    let response = ui.interact(bounds, id, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    if response.clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(id, !global));
        ui.ctx().request_repaint();
    }
    let active = response.hovered() || response.has_focus();
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
    p.rect_filled(bounds, 6, ink.label);
    p.rect_stroke(
        bounds,
        6,
        Stroke::new(if active { 1.6 } else { 0.7 }, ink.track),
        StrokeKind::Inside,
    );
    let center = bounds.left_center() + vec2(14., 0.);
    if global {
        paint_rotated_plane(p, center, -0.58, 6.9, ink.track);
    } else {
        let pen = Stroke::new(1.0, ink.track);
        p.circle_stroke(center, 6., pen);
        p.add(Shape::ellipse_stroke(center, vec2(2.55, 6.), pen));
        p.hline(center.x - 6.0..=center.x + 6.0, center.y, pen);
    }
    p.text(
        center + vec2(11., 0.),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(11.5),
        ink.track,
    );
}

fn mystery_chart(p: &Painter, view: View, from: &Airport, progress: Option<f64>, ink: &Inks) {
    let origin = view.airport(from);
    for i in 0..3 {
        let radius = 14.0 + i as f32 * 12.0 + progress.unwrap_or(0.) as f32 * 8.0;
        p.circle_stroke(
            origin,
            radius,
            Stroke::new(1.5, ink.track.gamma_multiply(0.55 - 0.15 * i as f32)),
        );
    }
    beacon(p, origin, ink, ink.gold);
    let label = if let Some(t) = progress {
        crate::trf!(
            "盲盒航行 · {:.0}% · 降落时揭晓",
            "Mystery flight · {:.0}% · Reveal on landing",
            t * 100.
        )
    } else {
        i18n::tr(
            "盲盒航线 · 降落时揭晓目的地",
            "Mystery route · Reveal on landing",
        )
        .to_string()
    };
    let text = p.layout_no_wrap(label, FontId::proportional(11.5), ink.axis);
    let bounds = Rect::from_center_size(
        view.frame.center_bottom() - vec2(0., 19.),
        text.size() + vec2(16., 8.),
    );
    p.rect_filled(bounds, 6, ink.label);
    p.galley(bounds.min + vec2(8., 4.), text, ink.axis);
    callout(
        p,
        view.frame,
        origin,
        from.iata,
        ink.gold,
        ink,
        &mut vec![bounds],
    );
}

pub(super) fn paint_world_map(
    ui: &mut Ui,
    height: f32,
    mode: MapMode<'_>,
    palette: &YejianPalette,
) -> Option<(&'static str, bool)> {
    let preview = matches!(mode, MapMode::Preview { .. });
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), height),
        if preview {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if !ui.is_rect_visible(rect) || rect.width() < 1. {
        return None;
    }

    let p = ui.painter_at(rect);
    let ink = Inks::new(palette.is_dark);
    let id = response.id.with(("atlas-world", preview));
    let global = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let show_toggle = matches!(
        mode,
        MapMode::Preview { mystery: false, .. } | MapMode::ActiveFlight { mystery: false, .. }
    );
    let view = match mode {
        MapMode::Footprint { .. } => View::world(rect, 0.),
        MapMode::Preview {
            from,
            mystery: true,
            ..
        }
        | MapMode::ActiveFlight {
            from,
            mystery: true,
            ..
        } => View::world(rect, from.lon as f32),
        MapMode::Preview { from, to, .. } | MapMode::ActiveFlight { from, to, .. } => {
            View::route(rect, from, to, global)
        }
    };
    backdrop(&p, view, &ink);

    let mut occupied = Vec::new();
    let mut airports = Vec::new();
    for a in AIRPORTS {
        let point = view.airport(a);
        if rect.shrink(2.).contains(point) {
            airports.push((a, point));
            p.circle(
                point,
                2.25,
                ink.axis.gamma_multiply(0.76),
                Stroke::new(0.75, ink.label),
            );
        }
    }
    let toggle = show_toggle.then(|| {
        let size = vec2(if i18n::is_en() { 66. } else { 58. }, 26.);
        let interior = rect.shrink2(size * 0.5 + Vec2::splat(7.));
        let corners = [
            interior.right_top(),
            interior.right_bottom(),
            interior.left_bottom(),
            interior.left_top(),
        ];
        let control = corners
            .into_iter()
            .map(|point| Rect::from_center_size(point, size))
            .min_by_key(|r| {
                airports
                    .iter()
                    .filter(|(_, p)| r.expand(8.).contains(*p))
                    .count()
            })
            .unwrap();
        occupied.push(control.expand(3.));
        control
    });

    for &(_, at) in &airports {
        occupied.push(Rect::from_center_size(at, Vec2::splat(9.)));
    }
    let progress = match mode {
        MapMode::ActiveFlight { progress, .. } => Some(progress),
        _ => None,
    };
    match mode {
        MapMode::Footprint { routes, stamps } => {
            for (start, end) in routes {
                if let (Some(a), Some(b)) = (find_airport(start), find_airport(end)) {
                    for segment in sample_great_circle_segments(a, b, 48) {
                        let points = segment
                            .iter()
                            .map(|&(lat, lon)| view.raw(lon as f32, lat as f32))
                            .collect();
                        p.line(points, Stroke::new(1.35, ink.track.gamma_multiply(0.75)));
                    }
                }
            }
            for stamp in stamps {
                if let Some(a) = find_airport(&stamp.iata) {
                    let point = view.airport(a);
                    callout(&p, rect, point, a.iata, ink.track, &ink, &mut occupied);
                    beacon(&p, point, &ink, ink.track);
                }
            }
        }
        MapMode::Preview {
            from,
            mystery: true,
            ..
        }
        | MapMode::ActiveFlight {
            from,
            mystery: true,
            ..
        } => mystery_chart(&p, view, from, progress, &ink),
        MapMode::Preview { from, to, .. } | MapMode::ActiveFlight { from, to, .. } => {
            flight_path(&p, view, &ink, from, to, progress, &mut occupied);
        }
    }
    if show_toggle && !global {
        nearby_names(&p, view, &airports, &ink, &mut occupied);
        cartouche(&p, view, &ink, &occupied);
    }
    if let Some(bounds) = toggle {
        chart_toggle(ui, &p, bounds, id, global, &ink);
    }

    let cursor = response
        .interact_pointer_pos()
        .or_else(|| response.hover_pos())?;
    if toggle.is_some_and(|r| r.contains(cursor)) {
        return None;
    }
    // Prefer the nearest point, not the last one in database order. This matters
    // when several European or East Asian airports share the same hit radius.
    let (airport, point) = airports
        .into_iter()
        .filter(|(_, point)| point.distance(cursor) <= 10.)
        .min_by(|(_, a), (_, b)| a.distance_sq(cursor).total_cmp(&b.distance_sq(cursor)))?;
    let tip = format!("{} · {}", airport.iata, city_name(airport));
    beacon(&p, point, &ink, ink.gold);
    callout(&p, rect, point, &tip, ink.gold, &ink, &mut Vec::new());
    if preview {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        if response.secondary_clicked() || response.clicked() {
            return Some((
                airport.iata,
                response.secondary_clicked() || ui.input(|i| i.modifiers.shift),
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangulated_land_and_lakes_are_valid() {
        let forms = geography();
        assert!(forms.iter().any(|f| f.lake));
        assert!(forms.iter().any(|f| !f.lake));
        for f in forms {
            assert_eq!(f.indices.len() % 3, 0);
            assert!(f.indices.iter().all(|&i| (i as usize) < f.vertices.len()));
            assert!(f.rings.iter().sum::<usize>() <= f.vertices.len());
            assert!(f.rings.iter().all(|&n| n >= 3));
            assert!(
                f.vertices
                    .iter()
                    .all(|pt| pt.x.abs() <= 180. && pt.y.abs() <= 90.)
            );
        }
    }

    #[test]
    fn compact_routes_fit_including_polar_and_dateline_segments() {
        let frame = Rect::from_min_size(pos2(48., 32.), vec2(330., 210.));
        for from in AIRPORTS {
            for to in AIRPORTS {
                if from.iata == to.iata {
                    continue;
                }
                let view = View::route(frame, from, to, false);
                for i in 0..=96 {
                    let pt = view.at(from, to, i as f64 / 96.);
                    assert!(
                        frame.shrink(27.).contains(pt),
                        "{} → {} {pt:?}",
                        from.iata,
                        to.iata
                    );
                }
            }
        }
        let from = find_airport("PVG").unwrap();
        let to = find_airport("SFO").unwrap();
        for global in [false, true] {
            let view = View::route(frame, from, to, global);
            let mut last = view.airport(from);
            for i in 1..=96 {
                let next = view.at(from, to, i as f64 / 96.);
                assert!(next.x >= last.x && next.distance(last) < 10.);
                last = next;
            }
        }
    }

    #[test]
    fn preview_toggles_world_then_selects_the_nearest_airport() {
        use egui::{Event, PointerButton};
        let ctx = egui::Context::default();
        let frame = Rect::from_min_size(Pos2::ZERO, vec2(364., 244.));
        let from = find_airport("PVG").unwrap();
        let to = find_airport("NRT").unwrap();
        let mode = MapMode::Preview {
            from,
            to,
            mystery: false,
        };
        let mut step = 0;
        let mut draw = |events| {
            step += 1;
            let input = egui::RawInput {
                screen_rect: Some(frame),
                events,
                time: Some(f64::from(step) / 60.),
                ..Default::default()
            };
            let mut clicked = None;
            ctx.run_ui(input, |ui| {
                clicked = paint_world_map(
                    ui,
                    frame.height(),
                    mode,
                    &YejianPalette::for_polarity(false),
                );
            })
            .drop_without_applying_deltas();
            clicked
        };
        draw(Vec::new());
        let mut click = |pos, button| {
            let event = |pressed| Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw(vec![Event::PointerMoved(pos), event(true)]);
            draw(vec![event(false)])
        };
        assert_eq!(click(pos2(332., 20.), PointerButton::Primary), None);
        let world = View::route(frame, from, to, true);
        let lhr = world.airport(find_airport("LHR").unwrap());
        assert_eq!(click(lhr, PointerButton::Primary), Some(("LHR", false)));
        assert_eq!(click(lhr, PointerButton::Secondary), Some(("LHR", true)));
    }
}
