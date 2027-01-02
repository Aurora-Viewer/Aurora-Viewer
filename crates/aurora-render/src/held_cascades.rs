//! The sun's cascades kept from frame to frame.
//!
//! Each cascade drew every caster in its square at each frame. Most of what
//! the sun lights stands still. Each cascade gets a layer aside that holds
//! the depth of its casters that stand still (`gpu_cull::kept_kind`,
//! `kept_near`); a frame lays the layer over the cascade's tile and draws
//! what moves over it, as the projectors' kept maps do (held_projectors.rs).
//!
//! A cascade follows the camera, so its layer is anchored on the world
//! instead: while the light's direction, the cascade's size and its grid of
//! texels hold ([`Sun`]), two frames see the same texels of the world,
//! moved by a whole number of texels, and the layer is addressed around its
//! edges (texel of the tile minus [`Map::shift`], modulo its side). A frame
//! draws again only the parts the layer lacks ([`Again`]): the strips the
//! camera's move uncovered, and where a still caster came, went or changed
//! (`StillChanges`). The still casters of those parts come first in the
//! cascade's bin, counted apart (`gpu_cull::BIN_KEPT`); they are drawn into
//! the tile with the layer's own depths ([`Map::layer_vp`]), copied to the
//! layer, and the atlas is cleared for the frame's passes.
//!
//! Clipmaps of shadow maps scroll in the same way: "Cascaded shadow maps
//! with scrolling" in Ubisoft's "Rendering the world of Far Cry 4"
//! (McAuley, GDC 2015), Unreal Engine's virtual shadow maps, whose pages
//! are kept while the light and the casters under them stand still, and
//! Unity HDRP's cached directional shadows.
//!
//! What a layer holds depends on the eye only through where it was made
//! ([`DRIFT`]): a layer is drawn whole again once the eye has gone that far,
//! and a caster too near the limits to be told from there is drawn every
//! frame, by the rules of a frame without layers. So is one that changed a
//! moment ago ([`SETTLE`]: a change of level of detail fades on the clock).
//! While the sun, the field of view or the scene change at every frame the
//! layers rest and the cascades are drawn as before ([`REST`]).
//!
//! A layer is not made in one frame: it holds every still caster of its
//! square, three times what a frame without layers draws of it, and the
//! frame that drew one whole was the longest of all. It is made a band of
//! its columns a frame ([`BANDS`]); where it holds nothing yet
//! ([`Map::holes`]) its still casters are drawn by the rules of a frame
//! without layers, so the cascade is whole at every frame. Unreal Engine's
//! virtual shadow maps are spread in the same way, a level of the clipmap
//! a frame, in "Directional Light Shadows Compute Time-Slicing
//! Optimization" (Sikachev, Trush and Pavlovskyi, Graphics Programming
//! Conference 2024), and Babylon.js's cascades with
//! `staticCascadesPerFrame`.
//!
//! A layer is drawn again every few seconds whatever was told
//! ([`REFRESH`]), as it stands and a band a frame too. With
//! `AURORA_KEPT_SUN=check` it is drawn whole in one frame instead, and what
//! it held is compared with what is drawn, texel by texel, and logged with
//! how the layers stand (docs/TESTING.md). `AURORA_KEPT_SUN=0` draws every cascade
//! whole at each frame, as before; left to itself the renderer keeps them
//! only where the GPU's timings say it is quicker (kept_choice.rs).

use std::time::{Duration, Instant};

use glam::{DMat4, DVec3, DVec4, Mat4, Vec3};

use crate::compute_modules::ComputeModules;
use crate::gpu_cull::{KEPT_HOLES, KEPT_RECTS, UNSETTLED};
use crate::held_projectors::{REFRESH, SETTLE, StillChanges};
use crate::pipeline_cache::CachedPipelines;
use crate::shadow_cull::CASCADE_DEPTH_PAD;

pub(crate) const CASCADES: usize = 3;

/// How far the eye may go from where a layer was made, in metres, before
/// the layer is made again: the casters within that of the limits of the
/// shadows are drawn every frame instead.
pub(crate) const DRIFT: f32 = 8.0;
/// The share of [`DRIFT`], and of [`LIGHT_TURN`], from which a layer is
/// made again if no other is being made: the three do not come due
/// together, as they would about once a second under a sun that crosses
/// the sky in four hours.
const EARLY: [f32; CASCADES] = [0.6, 0.75, 0.9];
/// Step of a cascade's depths along the light, in metres: a frame's depths
/// are its layer's plus a whole number of steps ([`Map::lift`]).
const DEPTH_STEP: f64 = 16.0;
/// How far the sun may turn from the direction a layer was made along, in
/// radians: a shadow 10 m long then lags by 5 mm. Each layer keeps its own
/// direction ([`Held::sun`]).
const LIGHT_TURN: f32 = 5e-4;
/// `AURORA_KEPT_SUN=check`: how old a layer is drawn whole again as it
/// stands, to be compared, where [`REFRESH`] would leave a layer that
/// follows a camera on its way unchecked.
const CHECK_AGE: Duration = Duration::from_millis(250);
/// A layer that must be made again sooner than this after its last time
/// follows something that changes at every frame.
const QUICK: Duration = Duration::from_millis(200);
/// How long the cascades are then drawn as before. Not shorter than
/// [`SETTLE`]: what was changing when the rest began has settled at its end.
const REST: Duration = Duration::from_millis(500);
/// The share of a tile past which its layer is made again instead of its
/// parts drawn again.
const MOST_AGAIN: f64 = 0.5;
/// The bands of its columns a layer is made in, one a frame: a layer's
/// still casters are some three times what a frame without layers draws of
/// its cascade, so a band costs less than that frame's own drawing of it.
/// Of its columns, which run along a level line of the world
/// ([`Sun::right`]) and hold about as much each: under a slanting sun the
/// ground fills some of a tile's rows and leaves the others empty, and two
/// bands of rows out of four held nearly all of a layer's casters.
const BANDS: u32 = 4;
/// A layer holds the casters large enough at this share of the pixel scale
/// it was made under: the scale may fall that far (the dynamic resolution)
/// with no caster in a layer that a frame would leave out.
const SCALE_HELD: f32 = 0.8;
/// How much the pixel scale may grow before the layers are made again to
/// hold the casters it made large enough.
const SCALE_MOST: f32 = 1.5;
/// How much further the shadows may reach before the layers are made again
/// to hold the casters that brought in.
const REACH_MOST: f32 = 1.1;

/// `AURORA_KEPT_SUN`: whether the cascades can be kept (unless 0).
pub(crate) fn enabled() -> bool {
    crate::kept_choice::mode() != crate::kept_choice::Mode::Off
}

/// `AURORA_KEPT_SUN=check`: how the layers stand is logged once a second.
pub(crate) fn logged() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_KEPT_SUN").is_ok_and(|v| v == "check"))
}

/// The sphere a cascade must hold this frame: its slice of the view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fit {
    pub center: Vec3,
    pub radius: f32,
}

/// A part of a tile or of a layer, in texels from its first: `x0`, `y0` in,
/// `x1`, `y1` out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rect {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl Rect {
    pub fn width(&self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }

    pub fn height(&self) -> u32 {
        self.y1.saturating_sub(self.y0)
    }

    fn area(&self) -> u64 {
        u64::from(self.width()) * u64::from(self.height())
    }

    fn is_empty(&self) -> bool {
        self.area() == 0
    }

    pub fn union(self, o: Rect) -> Rect {
        Rect {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }

    /// The part in the clip space of a tile `side` texels across (x0, y0,
    /// x1, y1; texel rows go down while clip y goes up), as
    /// `CullFrame::kept_rects` takes it.
    pub fn clip(&self, side: u32) -> [f32; 4] {
        let at = |t: u32| t as f32 * 2.0 / side as f32 - 1.0;
        [at(self.x0), -at(self.y1), at(self.x1), -at(self.y0)]
    }
}

/// What a cascade draws again into its layer this frame.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Again {
    Nothing,
    /// At most `KEPT_RECTS` parts of its tile.
    Parts(Vec<Rect>),
    /// All of it, to be compared with what the layer held ([`Map::aged`]).
    Whole,
}

impl Map {
    /// 1 where the squares of the layer's chessboard are the tile's other
    /// ones (`fs_shadow`: a half-clear face casts from one texel in two):
    /// they are the layer's, which holds them as the tile slides over it.
    pub fn squares(&self) -> u32 {
        squares_of(self.shift)
    }
}

fn squares_of(shift: [u32; 2]) -> u32 {
    (shift[0] + shift[1]) & 1
}

impl Again {
    /// The parts, a whole tile being one.
    pub fn parts(&self, side: u32) -> Vec<Rect> {
        match self {
            Again::Nothing => Vec::new(),
            Again::Parts(parts) => parts.clone(),
            Again::Whole => vec![Rect {
                x0: 0,
                y0: 0,
                x1: side,
                y1: side,
            }],
        }
    }
}

/// A kept cascade this frame.
#[derive(Debug, Clone)]
pub(crate) struct Map {
    /// The frame's matrix, which every reader of the cascade takes.
    pub vp: Mat4,
    /// The same with the depths of the layer: what is drawn to be kept.
    pub layer_vp: Mat4,
    /// Texel (x, y) of the tile is texel (x - shift.0, y - shift.1) of the
    /// layer, modulo the side.
    pub shift: [u32; 2],
    /// What the frame's depth of a texel is over the layer's.
    pub lift: f32,
    pub again: Again,
    /// The layer is made anew from this frame: what it held goes first.
    pub anew: bool,
    /// The parts of the tile whose layer holds nothing yet, at most
    /// `KEPT_HOLES`: the columns of a layer being made that are still to
    /// draw (`CullFrame::kept_holes`).
    pub holes: Vec<Rect>,
    /// `AURORA_KEPT_SUN=check`: the layer is drawn whole again as it stands,
    /// for its age alone: what
    /// it held must be what is drawn, but for these parts, which this frame
    /// was to draw again (`AURORA_KEPT_SUN=check`).
    pub aged: Option<Vec<Rect>>,
    /// The way the light goes, as the layer was made (`CullFrame::kept_light`).
    pub light: Vec3,
    /// `CullFrame::kept_eye` and `kept_rule` of the cascade.
    pub eye: [f32; 4],
    pub rule: [f32; 4],
}

/// The kept cascades of a frame.
#[derive(Debug, Clone)]
pub(crate) struct Plan {
    pub maps: [Map; CASCADES],
    /// `CullFrame::unsettled`.
    pub unsettled: Vec<[f32; 4]>,
}

/// What a frame's cascades are made from.
pub(crate) struct Inputs<'a> {
    pub fits: [Fit; CASCADES],
    /// The way the light goes.
    pub light: Vec3,
    /// Side of a cascade's tile in texels.
    pub side: u32,
    pub eye: Vec3,
    /// How far from the eye a caster casts and is not fading at the draw
    /// distance (cull.wgsl `face_mask`, `edge_fade`).
    pub reach: f32,
    /// `CullFrame::dist[2]`.
    pub scale: f32,
    /// What else the casters of a map depend on (how the faces cast):
    /// under another one nothing kept stands.
    pub key: u64,
    pub changes: &'a StillChanges,
    pub now: Instant,
    /// `AURORA_KEPT_SUN=check` ([`logged`]).
    pub check: bool,
}

/// The light's axes a layer was made along: across, up and along it, as
/// `look_at_mat4` towards the light's way gives them.
#[derive(Debug, Clone, Copy)]
struct Sun {
    light: Vec3,
    right: DVec3,
    up: DVec3,
    along: DVec3,
}

impl Sun {
    fn new(light: Vec3) -> Sun {
        let along = light.as_dvec3().normalize_or(DVec3::NEG_Z);
        let up = if light.z.abs() > 0.99 { DVec3::Y } else { DVec3::Z };
        let right = along.cross(up).normalize();
        Sun {
            light,
            right,
            up: right.cross(along),
            along,
        }
    }
}

/// The angle between two ways of the light, in radians, for the small ones
/// that count here: by its sine, since `angle_between` goes through a cosine
/// that f32 holds to 0.35 mrad at best near 1.
fn turn(a: Vec3, b: Vec3) -> f32 {
    if a.dot(b) <= 0.0 {
        return f32::INFINITY;
    }
    a.cross(b).length() / (a.length() * b.length())
}

/// A cascade's layer: what it was made with.
#[derive(Debug, Clone, Copy)]
struct Held {
    /// The light it was made along.
    sun: Sun,
    radius: f32,
    /// World point its grid of texels goes through (`anchor_of`).
    anchor: DVec3,
    /// Where the eye was.
    eye: Vec3,
    reach: f32,
    /// The pixel scale it was made under.
    scale: f32,
    /// Its depths: steps of `DEPTH_STEP` along the light from the anchor.
    depth: i64,
    /// The window of the frame before: texels from the anchor, across and
    /// up.
    window: [i64; 2],
    made: Instant,
    /// The columns of the layer drawn since it was made, from its first:
    /// the ones after them hold nothing yet.
    columns: u32,
    /// An old layer that is drawn again as it stands, a band a frame: the
    /// columns done.
    again: Option<u32>,
}

/// World point the grid of texels of a cascade is anchored on: its centre
/// rounded down to a lattice of its radius (the renderer's `shadow_anchor`).
fn anchor_of(fit: &Fit) -> DVec3 {
    ((fit.center / fit.radius).floor() * fit.radius).as_dvec3()
}

/// Matrix of a cascade of `radius` whose grid goes through `anchor`, its
/// window `window` texels from it and its depths `depth` steps along the
/// light: the renderer's `cascade_matrix` with the light, the anchor and the
/// size held, and its depths by steps.
fn matrix(sun: &Sun, anchor: DVec3, radius: f32, side: u32, window: [i64; 2], depth: i64) -> Mat4 {
    let r = f64::from(radius);
    let texel = 2.0 * r / f64::from(side);
    let pad = f64::from(CASCADE_DEPTH_PAD);
    let row = |axis: DVec3, add: f64| DVec4::new(axis.x, axis.y, axis.z, add - axis.dot(anchor));
    let (x, y) = (row(sun.right, window[0] as f64 * texel), row(sun.up, window[1] as f64 * texel));
    let z = row(-sun.along, depth as f64 * DEPTH_STEP - r - pad);
    let view = DMat4::from_cols(x, y, z, DVec4::W).transpose();
    // (`glam::camera::rh::proj::directx::orthographic` of a square of
    // `radius` around the axis, from 0.1 to twice the radius and the pad)
    let (near, far) = (0.1, 2.0 * r + 2.0 * pad);
    let proj = DMat4::from_cols(
        DVec4::new(1.0 / r, 0.0, 0.0, 0.0),
        DVec4::new(0.0, 1.0 / r, 0.0, 0.0),
        DVec4::new(0.0, 0.0, 1.0 / (near - far), 0.0),
        DVec4::new(0.0, 0.0, near / (near - far), 1.0),
    );
    (proj * view).as_mat4()
}

/// The window of a cascade centred on `center`: texels from the anchor,
/// across and up.
fn window_of(sun: &Sun, anchor: DVec3, center: Vec3, radius: f32, side: u32) -> [i64; 2] {
    let texel = 2.0 * f64::from(radius) / f64::from(side);
    let from = anchor - center.as_dvec3();
    [
        (sun.right.dot(from) / texel).round() as i64,
        (sun.up.dot(from) / texel).round() as i64,
    ]
}

/// Steps of depth along the light from the anchor to `at`, rounded down:
/// the eye of such a cascade is never nearer its centre than the pad.
fn depth_of(sun: &Sun, anchor: DVec3, at: Vec3) -> i64 {
    (sun.along.dot(at.as_dvec3() - anchor) / DEPTH_STEP).floor() as i64
}

/// The texels of a tile a sphere can cover through `vp`, a texel more each
/// way; None when it is off the tile.
fn rect_of(vp: &Mat4, side: u32, sphere: [f32; 4]) -> Option<Rect> {
    let p = vp.project_point3(Vec3::new(sphere[0], sphere[1], sphere[2]));
    let half = f64::from(side) * 0.5;
    let r = f64::from(sphere[3] * crate::shadow_cull::cascade_scale(vp)) * half + 1.0;
    let (x, y) = ((f64::from(p.x) + 1.0) * half, (1.0 - f64::from(p.y)) * half);
    let low = |v: f64| (v - r).floor().clamp(0.0, f64::from(side)) as u32;
    let high = |v: f64| (v + r).ceil().clamp(0.0, f64::from(side)) as u32;
    let rect = Rect {
        x0: low(x),
        y0: low(y),
        x1: high(x),
        y1: high(y),
    };
    (x.is_finite() && y.is_finite() && !rect.is_empty()).then_some(rect)
}

/// The strips of a tile a window that moved from `was` to `is` uncovered;
/// None when nothing of the layer is left in it.
fn strips(was: [i64; 2], is: [i64; 2], side: u32) -> Option<Vec<Rect>> {
    let n = i64::from(side);
    let (dx, dy) = (is[0] - was[0], is[1] - was[1]);
    if dx.abs() >= n || dy.abs() >= n {
        return None;
    }
    let mut out = Vec::new();
    let mut add = |x0: i64, y0: i64, x1: i64, y1: i64| {
        out.push(Rect {
            x0: x0 as u32,
            y0: y0 as u32,
            x1: x1 as u32,
            y1: y1 as u32,
        })
    };
    // (the window goes across with the texels' columns, and up against
    // their rows)
    match dx {
        1.. => add(0, 0, dx, n),
        ..0 => add(n + dx, 0, n, n),
        0 => {}
    }
    match dy {
        1.. => add(0, n - dy, n, n),
        ..0 => add(0, 0, n, -dy),
        0 => {}
    }
    Some(out)
}

/// How far the texels of a tile are from those of its layer
/// ([`Map::shift`]), for a window.
fn shift_of(window: [i64; 2], side: u32) -> [u32; 2] {
    let n = i64::from(side);
    [(n / 2 + window[0]).rem_euclid(n) as u32, (n / 2 - window[1]).rem_euclid(n) as u32]
}

/// The parts of a tile that hold the columns `from` to `to` (out) of its
/// layer: up to two, around the tile's edges.
fn columns_of(from: u32, to: u32, shift: [u32; 2], side: u32) -> Vec<Rect> {
    let columns = to.min(side).saturating_sub(from);
    let first = (from + shift[0]) % side;
    let fits = columns.min(side - first);
    [(first, fits), (0, columns - fits)]
        .into_iter()
        .filter(|&(_, columns)| columns > 0)
        .map(|(x, columns)| Rect {
            x0: x,
            y0: 0,
            x1: x + columns,
            y1: side,
        })
        .collect()
}

/// The parts of a layer that hold `part` of its tile: up to four, around
/// the layer's edges.
pub(crate) fn pieces(part: Rect, shift: [u32; 2], side: u32) -> Vec<Rect> {
    let spans = |from: u32, len: u32, shift: u32| {
        let len = len.min(side);
        let first = (from + side - shift % side) % side;
        let fits = len.min(side - first);
        [(first, fits), (0, len - fits)]
    };
    let mut out = Vec::new();
    for (y, h) in spans(part.y0, part.height(), shift[1]) {
        for (x, w) in spans(part.x0, part.width(), shift[0]) {
            if w > 0 && h > 0 {
                out.push(Rect {
                    x0: x,
                    y0: y,
                    x1: x + w,
                    y1: y + h,
                });
            }
        }
    }
    out
}

/// At most `most` parts that cover `strips` and `others` (the strips are
/// four at most), or None when they are most of the tile.
fn gather(strips: Vec<Rect>, others: Vec<Rect>, side: u32, most: usize) -> Option<Vec<Rect>> {
    let mut parts = strips;
    if parts.len() + others.len() > most {
        parts.extend(others.into_iter().reduce(Rect::union));
    } else {
        parts.extend(others);
    }
    let area: u64 = parts.iter().map(Rect::area).sum();
    (area as f64 <= MOST_AGAIN * f64::from(side) * f64::from(side)).then_some(parts)
}

/// How the sun's layers stand, apart from the layers themselves so that it
/// is tested without a GPU.
#[derive(Debug, Default)]
pub(crate) struct HeldSun {
    held: [Option<Held>; CASCADES],
    /// When each layer was last made.
    forced: [Option<Instant>; CASCADES],
    side: u32,
    key: u64,
    lost: u64,
    /// The cascades are drawn as before until then.
    resting: Option<Instant>,
    /// The still casters that changed a moment ago, and when.
    unsettled: Vec<([f32; 4], Instant)>,
    /// Since the last log: frames kept, frames drawn as before, layers made
    /// or drawn again for their age, parts drawn again.
    pub counts: [u32; 4],
}

impl HeldSun {
    /// Nothing is kept: the next frame that keeps makes every layer.
    pub fn forget(&mut self) {
        self.held = [None; CASCADES];
    }

    fn rest(&mut self, now: Instant) {
        self.forget();
        self.resting = Some(now + REST);
    }

    /// Whether the layer of cascade `k`, which must be made now, was so a
    /// moment ago already; notes this time.
    fn quick(&mut self, k: usize, now: Instant) -> bool {
        let quick = self.forced[k].is_some_and(|at| now.duration_since(at) < QUICK);
        self.forced[k] = Some(now);
        quick
    }

    /// The still casters that settle now, after those of `changes` joined
    /// the ones that changed a moment ago. False when these are too many to
    /// tell to the culling.
    fn settle(&mut self, changes: &StillChanges, now: Instant, settled: &mut Vec<[f32; 4]>) -> bool {
        for &sphere in &changes.changed {
            match self
                .unsettled
                .iter_mut()
                .find(|(s, _)| s.map(f32::to_bits) == sphere.map(f32::to_bits))
            {
                Some(known) => known.1 = now,
                None => self.unsettled.push((sphere, now)),
            }
        }
        self.unsettled.retain(|&(sphere, at)| {
            let waits = now.duration_since(at) < SETTLE;
            if !waits {
                settled.push(sphere);
            }
            waits
        });
        if self.unsettled.len() > UNSETTLED {
            self.unsettled.clear();
            return false;
        }
        true
    }

    /// The kept cascades of a frame, or None when its cascades are drawn as
    /// before, with the matrices of a frame without layers.
    pub fn plan(&mut self, i: &Inputs) -> Option<Plan> {
        let plan = self.planned(i);
        self.counts[usize::from(plan.is_none())] += 1;
        if let Some(plan) = &plan {
            for map in &plan.maps {
                if let Again::Parts(parts) = &map.again {
                    self.counts[3] += parts.len() as u32;
                }
            }
        }
        plan
    }

    fn planned(&mut self, i: &Inputs) -> Option<Plan> {
        let now = i.now;
        let mut settled = Vec::new();
        if !self.settle(i.changes, now, &mut settled) {
            self.rest(now);
        }
        let usable = i.side >= 2
            && i.light.is_finite()
            && i.eye.is_finite()
            && i.reach.is_finite()
            && i.scale.is_finite()
            && i.fits
                .iter()
                .all(|f| f.center.is_finite() && f.radius.is_finite() && f.radius > 0.0);
        if !usable {
            self.forget();
            return None;
        }
        // what every layer was made under
        if (i.side, i.key, i.changes.lost) != (self.side, self.key, self.lost) {
            self.forget();
            (self.side, self.key, self.lost) = (i.side, i.key, i.changes.lost);
        }
        if let Some(until) = self.resting {
            if now < until {
                return None;
            }
            // (the layers are made again now, which is not quick after the
            // one that began the rest: if what changed goes on, the next
            // frame's is)
            self.resting = None;
        }
        let age = if i.check { CHECK_AGE } else { REFRESH };
        // of the layers that could wait, one at a time is made or drawn
        // again: the three do not come due in the same frames
        let mut busy = self.held.iter().flatten().any(|h| h.columns < i.side || h.again.is_some());
        let mut maps = Vec::with_capacity(CASCADES);
        for (k, fit) in i.fits.iter().enumerate() {
            // the parts to draw again while the layer stands
            let parts = self.held[k].and_then(|h| {
                let stands = fit.radius <= h.radius
                    && fit.radius > h.radius - 0.125
                    && i.reach >= h.reach
                    && i.reach <= h.reach * REACH_MOST
                    && i.scale >= h.scale
                    && i.scale <= h.scale / SCALE_HELD * SCALE_MOST;
                // how far gone it is, of what it may be: by the eye's way
                // or by the sun's turn
                let gone = (h.eye.distance(i.eye) / DRIFT).max(turn(h.sun.light, i.light) / LIGHT_TURN);
                if !stands || gone >= 1.0 {
                    return None;
                }
                let window = window_of(&h.sun, h.anchor, fit.center, h.radius, i.side);
                let vp = matrix(&h.sun, h.anchor, h.radius, i.side, window, depth_of(&h.sun, h.anchor, fit.center));
                let strips = strips(h.window, window, i.side)?;
                let changed = i.changes.bounds.iter().chain(&settled);
                // (room for the band of a layer being made or drawn again)
                let band = h.columns < i.side || h.again.is_some();
                let most = KEPT_RECTS - if band { KEPT_HOLES } else { 0 };
                let parts = gather(strips, changed.filter_map(|s| rect_of(&vp, i.side, *s)).collect(), i.side, most)?;
                Some((parts, gone))
            });
            let old = self.held[k].is_some_and(|h| now.duration_since(h.made) >= age);
            let (anew, due) = match &parts {
                None => (true, false),
                Some((_, gone)) if !busy && *gone >= EARLY[k] => (true, false),
                Some(_) => (false, !busy && old),
            };
            let mut parts = parts.map_or_else(Vec::new, |(parts, _)| parts);
            let mut aged = None;
            if anew {
                if self.quick(k, now) {
                    self.rest(now);
                    return None;
                }
                let anchor = anchor_of(fit);
                let sun = Sun::new(i.light);
                self.held[k] = Some(Held {
                    sun,
                    radius: fit.radius,
                    anchor,
                    eye: i.eye,
                    reach: i.reach,
                    scale: i.scale * SCALE_HELD,
                    depth: depth_of(&sun, anchor, i.eye),
                    window: window_of(&sun, anchor, fit.center, fit.radius, i.side),
                    made: now,
                    columns: 0,
                    again: None,
                });
                parts.clear();
            } else if let (true, Some(h)) = (due, self.held[k].as_mut()) {
                // (as it stands: the same casters, at the same texels)
                h.made = now;
                if i.check {
                    aged = Some(std::mem::take(&mut parts));
                } else {
                    h.again = Some(0);
                }
            }
            if anew || due {
                busy = true;
                self.counts[2] += 1;
            }
            let h = self.held[k].as_mut()?;
            let sun = h.sun;
            let window = window_of(&sun, h.anchor, fit.center, h.radius, i.side);
            let depth = depth_of(&sun, h.anchor, fit.center);
            h.window = window;
            let shift = shift_of(window, i.side);
            // the band of this frame; an old layer's first waits a frame
            // where the parts leave it no room among those the culling is
            // told
            let band = i.side.div_ceil(BANDS);
            let mut holes = Vec::new();
            if h.columns < i.side {
                let to = (h.columns + band).min(i.side);
                let columns = columns_of(h.columns, to, shift, i.side);
                if anew || parts.len() + columns.len() <= KEPT_RECTS {
                    parts.extend(columns);
                    h.columns = to;
                }
                holes = columns_of(h.columns, i.side, shift, i.side);
            } else if let Some(done) = h.again {
                let to = (done + band).min(i.side);
                let columns = columns_of(done, to, shift, i.side);
                if parts.len() + columns.len() <= KEPT_RECTS {
                    parts.extend(columns);
                    h.again = (to < i.side).then_some(to);
                }
            }
            let r = f64::from(h.radius);
            let pad = f64::from(CASCADE_DEPTH_PAD);
            maps.push(Map {
                vp: matrix(&sun, h.anchor, h.radius, i.side, window, depth),
                layer_vp: matrix(&sun, h.anchor, h.radius, i.side, window, h.depth),
                shift,
                lift: ((h.depth - depth) as f64 * DEPTH_STEP / (2.0 * r + 2.0 * pad - 0.1)) as f32,
                again: match () {
                    _ if aged.is_some() => Again::Whole,
                    _ if !parts.is_empty() => Again::Parts(parts),
                    _ => Again::Nothing,
                },
                anew,
                holes,
                aged,
                light: sun.light,
                eye: [h.eye.x, h.eye.y, h.eye.z, DRIFT],
                // (a step of depth and the near plane short of the layer's
                // depths, and a little more for the roundings)
                rule: [h.reach, h.scale, (r + pad - DEPTH_STEP - 0.6) as f32, 0.0],
            });
        }
        Some(Plan {
            maps: maps.try_into().ok()?,
            unsettled: self.unsettled.iter().map(|u| u.0).collect(),
        })
    }
}

/// Must match `Copy` in held_cascades.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CopyU {
    /// First texel of the tile in the atlas (x, y); the shift (z, w).
    texels: [u32; 4],
    /// x: the side of the tile and of the layer, y: the layer.
    layer: [u32; 4],
    /// x: the lift.
    lift: [f32; 4],
}

/// The layers kept aside, one per cascade.
struct Layers {
    side: u32,
    /// Each layer alone, to copy parts of its tile into.
    targets: Vec<wgpu::TextureView>,
    /// A block per cascade, written at each frame that keeps.
    uniforms: wgpu::Buffer,
    stride: u32,
    /// Reads the layers (`lay`).
    from_layers: wgpu::BindGroup,
    /// Reads the shadow atlas (`save`).
    from_atlas: wgpu::BindGroup,
    /// Reads both (`check`), with `AURORA_KEPT_SUN=check`.
    compared: Option<wgpu::BindGroup>,
}

/// Must match `Check` in held_cascades_check.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CheckU {
    texels: [u32; 4],
    layer: [u32; 4],
    parts: [[u32; 4]; KEPT_RECTS],
}

/// Bytes of `Found` in held_cascades_check.wgsl.
const FOUND: u64 = 6 * 4;

/// `AURORA_KEPT_SUN=check`: a layer drawn whole again for its age is
/// compared with what it held.
struct Checker {
    compare: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    found: wgpu::Buffer,
    readback: wgpu::Buffer,
    /// 0 free, 1 copied by a frame, 2 being mapped, 3 mapped, to be read.
    state: std::sync::Arc<std::sync::atomic::AtomicU32>,
    /// The cascade whose counts are on their way.
    cascade: std::cell::Cell<usize>,
    /// Layers compared, and those with a texel far off.
    pub totals: std::cell::Cell<[u32; 2]>,
}

impl Checker {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("held cascades check"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/held_cascades_check.wgsl").into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let buffer = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let depth = |view_dimension| wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension,
            multisampled: false,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("held cascades check"),
            entries: &[
                entry(0, buffer(wgpu::BufferBindingType::Uniform)),
                entry(1, depth(wgpu::TextureViewDimension::D2Array)),
                entry(2, depth(wgpu::TextureViewDimension::D2)),
                entry(3, buffer(wgpu::BufferBindingType::Storage { read_only: false })),
            ],
        });
        let pipelines = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("held cascades check"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let make = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        Checker {
            compare: device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some("held cascades check"),
                layout: Some(&pipelines),
                module: &module,
                entry_point: Some("cs_compare"),
                compilation_options: Default::default(),
                cache: None,
            }),
            layout,
            uniform: make(
                "held cascades check",
                std::mem::size_of::<CheckU>() as u64,
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            ),
            found: make(
                "held cascades check found",
                FOUND,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            ),
            readback: make(
                "held cascades check read",
                crate::readback::readback_size(FOUND),
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            ),
            state: Default::default(),
            cascade: Default::default(),
            totals: Default::default(),
        }
    }

    /// The counts of a past frame, once they can be read.
    fn poll(&self) {
        use std::sync::atomic::Ordering::{Acquire, Release};
        match self.state.load(Acquire) {
            1 => {
                self.state.store(2, Release);
                let state = self.state.clone();
                self.readback.map_async(wgpu::MapMode::Read, .., move |r| {
                    state.store(if r.is_ok() { 3 } else { 0 }, Release);
                });
            }
            3 => {
                if let Ok(view) = self.readback.get_mapped_range(..) {
                    let n = crate::readback::u32_array::<6>(&view[..FOUND as usize]);
                    let [layers, off] = self.totals.get();
                    self.totals.set([layers + 1, off + u32::from(n[5] > 0)]);
                    log::info!(
                        "kept sun check: cascade {}: {} texels differ, {} of them far off ({} nearer, {} farther, by {} at most) of {} covered",
                        self.cascade.get(),
                        n[0],
                        n[5],
                        n[1],
                        n[2],
                        f32::from_bits(n[3]),
                        n[4],
                    );
                }
                self.readback.unmap();
                self.state.store(0, Release);
            }
            _ => {}
        }
    }
}

/// First texel of a cascade's tile in the shadow atlas.
pub(crate) fn tile_origin(cascade: usize, side: u32) -> (u32, u32) {
    ((cascade as u32 % 2) * side, (cascade as u32 / 2) * side)
}

/// The sun's kept cascades: the layers aside and how they stand.
pub(crate) struct HeldCascades {
    pub sun: HeldSun,
    /// Whether the cascades are kept at all, where the timings choose.
    pub choice: crate::kept_choice::Choice,
    layers: Option<Layers>,
    lay: wgpu::RenderPipeline,
    save: wgpu::RenderPipeline,
    layers_layout: wgpu::BindGroupLayout,
    atlas_layout: wgpu::BindGroupLayout,
    logged_at: Option<Instant>,
    /// The changes told since the last log.
    changes: usize,
    checker: Option<Checker>,
}

impl HeldCascades {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        use crate::held_projectors::{depth_copy_layout, depth_copy_pipeline};
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("held cascades"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/held_cascades.wgsl").into()),
        });
        let size = std::mem::size_of::<CopyU>() as u64;
        let layers_layout = depth_copy_layout(device, "held cascades: layers", 1, wgpu::TextureViewDimension::D2Array, size);
        let atlas_layout = depth_copy_layout(device, "held cascades: atlas", 2, wgpu::TextureViewDimension::D2, size);
        HeldCascades {
            sun: HeldSun::default(),
            choice: Default::default(),
            layers: None,
            lay: depth_copy_pipeline(device, "held cascades: lay", &shader, &layers_layout, "fs_lay", format),
            save: depth_copy_pipeline(device, "held cascades: save", &shader, &atlas_layout, "fs_save", format),
            layers_layout,
            atlas_layout,
            logged_at: None,
            changes: 0,
            checker: logged().then(|| Checker::new(device)),
        }
    }

    /// The atlas is no longer the one the layers were made for: nothing is
    /// kept until `for_atlas`.
    pub fn shed(&mut self) {
        self.sun.forget();
        self.layers = None;
    }

    /// The layers for an atlas whose cascades are `side` texels across; none
    /// where nothing is kept, or where the video memory refuses them (the
    /// cascades are then drawn as without keeping). Nothing kept before
    /// stands.
    pub fn for_atlas(&mut self, device: &wgpu::Device, atlas: &wgpu::TextureView, format: wgpu::TextureFormat, side: u32) {
        self.shed();
        if !enabled() || side < 2 {
            return;
        }
        let (layers, refused) = crate::gpu_alloc::scoped_error(device, || self.layers(device, atlas, format, side));
        match refused {
            None => self.layers = Some(layers),
            Some(error) => log::warn!("kept cascades: {CASCADES} layers of {side} px refused ({error}), the cascades are drawn whole"),
        }
    }

    fn layers(&self, device: &wgpu::Device, atlas: &wgpu::TextureView, format: wgpu::TextureFormat, side: u32) -> Layers {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("held cascades"),
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: CASCADES as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let targets = (0..CASCADES as u32)
            .map(|layer| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("held cascade"),
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let all = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("held cascades"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let align = device.limits().min_uniform_buffer_offset_alignment.max(1);
        let stride = (std::mem::size_of::<CopyU>() as u32).div_ceil(align) * align;
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("held cascades: copies"),
            size: u64::from(stride) * CASCADES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = |label, layout: &wgpu::BindGroupLayout, binding, view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &uniforms,
                            offset: 0,
                            size: wgpu::BufferSize::new(std::mem::size_of::<CopyU>() as u64),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                ],
            })
        };
        let compared = self.checker.as_ref().map(|c| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("held cascades check"),
                layout: &c.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: c.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&all),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(atlas),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: c.found.as_entire_binding(),
                    },
                ],
            })
        });
        Layers {
            side,
            compared,
            from_layers: group("held cascades: layers", &self.layers_layout, 1, &all),
            from_atlas: group("held cascades: atlas", &self.atlas_layout, 2, atlas),
            targets,
            uniforms,
            stride,
        }
    }

    /// Whether there are layers to keep the cascades in, `side` texels
    /// across.
    pub fn keeps(&self, side: u32) -> bool {
        self.layers.as_ref().is_some_and(|l| l.side == side)
    }

    /// The frame's kept cascades, for `lay` and `save`.
    pub fn write(&self, queue: &wgpu::Queue, plan: &Plan) {
        let Some(l) = &self.layers else { return };
        for (k, map) in plan.maps.iter().enumerate() {
            let (x, y) = tile_origin(k, l.side);
            let block = CopyU {
                texels: [x, y, map.shift[0], map.shift[1]],
                layer: [l.side, k as u32, 0, 0],
                lift: [map.lift, 0.0, 0.0, 0.0],
            };
            queue.write_buffer(&l.uniforms, u64::from(l.stride) * k as u64, bytemuck::bytes_of(&block));
            // (one layer a frame at most is drawn again for its age)
            if let (Some(c), Some(aged)) = (&self.checker, &map.aged) {
                let mut parts = [[0u32; 4]; KEPT_RECTS];
                for (to, part) in parts.iter_mut().zip(aged) {
                    *to = [part.x0, part.y0, part.x1, part.y1];
                }
                let block = CheckU {
                    texels: block.texels,
                    layer: block.layer,
                    parts,
                };
                queue.write_buffer(&c.uniform, 0, bytemuck::bytes_of(&block));
            }
        }
    }

    /// `AURORA_KEPT_SUN=check`: the tile of cascade `k`, which `map` drew
    /// whole again for its age, against what its layer held; before `save`.
    pub fn check(&self, encoder: &mut wgpu::CommandEncoder, k: usize, map: &Map) {
        use std::sync::atomic::Ordering::{Acquire, Release};
        let (Some(l), Some(c)) = (&self.layers, &self.checker) else {
            return;
        };
        let Some(group) = l.compared.as_ref().filter(|_| map.aged.is_some() && c.state.load(Acquire) == 0) else {
            return;
        };
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("held cascades check"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&c.compare);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(l.side.div_ceil(8), l.side.div_ceil(8), 1);
        }
        encoder.copy_buffer_to_buffer(&c.found, 0, &c.readback, 0, FOUND);
        encoder.clear_buffer(&c.found, 0, None);
        c.cascade.set(k);
        c.state.store(1, Release);
    }

    /// Lays the layer of cascade `k` over its tile, in a pass on the atlas
    /// whose viewport and scissor are the tile's.
    pub fn lay(&self, pass: &mut wgpu::RenderPass, k: usize) {
        let Some(l) = &self.layers else { return };
        pass.set_pipeline(&self.lay);
        pass.set_bind_group(0, &l.from_layers, &[k as u32 * l.stride]);
        pass.draw(0..3, 0..1);
    }

    /// Copies the parts of the tile of cascade `k` that `map` draws again,
    /// as the atlas now holds them, to its layer.
    pub fn save(&self, encoder: &mut wgpu::CommandEncoder, k: usize, map: &Map) {
        let Some(l) = &self.layers else { return };
        if map.again == Again::Nothing {
            return;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("held cascades: save"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &l.targets[k],
                depth_ops: Some(wgpu::Operations {
                    // (a layer made anew holds nothing but what is drawn
                    // from this frame on)
                    load: if map.anew { wgpu::LoadOp::Clear(1.0) } else { wgpu::LoadOp::Load },
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.save);
        pass.set_bind_group(0, &l.from_atlas, &[k as u32 * l.stride]);
        for part in map.again.parts(l.side) {
            for piece in pieces(part, map.shift, l.side) {
                pass.set_scissor_rect(piece.x0, piece.y0, piece.width(), piece.height());
                pass.draw(0..3, 0..1);
            }
        }
    }

    /// `AURORA_KEPT_SUN=check`: once a second, how many frames kept the
    /// cascades and how many drew them as before, how many layers were
    /// made or drawn again for their age and how many parts again (a
    /// layer's bands among them), and how many still casters were told
    /// changed (`changes` of this frame).
    pub fn log(&mut self, now: Instant, changes: usize) {
        if !logged() {
            self.sun.counts = [0; 4];
            return;
        }
        if let Some(c) = &self.checker {
            c.poll();
        }
        self.changes += changes;
        let since = *self.logged_at.get_or_insert(now);
        if now.duration_since(since) >= Duration::from_secs(1) {
            let [kept, rested, made, parts] = std::mem::take(&mut self.sun.counts);
            let changes = std::mem::take(&mut self.changes);
            let [checked, off] = self.checker.as_ref().map_or([0; 2], |c| c.totals.get());
            log::info!(
                "kept sun: kept={kept} rested={rested} made={made} parts={parts} changes={changes} unsettled={} checked={checked} off={off}",
                self.sun.unsettled.len()
            );
            self.logged_at = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDE: u32 = 256;

    fn light() -> Vec3 {
        Vec3::new(0.3, -0.5, -0.8).normalize()
    }

    fn fits(eye: Vec3) -> [Fit; CASCADES] {
        [(8.0, 6.0), (30.0, 25.0), (70.0, 60.0)].map(|(ahead, radius)| Fit {
            center: eye + Vec3::X * ahead,
            radius,
        })
    }

    fn inputs(eye: Vec3, changes: &StillChanges, now: Instant) -> Inputs<'_> {
        Inputs {
            fits: fits(eye),
            light: light(),
            side: SIDE,
            eye,
            reach: 128.0,
            scale: 2000.0,
            key: 7,
            changes,
            now,
            check: false,
        }
    }

    /// The first frames of the layers, until they are made: the plan of the
    /// first.
    fn make(sun: &mut HeldSun, eye: Vec3, changes: &StillChanges, at: Instant) -> Plan {
        let first = sun.plan(&inputs(eye, changes, at)).expect("kept");
        for _ in 1..BANDS {
            sun.plan(&inputs(eye, changes, at)).expect("kept");
        }
        first
    }

    /// The columns of the layer that parts of a tile hold, which are whole
    /// columns: first in, last out, each.
    fn columns(parts: &[Rect], shift: [u32; 2]) -> Vec<(u32, u32)> {
        let mut columns: Vec<(u32, u32)> = parts
            .iter()
            .flat_map(|part| pieces(*part, shift, SIDE))
            .map(|piece| (piece.x0, piece.x1))
            .collect();
        columns.sort_unstable();
        // (a part around the tile's edge is two runs of the same columns)
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for (x0, x1) in columns {
            match runs.last_mut() {
                Some(last) if x0 <= last.1 => last.1 = last.1.max(x1),
                _ => runs.push((x0, x1)),
            }
        }
        runs
    }

    fn texel(vp: &Mat4, p: Vec3) -> (f64, f64, f32) {
        let c = vp.project_point3(p);
        let half = f64::from(SIDE) * 0.5;
        ((f64::from(c.x) + 1.0) * half, (1.0 - f64::from(c.y)) * half, c.z)
    }

    /// The matrix of a layer just made is the one a frame without layers
    /// builds, its depths a step at most further from the light's side.
    #[test]
    fn a_fresh_layer_s_matrix_is_the_frame_s_own() {
        for fit in fits(Vec3::new(140.3, 97.2, 24.6)) {
            let sun = Sun::new(light());
            let anchor = anchor_of(&fit);
            let window = window_of(&sun, anchor, fit.center, fit.radius, SIDE);
            let ours = matrix(&sun, anchor, fit.radius, SIDE, window, depth_of(&sun, anchor, fit.center));
            let theirs = crate::renderer::cascade_matrix(&fit, light(), SIDE);
            let depth = fit.radius * 2.0 + 2.0 * CASCADE_DEPTH_PAD;
            for at in [Vec3::ZERO, Vec3::new(3.0, -4.0, 2.0), Vec3::new(-5.5, 1.0, -3.0)] {
                let (a, b) = (ours.project_point3(fit.center + at), theirs.project_point3(fit.center + at));
                assert!((a.x - b.x).abs() < 2e-4 && (a.y - b.y).abs() < 2e-4, "{a} {b}");
                let step = DEPTH_STEP as f32 / (depth - 0.1);
                assert!(a.z >= b.z - 1e-5 && a.z <= b.z + step + 1e-5, "{a} {b}");
            }
        }
    }

    /// While a layer stands, a point of the world keeps its texel of the
    /// layer wherever the cascade goes, and the frame's depth of it is the
    /// layer's plus the lift.
    #[test]
    fn a_point_keeps_its_texel_of_the_layer_as_the_cascade_moves() {
        let mut sun = HeldSun::default();
        let changes = StillChanges::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        let first = sun.plan(&inputs(eye, &changes, t0)).expect("kept");
        assert!(first.maps.iter().all(|m| m.anew));
        let points = [
            Vec3::new(131.2, 83.4, 22.1),
            Vec3::new(127.9, 76.5, 30.7),
            Vec3::new(140.0, 81.0, 21.0),
        ];
        let place = |m: &Map, p: Vec3| {
            let (x, y, z) = texel(&m.vp, p);
            let n = f64::from(SIDE);
            (
                (x - f64::from(m.shift[0])).rem_euclid(n),
                (y - f64::from(m.shift[1])).rem_euclid(n),
                z - m.lift,
                texel(&m.layer_vp, p).2,
            )
        };
        let was: Vec<_> = points.iter().map(|&p| place(&first.maps[1], p)).collect();
        let mut lifted = false;
        for step in 1..40 {
            let at = eye + Vec3::new(0.11, -0.07, 0.02) * step as f32;
            let mut i = inputs(at, &changes, t0 + Duration::from_millis(16 * step));
            // (the view turns too: the cascade's centre goes around the eye)
            let turn = step as f32 * 0.04;
            i.fits[1].center = at + Vec3::new(turn.cos(), turn.sin(), 0.0) * 30.0;
            let plan = sun.plan(&i).expect("kept");
            let m = &plan.maps[1];
            assert!(!m.anew, "step {step}");
            lifted |= m.lift != 0.0;
            for (p, was) in points.iter().zip(&was) {
                let is = place(m, *p);
                assert!(
                    (is.0 - was.0).abs() < 0.01 && (is.1 - was.1).abs() < 0.01,
                    "step {step}: {is:?} {was:?}"
                );
                assert!(
                    (is.2 - was.2).abs() < 2e-6 && (is.3 - was.3).abs() < 2e-6,
                    "step {step}: {is:?} {was:?}"
                );
            }
        }
        assert!(lifted, "the cascade's depths stepped along the light");
    }

    #[test]
    fn a_window_that_moves_uncovers_strips_on_the_side_it_goes_to() {
        let sun = Sun::new(light());
        let fit = fits(Vec3::new(10.0, 20.0, 5.0))[1];
        let anchor = anchor_of(&fit);
        let texel = 2.0 * fit.radius / SIDE as f32;
        let window = |center: Vec3| window_of(&sun, anchor, center, fit.radius, SIDE);
        let was = window(fit.center);
        // across the light, then up it: by whole texels
        for (axis, by, want) in [
            (
                sun.right,
                5.0,
                Rect {
                    x0: SIDE - 5,
                    y0: 0,
                    x1: SIDE,
                    y1: SIDE,
                },
            ),
            (
                sun.right,
                -3.0,
                Rect {
                    x0: 0,
                    y0: 0,
                    x1: 3,
                    y1: SIDE,
                },
            ),
            (
                sun.up,
                4.0,
                Rect {
                    x0: 0,
                    y0: 0,
                    x1: SIDE,
                    y1: 4,
                },
            ),
            (
                sun.up,
                -2.0,
                Rect {
                    x0: 0,
                    y0: SIDE - 2,
                    x1: SIDE,
                    y1: SIDE,
                },
            ),
        ] {
            let moved = fit.center + axis.as_vec3() * (by * texel);
            let is = window(moved);
            assert_eq!(strips(was, is, SIDE), Some(vec![want]), "{by}");
            // what the strip shows was not in the window before, and the
            // texel beside it was
            let vp = |w| matrix(&sun, anchor, fit.radius, SIDE, w, 0);
            let inside = Vec3::new((want.x0 + want.x1) as f32 * 0.5, (want.y0 + want.y1) as f32 * 0.5, 0.5);
            let clip = Vec3::new(inside.x / SIDE as f32 * 2.0 - 1.0, 1.0 - inside.y / SIDE as f32 * 2.0, 0.5);
            let world = vp(is).inverse().project_point3(clip);
            let before = vp(was).project_point3(world);
            assert!(before.x.abs() > 1.0 || before.y.abs() > 1.0, "{by}: {before}");
        }
        assert_eq!(strips(was, was, SIDE), Some(Vec::new()));
        assert_eq!(strips(was, [was[0] + i64::from(SIDE), was[1]], SIDE), None);
        let both = strips(was, [was[0] + 2, was[1] - 3], SIDE).expect("strips");
        assert_eq!(both.len(), 2);
    }

    #[test]
    fn the_pieces_of_a_part_are_its_texels_of_the_layer_once_each() {
        let mut seed = 0x9e37_79b9u32;
        let mut rand = |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % n
        };
        const N: u32 = 32;
        for round in 0..200 {
            let (x0, y0) = (rand(N), rand(N));
            let part = Rect {
                x0,
                y0,
                x1: x0 + 1 + rand(N - x0),
                y1: y0 + 1 + rand(N - y0),
            };
            let part = if round == 0 {
                Rect {
                    x0: 0,
                    y0: 0,
                    x1: N,
                    y1: N,
                }
            } else {
                part
            };
            let shift = [rand(N), rand(N)];
            let mut seen = vec![0u8; (N * N) as usize];
            let parts = pieces(part, shift, N);
            assert!(parts.len() <= 4);
            for piece in &parts {
                assert!(piece.x1 <= N && piece.y1 <= N);
                for y in piece.y0..piece.y1 {
                    for x in piece.x0..piece.x1 {
                        seen[(y * N + x) as usize] += 1;
                    }
                }
            }
            for y in 0..N {
                for x in 0..N {
                    // the texel of the tile this one of the layer holds
                    let (tx, ty) = ((x + shift[0]) % N, (y + shift[1]) % N);
                    let inside = (part.x0..part.x1).contains(&tx) && (part.y0..part.y1).contains(&ty);
                    assert_eq!(
                        seen[(y * N + x) as usize],
                        u8::from(inside),
                        "round {round}: {part:?} {shift:?} at {x}, {y}"
                    );
                }
            }
        }
        // a whole tile under no shift is the whole layer, in one piece
        assert_eq!(
            pieces(
                Rect {
                    x0: 0,
                    y0: 0,
                    x1: N,
                    y1: N
                },
                [0, 0],
                N
            )
            .len(),
            1
        );
    }

    #[test]
    fn the_chessboard_s_squares_are_the_layer_s() {
        let side = 64u32;
        let sun = Sun::new(light());
        let fit = Fit {
            center: Vec3::new(100.0, 90.0, 30.0),
            radius: 20.0,
        };
        let anchor = anchor_of(&fit);
        for step in 0..40 {
            let center = fit.center + Vec3::new(0.7, -0.4, 0.2) * step as f32;
            let shift = shift_of(window_of(&sun, anchor, center, fit.radius, side), side);
            for (x, y) in [(0u32, 0u32), (1, 0), (17, 40), (63, 63)] {
                let layer = [(x + side - shift[0]) % side, (y + side - shift[1]) % side];
                assert_eq!((x + y + squares_of(shift)) % 2, (layer[0] + layer[1]) % 2, "step {step}: {shift:?}");
            }
        }
    }

    #[test]
    fn a_sphere_s_part_holds_what_it_can_cover() {
        let sun = Sun::new(light());
        let fit = fits(Vec3::new(10.0, 20.0, 5.0))[1];
        let anchor = anchor_of(&fit);
        let vp = matrix(
            &sun,
            anchor,
            fit.radius,
            SIDE,
            window_of(&sun, anchor, fit.center, fit.radius, SIDE),
            0,
        );
        let sphere = [fit.center.x + 3.0, fit.center.y - 2.0, fit.center.z + 1.0, 1.5];
        let rect = rect_of(&vp, SIDE, sphere).expect("on the tile");
        let c = Vec3::new(sphere[0], sphere[1], sphere[2]);
        for d in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z, Vec3::new(0.6, -0.6, 0.5)] {
            let (x, y, _) = texel(&vp, c + d.normalize() * sphere[3]);
            assert!(x >= f64::from(rect.x0) && x <= f64::from(rect.x1) && y >= f64::from(rect.y0) && y <= f64::from(rect.y1));
        }
        assert!(rect.width() < 24 && rect.height() < 24, "{rect:?}");
        // the culling takes it with the same part, in clip space
        let clip = rect.clip(SIDE);
        let p = vp.project_point3(c);
        assert!(p.x > clip[0] && p.x < clip[2] && p.y > clip[1] && p.y < clip[3], "{p} {clip:?}");
        assert_eq!(rect_of(&vp, SIDE, [fit.center.x + 500.0, 0.0, 0.0, 1.0]), None);
    }

    #[test]
    fn a_change_is_drawn_again_at_once_and_when_it_has_settled() {
        let mut sun = HeldSun::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        let quiet = StillChanges::default();
        make(&mut sun, eye, &quiet, t0);
        let sphere = [128.0, 80.0, 24.0, 1.0];
        let told = StillChanges {
            lost: 0,
            bounds: vec![sphere],
            changed: vec![sphere],
        };
        let at = |ms| t0 + Duration::from_millis(ms);
        let plan = sun.plan(&inputs(eye, &told, at(16))).expect("kept");
        assert_eq!(plan.unsettled, vec![sphere]);
        for m in &plan.maps {
            let Again::Parts(parts) = &m.again else { panic!("{:?}", m.again) };
            assert_eq!(parts.len(), 1);
        }
        // nothing while it settles, then its place once more
        let plan = sun.plan(&inputs(eye, &quiet, at(200))).expect("kept");
        assert!(plan.maps.iter().all(|m| m.again == Again::Nothing) && plan.unsettled == vec![sphere]);
        let plan = sun.plan(&inputs(eye, &quiet, at(16 + SETTLE.as_millis() as u64))).expect("kept");
        assert!(plan.unsettled.is_empty());
        assert!(plan.maps.iter().all(|m| matches!(&m.again, Again::Parts(p) if p.len() == 1)));
        let plan = sun.plan(&inputs(eye, &quiet, at(40 + SETTLE.as_millis() as u64))).expect("kept");
        assert!(plan.maps.iter().all(|m| m.again == Again::Nothing));
    }

    #[test]
    fn the_layers_are_made_again_one_at_a_time_as_the_eye_goes() {
        let mut sun = HeldSun::default();
        let changes = StillChanges::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        make(&mut sun, eye, &changes, t0);
        let mut made = [0u32; CASCADES];
        // three metres a second for ten seconds
        for frame in 1..600u64 {
            let at = eye + Vec3::Y * (frame as f32 * 0.05);
            let plan = sun
                .plan(&inputs(at, &changes, t0 + Duration::from_millis(16 * frame)))
                .expect("kept");
            // (one that is being made holds nothing somewhere until its
            // last band)
            let making: Vec<usize> = (0..CASCADES)
                .filter(|&k| plan.maps[k].anew || !plan.maps[k].holes.is_empty())
                .collect();
            assert!(making.len() <= 1, "frame {frame}: {making:?}");
            for (k, m) in plan.maps.iter().enumerate() {
                made[k] += u32::from(m.anew);
                let from = Vec3::new(m.eye[0], m.eye[1], m.eye[2]);
                assert!(from.distance(at) < DRIFT, "frame {frame}, cascade {k}");
            }
        }
        // (30 m: each some four to eight times)
        assert!(made.iter().all(|&n| (4..=10).contains(&n)), "{made:?}");
    }

    /// A layer is made a band of its columns a frame, wherever its tile goes
    /// meanwhile, and the culling is told where it holds nothing yet.
    #[test]
    fn a_layer_is_made_a_band_a_frame() {
        let mut sun = HeldSun::default();
        let changes = StillChanges::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        let band = SIDE.div_ceil(BANDS);
        for frame in 0..u64::from(BANDS) + 2 {
            // (the eye on its way: the tiles slide over their layers)
            let at = eye + Vec3::new(0.3, 0.2, 0.1) * frame as f32;
            let plan = sun
                .plan(&inputs(at, &changes, t0 + Duration::from_millis(16 * frame)))
                .expect("kept");
            for (k, m) in plan.maps.iter().enumerate() {
                let what = format!("frame {frame}, cascade {k}");
                assert_eq!(m.anew, frame == 0, "{what}");
                assert!(m.aged.is_none() && m.holes.len() <= crate::gpu_cull::KEPT_HOLES, "{what}");
                let done = (frame as u32 + 1) * band;
                // where it holds nothing yet: the columns after this frame's
                assert_eq!(
                    columns(&m.holes, m.shift),
                    if done < SIDE { vec![(done, SIDE)] } else { vec![] },
                    "{what}"
                );
                let drawn = match &m.again {
                    Again::Parts(parts) => parts.clone(),
                    Again::Nothing => Vec::new(),
                    Again::Whole => panic!("{what}"),
                };
                assert!(drawn.len() <= KEPT_RECTS, "{what}");
                if done <= SIDE {
                    // this frame's band is drawn, every column of it (with
                    // the strips the tile's move uncovered)
                    let bands: Vec<Rect> = drawn.iter().copied().filter(|r| r.height() == SIDE).collect();
                    let held = columns(&bands, m.shift);
                    assert!(held.iter().any(|&(x0, x1)| x0 <= done - band && x1 >= done), "{what}: {held:?}");
                } else {
                    // made: the strips alone
                    assert!(drawn.iter().all(|r| r.height() < SIDE || r.width() < band), "{what}: {drawn:?}");
                }
            }
        }
    }

    /// Casters that change at every frame leave the bands their room: the
    /// layers are made as soon.
    #[test]
    fn a_layer_is_made_as_soon_among_many_changes() {
        let mut sun = HeldSun::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        let spheres: Vec<[f32; 4]> = (0..12).map(|n| [110.0 + n as f32 * 2.0, 76.0 + n as f32, 24.0, 0.5]).collect();
        let told = StillChanges {
            lost: 0,
            bounds: spheres.clone(),
            changed: spheres,
        };
        for frame in 0..u64::from(BANDS) {
            // (the eye on its way: strips too)
            let at = eye + Vec3::new(0.3, 0.2, 0.1) * frame as f32;
            let plan = sun.plan(&inputs(at, &told, t0 + Duration::from_millis(16 * frame))).expect("kept");
            for (k, m) in plan.maps.iter().enumerate() {
                let Again::Parts(parts) = &m.again else { panic!("{:?}", m.again) };
                assert!(parts.len() <= KEPT_RECTS, "frame {frame}, cascade {k}: {parts:?}");
                let left = SIDE.saturating_sub((frame as u32 + 1) * SIDE.div_ceil(BANDS));
                let holes: u64 = m.holes.iter().map(Rect::area).sum();
                assert_eq!(holes, u64::from(left) * u64::from(SIDE), "frame {frame}, cascade {k}");
            }
        }
    }

    #[test]
    fn the_columns_of_a_layer_are_one_or_two_parts_of_its_tile() {
        let full = |x0, x1| Rect { x0, y0: 0, x1, y1: SIDE };
        assert_eq!(columns_of(0, 64, [0, 9], SIDE), [full(0, 64)]);
        assert_eq!(columns_of(64, 128, [100, 0], SIDE), [full(164, 228)]);
        // around the tile's edge
        assert_eq!(columns_of(64, 128, [160, 0], SIDE), [full(224, 256), full(0, 32)]);
        assert_eq!(columns_of(192, 256, [64, 0], SIDE), [full(0, 64)]);
        assert_eq!(columns_of(0, SIDE, [10, 0], SIDE), [full(10, 256), full(0, 10)]);
        assert!(columns_of(256, 256, [10, 0], SIDE).is_empty());
        // and back: the parts of the tile are those columns of the layer
        for (from, to, shift) in [(0, 64, 0), (64, 128, 160), (100, 256, 77), (0, 256, 255)] {
            let parts = columns_of(from, to, [shift, 5], SIDE);
            let texels: u64 = parts.iter().map(Rect::area).sum();
            assert_eq!(texels, u64::from(to - from) * u64::from(SIDE));
            for part in parts {
                for piece in pieces(part, [shift, 5], SIDE) {
                    assert!(piece.x0 >= from && piece.x1 <= to, "{from}..{to} by {shift}: {piece:?}");
                }
            }
        }
    }

    #[test]
    fn what_changes_at_every_frame_rests_the_layers() {
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        let changes = StillChanges::default();
        let at = |frame: u64| t0 + Duration::from_millis(16 * frame);
        // the sun turned by the hand, the field of view zoomed, the eye
        // flying, changes too many to tell
        for what in 0..4 {
            let mut sun = HeldSun::default();
            sun.plan(&inputs(eye, &changes, at(0))).expect("kept");
            let mut rested = 0;
            for frame in 1..200u64 {
                let lost = StillChanges {
                    lost: frame,
                    ..Default::default()
                };
                let mut i = inputs(eye, if what == 3 { &lost } else { &changes }, at(frame));
                match what {
                    0 => i.light = (light() + Vec3::X * (frame as f32 * 0.002)).normalize(),
                    1 => {
                        i.fits = i.fits.map(|f| Fit {
                            radius: f.radius + frame as f32 * 0.25,
                            ..f
                        })
                    }
                    2 => {
                        i.eye = eye + Vec3::Y * frame as f32;
                        i.fits = fits(i.eye);
                    }
                    _ => {}
                }
                rested += u32::from(sun.plan(&i).is_none());
            }
            assert!(rested > 150, "case {what}: {rested} frames of 199 drawn as before");
            // and they are kept again once it holds still, frame after frame
            let mut back = None;
            for frame in 200..300u64 {
                let mut i = inputs(eye, &changes, at(frame));
                if what == 0 {
                    i.light = (light() + Vec3::X * 0.4).normalize();
                }
                match (sun.plan(&i), back) {
                    (Some(plan), None) => {
                        assert!(plan.maps.iter().all(|m| m.anew), "case {what}");
                        back = Some(frame);
                    }
                    // (made in their bands, then nothing to draw again)
                    (Some(plan), Some(since)) => {
                        let making = frame < since + u64::from(BANDS);
                        assert!(
                            plan.maps.iter().all(|m| !m.anew && making == (m.again != Again::Nothing)),
                            "case {what}, frame {frame}"
                        )
                    }
                    (None, None) => {}
                    (None, Some(since)) => panic!("case {what}: kept at frame {since}, drawn as before again at {frame}"),
                }
            }
            // (half a second after the last of it)
            assert!(back.is_some_and(|f| f <= 200 + 33), "case {what}: {back:?}");
        }
    }

    #[test]
    fn a_slow_sun_makes_one_layer_at_a_time_without_resting() {
        let mut sun = HeldSun::default();
        let changes = StillChanges::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        make(&mut sun, eye, &changes, t0);
        let mut made = [0usize; CASCADES];
        // a day of four hours: 0.44 mrad a second, for twenty seconds
        for frame in 1..1200u64 {
            let mut i = inputs(eye, &changes, t0 + Duration::from_millis(16 * frame));
            let swing = frame as f32 * 0.016 * 4.4e-4;
            i.light = (light() + Vec3::X * swing).normalize();
            let plan = sun.plan(&i).expect("kept");
            let mut now = 0;
            for (k, map) in plan.maps.iter().enumerate() {
                // (a layer never serves further from the light than it may)
                assert!(turn(map.light, i.light) <= LIGHT_TURN, "frame {frame} cascade {k}");
                made[k] += usize::from(map.anew);
                now += usize::from(map.anew || !map.holes.is_empty());
            }
            assert!(now <= 1, "frame {frame}: {now} layers being made");
        }
        // (each layer left its light's direction before the next one did:
        // the finest some twenty-five times, the coarsest some sixteen)
        assert!(made[0] > made[1] && made[1] > made[2], "{made:?}");
        assert!((12..40).contains(&made[2]), "{made:?}");
    }

    #[test]
    fn an_old_layer_is_drawn_again_as_it_stands_a_band_a_frame() {
        let mut sun = HeldSun::default();
        let changes = StillChanges::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        let first = make(&mut sun, eye, &changes, t0);
        let mut bands = [0u32; CASCADES];
        let mut drawn: [Vec<(u32, u32)>; CASCADES] = Default::default();
        // the eye goes a little, then stays: ten seconds
        for frame in 1..600u64 {
            let at = eye + Vec3::Y * (frame.min(30) as f32 * 0.1);
            let plan = sun
                .plan(&inputs(at, &changes, t0 + Duration::from_millis(16 * frame)))
                .expect("kept");
            let mut now = 0;
            for (k, m) in plan.maps.iter().enumerate() {
                let what = format!("frame {frame}, cascade {k}");
                // the same casters at the same texels: where it was made,
                // and it holds them all the while
                assert_eq!((m.eye, m.rule), (first.maps[k].eye, first.maps[k].rule), "{what}");
                assert!(
                    !m.anew && m.holes.is_empty() && m.aged.is_none() && m.again != Again::Whole,
                    "{what}"
                );
                if let (Again::Parts(parts), true) = (&m.again, frame > 30) {
                    bands[k] += 1;
                    now += 1;
                    drawn[k].extend(columns(parts, m.shift));
                }
            }
            assert!(now <= 1, "frame {frame}: {now} layers drawn again");
        }
        // twice each, every column of it each time
        assert_eq!(bands, [2 * BANDS; CASCADES]);
        let band = SIDE.div_ceil(BANDS);
        let twice: Vec<(u32, u32)> = (0..2 * BANDS).map(|n| (n % BANDS * band, (n % BANDS + 1) * band)).collect();
        assert_eq!(drawn, [twice.clone(), twice.clone(), twice]);
    }

    /// `AURORA_KEPT_SUN=check`: an old layer is drawn whole in one frame
    /// instead, to be compared with what it held.
    #[test]
    fn a_checked_layer_is_drawn_whole_again_as_it_stands() {
        let mut sun = HeldSun::default();
        let changes = StillChanges::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        let first = make(&mut sun, eye, &changes, t0);
        let mut aged = [0u32; CASCADES];
        // the eye goes a little, then stays: two seconds
        for frame in 1..125u64 {
            let at = eye + Vec3::Y * (frame.min(30) as f32 * 0.1);
            let mut i = inputs(at, &changes, t0 + Duration::from_millis(16 * frame));
            i.check = true;
            let plan = sun.plan(&i).expect("kept");
            let whole: Vec<usize> = (0..CASCADES).filter(|&k| plan.maps[k].again == Again::Whole).collect();
            assert!(whole.len() <= 1, "frame {frame}: {whole:?}");
            for (k, m) in plan.maps.iter().enumerate() {
                assert_eq!(m.aged.is_some(), m.again == Again::Whole, "frame {frame}, cascade {k}");
                assert!(!m.anew && m.holes.is_empty(), "frame {frame}, cascade {k}");
                aged[k] += u32::from(m.aged.is_some());
                assert_eq!(
                    (m.eye, m.rule),
                    (first.maps[k].eye, first.maps[k].rule),
                    "frame {frame}, cascade {k}"
                );
                if let (Some(parts), true) = (&m.aged, frame > 30) {
                    // (what the frame was to draw again: nothing, once the
                    // eye stays)
                    assert!(parts.is_empty(), "frame {frame}, cascade {k}: {parts:?}");
                }
            }
        }
        // (every quarter of a second)
        assert!(aged.iter().all(|&n| (6..=8).contains(&n)), "{aged:?}");
    }

    #[test]
    fn too_many_changes_at_once_rest_the_layers() {
        let mut sun = HeldSun::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        let quiet = StillChanges::default();
        sun.plan(&inputs(eye, &quiet, t0)).expect("kept");
        let spheres: Vec<[f32; 4]> = (0..UNSETTLED + 1).map(|n| [120.0 + n as f32 * 0.1, 80.0, 24.0, 0.5]).collect();
        let told = StillChanges {
            lost: 0,
            bounds: spheres.clone(),
            changed: spheres,
        };
        assert!(sun.plan(&inputs(eye, &told, t0 + Duration::from_millis(16))).is_none());
        assert!(sun.plan(&inputs(eye, &quiet, t0 + Duration::from_millis(32))).is_none());
        let plan = sun
            .plan(&inputs(eye, &quiet, t0 + Duration::from_millis(32) + REST))
            .expect("kept again");
        assert!(plan.unsettled.is_empty() && plan.maps.iter().all(|m| m.anew));
    }

    #[test]
    fn many_small_changes_are_gathered_and_most_of_a_tile_is_the_whole() {
        let small = |n: u32| Rect {
            x0: n * 8,
            y0: 4,
            x1: n * 8 + 4,
            y1: 8,
        };
        let strip = Rect {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: SIDE,
        };
        let few = gather(vec![strip], (0..5).map(small).collect(), SIDE, KEPT_RECTS).expect("parts");
        assert_eq!(few.len(), 6);
        let many = gather(vec![strip], (0..20).map(small).collect(), SIDE, KEPT_RECTS).expect("parts");
        assert_eq!(
            many,
            vec![
                strip,
                Rect {
                    x0: 0,
                    y0: 4,
                    x1: 156,
                    y1: 8
                }
            ]
        );
        let wide = Rect {
            x0: 0,
            y0: 0,
            x1: SIDE,
            y1: SIDE / 2 + 1,
        };
        assert_eq!(gather(vec![wide], Vec::new(), SIDE, KEPT_RECTS), None);
    }
}
