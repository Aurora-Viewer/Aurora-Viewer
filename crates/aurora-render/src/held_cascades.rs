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
//! frame that drew one whole was the longest of all. It is made a share of
//! its casters a frame ([`SHARES`]), each share drawn over what the layer
//! holds. Unreal Engine's virtual shadow maps are spread over frames too, a
//! level of the clipmap a frame, in "Directional Light Shadows Compute
//! Time-Slicing Optimization" (Sikachev, Trush and Pavlovskyi, Graphics
//! Programming Conference 2024), and Babylon.js's cascades with
//! `staticCascadesPerFrame`.
//!
//! A layer that can wait is made beside the one that serves ([`Beside`]),
//! in a layer kept to spare: one made again before it must be, for the
//! eye's way or the sun's turn ([`EARLY`]), and one made again as it
//! stands, which each is every few seconds whatever was told
//! ([`REFRESH`]). The serving layer shows what it holds meanwhile; the
//! parts it was to draw again in those frames it no longer holds
//! ([`Map::holes`]), and the casters that touch them are drawn by the rules
//! of a frame without layers. Once the new layer holds every share it takes
//! the other's place, and draws again what changed and what its window
//! left since it began. A layer that cannot wait is made in place: a
//! caster whose share is not in it yet is drawn by the rules of a frame
//! without layers. The cascade is whole at every frame either way.
//!
//! With `AURORA_KEPT_SUN=check` a layer is drawn whole in one frame for its
//! age instead, and what
//! it held is compared with what is drawn, texel by texel, and logged with
//! how the layers stand (docs/TESTING.md). `AURORA_KEPT_SUN=part` leaves
//! every layer at its first share, for a picture of the others drawn as
//! without layers. `AURORA_KEPT_SUN=0` draws every cascade
//! whole at each frame, as before; left to itself the renderer keeps them
//! only where the GPU's timings say it is quicker (kept_choice.rs).

use std::time::{Duration, Instant};

use glam::{DMat4, DVec3, DVec4, Mat4, Vec3};

use crate::compute_modules::ComputeModules;
use crate::gpu_cull::{KEPT_RECTS, UNSETTLED};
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
/// The shares of its still casters a layer is made in, one a frame
/// (`gpu_cull::kept_share`): a layer's casters are some three times what a
/// frame without layers draws of its cascade, so a share costs less than
/// that frame's own drawing of it. Shares of the casters and not parts of
/// the tile: measured on a town of 12,000 objects, two bands of rows out of
/// four, or one band of columns, held nearly all of a layer's triangles
/// (the ground fills some of a tile's rows under a slanting sun, and a
/// detailed place stands in one corner of it).
pub(crate) const SHARES: u32 = 4;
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

/// `AURORA_KEPT_SUN=part`: every layer stays at its first share.
pub(crate) fn part() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_KEPT_SUN").is_ok_and(|v| v == "part"))
}

/// `AURORA_KEPT_SUN=check`: how the layers stand is logged once a second.
pub(crate) fn logged() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_KEPT_SUN").is_ok_and(|v| v == "check" || v == "check-ways"))
}

/// `AURORA_KEPT_SUN=check-ways`: `check`, and every [`WAYS`] the layers
/// that can wait are made whole in one frame instead of beside the one
/// that serves, so that one session tells the two ways apart.
pub(crate) fn ways() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_KEPT_SUN").is_ok_and(|v| v == "check-ways"))
}

/// How long `AURORA_KEPT_SUN=check-ways` makes the layers one way before
/// the other.
const WAYS: Duration = Duration::from_secs(20);

/// Frames after a comparison whose changes are followed ([`Watched`]).
const WATCH: u32 = 3;

/// `AURORA_KEPT_SUN=check`: a layer that was compared, and where in its
/// tile still casters were told changed in the frames after: a caster
/// drawn changed a frame before it is told differs there for that frame.
#[derive(Debug, Clone)]
pub(crate) struct Watched {
    vp: Mat4,
    frames: u32,
    told: Vec<Rect>,
    /// The layer's window at the comparison, and at the frames before it,
    /// the last first, with what those frames were told ([`Step`]).
    window: [i64; 2],
    trail: Vec<Step>,
    /// The frame of the comparison ([`Plan::frame`]).
    frame: u64,
    /// What the layer's rule was made of (`Map::eye`, `rule`, `light`) and
    /// the casters that had just changed, for [`Asked`].
    near: ([f32; 4], [f32; 4], Vec3),
    unsettled: Vec<[f32; 4]>,
}

/// `AURORA_KEPT_SUN=check`: a frame of a cascade, for [`Watched::trail`]:
/// its layer's window, how many casters were told changed and settled in
/// it, and how many had just changed.
#[derive(Debug, Clone, Copy)]
struct Step {
    /// [`Plan::frame`].
    frame: u64,
    window: [i64; 2],
    told: u32,
    settled: u32,
    unsettled: u32,
}

/// How many frames a cascade's trail holds: more than a comparison is apart
/// from the one before.
const TRAIL: usize = 48;

/// `AURORA_KEPT_SUN=check`: where a comparison found texels far off, for
/// the thread that holds the objects to tell which casters stand there
/// ([`asked`]).
pub(crate) struct Asked {
    pub cascade: usize,
    pub found: Rect,
    /// What the culling was told in the frame of the comparison, then in
    /// those whose strips uncovered the texels far off, with how many
    /// frames before it they were; None once it is no longer kept.
    pub frames: Vec<(usize, Option<Box<crate::gpu_cull::CullFrame>>)>,
    vp: Mat4,
    side: u32,
    near: ([f32; 4], [f32; 4], Vec3),
    unsettled: Vec<[f32; 4]>,
}

static ASKED: std::sync::Mutex<Option<Asked>> = std::sync::Mutex::new(None);

/// The last comparison that found texels far off, once.
pub(crate) fn asked() -> Option<Asked> {
    ASKED.lock().ok()?.take()
}

impl Asked {
    /// The part of the tile a caster's sphere covers, and how many texels
    /// of it are between it and the texels far off (0: it touches them).
    pub fn part(&self, sphere: [f32; 4]) -> Option<(Rect, u32)> {
        let rect = rect_of(&self.vp, self.side, sphere)?;
        let apart = |a0: u32, a1: u32, b0: u32, b1: u32| b0.saturating_sub(a1).max(a0.saturating_sub(b1));
        let away = apart(rect.x0, rect.x1, self.found.x0, self.found.x1).max(apart(rect.y0, rect.y1, self.found.y0, self.found.y1));
        Some((rect, away))
    }

    /// Whether the caster's part of the tile holds all the texels far off.
    pub fn holds(&self, rect: &Rect) -> bool {
        rect.x0 <= self.found.x0 && self.found.x1 <= rect.x1 && rect.y0 <= self.found.y0 && self.found.y1 <= rect.y1
    }

    /// Whether the layer's rule takes a caster, and whether it had just
    /// changed.
    pub fn takes(&self, sphere: [f32; 4]) -> (bool, bool) {
        let (eye, rule, light) = self.near;
        let near = crate::gpu_cull::kept_near_of(
            eye,
            rule,
            light.extend(0.0).to_array(),
            Vec3::new(sphere[0], sphere[1], sphere[2]),
            sphere[3],
        );
        (near, self.unsettled.contains(&sphere))
    }
}

/// How a layer came to hold what it holds ([`History`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// In place, a share a frame.
    Place,
    /// Beside the layer that served, a share a frame.
    Beside,
    /// Whole in one frame, ahead of the eye's way or the sun's turn.
    Whole,
    /// Whole in one frame, to be compared.
    Compared,
}

/// `AURORA_KEPT_SUN=check`: what happened to a layer since it was made,
/// logged with what the comparison finds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct History {
    pub way: Way,
    pub age: Duration,
    /// Strips its window uncovered and parts that changed, drawn again in
    /// it since.
    pub strips: u32,
    pub parts: u32,
    /// The part of the tile no strip was drawn again in (x0, y0 in; x1, y1
    /// out).
    pub first: [i32; 4],
    pub side: u32,
    /// Still casters told changed in the frame of the comparison, and
    /// those that had just changed.
    pub told: u32,
    pub unsettled: u32,
    /// `AURORA_KEPT_SUN=check-ways`: whether the layers that can wait are
    /// made whole in one frame for now.
    pub whole_way: Option<bool>,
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
    pub fn whole(side: u32) -> Rect {
        Rect {
            x0: 0,
            y0: 0,
            x1: side,
            y1: side,
        }
    }

    pub fn width(&self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }

    pub fn height(&self) -> u32 {
        self.y1.saturating_sub(self.y0)
    }

    pub fn area(&self) -> u64 {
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
            Again::Whole => vec![Rect::whole(side)],
        }
    }
}

impl Map {
    /// Whether the frame draws into the layer.
    pub fn draws(&self) -> bool {
        self.again != Again::Nothing || self.share.is_some()
    }

    /// The part of the tile the frame draws to be kept, which holds all
    /// that it draws there: the tile with a share of the layer's casters.
    pub fn drawn(&self, side: u32) -> Option<Rect> {
        if self.share.is_some() {
            return Some(Rect::whole(side));
        }
        self.again.parts(side).into_iter().reduce(Rect::union)
    }

    /// `CullFrame::kept_share` of the cascade, where no layer is made beside
    /// its own ([`Plan::making`]).
    pub fn making(&self) -> [u32; 4] {
        [self.share.unwrap_or(u32::MAX), SHARES, self.made, 0]
    }
}

impl Plan {
    /// The map the frame draws to be kept for cascade `k`: that of the layer
    /// made beside its own, or its own.
    pub fn drawing(&self, k: usize) -> &Map {
        match &self.beside {
            Some((of, map)) if *of == k => map,
            _ => &self.maps[k],
        }
    }

    /// Whether the frame draws into a layer.
    pub fn draws(&self) -> bool {
        (0..CASCADES).any(|k| self.drawing(k).draws())
    }

    /// `CullFrame::kept_share` of cascade `k`.
    pub fn making(&self, k: usize) -> [u32; 4] {
        match &self.beside {
            Some((of, map)) if *of == k => [map.share.unwrap_or(u32::MAX), SHARES, SHARES, 1],
            _ => self.maps[k].making(),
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
    /// The layer is made from this frame: what it held goes first.
    pub anew: bool,
    /// The share of its still casters drawn into the layer this frame, over
    /// what it holds: all of the tile.
    pub share: Option<u32>,
    /// The shares the layer holds after this frame, of [`SHARES`].
    pub made: u32,
    /// `AURORA_KEPT_SUN=check`: the layer is drawn whole again as it stands,
    /// for its age alone: what
    /// it held must be what is drawn, but for these parts, which this frame
    /// was to draw again (`AURORA_KEPT_SUN=check`).
    pub aged: Option<Vec<Rect>>,
    /// With `aged`: what happened to the layer since it was made.
    pub history: Option<History>,
    /// The parts of the tile the layer no longer holds while another is
    /// made beside it ([`Plan::beside`]): `lay` leaves them empty, and the
    /// casters that touch them are drawn by the rules of a frame without
    /// layers.
    pub holes: Vec<Rect>,
    /// Which of the layers kept aside it is.
    pub layer: u32,
    /// The way the light goes, as the layer was made (`CullFrame::kept_light`).
    pub light: Vec3,
    /// `CullFrame::kept_eye` and `kept_rule` of the cascade.
    pub eye: [f32; 4],
    pub rule: [f32; 4],
}

/// The kept cascades of a frame.
#[derive(Debug, Clone)]
pub(crate) struct Plan {
    /// The layers that serve.
    pub maps: [Map; CASCADES],
    /// The layer made beside that of a cascade, which serves as it stands
    /// meanwhile: this frame's share of its casters is drawn into it.
    pub beside: Option<(usize, Map)>,
    /// `CullFrame::unsettled`.
    pub unsettled: Vec<[f32; 4]>,
    /// `AURORA_KEPT_SUN=check`: which frame this is, from 1; 0 otherwise.
    pub frame: u64,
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
    /// `AURORA_KEPT_SUN=part` ([`part`]).
    pub part: bool,
    /// `AURORA_KEPT_SUN=check-ways` ([`ways`]).
    pub ways: bool,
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
    /// The shares of its casters the layer holds, of [`SHARES`].
    shares: u32,
    /// How many steps of depth the cascade's tile may be from the layer's
    /// ([`steps_of`]): the tile's depths follow the cascade's centre, which
    /// a turn of the view takes around the eye, and the layer holds only
    /// the casters within the tile's depths wherever that puts them.
    steps: i64,
    /// For [`History`]: how it was made, what was drawn again in it since,
    /// and how far its window went each way (least and most, across and
    /// up).
    way: Way,
    again: [u32; 2],
    went: [[i64; 2]; 2],
}

impl Held {
    fn history(&self, window: [i64; 2], side: u32, now: Instant, whole_way: Option<bool>, told: [u32; 2]) -> History {
        let n = i64::from(side);
        let [low, high] = self.went;
        let first = [
            window[0] - low[0],
            high[1] - window[1],
            n - high[0] + window[0],
            n + low[1] - window[1],
        ];
        History {
            whole_way,
            side,
            told: told[0],
            unsettled: told[1],
            way: self.way,
            age: now.duration_since(self.made),
            strips: self.again[0],
            parts: self.again[1],
            // (a texel of the tile is a column of the layer plus the
            // window across, a row less the window up: `strips`)
            first: first.map(|v| v.clamp(0, n) as i32),
        }
    }

    /// Made whole under `window` now, `way`.
    fn made(self, way: Way, window: [i64; 2], now: Instant) -> Held {
        Held {
            window,
            made: now,
            way,
            again: [0; 2],
            went: [window; 2],
            ..self
        }
    }
}

/// A layer being made beside the one that serves its cascade, whose place
/// it takes once it holds every share.
#[derive(Debug, Clone)]
struct Beside {
    k: usize,
    /// (its window is that of the frame it began at: the strips uncovered
    /// since are drawn when it serves)
    held: Held,
    /// The parts the serving layer was to draw again since: texels of its
    /// grid, whatever its window ([`hole_of`]).
    holes: Vec<[i64; 4]>,
    /// The still casters told changed since: drawn again once it serves.
    changed: Vec<[f32; 4]>,
}

/// The most still casters told changed while a layer is made beside
/// another: past it, it is made in place.
const BESIDE_CHANGED: usize = 256;

impl Beside {
    /// Notes what the serving layer was to draw again this frame (`parts`,
    /// under `window`) and what changed; the parts of its tile it no longer
    /// holds, or None when they are most of it or too much has changed.
    fn goes_on(&mut self, parts: &[Rect], window: [i64; 2], side: u32, changed: impl Iterator<Item = [f32; 4]>) -> Option<Vec<Rect>> {
        let area = |h: [i64; 4]| (h[2] - h[0]) * (h[3] - h[1]);
        let around = |a: [i64; 4], b: [i64; 4]| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
        for &part in parts {
            let new = hole_of(part, window);
            // (a strip goes on from the one the frame before uncovered, a
            // caster changes where it did: one part, when it is hardly more
            // than the two)
            match self
                .holes
                .iter_mut()
                .find(|h| area(around(**h, new)) * 4 <= (area(**h) + area(new)) * 5)
            {
                Some(hole) => *hole = around(*hole, new),
                None => self.holes.push(new),
            }
        }
        self.holes.retain(|&hole| part_of(hole, window, side).is_some());
        if self.holes.len() > KEPT_RECTS {
            // (one part around them all)
            self.holes = self.holes.iter().copied().reduce(around).into_iter().collect();
        }
        self.changed.extend(changed);
        let holes: Vec<Rect> = self.holes.iter().filter_map(|&hole| part_of(hole, window, side)).collect();
        let area: u64 = holes.iter().map(Rect::area).sum();
        (self.changed.len() <= BESIDE_CHANGED && area as f64 <= MOST_AGAIN * f64::from(side) * f64::from(side)).then_some(holes)
    }
}

/// A part of a tile under `window` in the texels of its layer's grid, which
/// do not move with the window ([`strips`]: the window goes across with the
/// columns and up against the rows).
fn hole_of(part: Rect, window: [i64; 2]) -> [i64; 4] {
    [
        i64::from(part.x0) - window[0],
        i64::from(part.y0) + window[1],
        i64::from(part.x1) - window[0],
        i64::from(part.y1) + window[1],
    ]
}

/// What a tile under `window` holds of such a part; None when it has left it.
fn part_of(hole: [i64; 4], window: [i64; 2], side: u32) -> Option<Rect> {
    let clip = |v: i64| v.clamp(0, i64::from(side)) as u32;
    let rect = Rect {
        x0: clip(hole[0] + window[0]),
        y0: clip(hole[1] - window[1]),
        x1: clip(hole[2] + window[0]),
        y1: clip(hole[3] - window[1]),
    };
    (!rect.is_empty()).then_some(rect)
}

/// How far gone a layer is of what it may be, by the eye's way or by the
/// sun's turn; None when it no longer stands for the frame's cascade.
fn gone(h: &Held, fit: &Fit, i: &Inputs) -> Option<f32> {
    let stands = fit.radius <= h.radius
        && fit.radius > h.radius - 0.125
        && i.reach >= h.reach
        && i.reach <= h.reach * REACH_MOST
        && i.scale >= h.scale
        && i.scale <= h.scale / SCALE_HELD * SCALE_MOST;
    // (a cascade whose centre went further from the eye than the layer was
    // made for: its tile's depths could leave a caster of the layer out)
    let within = (depth_of(&h.sun, h.anchor, fit.center) - h.depth).abs() <= h.steps;
    let gone = (h.eye.distance(i.eye) / DRIFT).max(turn(h.sun.light, i.light) / LIGHT_TURN);
    (stands && within && gone < 1.0).then_some(gone)
}

/// How many steps of depth a cascade's tile can be from those of a layer
/// made for `eye`, while the eye stays within [`DRIFT`] of it and the
/// cascade's centre as far from the eye as it is: the layer's depths are
/// the eye's, the tile's its centre's, which is on any side of the eye as
/// the view turns.
fn steps_of(fit: &Fit, eye: Vec3) -> i64 {
    ((f64::from(fit.center.distance(eye)) + f64::from(DRIFT)) / DEPTH_STEP).ceil() as i64
}

/// A layer for the frame's cascade, which holds nothing yet.
fn fresh(fit: &Fit, i: &Inputs) -> Held {
    let anchor = anchor_of(fit);
    let sun = Sun::new(i.light);
    let window = window_of(&sun, anchor, fit.center, fit.radius, i.side);
    Held {
        sun,
        radius: fit.radius,
        anchor,
        eye: i.eye,
        reach: i.reach,
        scale: i.scale * SCALE_HELD,
        depth: depth_of(&sun, anchor, i.eye),
        window,
        made: i.now,
        shares: 0,
        steps: steps_of(fit, i.eye),
        way: Way::Place,
        again: [0; 2],
        went: [window; 2],
    }
}

/// The map of a layer under `window`, with nothing to draw.
fn map_of(h: &Held, fit: &Fit, side: u32, window: [i64; 2], layer: u32) -> Map {
    let depth = depth_of(&h.sun, h.anchor, fit.center);
    let r = f64::from(h.radius);
    let pad = f64::from(CASCADE_DEPTH_PAD);
    Map {
        vp: matrix(&h.sun, h.anchor, h.radius, side, window, depth),
        layer_vp: matrix(&h.sun, h.anchor, h.radius, side, window, h.depth),
        shift: shift_of(window, side),
        lift: ((h.depth - depth) as f64 * DEPTH_STEP / (2.0 * r + 2.0 * pad - 0.1)) as f32,
        again: Again::Nothing,
        anew: false,
        share: None,
        made: h.shares,
        aged: None,
        history: None,
        holes: Vec::new(),
        layer,
        light: h.sun.light,
        eye: [h.eye.x, h.eye.y, h.eye.z, DRIFT],
        // (short of the layer's depths by the steps the tile's may be from
        // them, one more for the layer's own and the near plane, and a
        // little more for the roundings: within the tile's depths wherever
        // the view looks)
        rule: [
            h.reach,
            h.scale,
            (r + pad - DEPTH_STEP * (h.steps + 1) as f64 - 0.6).max(0.0) as f32,
            0.0,
        ],
    }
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

/// At most `KEPT_RECTS` parts that cover `strips` and `others`, or None
/// when they are most of the tile.
fn gather(strips: Vec<Rect>, others: Vec<Rect>, side: u32) -> Option<Vec<Rect>> {
    let mut parts = strips;
    if parts.len() + others.len() > KEPT_RECTS {
        parts.extend(others.into_iter().reduce(Rect::union));
    } else {
        parts.extend(others);
    }
    let area: u64 = parts.iter().map(Rect::area).sum();
    (area as f64 <= MOST_AGAIN * f64::from(side) * f64::from(side)).then_some(parts)
}

/// How the sun's layers stand, apart from the layers themselves so that it
/// is tested without a GPU.
#[derive(Debug)]
pub(crate) struct HeldSun {
    held: [Option<Held>; CASCADES],
    /// The layer made beside one of them.
    beside: Option<Beside>,
    /// Which of the layers kept aside each cascade's is, and the one to
    /// spare, where a layer is made beside another.
    layers: [u32; CASCADES],
    spare: u32,
    /// When each layer was last made.
    forced: [Option<Instant>; CASCADES],
    side: u32,
    key: u64,
    lost: u64,
    /// The cascades are drawn as before until then.
    resting: Option<Instant>,
    /// `AURORA_KEPT_SUN=check-ways`: when the first frame was planned.
    began: Option<Instant>,
    /// `AURORA_KEPT_SUN=check`: the comparison of each cascade's layer
    /// and what was told changed after it.
    watched: [Option<Watched>; CASCADES],
    /// `AURORA_KEPT_SUN=check`: the last frames of each cascade, and how
    /// many frames were planned.
    trail: [std::collections::VecDeque<Step>; CASCADES],
    frame: u64,
    /// The still casters that changed a moment ago, and when.
    unsettled: Vec<([f32; 4], Instant)>,
    /// Since the last log: frames kept, frames drawn as before, layers made
    /// (again for their age too), parts drawn again.
    pub counts: [u32; 4],
}

impl Default for HeldSun {
    fn default() -> Self {
        HeldSun {
            held: [None; CASCADES],
            beside: None,
            layers: std::array::from_fn(|k| k as u32),
            spare: CASCADES as u32,
            forced: [None; CASCADES],
            side: 0,
            key: 0,
            lost: 0,
            resting: None,
            began: None,
            watched: Default::default(),
            trail: Default::default(),
            frame: 0,
            unsettled: Vec::new(),
            counts: [0; 4],
        }
    }
}

impl HeldSun {
    /// Nothing is kept: the next frame that keeps makes every layer.
    pub fn forget(&mut self) {
        self.held = [None; CASCADES];
        self.beside = None;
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
        let unsettled = self.unsettled.len() as u32;
        if i.check {
            self.frame += 1;
            for w in self.watched.iter_mut().flatten().filter(|w| w.frames < WATCH) {
                w.frames += 1;
                let told = i.changes.bounds.iter().filter_map(|s| rect_of(&w.vp, i.side, *s));
                w.told.extend(told.take(crate::held_projectors::MOST_CHANGES));
            }
        }
        // `AURORA_KEPT_SUN=check-ways`: one way, then the other
        let whole_way = i.ways && (now.duration_since(*self.began.get_or_insert(now)).as_secs() / WAYS.as_secs()) % 2 == 1;
        // the layer made beside another takes its place once it holds
        // every share: what changed meanwhile is drawn again in it
        let mut late = (CASCADES, Vec::new());
        if let Some(b) = self.beside.take_if(|b| b.held.shares >= SHARES) {
            self.held[b.k] = Some(b.held);
            std::mem::swap(&mut self.layers[b.k], &mut self.spare);
            late = (b.k, b.changed);
        }
        // of the layers that could wait, one at a time is made or drawn
        // again: the three do not come due in the same frames
        let mut busy = self.beside.is_some() || self.held.iter().flatten().any(|h| h.shares < SHARES);
        let mut maps = Vec::with_capacity(CASCADES);
        let mut beside = None;
        for (k, fit) in i.fits.iter().enumerate() {
            // the parts to draw again while a layer stands, `late` the
            // casters that changed while it was made beside another
            let parts_of = |h: Held, late: &[[f32; 4]]| {
                let gone = gone(&h, fit, i)?;
                let window = window_of(&h.sun, h.anchor, fit.center, h.radius, i.side);
                let vp = matrix(&h.sun, h.anchor, h.radius, i.side, window, depth_of(&h.sun, h.anchor, fit.center));
                let strips = strips(h.window, window, i.side)?;
                let changed = i.changes.bounds.iter().chain(&settled).chain(late);
                let changed: Vec<Rect> = changed.filter_map(|s| rect_of(&vp, i.side, *s)).collect();
                let count = [strips.len() as u32, changed.len() as u32];
                Some((gather(strips, changed, i.side)?, gone, count))
            };
            let mut parts = self.held[k].and_then(|h| parts_of(h, if late.0 == k { &late.1 } else { &[] }));
            let mut other = self.beside.take_if(|b| b.k == k);
            // when this layer no longer stands, the one made beside it
            // takes its place as far as it is made: the shares it lacks are
            // made in place
            if let Some(b) = other.take_if(|_| parts.is_none()) {
                self.held[k] = Some(b.held);
                std::mem::swap(&mut self.layers[k], &mut self.spare);
                parts = parts_of(b.held, &b.changed);
            }
            // (one that no longer stands itself is forgotten, and this one
            // made in place)
            if other.as_ref().is_some_and(|b| gone(&b.held, fit, i).is_none()) {
                (other, parts) = (None, None);
            }
            let old = self.held[k].is_some_and(|h| now.duration_since(h.made) >= age);
            let (anew, due) = match &parts {
                None => (true, false),
                Some(_) if other.is_some() => (false, false),
                Some((_, gone, _)) if !busy && *gone >= EARLY[k] => (true, false),
                Some(_) => (false, !busy && old),
            };
            let stands = parts.is_some();
            let (mut parts, mut count) = parts
                .take()
                .map_or_else(|| (Vec::new(), [0; 2]), |(parts, _, count)| (parts, count));
            let mut aged = None;
            let mut history = None;
            let mut whole = false;
            if anew || due {
                if anew && self.quick(k, now) {
                    self.rest(now);
                    return None;
                }
                let held = self.held[k].filter(|_| due).map_or_else(
                    || fresh(fit, i),
                    // (as it stands: the same casters, at the same texels)
                    |h| Held {
                        shares: 0,
                        ..h.made(Way::Place, window_of(&h.sun, h.anchor, fit.center, h.radius, i.side), now)
                    },
                );
                if whole_way && stands && !due {
                    // (`check-ways`: the way before, whole in this frame)
                    self.held[k] = Some(Held {
                        shares: SHARES,
                        way: Way::Whole,
                        ..held
                    });
                    whole = true;
                    (parts, count) = (Vec::new(), [0; 2]);
                } else if stands && !i.part && !(due && i.check) {
                    // it can wait: made beside the layer, which serves as it
                    // stands until this one holds every share
                    other = Some(Beside {
                        k,
                        held: Held { way: Way::Beside, ..held },
                        holes: Vec::new(),
                        changed: Vec::new(),
                    });
                } else if let (true, true, Some(h)) = (due, i.check, self.held[k].as_mut()) {
                    let window = window_of(&h.sun, h.anchor, fit.center, h.radius, i.side);
                    let told = [i.changes.bounds.len() as u32, unsettled];
                    history = Some(h.history(window, i.side, now, i.ways.then_some(whole_way), told));
                    *h = h.made(Way::Compared, window, now);
                    aged = Some(std::mem::take(&mut parts));
                    count = [0; 2];
                } else {
                    self.held[k] = Some(held);
                }
                busy = true;
                self.counts[2] += 1;
            }
            // what the serving layer no longer holds, once another is made
            // beside it
            let mut holes = Vec::new();
            if let (Some(b), Some(h)) = (other.as_mut(), self.held[k]) {
                let window = window_of(&h.sun, h.anchor, fit.center, h.radius, i.side);
                match b.goes_on(&parts, window, i.side, i.changes.bounds.iter().chain(&settled).copied()) {
                    Some(found) => holes = found,
                    // (too much of it by now: made in place, from this frame)
                    None => {
                        other = None;
                        self.held[k] = Some(fresh(fit, i));
                    }
                }
                parts.clear();
                count = [0; 2];
            }
            let h = self.held[k].as_mut()?;
            // a layer that holds nothing is made from this frame: its first
            // share covers the tile, whatever was to draw again there
            let anew = h.shares == 0;
            if anew {
                parts.clear();
                count = [0; 2];
            }
            let window = window_of(&h.sun, h.anchor, fit.center, h.radius, i.side);
            h.window = window;
            h.again = [h.again[0] + count[0], h.again[1] + count[1]];
            h.went = [
                [h.went[0][0].min(window[0]), h.went[0][1].min(window[1])],
                [h.went[1][0].max(window[0]), h.went[1][1].max(window[1])],
            ];
            // this frame's share of a layer that is being made
            let share = (h.shares < SHARES && (anew || !i.part)).then_some(h.shares);
            h.shares += u32::from(share.is_some());
            maps.push(Map {
                again: match () {
                    _ if aged.is_some() || whole => Again::Whole,
                    _ if !parts.is_empty() => Again::Parts(parts),
                    _ => Again::Nothing,
                },
                anew,
                share,
                aged,
                history,
                holes,
                ..map_of(h, fit, i.side, window, self.layers[k])
            });
            if i.check {
                let trail = &mut self.trail[k];
                trail.truncate(TRAIL - 1);
                trail.push_front(Step {
                    frame: self.frame,
                    window,
                    told: i.changes.bounds.len() as u32,
                    settled: settled.len() as u32,
                    unsettled,
                });
            }
            if let Some(m) = maps.last().filter(|m| m.aged.is_some()) {
                self.watched[k] = Some(Watched {
                    vp: m.vp,
                    frames: 0,
                    told: Vec::new(),
                    window,
                    trail: self.trail[k].iter().copied().collect(),
                    frame: self.frame,
                    near: (m.eye, m.rule, m.light),
                    unsettled: self.unsettled.iter().map(|u| u.0).collect(),
                });
            }
            if let Some(mut b) = other {
                let share = b.held.shares;
                b.held.shares += 1;
                beside = Some((
                    k,
                    Map {
                        anew: share == 0,
                        share: Some(share),
                        ..map_of(&b.held, fit, i.side, b.held.window, self.spare)
                    },
                ));
                self.beside = Some(b);
            }
        }
        Some(Plan {
            maps: maps.try_into().ok()?,
            beside,
            unsettled: self.unsettled.iter().map(|u| u.0).collect(),
            frame: if i.check { self.frame } else { 0 },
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

/// The layers kept aside: one per cascade, and one to make a layer beside
/// another.
struct Layers {
    side: u32,
    /// Each layer alone, to copy parts of its tile into.
    targets: Vec<wgpu::TextureView>,
    /// A block per cascade, then that of the layer made beside another,
    /// written at each frame that keeps.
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
    first: [i32; 4],
}

/// Words of `Found` in held_cascades_check.wgsl, and their bytes.
const FOUND_WORDS: usize = 13;
const FOUND: u64 = FOUND_WORDS as u64 * 4;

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
    /// The cascade whose counts are on their way, and its layer's past.
    cascade: std::cell::Cell<usize>,
    history: std::cell::Cell<Option<History>>,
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
            history: Default::default(),
            totals: Default::default(),
        }
    }

    /// The counts of a past frame, once they can be read.
    fn poll(&self, watched: &[Option<Watched>; CASCADES], told: &Told) {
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
                    let n = crate::readback::u32_array::<FOUND_WORDS>(&view[..FOUND as usize]);
                    let [layers, off] = self.totals.get();
                    self.totals.set([layers + 1, off + u32::from(n[5] > 0)]);
                    if let (true, Some(h), Some(w)) = (n[5] > 0, self.history.get(), &watched[self.cascade.get()])
                        && let Ok(mut asked) = ASKED.lock()
                    {
                        let found = found_of(&n, h.side);
                        let before = uncovered(w, &found, h.side)
                            .into_iter()
                            // (the comparison's own strips are not compared)
                            .filter(|u| u.0 > 0)
                            .take(3)
                            .map(|(before, _, step)| (before, step.frame));
                        let then = |(before, frame)| (before, told.iter().find(|t| t.0 == frame).map(|t| t.1.clone()));
                        *asked = Some(Asked {
                            cascade: self.cascade.get(),
                            found,
                            frames: std::iter::once((0, w.frame)).chain(before).map(then).collect(),
                            vp: w.vp,
                            side: h.side,
                            near: w.near,
                            unsettled: w.unsettled.clone(),
                        });
                    }
                    log::info!(
                        "kept sun check: cascade {}: {} texels differ, {} of them far off ({} nearer, {} farther, by {} at most) of {} covered{}",
                        self.cascade.get(),
                        n[0],
                        n[5],
                        n[1],
                        n[2],
                        f32::from_bits(n[3]),
                        n[4],
                        self.history
                            .get()
                            .map_or_else(String::new, |h| far_off_text(&n, &h, watched[self.cascade.get()].as_ref())),
                    );
                }
                self.readback.unmap();
                self.state.store(0, Release);
            }
            _ => {}
        }
    }
}

/// Where the texels far off are and what the layer went through, after
/// the counts of a comparison.
fn far_off_text(n: &[u32; FOUND_WORDS], h: &History, watched: Option<&Watched>) -> String {
    let ways = match h.whole_way {
        Some(true) => ", ways: whole",
        Some(false) => ", ways: beside",
        None => "",
    };
    let past = format!(
        "{:?} {} ms before, {} strips and {} parts since, {} told changed in that frame and {} just changed{ways}",
        h.way,
        h.age.as_millis(),
        h.strips,
        h.parts,
        h.told,
        h.unsettled
    );
    if n[5] == 0 {
        return format!("; {past}");
    }
    let found = found_of(n, h.side);
    let after = watched.map_or_else(String::new, |w| {
        let touch = |r: &&Rect| r.x0 < found.x1 && found.x0 < r.x1 && r.y0 < found.y1 && found.y0 < r.y1;
        let holds = |r: &&Rect| r.x0 <= found.x0 && found.x1 <= r.x1 && r.y0 <= found.y0 && found.y1 <= r.y1;
        format!(
            "; in the {} frames after, {} told changed, {} of them there, {} over all of it{}",
            w.frames,
            w.told.len(),
            w.told.iter().filter(touch).count(),
            w.told.iter().filter(holds).count(),
            uncovered_text(w, &found, h.side),
        )
    });
    format!(
        "; far off: {} nearer in the layer, {} on the even texels, in x {}..{} y {}..{}, {} of them where no strip was drawn again (x {}..{} y {}..{}); {past}{after}",
        n[6], n[12], found.x0, found.x1, found.y0, found.y1, n[11], h.first[0], h.first[2], h.first[1], h.first[3],
    )
}

/// The box of the texels far off a comparison found (the least are kept as
/// what is left of the side: held_cascades_check.wgsl).
fn found_of(n: &[u32; FOUND_WORDS], side: u32) -> Rect {
    Rect {
        x0: side.saturating_sub(n[7]),
        y0: side.saturating_sub(n[8]),
        x1: n[9],
        y1: n[10],
    }
}

/// The frames before a comparison whose strips uncovered the texels far
/// off, in the comparison's tile: how long before, the columns or rows
/// uncovered, and what the frame was told.
fn uncovered(w: &Watched, found: &Rect, side: u32) -> Vec<(usize, [i64; 4], Step)> {
    let n = i64::from(side);
    let at = w.window;
    let mut out = Vec::new();
    for (before, pair) in w.trail.windows(2).enumerate() {
        let (is, was) = (pair[0].window, pair[1].window);
        let (dx, dy) = (is[0] - was[0], is[1] - was[1]);
        if dx.abs() >= n || dy.abs() >= n {
            break;
        }
        // (`strips`, then from that frame's tile to the comparison's: a
        // texel of the tile is a column of the layer plus the window
        // across, a row less the window up)
        let (across, up) = (at[0] - is[0], is[1] - at[1]);
        let xs = match dx {
            1.. => [0, dx],
            ..0 => [n + dx, n],
            0 => [0, 0],
        };
        let ys = match dy {
            1.. => [n - dy, n],
            ..0 => [0, -dy],
            0 => [0, 0],
        };
        let reaches = |x: [i64; 2], y: [i64; 2]| {
            x[0] + across < i64::from(found.x1)
                && i64::from(found.x0) < x[1] + across
                && y[0] + up < i64::from(found.y1)
                && i64::from(found.y0) < y[1] + up
        };
        let (columns, rows) = (reaches(xs, [0, n]), reaches([0, n], ys));
        if columns || rows {
            let none = [0, 0];
            let xs = if columns { [xs[0] + across, xs[1] + across] } else { none };
            let ys = if rows { [ys[0] + up, ys[1] + up] } else { none };
            out.push((before, [xs[0], xs[1], ys[0], ys[1]], pair[0]));
        }
    }
    out
}

fn uncovered_text(w: &Watched, found: &Rect, side: u32) -> String {
    let frames = uncovered(w, found, side);
    if frames.is_empty() {
        return format!("; uncovered there in none of the {} frames before", w.trail.len().saturating_sub(1));
    }
    let each: Vec<String> = frames
        .iter()
        .take(6)
        .map(|(before, at, step)| {
            format!(
                "{before} before (x {}..{} y {}..{}: {} told changed, {} settled, {} just changed)",
                at[0], at[1], at[2], at[3], step.told, step.settled, step.unsettled
            )
        })
        .collect();
    format!("; uncovered there in {} frames: {}", frames.len(), each.join(", "))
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
    /// `save`, keeping the nearest of the tile's depth and the layer's.
    add: wgpu::RenderPipeline,
    /// Empties a part of a tile that its layer no longer holds.
    none: wgpu::RenderPipeline,
    layers_layout: wgpu::BindGroupLayout,
    atlas_layout: wgpu::BindGroupLayout,
    logged_at: Option<Instant>,
    /// The changes told since the last log.
    changes: usize,
    checker: Option<Checker>,
    /// `AURORA_KEPT_SUN=check`: what the culling was told in the last
    /// frames, by [`Plan::frame`], the last first.
    told: Told,
}

type Told = std::collections::VecDeque<(u64, Box<crate::gpu_cull::CullFrame>)>;

impl HeldCascades {
    /// `AURORA_KEPT_SUN=check`: keeps what the culling is told in a frame
    /// of `plan`, for the casters a comparison asks about ([`Asked`]).
    pub fn keep_told(&mut self, plan: &Plan, frame: &crate::gpu_cull::CullFrame) {
        if plan.frame == 0 {
            return;
        }
        self.told.truncate(TRAIL - 1);
        self.told.push_front((plan.frame, Box::new(*frame)));
    }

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
            lay: depth_copy_pipeline(
                device,
                "held cascades: lay",
                &shader,
                &layers_layout,
                "fs_lay",
                format,
                wgpu::CompareFunction::Always,
            ),
            save: depth_copy_pipeline(
                device,
                "held cascades: save",
                &shader,
                &atlas_layout,
                "fs_save",
                format,
                wgpu::CompareFunction::Always,
            ),
            add: depth_copy_pipeline(
                device,
                "held cascades: add",
                &shader,
                &atlas_layout,
                "fs_save",
                format,
                wgpu::CompareFunction::Less,
            ),
            none: depth_copy_pipeline(
                device,
                "held cascades: none",
                &shader,
                &layers_layout,
                "fs_none",
                format,
                wgpu::CompareFunction::Always,
            ),
            layers_layout,
            atlas_layout,
            logged_at: None,
            changes: 0,
            checker: logged().then(|| Checker::new(device)),
            told: Default::default(),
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
            Some(error) => log::warn!(
                "kept cascades: {} layers of {side} px refused ({error}), the cascades are drawn whole",
                CASCADES + 1
            ),
        }
    }

    fn layers(&self, device: &wgpu::Device, atlas: &wgpu::TextureView, format: wgpu::TextureFormat, side: u32) -> Layers {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("held cascades"),
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: CASCADES as u32 + 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let targets = (0..=CASCADES as u32)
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
            size: u64::from(stride) * (CASCADES as u64 + 1),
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
        let block_of = |k: usize, map: &Map| {
            let (x, y) = tile_origin(k, l.side);
            CopyU {
                texels: [x, y, map.shift[0], map.shift[1]],
                layer: [l.side, map.layer, 0, 0],
                lift: [map.lift, 0.0, 0.0, 0.0],
            }
        };
        if let Some((k, map)) = &plan.beside {
            let at = u64::from(l.stride) * CASCADES as u64;
            queue.write_buffer(&l.uniforms, at, bytemuck::bytes_of(&block_of(*k, map)));
        }
        for (k, map) in plan.maps.iter().enumerate() {
            let block = block_of(k, map);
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
                    first: map.history.map_or([0, 0, l.side as i32, l.side as i32], |h| h.first),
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
        c.history.set(map.history);
        c.state.store(1, Release);
    }

    /// Lays the layer of cascade `k` over its tile, in a pass on the atlas
    /// whose viewport and scissor are the tile's, but for the parts it no
    /// longer holds (`holes`), left empty.
    pub fn lay(&self, pass: &mut wgpu::RenderPass, k: usize, holes: &[Rect]) {
        let Some(l) = &self.layers else { return };
        pass.set_pipeline(&self.lay);
        pass.set_bind_group(0, &l.from_layers, &[k as u32 * l.stride]);
        pass.draw(0..3, 0..1);
        if holes.is_empty() {
            return;
        }
        let (x, y) = tile_origin(k, l.side);
        pass.set_pipeline(&self.none);
        for hole in holes {
            pass.set_scissor_rect(x + hole.x0, y + hole.y0, hole.width(), hole.height());
            pass.draw(0..3, 0..1);
        }
        pass.set_scissor_rect(x, y, l.side, l.side);
    }

    /// Copies the parts of the tile of cascade `k` that `map` draws again,
    /// as the atlas now holds them, to its layer, and adds the share of a
    /// layer being made to it. `beside`: the layer is made beside the
    /// cascade's own.
    pub fn save(&self, encoder: &mut wgpu::CommandEncoder, k: usize, map: &Map, beside: bool) {
        let Some(l) = &self.layers else { return };
        if !map.draws() {
            return;
        }
        let block = if beside { CASCADES } else { k } as u32 * l.stride;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("held cascades: save"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &l.targets[map.layer as usize],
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
        pass.set_bind_group(0, &l.from_atlas, &[block]);
        for part in map.again.parts(l.side) {
            for piece in pieces(part, map.shift, l.side) {
                pass.set_scissor_rect(piece.x0, piece.y0, piece.width(), piece.height());
                pass.draw(0..3, 0..1);
            }
        }
        // a share of a layer being made: the nearest of it and of what the
        // layer holds, over all of the tile
        if map.share.is_some() {
            pass.set_pipeline(&self.add);
            for piece in pieces(Rect::whole(l.side), map.shift, l.side) {
                pass.set_scissor_rect(piece.x0, piece.y0, piece.width(), piece.height());
                pass.draw(0..3, 0..1);
            }
        }
    }

    /// `AURORA_KEPT_SUN=check`: once a second, how many frames kept the
    /// cascades and how many drew them as before, how many layers were
    /// made and how many parts drawn again, and how many still casters were
    /// told changed (`changes` of this frame).
    pub fn log(&mut self, now: Instant, changes: usize) {
        if !logged() {
            self.sun.counts = [0; 4];
            return;
        }
        if let Some(c) = &self.checker {
            c.poll(&self.sun.watched, &self.told);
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
            part: false,
            ways: false,
        }
    }

    /// The first frames of the layers, until they are made: the plan of the
    /// first.
    fn make(sun: &mut HeldSun, eye: Vec3, changes: &StillChanges, at: Instant) -> Plan {
        let first = sun.plan(&inputs(eye, changes, at)).expect("kept");
        for _ in 1..SHARES {
            sun.plan(&inputs(eye, changes, at)).expect("kept");
        }
        first
    }

    /// The layers a frame draws a share of, in place or beside the one
    /// that serves: cascade and map. The layers kept aside are each one's
    /// own.
    fn making(plan: &Plan) -> Vec<(usize, &Map)> {
        let mut layers: Vec<u32> = plan.maps.iter().chain(plan.beside.iter().map(|b| &b.1)).map(|m| m.layer).collect();
        layers.sort_unstable();
        layers.dedup();
        assert!(layers.len() == CASCADES + usize::from(plan.beside.is_some()) && layers.iter().all(|&l| l <= CASCADES as u32));
        if let Some((k, _)) = &plan.beside {
            assert!(!plan.maps[*k].draws(), "cascade {k}");
        }
        (0..CASCADES)
            .map(|k| (k, plan.drawing(k)))
            .filter(|(_, m)| m.share.is_some())
            .collect()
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
            let making = making(&plan);
            assert!(making.len() <= 1, "frame {frame}");
            for (k, m) in making {
                made[k] += u32::from(m.anew);
            }
            for (k, m) in plan.maps.iter().enumerate() {
                let from = Vec3::new(m.eye[0], m.eye[1], m.eye[2]);
                assert!(from.distance(at) < DRIFT, "frame {frame}, cascade {k}");
            }
        }
        // (30 m: each some four to eight times)
        assert!(made.iter().all(|&n| (4..=10).contains(&n)), "{made:?}");
    }

    /// A caster the rule of a layer takes is within the depths of the
    /// cascade's tile wherever the view looks while the layer stands: the
    /// tile's depths follow the cascade's centre, which a turn of the view
    /// takes to the other side of the eye.
    #[test]
    fn a_kept_caster_is_within_the_tile_s_depths_wherever_the_view_looks() {
        let changes = StillChanges::default();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        let i = inputs(eye, &changes, Instant::now());
        for (k, first) in i.fits.iter().enumerate() {
            let h = fresh(first, &i);
            let rule = map_of(&h, first, SIDE, h.window, 0).rule;
            let ahead = first.center.distance(eye);
            for toward in [-1.0f32, 1.0] {
                // at the far end of what the rule takes along the light
                let radius = 1.0;
                let caster = eye + light() * (toward * (rule[2] - radius - 0.01));
                assert!((caster - eye).dot(light()).abs() + radius <= rule[2]);
                for way in [Vec3::X, -Vec3::X, light(), -light(), Vec3::Y] {
                    let fit = Fit {
                        center: eye + way * ahead,
                        radius: first.radius,
                    };
                    assert!(gone(&h, &fit, &i).is_some());
                    let window = window_of(&h.sun, h.anchor, fit.center, h.radius, SIDE);
                    let m = map_of(&h, &fit, SIDE, window, 0);
                    for end in [-radius, radius] {
                        let z = m.vp.project_point3(caster + light() * end).z;
                        assert!(
                            (0.0..=1.0).contains(&z),
                            "cascade {k}, caster {toward} along the light, the view {way}: depth {z}"
                        );
                        let z = m.layer_vp.project_point3(caster + light() * end).z;
                        assert!((0.0..=1.0).contains(&z), "cascade {k}: the layer's depth {z}");
                    }
                }
            }
        }
    }

    /// The self-check names the frames whose strips uncovered a texel: the
    /// ones whose strip held that place of the world.
    #[test]
    fn the_check_names_the_frames_that_uncovered_a_texel() {
        const N: u32 = 32;
        let mut seed = 7u32;
        let mut next = move |most: i64| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            i64::from(seed >> 16) % (2 * most + 1) - most
        };
        for _ in 0..40 {
            // (the last frame first, as the trail)
            let mut windows = vec![[next(40), next(40)]];
            for _ in 0..6 {
                let was = windows[windows.len() - 1];
                windows.push([was[0] - next(2), was[1] - next(2)]);
            }
            let step = |window| Step {
                frame: 0,
                window,
                told: 0,
                settled: 0,
                unsettled: 0,
            };
            let at = windows[0];
            let w = Watched {
                vp: Mat4::IDENTITY,
                frames: 0,
                told: Vec::new(),
                window: at,
                trail: windows.iter().copied().map(step).collect(),
                frame: 0,
                near: ([0.0; 4], [0.0; 4], Vec3::Y),
                unsettled: Vec::new(),
            };
            for y in 0..N {
                for x in 0..N {
                    let world = [i64::from(x) - at[0], i64::from(y) + at[1]];
                    let mut expected = Vec::new();
                    for (before, pair) in windows.windows(2).enumerate() {
                        let (is, was) = (pair[0], pair[1]);
                        let held = strips(was, is, N).expect("a small step").iter().any(|r| {
                            let (tx, ty) = (world[0] + is[0], world[1] - is[1]);
                            tx >= i64::from(r.x0) && tx < i64::from(r.x1) && ty >= i64::from(r.y0) && ty < i64::from(r.y1)
                        });
                        if held {
                            expected.push(before);
                        }
                    }
                    let found = Rect {
                        x0: x,
                        y0: y,
                        x1: x + 1,
                        y1: y + 1,
                    };
                    let named: Vec<usize> = uncovered(&w, &found, N).iter().map(|u| u.0).collect();
                    assert_eq!(named, expected, "texel {x} {y}, windows {windows:?}");
                }
            }
        }
    }

    /// Whatever the eye, the view and the casters do, every texel of a
    /// cascade's tile is its layer's texel of that place of the world, but
    /// for the holes the frame declares: the layers are followed here
    /// texel by texel, as the frames' maps say to draw them.
    #[test]
    fn a_serving_layer_holds_the_world_under_its_tile() {
        const N: u32 = 64;
        let n = N as usize;
        let within = |r: &Rect, x: u32, y: u32| x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1;
        // what a frame's map draws into its layer, whose texels hold the
        // place of the world drawn there
        let draw = |layer: &mut Vec<Option<[i64; 2]>>, m: &Map, window: [i64; 2], what: &str| {
            assert_eq!(m.shift, shift_of(window, N), "{what}");
            if m.anew {
                layer.fill(None);
            }
            let parts = m.again.parts(N);
            for y in 0..N {
                for x in 0..N {
                    let at = ((y + N - m.shift[1]) % N) as usize * n + ((x + N - m.shift[0]) % N) as usize;
                    let world = [i64::from(x) - window[0], i64::from(y) + window[1]];
                    if parts.iter().any(|r| within(r, x, y)) {
                        layer[at] = Some(world);
                    } else if m.share.is_some() {
                        // (a share is added to what the layer holds there)
                        match layer[at] {
                            None => layer[at] = Some(world),
                            Some(held) => assert_eq!(held, world, "{what}: a share over another place, texel {x} {y}"),
                        }
                    }
                }
            }
        };
        for (run, (check, ways)) in [(false, false), (true, false), (true, true), (false, false), (true, true)]
            .into_iter()
            .enumerate()
        {
            let mut seed = 0x9E37_79B9u32.wrapping_mul(run as u32 + 1);
            let mut rand = move || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / 16_777_216.0
            };
            let mut sun = HeldSun::default();
            let mut layers = vec![vec![None; n * n]; CASCADES + 1];
            let t0 = Instant::now();
            let (mut eye, mut turn) = (Vec3::new(120.0, 80.0, 25.0), 0.0f32);
            // frames kept, with a layer made beside, with holes, with parts
            // and with a whole layer drawn again
            let mut seen = [0u32; 5];
            // (a camera that goes round, stops, and goes on faster)
            for frame in 0..3000u32 {
                let pace = match frame / 300 % 4 {
                    0 => 0.02,
                    1 => 0.0,
                    2 => 0.2,
                    _ => 1.0,
                };
                turn += pace * 0.05 * (0.5 + rand());
                eye += Vec3::new(rand() - 0.5, rand() - 0.5, 0.1 * (rand() - 0.5)) * pace;
                let ahead = Vec3::new(turn.cos(), turn.sin(), 0.0);
                let mut changes = StillChanges::default();
                if rand() < 0.15 {
                    let at = eye + Vec3::new(rand() - 0.5, rand() - 0.5, 0.0) * 80.0;
                    let sphere = [at.x, at.y, at.z, 0.5 + 4.0 * rand()];
                    changes.bounds.push(sphere);
                    if rand() < 0.5 {
                        changes.changed.push(sphere);
                    }
                }
                let mut i = inputs(eye, &changes, t0 + Duration::from_millis(16 * u64::from(frame)));
                i.side = N;
                i.check = check;
                i.ways = ways;
                i.fits = [(8.0, 6.0), (30.0, 25.0), (70.0, 60.0)].map(|(far, radius)| Fit {
                    center: eye + ahead * far,
                    radius,
                });
                let Some(plan) = sun.plan(&i) else { continue };
                let any = |of: &dyn Fn(&Map) -> bool| u32::from(plan.maps.iter().any(of));
                seen[0] += 1;
                seen[1] += u32::from(plan.beside.is_some());
                seen[2] += any(&|m| !m.holes.is_empty());
                seen[3] += any(&|m| matches!(m.again, Again::Parts(_)));
                seen[4] += any(&|m| m.again == Again::Whole);
                if let Some((k, m)) = &plan.beside {
                    let window = sun.beside.as_ref().expect("made beside").held.window;
                    draw(
                        &mut layers[m.layer as usize],
                        m,
                        window,
                        &format!("run {run} frame {frame} beside {k}"),
                    );
                }
                for (k, m) in plan.maps.iter().enumerate() {
                    let window = sun.held[k].expect("held").window;
                    let what = format!("run {run} frame {frame} cascade {k}");
                    draw(&mut layers[m.layer as usize], m, window, &what);
                    let layer = &layers[m.layer as usize];
                    for y in 0..N {
                        for x in 0..N {
                            if m.holes.iter().any(|r| within(r, x, y)) {
                                continue;
                            }
                            let at = ((y + N - m.shift[1]) % N) as usize * n + ((x + N - m.shift[0]) % N) as usize;
                            let world = [i64::from(x) - window[0], i64::from(y) + window[1]];
                            assert_eq!(layer[at], Some(world), "{what}: texel {x} {y} ({:?})", m.again);
                        }
                    }
                }
            }
            assert!(seen[0] > 1500 && seen[3] > 300, "run {run}: {seen:?}");
            assert!(check || (seen[1] > 20 && seen[2] > 5), "run {run}: {seen:?}");
            assert!(!check || seen[4] > 100, "run {run}: {seen:?}");
        }
    }

    /// `AURORA_KEPT_SUN=check`: a comparison carries what its layer went
    /// through, and the part of the tile no strip was drawn again in is
    /// what the tile held at every frame since.
    #[test]
    fn a_comparison_tells_what_its_layer_went_through() {
        let mut sun = HeldSun::default();
        let changes = StillChanges::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        let checked = |at: Vec3, ms: u64| Inputs {
            check: true,
            ..inputs(at, &changes, t0 + Duration::from_millis(ms))
        };
        for _ in 0..SHARES {
            sun.plan(&checked(eye, 0)).expect("kept");
        }
        let first = sun.plan(&checked(eye, 16)).expect("kept").maps[0].clone();
        // the eye goes a little one way and comes back: the finest tile
        // slides over its layer and back
        let mut found = None;
        for frame in 2..40u64 {
            let back = frame.min(20) as f32 - frame.saturating_sub(20) as f32;
            let plan = sun.plan(&checked(eye + Vec3::Y * (0.01 * back), 16 * frame)).expect("kept");
            if let Some(h) = plan.maps[0].history {
                found = Some((h, plan.maps[0].shift));
                break;
            }
        }
        let (h, shift) = found.expect("the finest layer is compared within a quarter second");
        assert_eq!(h.way, Way::Place);
        assert!(h.strips > 0 && h.age >= CHECK_AGE, "{h:?}");
        assert!(h.whole_way.is_none() && h.side == SIDE);
        // a texel of the tile in it was one of the tile's at the first
        // frame too, and the tile has one that was not
        let n = SIDE as i32;
        let [x0, y0, x1, y1] = h.first;
        assert!(0 <= x0 && x0 < x1 && x1 <= n && 0 <= y0 && y0 < y1 && y1 <= n, "{h:?}");
        assert!((x1 - x0) * (y1 - y0) < n * n, "{h:?}");
        let layer = |x: i32, shift: [u32; 2]| (x + n - shift[0] as i32).rem_euclid(n);
        let was: Vec<i32> = (0..n).map(|x| layer(x, first.shift)).collect();
        for x in x0..x1 {
            let at = layer(x, shift);
            let then = was.iter().position(|&l| l == at).expect("a column of the layer") as i32;
            assert_eq!(then - x, first.shift[0] as i32 - shift[0] as i32, "column {x}");
        }
    }

    /// `AURORA_KEPT_SUN=check-ways`: for a while the layers that can wait
    /// are made whole in one frame, then beside the one that serves again.
    #[test]
    fn the_two_ways_take_turns() {
        let mut sun = HeldSun::default();
        let changes = StillChanges::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        let ways = |at: Vec3, ms: u64| Inputs {
            ways: true,
            ..inputs(at, &changes, t0 + Duration::from_millis(ms))
        };
        for _ in 0..SHARES {
            sun.plan(&ways(eye, 0)).expect("kept");
        }
        let (mut beside, mut whole) = ([0u32; 2], [0u32; 2]);
        // three metres a second for forty seconds
        for frame in 1..2400u64 {
            let plan = sun.plan(&ways(eye + Vec3::Y * (frame as f32 * 0.05), 16 * frame)).expect("kept");
            let turn = usize::from(16 * frame / 1000 / WAYS.as_secs() % 2 == 1);
            beside[turn] += u32::from(plan.beside.as_ref().is_some_and(|b| b.1.anew));
            for m in &plan.maps {
                let at_once = m.again == Again::Whole && m.share.is_none();
                whole[turn] += u32::from(at_once);
                assert!(!at_once || m.made == SHARES, "frame {frame}");
            }
        }
        assert!(beside[0] > 8 && whole[0] == 0, "{beside:?} {whole:?}");
        assert!(whole[1] > 8 && beside[1] == 0, "{beside:?} {whole:?}");
    }

    /// A layer is made a share of its casters a frame, over all of its tile
    /// wherever that goes meanwhile, and the culling is told which shares
    /// it holds.
    #[test]
    fn a_layer_is_made_a_share_a_frame() {
        let mut sun = HeldSun::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        // (casters that change at every frame, and the eye on its way: parts
        // to draw again all the while)
        let spheres: Vec<[f32; 4]> = (0..12).map(|n| [110.0 + n as f32 * 2.0, 76.0 + n as f32, 24.0, 0.5]).collect();
        let told = StillChanges {
            lost: 0,
            bounds: spheres.clone(),
            changed: spheres,
        };
        for frame in 0..SHARES + 2 {
            let at = eye + Vec3::new(0.3, 0.2, 0.1) * frame as f32;
            let plan = sun
                .plan(&inputs(at, &told, t0 + Duration::from_millis(16 * u64::from(frame))))
                .expect("kept");
            for (k, m) in plan.maps.iter().enumerate() {
                let what = format!("frame {frame}, cascade {k}");
                assert_eq!(m.anew, frame == 0, "{what}");
                assert_eq!(m.share, (frame < SHARES).then_some(frame), "{what}");
                assert_eq!(m.made, (frame + 1).min(SHARES), "{what}");
                assert_eq!(
                    m.making(),
                    [if frame < SHARES { frame } else { u32::MAX }, SHARES, m.made, 0],
                    "{what}"
                );
                assert!(m.aged.is_none() && m.draws(), "{what}");
                // the first share covers the tile, whatever was to draw
                // again there; the others are drawn with the parts
                assert_eq!(m.again == Again::Nothing, frame == 0, "{what}: {:?}", m.again);
                if frame < SHARES {
                    assert_eq!(m.drawn(SIDE), Some(Rect::whole(SIDE)), "{what}");
                }
            }
        }
    }

    /// `AURORA_KEPT_SUN=part`: the layers stay at their first share.
    #[test]
    fn a_layer_left_in_part_holds_its_first_share() {
        let mut sun = HeldSun::default();
        let changes = StillChanges::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        // six seconds: past the age of a layer
        for frame in 0..375u64 {
            let mut i = inputs(eye, &changes, t0 + Duration::from_millis(16 * frame));
            i.part = true;
            let plan = sun.plan(&i).expect("kept");
            for (k, m) in plan.maps.iter().enumerate() {
                assert_eq!(
                    (m.anew, m.share, m.made),
                    (frame == 0, (frame == 0).then_some(0), 1),
                    "frame {frame}, cascade {k}"
                );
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
                    // (made a share a frame, then nothing to draw again)
                    (Some(plan), Some(since)) => {
                        let making = frame < since + u64::from(SHARES);
                        assert!(
                            plan.maps
                                .iter()
                                .all(|m| !m.anew && making == m.draws() && m.again == Again::Nothing),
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
            for (k, map) in plan.maps.iter().enumerate() {
                // (a layer never serves further from the light than it may)
                assert!(turn(map.light, i.light) <= LIGHT_TURN, "frame {frame} cascade {k}");
            }
            let making = making(&plan);
            assert!(making.len() <= 1, "frame {frame}: {} layers being made", making.len());
            for (k, map) in making {
                // (beside the one that serves: it could wait)
                assert!(plan.beside.is_some(), "frame {frame} cascade {k}");
                made[k] += usize::from(map.anew);
            }
        }
        // (each layer left its light's direction before the next one did:
        // the finest some twenty-five times, the coarsest some sixteen)
        assert!(made[0] > made[1] && made[1] > made[2], "{made:?}");
        assert!((12..40).contains(&made[2]), "{made:?}");
    }

    #[test]
    fn an_old_layer_is_made_again_as_it_stands_a_share_a_frame() {
        let mut sun = HeldSun::default();
        let changes = StillChanges::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        let first = make(&mut sun, eye, &changes, t0);
        let mut again = [0u32; CASCADES];
        let mut shares: [Vec<u32>; CASCADES] = Default::default();
        // the eye goes a little, then stays: ten seconds
        for frame in 1..600u64 {
            let at = eye + Vec3::Y * (frame.min(30) as f32 * 0.1);
            let plan = sun
                .plan(&inputs(at, &changes, t0 + Duration::from_millis(16 * frame)))
                .expect("kept");
            for (k, m) in plan.maps.iter().chain(plan.beside.iter().map(|b| &b.1)).enumerate() {
                let what = format!("frame {frame}, map {k}");
                // the same casters at the same texels: where it was made
                let of = plan.beside.as_ref().map_or(k, |b| if k == CASCADES { b.0 } else { k });
                assert_eq!((m.eye, m.rule), (first.maps[of].eye, first.maps[of].rule), "{what}");
                assert!(m.aged.is_none() && m.again != Again::Whole, "{what}");
            }
            let making = making(&plan);
            assert!(making.len() <= 1, "frame {frame}: {} layers being made", making.len());
            for (k, m) in making {
                // beside the one that serves, which shows what it held
                assert!(plan.beside.is_some() && plan.maps[k].holes.is_empty(), "frame {frame}, cascade {k}");
                assert_eq!(m.anew, m.share == Some(0), "frame {frame}, cascade {k}");
                again[k] += u32::from(m.anew);
                shares[k].extend(m.share);
            }
        }
        // twice each, every share of it each time
        assert_eq!(again, [2; CASCADES]);
        let twice: Vec<u32> = (0..2 * SHARES).map(|n| n % SHARES).collect();
        assert_eq!(shares, [twice.clone(), twice.clone(), twice]);
    }

    /// A layer that can wait is made beside the one that serves, a share a
    /// frame. That one serves as it stands meanwhile, but for what it was
    /// to draw again, and gives its place once the other holds every share:
    /// what changed and what its window left since are then drawn again.
    #[test]
    fn a_layer_is_made_beside_the_one_that_serves() {
        let mut sun = HeldSun::default();
        let quiet = StillChanges::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        let first = make(&mut sun, eye, &quiet, t0);
        let eye_at = |frame: u64| eye + Vec3::Y * (frame as f32 * 0.1);
        let mut step = |frame: u64, changes: &StillChanges| {
            sun.plan(&inputs(eye_at(frame), changes, t0 + Duration::from_millis(16 * frame)))
                .expect("kept")
        };
        // the eye goes until the finest layer is far enough gone
        let mut frame = u64::from(SHARES);
        let mut plan = loop {
            frame += 1;
            let plan = step(frame, &quiet);
            if plan.beside.is_some() {
                break plan;
            }
            assert!(frame < 80 && making(&plan).is_empty(), "frame {frame}");
        };
        let began = frame;
        let (spare, shift) = plan.beside.as_ref().map(|b| (b.1.layer, b.1.shift)).expect("beside");
        let serving = plan.maps[0].layer;
        // a caster changes while it is made
        let sphere = [eye.x + 8.5, eye_at(began).y + 0.3, eye.z, 0.5];
        let told = StillChanges {
            lost: 0,
            bounds: vec![sphere],
            changed: Vec::new(),
        };
        let covers = |parts: &[Rect], vp: &Mat4| {
            let want = rect_of(vp, SIDE, sphere).expect("on the tile");
            parts
                .iter()
                .any(|p| p.x0 <= want.x0 && p.y0 <= want.y0 && p.x1 >= want.x1 && p.y1 >= want.y1)
        };
        let mut area = 0;
        for n in 0..SHARES {
            let what = format!("share {n}");
            let (of, made) = plan.beside.as_ref().expect("being made");
            assert_eq!(
                (*of, made.share, made.anew, made.made, made.layer, made.shift),
                (0, Some(n), n == 0, n + 1, spare, shift),
                "{what}"
            );
            assert!(made.again == Again::Nothing && made.holes.is_empty(), "{what}");
            assert_eq!(plan.making(0), [n, SHARES, SHARES, 1], "{what}");
            assert_eq!(making(&plan).len(), 1, "{what}");
            // the one that serves: as it was made, nothing drawn into it
            let m = &plan.maps[0];
            assert_eq!((m.eye, m.layer, m.made), (first.maps[0].eye, serving, SHARES), "{what}");
            // what it no longer holds: where the eye went since, and the
            // caster that changed
            let now: u64 = m.holes.iter().map(Rect::area).sum();
            assert!(now >= area, "{what}: {now} after {area}");
            area = now;
            assert!(n == 0 || covers(&m.holes, &m.vp), "{what}: {:?}", m.holes);
            assert!(plan.maps[1].holes.is_empty() && plan.maps[2].holes.is_empty(), "{what}");
            frame += 1;
            plan = step(frame, if n == 0 { &told } else { &quiet });
        }
        assert!(area > 0);
        // it serves: the layer that was spare, with what changed meanwhile
        // and what its window left drawn again
        assert!(plan.beside.is_none() && making(&plan).is_empty());
        let m = &plan.maps[0];
        assert_eq!((m.layer, m.made, m.share, m.anew), (spare, SHARES, None, false));
        assert!(m.holes.is_empty());
        assert_eq!(plan.making(0), [u32::MAX, SHARES, SHARES, 0]);
        assert!(Vec3::new(m.eye[0], m.eye[1], m.eye[2]).distance(eye_at(began)) < 1e-3);
        let Again::Parts(parts) = &m.again else {
            panic!("{:?}", m.again);
        };
        assert!(parts.len() >= 2 && covers(parts, &m.vp), "{parts:?}");
    }

    /// At a low frame rate a layer may leave its light's direction before
    /// the one made beside it holds every share: that one takes its place
    /// as far as it is made, and nothing rests.
    #[test]
    fn a_layer_made_too_slowly_takes_its_place_as_it_is() {
        for millis in [33u64, 50, 100] {
            let mut sun = HeldSun::default();
            let changes = StillChanges::default();
            let t0 = Instant::now();
            let eye = Vec3::new(120.0, 80.0, 25.0);
            make(&mut sun, eye, &changes, t0);
            let mut early = 0;
            // a day of four hours, for twenty seconds
            for frame in 1..20_000 / millis {
                let mut i = inputs(eye, &changes, t0 + Duration::from_millis(millis * frame));
                let swing = (millis * frame) as f32 * 0.001 * 4.4e-4;
                i.light = (light() + Vec3::X * swing).normalize();
                let plan = sun.plan(&i).unwrap_or_else(|| panic!("{millis} ms: rests at frame {frame}"));
                for (k, map) in plan.maps.iter().enumerate() {
                    assert!(turn(map.light, i.light) <= LIGHT_TURN, "{millis} ms, frame {frame}, cascade {k}");
                    // (the shares it lacks, in place)
                    early += u32::from(!map.anew && map.share.is_some());
                }
                making(&plan);
            }
            assert!(millis < 50 || early > 0, "{millis} ms: the case tells nothing");
        }
    }

    /// A layer made beside one that no longer stands is made in place.
    #[test]
    fn a_layer_whose_cascade_jumps_is_made_in_place() {
        let mut sun = HeldSun::default();
        let changes = StillChanges::default();
        let t0 = Instant::now();
        let eye = Vec3::new(120.0, 80.0, 25.0);
        make(&mut sun, eye, &changes, t0);
        let mut step = |frame: u64, eye: Vec3| {
            sun.plan(&inputs(eye, &changes, t0 + Duration::from_millis(16 * frame)))
                .expect("kept")
        };
        // (made again for its age: four seconds)
        let mut frame = u64::from(SHARES);
        while step(frame, eye).beside.is_none() {
            frame += 1;
            assert!(frame < 300);
        }
        let plan = step(frame + 1, eye + Vec3::X * 500.0);
        assert!(plan.beside.is_none());
        for (k, m) in plan.maps.iter().enumerate() {
            assert!(m.anew && m.share == Some(0) && m.holes.is_empty(), "cascade {k}");
        }
    }

    /// A part the serving layer no longer holds follows the world as its
    /// window moves, and is gone once off the tile.
    #[test]
    fn a_part_a_layer_no_longer_holds_follows_the_world() {
        let sun = Sun::new(light());
        let fit = fits(Vec3::new(120.0, 80.0, 25.0))[1];
        let anchor = anchor_of(&fit);
        let from = window_of(&sun, anchor, fit.center, fit.radius, SIDE);
        let depth = depth_of(&sun, anchor, fit.center);
        let p = fit.center + Vec3::new(3.0, -2.0, 1.0);
        let at = |window: [i64; 2]| {
            let (x, y, _) = texel(&matrix(&sun, anchor, fit.radius, SIDE, window, depth), p);
            let (x, y) = (x.floor() as u32, y.floor() as u32);
            Rect {
                x0: x,
                y0: y,
                x1: x + 1,
                y1: y + 1,
            }
        };
        let hole = hole_of(at(from), from);
        for (dx, dy) in [(0, 0), (5, 0), (0, -7), (-11, 4), (40, -40)] {
            let window = [from[0] + dx, from[1] + dy];
            assert_eq!(part_of(hole, window, SIDE), Some(at(window)), "{dx}, {dy}");
        }
        assert_eq!(part_of(hole, [from[0] + 2 * i64::from(SIDE), from[1]], SIDE), None);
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
                assert!(!m.anew && m.share.is_none() && m.made == SHARES, "frame {frame}, cascade {k}");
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
        let few = gather(vec![strip], (0..5).map(small).collect(), SIDE).expect("parts");
        assert_eq!(few.len(), 6);
        let many = gather(vec![strip], (0..20).map(small).collect(), SIDE).expect("parts");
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
        assert_eq!(gather(vec![wide], Vec::new(), SIDE), None);
    }
}
