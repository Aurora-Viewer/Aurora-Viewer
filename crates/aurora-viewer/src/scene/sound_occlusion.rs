//! World sounds muffled by what stands between them and the listener: a
//! sound behind a wall, a sound played by someone shut in a box. Aurora's
//! own (Preferences › Sound, "Muffle sounds behind walls", on): the Legacy
//! Viewer plays every world sound unobstructed, which the switch turned off
//! keeps.
//!
//! About ten times a second, for each world sound playing at a place
//! (`SoundManager::audible`), [`RAYS`] rays go from the listener (the
//! camera, as for the panning) to the source: the straight one, and six
//! that bend on a ring around its middle, as wide as the first Fresnel zone
//! of a middle frequency ([`WAVELENGTH`]: the region the sound that reaches
//! the ear goes through). What a ray crosses is counted in layers: the
//! crossings within [`LAYER_GAP`] of the one before are one layer (a car and its
//! seats), within [`OBJECT_GAP`] when they belong to two objects (the prims
//! a wall is built of, a wall and its trim), those farther apart another
//! (two walls of one building, a box standing by a wall); the terrain (a
//! hill) is one more. A ray's occlusion is its layers over two, at most 1;
//! the sound's is the mean of its rays: 0.5 behind one wall, 1 behind two, in
//! between past an edge. An object smaller than the zone (a post, a chair,
//! a sign, someone's table) stands in the way of only some of the rays,
//! and the sound bends around it: muffled a little, or not at all. While
//! the straight ray is clear (the source in sight), the sound is muffled at
//! most [`IN_SIGHT_MAX`]: what stands beside the way only shades it.
//!
//! Sound also goes around through openings: for a muffled sound within
//! [`DETOUR_RANGE`], rays near the horizon leave the listener and the
//! source ([`PROBE_AZIMUTHS`], turned at each measure), and the points
//! along their free length are the turns a way around may take ([`FREE_AT`]:
//! a ray that went out through a doorway offers points past it). A way from
//! the listener to the source turning at one point or two that crosses
//! nothing muffles as much as it bends ([`DETOUR_BASE`],
//! [`DETOUR_PER_RADIAN`]), less than a wall: the sound of the street comes
//! in through the open door. The cheapest ways are tried first, and the
//! turns of those found are remembered ([`OPENING_MEMORY`]). It also goes over or round
//! the edge of what stands in the way ([`over_the_edge`]): the buzz of a
//! billboard on a roof reaches the street below over the roof's edge, a
//! sound behind a hill comes over its crest. It also bounces off a surface
//! both ends see (a wall, a cliff, a hillside: where a probe stopped), which
//! muffles as much as the surface takes and the way is longer
//! ([`REFLECT_BASE`]): a sound hidden behind a corner is heard off the wall
//! across from it. The ways around and the probes
//! stop at the terrain ([`Ground`], sampled round the listener). The sound
//! takes the smallest of these.
//!
//! What blocks: the faces the scene draws (opaque, masked or blended; a face
//! at alpha 0 gets no draw record), except those whose texture's holes are
//! drawn (leaves, fences: [`see_through`]), of objects that are neither
//! avatars, nor worn, nor rigged, nor trees or grass, nor of the linkset
//! playing the sound, nor a small object it plays inside ([`SHELL_RADIUS`]).
//! The reverb's reflectors are the same faces.
//!
//! The main thread only gathers: one pass over the pick index's spheres for
//! the objects near the rays (`PickIndex::segment_candidates`), and while a
//! sound looks for a way around, those around the listener
//! (`PickIndex::sphere_candidates`), the transform and the shared geometry
//! (`Arc`) of those, and the terrain under the centre rays. The triangles
//! are tested by a background job, the large faces of meshes through their
//! hierarchies (pick_accel.rs); its answer
//! comes back a frame or more later and goes to the mixer
//! (`AudioEngine::world_occlusion`), which glides to it.

use super::pick_accel::MIN_TRIANGLES;
use super::picking::ray_box;
use super::sounds::Audible;
use super::*;
use crate::media::pick::ray_triangle;
use crossbeam_channel::{Receiver, Sender};
use glam::Vec2;
use std::time::Duration;

/// Time between two measures.
const PERIOD: Duration = Duration::from_millis(100);
/// Rays per sound: the straight one and a ring of six around it.
const RAYS: usize = 7;
/// The wavelength (m, about 700 Hz) whose first Fresnel zone the ring
/// spans: half the root of wavelength times distance at the middle, within
/// these bounds (m).
const WAVELENGTH: f32 = 0.5;
const ZONE: (f32, f32) = (0.3, 2.0);
/// The ring is flatter, at most this high (m): floors and ceilings reflect
/// the sound along them rather than stop it.
const ZONE_HIGH: f32 = 0.6;
/// Length of each end of a ray where nothing counts (m): the surface the
/// source stands on, the camera grazing a wall.
const END_GAP: f32 = 0.15;
/// Hits closer than this along a ray are one crossing (m).
const SAME_PLACE: f32 = 0.002;
/// Layers at which a ray is fully occluded.
const FULL_LAYERS: u32 = 2;
/// Crossings along a ray closer than this to the one before (m) are one
/// layer: within one object (a car and its seats), and between two
/// objects (a wall and its trim, the prims a wall is built of).
const LAYER_GAP: f32 = 2.5;
const OBJECT_GAP: f32 = 0.6;
/// An object at most this large (its bounding sphere's radius, m) with a
/// sound playing inside it is that sound's own: a sound prim hidden in a
/// decorative ball, a speaker's box. A larger one (a box one could stand
/// in) shuts it in.
const SHELL_RADIUS: f32 = 0.9;
/// The most a sound in sight is muffled (about 6 dB at a grazing edge).
const IN_SIGHT_MAX: f32 = 0.2;
/// Spacing and margin of the terrain samples under a ray (m), and the most
/// samples taken.
const TERRAIN_STEP: f32 = 2.0;
const TERRAIN_MARGIN: f32 = 0.3;
const TERRAIN_SAMPLES: usize = 128;
/// How far over the land the Shape Studio's camera keeps its way (m).
const CAMERA_CLEARANCE: f32 = 0.1;
/// The spacing of the terrain's samples for the ways around (m); they are
/// kept while the listener stays within half of it, at most this long.
const GROUND_STEP: f32 = 4.0;
const GROUND_EVERY: Duration = Duration::from_secs(2);
/// Sounds measured at most (one bit each in the candidates' masks).
const MAX_SOUNDS: usize = 64;
/// A sound this muffled by the straight way (its last measure), within
/// this distance of the listener (m), looks for a way around; at most this
/// many, the nearest.
const DETOUR_FROM: f32 = 0.15;
const DETOUR_RANGE: f32 = 40.0;
/// Over the last this many metres of [`DETOUR_RANGE`], the ways around
/// count less and less: no jump as one walks out of it.
const DETOUR_FADE: f32 = 3.0;
const MAX_DETOURS: usize = 8;
/// How far the probes look from the listener and from a source (m): every
/// way around stays within [`POOL_RANGE`] of the listener, the objects
/// gathered (at least [`POOL_MIN_RADIUS`] m, at most [`MAX_POOL`]: all
/// those within the probes' reach of the listener and of the sounds looking
/// for a way first, then the largest).
const PROBE_RANGE: f32 = 16.0;
const SOURCE_PROBE_RANGE: f32 = 16.0;
const POOL_RANGE: f32 = DETOUR_RANGE + SOURCE_PROBE_RANGE + 1.0;
const POOL_MIN_RADIUS: f32 = 0.3;
const MAX_POOL: usize = 200;
/// The probes: this many directions round the horizon, at these heights
/// (the sine: a doorway, a window, the top of a wall), turned by a golden
/// angle each measure.
const PROBE_AZIMUTHS: usize = 16;
const PROBE_HEIGHTS: [f32; 3] = [0.0, 0.2, 0.45];
const GOLDEN: f32 = 2.399_963;
/// The turns a way around may take: points along each probe's free length
/// (up to this far short of what it met, m), at these shares of it, when
/// it is at least [`FREE_MIN`] m. Seen from the probe's origin by
/// construction: a probe that went out through a doorway offers points
/// past it.
const FREE_SHORT: f32 = 0.3;
const FREE_AT: [f32; 3] = [0.35, 0.7, 1.0];
const FREE_MIN: f32 = 1.0;
/// Legs tested at most per sound: first the ways whose turn seen from one
/// side lies within [`SHARED`] m of a turn seen from the other (in the
/// space both see: the doorway), the cheapest first, then the others; two
/// turns, one from each side, are paired only within [`PAIR_REACH`] m.
const MAX_LEGS: usize = 96;
const SHARED: f32 = 1.5;
const PAIR_REACH: f32 = 6.0;
/// The turns of the ways found are remembered this long, at most this many
/// per place, one per this distance (m).
const OPENING_MEMORY: Duration = Duration::from_millis(1500);
const MAX_OPENINGS: usize = 8;
const OPENING_APART: f32 = 0.4;
/// A sound comes from the first turn of its way around, not from where it
/// is, as much as that way is clearer than the straight one: from
/// [`HEARD_MARGIN`] clearer, wholly at [`HEARD_MARGIN`] + [`HEARD_SPAN`]
/// (behind a wall, through an open door beside it: an opening lets through
/// far more than a wall). The ear takes a sound's
/// direction from what reaches it first (the precedence effect): a
/// straight way only shaded still wins.
const HEARD_MARGIN: f32 = 0.05;
const HEARD_SPAN: f32 = 0.15;
/// The occlusion of a way around: this much, and this much more per radian
/// it bends, at most [`DETOUR_MAX`] (one wall: 0.5).
const DETOUR_BASE: f32 = 0.1;
const DETOUR_PER_RADIAN: f32 = 0.2;
const DETOUR_MAX: f32 = 0.45;
/// The occlusion of a bounce off a surface seen from both ends (a wall, a
/// cliff, a hillside): this much, and this much more per share the way is
/// longer than the straight one, at most [`DETOUR_MAX`]. The sound is heard
/// from the surface (the beacon whose signal comes off a ridge).
const REFLECT_BASE: f32 = 0.3;
const REFLECT_PER_LENGTH: f32 = 0.1;
/// The way over or round an edge ([`over_the_edge`]) starts this far
/// before the first crossing (and past the last, m), and tries points this
/// far from there (m).
const EDGE_BEFORE: f32 = 0.3;
const EDGE_STEPS: [f32; 8] = [0.5, 1.0, 1.5, 2.0, 3.0, 4.5, 6.0, 8.0];
/// A sound an object starts again within this long starts at the
/// occlusion it last had.
const EMITTER_MEMORY: Duration = Duration::from_secs(10);
/// A new amount goes to the mixer when it moved this much.
const SEND_STEP: f32 = 0.02;
/// The log line of a sound: when its amount moved this much, at most this
/// often.
const LOG_STEP: f32 = 0.05;
const LOG_EVERY: Duration = Duration::from_millis(500);
/// The profile's summary line (AURORA_PROFILE).
const SUMMARY_EVERY: Duration = Duration::from_secs(10);

/// `AURORA_SOUND_OCCLUSION=0|1`: the setting overridden for this launch
/// (A/B measures), never saved.
pub fn forced() -> Option<bool> {
    static FORCED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| match std::env::var("AURORA_SOUND_OCCLUSION").as_deref() {
        Ok("0") => Some(false),
        Ok("1") => Some(true),
        _ => None,
    })
}

/// A drawn object that stops or reflects sound, in the space of its
/// geometry (the occlusion's blockers, the reverb's reflectors).
pub(super) struct Surface {
    pub(super) geom: Arc<GpuGeom>,
    /// Render space to the space of its geometry.
    pub(super) inv: Mat4,
    /// The faces drawn (texture entry numbers).
    pub(super) faces: u64,
    /// Its large faces may go through their hierarchy: not a prim, whose
    /// triangles a flexible one replaces at each frame.
    pub(super) hierarchy: bool,
}

/// An object that may block some of the rays.
struct Blocker {
    surface: Surface,
    /// Its bounding sphere in render space.
    center: Vec3,
    radius: f32,
    /// The sounds whose straight rays come near it (bits of
    /// `Request::sounds`).
    sounds: u64,
    /// The sounds its linkset plays: it never blocks them.
    own: u64,
}

struct SoundRays {
    voice: u64,
    emitter: Uuid,
    from: Vec3,
    to: Vec3,
    /// Where each ray bends ([`bends`]): the straight one at the middle.
    bends: [Vec3; RAYS],
    /// The terrain rises above the centre ray.
    terrain: bool,
    /// A way around is looked for, with the source's openings remembered.
    detour: Option<Vec<Vec3>>,
}

/// What the job needs, gathered by the main thread.
#[derive(Default)]
struct Request {
    sounds: Vec<SoundRays>,
    blockers: Vec<Blocker>,
    /// The listener's openings remembered, and the probes' directions of
    /// this measure (none: no sound looks for a way around).
    openings: Vec<Vec3>,
    probes: Vec<Vec3>,
    /// The terrain round the listener, for the ways around.
    ground: Arc<Ground>,
}

/// The terrain's heights round the listener on a grid of [`GROUND_STEP`]
/// m, sampled by the main thread while a sound looks for a way around (the
/// job cannot read the world): the ways around and the probes stop at it,
/// and a way may go over a hill's crest. Empty: no terrain known.
#[derive(Default)]
struct Ground {
    origin: Vec2,
    n: usize,
    heights: Vec<f32>,
}

impl Ground {
    /// The heights `height` gives within `radius` of `center`.
    fn sample(center: Vec3, radius: f32, height: impl Fn(Vec3) -> Option<f32>) -> Ground {
        // (on fixed points: the samples do not move with the listener)
        let n = (2.0 * radius / GROUND_STEP).ceil() as usize + 2;
        let origin = ((center.truncate() - Vec2::splat(radius)) / GROUND_STEP).floor() * GROUND_STEP;
        let heights = (0..n * n)
            .map(|k| {
                let p = origin + Vec2::new((k % n) as f32, (k / n) as f32) * GROUND_STEP;
                height(p.extend(0.0)).unwrap_or(f32::NAN)
            })
            .collect();
        Ground { origin, n, heights }
    }

    /// The terrain's height under `p` (between the samples), if known.
    fn at(&self, p: Vec3) -> Option<f32> {
        let f = (p.truncate() - self.origin) / GROUND_STEP;
        if self.n < 2 || f.x < 0.0 || f.y < 0.0 {
            return None;
        }
        let (i, j) = (f.x as usize, f.y as usize);
        if i + 1 >= self.n || j + 1 >= self.n {
            return None;
        }
        let h = |i: usize, j: usize| self.heights[j * self.n + i];
        let (tx, ty) = (f.x - i as f32, f.y - j as f32);
        let low = h(i, j) + (h(i + 1, j) - h(i, j)) * tx;
        let high = h(i, j + 1) + (h(i + 1, j + 1) - h(i, j + 1)) * tx;
        let z = low + (high - low) * ty;
        z.is_finite().then_some(z)
    }

    /// The terrain rises above the segment `a`..`b`.
    fn blocks(&self, a: Vec3, b: Vec3) -> bool {
        !self.heights.is_empty() && terrain_blocks(a, b, |p| self.at(p))
    }

    /// How far along `dir` from `from` the terrain is met, within `range`.
    fn hit(&self, from: Vec3, dir: Vec3, range: f32) -> Option<f32> {
        if self.heights.is_empty() {
            return None;
        }
        let step = GROUND_STEP * 0.5;
        let under = |t: f32| self.at(from + dir * t).is_some_and(|z| z > from.z + dir.z * t);
        let t = (1..=(range / step) as usize).map(|k| k as f32 * step).find(|t| under(*t))?;
        // (where it goes under, to a few centimetres)
        let (mut above, mut below) = (t - step, t);
        for _ in 0..6 {
            let mid = 0.5 * (above + below);
            if under(mid) {
                below = mid;
            } else {
                above = mid;
            }
        }
        Some(above)
    }

    /// The point of the segment `a`..`b` the terrain rises highest above,
    /// if it rises above it: where a way goes over the hill.
    fn crest(&self, a: Vec3, b: Vec3) -> Option<Vec3> {
        if self.heights.is_empty() {
            return None;
        }
        // (not at either end: the ground a source stands on)
        let (len, edge) = (a.distance(b), 1.5);
        if len <= 2.0 * edge {
            return None;
        }
        let steps = ((len / TERRAIN_STEP).ceil() as usize).clamp(1, TERRAIN_SAMPLES);
        (0..=steps)
            .map(|i| a.lerp(b, (edge + (len - 2.0 * edge) * i as f32 / steps as f32) / len))
            .filter_map(|p| Some((self.at(p)? - p.z, p)))
            .filter(|(rise, _)| *rise > TERRAIN_MARGIN)
            .max_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, p)| p)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Answer {
    voice: u64,
    emitter: Uuid,
    /// 0 clear .. 1.
    amount: f32,
    /// That of the straight way alone.
    direct: f32,
    /// Mean layers of the rays (log).
    layers: f32,
    /// The turn of the way found through a free point or a bounce, to
    /// remember for this sound.
    openings: Vec<Vec3>,
    /// Where the sound is heard from: the first turn of its way around
    /// (render space), and how far its direction goes there (0..1).
    heard: Option<(Vec3, f32)>,
    /// From the listener (m), and what the search for a way around did
    /// (log).
    distance: f32,
    search: Search,
    /// Where the sound is, and the listener (render space, log).
    at: Vec3,
    ear: Vec3,
}

/// What the search for a way around a sound did (log).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Search {
    /// Beyond [`DETOUR_RANGE`], not among the [`MAX_DETOURS`] nearest, or
    /// clear at its last measure.
    NotNear,
    /// Hardly muffled ([`DETOUR_FROM`]).
    Clear,
    /// The terrain rises over the way.
    UnderHill,
    /// The turns seen from the listener and from the source, and whether
    /// a clear way was found (through them, by a bounce or over an edge).
    Looked { ours: u8, theirs: u8, found: bool },
}

impl std::fmt::Display for Search {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Search::NotNear => write!(f, "not looked for: too far, not among the nearest, or clear before"),
            Search::Clear => write!(f, "not looked for: hardly muffled"),
            Search::UnderHill => write!(f, "not looked for: under a hill, the terrain unknown"),
            Search::Looked { ours, theirs, found } => write!(
                f,
                "{ours} turns seen from the listener, {theirs} from the source, {}",
                if *found { "a way found" } else { "none clear" }
            ),
        }
    }
}

/// What a measure found.
struct Measured {
    answers: Vec<Answer>,
    /// The openings found round the listener.
    openings: Vec<Vec3>,
}

/// What a measure cost (profile).
#[derive(Default)]
struct Stats {
    measures: u32,
    sounds: u32,
    blockers: u32,
    main: Duration,
    main_max: Duration,
    job: Duration,
    job_max: Duration,
    since: Option<Instant>,
}

/// The occlusion of the playing sounds, held by the scene.
pub struct SoundOcclusion {
    tx: Sender<(Measured, Duration)>,
    rx: Receiver<(Measured, Duration)>,
    /// A measure is in the job.
    waiting: bool,
    next: Option<Instant>,
    /// The amount last sent to the mixer, per voice.
    sent: HashMap<u64, f32>,
    /// The straight way's amount of the last measure, per voice.
    direct: HashMap<u64, f32>,
    /// The openings found round the listener and round each voice's
    /// source, and when.
    openings: Vec<(Vec3, Instant)>,
    source_openings: HashMap<u64, Vec<(Vec3, Instant)>>,
    /// Where the sounds of the last answers are heard from, with their
    /// emitters, for the sound manager (`sounds::heard`).
    heard: Vec<(u64, Uuid, Option<(Vec3, f32)>)>,
    /// How far the probes are turned.
    turn: f32,
    /// The terrain last sampled: where, when.
    ground: Option<(Vec3, Instant, Arc<Ground>)>,
    /// The last amount of each emitting object, and when.
    by_emitter: HashMap<Uuid, (f32, Instant)>,
    /// The amount and the search last logged per voice, and when.
    logged: HashMap<u64, (f32, Search, Instant)>,
    /// Log lines at info level (AURORA_DEMO_SOUND_OCCLUSION), else debug.
    verbose: bool,
    /// A summary every ten seconds (AURORA_PROFILE).
    profile: bool,
    stats: Stats,
    candidates: Vec<(usize, u64)>,
}

impl Default for SoundOcclusion {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        SoundOcclusion {
            tx,
            rx,
            waiting: false,
            next: None,
            sent: HashMap::new(),
            direct: HashMap::new(),
            openings: Vec::new(),
            source_openings: HashMap::new(),
            heard: Vec::new(),
            turn: 0.0,
            ground: None,
            by_emitter: HashMap::new(),
            logged: HashMap::new(),
            verbose: crate::demo::sound_occlusion::active(),
            profile: std::env::var_os("AURORA_PROFILE").is_some(),
            stats: Stats::default(),
            candidates: Vec::new(),
        }
    }
}

impl SoundOcclusion {
    /// The answers of the job: to the mixer, and to the log.
    fn apply(&mut self, engine: &aurora_audio::AudioEngine, audible: &[Audible], measured: Measured, now: Instant) {
        remember(&mut self.openings, measured.openings, now);
        for a in measured.answers {
            // (ended meanwhile)
            if !audible.iter().any(|s| s.voice == a.voice) {
                continue;
            }
            self.direct.insert(a.voice, a.direct);
            self.heard.push((a.voice, a.emitter, a.heard));
            if !a.openings.is_empty() {
                remember(self.source_openings.entry(a.voice).or_default(), a.openings, now);
            }
            if !a.emitter.is_nil() {
                self.by_emitter.insert(a.emitter, (a.amount, now));
            }
            let sent = self.sent.get(&a.voice).copied();
            let prev = sent.unwrap_or(0.0);
            let reached_end = (a.amount == 0.0 || a.amount == 1.0) && a.amount != prev;
            if (a.amount - prev).abs() >= SEND_STEP || reached_end {
                // recorded as sent only once the mixer has it: a dropped
                // command is resent at the next measure
                if engine.world_occlusion(a.voice, a.amount) {
                    self.sent.insert(a.voice, a.amount);
                }
            } else if sent.is_none() {
                self.sent.insert(a.voice, prev);
            }
            let due = self.logged.get(&a.voice).is_none_or(|(logged, search, at)| {
                ((a.amount - logged).abs() >= LOG_STEP || *search != a.search) && now.saturating_duration_since(*at) >= LOG_EVERY
            });
            if due {
                let level = if self.verbose { log::Level::Info } else { log::Level::Debug };
                log::log!(
                    level,
                    "sound occlusion: voice {} {:.2} ({:.1} layers, straight {:.2}, heard {:.2} from its way around{}; {:.1} m, {}) from {} at {:.1}, listener at {:.1}",
                    a.voice,
                    a.amount,
                    a.layers,
                    a.direct,
                    a.heard.map_or(0.0, |h| h.1),
                    a.heard.map_or(String::new(), |h| format!(" turning at {:.1}", h.0)),
                    a.distance,
                    a.search,
                    a.emitter,
                    a.at,
                    a.ear
                );
                self.logged.insert(a.voice, (a.amount, a.search, now));
            }
        }
    }

    fn summary(&mut self, now: Instant) {
        let s = &mut self.stats;
        let since = *s.since.get_or_insert(now);
        if !self.profile || now.duration_since(since) < SUMMARY_EVERY {
            return;
        }
        let n = s.measures.max(1);
        log::info!(
            "sound occlusion summary: {} measures, {:.1} sounds, {:.1} objects, main {:.0}/{:.0} us, job {:.0}/{:.0} us (mean/max)",
            s.measures,
            s.sounds as f32 / n as f32,
            s.blockers as f32 / n as f32,
            s.main.as_secs_f32() * 1e6 / n as f32,
            s.main_max.as_secs_f32() * 1e6,
            s.job.as_secs_f32() * 1e6 / n as f32,
            s.job_max.as_secs_f32() * 1e6,
        );
        *s = Stats {
            since: Some(now),
            ..Default::default()
        };
    }
}

impl Scene {
    /// Measure the occlusion of the playing world sounds and hand it to the
    /// mixer (every frame, after `SoundManager::update`; it measures ten
    /// times a second). `enabled`: Preferences › Sound, "Muffle sounds
    /// behind walls"; off, every sound is clear again.
    pub fn update_sound_occlusion(
        &mut self,
        world: &World,
        engine: Option<&aurora_audio::AudioEngine>,
        listener: Vec3,
        enabled: bool,
        now: Instant,
    ) {
        let Some(engine) = engine else {
            return;
        };
        // where the muffled sounds are heard from (the last answers'),
        // or every sound from where it is
        if enabled {
            for (voice, emitter, heard) in self.sound_occlusion.heard.drain(..) {
                self.sounds.heard.set(voice, emitter, heard, now);
            }
            // (the sounds that ended)
            if !self.sounds.heard.is_empty() {
                let sounds = &mut self.sounds;
                let playing: Vec<u64> = sounds.audible().iter().map(|a| a.voice).collect();
                sounds.heard.retain(|v| playing.contains(&v));
            }
        } else {
            self.sound_occlusion.heard.clear();
            self.sounds.heard.clear();
        }
        let occ = &mut self.sound_occlusion;
        let audible = self.sounds.audible();
        while let Ok((measured, job)) = occ.rx.try_recv() {
            occ.waiting = false;
            occ.stats.job += job;
            occ.stats.job_max = occ.stats.job_max.max(job);
            if enabled {
                occ.apply(engine, audible, measured, now);
            }
        }
        if !enabled {
            for (voice, amount) in occ.sent.drain() {
                if amount > 0.0 {
                    engine.world_occlusion(voice, 0.0);
                }
            }
            occ.by_emitter.clear();
            occ.logged.clear();
            occ.direct.clear();
            occ.openings.clear();
            occ.source_openings.clear();
            occ.ground = None;
            return;
        }
        // a sound an object starts again: muffled from its first sample
        // (and heard from where it was: `sounds::heard`); a sound never
        // measured: measured at once
        for a in audible {
            if occ.sent.contains_key(&a.voice) {
                continue;
            }
            match occ.by_emitter.get(&a.emitter) {
                Some(&(amount, _)) => {
                    if amount <= 0.0 || engine.world_occlusion(a.voice, amount) {
                        occ.sent.insert(a.voice, amount);
                    }
                }
                None => occ.next = None,
            }
        }
        if occ.waiting || occ.next.is_some_and(|t| now < t) {
            return;
        }
        occ.next = Some(now + PERIOD);
        occ.sent.retain(|v, _| audible.iter().any(|a| a.voice == *v));
        occ.logged.retain(|v, _| audible.iter().any(|a| a.voice == *v));
        occ.direct.retain(|v, _| audible.iter().any(|a| a.voice == *v));
        occ.source_openings.retain(|v, _| audible.iter().any(|a| a.voice == *v));
        occ.openings.retain(|(_, at)| now.duration_since(*at) < OPENING_MEMORY);
        for o in occ.source_openings.values_mut() {
            o.retain(|(_, at)| now.duration_since(*at) < OPENING_MEMORY);
        }
        occ.turn = (occ.turn + GOLDEN) % std::f32::consts::TAU;
        occ.by_emitter.retain(|_, (_, at)| now.duration_since(*at) < EMITTER_MEMORY);
        occ.summary(now);
        if audible.is_empty() {
            return;
        }
        let started = Instant::now();
        let audible: Vec<Audible> = audible.iter().take(MAX_SOUNDS).copied().collect();
        let mut candidates = std::mem::take(&mut self.sound_occlusion.candidates);
        let request = self.occlusion_request(world, listener, &audible, now, &mut candidates);
        let occ = &mut self.sound_occlusion;
        occ.candidates = candidates;
        if !request.ground.heights.is_empty() && occ.ground.as_ref().is_none_or(|g| !Arc::ptr_eq(&g.2, &request.ground)) {
            occ.ground = Some((listener, now, request.ground.clone()));
        }
        let main = started.elapsed();
        occ.stats.measures += 1;
        occ.stats.sounds += request.sounds.len() as u32;
        occ.stats.blockers += request.blockers.len() as u32;
        occ.stats.main += main;
        occ.stats.main_max = occ.stats.main_max.max(main);
        occ.waiting = true;
        let tx = occ.tx.clone();
        self.jobs.run(move || {
            let started = Instant::now();
            let measured = measure(&request);
            let _ = tx.send((measured, started.elapsed()));
        });
    }

    /// Gather what the job needs for `audible` heard at `listener`.
    fn occlusion_request(
        &self,
        world: &World,
        listener: Vec3,
        audible: &[Audible],
        now: Instant,
        candidates: &mut Vec<(usize, u64)>,
    ) -> Request {
        let occ = &self.sound_occlusion;
        // the sounds that look for a way around: muffled (or not measured
        // yet) and near, the nearest
        let mut near: Vec<(usize, f32)> = audible
            .iter()
            .enumerate()
            .map(|(k, a)| (k, a.pos.distance(listener)))
            .filter(|&(k, d)| d <= DETOUR_RANGE && occ.direct.get(&audible[k].voice).is_none_or(|a| *a >= DETOUR_FROM))
            .collect();
        near.sort_by(|a, b| a.1.total_cmp(&b.1));
        near.truncate(MAX_DETOURS);
        let sounds: Vec<SoundRays> = audible
            .iter()
            .enumerate()
            .map(|(k, a)| SoundRays {
                voice: a.voice,
                emitter: a.emitter,
                from: listener,
                to: a.pos,
                bends: bends(listener, a.pos),
                terrain: terrain_blocks(listener, a.pos, |p| world.ground_height(p)),
                detour: near.iter().any(|(j, _)| *j == k).then(|| {
                    // (those still near it: a region crossing shifts the
                    // source, not what was remembered)
                    occ.source_openings
                        .get(&a.voice)
                        .map(|o| {
                            o.iter()
                                .rev()
                                .map(|(p, _)| *p)
                                .filter(|p| p.distance(a.pos) <= SOURCE_PROBE_RANGE + 1.0)
                                .take(MAX_OPENINGS)
                                .collect()
                        })
                        .unwrap_or_default()
                }),
            })
            .collect();
        let segments: Vec<(Vec3, Vec3)> = sounds.iter().map(|s| (s.from, s.to)).collect();
        // (the bent rays stay within their zone of the straight one)
        let pad = sounds.iter().map(|s| zone_radius(s.from.distance(s.to))).fold(0.0, f32::max) + 0.05;
        self.pick.segment_candidates(&segments, pad, candidates);
        let roots: Vec<Option<usize>> = audible
            .iter()
            .map(|a| world.objects.index_of_uuid(&a.emitter).map(|i| linkset_root(world, i)))
            .collect();
        let own = |idx: usize| {
            let root = linkset_root(world, idx);
            roots
                .iter()
                .enumerate()
                .filter(|(_, r)| **r == Some(root))
                .fold(0u64, |m, (k, _)| m | (1 << k))
        };
        let mut blockers = Vec::new();
        let mut taken = HashSet::new();
        for &(idx, bits) in candidates.iter() {
            let own = own(idx);
            let bits = bits & !own;
            if bits == 0 {
                continue;
            }
            if let Some(mut b) = self.blocker(world, idx, now, bits, own) {
                let shell = shells(&b, audible);
                b.own |= shell;
                b.sounds &= !shell;
                blockers.push(b);
                taken.insert(idx);
            }
        }
        let (mut openings, mut probes, mut ground) = (Vec::new(), Vec::new(), Arc::new(Ground::default()));
        if !near.is_empty() {
            // what stands round the listener, for the ways around
            let mut pool = Vec::new();
            self.pick.sphere_candidates(listener, POOL_RANGE, POOL_MIN_RADIUS, &mut pool);
            if pool.len() > MAX_POOL {
                // (first all those the probes reach, round the listener and
                // round the sounds that look for a way: a door is small;
                // then the largest farther away, walls before chairs)
                let reach = |c: Vec3, r: f32| {
                    c.distance(listener) - r <= PROBE_RANGE + 1.0
                        || near
                            .iter()
                            .any(|(k, _)| c.distance(audible[*k].pos) - r <= SOURCE_PROBE_RANGE + 1.0)
                };
                for c in pool.iter_mut() {
                    c.1 = self
                        .gpu
                        .get(c.0)
                        .map_or(0.0, |g| g.radius + if reach(g.center, g.radius) { POOL_RANGE } else { 0.0 });
                }
                pool.select_nth_unstable_by(MAX_POOL - 1, |a, b| b.1.total_cmp(&a.1));
                pool.truncate(MAX_POOL);
            }
            for (idx, _) in pool {
                if !taken.contains(&idx)
                    && let Some(mut b) = self.blocker(world, idx, now, 0, own(idx))
                {
                    b.own |= shells(&b, audible);
                    blockers.push(b);
                }
            }
            openings = occ
                .openings
                .iter()
                .rev()
                .map(|(p, _)| *p)
                .filter(|p| p.distance(listener) <= PROBE_RANGE + 1.0)
                .take(MAX_OPENINGS)
                .collect();
            probes = probe_dirs(occ.turn);
            // (sampled again once the listener moved, or now and then: the
            // terrain may change)
            let fresh = occ
                .ground
                .as_ref()
                .filter(|(at, when, _)| at.distance(listener) <= GROUND_STEP * 0.5 && now.saturating_duration_since(*when) < GROUND_EVERY);
            ground = match fresh {
                Some((_, _, g)) => g.clone(),
                None => Arc::new(Ground::sample(listener, POOL_RANGE, |p| world.ground_height(p))),
            };
        }
        Request {
            sounds,
            blockers,
            openings,
            probes,
            ground,
        }
    }

    /// Object `idx` as a blocker of the sounds `sounds`, played by `own`.
    fn blocker(&self, world: &World, idx: usize, now: Instant, sounds: u64, own: u64) -> Option<Blocker> {
        let g = self.gpu.get(idx)?;
        Some(Blocker {
            surface: self.sound_surface(world, idx, now)?,
            center: g.center,
            radius: g.radius,
            sounds,
            own,
        })
    }

    /// Object `idx` as a surface that stops or reflects sound: its drawn
    /// faces, transform and shared geometry. `None` for what never does
    /// (HUDs, avatars, what they wear, rigged meshes, hidden objects, trees
    /// and grass, every face at alpha 0) and while its geometry is not
    /// ready.
    pub(super) fn sound_surface(&self, world: &World, idx: usize, now: Instant) -> Option<Surface> {
        let masks = &self.textures.pick_masks;
        self.surface_of(world, idx, now, |pass, tex| !see_through(pass, masks.get(&tex).map(|m| m.open())))
    }

    /// `sound_surface` with the drawn faces `keep` retains, by their pass
    /// and their texture.
    fn surface_of(&self, world: &World, idx: usize, now: Instant, keep: impl Fn(Pass, Uuid) -> bool) -> Option<Surface> {
        let (g, o) = (self.gpu.get(idx)?, world.objects.get(idx)?);
        if g.hud
            || g.is_avatar
            || g.rigged
            || g.owner_avatar.is_some()
            || g.parcel_hidden
            || g.hidden
            || super::plants::plant_face(o).is_some()
        {
            return None;
        }
        let faces = g
            .faces
            .iter()
            .filter(|f| f.pass != Pass::Hidden && f.te_index < 64)
            .filter(|f| keep(f.pass, f.tex_id))
            .fold(0u64, |m, f| m | (1 << f.te_index));
        if faces == 0 {
            return None;
        }
        let key = g.geom?;
        let geom = self.geom_ready(&key)?;
        let (pos, rot, _) = Self::object_transform(world, idx, now, 0)?;
        let model = self.drawn_model(g, o, world.visual_scale_at(idx, now), Some(key), pos, rot);
        Some(Surface {
            geom,
            inv: model.inverse(),
            faces,
            hierarchy: !matches!(key, GeomKey::Prim { .. }),
        })
    }
}

impl Scene {
    /// How far along `from`..`to` (metres from `from`) the first wall
    /// stands; None when the way is free. Every drawn face counts, a fence
    /// or leaves that let a sound through too (they hide the avatar), and
    /// the terrain; avatars and what they wear never do. The Shape
    /// Studio's camera keeps out of walls with it (MCD Next's wall check).
    /// On the main thread: a few objects, a few times a second, and no
    /// face hierarchy is built here (`nearest_hit_from`).
    pub fn segment_block(&self, world: &World, from: Vec3, to: Vec3, now: Instant) -> Option<f32> {
        let mut candidates = Vec::new();
        self.pick.segment_candidates(&[(from, to)], 0.05, &mut candidates);
        let wall = candidates
            .iter()
            .filter_map(|&(idx, _)| {
                let surface = self.surface_of(world, idx, now, |_, _| true)?;
                nearest_hit_from(&surface, from, to - from, true, Some(&self.jobs))
            })
            .reduce(f32::min);
        // the land, for the camera: from the very start of the way to its
        // end (a sound's way leaves both ends out), the eye kept a little
        // above it; not from a point already down in it
        let land = |p: Vec3| world.ground_height(p);
        let open = land(from).is_none_or(|z| z <= from.z - CAMERA_CLEARANCE);
        let hidden = |end: Vec3| open && terrain_over(from, end, 0.0, -CAMERA_CLEARANCE, land);
        let ground = hidden(to).then(|| {
            // where the land first hides the way, to a few centimetres
            let (mut lo, mut hi) = (0.0f32, 1.0f32);
            for _ in 0..10 {
                let mid = (lo + hi) * 0.5;
                if hidden(from.lerp(to, mid)) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            hi
        });
        let share = wall.into_iter().chain(ground).reduce(f32::min)?;
        Some(from.distance(to) * share)
    }
}

/// A face drawn in `pass` with a texture whose share of holes is `open`
/// (its pick mask's; none: no transparent texel, or not loaded yet) lets
/// sound through: it is drawn with its texture's transparency and at least
/// [`SEE_THROUGH_OPEN`] of that texture is holes (leaves, a fence, a grate,
/// a net). A stone texture with a stray alpha channel, a face only tinted
/// see-through over a solid texture (glass), or one drawn opaque still stops
/// it.
fn see_through(pass: Pass, open: Option<f32>) -> bool {
    matches!(pass, Pass::Mask | Pass::MaskTwoSided | Pass::Blend) && open.is_some_and(|o| o >= SEE_THROUGH_OPEN)
}

/// The share of holes from which a texture drawn with them lets sound
/// through.
const SEE_THROUGH_OPEN: f32 = 0.1;

/// The sounds of `audible` playing inside `b`, when it is small
/// ([`SHELL_RADIUS`]): inside its box, not only its bounding sphere (a wall
/// block with a radio before it still muffles it).
fn shells(b: &Blocker, audible: &[Audible]) -> u64 {
    if b.radius > SHELL_RADIUS {
        return 0;
    }
    let (min, max) = (b.surface.geom.min, b.surface.geom.max);
    audible.iter().take(64).enumerate().fold(0u64, |m, (k, a)| {
        let q = b.surface.inv.transform_point3(a.pos);
        if q.cmpge(min).all() && q.cmple(max).all() {
            m | (1 << k)
        } else {
            m
        }
    })
}

/// The root of the linkset of object `idx`.
fn linkset_root(world: &World, mut idx: usize) -> usize {
    for _ in 0..64 {
        let Some(o) = world.objects.get(idx) else { break };
        if o.parent_id == 0 {
            break;
        }
        match world.objects.parent_of(o) {
            Some(parent) => idx = parent,
            None => break,
        }
    }
    idx
}

/// The terrain (`ground`: its height under a point) rises above the
/// segment `from`..`to`, away from its ends.
fn terrain_blocks(from: Vec3, to: Vec3, ground: impl Fn(Vec3) -> Option<f32>) -> bool {
    terrain_over(from, to, 1.5, TERRAIN_MARGIN, ground)
}

/// Whether the land comes more than `margin` over the segment, its first and
/// last `edge` m left out.
fn terrain_over(from: Vec3, to: Vec3, edge: f32, margin: f32, ground: impl Fn(Vec3) -> Option<f32>) -> bool {
    let len = from.distance(to);
    if len <= 2.0 * edge {
        return false;
    }
    let steps = (((len - 2.0 * edge) / TERRAIN_STEP).ceil() as usize).clamp(1, TERRAIN_SAMPLES);
    (0..=steps).any(|i| {
        let p = from.lerp(to, (edge + (len - 2.0 * edge) * i as f32 / steps as f32) / len);
        ground(p).is_some_and(|z| z > p.z + margin)
    })
}

/// How far the ring of rays reaches beside the middle of a way `len` m long.
fn zone_radius(len: f32) -> f32 {
    (0.5 * (WAVELENGTH * len.max(0.0)).sqrt()).clamp(ZONE.0, ZONE.1)
}

/// Where the rays from `from` to `to` bend: the middle (the straight one),
/// then a ring around it, flattened ([`ZONE_HIGH`]).
fn bends(from: Vec3, to: Vec3) -> [Vec3; RAYS] {
    let mid = (from + to) * 0.5;
    let axis = (to - from).normalize_or(Vec3::X);
    let side = axis.cross(Vec3::Z).normalize_or(axis.any_orthonormal_vector());
    let up = side.cross(axis);
    let r = zone_radius(from.distance(to));
    let (wide, high) = (r, r.min(ZONE_HIGH));
    std::array::from_fn(|i| {
        if i == 0 {
            return mid;
        }
        let a = (i - 1) as f32 * std::f32::consts::TAU / (RAYS - 1) as f32;
        mid + side * (a.cos() * wide) + up * (a.sin() * high)
    })
}

/// The probes' directions, turned by `turn` (radians): a ring at each of
/// [`PROBE_HEIGHTS`], one after the other.
fn probe_dirs(turn: f32) -> Vec<Vec3> {
    let mut dirs = Vec::with_capacity(PROBE_AZIMUTHS * PROBE_HEIGHTS.len());
    for &z in &PROBE_HEIGHTS {
        let flat = (1.0 - z * z).sqrt();
        for i in 0..PROBE_AZIMUTHS {
            let a = turn + i as f32 * std::f32::consts::TAU / PROBE_AZIMUTHS as f32;
            dirs.push(Vec3::new(a.cos() * flat, a.sin() * flat, z));
        }
    }
    dirs
}

/// The openings `found` added to those remembered in `list` (the newest
/// kept of those close together, and the newest few).
fn remember(list: &mut Vec<(Vec3, Instant)>, found: Vec<Vec3>, now: Instant) {
    for p in found {
        list.retain(|(q, _)| q.distance(p) > OPENING_APART);
        list.push((p, now));
    }
    let most = MAX_OPENINGS * 2;
    if list.len() > most {
        list.drain(..list.len() - most);
    }
}

/// The occlusion of every sound of `request` (in the job).
fn measure(request: &Request) -> Measured {
    // the turns seen from the listener (its free probes), and those of the
    // ways found lately
    let ours = match request.sounds.first() {
        Some(s) if !request.probes.is_empty() && request.sounds.iter().any(|s| s.detour.is_some()) => {
            free_points(&request.blockers, &request.ground, 0, s.from, &request.probes, PROBE_RANGE)
        }
        _ => Turns::default(),
    };
    let mut found = Vec::new();
    let answers = request
        .sounds
        .iter()
        .enumerate()
        .map(|(k, s)| {
            let bit = 1u64 << k;
            let mut straight = ray_hits(&request.blockers, bit, s.from, None, s.to);
            let rays: [u32; RAYS] = std::array::from_fn(|i| match i {
                0 => (u32::from(s.terrain) + layers_of(&mut straight)).min(FULL_LAYERS),
                _ => ray_layers(&request.blockers, bit, s.from, Some(s.bends[i]), s.to, s.terrain),
            });
            let layers = rays.iter().sum::<u32>() as f32 / RAYS as f32;
            let mut direct = (layers / FULL_LAYERS as f32).min(1.0);
            if rays[0] == 0 {
                direct = direct.min(IN_SIGHT_MAX);
            }
            let mut amount = direct;
            let mut heard = None;
            let mut theirs_found = Vec::new();
            let mut search = match &s.detour {
                None => Search::NotNear,
                Some(_) if direct < DETOUR_FROM => Search::Clear,
                Some(_) if s.terrain && request.ground.heights.is_empty() => Search::UnderHill,
                Some(_) => Search::Looked {
                    ours: 0,
                    theirs: 0,
                    found: false,
                },
            };
            // (under a hill, only with the terrain known: the ways around
            // must not go through it)
            if let Some(remembered) = &s.detour
                && direct >= DETOUR_FROM
                && !(s.terrain && request.ground.heights.is_empty())
            {
                let theirs = if request.probes.is_empty() {
                    Turns::default()
                } else {
                    free_points(&request.blockers, &request.ground, bit, s.to, &request.probes, SOURCE_PROBE_RANGE)
                };
                let remembered: Vec<Vec3> = remembered.iter().chain(&request.openings).copied().take(MAX_OPENINGS).collect();
                let through = detour(
                    &request.blockers,
                    &request.ground,
                    bit,
                    s.from,
                    s.to,
                    (&ours, &theirs, &remembered),
                    direct,
                );
                if let Some((_, turn)) = through {
                    // (remembered for this sound and round the listener)
                    theirs_found.push(turn);
                    found.push(turn);
                }
                let limit = through.map_or(direct, |t| t.0.min(direct));
                let over = over_the_edge(&request.blockers, &request.ground, bit, s.from, s.to, &straight, limit);
                search = Search::Looked {
                    ours: ours.len().min(255) as u8,
                    theirs: theirs.len().min(255) as u8,
                    found: over.or(through).is_some(),
                };
                if let Some((around, turn)) = over.or(through) {
                    let reach = ((DETOUR_RANGE - s.from.distance(s.to)) / DETOUR_FADE).clamp(0.0, 1.0);
                    let way = direct + (around - direct) * reach;
                    amount = amount.min(way);
                    heard = heard_from(direct, way).map(|pull| (turn, pull));
                }
            }
            Answer {
                voice: s.voice,
                emitter: s.emitter,
                amount,
                direct,
                layers,
                openings: theirs_found,
                heard,
                distance: s.from.distance(s.to),
                search,
                at: s.to,
                ear: s.from,
            }
        })
        .collect();
    Measured { answers, openings: found }
}

/// The layers between `from` and `to` (bending at `bend`), at most
/// `FULL_LAYERS`.
fn ray_layers(blockers: &[Blocker], bit: u64, from: Vec3, bend: Option<Vec3>, to: Vec3, terrain: bool) -> u32 {
    let mut hits = ray_hits(blockers, bit, from, bend, to);
    (u32::from(terrain) + layers_of(&mut hits)).min(FULL_LAYERS)
}

/// The layers of `hits` (distance along the ray, blocker), sorted: a
/// crossing farther than [`LAYER_GAP`] from the one before (than
/// [`OBJECT_GAP`] when it belongs to another object) starts a new one.
fn layers_of(hits: &mut [(f32, u32)]) -> u32 {
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut count = 0;
    let mut last: Option<(f32, u32)> = None;
    for &(t, object) in hits.iter() {
        let gap = |other: u32| if other == object { LAYER_GAP } else { OBJECT_GAP };
        if last.is_none_or(|(lt, lo)| t - lt > gap(lo)) {
            count += 1;
        }
        last = Some((t, object));
    }
    count
}

/// Where the way from `from` to `to` (bending at `bend`) crosses drawn
/// surfaces of the blockers of sound `bit`: the distances along it (m)
/// and the blocker crossed, unsorted.
fn ray_hits(blockers: &[Blocker], bit: u64, from: Vec3, bend: Option<Vec3>, to: Vec3) -> Vec<(f32, u32)> {
    let (mut hits, mut ts) = (Vec::new(), Vec::new());
    for (j, b) in blockers.iter().enumerate().filter(|(_, b)| b.sounds & bit != 0) {
        ts.clear();
        match bend {
            None => crossing_points(&b.surface, from, to, (END_GAP, END_GAP), 0.0, &mut ts),
            Some(m) => {
                // (a surface right at the bend counts on the first leg)
                crossing_points(&b.surface, from, m, (END_GAP, -SAME_PLACE), 0.0, &mut ts);
                crossing_points(&b.surface, m, to, (0.0, END_GAP), from.distance(m), &mut ts);
            }
        }
        hits.extend(ts.iter().map(|t| (*t, j as u32)));
    }
    hits
}

/// The occlusion of the best way over or round the edge of what stands in
/// the straight way from `from` to `to`, which it crosses at `hits` (m
/// from `from`): from just before the first crossing and just past the
/// last, points ever higher, then ever farther to either side
/// ([`EDGE_STEPS`]), until one sees both ends. The sound of a billboard on
/// a roof, heard from the street below, comes over the roof's edge.
/// Only a way that muffles less than `limit` is looked for.
fn over_the_edge(
    blockers: &[Blocker],
    ground: &Ground,
    bit: u64,
    from: Vec3,
    to: Vec3,
    hits: &[(f32, u32)],
    limit: f32,
) -> Option<(f32, Vec3)> {
    let axis = (to - from).normalize_or(Vec3::X);
    let side = axis.cross(Vec3::Z).normalize_or(axis.any_orthonormal_vector());
    // (before the first crossing and past the last, up and to either
    // side; over a hill's crest, up)
    let mut bases: Vec<(Vec3, &[Vec3])> = Vec::new();
    let round = [Vec3::Z, side, -side];
    if let (Some(first), Some(last)) = (hits.iter().map(|h| h.0).reduce(f32::min), hits.iter().map(|h| h.0).reduce(f32::max)) {
        bases.push((from + axis * (first - EDGE_BEFORE), &round));
        bases.push((from + axis * (last + EDGE_BEFORE), &round));
    }
    if let Some(crest) = ground.crest(from, to) {
        bases.push((crest, &round[..1]));
    }
    let mut best: Option<(f32, Vec3)> = None;
    for (base, dirs) in bases {
        for dir in dirs {
            for h in EDGE_STEPS {
                let p = base + *dir * h;
                let c = (DETOUR_BASE + DETOUR_PER_RADIAN * (p - from).angle_between(to - p)).min(DETOUR_MAX);
                if c >= best.map_or(limit, |b| b.0) {
                    continue;
                }
                let clear_of = |a: Vec3, b: Vec3, gaps| !ground.blocks(a, b) && clear(blockers, bit, a, b, gaps);
                if clear_of(from, p, (END_GAP, 0.0)) && clear_of(p, to, (0.0, END_GAP)) {
                    best = Some((c, p));
                    break;
                }
            }
        }
    }
    best
}

/// The segment `a`..`b` comes within the bounding sphere of `x`.
fn near_segment(x: &Blocker, a: Vec3, b: Vec3) -> bool {
    let ab = b - a;
    let t = ((x.center - a).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
    let r = x.radius * 1.05;
    (a + ab * t).distance_squared(x.center) <= r * r
}

/// Nothing but sound `bit`'s own objects between `a` and `b` (the ends'
/// `gaps` left out, m).
fn clear(blockers: &[Blocker], bit: u64, a: Vec3, b: Vec3, (gap_a, gap_b): (f32, f32)) -> bool {
    let len = a.distance(b);
    if len <= gap_a + gap_b {
        return true;
    }
    let dir = (b - a) / len;
    let (from, span) = (a + dir * gap_a, dir * (len - gap_a - gap_b));
    // (the first surface met is enough)
    blockers
        .iter()
        .filter(|x| x.own & bit == 0 && near_segment(x, from, from + span))
        .all(|x| nearest_hit(&x.surface, from, span, true).is_none())
}

/// The distance of the nearest surface along `dir` from `from`, within
/// `range` (sound `bit`'s own objects left out).
fn first_hit(blockers: &[Blocker], bit: u64, from: Vec3, dir: Vec3, range: f32) -> Option<f32> {
    let mut best = range;
    for x in blockers.iter().filter(|x| x.own & bit == 0) {
        let to = x.center - from;
        let along = to.dot(dir);
        let off = to.length_squared() - along * along;
        if off > x.radius * x.radius || along + x.radius < 0.0 || along - x.radius > best {
            continue;
        }
        if let Some(t) = nearest_hit(&x.surface, from, dir * best, true) {
            best *= t;
        }
    }
    (best < range).then_some(best)
}

/// The turns a way around may take from `origin`, by its probes along
/// `dirs` ([`probe_dirs`]) within `range`.
#[derive(Default)]
struct Turns {
    /// Points along the probes' free length, each seen from `origin` (not
    /// at the face of what a probe met: that is a bounce).
    free: Vec<Vec3>,
    /// Points just before what a probe met (a wall, a cliff, a hillside):
    /// where the sound may bounce.
    bounces: Vec<Vec3>,
    /// The free points by cell of [`SHARED`] m.
    cells: HashMap<(i32, i32, i32), Vec<Vec3>>,
}

impl Turns {
    fn len(&self) -> usize {
        self.free.len() + self.bounces.len()
    }

    fn cell(p: Vec3) -> (i32, i32, i32) {
        let c = (p / SHARED).floor();
        (c.x as i32, c.y as i32, c.z as i32)
    }

    /// One of the free points lies within [`SHARED`] m of `p`: `p` is in
    /// the space both sides see (bounces left out: the two faces of a thin
    /// wall are close and see nothing in common).
    fn near(&self, p: Vec3) -> bool {
        let (x, y, z) = Self::cell(p);
        (-1..=1).any(|i| {
            (-1..=1).any(|j| {
                (-1..=1).any(|k| {
                    self.cells
                        .get(&(x + i, y + j, z + k))
                        .is_some_and(|v| v.iter().any(|q| q.distance_squared(p) <= SHARED * SHARED))
                })
            })
        })
    }
}

/// The turns of the probes from `origin` along `dirs`, within `range`,
/// stopping at the blockers (sound `bit`'s own left out) and the terrain.
fn free_points(blockers: &[Blocker], ground: &Ground, bit: u64, origin: Vec3, dirs: &[Vec3], range: f32) -> Turns {
    let mut out = Turns {
        free: Vec::with_capacity(dirs.len() * FREE_AT.len()),
        bounces: Vec::with_capacity(dirs.len()),
        cells: HashMap::new(),
    };
    for d in dirs {
        let object = first_hit(blockers, bit, origin, *d, range);
        let reach = object.unwrap_or(range);
        let met = ground.hit(origin, *d, reach).or(object);
        let free = met.unwrap_or(reach) - FREE_SHORT;
        if free >= FREE_MIN {
            // (the last share at what it met is its bounce)
            let shares = if met.is_some() {
                &FREE_AT[..FREE_AT.len() - 1]
            } else {
                &FREE_AT[..]
            };
            out.free.extend(shares.iter().map(|share| origin + *d * (free * share)));
        }
        if met.is_some() && free > 0.0 {
            out.bounces.push(origin + *d * free);
        }
    }
    for p in &out.free {
        out.cells.entry(Turns::cell(*p)).or_default().push(*p);
    }
    out
}

/// How far a sound muffled `direct` by its straight way and `way` by its
/// way around is heard from the way's first turn (0..1), if at all.
fn heard_from(direct: f32, way: f32) -> Option<f32> {
    let pull = ((direct - way - HEARD_MARGIN) / HEARD_SPAN).clamp(0.0, 1.0);
    // (a rounding error's pull is none)
    (pull > 0.01).then_some(pull)
}

/// The occlusion of the cheapest clear way from `from` to `to` that
/// turns once or twice, below `limit`, and its first turn: through a
/// point `ours` (seen from `from`), `theirs` (seeing `to`), one of each, or
/// a `remembered` turn (both legs to test). The ways likely clear (their
/// turn near one seen from the other side, [`SHARED`]) are tried first,
/// each group cheapest first, at most [`MAX_LEGS`] legs tested.
fn detour(
    blockers: &[Blocker],
    ground: &Ground,
    bit: u64,
    from: Vec3,
    to: Vec3,
    (turns_ours, turns_theirs, remembered): (&Turns, &Turns, &[Vec3]),
    limit: f32,
) -> Option<(f32, Vec3)> {
    let cost = |way: &[Vec3]| {
        let bend: f32 = way.windows(3).map(|w| (w[1] - w[0]).angle_between(w[2] - w[1])).sum();
        (DETOUR_BASE + DETOUR_PER_RADIAN * bend).min(DETOUR_MAX)
    };
    // (a bounce: what the surface takes, and the longer way)
    let straight = from.distance(to).max(0.1);
    let bounce = |r: Vec3| {
        let longer = (from.distance(r) + r.distance(to)) / straight - 1.0;
        (REFLECT_BASE + REFLECT_PER_LENGTH * longer).min(DETOUR_MAX)
    };
    let (ours, theirs) = (&turns_ours.free, &turns_theirs.free);
    let (our_bounces, their_bounces) = (&turns_ours.bounces, &turns_theirs.bounces);
    // (likely clear first, then the cheapest; the way: 0 through one of
    // ours, 1 of theirs, 2 remembered, 3 one of each, 4 a bounce seen from
    // `from`, 5 one seeing `to`)
    let mut ways: Vec<(bool, f32, u8, usize, usize)> = Vec::new();
    ways.extend(
        ours.iter()
            .enumerate()
            .map(|(i, p)| (!turns_theirs.near(*p), cost(&[from, *p, to]), 0, i, 0)),
    );
    ways.extend(
        theirs
            .iter()
            .enumerate()
            .map(|(j, q)| (!turns_ours.near(*q), cost(&[from, *q, to]), 1, j, 0)),
    );
    ways.extend(remembered.iter().enumerate().map(|(k, r)| (false, cost(&[from, *r, to]), 2, k, 0)));
    ways.extend(
        our_bounces
            .iter()
            .enumerate()
            .map(|(i, r)| (!turns_theirs.near(*r), bounce(*r), 4, i, 0)),
    );
    ways.extend(
        their_bounces
            .iter()
            .enumerate()
            .map(|(j, r)| (!turns_ours.near(*r), bounce(*r), 5, j, 0)),
    );
    for (i, p) in ours.iter().enumerate() {
        for (j, q) in theirs.iter().enumerate() {
            if p.distance_squared(*q) <= PAIR_REACH * PAIR_REACH {
                ways.push((true, cost(&[from, *p, *q, to]), 3, i, j));
            }
        }
    }
    ways.retain(|w| w.1 < limit);
    ways.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let legs = std::cell::Cell::new(0usize);
    let leg = |a: Vec3, b: Vec3, gaps: (f32, f32)| {
        legs.set(legs.get() + 1);
        !ground.blocks(a, b) && clear(blockers, bit, a, b, gaps)
    };
    let mut best: Option<(f32, Vec3)> = None;
    for (_, c, kind, i, j) in ways {
        if best.is_some_and(|b| c >= b.0) {
            continue;
        }
        if legs.get() >= MAX_LEGS {
            break;
        }
        let (found, turn) = match kind {
            0 => (leg(ours[i], to, (0.0, END_GAP)), ours[i]),
            1 => (leg(from, theirs[i], (END_GAP, 0.0)), theirs[i]),
            2 => (
                leg(from, remembered[i], (END_GAP, 0.0)) && leg(remembered[i], to, (0.0, END_GAP)),
                remembered[i],
            ),
            3 => (leg(ours[i], theirs[j], (0.0, 0.0)), ours[i]),
            4 => (leg(our_bounces[i], to, (0.0, END_GAP)), our_bounces[i]),
            _ => (leg(from, their_bounces[i], (END_GAP, 0.0)), their_bounces[i]),
        };
        if found {
            best = Some((c, turn));
        }
    }
    best
}

/// Where the segment crosses drawn surfaces of `b`, the `gaps` at its
/// ends left out (m; below 0, a little past the end): the distances from
/// `from` (m), plus `offset`, pushed onto `out`.
fn crossing_points(b: &Surface, from: Vec3, to: Vec3, (gap_from, gap_to): (f32, f32), offset: f32, out: &mut Vec<f32>) {
    let len = from.distance(to);
    if len <= gap_from.max(0.0) + gap_to.max(0.0) || len <= 1e-6 {
        return;
    }
    let range = (gap_from / len, 1.0 - gap_to / len);
    // (the segment's parameter is the same in both spaces: the direction
    // is not normalized)
    let o = b.inv.transform_point3(from);
    let d = b.inv.transform_vector3(to - from);
    if !ray_box(o, d, b.geom.min, b.geom.max).is_some_and(|near| near < range.1) {
        return;
    }
    let start = out.len();
    for (face, f) in b.geom.pick_faces.iter().enumerate() {
        let Some(f) = f.as_ref().filter(|_| face < 64 && b.faces & (1 << face) != 0) else {
            continue;
        };
        if b.hierarchy && f.indices.len() >= MIN_TRIANGLES * 3 {
            f.accel
                .get_or_build(&f.positions, &f.indices)
                .crossings(&f.positions, &f.indices, o, d, range, out);
            continue;
        }
        for tri in f.indices.as_chunks::<3>().0 {
            let p = |i: u16| f.positions.get(i as usize).map(|p| Vec3::from_array(*p));
            let (Some(p0), Some(p1), Some(p2)) = (p(tri[0]), p(tri[1]), p(tri[2])) else {
                continue;
            };
            if let Some(h) = ray_triangle(o, d, p0, p1, p2, true)
                && h.t > range.0
                && h.t < range.1
            {
                out.push(h.t);
            }
        }
    }
    for t in &mut out[start..] {
        *t = offset + *t * len;
    }
}

/// Where the segment `from`..`from + span` first meets a drawn surface of
/// `s`, as a share of `span` (0..1); `two_sided`: back faces too, else
/// front faces only, as they are drawn. For a background job: a large
/// face's hierarchy is built here if it is not there yet.
pub(super) fn nearest_hit(s: &Surface, from: Vec3, span: Vec3, two_sided: bool) -> Option<f32> {
    nearest_hit_from(s, from, span, two_sided, None)
}

/// `nearest_hit` for a caller on a frame, which passes `jobs`: a hierarchy
/// is never built there. It is asked from a worker, and until then the
/// face's triangles are tried one by one, as for a mouse pick
/// (`PickAccel::for_ray`).
pub(super) fn nearest_hit_from(s: &Surface, from: Vec3, span: Vec3, two_sided: bool, jobs: Option<&super::jobs::Jobs>) -> Option<f32> {
    // (the segment's parameter is the same in both spaces)
    let o = s.inv.transform_point3(from);
    let d = s.inv.transform_vector3(span);
    if !ray_box(o, d, s.geom.min, s.geom.max).is_some_and(|near| near < 1.0) {
        return None;
    }
    let mut best = 1.0f32;
    for (face, f) in s.geom.pick_faces.iter().enumerate() {
        let Some(f) = f.as_ref().filter(|_| face < 64 && s.faces & (1 << face) != 0) else {
            continue;
        };
        if s.hierarchy && f.indices.len() >= MIN_TRIANGLES * 3 {
            let accel = match jobs {
                Some(jobs) => f.accel.for_ray(jobs, &s.geom, face),
                None => Some(f.accel.get_or_build(&f.positions, &f.indices)),
            };
            if let Some(accel) = accel {
                best = accel.nearest(&f.positions, &f.indices, o, d, two_sided, best);
                continue;
            }
        }
        for tri in f.indices.as_chunks::<3>().0 {
            let p = |i: u16| f.positions.get(i as usize).map(|p| Vec3::from_array(*p));
            let (Some(p0), Some(p1), Some(p2)) = (p(tri[0]), p(tri[1]), p(tri[2])) else {
                continue;
            };
            if let Some(h) = ray_triangle(o, d, p0, p1, p2, two_sided)
                && h.t > 0.0
                && h.t < best
            {
                best = h.t;
            }
        }
    }
    (best < 1.0).then_some(best)
}

#[cfg(test)]
mod tests {
    use super::super::picking::{PickFace, tests::scene_with_two_objects};
    use super::*;

    /// A sound at `at` played by `emitter`, heard from the origin of the
    /// two objects' row (x = 0): its amount.
    fn amount(world: &World, scene: &Scene, at: Vec3, emitter: Uuid) -> f32 {
        amount_ways(world, scene, at, emitter, false)
    }

    /// The same, `around`: with the ways around a muffled sound.
    fn amount_ways(world: &World, scene: &Scene, at: Vec3, emitter: Uuid, around: bool) -> f32 {
        let audible = [Audible {
            voice: 1,
            pos: at,
            emitter,
        }];
        let mut candidates = Vec::new();
        let mut request = scene.occlusion_request(world, Vec3::new(0.0, 0.0, 50.0), &audible, Instant::now(), &mut candidates);
        // (the straight way and its ring alone: the ways around have their
        // own tests)
        for s in request.sounds.iter_mut().filter(|_| !around) {
            s.detour = None;
        }
        measure(&request).answers[0].amount
    }

    /// The two objects of `scene_with_two_objects` (a square at x = 2.5
    /// and one at x = 6.5, facing the origin) in the pick index: walls
    /// 20 m wide and high.
    fn indexed() -> (World, Scene, usize, usize) {
        indexed_at(Vec3::new(1.0, 20.0, 20.0))
    }

    /// The same, the squares `scale` large.
    fn indexed_at(scale: Vec3) -> (World, Scene, usize, usize) {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        for idx in [front, back] {
            let o = world.objects.get_mut(idx).unwrap();
            o.scale = scale;
            scene.gpu[idx].center = o.position;
            scene.gpu[idx].radius = scale.length() * 0.5;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        (world, scene, front, back)
    }

    #[test]
    fn walls_between_count_in_layers() {
        let (world, scene, _, _) = indexed();
        let nobody = Uuid::from_u128(0x5);
        // nothing between
        assert_eq!(amount(&world, &scene, Vec3::new(2.0, 0.0, 50.0), nobody), 0.0);
        // one wall, then two
        assert_eq!(amount(&world, &scene, Vec3::new(5.0, 0.0, 50.0), nobody), 0.5);
        assert_eq!(amount(&world, &scene, Vec3::new(9.0, 0.0, 50.0), nobody), 1.0);
        // by the edge of the near wall: some of the rays get past it
        let edge = amount(&world, &scene, Vec3::new(5.0, 20.0, 50.0), nobody);
        assert!(edge > 0.0 && edge < 0.5, "{edge}");
    }

    #[test]
    fn leaves_and_fences_let_sound_through_and_glass_does_not() {
        // a texture with holes, drawn with them: the sound goes through
        for pass in [Pass::Mask, Pass::MaskTwoSided, Pass::Blend] {
            assert!(see_through(pass, Some(0.5)));
            assert!(see_through(pass, Some(SEE_THROUGH_OPEN)));
        }
        // a stray alpha channel, tinted glass over a solid texture (no
        // mask), or a face drawn opaque: not
        assert!(!see_through(Pass::Blend, Some(0.01)));
        assert!(!see_through(Pass::Blend, None));
        assert!(!see_through(Pass::Opaque, Some(0.5)));
        assert!(!see_through(Pass::OpaqueTwoSided, Some(0.5)));
        // the near wall drawn as foliage: only the far one is left
        let (world, mut scene, front, _) = indexed();
        let leaves = Uuid::from_u128(0x1eaf);
        // (half of its texels holes)
        let rgba: Vec<u8> = (0..16).flat_map(|i| [0, 0, 0, if i % 2 == 0 { 255 } else { 0 }]).collect();
        let mask = super::super::textures::PickMask::from_rgba(4, 4, &rgba).unwrap();
        scene.textures.pick_masks.insert(leaves, mask);
        for f in &mut scene.gpu[front].faces {
            f.pass = Pass::MaskTwoSided;
            f.tex_id = leaves;
        }
        let nobody = Uuid::from_u128(0x5);
        assert_eq!(amount(&world, &scene, Vec3::new(5.0, 0.0, 50.0), nobody), 0.0);
        assert_eq!(amount(&world, &scene, Vec3::new(9.0, 0.0, 50.0), nobody), 0.5);
        // the Shape Studio's camera does not see through it: it is stopped
        // by the leaves as by the wall they stand for
        let (ear, behind) = (Vec3::new(0.0, 0.0, 50.0), Vec3::new(5.0, 0.0, 50.0));
        let (walls, solid, _, _) = indexed();
        let wall = solid.segment_block(&walls, ear, behind, Instant::now()).expect("a wall");
        let leaf = scene.segment_block(&world, ear, behind, Instant::now()).expect("leaves");
        assert!((wall - leaf).abs() < 1e-3 && wall > 0.0 && wall < 5.0, "{wall} {leaf}");
        assert_eq!(scene.segment_block(&world, ear, ear + Vec3::X * 0.5 * wall, Instant::now()), None);
    }

    #[test]
    fn small_objects_between_barely_muffle() {
        // the two squares 1 m across: the sound bends around them
        let (world, scene, _, _) = indexed_at(Vec3::ONE);
        let nobody = Uuid::from_u128(0x5);
        let one = amount(&world, &scene, Vec3::new(5.0, 0.0, 50.0), nobody);
        let two = amount_ways(&world, &scene, Vec3::new(9.0, 0.0, 50.0), nobody, true);
        assert!(one > 0.0 && one < 0.1, "{one}");
        // one behind the other: the rays near the middle cross both, and
        // the way over them is clear (two walls: 1)
        assert!(two > one && two < 0.3, "{two}");
        // the rays spread wider the farther the sound
        assert!(zone_radius(1.0) < zone_radius(10.0) && zone_radius(10.0) < zone_radius(40.0));
        assert_eq!((zone_radius(0.0), zone_radius(1000.0)), ZONE);
    }

    #[test]
    fn the_emitting_object_and_invisible_faces_do_not_block() {
        let (world, mut scene, front, back) = indexed();
        let back_id = world.objects.get(back).unwrap().full_id;
        // played by the far square itself: only the near one counts
        assert_eq!(amount(&world, &scene, Vec3::new(9.0, 0.0, 50.0), back_id), 0.5);
        // a face at alpha 0 has no draw record: it lets the sound through
        scene.gpu[front].faces.clear();
        assert_eq!(amount(&world, &scene, Vec3::new(9.0, 0.0, 50.0), back_id), 0.0);
        // avatars and what they wear never block
        let (world, mut scene, front, _) = indexed();
        scene.gpu[front].owner_avatar = Some(0);
        assert_eq!(amount(&world, &scene, Vec3::new(5.0, 0.0, 50.0), Uuid::nil()), 0.0);
    }

    #[test]
    fn a_source_shut_in_a_box_is_muffled() {
        let (mut world, mut scene, front, back) = indexed();
        // the far object becomes a closed 2 m cube around (7, 0, 50)
        let quad = |corners: [[f32; 3]; 4]| Some(PickFace::new(corners.to_vec(), vec![[0.0, 0.0]; 4], vec![0, 1, 2, 0, 2, 3]));
        let (l, h) = (-0.5, 0.5);
        let cube = GpuGeom {
            faces: Vec::new(),
            min: Vec3::splat(l),
            max: Vec3::splat(h),
            joint_bounds: Vec::new(),
            pick_faces: vec![
                quad([[l, l, l], [l, h, l], [l, h, h], [l, l, h]]),
                quad([[h, l, l], [h, h, l], [h, h, h], [h, l, h]]),
                quad([[l, l, l], [h, l, l], [h, l, h], [l, l, h]]),
                quad([[l, h, l], [h, h, l], [h, h, h], [l, h, h]]),
                quad([[l, l, l], [h, l, l], [h, h, l], [l, h, l]]),
                quad([[l, l, h], [h, l, h], [h, h, h], [l, h, h]]),
            ],
        };
        let key = GeomKey::Prim { hash: 1, lod: 0 };
        scene.geoms.insert(
            key,
            GeomEntry {
                refs: 1,
                zero_since: 0,
                state: GeomState::Ready(Arc::new(cube)),
            },
        );
        let face = scene.gpu[back].faces[0];
        scene.gpu[back].faces = (0..6).map(|te| FaceDraw { te_index: te, ..face }).collect();
        scene.gpu[back].geom = Some(key);
        world.objects.get_mut(back).unwrap().scale = Vec3::splat(2.0);
        // out of the way of the rays: only the box counts
        world.objects.get_mut(front).unwrap().position.y = 20.0;
        scene.gpu[front].center.y = 20.0;
        scene.pick.set(front, super::super::hover::PickEntry::of(&scene.gpu[front]));
        let inside = Vec3::new(7.0, 0.0, 50.0);
        // behind it: the sound goes around the 2 m box, less muffled than
        // through it (one layer for the rays that cross it twice)
        let behind = amount_ways(&world, &scene, Vec3::new(10.0, 0.0, 50.0), Uuid::nil(), true);
        assert!(behind > 0.2 && behind < 0.5, "{behind}");
        // a sound inside: one crossing, one layer
        assert_eq!(amount(&world, &scene, inside, Uuid::nil()), 0.5);
        // the box's own sound is not muffled by itself
        let box_id = world.objects.get(back).unwrap().full_id;
        assert_eq!(amount(&world, &scene, inside, box_id), 0.0);
        // a sound prim hidden in a small ball of another object: the ball
        // is the sound's own, neither muffling it nor stopping its probes
        world.objects.get_mut(back).unwrap().scale = Vec3::ONE;
        scene.gpu[back].radius = 3f32.sqrt() * 0.5;
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        let center = scene.gpu[back].center;
        assert_eq!(amount(&world, &scene, center, Uuid::nil()), 0.0);
        // a sound just past it, inside its bounding sphere but not its box
        // (a radio before a wall block): it still muffles it
        let past = center + Vec3::X * 0.7;
        assert!(amount(&world, &scene, past, Uuid::nil()) > 0.0);
    }

    #[test]
    fn terrain_between_is_one_layer() {
        // a hill 10 m high between two points on flat ground at 20 m
        let hill = |p: Vec3| Some(20.0 + 10.0 * (-(p.x - 50.0).powi(2) / 50.0).exp());
        assert!(terrain_blocks(Vec3::new(0.0, 0.0, 22.0), Vec3::new(100.0, 0.0, 22.0), hill));
        assert!(!terrain_blocks(Vec3::new(0.0, 0.0, 40.0), Vec3::new(100.0, 0.0, 40.0), hill));
        // the source and the listener on the ground, the ends left out
        let flat = |_: Vec3| Some(20.0);
        assert!(!terrain_blocks(Vec3::new(0.0, 0.0, 20.05), Vec3::new(30.0, 0.0, 19.9), flat));
        assert!(!terrain_blocks(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), flat));
        // the camera's way is short: a bank 2 m away stops it, though a
        // sound's way, its ends left out, hears nothing of it
        let bank = |p: Vec3| Some(p.x);
        let (near, far) = (Vec3::new(0.0, 0.0, 1.0), Vec3::new(2.0, 0.0, 1.0));
        assert!(terrain_over(near, far, 0.0, -CAMERA_CLEARANCE, bank));
        assert!(!terrain_blocks(near, far, bank));
        assert!(!terrain_over(near, far, 0.0, -CAMERA_CLEARANCE, |_| Some(0.0)));
        // off the regions: nothing known, nothing blocks
        assert!(!terrain_blocks(Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0), |_| None));
        let request = Request {
            sounds: vec![SoundRays {
                voice: 7,
                emitter: Uuid::nil(),
                from: Vec3::ZERO,
                to: Vec3::X * 50.0,
                bends: bends(Vec3::ZERO, Vec3::X * 50.0),
                terrain: true,
                detour: None,
            }],
            blockers: Vec::new(),
            openings: Vec::new(),
            probes: Vec::new(),
            ground: Default::default(),
        };
        assert_eq!(measure(&request).answers[0].amount, 0.5);
    }

    #[test]
    fn the_rays_bend_on_a_flat_ring_round_the_middle() {
        let (from, to) = (Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0));
        let b = bends(from, to);
        assert_eq!(b[0], Vec3::new(5.0, 0.0, 0.0));
        let r = zone_radius(10.0);
        for p in &b[1..] {
            assert!((p.x - 5.0).abs() < 1e-5, "{p}");
            assert!(p.y.abs() <= r + 1e-5 && p.z.abs() <= ZONE_HIGH + 1e-5, "{p}");
        }
        assert!(b[1..].iter().any(|p| (p.y.abs() - r).abs() < 1e-4));
    }

    /// A solid box (faces outwards) `size` across, centred on `center`,
    /// blocking every sound.
    fn slab(center: Vec3, size: Vec3) -> Blocker {
        slab_of(box_geom(), center, size)
    }

    /// A unit box, its faces outwards.
    fn box_geom() -> GpuGeom {
        let quad = |c: [[f32; 3]; 4]| Some(PickFace::new(c.to_vec(), vec![[0.0, 0.0]; 4], vec![0, 2, 1, 0, 3, 2]));
        let (l, h) = (-0.5, 0.5);
        GpuGeom {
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
        }
    }

    /// `geom` scaled to `size` at `center`, blocking every sound.
    fn slab_of(geom: GpuGeom, center: Vec3, size: Vec3) -> Blocker {
        let faces = (1u64 << geom.pick_faces.len()) - 1;
        Blocker {
            surface: Surface {
                geom: Arc::new(geom),
                inv: (Mat4::from_translation(center) * Mat4::from_scale(size)).inverse(),
                faces,
                hierarchy: false,
            },
            center,
            radius: size.length() * 0.5,
            sounds: u64::MAX,
            own: 0,
        }
    }

    /// A car: a closed shell `size` across at `center`, with seats and a
    /// dashboard inside (more surfaces across it), all one object.
    fn car(center: Vec3, size: Vec3) -> Blocker {
        let mut geom = box_geom();
        for x in [-0.25f32, 0.0, 0.25] {
            geom.pick_faces.push(Some(PickFace::new(
                vec![[x, -0.45, -0.45], [x, 0.45, -0.45], [x, 0.45, 0.45], [x, -0.45, 0.45]],
                vec![[0.0, 0.0]; 4],
                vec![0, 1, 2, 0, 2, 3],
            )));
        }
        slab_of(geom, center, size)
    }

    /// The amount of a sound at `at` heard from the origin among `blockers`.
    fn heard(blockers: Vec<Blocker>, at: Vec3) -> f32 {
        let request = Request {
            sounds: vec![SoundRays {
                voice: 1,
                emitter: Uuid::nil(),
                from: Vec3::ZERO,
                to: at,
                bends: bends(Vec3::ZERO, at),
                terrain: false,
                detour: None,
            }],
            blockers,
            openings: Vec::new(),
            probes: Vec::new(),
            ground: Default::default(),
        };
        measure(&request).answers[0].amount
    }

    #[test]
    fn a_car_is_one_layer_and_one_beside_the_way_only_shades_it() {
        let size = Vec3::new(4.5, 1.8, 1.4);
        // right across the way: its shell, seats and dashboard are one layer
        assert_eq!(heard(vec![car(Vec3::new(4.0, 0.0, 0.0), size)], Vec3::new(10.0, 0.0, 0.0)), 0.5);
        // the camera against its side, the source in sight past it: the
        // rays on that side go through it, the sound is only shaded
        let beside = car(Vec3::new(4.0, -1.2, -0.3), size);
        let shaded = heard(vec![beside], Vec3::new(10.0, 0.0, 0.0));
        assert!(shaded > 0.0 && shaded <= IN_SIGHT_MAX, "{shaded}");
        // two walls of one building, 5 m apart, are two layers
        let mut house = slab(Vec3::new(5.0, 0.0, 0.0), Vec3::new(5.2, 20.0, 20.0));
        house.radius = 15.0;
        assert_eq!(heard(vec![house], Vec3::new(10.0, 0.0, 0.0)), 1.0);
    }

    /// The amount of a sound at `at` heard from `from` among `blockers`,
    /// looking for a way around (no openings known, no probes).
    fn heard_around(blockers: Vec<Blocker>, from: Vec3, at: Vec3) -> f32 {
        let request = Request {
            sounds: vec![SoundRays {
                voice: 1,
                emitter: Uuid::nil(),
                from,
                to: at,
                bends: bends(from, at),
                terrain: false,
                detour: Some(Vec::new()),
            }],
            blockers,
            openings: Vec::new(),
            probes: Vec::new(),
            ground: Default::default(),
        };
        measure(&request).answers[0].amount
    }

    #[test]
    fn a_wall_of_several_prims_is_one_layer() {
        // a wall and the trim along it, two objects 0.3 m apart
        let wall = slab(Vec3::new(4.0, 0.0, 0.0), Vec3::new(0.3, 20.0, 20.0));
        let trim = slab(Vec3::new(4.5, 0.0, 0.0), Vec3::new(0.2, 20.0, 20.0));
        assert_eq!(heard(vec![wall, trim], Vec3::new(10.0, 0.0, 0.0)), 0.5);
    }

    #[test]
    fn layers_are_one_wall_deep_not_a_row_deep() {
        let layers = |hits: &[(f32, u32)]| layers_of(&mut hits.to_vec());
        // a car, its shell, seats and dashboard: one object, one layer
        assert_eq!(layers(&[(0.0, 0), (1.1, 0), (2.2, 0), (3.3, 0), (4.5, 0)]), 1);
        // a wall and its trim, 0.3 m apart: one
        assert_eq!(layers(&[(3.0, 0), (3.3, 0), (3.6, 1), (3.8, 1)]), 1);
        // a source's box 1 m from a house wall: two
        assert_eq!(layers(&[(3.0, 0), (5.0, 0), (6.0, 1), (6.3, 1)]), 2);
        // a row of booths 2.4 m deep, 0.8 m apart: one each
        assert_eq!(layers(&[(0.0, 0), (2.4, 0), (3.2, 1), (5.6, 1), (6.4, 2), (8.8, 2)]), 3);
    }

    #[test]
    fn no_way_around_under_a_hill() {
        // a fence on the straight way, the terrain rising over it too: the
        // way over the fence would go through the hill
        let fence = slab(Vec3::new(4.0, 0.0, 0.0), Vec3::new(0.2, 6.0, 1.5));
        let to = Vec3::new(10.0, 0.0, 0.0);
        let request = Request {
            sounds: vec![SoundRays {
                voice: 1,
                emitter: Uuid::nil(),
                from: Vec3::ZERO,
                to,
                bends: bends(Vec3::ZERO, to),
                terrain: true,
                detour: Some(Vec::new()),
            }],
            blockers: vec![fence],
            openings: Vec::new(),
            probes: Vec::new(),
            ground: Default::default(),
        };
        assert_eq!(measure(&request).answers[0].amount, 1.0);
    }

    #[test]
    fn a_sound_bounces_off_a_wall_both_see() {
        // a partition between the listener and the source, a long wall
        // behind both: the bounce off the wall goes over the partition's
        // end
        let partition = || {
            let mut b = slab(Vec3::new(5.0, -4.0, 0.0), Vec3::new(0.3, 16.0, 6.0));
            b.radius = 10.0;
            b
        };
        let (from, to) = (Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0));
        let wall = Vec3::new(5.0, 6.0, 0.0);
        let ours = Turns {
            free: Vec::new(),
            bounces: vec![wall],
            ..Default::default()
        };
        let (c, turn) = detour(
            &[partition()],
            &Ground::default(),
            1,
            from,
            to,
            (&ours, &Turns::default(), &[]),
            1.0,
        )
        .expect("a bounce off the wall");
        assert_eq!(turn, wall);
        // what the wall takes, and a little for the longer way: more than
        // a doorway, less than the partition
        let longer = (from.distance(wall) + wall.distance(to)) / 10.0 - 1.0;
        assert!((c - (REFLECT_BASE + REFLECT_PER_LENGTH * longer)).abs() < 1e-5, "{c}");
        assert!(c < 0.5, "{c}");
        // a wall behind the partition seen from the listener's side only:
        // the bounce does not reach the source
        let hidden = Vec3::new(4.0, -6.0, 0.0);
        let only = Turns {
            free: Vec::new(),
            bounces: vec![hidden],
            ..Default::default()
        };
        assert!(
            detour(
                &[partition()],
                &Ground::default(),
                1,
                from,
                to,
                (&only, &Turns::default(), &[]),
                1.0
            )
            .is_none()
        );
        // probes that meet something offer bounces just before it
        let turns = free_points(&room(false), &Ground::default(), 0, Vec3::ZERO, &probe_dirs(0.0), PROBE_RANGE);
        assert_eq!(turns.bounces.len(), probe_dirs(0.0).len());
        assert!(
            turns.bounces.iter().all(|b| b.x.abs() < 3.0 && b.y.abs() < 3.0),
            "{:?}",
            turns.bounces
        );
    }

    #[test]
    fn a_sound_shut_in_a_closed_box_finds_no_way_out() {
        let at = Vec3::new(11.0, 0.0, 0.0);
        let shut = || {
            let mut b = slab(at, Vec3::splat(1.6));
            b.radius = 1.4;
            b
        };
        let now = Instant::now();
        let (mut ours, mut theirs) = (Vec::new(), Vec::new());
        for k in 0..12 {
            let request = Request {
                sounds: vec![SoundRays {
                    voice: 1,
                    emitter: Uuid::nil(),
                    from: Vec3::ZERO,
                    to: at,
                    bends: bends(Vec3::ZERO, at),
                    terrain: false,
                    detour: Some(theirs.iter().map(|(p, _)| *p).collect()),
                }],
                blockers: {
                    // (and the emitter's own cube inside it)
                    let mut cube = slab(at, Vec3::splat(0.4));
                    cube.own = 1;
                    cube.sounds = 0;
                    vec![shut(), cube]
                },
                openings: ours.iter().map(|(p, _)| *p).collect(),
                probes: probe_dirs(k as f32 * GOLDEN),
                ground: Arc::new(Ground::sample(Vec3::ZERO, POOL_RANGE, |p| Some(-1.0 + 0.05 * p.x))),
            };
            let mut m = measure(&request);
            remember(&mut ours, m.openings, now);
            let a = m.answers.remove(0);
            remember(&mut theirs, a.openings.clone(), now);
            assert_eq!(a.amount, 0.5, "measure {k}: {a:?}");
        }
    }

    #[test]
    fn a_leg_into_a_turned_box_is_not_clear() {
        let c = Vec3::new(116.3, 149.1, 28.2);
        let turn = Quat::from_rotation_z(0.4f32.atan2(0.8));
        let mut b = slab(c, Vec3::splat(1.6));
        b.surface.inv = (Mat4::from_translation(c) * Mat4::from_quat(turn) * Mat4::from_scale(Vec3::splat(1.6))).inverse();
        b.radius = 1.39;
        let (from, inside) = (Vec3::new(105.3, 148.7, 28.4), Vec3::new(115.78, 148.90, 28.46));
        assert!(nearest_hit(&b.surface, from, inside - from, true).is_some());
        assert!(!clear(&[b], 1, from, inside, (END_GAP, 0.0)));
    }

    #[test]
    fn the_terrain_grid_knows_only_what_it_sampled() {
        // a region only where x >= 0, flat at 10 m
        let ground = Ground::sample(Vec3::new(0.0, 0.0, 20.0), 20.0, |p| (p.x >= 0.0).then_some(10.0));
        assert_eq!(ground.at(Vec3::new(5.0, 5.0, 0.0)), Some(10.0));
        // no region, or past the grid: unknown, and nothing blocks there
        assert_eq!(ground.at(Vec3::new(-6.0, 5.0, 0.0)), None);
        assert_eq!(ground.at(Vec3::new(500.0, 5.0, 0.0)), None);
        assert!(!ground.blocks(Vec3::new(-15.0, 0.0, 5.0), Vec3::new(-5.0, 0.0, 5.0)));
        // the ground met along a ray, to a few centimetres
        let t = ground.hit(Vec3::new(5.0, 0.0, 12.0), Vec3::new(0.0, 0.6, -0.8), 10.0).unwrap();
        assert!((t - 2.5).abs() < 0.1, "{t}");
        // the samples sit on fixed points: a listener a little elsewhere
        // reads the same heights
        let moved = Ground::sample(Vec3::new(0.7, 1.3, 20.0), 20.0, |p| (p.x >= 0.0).then_some(10.0 + 0.1 * p.y));
        let again = Ground::sample(Vec3::new(0.2, 0.4, 20.0), 20.0, |p| (p.x >= 0.0).then_some(10.0 + 0.1 * p.y));
        assert_eq!(moved.origin, again.origin);
    }

    #[test]
    fn a_sound_behind_a_hill_comes_over_its_crest() {
        // a ridge 6 m high along y at x = 8 (on a sample of the grid), the
        // listener and the source on either side of it
        let ridge = |p: Vec3| Some(6.0 * (-(p.x - 8.0).powi(2) / 16.0).exp());
        let (from, to) = (Vec3::new(0.0, 0.0, 1.7), Vec3::new(16.0, 0.0, 1.0));
        let ground = Ground::sample(from, 30.0, ridge);
        assert!(ground.blocks(from, to));
        assert!(!ground.blocks(from, Vec3::new(0.0, 10.0, 1.7)));
        // the terrain's height between the samples
        assert!((ground.at(Vec3::new(8.0, 0.0, 0.0)).unwrap() - 6.0).abs() < 0.1);
        let crest = ground.crest(from, to).unwrap();
        assert!((crest.x - 8.0).abs() < 1.5, "{crest}");
        let request = Request {
            sounds: vec![SoundRays {
                voice: 1,
                emitter: Uuid::nil(),
                from,
                to,
                bends: bends(from, to),
                terrain: true,
                detour: Some(Vec::new()),
            }],
            ground: Arc::new(ground),
            ..Default::default()
        };
        let a = measure(&request).answers.remove(0);
        // through the hill: one layer; over its crest: less, and from above it
        assert_eq!(a.direct, 0.5);
        assert!(a.amount < 0.5, "{a:?}");
        let (turn, _) = a.heard.expect("heard from the crest");
        let top = ridge(turn).unwrap();
        assert!(turn.z >= top - 0.1 && top > 5.0 && (turn.x - 8.0).abs() < 2.0, "{turn} {top}");
        // the terrain unknown: no way around (it could go through the hill)
        let request = Request {
            sounds: vec![SoundRays {
                voice: 1,
                emitter: Uuid::nil(),
                from,
                to,
                bends: bends(from, to),
                terrain: true,
                detour: Some(Vec::new()),
            }],
            ..Default::default()
        };
        assert_eq!(measure(&request).answers[0].amount, 0.5);
    }

    #[test]
    fn the_ways_around_fade_out_at_their_range() {
        // a building from x = -1.5 to 8.5, 6 m high, a source on its roof
        // 5.5 m back from the edge, heard from ever farther down the street
        let building = || {
            let mut b = slab(Vec3::new(3.5, 0.0, 3.0), Vec3::new(10.0, 10.0, 6.0));
            b.radius = 10.0;
            b
        };
        let roof = Vec3::new(4.0, 0.0, 6.5);
        let heard_from = |d: f32| heard_around(vec![building()], Vec3::new(-d, 0.0, 1.7), roof);
        let (near, far) = (heard_from(8.0), heard_from(DETOUR_RANGE));
        assert!(near < 0.45 && far > near, "{near} {far}");
        // no jump on the way out of the range
        let start = DETOUR_RANGE - 2.0 * DETOUR_FADE;
        let mut last = heard_from(start);
        for k in 1..=24 {
            let a = heard_from(start + 0.5 * k as f32);
            assert!((a - last).abs() < 0.2, "{last} then {a}");
            last = a;
        }
    }

    #[test]
    fn a_sound_on_a_roof_comes_over_its_edge() {
        // a building 10 x 10 x 6 m, the listener in the street beside it,
        // the source on its roof 3 m back from the edge: the straight way
        // goes in through the wall and out through the roof
        let building = || {
            let mut b = slab(Vec3::new(8.0, 0.0, 3.0), Vec3::new(10.0, 10.0, 6.0));
            b.radius = 10.0;
            b
        };
        let (street, roof) = (Vec3::new(2.5, 0.0, 1.7), Vec3::new(6.0, 0.0, 7.5));
        // (in at the wall, out through the roof: two layers on most rays)
        let straight = heard(vec![building()], roof);
        assert!(straight > 0.75, "{straight}");
        let over = heard_around(vec![building()], street, roof);
        assert!(over > DETOUR_BASE && over < 0.45, "{over}");
        // a sound inside it stays shut in
        let inside = Vec3::new(8.0, 0.0, 3.0);
        assert!(heard_around(vec![building()], street, inside) >= 0.5);
        // a tower too tall to go over, too wide to go round: no way
        let mut tower = slab(Vec3::new(8.0, 0.0, 15.0), Vec3::new(10.0, 40.0, 30.0));
        tower.radius = 30.0;
        assert_eq!(heard_around(vec![tower], street, Vec3::new(14.0, 0.0, 1.7)), 1.0);
    }

    /// A room 6 x 6 x 3.4 m round the listener at the origin (its floor
    /// 1.7 m below), with a doorway 1.2 x 2.3 m in its east wall, open or
    /// shut.
    fn room(open: bool) -> Vec<Blocker> {
        let (h, t, mid) = (3.4, 0.2, 0.0);
        let mut walls = vec![
            slab(Vec3::new(-3.1, 0.0, mid), Vec3::new(t, 6.4, h)),
            slab(Vec3::new(0.0, 3.1, mid), Vec3::new(6.0, t, h)),
            slab(Vec3::new(0.0, -3.1, mid), Vec3::new(6.0, t, h)),
            slab(Vec3::new(0.0, 0.0, 1.8), Vec3::new(6.4, 6.4, t)),
            slab(Vec3::new(3.1, 1.9, mid), Vec3::new(t, 2.6, h)),
            slab(Vec3::new(3.1, -1.9, mid), Vec3::new(t, 2.6, h)),
            slab(Vec3::new(3.1, 0.0, 1.15), Vec3::new(t, 1.2, 1.1)),
        ];
        if !open {
            walls.push(slab(Vec3::new(3.1, 0.0, -0.55), Vec3::new(t, 1.2, 2.3)));
        }
        walls
    }

    /// The amounts of a sound at `at` heard from the room's middle over
    /// `measures` measures, the openings remembered from one to the next.
    fn through_the_room(open: bool, at: Vec3, measures: usize) -> Vec<f32> {
        let now = Instant::now();
        let (mut ours, mut theirs) = (Vec::new(), Vec::new());
        (0..measures)
            .map(|k| {
                let request = Request {
                    sounds: vec![SoundRays {
                        voice: 1,
                        emitter: Uuid::nil(),
                        from: Vec3::ZERO,
                        to: at,
                        bends: bends(Vec3::ZERO, at),
                        terrain: false,
                        detour: Some(theirs.iter().map(|(p, _)| *p).collect()),
                    }],
                    blockers: room(open),
                    openings: ours.iter().map(|(p, _)| *p).collect(),
                    probes: probe_dirs(k as f32 * GOLDEN),
                    ground: Default::default(),
                };
                let mut m = measure(&request);
                remember(&mut ours, m.openings, now);
                let a = m.answers.remove(0);
                remember(&mut theirs, a.openings, now);
                a.amount
            })
            .collect()
    }

    #[test]
    fn the_sound_comes_in_through_an_open_door() {
        // outside, north-east: the straight way goes through the wall
        let street = Vec3::new(6.0, 4.5, 0.0);
        let shut = through_the_room(false, street, 8);
        assert!(shut.iter().all(|a| *a == 0.5), "{shut:?}");
        let open = through_the_room(true, street, 8);
        let last = *open.last().unwrap();
        assert!(last > DETOUR_BASE && last < 0.45, "{open:?}");
        // never more muffled than the straight way
        assert!(open.iter().all(|a| *a <= 0.5), "{open:?}");
        // a sound straight out of the doorway: hardly muffled at all
        let ahead = through_the_room(true, Vec3::new(8.0, 0.0, 0.0), 2);
        assert!(ahead.iter().all(|a| *a < 0.2), "{ahead:?}");
    }

    #[test]
    fn a_sound_is_heard_from_where_its_way_around_turns() {
        // only shaded, or a straight way about as clear: from where it is
        assert_eq!(heard_from(0.2, 0.15), None);
        assert_eq!(heard_from(0.5, 0.45), None);
        // behind two walls, or one with an open door beside it: from the
        // doorway
        assert_eq!(heard_from(1.0, 0.3), Some(1.0));
        assert!(heard_from(0.5, 0.3).is_some_and(|p| p > 0.99));
        // behind one wall, the door a little clearer: partly
        let partly = heard_from(0.5, 0.38).unwrap();
        assert!(partly > 0.0 && partly < 1.0, "{partly}");
        // the street outside the room's open door: heard from the doorway
        let now = Instant::now();
        let street = Vec3::new(6.0, 4.5, 0.0);
        let (mut ours, mut theirs) = (Vec::new(), Vec::new());
        let mut last = None;
        for k in 0..8 {
            let request = Request {
                sounds: vec![SoundRays {
                    voice: 1,
                    emitter: Uuid::nil(),
                    from: Vec3::ZERO,
                    to: street,
                    bends: bends(Vec3::ZERO, street),
                    terrain: false,
                    detour: Some(theirs.iter().map(|(p, _)| *p).collect()),
                }],
                blockers: room(true),
                openings: ours.iter().map(|(p, _)| *p).collect(),
                probes: probe_dirs(k as f32 * GOLDEN),
                ground: Default::default(),
            };
            let mut m = measure(&request);
            remember(&mut ours, m.openings, now);
            let a = m.answers.remove(0);
            remember(&mut theirs, a.openings, now);
            last = a.heard;
        }
        let (turn, pull) = last.expect("heard from the doorway");
        assert!(pull > 0.3, "{pull}");
        // from the doorway: the way to the turn goes out through it (the
        // east wall, x = 3.1, its opening 1.2 m wide)
        let at_wall = turn * (3.1 / turn.x);
        assert!(turn.x > 2.5 && at_wall.y.abs() < 0.6, "{turn}");
        // the door shut: no way around, heard from where it is
        let request = Request {
            sounds: vec![SoundRays {
                voice: 1,
                emitter: Uuid::nil(),
                from: Vec3::ZERO,
                to: street,
                bends: bends(Vec3::ZERO, street),
                terrain: false,
                detour: Some(Vec::new()),
            }],
            blockers: room(false),
            openings: Vec::new(),
            probes: probe_dirs(0.0),
            ground: Default::default(),
        };
        assert_eq!(measure(&request).answers[0].heard, None);
    }

    #[test]
    fn the_free_probes_reach_out_through_a_doorway_and_not_through_walls() {
        let inside = |p: &Vec3| p.x.abs() < 3.0 && p.y.abs() < 3.0;
        let open = room(true);
        let mut out = Vec::new();
        for k in 0..6 {
            out.extend(
                free_points(
                    &open,
                    &Ground::default(),
                    0,
                    Vec3::ZERO,
                    &probe_dirs(k as f32 * GOLDEN),
                    PROBE_RANGE,
                )
                .free,
            );
        }
        // some past the doorway, each seen through it
        let past: Vec<&Vec3> = out.iter().filter(|p| !inside(p)).collect();
        assert!(!past.is_empty());
        for p in past {
            let at_wall = *p * (3.1 / p.x);
            assert!(p.x > 3.0 && at_wall.y.abs() < 0.6 && at_wall.z < 0.6, "{p}");
        }
        // the door shut: all inside
        let shut = room(false);
        for k in 0..6 {
            let pts = free_points(
                &shut,
                &Ground::default(),
                0,
                Vec3::ZERO,
                &probe_dirs(k as f32 * GOLDEN),
                PROBE_RANGE,
            )
            .free;
            assert!(pts.iter().all(inside), "{pts:?}");
        }
    }
}
