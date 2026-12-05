//! The world map's globe: past the flat map's widest view, the grid's map
//! tiles are laid on a sphere that turns under a drag. Firestorm has no
//! counterpart (its map stops at its widest flat zoom,
//! LLWorldMapView::adjustZoomSliderBounds); this view is Aurora's own.
//!
//! The grid is flat, so it is wrapped as a cap: an azimuthal equidistant
//! projection around [`GRID_CENTER`]. Directions and distances from the
//! middle stay true, so the mainland near it keeps its shapes; the far side
//! of the globe is ocean. At the middle a region is [`RAD_PER_REGION`] of
//! arc, which ties the globe's radius to the flat map's pixels per region and
//! lets one zoom run into the other.
//!
//! The scale is not a real planet's: with 1024 regions (262 km) to the rim,
//! the globe's radius is about 167 km, a small moon. At the Earth's 6371 km
//! the whole grid would cover under 5° of arc, a flat stamp on a blue ball.
//!
//! Behind it, the real night sky (`sky.rs`), turned with the globe.

use super::OCEAN;
use super::sky::Sky;
use crate::ui::map_tiles::{MAP_LEVELS, MapTiles};
use egui::epaint::Vertex;
use egui::{Color32, Mesh, Pos2, Rect, Vec2, pos2, vec2};
use glam::{DVec3, Quat, Vec3};
use std::f64::consts::{FRAC_PI_2, PI};

/// The middle of the cap, in regions: the middle of the 2048-region square
/// the mainland continents sit in.
pub const GRID_CENTER: (f64, f64) = (1024.0, 1024.0);
/// Radians of arc per region: the square's half side reaches the rim (90°).
const RAD_PER_REGION: f64 = FRAC_PI_2 / 1024.0;
/// Tiles are laid up to this far from the middle; the antipode would pinch
/// them, and the grid has nothing out there.
const MAX_THETA: f64 = 0.9 * PI;
/// The coarsest map tiles (128 regions a side): a few hundred cover the cap.
const LEVEL: u32 = MAP_LEVELS;
const TILE_REGIONS: u32 = 1 << (LEVEL - 1);
/// Quads per tile side: enough for the curve to read round at the rim.
const SUBDIV: usize = 8;
/// Pitch stays short of the poles of the drag's axes.
const MAX_PITCH: f32 = 1.45;
/// Radius and turn smoothing (the flat map's zoom time).
const EASE_TIME: f32 = 0.3;
/// The globe at its smallest, as a share of the map's shorter side.
pub const MIN_RADIUS_SHARE: f32 = 0.3;

/// Behind the globe.
const SPACE: Color32 = Color32::from_rgb(0x07, 0x0B, 0x16);
/// The rim's haze.
const HALO: Color32 = Color32::from_rgb(0x6F, 0xB8, 0xE0);

/// The region's sun and moon as seen from the globe: their directions in the
/// globe's frame, each also the point of the globe they stand over.
#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub sun: Vec3,
    pub moon: Vec3,
}

impl Light {
    /// The region's sky directions (x east, y north, z up), as they stand
    /// over our grid position: the sun high over us stands over a point
    /// near us, a setting sun over a point a quarter of the globe away.
    pub fn from_region(gx: f64, gy: f64, sun: Vec3, moon: Vec3) -> Light {
        Light {
            sun: sky_to_local(gx, gy, sun),
            moon: sky_to_local(gx, gy, moon),
        }
    }
}

/// A direction of a region's sky (x east, y north, z up) at a grid position
/// -> the globe's frame, through the globe's east, north and up there.
pub fn sky_to_local(gx: f64, gy: f64, d: Vec3) -> Vec3 {
    let up = grid_to_local(gx, gy);
    let east = grid_to_local(gx + 0.5, gy) - grid_to_local(gx - 0.5, gy);
    let east = (east - up * east.dot(up)).normalize_or(Vec3::X);
    let north = up.cross(east);
    (east * d.x + north * d.y + up * d.z).normalize_or(up)
}

/// Grid position (regions) -> point on the unit sphere, the cap's middle at +Z,
/// east +X, north +Y.
pub fn grid_to_local(gx: f64, gy: f64) -> Vec3 {
    let dx = gx - GRID_CENTER.0;
    let dy = gy - GRID_CENTER.1;
    let d = (dx * dx + dy * dy).sqrt();
    if d < 1e-9 {
        return Vec3::Z;
    }
    let theta = d * RAD_PER_REGION;
    let s = theta.sin() / d;
    Vec3::new((dx * s) as f32, (dy * s) as f32, theta.cos() as f32)
}

/// Point on the sphere -> grid position (regions).
pub fn local_to_grid(p: Vec3) -> (f64, f64) {
    let p: DVec3 = p.as_dvec3().normalize_or(DVec3::Z);
    let theta = p.z.clamp(-1.0, 1.0).acos();
    let r = (p.x * p.x + p.y * p.y).sqrt();
    if r < 1e-12 {
        return GRID_CENTER;
    }
    let d = theta / RAD_PER_REGION;
    (GRID_CENTER.0 + p.x / r * d, GRID_CENTER.1 + p.y / r * d)
}

/// The globe's radius (points) at which a region at the middle measures
/// `ppr` points, as on the flat map at that scale.
pub fn radius_for_ppr(ppr: f32) -> f32 {
    ppr / RAD_PER_REGION as f32
}

pub struct Globe {
    /// Turn about the cap's north axis, and tilt towards it (radians): the
    /// point facing us. Kept as two angles so that north stays up.
    yaw: f32,
    pitch: f32,
    target_yaw: f32,
    target_pitch: f32,
    radius: f32,
    target_radius: f32,
    min_radius: f32,
}

impl Globe {
    /// Facing a grid position, at a radius.
    pub fn facing(gx: f64, gy: f64, radius: f32) -> Globe {
        let (yaw, pitch) = angles_facing(gx, gy);
        Globe {
            yaw,
            pitch,
            target_yaw: yaw,
            target_pitch: pitch,
            radius,
            target_radius: radius,
            min_radius: 0.0,
        }
    }

    pub(super) fn rotation(&self) -> Quat {
        Quat::from_rotation_x(self.pitch) * Quat::from_rotation_y(-self.yaw)
    }

    pub fn target_radius(&self) -> f32 {
        self.target_radius
    }

    pub fn can_zoom_out(&self) -> bool {
        self.target_radius > self.min_radius + 0.5
    }

    /// Zoom by `step` powers of two, like the flat map's slider.
    pub fn zoom_by(&mut self, step: f32) {
        self.target_radius *= step.exp2();
        self.target_radius = self.target_radius.max(self.min_radius);
    }

    pub fn set_min_radius(&mut self, min: f32) {
        self.min_radius = min;
        self.target_radius = self.target_radius.max(min);
    }

    /// Turn the globe under a drag: the surface at the middle follows the
    /// pointer.
    pub fn spin(&mut self, delta: Vec2) {
        let r = self.radius.max(1.0);
        self.yaw -= delta.x / r;
        self.pitch = (self.pitch + delta.y / r).clamp(-MAX_PITCH, MAX_PITCH);
        self.target_yaw = self.yaw;
        self.target_pitch = self.pitch;
    }

    /// Turn, smoothly, to face a grid position.
    pub fn turn_to(&mut self, gx: f64, gy: f64) {
        let (yaw, pitch) = angles_facing(gx, gy);
        self.target_yaw = yaw;
        self.target_pitch = pitch;
    }

    /// Ease towards the targets; true while still moving.
    pub fn animate(&mut self, dt: f32) -> bool {
        let k = (dt / EASE_TIME).min(0.5);
        let mut moving = false;
        for (v, t, eps) in [
            (&mut self.radius, self.target_radius, 0.05),
            (&mut self.yaw, self.target_yaw, 1e-4),
            (&mut self.pitch, self.target_pitch, 1e-4),
        ] {
            if (*v - t).abs() > eps {
                *v += (t - *v) * k;
                moving = true;
            } else {
                *v = t;
            }
        }
        moving
    }

    /// Grid position (regions) at the middle of the view.
    pub fn center_grid(&self) -> (f64, f64) {
        local_to_grid(self.rotation().inverse() * Vec3::Z)
    }

    /// Screen point of a grid position, and how much it faces us (> 0: on
    /// the near side).
    pub fn project(&self, center: Pos2, gx: f64, gy: f64) -> (Pos2, f32) {
        let v = self.rotation() * grid_to_local(gx, gy);
        (center + vec2(v.x, -v.y) * self.radius, v.z)
    }

    /// Grid position under a screen point, if it is on the globe.
    pub fn unproject(&self, center: Pos2, at: Pos2) -> Option<(f64, f64)> {
        let x = (at.x - center.x) / self.radius;
        let y = (center.y - at.y) / self.radius;
        let r2 = x * x + y * y;
        if r2 > 1.0 {
            return None;
        }
        let v = Vec3::new(x, y, (1.0 - r2).sqrt());
        Some(local_to_grid(self.rotation().inverse() * v))
    }

    /// Space and the sky, the rim's haze, the ocean and the tiles of the near
    /// side, lit by the region's sun when `light` is known (day and night
    /// sides), else by a light from the viewer.
    pub fn paint(&self, painter: &egui::Painter, sky: &mut Sky, rect: Rect, tiles: &mut MapTiles, light: Option<&Light>) {
        let c = rect.center();
        let r = self.radius;
        let rot = self.rotation();
        // the sun in the view's frame
        let sun = light.map(|l| rot * l.sun);
        painter.rect_filled(rect, 0.0, SPACE);
        sky.paint(painter, rect, &rot, light);
        painter.add(halo(c, r, sun));
        painter.add(ocean_disc(c, r, sun));

        let span = (MAX_THETA / RAD_PER_REGION) as u32;
        let first = |center: f64| (center as u32).saturating_sub(span) / TILE_REGIONS;
        let last = |center: f64| (center as u32 + span) / TILE_REGIONS;
        let t = TILE_REGIONS as f64;
        for ty in first(GRID_CENTER.1)..=last(GRID_CENTER.1) {
            for tx in first(GRID_CENTER.0)..=last(GRID_CENTER.0) {
                let (x0, y0) = (tx * TILE_REGIONS, ty * TILE_REGIONS);
                let (mx, my) = (x0 as f64 + t * 0.5, y0 as f64 + t * 0.5);
                let theta = (mx - GRID_CENTER.0).hypot(my - GRID_CENTER.1) * RAD_PER_REGION;
                // a tile's corners lie within about its half diagonal of its
                // middle: one well behind the rim is skipped, unasked for
                if theta > MAX_THETA || (rot * grid_to_local(mx, my)).z < -0.3 {
                    continue;
                }
                let Ok(tex) = tiles.get(LEVEL, x0, y0, true) else {
                    continue;
                };
                if let Some(mesh) = tile_mesh(&rot, c, r, tex.id(), x0 as f64, y0 as f64, t, sun) {
                    painter.add(mesh);
                }
            }
        }
    }
}

fn angles_facing(gx: f64, gy: f64) -> (f32, f32) {
    let p = grid_to_local(gx, gy);
    (p.x.atan2(p.z), p.y.clamp(-1.0, 1.0).asin().clamp(-MAX_PITCH, MAX_PITCH))
}

/// Lambert light from the viewer: the rim darkens, as on a lit ball.
fn light(z: f32) -> f32 {
    0.35 + 0.65 * z.max(0.0).powf(0.6)
}

/// The night side's light: dim and a little blue, so that the land still
/// reads.
const NIGHT: Vec3 = Vec3::new(0.3, 0.34, 0.5);

/// The light on a point of the globe (`v`, unit, in the view's frame): from
/// the viewer when the sun is unknown; else the sun's (`sun`, view frame)
/// falling off towards a soft terminator, the night side dim, and a little
/// of the viewer's limb darkening kept so the ball stays round.
fn lit(v: Vec3, sun: Option<Vec3>) -> Vec3 {
    let limb = light(v.z);
    match sun {
        None => Vec3::splat(limb),
        Some(s) => {
            let d = v.dot(s);
            let t = ((d + 0.12) / 0.3).clamp(0.0, 1.0);
            let day = t * t * (3.0 - 2.0 * t);
            NIGHT.lerp(Vec3::splat(0.6 + 0.4 * d.max(0.0)), day) * (0.65 + 0.35 * limb)
        }
    }
}

fn shade(c: Color32, f: Vec3) -> Color32 {
    let m = |v: u8, f: f32| (v as f32 * f).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(m(c.r(), f.x), m(c.g(), f.y), m(c.b(), f.z))
}

/// One tile as a curved patch; triangles behind the rim are left out, and a
/// tile left with none is `None`: egui-wgpu panics on a mesh whose vertices
/// come with no index ("buffer slice can not be empty"), which took the
/// render thread down on the grid, where tiles sit at the rim.
#[allow(clippy::too_many_arguments)]
fn tile_mesh(rot: &Quat, c: Pos2, r: f32, tex: egui::TextureId, x0: f64, y0: f64, t: f64, sun: Option<Vec3>) -> Option<Mesh> {
    let mut mesh = Mesh::with_texture(tex);
    let n = SUBDIV + 1;
    let mut z = [0.0f32; (SUBDIV + 1) * (SUBDIV + 1)];
    for j in 0..n {
        for i in 0..n {
            let (u, w) = (i as f64 / SUBDIV as f64, j as f64 / SUBDIV as f64);
            let v = *rot * grid_to_local(x0 + t * u, y0 + t * w);
            z[j * n + i] = v.z;
            mesh.vertices.push(Vertex {
                pos: c + vec2(v.x, -v.y) * r,
                // the tile's image is north up: its top row is the far edge
                uv: pos2(u as f32, 1.0 - w as f32),
                color: shade(Color32::WHITE, lit(v, sun)),
            });
        }
    }
    for j in 0..SUBDIV {
        for i in 0..SUBDIV {
            let a = j * n + i;
            let quad = [a, a + 1, a + n, a + n + 1];
            if quad.iter().all(|&k| z[k] > -0.02) {
                let [a, b, cc, d] = quad.map(|k| k as u32);
                mesh.add_triangle(a, b, d);
                mesh.add_triangle(a, d, cc);
            }
        }
    }
    (!mesh.indices.is_empty()).then_some(mesh)
}

/// The ocean: a disc in rings, closer together at the rim, lit as the land.
/// Fine enough everywhere that the terminator, interpolated across its
/// triangles, stays a smooth curve.
fn ocean_disc(c: Pos2, r: f32, sun: Option<Vec3>) -> Mesh {
    const RINGS: usize = 40;
    const SEGS: usize = 160;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(c, shade(OCEAN, lit(Vec3::Z, sun)));
    for k in 1..=RINGS {
        // rings closer together at the rim, where the light changes fastest
        let a = k as f32 / RINGS as f32 * std::f32::consts::FRAC_PI_2;
        let (rr, z) = (a.sin(), a.cos());
        for s in 0..SEGS {
            let phi = s as f32 / SEGS as f32 * std::f32::consts::TAU;
            let v = Vec3::new(phi.cos() * rr, -phi.sin() * rr, z);
            mesh.colored_vertex(c + vec2(phi.cos(), phi.sin()) * rr * r, shade(OCEAN, lit(v, sun)));
        }
    }
    let ring = |k: usize, s: usize| (1 + (k - 1) * SEGS + s % SEGS) as u32;
    for s in 0..SEGS {
        mesh.add_triangle(0, ring(1, s), ring(1, s + 1));
    }
    for k in 1..RINGS {
        for s in 0..SEGS {
            mesh.add_triangle(ring(k, s), ring(k + 1, s), ring(k + 1, s + 1));
            mesh.add_triangle(ring(k, s), ring(k + 1, s + 1), ring(k, s + 1));
        }
    }
    mesh
}

/// A soft haze just outside the rim, lit as the ground under it: bright on
/// the day side, almost gone on the night side; with the sun behind the
/// globe, a thin bright edge towards it (the light scattered forward
/// through the air, as round a backlit planet).
fn halo(c: Pos2, r: f32, sun: Option<Vec3>) -> Mesh {
    const SEGS: usize = 128;
    let width = (r * 0.06).clamp(4.0, 28.0);
    let mut mesh = Mesh::default();
    for s in 0..SEGS {
        let phi = s as f32 / SEGS as f32 * std::f32::consts::TAU;
        let d = vec2(phi.cos(), phi.sin());
        let glow = match sun {
            None => 0.45,
            Some(sun) => halo_glow(Vec3::new(d.x, -d.y, 0.0), sun),
        };
        mesh.colored_vertex(c + d * (r - 1.0), HALO.linear_multiply(glow.min(1.0)));
        mesh.colored_vertex(c + d * (r + width), Color32::TRANSPARENT);
    }
    for s in 0..SEGS {
        let (a, b) = ((2 * s) as u32, (2 * ((s + 1) % SEGS)) as u32);
        mesh.add_triangle(a, a + 1, b + 1);
        mesh.add_triangle(a, b + 1, b);
    }
    mesh
}

/// The haze's strength at a point of the rim (`rim`, view frame, z = 0)
/// under the sun (`sun`, view frame).
fn halo_glow(rim: Vec3, sun: Vec3) -> f32 {
    let ndl = rim.dot(sun);
    let t = ((ndl + 0.1) / 0.35).clamp(0.0, 1.0);
    let day = t * t * (3.0 - 2.0 * t);
    // forward scattering: the sun behind the globe and near this side
    let behind = (-sun.z).max(0.0);
    let toward = ndl.max(0.0) / (1.0 - sun.z * sun.z).sqrt().max(1e-3);
    let scatter = behind * behind * toward.min(1.0).powi(6);
    (0.03 + 0.55 * day + 0.6 * scatter).min(1.0)
}

/// AURORA_DEMO_MAP=…,globe: made-up coarse tiles around the demo regions
/// (the offline demo has no map server), so the globe shows land and its
/// laying of the tiles can be checked by eye. Land is a sum of blobs over
/// grid positions, so neighbouring tiles join without seams; a long
/// peninsula points north to show which way is up.
pub fn demo_tiles() -> Vec<((u32, u32), egui::ColorImage)> {
    const PX: usize = 256;
    let blobs: [(f64, f64, f64); 6] = [
        (1000.0, 1000.0, 110.0),
        (1090.0, 1150.0, 70.0),
        (1240.0, 1040.0, 85.0),
        (900.0, 1170.0, 55.0),
        (1010.0, 1240.0, 30.0),
        (1010.0, 1320.0, 24.0),
    ];
    let land = |gx: f64, gy: f64| {
        let f: f64 = blobs
            .iter()
            .map(|&(bx, by, br)| (-((gx - bx).powi(2) + (gy - by).powi(2)) / (br * br)).exp())
            .sum();
        f + 0.12 * (gx * 0.09).sin() * (gy * 0.07).cos()
    };
    // the map server's water is the ocean's blue
    let water = [OCEAN.r(), OCEAN.g(), OCEAN.b()];
    let mut out = Vec::new();
    let t = TILE_REGIONS as f64;
    for ty in 6..12u32 {
        for tx in 6..11u32 {
            let (x0, y0) = (tx * TILE_REGIONS, ty * TILE_REGIONS);
            let mut rgb = Vec::with_capacity(PX * PX * 3);
            for py in 0..PX {
                let gy = y0 as f64 + t - (py as f64 + 0.5) / PX as f64 * t;
                for px in 0..PX {
                    let gx = x0 as f64 + (px as f64 + 0.5) / PX as f64 * t;
                    let f = land(gx, gy);
                    let c = if f > 0.45 {
                        let h = ((f - 0.45) * 1.6).min(1.0);
                        let lerp = |a: f64, b: f64| (a + (b - a) * h) as u8;
                        [lerp(94.0, 176.0), lerp(140.0, 160.0), lerp(74.0, 110.0)]
                    } else {
                        water
                    };
                    rgb.extend_from_slice(&c);
                }
            }
            out.push(((x0, y0), egui::ColorImage::from_rgb([PX, PX], &rgb)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f64, f64), b: (f64, f64), eps: f64) -> bool {
        (a.0 - b.0).abs() < eps && (a.1 - b.1).abs() < eps
    }

    #[test]
    fn grid_positions_round_trip_through_the_sphere() {
        // up to the farthest tiles laid (MAX_THETA); 2048 regions out is
        // the antipode, where the cap wraps
        for &(gx, gy) in &[
            (1024.0, 1024.0),
            (1000.0, 1000.0),
            (1300.0, 900.0),
            (200.0, 1800.0),
            (2200.0, 2000.0),
        ] {
            let back = local_to_grid(grid_to_local(gx, gy));
            assert!(close(back, (gx, gy), 0.05), "{gx},{gy} came back as {back:?}");
        }
    }

    #[test]
    fn east_is_right_and_north_is_up_at_the_middle() {
        let g = Globe::facing(1000.0, 1000.0, 600.0);
        let c = pos2(400.0, 300.0);
        let (mid, z) = g.project(c, 1000.0, 1000.0);
        assert!(z > 0.999 && mid.distance(c) < 0.01);
        let (east, _) = g.project(c, 1010.0, 1000.0);
        let (north, _) = g.project(c, 1000.0, 1010.0);
        assert!(east.x > mid.x && (east.y - mid.y).abs() < 0.5);
        assert!(north.y < mid.y && (north.x - mid.x).abs() < 0.5);
    }

    #[test]
    fn a_region_at_the_middle_measures_the_flat_maps_scale() {
        let ppr = 1.5;
        let g = Globe::facing(1024.0, 1024.0, radius_for_ppr(ppr));
        let c = pos2(0.0, 0.0);
        let (a, _) = g.project(c, 1024.0, 1024.0);
        let (b, _) = g.project(c, 1034.0, 1024.0);
        assert!(((b.x - a.x) / 10.0 - ppr).abs() < 0.01);
    }

    #[test]
    fn a_click_finds_the_grid_position_drawn_there() {
        let mut g = Globe::facing(1100.0, 950.0, 420.0);
        g.spin(vec2(37.0, -21.0));
        let c = pos2(500.0, 320.0);
        for &(gx, gy) in &[(1100.0, 950.0), (1180.0, 1010.0), (990.0, 900.0)] {
            let (at, z) = g.project(c, gx, gy);
            assert!(z > 0.0);
            let back = g.unproject(c, at).expect("on the globe");
            assert!(close(back, (gx, gy), 0.5), "{gx},{gy} picked as {back:?}");
        }
        assert!(g.unproject(c, c + vec2(421.0, 0.0)).is_none());
    }

    #[test]
    fn the_middle_of_the_view_is_what_the_globe_faces() {
        let g = Globe::facing(1210.0, 870.0, 500.0);
        assert!(close(g.center_grid(), (1210.0, 870.0), 0.05));
    }

    #[test]
    fn a_tile_behind_the_rim_gives_no_mesh_and_a_facing_one_does() {
        let tex = egui::TextureId::Managed(1);
        let c = pos2(0.0, 0.0);
        // facing the tile at (1024, 1024): drawn whole
        let front = Globe::facing(1088.0, 1088.0, 400.0).rotation();
        let mesh = tile_mesh(&front, c, 400.0, tex, 1024.0, 1024.0, 128.0, None).expect("a facing tile is drawn");
        assert_eq!(mesh.indices.len(), SUBDIV * SUBDIV * 6);
        // turned 90° away: the same tile sits just past the rim, every
        // triangle left out, and no empty mesh reaches egui
        let mut away = Globe::facing(1088.0, 1088.0, 400.0);
        away.spin(vec2(-400.0 * std::f32::consts::FRAC_PI_2 * 1.15, 0.0));
        assert!(tile_mesh(&away.rotation(), c, 400.0, tex, 1024.0, 1024.0, 128.0, None).is_none());
        // across the rim: only the near part
        let mut rim = Globe::facing(1088.0, 1088.0, 400.0);
        rim.spin(vec2(-400.0 * std::f32::consts::FRAC_PI_2, 0.0));
        let part = tile_mesh(&rim.rotation(), c, 400.0, tex, 1024.0, 1024.0, 128.0, None).map_or(0, |m| m.indices.len());
        assert!(part < SUBDIV * SUBDIV * 6);
    }

    #[test]
    fn the_sun_overhead_stands_over_us_and_a_setting_sun_a_quarter_away() {
        let (gx, gy) = (1100.0, 980.0);
        let up = grid_to_local(gx, gy);
        assert!(sky_to_local(gx, gy, Vec3::Z).distance(up) < 1e-4);
        // setting in the west: 90° from us, towards lower grid x
        let west = sky_to_local(gx, gy, Vec3::NEG_X);
        assert!(west.dot(up).abs() < 1e-3);
        let (wx, _) = local_to_grid((up + west * 0.01).normalize());
        assert!(wx < gx);
        // north is towards higher grid y
        let north = sky_to_local(gx, gy, Vec3::Y);
        let (_, ny) = local_to_grid((up + north * 0.01).normalize());
        assert!(ny > gy);
    }

    #[test]
    fn the_day_side_faces_the_sun_and_the_night_side_stays_visible() {
        let sun = Some(Vec3::Z);
        let noon = lit(Vec3::Z, sun);
        let night = lit(Vec3::Z, Some(-Vec3::Z));
        assert!(noon.x > 0.95 && noon.y > 0.95);
        assert!(night.length() < 0.5 * noon.length() && night.z > night.x, "dim and bluish: {night}");
        assert!(night.min_element() > 0.1, "the land still reads at night");
        // no sun known: the viewer's light, as before
        assert_eq!(lit(Vec3::Z, None), Vec3::splat(light(1.0)));
    }

    #[test]
    fn the_air_is_dark_on_the_night_side_and_glows_towards_a_sun_behind() {
        let left = Vec3::NEG_X;
        let right = Vec3::X;
        // the sun to the right, beside the globe: the left rim is night
        let beside = Vec3::X;
        assert!(halo_glow(right, beside) > 0.5);
        assert!(halo_glow(left, beside) < 0.06, "night rim {}", halo_glow(left, beside));
        // the sun behind the globe, a little to the right: a bright edge on
        // the right, the rest dark
        let behind = Vec3::new(0.3, 0.0, -0.95).normalize();
        assert!(halo_glow(right, behind) > 0.6);
        assert!(halo_glow(left, behind) < 0.06);
        assert!(halo_glow(Vec3::Y, behind) < 0.2);
    }

    #[test]
    fn a_turn_eases_to_its_target() {
        let mut g = Globe::facing(1024.0, 1024.0, 500.0);
        g.turn_to(1100.0, 1100.0);
        for _ in 0..200 {
            g.animate(1.0 / 60.0);
        }
        assert!(close(g.center_grid(), (1100.0, 1100.0), 0.05));
    }
}
