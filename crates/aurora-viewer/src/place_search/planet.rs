// Ported from MCD Next (MCDUnreal/Source/MCDNext/MCDPlanet.cpp: the user's own
// logic of the planet view, no Unreal Engine code),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under
// GPL-3.0-or-later.
// See NOTICE.md.

//! The planet: the grid drawn as a globe, the Destination Guide's places
//! glowing on it by their people. The grid is flat; the planet is a way of
//! looking at it (MCD Next's MCDPlanet), seen in an orthographic view:
//! - the grid lies on the ball with the projection of the world map's globe
//!   (`ui/worldmap/globe.rs`: an azimuthal cap around `GRID_CENTER`), so the
//!   two globes share their geometry and their north;
//! - the part of the grid that has land and places is magnified first
//!   (`Spread`): the grid's regions sit in a small corner of its 2048
//!   squares, which would leave every place on one spot of the planet (the
//!   user's request, 2026-12-03);
//! - land is a dot per cell of 8 × 8 regions, read from the world map's
//!   level-8 tiles (each 128 × 128 regions: a cell is land when its pixels
//!   are not the map's sea blue) and from the regions the map knows;
//! - a drag turns it, the wheel zooms, a place picked turns it to the place,
//!   and left alone it drifts slowly.

use crate::ui::worldmap::globe::{GRID_CENTER, from_local, to_local};
use glam::{DVec2, DVec3};

/// Grid squares per side drawn on the globe.
pub const GRID: u32 = 2048;
/// Regions per land dot.
pub const CELL: u32 = 8;
pub const CELLS: u32 = GRID / CELL;
/// The world map level whose tiles give the land, and their span.
pub const TILE_LEVEL: u32 = 8;
pub const TILE_SPAN: u32 = 128;
pub const TILES: u32 = GRID / TILE_SPAN;
/// The part of the grid laid over the globe: the squares that have land or
/// places, a margin around them, at least `MIN_SPAN` squares a side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spread {
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
}

/// The smallest part spread (a lone region does not fill the planet).
const MIN_SPAN: f64 = 96.0;
/// How far (degrees of arc from the middle) the spread part reaches east and
/// north on the world map globe's cap; its corners stay short of the cap's
/// far point, with sea behind.
const SPREAD_EAST: f64 = 120.0;
const SPREAD_NORTH: f64 = 60.0;
/// Regions of the cap per degree of arc (its rim, 90°, is 1024 regions out).
const REGIONS_PER_DEGREE: f64 = 1024.0 / 90.0;
/// A position outside the spread part stops this far (degrees of arc) from
/// the middle, so that it never wraps round the far point to the front.
const FARTHEST: f64 = 150.0;

impl Default for Spread {
    /// The whole grid.
    fn default() -> Self {
        Spread {
            x0: 0.0,
            x1: GRID as f64,
            y0: 0.0,
            y1: GRID as f64,
        }
    }
}

impl Spread {
    /// The part around `points` (grid squares); the whole grid without any.
    pub fn around(points: impl IntoIterator<Item = (f64, f64)>) -> Spread {
        let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for (x, y) in points {
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
        }
        if x0 > x1 {
            return Spread::default();
        }
        let grow = |lo: f64, hi: f64| {
            let span = ((hi - lo) * 1.12).max(MIN_SPAN);
            let mid = (lo + hi) * 0.5;
            (mid - span * 0.5, mid + span * 0.5)
        };
        let ((x0, x1), (y0, y1)) = (grow(x0, x1), grow(y0, y1));
        Spread { x0, x1, y0, y1 }
    }

    /// The middle of the spread part, and the cap's regions one grid square
    /// takes across and up.
    fn chart(&self) -> (DVec2, DVec2) {
        let middle = DVec2::new(self.x0 + self.x1, self.y0 + self.y1) * 0.5;
        let half = DVec2::new(self.x1 - self.x0, self.y1 - self.y0) * 0.5;
        (middle, DVec2::new(SPREAD_EAST, SPREAD_NORTH) * REGIONS_PER_DEGREE / half)
    }

    /// A grid position on the ball, as latitude and longitude in degrees:
    /// magnified into the world map globe's cap, then laid on the ball by
    /// that globe's own projection.
    pub fn lat_lon(&self, gx: f64, gy: f64) -> (f64, f64) {
        let (middle, scale) = self.chart();
        let offset = ((DVec2::new(gx, gy) - middle) * scale).clamp_length_max(FARTHEST * REGIONS_PER_DEGREE);
        let p = to_local(GRID_CENTER, GRID_CENTER + offset);
        (p.y.clamp(-1.0, 1.0).asin().to_degrees(), p.x.atan2(p.z).to_degrees())
    }

    /// The grid position under a latitude and longitude (the inverse of
    /// `lat_lon`).
    pub fn grid_of(&self, lat: f64, lon: f64) -> (f64, f64) {
        let (middle, scale) = self.chart();
        let (lat, lon) = (lat.to_radians(), lon.to_radians());
        let p = DVec3::new(lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos());
        let g = middle + (from_local(GRID_CENTER, p) - GRID_CENTER) / scale;
        (g.x, g.y)
    }

    /// The degrees of arc one grid square takes across, at the middle.
    pub fn degrees_per_square(&self) -> f64 {
        self.chart().1.x / REGIONS_PER_DEGREE
    }
}

/// The world map's sea (about 32 / 64 / 96 on the level-8 tiles); anything
/// else is land, roads or objects.
pub fn is_sea(r: u8, g: u8, b: u8) -> bool {
    let (r, g, b) = (r as i32, g as i32, b as i32);
    b >= r + 35 && b >= g + 12 && (45..=100).contains(&g) && r <= 60
}

/// How the globe is turned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// The longitude in the middle, and the tilt towards the north.
    pub lon0: f64,
    pub tilt: f64,
    pub zoom: f64,
    /// Turning to a place: (longitude, tilt).
    pub target: Option<(f64, f64)>,
    /// Seconds since the last drag, wheel or pick.
    pub idle: f64,
    /// The turn a released drag keeps, in degrees a second (longitude,
    /// tilt), slowing down.
    pub spin: (f64, f64),
}

impl Default for View {
    fn default() -> Self {
        View {
            lon0: 0.0,
            tilt: 18.0,
            zoom: 1.0,
            target: None,
            idle: 0.0,
            spin: (0.0, 0.0),
        }
    }
}

fn wrap180(deg: f64) -> f64 {
    (deg + 540.0).rem_euclid(360.0) - 180.0
}

/// Where a point of the globe lands on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projected {
    /// From the centre, in units of the radius, y down.
    pub x: f64,
    pub y: f64,
    /// Towards the viewer: 1 in the middle, 0 at the rim, below 0 behind.
    pub z: f64,
}

impl View {
    /// The globe's radius for a view of `side` pixels.
    pub fn radius(&self, side: f32) -> f32 {
        side * 0.43 * self.zoom as f32
    }

    /// Orthographic projection of a latitude and longitude.
    pub fn project(&self, lat: f64, lon: f64) -> Projected {
        let rad = std::f64::consts::PI / 180.0;
        let (t, p, l) = (self.tilt * rad, lat * rad, (lon - self.lon0) * rad);
        let (ct, st) = (t.cos(), t.sin());
        let (cp, sp, cl) = (p.cos(), p.sin(), l.cos());
        let x = cp * l.sin();
        let y = ct * sp - st * cp * cl;
        let z = st * sp + ct * cp * cl;
        Projected { x, y: -y, z }
    }

    /// A drag of (dx, dy) pixels.
    pub fn drag(&mut self, dx: f64, dy: f64) {
        let k = 0.32 / self.zoom;
        self.lon0 = wrap180(self.lon0 - dx * k);
        self.tilt = (self.tilt + dy * k).clamp(-70.0, 70.0);
        self.target = None;
        self.idle = 0.0;
        self.spin = (0.0, 0.0);
    }

    /// A drag let go at `velocity` pixels a second: the globe keeps turning,
    /// slowing down.
    pub fn fling(&mut self, vx: f64, vy: f64) {
        let k = 0.32 / self.zoom;
        self.spin = ((-vx * k).clamp(-360.0, 360.0), (vy * k).clamp(-180.0, 180.0));
        self.idle = 0.0;
    }

    /// Back to the first view.
    pub fn reset(&mut self) {
        *self = View {
            lon0: 0.0,
            tilt: View::default().tilt,
            ..View::default()
        };
    }

    /// The wheel, in points (positive zooms in), with the world map's steps:
    /// twice as large for 150 points. A notch comes spread over several
    /// frames: it zooms as far however many they are.
    pub fn wheel(&mut self, points: f64) {
        if points != 0.0 {
            self.zoom = (self.zoom * (points / 150.0).exp2()).clamp(0.7, 4.0);
            self.idle = 0.0;
        }
    }

    /// Turn to a place.
    pub fn focus(&mut self, lat: f64, lon: f64) {
        self.target = Some((lon, lat.clamp(-60.0, 60.0)));
        self.idle = 0.0;
    }

    /// Advance `dt` seconds: turning to the target, else a slow drift once
    /// nobody touched it for 6 s. Whether it still moves. `still` (Reduce
    /// motion): no drift and no swing; a target is reached at once.
    pub fn tick(&mut self, dt: f64, still: bool) -> bool {
        let dt = dt.clamp(0.0, 0.1);
        self.idle += dt;
        if still {
            self.spin = (0.0, 0.0);
            return match self.target.take() {
                Some((lon, tilt)) => {
                    self.lon0 = wrap180(lon);
                    self.tilt = tilt;
                    true
                }
                None => false,
            };
        }
        if self.spin.0.abs() > 0.5 || self.spin.1.abs() > 0.5 {
            self.lon0 = wrap180(self.lon0 + self.spin.0 * dt);
            self.tilt = (self.tilt + self.spin.1 * dt).clamp(-70.0, 70.0);
            let damp = (-3.0 * dt).exp();
            self.spin = (self.spin.0 * damp, self.spin.1 * damp);
            self.idle = 0.0;
            return true;
        }
        self.spin = (0.0, 0.0);
        if let Some((lon, tilt)) = self.target {
            let d_lon = wrap180(lon - self.lon0);
            let k = (dt * 4.0).min(1.0);
            self.lon0 = wrap180(self.lon0 + d_lon * k);
            self.tilt += (tilt - self.tilt) * k;
            if d_lon.abs() < 0.05 && (tilt - self.tilt).abs() < 0.05 {
                self.target = None;
            }
            return true;
        }
        if self.idle > 6.0 {
            self.lon0 = wrap180(self.lon0 + dt * 2.5);
            return true;
        }
        false
    }
}

/// The land cells, CELLS × CELLS.
#[derive(Debug, Clone, PartialEq)]
pub struct Land {
    cells: Vec<bool>,
    /// The land cells, for drawing (index y * CELLS + x).
    list: Vec<u32>,
    dirty: bool,
    /// How many cells are land (asked each frame).
    count: usize,
}

impl Default for Land {
    fn default() -> Self {
        Land {
            cells: vec![false; (CELLS * CELLS) as usize],
            list: Vec::new(),
            dirty: false,
            count: 0,
        }
    }
}

impl Land {
    #[cfg(test)]
    pub fn is_land(&self, cx: u32, cy: u32) -> bool {
        cx < CELLS && cy < CELLS && self.cells[(cy * CELLS + cx) as usize]
    }

    fn mark(&mut self, cx: u32, cy: u32) {
        if cx < CELLS && cy < CELLS {
            let i = (cy * CELLS + cx) as usize;
            if !self.cells[i] {
                self.cells[i] = true;
                self.dirty = true;
                self.count += 1;
            }
        }
    }

    /// A region the map knows is land.
    pub fn mark_region(&mut self, gx: u32, gy: u32) {
        self.mark(gx / CELL, gy / CELL);
    }

    /// The land of `other` too: what the disk kept, read while more was
    /// found.
    pub fn add(&mut self, other: &Land) {
        for i in (0..CELLS * CELLS).filter(|&i| other.cells[i as usize]) {
            self.mark(i % CELLS, i / CELLS);
        }
    }

    /// The cells of the level-8 tile at tile (tx, ty), from its pixels
    /// (RGBA rows, north up): 4 × 4 samples a cell, land with 2 or more.
    pub fn add_tile(&mut self, tx: u32, ty: u32, width: usize, height: usize, rgba: &[u8]) {
        if width < 16 || height < 16 || rgba.len() < width * height * 4 {
            return;
        }
        let per_tile = (TILE_SPAN / CELL) as usize;
        for cy in 0..per_tile {
            for cx in 0..per_tile {
                let mut land = 0;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let px = (cx * width / per_tile + sx * width / (per_tile * 4) + 1).min(width - 1);
                        // the picture's top row is the north edge (the highest y)
                        let row = cy * height / per_tile + sy * height / (per_tile * 4) + 1;
                        let py = (height - 1).saturating_sub(row);
                        let at = (py * width + px) * 4;
                        if !is_sea(rgba[at], rgba[at + 1], rgba[at + 2]) {
                            land += 1;
                        }
                    }
                }
                let (x, y) = (tx * per_tile as u32 + cx as u32, ty * per_tile as u32 + cy as u32);
                // a tile only adds land: a region known to the map stays
                if land >= 2 {
                    self.mark(x, y);
                }
            }
        }
    }

    /// The land cells as (cx, cy), made again after a change.
    pub fn cells(&mut self) -> &[u32] {
        if self.dirty || (self.list.is_empty() && self.count > 0) {
            self.list = (0..CELLS * CELLS).filter(|&i| self.cells[i as usize]).collect();
            self.dirty = false;
        }
        &self.list
    }

    /// The land cells' grid squares (their centres).
    pub fn squares(&mut self) -> Vec<(f64, f64)> {
        self.cells()
            .iter()
            .map(|&i| {
                (
                    ((i % CELLS) * CELL) as f64 + CELL as f64 * 0.5,
                    ((i / CELLS) * CELL) as f64 + CELL as f64 * 0.5,
                )
            })
            .collect()
    }

    pub fn count(&self) -> usize {
        self.count
    }

    /// One byte a cell, for the cache file.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.cells.iter().map(|&c| u8::from(c)).collect()
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Land> {
        if bytes.len() != (CELLS * CELLS) as usize {
            return None;
        }
        let mut land = Land {
            cells: bytes.iter().map(|&b| b != 0).collect(),
            list: Vec::new(),
            dirty: true,
            count: bytes.iter().filter(|&&b| b != 0).count(),
        };
        land.cells();
        Some(land)
    }
}

/// The size of the planet's map (equirectangular, 2:1).
pub const MAP_W: usize = 1024;
pub const MAP_H: usize = 512;

/// A place's heat on the map: where, and how much (0..1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heat {
    pub lat: f64,
    pub lon: f64,
    pub value: f64,
}

/// The heat of places by their people: the busiest is 1, on a log scale (a
/// place of 10 people still shows next to one of 300).
pub fn heat_value(people: u32, busiest: u32) -> f64 {
    if people == 0 || busiest == 0 {
        return 0.0;
    }
    ((1.0 + people as f64).ln() / (1.0 + busiest as f64).ln()).clamp(0.0, 1.0)
}

fn texel_lat_lon(x: usize, y: usize) -> (f64, f64) {
    let lon = (x as f64 + 0.5) / MAP_W as f64 * 360.0 - 180.0;
    let lat = 90.0 - (y as f64 + 0.5) / MAP_H as f64 * 180.0;
    (lat, lon)
}

/// A box blur of `radius` texels, rows wrapping around the longitude.
fn blur(v: &mut [f32], radius: usize) {
    if radius == 0 {
        return;
    }
    let n = (2 * radius + 1) as f32;
    let mut row = vec![0f32; MAP_W];
    for y in 0..MAP_H {
        let line = &mut v[y * MAP_W..(y + 1) * MAP_W];
        let mut sum: f32 = (0..=2 * radius).map(|i| line[(i + MAP_W - radius) % MAP_W]).sum();
        for x in 0..MAP_W {
            row[x] = sum / n;
            sum += line[(x + radius + 1) % MAP_W] - line[(x + MAP_W - radius) % MAP_W];
        }
        line.copy_from_slice(&row);
    }
    let mut col = vec![0f32; MAP_H];
    for x in 0..MAP_W {
        let at = |y: isize| v[(y.clamp(0, MAP_H as isize - 1) as usize) * MAP_W + x];
        let r = radius as isize;
        let mut sum: f32 = (-r..=r).map(at).sum();
        for (y, c) in col.iter_mut().enumerate() {
            *c = sum / n;
            sum += at(y as isize + r + 1) - at(y as isize - r);
        }
        for (y, c) in col.iter().enumerate() {
            v[y * MAP_W + x] = *c;
        }
    }
}

/// The distance in texels from each texel where `inside` holds to the
/// nearest one where it does not (two-pass chamfer, 3-4 weights).
fn distance(inside: &[bool]) -> Vec<f32> {
    const BIG: f32 = 1e6;
    let mut d: Vec<f32> = inside.iter().map(|&i| if i { BIG } else { 0.0 }).collect();
    let idx = |x: usize, y: usize| y * MAP_W + x;
    for y in 0..MAP_H {
        for x in 0..MAP_W {
            let mut v = d[idx(x, y)];
            if v == 0.0 {
                continue;
            }
            let xl = (x + MAP_W - 1) % MAP_W;
            let xr = (x + 1) % MAP_W;
            v = v.min(d[idx(xl, y)] + 1.0);
            if y > 0 {
                v = v
                    .min(d[idx(x, y - 1)] + 1.0)
                    .min(d[idx(xl, y - 1)] + std::f32::consts::SQRT_2)
                    .min(d[idx(xr, y - 1)] + std::f32::consts::SQRT_2);
            }
            d[idx(x, y)] = v;
        }
    }
    for y in (0..MAP_H).rev() {
        for x in (0..MAP_W).rev() {
            let mut v = d[idx(x, y)];
            if v == 0.0 {
                continue;
            }
            let xl = (x + MAP_W - 1) % MAP_W;
            let xr = (x + 1) % MAP_W;
            v = v.min(d[idx(xr, y)] + 1.0);
            if y + 1 < MAP_H {
                v = v
                    .min(d[idx(x, y + 1)] + 1.0)
                    .min(d[idx(xl, y + 1)] + std::f32::consts::SQRT_2)
                    .min(d[idx(xr, y + 1)] + std::f32::consts::SQRT_2);
            }
            d[idx(x, y)] = v;
        }
    }
    d
}

/// Smooth value noise for the surface's detail, 0..1.
fn noise(lat: f64, lon: f64) -> f64 {
    fn hash(x: i64, y: i64) -> f64 {
        let mut h = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)) as u64;
        h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
        ((h ^ (h >> 16)) & 0xffff) as f64 / 65535.0
    }
    fn smooth(x: f64, y: f64) -> f64 {
        let (xi, yi) = (x.floor(), y.floor());
        let (fx, fy) = (x - xi, y - yi);
        let (ux, uy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
        let (xi, yi) = (xi as i64, yi as i64);
        let a = hash(xi, yi) + (hash(xi + 1, yi) - hash(xi, yi)) * ux;
        let b = hash(xi, yi + 1) + (hash(xi + 1, yi + 1) - hash(xi, yi + 1)) * ux;
        a + (b - a) * uy
    }
    let (x, y) = (lon / 9.0, lat / 9.0);
    (smooth(x, y) * 0.55 + smooth(x * 2.1, y * 2.1) * 0.3 + smooth(x * 4.3, y * 4.3) * 0.15).clamp(0.0, 1.0)
}

/// The planet's map, RGBA rows from the north: r the surface detail, g the
/// signed distance to the coast (0.5 at the coast, higher inland, 1/64 a
/// texel), b the activity. The land of `land` (CELLS × CELLS cells) is laid
/// out by `spread` and its square cells rounded into coasts.
pub fn build_map(land: &Land, spread: &Spread, heat: &[Heat]) -> Vec<u8> {
    let mut mask = vec![0f32; MAP_W * MAP_H];
    for y in 0..MAP_H {
        for x in 0..MAP_W {
            let (lat, lon) = texel_lat_lon(x, y);
            let (gx, gy) = spread.grid_of(lat, lon);
            if gx < 0.0 || gy < 0.0 {
                continue;
            }
            let (cx, cy) = ((gx / CELL as f64) as u32, (gy / CELL as f64) as u32);
            if cx < CELLS && cy < CELLS && land.cells[(cy * CELLS + cx) as usize] {
                mask[y * MAP_W + x] = 1.0;
            }
        }
    }
    // the cells' corners rounded: a blur about half a cell wide
    let cell_texels = spread.degrees_per_square() * CELL as f64 / 360.0 * MAP_W as f64;
    let radius = (cell_texels * 0.45).round().clamp(1.0, 12.0) as usize;
    blur(&mut mask, radius);
    blur(&mut mask, radius);
    // the rounded coast made ragged: a noise at two scales moves it in and
    // out where the blur left it between land and sea (bays, headlands and
    // islets off the shore); far inland and far at sea it changes nothing
    for y in 0..MAP_H {
        for x in 0..MAP_W {
            let i = y * MAP_W + x;
            if mask[i] <= 0.02 || mask[i] >= 0.98 {
                continue;
            }
            let (lat, lon) = texel_lat_lon(x, y);
            let n = 0.6 * noise(lat * 3.1, lon * 3.1) + 0.4 * noise(lat * 7.3 + 40.0, lon * 7.3);
            mask[i] += ((n - 0.5) * 0.9) as f32;
        }
    }
    let inside: Vec<bool> = mask.iter().map(|&m| m >= 0.5).collect();
    let outside: Vec<bool> = inside.iter().map(|&i| !i).collect();
    let (d_in, d_out) = (distance(&inside), distance(&outside));
    let mut heat_map = vec![0f32; MAP_W * MAP_H];
    for h in heat {
        let fx = (h.lon + 180.0) / 360.0 * MAP_W as f64;
        let fy = (90.0 - h.lat) / 180.0 * MAP_H as f64;
        let sigma = 5.0 + 9.0 * h.value;
        let reach = (sigma * 3.0) as isize;
        for dy in -reach..=reach {
            let y = fy as isize + dy;
            if y < 0 || y >= MAP_H as isize {
                continue;
            }
            for dx in -reach..=reach {
                let x = (fx as isize + dx).rem_euclid(MAP_W as isize) as usize;
                let (ex, ey) = (dx as f64 + 0.5 - fx.fract(), dy as f64 + 0.5 - fy.fract());
                let v = h.value * (-(ex * ex + ey * ey) / (2.0 * sigma * sigma)).exp();
                let at = y as usize * MAP_W + x;
                heat_map[at] = heat_map[at].max(v as f32);
            }
        }
    }
    let mut out = vec![0u8; MAP_W * MAP_H * 4];
    for y in 0..MAP_H {
        for x in 0..MAP_W {
            let i = y * MAP_W + x;
            let (lat, lon) = texel_lat_lon(x, y);
            let sd = if inside[i] { d_in[i] } else { -d_out[i] };
            out[i * 4] = (noise(lat, lon) * 255.0) as u8;
            out[i * 4 + 1] = ((0.5 + sd as f64 / 64.0).clamp(0.0, 1.0) * 255.0).round() as u8;
            out[i * 4 + 2] = (heat_map[i].clamp(0.0, 1.0) * 255.0) as u8;
            out[i * 4 + 3] = 255;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_s_busy_corner_is_spread_over_the_globe() {
        // the grid's regions around square 1000: MCD Next drew them in a
        // few degrees; spread, they take the planet
        let s = Spread::around([(900.0, 950.0), (1100.0, 1050.0), (1000.0, 1000.0)]);
        let (lat, lon) = s.lat_lon(1000.0, 1000.0);
        assert!(lat.abs() < 1e-9 && lon.abs() < 1e-9);
        let (lat, lon) = s.lat_lon(1100.0, 1050.0);
        // north-east of the middle, past the rim: the far side holds land too
        assert!(lon > 100.0 && lat > 15.0, "{lat} {lon}");
        let (_, west) = s.lat_lon(900.0, 1000.0);
        assert!(west < -100.0);
        // the arrangement is the world map globe's: due north stays north
        let (north, straight) = s.lat_lon(1000.0, 1030.0);
        assert!(north > 0.0 && straight.abs() < 1e-9);
        let (gx, gy) = s.grid_of(lat, lon);
        assert!((gx - 1100.0).abs() < 1e-6 && (gy - 1050.0).abs() < 1e-6, "{gx} {gy}");
        // a position far outside stays on its own side of the ball
        let (_, far_east) = s.lat_lon(5000.0, 1000.0);
        assert!((far_east - 150.0).abs() < 1e-9, "{far_east}");
        // a lone region is not blown up to the whole planet
        let one = Spread::around([(500.0, 500.0)]);
        assert!(one.x1 - one.x0 >= MIN_SPAN);
        // nothing known: the whole grid
        assert_eq!(Spread::around(std::iter::empty()), Spread::default());
        assert!(Spread::default().degrees_per_square() < 0.2);
    }

    #[test]
    fn the_map_has_land_coasts_and_heat_where_the_grid_has_them() {
        let mut land = Land::default();
        for gx in (960..1040).step_by(CELL as usize) {
            for gy in (960..1040).step_by(CELL as usize) {
                land.mark_region(gx, gy);
            }
        }
        let squares = land.squares();
        let spread = Spread::around(squares);
        let (lat, lon) = spread.lat_lon(1000.0, 1000.0);
        let heat = [Heat { lat, lon, value: 1.0 }];
        let map = build_map(&land, &spread, &heat);
        assert_eq!(map.len(), MAP_W * MAP_H * 4);
        let at = |lat: f64, lon: f64| {
            let x = ((lon + 180.0) / 360.0 * MAP_W as f64) as usize;
            let y = ((90.0 - lat) / 180.0 * MAP_H as f64) as usize;
            &map[(y * MAP_W + x) * 4..(y * MAP_W + x) * 4 + 4]
        };
        let centre = at(lat, lon);
        assert!(centre[1] > 140, "inland: {}", centre[1]);
        assert!(centre[2] > 200, "the heat at the busy place");
        let far = at(lat, lon + 170.0);
        assert!(far[1] < 120 && far[2] == 0, "the sea far away, no heat");
        // round trip through the spread
        let (gx, gy) = spread.grid_of(lat, lon);
        assert!((gx - 1000.0).abs() < 1e-6 && (gy - 1000.0).abs() < 1e-6);
        assert_eq!(heat_value(0, 10), 0.0);
        assert_eq!(heat_value(10, 10), 1.0);
        assert!(heat_value(10, 300) > 0.3);
    }

    #[test]
    fn a_released_drag_keeps_turning_then_stops() {
        let mut v = View::default();
        v.fling(500.0, 0.0);
        let start = v.lon0;
        assert!(v.tick(0.05, false));
        assert!(v.lon0 < start, "a drag to the right turns the west in");
        for _ in 0..200 {
            v.tick(0.05, false);
        }
        assert_eq!(v.spin, (0.0, 0.0));
        v.zoom = 3.0;
        v.reset();
        assert_eq!(v.zoom, 1.0);
    }

    #[test]
    fn the_middle_faces_the_viewer_and_the_back_is_hidden() {
        let v = View {
            tilt: 0.0,
            ..View::default()
        };
        let front = v.project(0.0, 0.0);
        assert!((front.x).abs() < 1e-9 && (front.y).abs() < 1e-9 && (front.z - 1.0).abs() < 1e-9);
        assert!(v.project(0.0, 180.0).z < 0.0);
        // east is to the right, north is up (y down on screen)
        assert!(v.project(0.0, 30.0).x > 0.0);
        assert!(v.project(30.0, 0.0).y < 0.0);
    }

    #[test]
    fn dragging_turns_and_tilts_within_bounds() {
        let mut v = View::default();
        v.drag(100.0, 0.0);
        assert!(v.lon0 < 0.0, "dragging right brings the west in");
        for _ in 0..100 {
            v.drag(0.0, 100.0);
        }
        assert_eq!(v.tilt, 70.0);
        v.lon0 = 179.0;
        v.drag(-10.0, 0.0);
        assert!(v.lon0 < -170.0, "wraps around the date line");
        // a notch of the wheel, in one frame or in twenty
        v.wheel(50.0);
        let notch = v.zoom;
        assert!((1.2..1.3).contains(&notch), "{notch}");
        v.zoom = 1.0;
        for _ in 0..20 {
            v.wheel(2.5);
        }
        assert!((v.zoom - notch).abs() < 1e-9);
        v.wheel(5000.0);
        assert_eq!(v.zoom, 4.0);
        v.wheel(-5000.0);
        assert_eq!(v.zoom, 0.7);
    }

    #[test]
    fn a_focus_turns_to_the_place_then_rests_then_drifts() {
        let mut v = View::default();
        v.focus(20.0, 120.0);
        // three seconds: turned, and not yet drifting (that comes after six)
        for _ in 0..60 {
            v.tick(0.05, false);
        }
        assert!((v.lon0 - 120.0).abs() < 0.1 && (v.tilt - 20.0).abs() < 0.1);
        assert!(v.target.is_none());
        let before = v.lon0;
        v.idle = 0.0;
        assert!(!v.tick(0.05, false), "touched lately: still");
        v.idle = 10.0;
        assert!(v.tick(0.05, false));
        assert!(v.lon0 > before, "left alone: drifts east");
    }

    #[test]
    fn reduce_motion_never_drifts_and_jumps_to_a_place() {
        let mut v = View::default();
        let start = (v.lon0, v.tilt);
        v.idle = 60.0;
        for _ in 0..100 {
            assert!(!v.tick(0.05, true), "no idle drift, nothing to redraw");
        }
        assert_eq!((v.lon0, v.tilt), start);
        v.fling(800.0, 0.0);
        assert!(!v.tick(0.05, true), "no swing either");
        assert_eq!(v.lon0, start.0);
        v.focus(20.0, 120.0);
        assert!(v.tick(0.05, true), "one redraw for the jump");
        assert!((v.lon0 - 120.0).abs() < 1e-9 && (v.tilt - 20.0).abs() < 1e-9);
        assert!(!v.tick(0.05, true));
    }

    #[test]
    fn the_map_sea_is_sea_and_land_is_land() {
        assert!(is_sea(32, 64, 96));
        assert!(is_sea(20, 70, 120));
        assert!(!is_sea(90, 110, 70), "grass");
        assert!(!is_sea(200, 200, 200), "a road");
        assert!(!is_sea(10, 20, 40), "too dark for the sea");
    }

    #[test]
    fn land_comes_from_tiles_and_known_regions() {
        let mut land = Land::default();
        // a 64 x 64 tile: sea, with its north-west quarter land
        let (w, h) = (64usize, 64usize);
        let mut px = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let at = (y * w + x) * 4;
                let c = if x < w / 2 && y < h / 2 { [90, 110, 70] } else { [32, 64, 96] };
                px[at..at + 3].copy_from_slice(&c);
                px[at + 3] = 255;
            }
        }
        land.add_tile(1, 2, w, h, &px);
        let per = TILE_SPAN / CELL;
        // the picture's top is north: high cell y
        assert!(land.is_land(per, 2 * per + per - 1));
        assert!(!land.is_land(per, 2 * per));
        assert!(!land.is_land(2 * per - 1, 2 * per + per - 1));
        // about a quarter of the tile's 16 x 16 cells (the samples sit one
        // pixel into each cell, so the border row and column may count)
        assert!((64..=81).contains(&land.count()), "{}", land.count());
        land.mark_region(1000, 1000);
        assert!(land.is_land(1000 / CELL, 1000 / CELL));
        let n = land.cells().len();
        assert_eq!(n, land.count());
        let mut again = Land::from_bytes(&land.to_bytes()).expect("same size");
        assert_eq!(again.count(), land.count());
        assert!(Land::from_bytes(&[1, 2, 3]).is_none());
        // the land kept on the disk, and what was found while it was read
        let mut found = Land::default();
        found.mark_region(1000, 1000);
        found.mark_region(1200, 900);
        found.add(&again);
        assert_eq!(found.count(), n + 1);
        assert_eq!(found.cells().len(), found.count());
        assert!(found.is_land(1200 / CELL, 900 / CELL) && found.is_land(per, 2 * per + per - 1));
        again.add(&found);
        assert_eq!(again.to_bytes(), found.to_bytes());
    }
}
