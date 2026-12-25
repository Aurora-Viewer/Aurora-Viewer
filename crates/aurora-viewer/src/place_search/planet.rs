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
//!   and left alone it drifts slowly;
//! - seen close it becomes the grid's flat map, north up (`Lens`; the user's
//!   request, 2026-12-24).

use crate::ui::worldmap::globe::{GRID_CENTER, from_local, to_local};
use glam::{DMat2, DMat3, DVec2, DVec3};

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
        let p = self.on_ball(DVec2::new(gx, gy));
        (p.y.clamp(-1.0, 1.0).asin().to_degrees(), p.x.atan2(p.z).to_degrees())
    }

    /// The same as a direction from the ball's middle: x east, y north, z
    /// towards latitude and longitude 0.
    fn on_ball(&self, g: DVec2) -> DVec3 {
        let offset = self.offset(g).clamp_length_max(FARTHEST * REGIONS_PER_DEGREE);
        to_local(GRID_CENTER, GRID_CENTER + offset)
    }

    /// Whether `g` lies on the spread part.
    fn has(&self, g: DVec2) -> bool {
        (self.x0..=self.x1).contains(&g.x) && (self.y0..=self.y1).contains(&g.y)
    }

    /// How far `g` is from the middle, in regions of the cap.
    fn offset(&self, g: DVec2) -> DVec2 {
        let (middle, scale) = self.chart();
        (g - middle) * scale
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

    /// The angle (radians) a grid square takes at the middle in its longer
    /// direction; nowhere on the ball does it take more.
    pub fn longest_angle(&self) -> f64 {
        (self.chart().1.max_element() / REGIONS_PER_DEGREE).to_radians()
    }

    /// The angle (radians) a grid square takes at the middle, the same
    /// across and up for as large a square: the flat map's scale is the
    /// ball's radius times this.
    fn square_angle(&self) -> f64 {
        let (_, scale) = self.chart();
        ((scale.x * scale.y).sqrt() / REGIONS_PER_DEGREE).to_radians()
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
    /// How the sky behind the globe is turned (longitude, tilt): with the
    /// drags alone (`SKY_SHARE`). The globe's own turns, its drift and those
    /// to a place, leave the stars and the moon where they are.
    pub sky: (f64, f64),
}

/// The tilt goes this far to the north and south.
const TILT_MAX: f64 = 70.0;
/// The share of a drag the sky turns with: the stars are far away, and the
/// moon stays in view while the globe is looked at from all sides.
const SKY_SHARE: f64 = 0.25;
/// The smallest globe, and the largest where the grid's map may not show.
const ZOOM_OUT: f64 = 0.7;
const ZOOM_GLOBE: f64 = 4.0;

impl Default for View {
    fn default() -> Self {
        View {
            lon0: 0.0,
            tilt: 18.0,
            zoom: 1.0,
            target: None,
            idle: 0.0,
            spin: (0.0, 0.0),
            sky: (0.0, 0.0),
        }
    }
}

fn wrap180(deg: f64) -> f64 {
    (deg + 540.0).rem_euclid(360.0) - 180.0
}

/// The globe's radius at zoom 1 in a view of `side` pixels.
pub fn globe_radius(side: f32) -> f32 {
    side * 0.43
}

impl View {
    /// Turns a direction from the ball's middle (`Spread::on_ball`) as the
    /// globe is: x to the right, y up, z towards the viewer. Seen from afar
    /// (an orthographic view), x and y are where it is on the globe.
    fn turned(&self) -> DMat3 {
        DMat3::from_rotation_x(self.tilt.to_radians()) * DMat3::from_rotation_y(-self.lon0.to_radians())
    }

    /// The latitude and longitude under a point of the globe (from its
    /// centre, in units of the radius, y down: the inverse of `turned`);
    /// none off the globe.
    fn unproject(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let z = 1.0 - x * x - y * y;
        if z <= 0.0 {
            return None;
        }
        let (z, up) = (z.sqrt(), -y);
        let (st, ct) = self.tilt.to_radians().sin_cos();
        let (py, pz) = (ct * up + st * z, ct * z - st * up);
        Some((py.clamp(-1.0, 1.0).asin().to_degrees(), self.lon0 + x.atan2(pz).to_degrees()))
    }

    /// Turns by degrees of longitude and tilt, the sky with it.
    fn turn(&mut self, lon: f64, tilt: f64) {
        self.lon0 = wrap180(self.lon0 + lon);
        let tilted = (self.tilt + tilt).clamp(-TILT_MAX, TILT_MAX);
        self.sky.0 += lon * SKY_SHARE;
        self.sky.1 += (tilted - self.tilt) * SKY_SHARE;
        self.tilt = tilted;
    }

    /// The user took hold of it: no flight, no swing, no drift.
    fn touched(&mut self) {
        self.target = None;
        self.idle = 0.0;
        self.spin = (0.0, 0.0);
    }

    /// A drag of (dx, dy) pixels.
    pub fn drag(&mut self, dx: f64, dy: f64) {
        let k = 0.32 / self.zoom;
        self.turn(-dx * k, dy * k);
        self.touched();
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
    /// frames: it zooms as far however many they are. What is seen at `at`
    /// (pixels from the middle: the pointer) stays there; the middle does
    /// where nothing is held there (`Lens::hold`), and on the way to a place.
    pub fn wheel(&mut self, points: f64, at: DVec2, spread: &Spread, window: Window) {
        if points == 0.0 {
            return;
        }
        let held = match self.target {
            None => Lens::new(*self, *spread, window).hold(at),
            Some(_) => None,
        };
        self.zoom = (self.zoom * (points / 150.0).exp2()).clamp(ZOOM_OUT, window.zoom_max(spread));
        self.idle = 0.0;
        if let Some(g) = held {
            self.bring(g, at, spread, window);
        }
    }

    /// Keeps the zoom within what the window allows: another size, or the
    /// grid's map no longer to be shown.
    pub fn fit(&mut self, spread: &Spread, window: Window) {
        self.zoom = self.zoom.clamp(ZOOM_OUT, window.zoom_max(spread));
    }

    /// Turns, or on the flat map moves, so that the grid position `g` is
    /// seen at `at` (pixels from the middle). False, and nothing done, where
    /// no turn of the globe does it (past its rim, or further from its axis
    /// than the parallel of `g` is wide) or only one off the spread part.
    pub fn bring(&mut self, g: DVec2, at: DVec2, spread: &Spread, window: Window) -> bool {
        let lens = Lens::new(*self, *spread, window);
        self.idle = 0.0;
        // the middle stays on the spread part, or no further off it than it
        // is: zoomed in on, the open sea makes no jump
        let lo = DVec2::new(spread.x0, spread.y0).min(lens.middle);
        let hi = DVec2::new(spread.x1, spread.y1).max(lens.middle);
        if lens.flat >= 1.0 {
            let g = (g - DVec2::new(at.x, -at.y) / lens.scale).clamp(lo, hi);
            let (lat, lon) = spread.lat_lon(g.x, g.y);
            (self.lon0, self.tilt) = (lon, lat.clamp(-TILT_MAX, TILT_MAX));
            return true;
        }
        // on the globe, and while it flattens: Newton's method on the two
        // angles, with the slopes measured (points per degree)
        let seen = |view: &View| Lens::new(*view, *spread, window).at(g).0;
        let mut view = *self;
        let mut now = seen(&view);
        for _ in 0..8 {
            if now.distance(at) < NEAR {
                break;
            }
            let step = 1e-3 / view.zoom;
            let east = View {
                lon0: view.lon0 + step,
                ..view
            };
            let north = View {
                tilt: view.tilt + step,
                ..view
            };
            let slopes = DMat2::from_cols((seen(&east) - now) / step, (seen(&north) - now) / step);
            if slopes.determinant().abs() < SLIPS * lens.radius.to_radians().powi(2) {
                return false;
            }
            let turn = (slopes.inverse() * (at - now)).clamp_length_max(20.0);
            view.lon0 = wrap180(view.lon0 + turn.x);
            view.tilt = (view.tilt + turn.y).clamp(-TILT_MAX, TILT_MAX);
            now = seen(&view);
        }
        let middle = DVec2::from(spread.grid_of(view.tilt, view.lon0));
        let there = now.distance(at) < FOUND && middle.cmpge(lo).all() && middle.cmple(hi).all();
        if there {
            *self = view;
        }
        there
    }

    /// The user drags the map: the grid position `g` follows the pointer, as
    /// far as it can (`bring`).
    pub fn grab(&mut self, g: DVec2, at: DVec2, spread: &Spread, window: Window) -> bool {
        self.touched();
        self.bring(g, at, spread, window)
    }

    /// The spread part of the grid was made again while its map is shown:
    /// the same spot stays in the middle, as large as before, and a flight
    /// goes on to the same place.
    pub fn respread(&mut self, old: &Spread, new: &Spread) {
        let moved = |lat: f64, lon: f64| {
            let (gx, gy) = old.grid_of(lat, lon);
            let (lat, lon) = new.lat_lon(gx, gy);
            (lon, lat.clamp(-TILT_MAX, TILT_MAX))
        };
        (self.lon0, self.tilt) = moved(self.tilt, self.lon0);
        self.target = self.target.map(|(lon, tilt)| moved(tilt, lon));
        self.zoom *= old.square_angle() / new.square_angle();
    }

    /// Turn to a place.
    pub fn focus(&mut self, lat: f64, lon: f64) {
        self.target = Some((lon, lat.clamp(-TILT_MAX, TILT_MAX)));
        self.idle = 0.0;
    }

    /// Advance `dt` seconds: turning to the target, else a slow drift once
    /// nobody touched it for 6 s (`drifts`: not on the map). Whether it still
    /// moves. `still` (Reduce motion): no drift and no swing; a target is
    /// reached at once.
    pub fn tick(&mut self, dt: f64, still: bool, drifts: bool) -> bool {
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
            self.turn(self.spin.0 * dt, self.spin.1 * dt);
            let damp = (-3.0 * dt).exp();
            self.spin = (self.spin.0 * damp, self.spin.1 * damp);
            self.idle = 0.0;
            return true;
        }
        self.spin = (0.0, 0.0);
        if let Some((lon, tilt)) = self.target {
            let d_lon = wrap180(lon - self.lon0);
            let d_tilt = tilt - self.tilt;
            // there once what is left does not show, at any zoom
            if d_lon.abs().max(d_tilt.abs()) < 0.05 / self.zoom.max(1.0) {
                (self.lon0, self.tilt) = (wrap180(lon), tilt);
                self.target = None;
            } else {
                let k = (dt * 4.0).min(1.0);
                self.lon0 = wrap180(self.lon0 + d_lon * k);
                self.tilt += d_tilt * k;
            }
            return true;
        }
        if drifts && self.idle > 6.0 {
            self.lon0 = wrap180(self.lon0 + dt * 2.5);
            return true;
        }
        false
    }
}

/// The window the planet is seen through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    /// The globe's radius at zoom 1 (points).
    pub radius: f64,
    /// How far the window's farthest corner is from the globe's centre.
    pub reach: f64,
    /// The grid's map may show (not under RLVa @showworldmap, nor on a grid
    /// without a map server).
    pub map: bool,
}

/// The flat map at its closest: points per region (the finest tiles, twice
/// as large).
const SCALE_MAX: f64 = 512.0;
/// When the map comes, as a share of the zoom at which the globe's disc
/// fills the window: its tiles come out on the globe (`LIGHT`), then the
/// globe flattens (`FLAT`).
const LIGHT: (f64, f64) = (0.85, 1.5);
const FLAT: (f64, f64) = (1.25, 2.5);
/// A spot is held under the pointer up to this share of the globe's radius.
const HOLD: f64 = 0.85;
/// It is let go where the turns to follow the pointer get too large, towards
/// the rim and by the poles: where it moves with a degree, across times up,
/// by less than this share of what the middle does.
const SLIPS: f64 = 0.2;
/// How near (points) a position is found: what is left grows with the zoom,
/// a wheel step after the other. Further off than `FOUND`, there is none.
const NEAR: f64 = 1e-6;
const FOUND: f64 = 0.5;

impl Window {
    fn zoom_max(&self, spread: &Spread) -> f64 {
        if !self.map {
            return ZOOM_GLOBE;
        }
        // never short of the flat map, in however small a window
        let whole = self.reach / self.radius * FLAT.1;
        (SCALE_MAX / (self.radius * spread.square_angle())).max(whole)
    }

    /// How far a stage has come at `zoom`: 0 to 1, by doublings, eased.
    fn stage(&self, zoom: f64, (from, to): (f64, f64)) -> f64 {
        if !self.map {
            return 0.0;
        }
        let fills = self.reach / self.radius;
        let t = ((zoom / (fills * from)).ln() / (to / from).ln()).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

/// Where the grid is seen in one frame. Whole, the planet is a globe. Closer,
/// once its disc fills the window, the world map's tiles come out on it
/// (`light`), and it flattens (`flat`): each grid position goes from where
/// the globe has it to where the map has it, north up and undistorted, about
/// the same middle and as large there. The zoom goes on in the flat map.
#[derive(Debug, Clone, Copy)]
pub struct Lens {
    pub view: View,
    pub spread: Spread,
    /// The globe's radius (points).
    pub radius: f64,
    /// The flat map's points per region.
    pub scale: f64,
    pub light: f64,
    pub flat: f64,
    /// The grid position in the middle.
    pub middle: DVec2,
    /// `View::turned`.
    turned: DMat3,
}

impl Lens {
    pub fn new(view: View, spread: Spread, window: Window) -> Lens {
        let radius = window.radius * view.zoom;
        let (gx, gy) = spread.grid_of(view.tilt, view.lon0);
        Lens {
            view,
            spread,
            radius,
            scale: radius * spread.square_angle(),
            light: window.stage(view.zoom, LIGHT),
            flat: window.stage(view.zoom, FLAT),
            middle: DVec2::new(gx, gy),
            turned: view.turned(),
        }
    }

    /// Where a grid position is seen (points from the middle, y down), and
    /// how much it faces the viewer: 1 in the middle of the globe and
    /// everywhere on the map, 0 at the rim, below 0 behind the globe.
    pub fn at(&self, g: DVec2) -> (DVec2, f64) {
        let d = (g - self.middle) * self.scale;
        let flat = DVec2::new(d.x, -d.y);
        if self.flat >= 1.0 {
            return (flat, 1.0);
        }
        let q = self.turned * self.spread.on_ball(g);
        let globe = DVec2::new(q.x, -q.y) * self.radius;
        let facing = if q.z > 0.0 { q.z + (1.0 - q.z) * self.flat } else { q.z };
        (globe.lerp(flat, self.flat), facing)
    }

    /// The grid position seen at `at` (points from the middle); none off the
    /// globe.
    pub fn grid_at(&self, at: DVec2) -> Option<DVec2> {
        let flat = self.middle + DVec2::new(at.x, -at.y) / self.scale;
        if self.flat >= 1.0 {
            return Some(flat);
        }
        let (lat, lon) = self.view.unproject(at.x / self.radius, at.y / self.radius)?;
        let (gx, gy) = self.spread.grid_of(lat, lon);
        let mut g = DVec2::new(gx, gy);
        if self.flat <= 0.0 {
            return Some(g);
        }
        // while it flattens: Newton's method, from between the two
        g = g.lerp(flat, self.flat);
        for _ in 0..8 {
            let now = self.at(g).0;
            if now.distance(at) < NEAR {
                break;
            }
            const STEP: f64 = 1e-3;
            let slope = |by: DVec2| (self.at(g + by * STEP).0 - now) / STEP;
            let slopes = DMat2::from_cols(slope(DVec2::X), slope(DVec2::Y));
            if slopes.determinant().abs() < 1e-9 {
                return None;
            }
            g += slopes.inverse() * (at - now);
        }
        // found, and in front: towards the globe's far point the two views
        // are too far apart for one between them
        let (seen, facing) = self.at(g);
        (seen.distance(at) < FOUND && facing > 0.0).then_some(g)
    }

    /// The grid position to hold at `at` while the view is zoomed or dragged
    /// (`View::bring`): on the flat map any, as far as `Spread::lat_lon`
    /// goes; on the globe one of the spread part, not near the rim. The open
    /// sea around it is no place to zoom in on.
    pub fn hold(&self, at: DVec2) -> Option<DVec2> {
        self.grid_at(at).filter(|&g| {
            if self.flat >= 1.0 {
                self.spread.offset(g).length() <= FARTHEST * REGIONS_PER_DEGREE
            } else {
                at.length() < self.radius * HOLD && self.spread.has(g)
            }
        })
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
        assert!(v.tick(0.05, false, true));
        assert!(v.lon0 < start, "a drag to the right turns the west in");
        for _ in 0..200 {
            v.tick(0.05, false, true);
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
        let lens = Lens::new(v, wide(), WINDOW);
        let seen = |lat: f64, lon: f64| lens.at(lens.spread.grid_of(lat, lon).into());
        let (at, facing) = seen(0.0, 0.0);
        assert!(at.length() < 1e-9 && (facing - 1.0).abs() < 1e-9);
        assert!(seen(0.0, 140.0).1 < 0.0);
        // east is to the right, north is up (y down on screen)
        assert!((seen(0.0, 30.0).0 - DVec2::new(127.5, 0.0)).length() < 1e-9);
        assert!((seen(30.0, 0.0).0 - DVec2::new(0.0, -127.5)).length() < 1e-9);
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
        let spread = Spread::default();
        let closed = Window { map: false, ..WINDOW };
        let wheel = |v: &mut View, points: f64| v.wheel(points, DVec2::ZERO, &spread, closed);
        wheel(&mut v, 50.0);
        let notch = v.zoom;
        assert!((1.2..1.3).contains(&notch), "{notch}");
        v.zoom = 1.0;
        for _ in 0..20 {
            wheel(&mut v, 2.5);
        }
        assert!((v.zoom - notch).abs() < 1e-9);
        // where the grid's map may not show, the globe stays a globe
        wheel(&mut v, 5000.0);
        assert_eq!(v.zoom, 4.0);
        let lens = Lens::new(v, spread, closed);
        assert_eq!((lens.light, lens.flat), (0.0, 0.0));
        wheel(&mut v, -5000.0);
        assert_eq!(v.zoom, 0.7);
    }

    /// A widened Discover: the globe's radius at zoom 1, and the window's
    /// farthest corner.
    const WINDOW: Window = Window {
        radius: 255.0,
        reach: 700.0,
        map: true,
    };

    /// A spread part like the main grid's.
    fn wide() -> Spread {
        Spread::around([(400.0, 400.0), (1820.0, 1720.0)])
    }

    /// Closer and closer: the globe, its map lit, then flat: north up, as
    /// large across as up, the same spot in the middle all the way.
    #[test]
    fn the_globe_becomes_the_grids_map() {
        let spread = wide();
        let place = DVec2::new(1300.5, 1420.25);
        let mut v = View::default();
        let (lat, lon) = spread.lat_lon(place.x, place.y);
        (v.lon0, v.tilt) = (lon, lat);
        let mut stages = Vec::new();
        for notch in 0..40 {
            let lens = Lens::new(v, spread, WINDOW);
            let (at, facing) = lens.at(place);
            assert!(at.length() < 1e-6 && facing > 0.999_999, "{at} at zoom {}", v.zoom);
            stages.push((lens.light, lens.flat));
            if notch == 0 {
                assert_eq!((lens.light, lens.flat), (0.0, 0.0), "the whole globe");
                assert!(lens.at(DVec2::new(420.0, 420.0)).1 < 0.0, "the far side is behind");
            }
            if lens.flat >= 1.0 {
                let east = lens.at(place + DVec2::X).0;
                let north = lens.at(place + DVec2::Y).0;
                assert!((east - DVec2::new(lens.scale, 0.0)).length() < 1e-6, "{east}");
                assert!((north - DVec2::new(0.0, -lens.scale)).length() < 1e-6, "{north}");
            }
            v.wheel(50.0, DVec2::ZERO, &spread, WINDOW);
        }
        assert!(stages.windows(2).all(|s| s[0].0 <= s[1].0 && s[0].1 <= s[1].1), "{stages:?}");
        assert!(stages.iter().any(|s| s.0 > 0.0 && s.1 == 0.0), "lit before it flattens");
        assert_eq!(stages.last(), Some(&(1.0, 1.0)));
        let closest = Lens::new(v, spread, WINDOW);
        assert!((closest.scale - SCALE_MAX).abs() < 1e-6, "{}", closest.scale);
        // and back out to the globe, over the same spot
        for _ in 0..40 {
            v.wheel(-50.0, DVec2::ZERO, &spread, WINDOW);
        }
        assert_eq!(v.zoom, 0.7);
        assert!(wrap180(v.lon0 - lon).abs() < 1e-6 && (v.tilt - lat).abs() < 1e-6);
    }

    /// The spot under the pointer is the one looked at: it stays there from
    /// the globe to the closest map.
    #[test]
    fn the_wheel_goes_to_what_is_under_the_pointer() {
        let spread = wide();
        for at in [DVec2::new(120.0, -90.0), DVec2::new(-150.0, 60.0)] {
            let mut v = View::default();
            let held = Lens::new(v, spread, WINDOW).grid_at(at).expect("on the globe");
            while v.zoom < WINDOW.zoom_max(&spread) {
                v.wheel(12.5, at, &spread, WINDOW);
                let seen = Lens::new(v, spread, WINDOW).at(held).0;
                assert!(seen.distance(at) < 0.5, "{seen} for {at} at zoom {}", v.zoom);
            }
        }
        // off the globe the middle stays
        let mut v = View::default();
        let before = (v.lon0, v.tilt);
        v.wheel(50.0, DVec2::new(400.0, 0.0), &spread, WINDOW);
        assert_eq!((v.lon0, v.tilt), before);
    }

    #[test]
    fn a_point_of_the_window_is_found_on_the_grid_at_every_zoom() {
        let spread = wide();
        let mut v = View {
            lon0: 25.0,
            tilt: -12.0,
            ..View::default()
        };
        while v.zoom < WINDOW.zoom_max(&spread) {
            let lens = Lens::new(v, spread, WINDOW);
            for at in [DVec2::ZERO, DVec2::new(140.0, 90.0), DVec2::new(-60.0, -150.0)] {
                let g = lens.grid_at(at).expect("on the globe");
                assert!(lens.at(g).0.distance(at) < 0.1, "{g} for {at} at zoom {}", v.zoom);
            }
            v.wheel(37.0, DVec2::ZERO, &spread, WINDOW);
        }
        assert!(Lens::new(View::default(), spread, WINDOW).grid_at(DVec2::new(256.0, 0.0)).is_none());
    }

    /// On the map a drag takes along what is under the pointer; the map ends
    /// where the spread part of the grid does.
    #[test]
    fn a_drag_takes_the_map_along() {
        let spread = wide();
        for zoom in [3.0, 4.5, 9.0, 200.0] {
            let mut v = View { zoom, ..View::default() };
            let (from, to) = (DVec2::new(40.0, 30.0), DVec2::new(-55.0, 75.0));
            let held = Lens::new(v, spread, WINDOW).grid_at(from).expect("on the grid");
            v.focus(20.0, 20.0);
            v.grab(held, to, &spread, WINDOW);
            assert!(v.target.is_none(), "the flight ends");
            let seen = Lens::new(v, spread, WINDOW).at(held).0;
            assert!(seen.distance(to) < 0.5, "{seen} for {to} at zoom {zoom}");
        }
        let mut v = View {
            zoom: 50.0,
            ..View::default()
        };
        v.grab(DVec2::new(5000.0, 1000.0), DVec2::ZERO, &spread, WINDOW);
        let middle = Lens::new(v, spread, WINDOW).middle;
        assert!((middle.x - spread.x1).abs() < 1e-6, "{middle}");
    }

    /// A drag of the lit globe that goes past its rim, or as far as it
    /// tilts, turns it no faster than the pointer moves, and does not flip
    /// it over.
    #[test]
    fn a_drag_past_the_rim_does_not_flip_the_globe() {
        let spread = wide();
        for zoom in [2.4, 2.8, 3.3] {
            for (from, way) in [
                (DVec2::ZERO, DVec2::X),
                (DVec2::new(-200.0, 150.0), DVec2::new(0.8, -0.6)),
                (DVec2::new(250.0, 100.0), DVec2::Y),
                (DVec2::new(250.0, 100.0), DVec2::NEG_Y),
            ] {
                let mut v = View { zoom, ..View::default() };
                let held = Lens::new(v, spread, WINDOW).hold(from).expect("on the globe");
                let mut far = true;
                for step in 0..500 {
                    let before = v;
                    let there = v.grab(held, from + way * (step as f64 * 4.0), &spread, WINDOW);
                    assert!(there || step > 50, "{step}");
                    far &= there;
                    let turned = wrap180(v.lon0 - before.lon0).abs().max((v.tilt - before.tilt).abs());
                    assert!(turned < 4.0, "{turned} degrees at step {step}, zoom {zoom}, {from} to {way}");
                }
                assert!(!far);
            }
        }
    }

    /// On the open sea off the spread part, and on the globe's far side, the
    /// wheel makes no jump either: from one step to the next, what is in the
    /// middle stays near it.
    #[test]
    fn the_wheel_makes_no_jump_on_the_open_sea() {
        let spread = wide();
        for (lon0, tilt) in [(0.0, 18.0), (100.0, 40.0), (170.0, 18.0), (180.0, -30.0)] {
            for at in [DVec2::new(0.0, -200.0), DVec2::new(150.0, 100.0), DVec2::ZERO] {
                let mut v = View {
                    lon0,
                    tilt,
                    ..View::default()
                };
                while v.zoom < WINDOW.zoom_max(&spread) {
                    let before = v;
                    v.wheel(5.0, at, &spread, WINDOW);
                    let turned = wrap180(v.lon0 - before.lon0).abs().max((v.tilt - before.tilt).abs());
                    assert!(turned < 3.0, "{turned} degrees at zoom {}, {at}, from {lon0}, {tilt}", v.zoom);
                }
            }
        }
    }

    /// A place picked on the map comes to its middle, exactly at any zoom,
    /// and nothing drifts away from it.
    #[test]
    fn a_place_is_reached_on_the_map_too() {
        let spread = wide();
        let place = DVec2::new(1010.75, 1622.5);
        let mut v = View {
            zoom: 600.0,
            ..View::default()
        };
        let (lat, lon) = spread.lat_lon(place.x, place.y);
        v.focus(lat, lon);
        for _ in 0..100 {
            v.tick(0.05, false, false);
        }
        assert!(v.target.is_none());
        assert!(Lens::new(v, spread, WINDOW).at(place).0.length() < 1e-3);
        v.idle = 60.0;
        assert!(!v.tick(0.05, false, false), "a map does not drift");
    }

    /// More land found while the map is shown: the same spot, as large.
    #[test]
    fn a_wider_spread_leaves_the_map_as_it_is() {
        let (old, new) = (wide(), Spread::around([(300.0, 400.0), (1900.0, 1720.0)]));
        let mut v = View {
            lon0: 12.0,
            tilt: 8.0,
            zoom: 90.0,
            target: Some((30.0, -10.0)),
            ..View::default()
        };
        let before = Lens::new(v, old, WINDOW);
        v.respread(&old, &new);
        let after = Lens::new(v, new, WINDOW);
        assert!(before.middle.distance(after.middle) < 1e-6);
        assert!((before.scale / after.scale - 1.0).abs() < 1e-9);
        let (lon, tilt) = v.target.expect("the flight goes on");
        let (was, is) = (old.grid_of(-10.0, 30.0), new.grid_of(tilt, lon));
        assert!((was.0 - is.0).abs() < 1e-6 && (was.1 - is.1).abs() < 1e-6);
    }

    /// The stars turn with a drag, a share of it, and stand still while the
    /// globe turns by itself or to a place.
    #[test]
    fn the_sky_turns_with_the_drags_alone() {
        let mut v = View::default();
        v.focus(20.0, 120.0);
        for _ in 0..80 {
            v.tick(0.05, false, true);
        }
        v.idle = 10.0;
        v.tick(0.05, false, true);
        v.wheel(50.0, DVec2::new(80.0, 20.0), &wide(), WINDOW);
        assert_eq!(v.sky, (0.0, 0.0));
        let lon0 = v.lon0;
        v.drag(100.0, 0.0);
        assert!((v.sky.0 - (v.lon0 - lon0) * SKY_SHARE).abs() < 1e-9 && v.sky.0 < 0.0);
        for _ in 0..50 {
            v.drag(0.0, 100.0);
        }
        assert!(v.sky.1 < TILT_MAX * SKY_SHARE + 1e-9, "no further than the globe tilts");
        v.reset();
        assert_eq!(v.sky, (0.0, 0.0));
    }

    #[test]
    fn a_focus_turns_to_the_place_then_rests_then_drifts() {
        let mut v = View::default();
        v.focus(20.0, 120.0);
        // three seconds: turned, and not yet drifting (that comes after six)
        for _ in 0..60 {
            v.tick(0.05, false, true);
        }
        assert!((v.lon0 - 120.0).abs() < 0.1 && (v.tilt - 20.0).abs() < 0.1);
        assert!(v.target.is_none());
        let before = v.lon0;
        v.idle = 0.0;
        assert!(!v.tick(0.05, false, true), "touched lately: still");
        v.idle = 10.0;
        assert!(v.tick(0.05, false, true));
        assert!(v.lon0 > before, "left alone: drifts east");
    }

    #[test]
    fn reduce_motion_never_drifts_and_jumps_to_a_place() {
        let mut v = View::default();
        let start = (v.lon0, v.tilt);
        v.idle = 60.0;
        for _ in 0..100 {
            assert!(!v.tick(0.05, true, true), "no idle drift, nothing to redraw");
        }
        assert_eq!((v.lon0, v.tilt), start);
        v.fling(800.0, 0.0);
        assert!(!v.tick(0.05, true, true), "no swing either");
        assert_eq!(v.lon0, start.0);
        v.focus(20.0, 120.0);
        assert!(v.tick(0.05, true, true), "one redraw for the jump");
        assert!((v.lon0 - 120.0).abs() < 1e-9 && (v.tilt - 20.0).abs() < 1e-9);
        assert!(!v.tick(0.05, true, true));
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
