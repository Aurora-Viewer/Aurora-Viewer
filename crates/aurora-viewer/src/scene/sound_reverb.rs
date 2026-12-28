//! The reverberation of the surroundings: a small room, a large hall and
//! the open air sound different. Aurora's own (Preferences › Sound,
//! "Reverb from the surroundings", off by default): the Legacy Viewer plays
//! every world sound dry, which the switch turned off keeps.
//!
//! A few times a second, [`RAYS`] rays leave the listener (the camera, as
//! for the panning) in directions spread evenly over the sphere (a
//! Fibonacci lattice), up to [`RANGE`]; the lattice turns about the
//! vertical by a golden angle at each measure, so that over a few measures
//! the rays find a doorway or a window between their directions. Each ray
//! stops at the nearest drawn surface of an object that shapes a room (a
//! wall, a floor, a ceiling, a door, a log: [`PANEL_AREA`],
//! [`PANEL_LENGTH`]), at the terrain or at
//! the water; the furniture it meets first (smaller objects) is noted but
//! does not stop it. From the hits:
//! - the room's scale, the median distance of the hits at or above the
//!   horizon; a ray that goes on much farther than that ([`OUTSIDE_RATIO`])
//!   left through an opening and counts as escaped: what it met is outside;
//! - the enclosure: walls round about (the share of the rays near the
//!   horizon that stayed in) times a roof (the share of the rays above
//!   that did), a roof alone counting little ([`ROOF_FLOOR`]): an awning or
//!   a porch is almost dry, a courtyard rings a little, a closed room fully;
//! - the openness (the share of every ray that escaped), the clutter (the
//!   share that met furniture first) and the mean distance of the hits.
//!
//! The estimate glides over about a second ([`SMOOTHING_SECS`]), so that
//! walking through a door changes the reverb gradually; a teleport takes
//! the new place at once.
//!
//! The parameters follow Sabine's law: the mean free path is about
//! [`PATH_PER_MEAN`] times the mean distance, at the size the room is heard
//! ([`BUILD_SCALE`]), the decay time 0.161 V / (S a) = 0.04 path / a, with
//! bare walls absorbing [`WALL_ABSORPTION`], furniture more
//! ([`CLUTTER_ABSORPTION`]) and every ray that escaped counting as an open
//! window. The level sent to the reverb rises with the enclosure (the open
//! air: none), the pre-delay is the time sound takes to reach the walls,
//! and larger rooms damp the highs more (the air). The mixer glides to them
//! (`aurora_audio`, `reverb.rs`).
//!
//! Each world sound playing at a place sends more of itself to the reverb
//! the farther it is (the direct sound falls with the distance, the
//! reverberation of a room much less): the square root of its distance,
//! from 1 m, at most [`SEND_MAX`]. Sounds at the listener (HUD sounds) stay
//! dry, as do interface sounds, voice chat, music and media.
//!
//! What reflects: the faces the scene draws of objects that are neither
//! avatars, nor worn, nor rigged, nor trees or grass (the occlusion's rule,
//! `Scene::sound_surface`), at least [`MIN_RADIUS`] across. The main thread
//! only gathers: one pass over the pick index for the objects in range
//! (`PickIndex::sphere_candidates`), the [`MAX_SURFACES`] that look largest
//! from the listener kept, their transforms and shared geometry, and the
//! terrain and water along the rays. A background job finds the nearest hit
//! of each ray (large mesh faces through their hierarchies, `Accel::nearest`).

use super::sound_occlusion::Surface;
use super::*;
use aurora_audio::ReverbParams;
use crossbeam_channel::{Receiver, Sender};
use std::sync::OnceLock;
use std::time::Duration;

/// Time between two measures.
const PERIOD: Duration = Duration::from_millis(300);
/// Rays per measure, and how far they look (m).
pub const RAYS: usize = 48;
pub const RANGE: f32 = 40.0;
/// Objects smaller than this (radius, m) are left out.
const MIN_RADIUS: f32 = 0.5;
/// An object whose largest side is at least this (m²) shapes a room (a
/// wall, a floor, a door: 1 x 2.2 m), or that is at least this long (m: a
/// log, a plank, a beam of a wall built of many); a smaller one is
/// furniture, which absorbs and scatters the sound but does not enclose (a
/// sofa, a table, a lamp, a chair).
const PANEL_AREA: f32 = 2.0;
const PANEL_LENGTH: f32 = 3.0;
/// A ray that goes this many times farther than the room's scale, and at
/// least [`OUTSIDE_MIN`] m, left the room through an opening. The scale of
/// the walls and that of the roof are taken apart (each the median of the
/// hits of its rays, when [`SCALE_HITS`] or more): a wide room with a low
/// ceiling (a club, a store) keeps its far walls.
const OUTSIDE_RATIO: f32 = 3.0;
const OUTSIDE_MIN: f32 = 8.0;
const SCALE_HITS: usize = 3;
/// Rays at or above this (the sine) look for a roof, those between the
/// horizon and it for walls.
const WALL_TOP: f32 = 0.25;
/// The enclosure of walls all round with no roof (a courtyard).
const ROOF_FLOOR: f32 = 0.4;
/// Objects tested at most per measure: those that look largest.
const MAX_SURFACES: usize = 160;
/// Rays this far below the horizon (the sine) or lower are not counted in
/// the enclosure: they meet the floor or the ground.
const HORIZON: f32 = -0.1;
/// Hits nearer than this (m) leave the room's size out when enough others
/// are farther: the wall a camera rests against.
const NEAR: f32 = 0.75;
/// Time constant of the estimate's glide (s).
const SMOOTHING_SECS: f32 = 1.2;
/// A listener this far from the last measure, or measured this long ago,
/// takes the new estimate at once.
const JUMP: f32 = 30.0;
const STALE: Duration = Duration::from_secs(5);
/// Mean free path over the mean distance of the hits (a room seen from
/// inside: 1.2 for a small one, 1.4 for a hall).
const PATH_PER_MEAN: f32 = 1.3;
/// Builds in Second Life are made about a quarter larger than the rooms
/// they stand for (avatars are tall, the camera needs the room): a room is
/// heard at the size it stands for.
const BUILD_SCALE: f32 = 1.25;
/// Sabine's 0.161 V / (S a), with V / S = path / 4.
const SABINE: f32 = 0.161 / 4.0;
/// Absorption of bare walls (plaster, wood), and what furniture adds when
/// every ray meets some first (a furnished room: half that).
const WALL_ABSORPTION: f32 = 0.22;
const CLUTTER_ABSORPTION: f32 = 0.5;
/// Enclosure at which the reverb starts, and at which it is full.
const ENCLOSURE_FROM: f32 = 0.25;
const ENCLOSURE_FULL: f32 = 0.95;
/// The golden angle (radians): the lattice's turn at each measure.
const GOLDEN: f32 = 2.399_963;
/// The damping (decay of the highs over that of the lows) of a small room
/// and of a hall, and their paths (m).
const DAMPING_SMALL: (f32, f32) = (3.0, 0.75);
const DAMPING_LARGE: (f32, f32) = (25.0, 0.45);
/// Shortest and longest pre-delay (s).
const PREDELAY: (f32, f32) = (0.002, 0.05);
const SOUND_SPEED: f32 = 343.0;
/// Largest distance factor of a sound's send (reached at 4 m).
pub const SEND_MAX: f32 = 2.0;
/// A sound's send goes to the mixer again when it moved this much.
const SEND_STEP: f32 = 0.05;
/// The parameters go to the mixer again when one moved this much
/// (relative), the level this much.
const PARAM_STEP: f32 = 0.02;
const LEVEL_STEP: f32 = 0.01;
/// The log line: when the level moved this much or the decay this much
/// (relative), at most this often.
const LOG_LEVEL_STEP: f32 = 0.05;
const LOG_DECAY_STEP: f32 = 0.08;
const LOG_EVERY: Duration = Duration::from_millis(500);
/// The profile's summary line (AURORA_PROFILE).
const SUMMARY_EVERY: Duration = Duration::from_secs(10);
/// Samples of the terrain along a ray near the horizon, and refinements of
/// a ray going down.
const MARCH_STEPS: usize = 10;
const BISECTIONS: usize = 4;
const DOWN_STEPS: usize = 3;
/// Rays below this (the sine) find the ground from the height under the
/// listener; above, they march; above `MARCH_TOP`, a hill would have to be
/// a cliff.
const STEEP: f32 = -0.25;
const MARCH_TOP: f32 = 0.3;

/// `AURORA_SOUND_REVERB=0|1`: the setting overridden for this launch (A/B
/// measures), never saved.
pub fn forced() -> Option<bool> {
    static FORCED: OnceLock<Option<bool>> = OnceLock::new();
    *FORCED.get_or_init(|| match std::env::var("AURORA_SOUND_REVERB").as_deref() {
        Ok("0") => Some(false),
        Ok("1") => Some(true),
        _ => None,
    })
}

/// The rays' directions: a Fibonacci lattice, evenly spread, the first
/// pointing up.
pub fn directions() -> &'static [Vec3; RAYS] {
    static DIRS: OnceLock<[Vec3; RAYS]> = OnceLock::new();
    DIRS.get_or_init(|| {
        let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
        std::array::from_fn(|i| {
            let z = 1.0 - (2 * i + 1) as f32 / RAYS as f32;
            let r = (1.0 - z * z).max(0.0).sqrt();
            let a = golden * i as f32;
            Vec3::new(r * a.cos(), r * a.sin(), z)
        })
    })
}

/// The rays' directions turned by `turn` (radians) about the vertical.
pub fn turned(turn: f32) -> [Vec3; RAYS] {
    let q = Quat::from_rotation_z(turn);
    directions().map(|d| q * d)
}

/// How much more of a sound `distance` metres away goes to the reverb.
pub fn send_factor(distance: f32) -> f32 {
    if distance.is_finite() {
        distance.max(1.0).sqrt().min(SEND_MAX)
    } else {
        SEND_MAX
    }
}

/// An object that may reflect some of the rays.
struct Reflector {
    surface: Surface,
    /// Its bounding sphere in render space.
    center: Vec3,
    radius: f32,
    /// It shapes a room ([`PANEL_AREA`], [`PANEL_LENGTH`]); else it is
    /// furniture.
    panel: bool,
}

impl Reflector {
    fn new(surface: Surface, center: Vec3, radius: f32) -> Reflector {
        let [_, mid, long] = sides(&surface);
        let panel = mid * long >= PANEL_AREA || long >= PANEL_LENGTH;
        Reflector {
            surface,
            center,
            radius,
            panel,
        }
    }
}

/// The sides of `s`'s bounding box (m), as drawn, shortest first.
fn sides(s: &Surface) -> [f32; 3] {
    let model = s.inv.inverse();
    let size = s.geom.max - s.geom.min;
    let mut sides = [
        model.x_axis.truncate().length() * size.x,
        model.y_axis.truncate().length() * size.y,
        model.z_axis.truncate().length() * size.z,
    ]
    .map(|v| if v.is_finite() { v } else { 0.0 });
    sides.sort_by(f32::total_cmp);
    sides
}

/// What one ray met.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Hit {
    /// The distance of the nearest thing it met, furniture included.
    pub any: Option<f32>,
    /// The distance of the nearest surface that shapes a room (or the
    /// terrain, the water).
    pub room: Option<f32>,
}

/// What the job needs, gathered by the main thread.
struct Request {
    from: Vec3,
    /// The rays' directions for this measure ([`turned`]).
    dirs: [Vec3; RAYS],
    /// Distance of the terrain or the water along each ray, if in range.
    ground: [Option<f32>; RAYS],
    reflectors: Vec<Reflector>,
    /// While it rains: the rain's rays (`rain_rays`), with the distance of
    /// the terrain or the water along each.
    rain: Option<(Vec<Vec3>, Vec<Option<f32>>)>,
}

/// The rain's rays: a ring around the listener of [`RAIN_AZIMUTHS`]
/// directions at a few heights (sound reaches the ear from about the
/// horizon), turned by `turn` (radians: a little more each measure, so that
/// over a few of them the ring sees between its own rays: a doorway).
const RAIN_AZIMUTHS: usize = 24;
const RAIN_HEIGHTS: [f32; 3] = [-0.15, 0.1, 0.4];
/// Where along a rain ray the rain is looked for (m), and how much each
/// counts (nearer rain is louder).
const RAIN_SAMPLES: [f32; 5] = [1.5, 4.0, 8.0, 15.0, 25.0];

fn rain_rays(turn: f32) -> Vec<Vec3> {
    let mut dirs = Vec::with_capacity(RAIN_AZIMUTHS * RAIN_HEIGHTS.len());
    for &z in &RAIN_HEIGHTS {
        let flat = (1.0 - z * z).sqrt();
        for i in 0..RAIN_AZIMUTHS {
            let a = turn + i as f32 * std::f32::consts::TAU / RAIN_AZIMUTHS as f32;
            dirs.push(Vec3::new(a.cos() * flat, a.sin() * flat, z));
        }
    }
    // and straight down: how high above what the rain lands on
    dirs.push(Vec3::NEG_Z);
    dirs
}

/// How much rain is heard from each side (east, north, west, south: 0 to
/// 1), and overall: along each rain ray, up to what it meets, the points
/// where rain falls (nothing above them: looked for from above, as the
/// rain falls, so that a one-sided awning stops it), nearer ones counting
/// more. From a doorway the street's rain comes from the door; under an
/// awning, from all round its edge; in a closed room, from nowhere.
fn rain_exposure(request: &Request) -> Option<([f32; 4], f32, f32)> {
    let (dirs, ground) = request.rain.as_ref()?;
    let sides = [glam::Vec2::X, glam::Vec2::Y, glam::Vec2::NEG_X, glam::Vec2::NEG_Y];
    let (mut heard, mut weight) = ([0.0f32; 4], [0.0f32; 4]);
    let (mut all_heard, mut all_weight) = (0.0f32, 0.0f32);
    let mut surface = RANGE;
    for (dir, g) in dirs.iter().zip(ground) {
        let reach = ray_reach(request, *dir, g.unwrap_or(RANGE));
        surface = surface.min(reach);
        if *dir == Vec3::NEG_Z {
            continue;
        }
        let mut exposed = 0.0f32;
        let mut total = 0.0f32;
        for &d in &RAIN_SAMPLES {
            let w = 1.0 / (1.0 + d / 4.0);
            total += w;
            if d < reach - 0.3 && open_above(request, request.from + *dir * d) {
                exposed += w;
            }
        }
        let e = exposed / total;
        all_heard += e;
        all_weight += 1.0;
        let flat = dir.truncate();
        for (i, side) in sides.iter().enumerate() {
            let w = flat.dot(*side).max(0.0);
            heard[i] += e * w;
            weight[i] += w;
        }
    }
    Some((
        std::array::from_fn(|i| if weight[i] > 0.0 { heard[i] / weight[i] } else { 0.0 }),
        if all_weight > 0.0 { all_heard / all_weight } else { 0.0 },
        surface,
    ))
}

/// How far a ray from the listener goes before it meets something (`best`:
/// the terrain's or the water's distance, or the range).
fn ray_reach(request: &Request, dir: Vec3, mut best: f32) -> f32 {
    for r in &request.reflectors {
        let to = r.center - request.from;
        let along = to.dot(dir);
        let off = to.length_squared() - along * along;
        if off > r.radius * r.radius || along + r.radius < 0.0 || along - r.radius > best {
            continue;
        }
        if let Some(t) = nearest(&r.surface, request.from, dir * best) {
            best *= t;
        }
    }
    best
}

/// Nothing above `p` within the range: rain falls there (looked for from
/// above, down to it).
fn open_above(request: &Request, p: Vec3) -> bool {
    let top = p + Vec3::Z * RANGE;
    let span = Vec3::NEG_Z * RANGE;
    request.reflectors.iter().all(|r| {
        let flat = (r.center - p).truncate();
        flat.length_squared() > r.radius * r.radius || r.center.z + r.radius < p.z || nearest(&r.surface, top, span).is_none()
    })
}

/// The sky around the listener, as the rays saw it (the rain's sound,
/// `rain_sound.rs`): how open it is toward the east, north, west and south
/// (the share of the rays at or above the horizon on that side that
/// escaped), how much of the sky above (rays more than about 17 degrees
/// up) a roof within [`ROOF_RANGE`] covers, and how far that roof is (its
/// hits' mean distance), and the enclosure. An arch overhead covers a strip
/// of that sky; a ceiling, most of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
    pub open: [f32; 4],
    pub roof: f32,
    pub roof_distance: f32,
    pub enclosure: f32,
    /// How much falling rain is in sight overall (0..1, `rain_exposure`):
    /// none, only what comes through walls and roofs is heard.
    pub exposure: f32,
    /// How far the nearest thing the rain lands on is (m; the range when
    /// none is): flying high, the rain is only heard faintly, from afar.
    pub surface: f32,
}

/// A roof this close above (m) drums with the rain.
const ROOF_RANGE: f32 = 15.0;

impl Sky {
    /// Open all round, no roof.
    pub const OPEN: Sky = Sky {
        open: [1.0; 4],
        roof: 0.0,
        roof_distance: ROOF_RANGE,
        enclosure: 0.0,
        exposure: 1.0,
        surface: 0.0,
    };

    pub fn of(dirs: &[Vec3; RAYS], hits: &[Option<f32>; RAYS]) -> Sky {
        let sides = [glam::Vec2::X, glam::Vec2::Y, glam::Vec2::NEG_X, glam::Vec2::NEG_Y];
        let (mut open, mut count) = ([0.0f32; 4], [0.0f32; 4]);
        let (mut up, mut roofed, mut upper, mut enclosed) = (0u32, 0u32, 0u32, 0u32);
        let mut roof_sum = 0.0f32;
        for (dir, hit) in dirs.iter().zip(hits) {
            if dir.z < HORIZON {
                continue;
            }
            upper += 1;
            enclosed += u32::from(hit.is_some());
            if dir.z > 0.3 {
                up += 1;
                if let Some(d) = hit.filter(|d| *d < ROOF_RANGE) {
                    roofed += 1;
                    roof_sum += d;
                }
            }
            // each side weighs the rays toward it (straight up: all alike)
            let flat = dir.truncate();
            for (i, side) in sides.iter().enumerate() {
                let w = flat.dot(*side).max(0.0) + 0.25 * dir.z.max(0.0);
                count[i] += w;
                if hit.is_none() {
                    open[i] += w;
                }
            }
        }
        Sky {
            open: std::array::from_fn(|i| if count[i] > 0.0 { open[i] / count[i] } else { 1.0 }),
            roof: roofed as f32 / up.max(1) as f32,
            roof_distance: if roofed > 0 { roof_sum / roofed as f32 } else { ROOF_RANGE },
            enclosure: enclosed as f32 / upper.max(1) as f32,
            exposure: 1.0 - enclosed as f32 / upper.max(1) as f32,
            surface: 0.0,
        }
    }
}

/// The surroundings, as the rays saw them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    /// How closed in the listener is: walls round about times a roof (0..1).
    pub enclosure: f32,
    /// Share of all the rays that escaped, through an opening or to the sky.
    pub open: f32,
    /// Share of all the rays that met furniture before the room's surfaces.
    pub clutter: f32,
    /// Mean distance of the hits within the room (m; `RANGE` when none).
    pub mean: f32,
}

/// The median of `v` (reordered), if any.
fn median(v: &mut [f32]) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    let mid = v.len() / 2;
    let (_, m, _) = v.select_nth_unstable_by(mid, f32::total_cmp);
    Some(*m)
}

impl Estimate {
    /// From what each ray in direction `dirs` met.
    pub fn of(dirs: &[Vec3; RAYS], hits: &[Hit; RAYS]) -> Estimate {
        // the room's scale, from the hits at or above the horizon (the
        // floor is always near), the walls' and the roof's apart; a ray
        // that goes on much farther left it
        let band = |low: f32, high: f32, least: usize| {
            let mut v: Vec<f32> = dirs
                .iter()
                .zip(hits)
                .filter(|(d, _)| d.z >= low && d.z < high)
                .filter_map(|(_, h)| h.room)
                .collect();
            (v.len() >= least).then(|| median(&mut v)).flatten()
        };
        let all = band(HORIZON, f32::INFINITY, 1);
        let reach = |m: Option<f32>| m.or(all).map_or(RANGE, |m| (m * OUTSIDE_RATIO).max(OUTSIDE_MIN));
        let (beyond_walls, beyond_roof) = (
            reach(band(HORIZON, WALL_TOP, SCALE_HITS)),
            reach(band(WALL_TOP, f32::INFINITY, SCALE_HITS)),
        );
        let (mut walls, mut walled, mut roofs, mut roofed) = (0u32, 0u32, 0u32, 0u32);
        let (mut escaped, mut cluttered) = (0u32, 0u32);
        // all the hits, and those past the camera's own wall
        let (mut sum, mut n, mut far_sum, mut far_n) = (0.0f32, 0u32, 0.0f32, 0u32);
        for (dir, hit) in dirs.iter().zip(hits) {
            let beyond = if dir.z >= WALL_TOP { beyond_roof } else { beyond_walls };
            let inside = hit.room.filter(|d| *d <= beyond);
            if dir.z >= WALL_TOP {
                roofs += 1;
                roofed += u32::from(inside.is_some());
            } else if dir.z >= HORIZON {
                walls += 1;
                walled += u32::from(inside.is_some());
            }
            if hit.any.is_some_and(|a| a <= beyond && a < hit.room.unwrap_or(f32::INFINITY)) {
                cluttered += 1;
            }
            match inside {
                Some(d) => {
                    sum += d;
                    n += 1;
                    if d >= NEAR {
                        far_sum += d;
                        far_n += 1;
                    }
                }
                None => escaped += 1,
            }
        }
        // a camera against a wall sees half the sphere stop at once: the
        // room's size is in the other hits, when they are enough
        let mean = if far_n as usize >= RAYS / 4 {
            far_sum / far_n as f32
        } else if n > 0 {
            sum / n as f32
        } else {
            RANGE
        };
        let walls = walled as f32 / walls.max(1) as f32;
        let roof = roofed as f32 / roofs.max(1) as f32;
        Estimate {
            enclosure: walls * (ROOF_FLOOR + (1.0 - ROOF_FLOOR) * roof),
            open: escaped as f32 / RAYS as f32,
            clutter: cluttered as f32 / RAYS as f32,
            mean,
        }
    }

    /// Glide from `self` towards `to` over `dt` seconds (the mean distance
    /// on a log scale: a doorway between a closet and a hall is halfway in
    /// ratio, not in metres).
    fn glide(self, to: Estimate, dt: f32) -> Estimate {
        let k = 1.0 - (-dt.max(0.0) / SMOOTHING_SECS).exp();
        let lerp = |a: f32, b: f32| a + (b - a) * k;
        Estimate {
            enclosure: lerp(self.enclosure, to.enclosure),
            open: lerp(self.open, to.open),
            clutter: lerp(self.clutter, to.clutter),
            mean: lerp(self.mean.max(0.1).ln(), to.mean.max(0.1).ln()).exp(),
        }
    }

    /// The reverb's parameters for these surroundings.
    pub fn params(self) -> ReverbParams {
        // the decay from the room's own path, the mixer's lines within theirs
        let free = PATH_PER_MEAN * self.mean.max(0.0) / BUILD_SCALE;
        let path = free.clamp(ReverbParams::MIN_PATH, ReverbParams::MAX_PATH);
        let walls = (WALL_ABSORPTION + CLUTTER_ABSORPTION * self.clutter.clamp(0.0, 1.0)).min(1.0);
        let absorption = walls + (1.0 - walls) * self.open.clamp(0.0, 1.0);
        let t = ((self.enclosure - ENCLOSURE_FROM) / (ENCLOSURE_FULL - ENCLOSURE_FROM)).clamp(0.0, 1.0);
        let size = ((path.ln() - DAMPING_SMALL.0.ln()) / (DAMPING_LARGE.0.ln() - DAMPING_SMALL.0.ln())).clamp(0.0, 1.0);
        ReverbParams {
            level: t * t * (3.0 - 2.0 * t),
            decay: (SABINE * free / absorption).clamp(ReverbParams::MIN_DECAY, ReverbParams::MAX_DECAY),
            predelay: (self.mean / BUILD_SCALE / SOUND_SPEED).clamp(PREDELAY.0, PREDELAY.1),
            damping: DAMPING_SMALL.1 + (DAMPING_LARGE.1 - DAMPING_SMALL.1) * size,
            path,
        }
    }
}

/// What the measures cost (profile).
#[derive(Default)]
struct Stats {
    measures: u32,
    reflectors: u32,
    main: Duration,
    main_max: Duration,
    job: Duration,
    job_max: Duration,
    frames: u32,
    sends: Duration,
    sends_max: Duration,
    since: Option<Instant>,
}

/// The reverb of the surroundings, held by the scene.
pub struct SoundReverb {
    tx: Sender<(Estimate, Sky, Duration)>,
    rx: Receiver<(Estimate, Sky, Duration)>,
    /// The last measure's sky (while measuring: the reverb on, or rain).
    pub sky: Option<Sky>,
    /// How far the rain's ring of rays is turned (`rain_rays`).
    rain_turn: f32,
    /// How far the lattice of the reverb's rays is turned ([`turned`]).
    turn: f32,
    /// A measure is in the job, sent from there.
    waiting: Option<Vec3>,
    next: Option<Instant>,
    /// The glided estimate, when and where it was last measured.
    smoothed: Option<(Estimate, Instant, Vec3)>,
    /// What the mixer has: off, or these parameters.
    sent: Option<ReverbParams>,
    /// The send factor last given to each voice.
    sends: HashMap<u64, f32>,
    logged: Option<(ReverbParams, Instant)>,
    /// Log lines at info level (AURORA_DEMO_SOUND_REVERB), else debug.
    verbose: bool,
    /// A summary every ten seconds (AURORA_PROFILE).
    profile: bool,
    stats: Stats,
    candidates: Vec<(usize, f32)>,
}

impl Default for SoundReverb {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        SoundReverb {
            tx,
            rx,
            sky: None,
            rain_turn: 0.0,
            turn: 0.0,
            waiting: None,
            next: None,
            smoothed: None,
            sent: None,
            sends: HashMap::new(),
            logged: None,
            verbose: crate::demo::sound_reverb::active(),
            profile: std::env::var_os("AURORA_PROFILE").is_some(),
            stats: Stats::default(),
            candidates: Vec::new(),
        }
    }
}

impl SoundReverb {
    /// A new measure `e`, taken at `at`: glided into the estimate, to the
    /// mixer and the log.
    fn apply(&mut self, engine: &aurora_audio::AudioEngine, e: Estimate, at: Vec3, now: Instant) {
        let smoothed = match self.smoothed {
            Some((prev, when, pos)) if pos.distance(at) < JUMP && now.saturating_duration_since(when) < STALE => {
                prev.glide(e, now.saturating_duration_since(when).as_secs_f32())
            }
            _ => e,
        };
        self.smoothed = Some((smoothed, now, at));
        let p = smoothed.params();
        let moved = |a: f32, b: f32, step: f32| (a - b).abs() > step * a.abs().max(b.abs()).max(1e-3);
        let changed = self.sent.is_none_or(|s| {
            (s.level - p.level).abs() > LEVEL_STEP
                || (p.level == 0.0) != (s.level == 0.0)
                || moved(s.decay, p.decay, PARAM_STEP)
                || moved(s.predelay, p.predelay, PARAM_STEP)
                || moved(s.damping, p.damping, PARAM_STEP)
                || moved(s.path, p.path, PARAM_STEP)
        });
        if changed {
            engine.set_reverb(Some(p));
            self.sent = Some(p);
        }
        let due = self.logged.is_none_or(|(l, when)| {
            now.saturating_duration_since(when) >= LOG_EVERY
                && ((l.level - p.level).abs() >= LOG_LEVEL_STEP || moved(l.decay, p.decay, LOG_DECAY_STEP))
        });
        if due {
            let level = if self.verbose { log::Level::Info } else { log::Level::Debug };
            log::log!(
                level,
                "sound reverb: enclosure {:.2}, open {:.2}, clutter {:.2}, mean {:.1} m (measured {:.2}, {:.2}, {:.2}, {:.1} m): level {:.2}, decay {:.2} s, pre-delay {:.0} ms, damping {:.2}, path {:.1} m",
                smoothed.enclosure,
                smoothed.open,
                smoothed.clutter,
                smoothed.mean,
                e.enclosure,
                e.open,
                e.clutter,
                e.mean,
                p.level,
                p.decay,
                p.predelay * 1000.0,
                p.damping,
                p.path
            );
            self.logged = Some((p, now));
        }
    }

    /// Each sound's send, by its distance (every frame: a new sound gets
    /// its own at once).
    fn update_sends(&mut self, engine: &aurora_audio::AudioEngine, audible: &[super::sounds::Audible], listener: Vec3) {
        let started = Instant::now();
        self.sends.retain(|v, _| audible.iter().any(|a| a.voice == *v));
        for a in audible {
            let f = send_factor(a.pos.distance(listener));
            if self
                .sends
                .get(&a.voice)
                .is_none_or(|s| (s - f).abs() >= SEND_STEP || (f == SEND_MAX) != (*s == SEND_MAX))
            {
                // recorded as sent only once the mixer has it: a dropped
                // command is resent next frame
                if engine.world_reverb_send(a.voice, f) {
                    self.sends.insert(a.voice, f);
                }
            }
        }
        let took = started.elapsed();
        self.stats.frames += 1;
        self.stats.sends += took;
        self.stats.sends_max = self.stats.sends_max.max(took);
    }

    fn summary(&mut self, now: Instant) {
        let s = &mut self.stats;
        let since = *s.since.get_or_insert(now);
        if !self.profile || now.duration_since(since) < SUMMARY_EVERY {
            return;
        }
        let (n, f) = (s.measures.max(1) as f32, s.frames.max(1) as f32);
        log::info!(
            "sound reverb summary: {} measures, {:.0} objects, main {:.0}/{:.0} us, job {:.0}/{:.0} us, sends {:.1}/{:.0} us a frame (mean/max)",
            s.measures,
            s.reflectors as f32 / n,
            s.main.as_secs_f32() * 1e6 / n,
            s.main_max.as_secs_f32() * 1e6,
            s.job.as_secs_f32() * 1e6 / n,
            s.job_max.as_secs_f32() * 1e6,
            s.sends.as_secs_f32() * 1e6 / f,
            s.sends_max.as_secs_f32() * 1e6,
        );
        *s = Stats {
            since: Some(now),
            ..Default::default()
        };
    }
}

impl Scene {
    /// Estimate the surroundings of the listener and hand the reverb's
    /// parameters and each world sound's send to the mixer (every frame,
    /// after `SoundManager::update`; it measures a few times a second).
    /// `enabled`: Preferences › Sound, "Reverb from the surroundings"; off,
    /// the mixer's reverb fades out and stops. `raining`: the rain's sound
    /// needs the sky (`SoundReverb::sky`), measured then even without the
    /// reverb.
    pub fn update_sound_reverb(
        &mut self,
        world: &World,
        engine: Option<&aurora_audio::AudioEngine>,
        listener: Vec3,
        enabled: bool,
        raining: bool,
        now: Instant,
    ) {
        let Some(engine) = engine else {
            return;
        };
        let rev = &mut self.sound_reverb;
        while let Ok((estimate, sky, job)) = rev.rx.try_recv() {
            rev.sky = Some(sky);
            let at = rev.waiting.take().unwrap_or(listener);
            rev.stats.job += job;
            rev.stats.job_max = rev.stats.job_max.max(job);
            if enabled {
                rev.apply(engine, estimate, at, now);
            }
        }
        if !enabled {
            if rev.sent.take().is_some() {
                engine.set_reverb(None);
            }
            rev.sends.clear();
            rev.smoothed = None;
            rev.logged = None;
            if !raining {
                rev.sky = None;
                return;
            }
        } else {
            rev.update_sends(engine, self.sounds.audible(), listener);
        }
        if rev.waiting.is_some() || rev.next.is_some_and(|t| now < t) {
            return;
        }
        rev.next = Some(now + PERIOD);
        rev.summary(now);
        let started = Instant::now();
        let mut candidates = std::mem::take(&mut self.sound_reverb.candidates);
        self.sound_reverb.turn = (self.sound_reverb.turn + GOLDEN) % std::f32::consts::TAU;
        let dirs = turned(self.sound_reverb.turn);
        let mut request = self.reverb_request(world, listener, &dirs, now, &mut candidates);
        if raining {
            // the ring turned by a golden angle each measure
            self.sound_reverb.rain_turn = (self.sound_reverb.rain_turn + GOLDEN) % std::f32::consts::TAU;
            let dirs = rain_rays(self.sound_reverb.rain_turn);
            let water = world.main_water_height();
            let below = world.ground_height(listener);
            let far = below.is_none_or(|g| listener.z - g > RANGE);
            let ground = dirs
                .iter()
                .map(|d| ground_hit(listener, below, far, Some(water), &|p| world.ground_height(p), *d))
                .collect();
            request.rain = Some((dirs, ground));
        }
        let rev = &mut self.sound_reverb;
        rev.candidates = candidates;
        let main = started.elapsed();
        rev.stats.measures += 1;
        rev.stats.reflectors += request.reflectors.len() as u32;
        rev.stats.main += main;
        rev.stats.main_max = rev.stats.main_max.max(main);
        rev.waiting = Some(listener);
        let tx = rev.tx.clone();
        self.jobs.run(move || {
            let started = Instant::now();
            let hits = measure(&request);
            let mut sky = Sky::of(&request.dirs, &hits.map(|h| h.any));
            if let Some((sides, all, surface)) = rain_exposure(&request) {
                sky.open = sides;
                sky.exposure = all;
                sky.surface = surface;
            }
            let _ = tx.send((Estimate::of(&request.dirs, &hits), sky, started.elapsed()));
        });
    }

    /// Gather what the job needs for a listener at `from`.
    fn reverb_request(&self, world: &World, from: Vec3, dirs: &[Vec3; RAYS], now: Instant, candidates: &mut Vec<(usize, f32)>) -> Request {
        self.pick.sphere_candidates(from, RANGE, MIN_RADIUS, candidates);
        if candidates.len() > MAX_SURFACES {
            candidates.select_nth_unstable_by(MAX_SURFACES - 1, |a, b| b.1.total_cmp(&a.1));
            candidates.truncate(MAX_SURFACES);
        }
        let reflectors = candidates
            .iter()
            .filter_map(|&(idx, _)| {
                let g = self.gpu.get(idx)?;
                Some(Reflector::new(self.sound_surface(world, idx, now)?, g.center, g.radius))
            })
            .collect();
        let water = world.main_water_height();
        Request {
            from,
            dirs: *dirs,
            ground: ground_hits(from, dirs, Some(water), |p| world.ground_height(p)),
            reflectors,
            rain: None,
        }
    }
}

/// The distance along each ray (`dirs`) from `from` to the terrain
/// (`ground`: its height under a point) or the water, if within `RANGE`.
fn ground_hits(from: Vec3, dirs: &[Vec3; RAYS], water: Option<f32>, ground: impl Fn(Vec3) -> Option<f32>) -> [Option<f32>; RAYS] {
    let below = ground(from);
    let far = below.is_none_or(|g| from.z - g > RANGE);
    dirs.map(|dir| ground_hit(from, below, far, water, &ground, dir))
}

/// The distance along one ray (`dir`) from `from` to the terrain or the
/// water, if within `RANGE`; `below`: the terrain's height under `from`,
/// `far`: too high above it to meet it.
fn ground_hit(
    from: Vec3,
    below: Option<f32>,
    far: bool,
    water: Option<f32>,
    ground: &impl Fn(Vec3) -> Option<f32>,
    dir: Vec3,
) -> Option<f32> {
    {
        let water_hit = water
            .filter(|_| dir.z.abs() > 1e-3)
            .map(|w| (w - from.z) / dir.z)
            .filter(|t| *t > 0.0 && *t < RANGE);
        let terrain_hit = if far || dir.z > MARCH_TOP {
            None
        } else if dir.z < STEEP {
            // straight to the height under the listener, refined
            let mut t = (from.z - below.unwrap_or(from.z)) / -dir.z;
            for _ in 0..DOWN_STEPS {
                match ground(from + dir * t.min(RANGE)) {
                    Some(g) => t = ((from.z - g) / -dir.z).max(0.0),
                    None => break,
                }
            }
            (t < RANGE).then_some(t)
        } else {
            let step = RANGE / MARCH_STEPS as f32;
            let under = |t: f32| {
                let p = from + dir * t;
                ground(p).is_some_and(|g| g > p.z)
            };
            (1..=MARCH_STEPS).map(|k| k as f32 * step).find(|t| under(*t)).map(|t| {
                // halved down to a quarter of a metre
                let (mut above, mut below) = (t - step, t);
                for _ in 0..BISECTIONS {
                    let mid = (above + below) * 0.5;
                    if under(mid) {
                        below = mid;
                    } else {
                        above = mid;
                    }
                }
                below
            })
        };
        match (water_hit, terrain_hit) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

/// What each ray of `request` meets (in the job): the nearest surface that
/// shapes a room, and anything nearer.
fn measure(request: &Request) -> [Hit; RAYS] {
    std::array::from_fn(|k| {
        let dir = request.dirs[k];
        let ground = request.ground[k].unwrap_or(RANGE);
        let (mut room, mut any) = (ground, ground);
        for r in &request.reflectors {
            // furniture only matters nearer than anything met so far
            let best = if r.panel { room } else { any };
            // the bounding sphere first
            let to = r.center - request.from;
            let along = to.dot(dir);
            let off = to.length_squared() - along * along;
            if off > r.radius * r.radius || along + r.radius < 0.0 || along - r.radius > best {
                continue;
            }
            if let Some(t) = nearest(&r.surface, request.from, dir * best) {
                let d = best * t;
                any = any.min(d);
                if r.panel {
                    room = d;
                }
            }
        }
        Hit {
            any: (any < RANGE).then_some(any),
            room: (room < RANGE).then_some(room),
        }
    })
}

/// Where the segment `from`..`from + span` first meets a drawn surface of
/// `s`, as a share of `span` (0..1). Front faces only, as they are drawn: a
/// camera inside a wall prim sees through it to the room.
fn nearest(s: &Surface, from: Vec3, span: Vec3) -> Option<f32> {
    super::sound_occlusion::nearest_hit(s, from, span, false)
}

#[cfg(test)]
mod tests {
    use super::super::picking::PickFace;
    use super::*;
    use glam::Vec2;

    /// A closed box `size` across, centred on the origin, seen from inside
    /// (its six faces turned inwards: sides, then floor and ceiling).
    fn room_box(size: Vec3) -> Reflector {
        box_facing(size, [0, 1, 2, 0, 2, 3])
    }

    /// The box with each quad's triangles in this order (reversed: a solid
    /// prim, its faces turned outwards).
    fn box_facing(size: Vec3, order: [u16; 6]) -> Reflector {
        let quad = |c: [[f32; 3]; 4]| Some(PickFace::new(c.to_vec(), vec![[0.0, 0.0]; 4], order.to_vec()));
        let (l, h) = (-0.5, 0.5);
        let geom = GpuGeom {
            faces: Vec::new(),
            min: Vec3::splat(l),
            max: Vec3::splat(h),
            joint_bounds: Vec::new(),
            pick_faces: vec![
                quad([[l, l, l], [l, h, l], [l, h, h], [l, l, h]]),
                quad([[h, l, l], [h, l, h], [h, h, h], [h, h, l]]),
                quad([[l, l, l], [l, l, h], [h, l, h], [h, l, l]]),
                quad([[l, h, l], [h, h, l], [h, h, h], [l, h, h]]),
                quad([[l, l, l], [h, l, l], [h, h, l], [l, h, l]]),
                quad([[l, l, h], [l, h, h], [h, h, h], [h, l, h]]),
            ],
        };
        Reflector::new(
            Surface {
                geom: Arc::new(geom),
                inv: Mat4::from_scale(size).inverse(),
                faces: 0b11_1111,
                hierarchy: false,
            },
            Vec3::ZERO,
            size.length() * 0.5,
        )
    }

    /// Flat ground `height` below the listener, at the origin.
    fn on_ground(height: f32) -> [Option<f32>; RAYS] {
        ground_hits(Vec3::ZERO, directions(), None, |_| Some(-height))
    }

    fn estimate(ground: [Option<f32>; RAYS], reflectors: Vec<Reflector>) -> Estimate {
        estimate_turned(0.0, ground, reflectors)
    }

    /// The same with the lattice turned by `turn` (`ground` measured along
    /// the turned rays).
    fn estimate_turned(turn: f32, ground: [Option<f32>; RAYS], reflectors: Vec<Reflector>) -> Estimate {
        let dirs = turned(turn);
        Estimate::of(
            &dirs,
            &measure(&Request {
                from: Vec3::ZERO,
                dirs,
                ground,
                reflectors,
                rain: None,
            }),
        )
    }

    /// A solid box (faces outwards) `size` across, centred on `center`.
    fn slab(center: Vec3, size: Vec3) -> Reflector {
        let mut r = box_facing(size, [0, 2, 1, 0, 3, 2]);
        r.surface.inv = (Mat4::from_translation(center) * Mat4::from_scale(size)).inverse();
        r.center = center;
        r
    }

    /// The rain heard by a listener 1.7 m above flat ground among
    /// `reflectors`: by side, and overall.
    fn rain_heard(reflectors: Vec<Reflector>) -> ([f32; 4], f32) {
        let (sides, all, _) = rain_heard_at(1.7, reflectors);
        (sides, all)
    }

    /// The same `height` m above the ground: by side, overall, and how far
    /// the nearest surface is.
    fn rain_heard_at(height: f32, reflectors: Vec<Reflector>) -> ([f32; 4], f32, f32) {
        let dirs = rain_rays(0.1);
        let far = height > RANGE;
        let ground = dirs
            .iter()
            .map(|d| ground_hit(Vec3::ZERO, Some(-height), far, None, &|_| Some(-height), *d))
            .collect();
        rain_exposure(&Request {
            from: Vec3::ZERO,
            dirs: *directions(),
            ground: on_ground(height),
            reflectors,
            rain: Some((dirs, ground)),
        })
        .expect("rain rays")
    }

    #[test]
    fn flying_high_the_rain_lands_far_below() {
        let (_, _, standing) = rain_heard_at(1.7, Vec::new());
        let (_, _, flying) = rain_heard_at(30.0, Vec::new());
        let (_, _, high) = rain_heard_at(200.0, Vec::new());
        assert!(standing < 2.0, "{standing}");
        assert!(flying > 25.0, "{flying}");
        assert!(high >= RANGE - 0.01, "{high}");
    }

    #[test]
    fn rain_is_heard_all_round_in_the_open() {
        let (sides, all) = rain_heard(Vec::new());
        assert!(all > 0.6, "{all}");
        assert!(sides.iter().all(|s| *s > 0.6), "{sides:?}");
    }

    #[test]
    fn under_an_awning_the_rain_is_heard_from_its_edges() {
        let open = rain_heard(Vec::new()).1;
        let (_, under) = rain_heard(vec![slab(Vec3::new(0.0, 0.0, 3.0), Vec3::new(8.0, 8.0, 0.3))]);
        assert!(under > 0.2 && under < open, "{under} vs {open}");
    }

    #[test]
    fn a_closed_room_hears_no_rain_and_a_doorway_brings_it_in() {
        let roof = || slab(Vec3::new(0.0, 0.0, 2.5), Vec3::new(12.0, 12.0, 0.3));
        let (_, closed) = rain_heard(vec![room_box(Vec3::new(8.0, 8.0, 4.4)), roof()]);
        assert!(closed < 0.05, "{closed}");
        // the east wall gone: the rain comes from the east
        let walls = vec![
            slab(Vec3::new(-4.1, 0.0, 0.5), Vec3::new(0.2, 8.0, 4.4)),
            slab(Vec3::new(0.0, 4.1, 0.5), Vec3::new(8.0, 0.2, 4.4)),
            slab(Vec3::new(0.0, -4.1, 0.5), Vec3::new(8.0, 0.2, 4.4)),
            slab(Vec3::new(0.0, 0.0, 2.5), Vec3::new(8.4, 8.4, 0.3)),
        ];
        let (sides, all) = rain_heard(walls);
        assert!(all > 0.05, "{all}");
        assert!(sides[0] > sides[2] * 3.0 + 0.05, "{sides:?}");
    }

    #[test]
    fn the_rays_cover_the_sphere_evenly() {
        let dirs = directions();
        assert!(dirs.iter().all(|d| (d.length() - 1.0).abs() < 1e-5));
        let mean = dirs.iter().copied().sum::<Vec3>() / RAYS as f32;
        assert!(mean.length() < 0.05, "balanced: {mean}");
        let upper = dirs.iter().filter(|d| d.z >= HORIZON).count();
        assert!((24..=30).contains(&upper), "{upper} at or above the horizon");
    }

    #[test]
    fn the_open_air_is_almost_dry() {
        // a meadow, the camera 1.7 m above the grass
        let e = estimate(on_ground(1.7), Vec::new());
        assert!(e.enclosure < 0.1, "{e:?}");
        assert!((0.4..0.65).contains(&e.open), "{e:?}");
        assert_eq!(e.params().level, 0.0);
        // high in the sky, nothing at all
        let e = estimate([None; RAYS], Vec::new());
        assert_eq!((e.enclosure, e.open, e.mean), (0.0, 1.0, RANGE));
        assert_eq!(e.params().level, 0.0);
    }

    #[test]
    fn a_small_room_rings_briefly_and_a_hall_long() {
        // 5 x 5 x 3 m, the camera 1.7 m above its floor
        let small = estimate(on_ground(1.7), vec![room_box(Vec3::new(5.0, 5.0, 3.4))]);
        // 30 x 22 x 12 m
        let hall = estimate(on_ground(2.0), vec![room_box(Vec3::new(30.0, 22.0, 12.0))]);
        assert_eq!((small.enclosure, small.open), (1.0, 0.0), "{small:?}");
        assert_eq!((hall.enclosure, hall.open), (1.0, 0.0), "{hall:?}");
        let (s, h) = (small.params(), hall.params());
        assert_eq!((s.level, h.level), (1.0, 1.0));
        assert!((0.3..0.7).contains(&s.decay), "small room {s:?}");
        assert!((1.5..3.0).contains(&h.decay), "hall {h:?}");
        assert!(s.predelay < h.predelay && s.path < h.path && s.damping > h.damping);
        // a courtyard: walls, no roof
        let mut court = room_box(Vec3::new(14.0, 14.0, 8.0));
        court.surface.faces = 0b1111;
        let c = estimate(on_ground(1.7), vec![court]);
        let p = c.params();
        assert!(
            c.enclosure > 0.2 && c.enclosure < 0.9 && p.level > 0.0 && p.level < 1.0,
            "{c:?} {p:?}"
        );
        assert!(p.decay < s.decay * 2.0, "open above: {p:?}");
    }

    #[test]
    fn a_camera_against_a_wall_still_sees_the_room() {
        let centre = estimate(on_ground(1.7), vec![room_box(Vec3::new(6.0, 6.0, 3.4))]);
        // 10 cm from the back wall
        let mut against = room_box(Vec3::new(6.0, 6.0, 3.4));
        against.center = Vec3::new(2.9, 0.0, 0.0);
        against.surface.inv = Mat4::from_scale_rotation_translation(Vec3::new(6.0, 6.0, 3.4), Quat::IDENTITY, against.center).inverse();
        let wall = estimate(on_ground(1.7), vec![against]);
        assert_eq!(wall.enclosure, 1.0);
        assert!((wall.mean / centre.mean - 1.0).abs() < 0.5, "{wall:?} {centre:?}");
        let (a, b) = (wall.params(), centre.params());
        assert!((a.decay / b.decay - 1.0).abs() < 0.5, "{a:?} {b:?}");
    }

    #[test]
    fn back_faces_let_the_rays_through() {
        // a solid wall prim (its faces turned outwards) with the camera
        // inside it: the rays leave through its back faces
        let solid = box_facing(Vec3::new(0.3, 4.0, 3.0), [0, 2, 1, 0, 3, 2]);
        let e = estimate([None; RAYS], vec![solid]);
        assert_eq!(e.open, 1.0, "{e:?}");
    }

    #[test]
    fn the_nearest_surface_stops_a_ray() {
        // a room inside a hall: the room's walls are what the rays meet
        let small = estimate(on_ground(1.7), vec![room_box(Vec3::new(5.0, 5.0, 3.4))]);
        let both = estimate(
            on_ground(1.7),
            vec![room_box(Vec3::new(30.0, 22.0, 12.0)), room_box(Vec3::new(5.0, 5.0, 3.4))],
        );
        assert!((both.mean - small.mean).abs() < 1e-4, "{both:?} {small:?}");
        // an invisible face lets the rays through
        let mut glassless = room_box(Vec3::new(5.0, 5.0, 3.4));
        glassless.surface.faces = 0b01_1111;
        let e = estimate(on_ground(1.7), vec![glassless]);
        assert!(e.enclosure < 1.0 && e.open > 0.0, "{e:?}");
    }

    /// A room `size` across (inside), its floor 1.7 m below the listener at
    /// its centre, walls 0.2 m thick, a roof, and in its east wall an
    /// opening `door` (wide, high) from the floor: none when its width is 0.
    fn room_with_door(size: Vec2, height: f32, door: Vec2) -> Vec<Reflector> {
        let (hx, hy, t) = (size.x * 0.5, size.y * 0.5, 0.2);
        let (floor, top) = (-1.7, -1.7 + height);
        let mid = (floor + top) * 0.5;
        let mut walls = vec![
            slab(Vec3::new(-hx - t * 0.5, 0.0, mid), Vec3::new(t, size.y + 2.0 * t, height)),
            slab(Vec3::new(0.0, hy + t * 0.5, mid), Vec3::new(size.x, t, height)),
            slab(Vec3::new(0.0, -hy - t * 0.5, mid), Vec3::new(size.x, t, height)),
            slab(Vec3::new(0.0, 0.0, top + t * 0.5), Vec3::new(size.x + 2.0 * t, size.y + 2.0 * t, t)),
        ];
        let x = hx + t * 0.5;
        if door.x <= 0.0 {
            walls.push(slab(Vec3::new(x, 0.0, mid), Vec3::new(t, size.y + 2.0 * t, height)));
        } else {
            // either side of the opening, and above it
            let side = (size.y + 2.0 * t - door.x) * 0.5;
            if side > 0.0 {
                let c = (door.x + side) * 0.5;
                walls.push(slab(Vec3::new(x, c, mid), Vec3::new(t, side, height)));
                walls.push(slab(Vec3::new(x, -c, mid), Vec3::new(t, side, height)));
            }
            let above = height - door.y;
            if above > 0.0 {
                walls.push(slab(Vec3::new(x, 0.0, top - above * 0.5), Vec3::new(t, door.x, above)));
            }
        }
        walls
    }

    /// A building's wall across the east, 20 m away: what a ray leaving
    /// through the opening meets.
    fn across_the_street() -> Reflector {
        slab(Vec3::new(20.0, 0.0, 3.0), Vec3::new(0.5, 40.0, 10.0))
    }

    /// Furniture on a floor 1.7 m below the listener: a sofa, a table, an
    /// armchair, a lamp and a cabinet around it.
    fn furniture() -> Vec<Reflector> {
        let on_floor = |x: f32, y: f32, size: Vec3| slab(Vec3::new(x, y, -1.7 + size.z * 0.5), size);
        vec![
            on_floor(-1.8, 0.0, Vec3::new(0.9, 2.0, 0.8)),
            on_floor(0.0, 1.2, Vec3::new(1.6, 0.9, 0.75)),
            on_floor(1.6, -1.4, Vec3::new(0.9, 0.9, 0.9)),
            on_floor(1.5, 1.6, Vec3::new(0.3, 0.3, 1.7)),
            on_floor(-1.0, -1.9, Vec3::new(1.2, 0.5, 1.4)),
        ]
    }

    #[test]
    fn furniture_neither_shapes_nor_encloses_a_room() {
        assert!(furniture().iter().all(|r| !r.panel));
        assert!(room_with_door(Vec2::splat(6.0), 3.4, Vec2::ZERO).iter().all(|r| r.panel));
        // on a lawn among garden furniture: still the open air
        let e = estimate(on_ground(1.7), furniture());
        assert!(e.enclosure < 0.1 && e.clutter > 0.05, "{e:?}");
        assert_eq!(e.params().level, 0.0);
        // in a room: it rings as much, but shorter
        let bare = estimate(on_ground(1.7), room_with_door(Vec2::splat(7.0), 3.4, Vec2::ZERO));
        let mut stuff = room_with_door(Vec2::splat(7.0), 3.4, Vec2::ZERO);
        stuff.extend(furniture());
        let furnished = estimate(on_ground(1.7), stuff);
        let (b, f) = (bare.params(), furnished.params());
        assert_eq!((b.level, f.level), (1.0, 1.0), "{bare:?} {furnished:?}");
        assert!(f.decay < b.decay * 0.9, "{b:?} {f:?}");
        assert!((furnished.mean / bare.mean - 1.0).abs() < 0.15, "{bare:?} {furnished:?}");
    }

    #[test]
    fn a_wide_room_with_a_low_ceiling_keeps_its_far_walls() {
        // a club 30 x 30 m, 4 m high: enclosed, whichever way the rays turn
        for k in 0..6 {
            let e = estimate_turned(
                k as f32 * GOLDEN,
                on_ground(1.7),
                room_with_door(Vec2::splat(30.0), 4.0, Vec2::ZERO),
            );
            assert!(e.enclosure > 0.9 && e.open < 0.05, "{k}: {e:?}");
            assert_eq!(e.params().level, 1.0, "{k}: {e:?}");
        }
    }

    #[test]
    fn a_room_built_of_logs_is_a_room() {
        // a cabin 6 x 6 m, its walls of logs 0.3 m thick and high (each
        // side smaller than a panel), under a roof of one piece
        let (h, t) = (6.0f32, 0.3f32);
        let mut logs = Vec::new();
        for row in 0..10 {
            let z = -1.7 + t * (row as f32 + 0.5);
            logs.push(slab(Vec3::new(-h * 0.5, 0.0, z), Vec3::new(t, h, t)));
            logs.push(slab(Vec3::new(h * 0.5, 0.0, z), Vec3::new(t, h, t)));
            logs.push(slab(Vec3::new(0.0, -h * 0.5, z), Vec3::new(h, t, t)));
            logs.push(slab(Vec3::new(0.0, h * 0.5, z), Vec3::new(h, t, t)));
        }
        assert!(logs.iter().all(|r| r.panel));
        logs.push(slab(Vec3::new(0.0, 0.0, -1.7 + 3.0 + 0.1), Vec3::new(h + 0.6, h + 0.6, 0.2)));
        let e = estimate(on_ground(1.7), logs);
        assert!(e.enclosure > 0.9, "{e:?}");
        assert_eq!(e.params().level, 1.0, "{e:?}");
    }

    #[test]
    fn an_awning_or_a_porch_is_almost_dry() {
        let roof = || slab(Vec3::new(0.0, 0.0, 1.5), Vec3::new(8.0, 8.0, 0.3));
        let awning = estimate(on_ground(1.7), vec![roof()]);
        assert!(awning.params().level < 0.02, "{awning:?}");
        // and the house's wall behind
        let porch = estimate(
            on_ground(1.7),
            vec![roof(), slab(Vec3::new(-2.0, 0.0, 0.0), Vec3::new(0.3, 8.0, 3.4))],
        );
        assert!(porch.params().level < 0.1, "{porch:?}");
    }

    #[test]
    fn a_room_open_on_one_side_rings_less_and_not_larger() {
        let closed = estimate(on_ground(1.7), room_with_door(Vec2::splat(6.0), 3.4, Vec2::ZERO));
        // the east wall gone, a street and a building beyond it
        let mut open_side = room_with_door(Vec2::splat(6.0), 3.4, Vec2::new(6.4, 3.4));
        open_side.push(across_the_street());
        let open = estimate(on_ground(1.7), open_side);
        assert!(open.open > closed.open + 0.05, "{open:?} {closed:?}");
        // what the rays meet across the street is not the room
        assert!((open.mean / closed.mean - 1.0).abs() < 0.3, "{open:?} {closed:?}");
        let (c, o) = (closed.params(), open.params());
        assert!(o.level < c.level && o.decay < c.decay * 0.85, "{c:?} {o:?}");
    }

    #[test]
    fn the_turning_rays_find_a_doorway() {
        let room = || {
            let mut r = room_with_door(Vec2::splat(6.0), 3.4, Vec2::new(1.2, 2.3));
            r.push(across_the_street());
            r
        };
        let (mut seen, mut opens) = (0, Vec::new());
        for k in 0..16 {
            let turn = k as f32 * GOLDEN;
            let ground = ground_hits(Vec3::ZERO, &turned(turn), None, |_| Some(-1.7));
            let e = estimate_turned(turn, ground, room());
            seen += usize::from(e.open > 0.0);
            opens.push(e.open);
        }
        assert!(seen >= 2, "the doorway seen in {seen} measures of 16: {opens:?}");
        // a doorway is a small opening
        let mean = opens.iter().sum::<f32>() / opens.len() as f32;
        assert!(mean < 0.08, "{opens:?}");
    }

    #[test]
    fn the_turned_rays_keep_their_heights() {
        let (a, b) = (directions(), turned(1.0));
        for (a, b) in a.iter().zip(&b) {
            assert!((a.z - b.z).abs() < 1e-6 && (b.length() - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn ground_and_water_are_found_along_the_rays() {
        let dirs = directions();
        let flat = on_ground(2.0);
        for (d, hit) in dirs.iter().zip(flat) {
            match hit {
                Some(t) => assert!(d.z < 0.0 && (t * -d.z - 2.0).abs() < 0.05, "{d} {t}"),
                None => assert!(d.z > -2.0 / RANGE - 0.05, "{d} should meet the ground"),
            }
        }
        // a hill rising 20 m away
        let hill = ground_hits(Vec3::ZERO, dirs, None, |p| Some(if p.x > 20.0 { 10.0 } else { -2.0 }));
        let level = dirs
            .iter()
            .position(|d| d.z.abs() < 0.15 && d.x > 0.9)
            .expect("a ray east near the horizon");
        assert!(hill[level].is_some_and(|t| t > 18.0 && t < 26.0), "{:?}", hill[level]);
        // water 1 m below, the terrain deep under it
        let sea = ground_hits(Vec3::ZERO, dirs, Some(-1.0), |_| Some(-30.0));
        let down = dirs.iter().position(|d| d.z < -0.9).unwrap();
        assert!(sea[down].is_some_and(|t| (t * -dirs[down].z - 1.0).abs() < 1e-3));
        // high above the terrain: nothing below in range
        assert!(
            ground_hits(Vec3::new(0.0, 0.0, 500.0), dirs, None, |_| Some(20.0))
                .iter()
                .all(Option::is_none)
        );
    }

    #[test]
    fn the_estimate_glides_through_a_door() {
        let room = Estimate {
            enclosure: 1.0,
            open: 0.0,
            clutter: 0.0,
            mean: 2.0,
        };
        let outside = Estimate {
            enclosure: 0.0,
            open: 0.5,
            clutter: 0.0,
            mean: 8.0,
        };
        let mut e = room;
        let mut levels = Vec::new();
        for _ in 0..20 {
            e = e.glide(outside, 0.3);
            levels.push(e.params().level);
        }
        assert!(levels.windows(2).all(|w| w[1] <= w[0]), "falls steadily: {levels:?}");
        assert!(levels[0] > 0.7, "not at once: {levels:?}");
        assert!(*levels.last().unwrap() < 0.01, "there in a few seconds: {levels:?}");
        // halfway in ratio for the distance
        let half = room.glide(outside, SMOOTHING_SECS * std::f32::consts::LN_2);
        assert!((half.mean - 4.0).abs() < 0.05, "{half:?}");
    }

    #[test]
    fn farther_sounds_send_more() {
        assert_eq!(send_factor(0.2), 1.0);
        assert_eq!(send_factor(1.0), 1.0);
        assert!((send_factor(2.25) - 1.5).abs() < 1e-6);
        assert_eq!(send_factor(4.0), SEND_MAX);
        assert_eq!(send_factor(100.0), SEND_MAX);
        assert_eq!(send_factor(f32::NAN), SEND_MAX);
    }
}
