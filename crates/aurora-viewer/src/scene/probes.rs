// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llprimitive/llprimitive.h, newview/llreflectionmap.cpp,
//   newview/llreflectionmap.h, newview/llreflectionmapmanager.cpp,
//   newview/llreflectionmapmanager.h, newview/llvovolume.cpp,
//   newview/llvovolume.h
//     Copyright (C) 2010-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Reflection probe placement and update scheduling, after
//! LLReflectionMapManager::update / registerSpatialGroup / registerViewerObject
//! and LLReflectionMap::autoAdjustOrigin of the Second Life / Firestorm viewer
//! (originally LGPL 2.1, Copyright (C) 2022-2024 Linden Research, Inc. and the Firestorm
//! project).
//!
//! - The default probe (slot 0) sees the sky and the terrain from 64 m above
//!   the camera; it is refreshed every 2 s (RenderDefaultProbeUpdatePeriod),
//!   and first when another environment takes over, the local probes then
//!   captured again (`sky_changed`).
//! - Automatic probes: one per cell holding objects that fit in a 16 m node
//!   (LL registers a probe per 16 m octree node of the volume partition),
//!   its origin at the objects' bounds center, raised over the ground. The
//!   cells are 16 m near the camera and twice as large at each doubling of
//!   the distance (`probe_cell`), up to 256 m: LL's 16 m everywhere gave a
//!   forest some 660 probes within the draw distance, the 64 slots held the
//!   nearest 70 m of them and the trees beyond lit up from the default
//!   probe, on a line around the camera. A far probe covers few pixels and
//!   shows little detail; the whole draw distance now fits the slots.
//! - Manual probes: prims with reflection probe parameters (sphere or box).
//!
//! Candidates are found again every 500 ms by a pass over every object,
//! spread over several frames (`ScanPass`) so that no frame pays for all of it.
//! An automatic probe that changes or leaves keeps showing its capture until
//! what replaces it is ready (`commit`, `retire`).
//!
//! The closest probes get the cube slots; one capture is drawn per frame,
//! the probe needing it most first (never captured by distance, then the
//! best `update_score`): a probe's six irradiance faces, then its six
//! radiance faces (`CapturePass`). Once every probe kept has its capture,
//! the refresh is paced in time instead (`refresh_per_sec`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use aurora_render::{CapturePass, ProbeCapture, ProbeFrame, ProbeGpu};
use glam::{IVec3, Mat4, Vec3};
use uuid::Uuid;

use super::{ObjGpu, Scene};
use crate::world::World;

/// LLReflectionMap::ProbeLevel (RenderReflectionProbeLevel).
pub mod level {
    pub const NONE: u8 = 0;
    pub const MANUAL: u8 = 1;
    #[allow(dead_code)] // setting value, compared by range
    pub const MANUAL_AND_TERRAIN: u8 = 2;
    pub const FULL: u8 = 3;
}

const CELL: f32 = 16.0;
/// Coarsest automatic probe cell: 16 m << 4 = 256 m.
const MAX_LEVEL: u8 = 4;
/// The camera point the cell sizes are measured from moves on this grid
/// (m): cells change size only when the camera crosses it, not every frame.
const ANCHOR_GRID: f32 = 32.0;
/// How far the camera goes from the anchor on one axis before the anchor
/// moves (m), past the half grid where it would round to the next point: a
/// camera going back and forth over that point does not resize the cells.
const ANCHOR_STICK: f32 = 20.0;
/// How long a probe no scan finds any more waits for the new probes around
/// it to be captured, at most (`retired`).
const RETIRE_LIMIT: Duration = Duration::from_secs(5);
/// Near clip of an automatic probe's capture, at most (m): half its radius
/// (LL), which in a large cell would clip the trees around its centre away.
const MAX_AUTO_NEAR: f32 = 8.0;
/// Part of the probe field, at its far end, over which the probes fade into
/// the default one (`edge_fade`).
const EDGE_FADE: f32 = 0.3;
/// The narrowest of that fade (m), when the slots end close to the camera.
const EDGE_FADE_MIN: f32 = 8.0;
/// How far a capture draws objects (m): RenderReflectionProbeDrawDistance.
/// An automatic probe whose cell is wider sees its whole cell, what its
/// light is for (the Legacy Viewer's cells are all 16 m).
const CAPTURE_REACH: f32 = 64.0;
/// How fast the edge of the field follows its target (time constant, s).
const EDGE_EASE: f32 = 0.5;
/// How fast the edge of the field comes in at most (m/s).
const EDGE_IN_SPEED: f32 = 16.0;
const DEFAULT_PERIOD: Duration = Duration::from_secs(2);
/// How long a completed probe waits before it may be captured again
/// (`min_interval`): with few probes kept, the paced rate alone would
/// recapture the same probe again and again for the same picture.
const MIN_REFRESH_INTERVAL: Duration = Duration::from_secs(2);
const SCAN_PERIOD: Duration = Duration::from_millis(500);
/// The candidate scan visits every object of the scene and of the world: it
/// is spread over this many frames (in one frame it made a slow frame every
/// 500 ms in big regions), at least [`SCAN_MIN_SLICE`] slots per frame.
const SCAN_SLICES: usize = 8;
const SCAN_MIN_SLICE: usize = 512;
/// LL_PROBE flags (llprimitive.h LLReflectionProbeParams).
const FLAG_BOX: u8 = 0x01;
const FLAG_MIRROR: u8 = 0x04;
/// RenderReflectionProbeMaxLocalLightAmbiance (settings.xml): the highest
/// ambiance the local lights of an irradiance capture count for.
const MAX_LOCAL_LIGHT_AMBIANCE: f32 = 4.0;

/// What a probe's irradiance capture multiplies the local lights by
/// (LLReflectionMapManager::updateProbeFace): the capture is multiplied by the
/// probe's ambiance when sampled, so that a high ambiance does not multiply a
/// lamp by as much as the rest of the room.
fn local_light_scale(ambiance: f32) -> f32 {
    if ambiance > MAX_LOCAL_LIGHT_AMBIANCE {
        MAX_LOCAL_LIGHT_AMBIANCE / ambiance
    } else {
        1.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    /// An automatic probe's cell: its level (16 m << level) and index.
    Cell(u8, IVec3),
    Object(Uuid),
}

#[derive(Debug, Clone)]
struct Probe {
    origin: Vec3,
    radius: f32,
    /// 0 automatic, 1 manual sphere, -1 manual box.
    kind: f32,
    box_inv: Mat4,
    ambiance: f32,
    near: f32,
    slot: Option<u32>,
    complete: bool,
    last_update: Option<Instant>,
    fade: f32,
    /// Distance to the camera minus the radius (sorting, LL mDistance).
    distance: f32,
    /// When a scan stopped finding this automatic probe (its cell changed
    /// size, its objects left). Its capture stays shown until the new probes
    /// around it are captured, then it fades out (`retire`): a large cell
    /// dropped at once would flash a wide area to the default probe.
    retired: Option<Instant>,
}

/// A candidate scan in progress: the next slots to visit and what the
/// visited ones gave.
#[derive(Default)]
struct ScanPass {
    /// The camera the cell sizes and the range of this pass are measured
    /// from, on the anchor grid (`next_anchor`), taken at its start: one pass
    /// never mixes two sizes of the same place.
    anchor: Vec3,
    next_gpu: usize,
    next_obj: usize,
    /// Object bounds per cell (automatic probes, `probe_cell`).
    cells: HashMap<(u8, IVec3), (Vec3, Vec3)>,
    /// Manual probes.
    found: HashMap<Key, Probe>,
}

/// Probe currently being captured (one capture per frame).
#[derive(Debug, Clone, Copy)]
struct Updating {
    /// None: the default probe.
    key: Option<Key>,
    face: u32,
    pass: CapturePass,
    /// The probe's origin, radius and near clip when this capture started:
    /// every face is drawn with this geometry, so one capture has one
    /// viewpoint even when a scan moves the probe under it. `commit` also
    /// cancels a manual capture once its probe has moved from here, even
    /// in small steps a scan-to-scan check misses. Unused for the default
    /// probe.
    origin: Vec3,
    radius: f32,
    near: f32,
    /// The variant of `AURORA_PROBE_SPLIT` it started under, which its
    /// frames are measured in: the clock's, even when it draws both
    /// passes (a first capture, the default probe).
    variant: bool,
}

impl Updating {
    /// `split`: one pass a frame (`AURORA_PROBE_SPLIT`, chosen when it
    /// starts).
    fn start(key: Option<Key>, variant: bool, split: bool, origin: Vec3, radius: f32, near: f32) -> Self {
        Updating {
            key,
            face: 0,
            pass: if split { CapturePass::Irradiance } else { CapturePass::Both },
            origin,
            radius,
            near,
            variant,
        }
    }

    /// Its last capture: the sixth face of its radiance.
    fn finish(self) -> bool {
        self.face == 5 && self.pass.radiance()
    }

    /// The capture after this one: the next face, or after the sixth
    /// irradiance face the first radiance face.
    fn next(self) -> Self {
        match (self.face, self.pass) {
            (5, CapturePass::Irradiance) => Updating {
                face: 0,
                pass: CapturePass::Radiance,
                ..self
            },
            _ => Updating {
                face: self.face + 1,
                ..self
            },
        }
    }
}

/// `AURORA_PROBE_REFRESH=<n>`: the paced refresh rate for this launch
/// (captures a second), without changing the setting. Wider than the
/// slider (1 to 240) so a profile can compare past both ends.
fn refresh_env(value: Option<&str>) -> Option<f32> {
    let v: f32 = value?.trim().parse().ok()?;
    v.is_finite().then(|| v.clamp(1.0, 240.0))
}

/// `AURORA_DEMO_PROBE_REFRESH=<n>` (demo mode): every capture drawn again
/// `n` times, [`DEMO_REFRESH_FRAMES`] frames apart, to check that a capture
/// never builds on the one before it (the same picture after each). Not a
/// number: none.
pub fn demo_refresh_due(frame: u64) -> bool {
    static COUNT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let count = *COUNT.get_or_init(|| {
        if std::env::var("AURORA_DEMO").is_ok_and(|v| v.trim() == "1") {
            demo_refresh_env(std::env::var("AURORA_DEMO_PROBE_REFRESH").ok().as_deref())
        } else {
            0
        }
    });
    refresh_due(frame, count)
}

/// Frames between two refreshes of `AURORA_DEMO_PROBE_REFRESH`: time for
/// every probe of a demo scene to be drawn again.
const DEMO_REFRESH_FRAMES: u64 = 600;

fn demo_refresh_env(value: Option<&str>) -> u64 {
    value.and_then(|v| v.trim().parse::<u64>().ok()).map_or(0, |n| n.min(100))
}

fn refresh_due(frame: u64, count: u64) -> bool {
    frame > 0 && frame.is_multiple_of(DEMO_REFRESH_FRAMES) && frame / DEMO_REFRESH_FRAMES <= count
}

/// `AURORA_PROBE_MIN_INTERVAL=<seconds>`: the minimum interval between
/// two captures of the same probe for this launch (0 to 60), without
/// changing the default.
fn min_interval_env(value: Option<&str>) -> Duration {
    value
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|s| s.is_finite())
        .map_or(MIN_REFRESH_INTERVAL, |s| Duration::from_secs_f32(s.clamp(0.0, 60.0)))
}

/// The paced refresh rate to use: `AURORA_PROBE_REFRESH` when set, else
/// the `probe_refresh` setting.
pub fn refresh_rate(setting: u32) -> f32 {
    static OVERRIDE: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    OVERRIDE
        .get_or_init(|| refresh_env(std::env::var("AURORA_PROBE_REFRESH").ok().as_deref()))
        .unwrap_or(setting as f32)
}

/// `AURORA_PROBE_LEVEL=<0..3>`: the probe level for this launch, without
/// changing the shared setting (a profile of the probes must not change
/// it for the next viewers). Read once, like `AURORA_PROBE_REFRESH`:
/// the frame loop asks for it every frame.
pub fn level_override() -> Option<u8> {
    static OVERRIDE: std::sync::OnceLock<Option<u8>> = std::sync::OnceLock::new();
    *OVERRIDE.get_or_init(|| level_env(std::env::var("AURORA_PROBE_LEVEL").ok().as_deref()))
}

// Slot zero always holds the sky. A level without local probes has no
// other candidates, whatever cube count the user keeps for other levels.
fn slots_for(level: u8, count: u32) -> u32 {
    if level == level::NONE { 1 } else { count.clamp(8, 256) }
}

/// The same launch override and allocation for the scene, renderer and photos.
pub(crate) fn request(level: u8, count: u32) -> (u8, u32) {
    let level = level_override().unwrap_or(level);
    (level, slots_for(level, count))
}

fn level_env(value: Option<&str>) -> Option<u8> {
    value?.trim().parse::<u8>().ok().map(|v| v.min(3))
}

/// `AURORA_PROBE_SPLIT=off|alt`: a probe starting now draws one pass a
/// frame (as by default), both together as before, or one second in two
/// each.
fn split_mode() -> u8 {
    match std::env::var("AURORA_PROBE_SPLIT").as_deref().map(str::trim) {
        Ok("off" | "0") => 0,
        Ok("alt") => 2,
        _ => 1,
    }
}

fn split_now(mode: u8, now: std::time::SystemTime) -> bool {
    match mode {
        0 => false,
        2 => now
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
            .is_multiple_of(2),
        _ => true,
    }
}

pub struct ProbeManager {
    pub level: u8,
    /// Cube slots including the default probe's.
    pub slots: u32,
    /// The renderer's probe set the captures are drawn in
    /// (`Renderer::probe_set`).
    set: u32,
    /// "HDR and Emissive" the captures were drawn with: when it changes
    /// they are all drawn again (`refresh`).
    pub hdr: bool,
    probes: HashMap<Key, Probe>,
    default_complete: bool,
    default_last: Option<Instant>,
    /// Counts the environments that took over (`sky_changed`): the sky the
    /// captures should hold.
    sky_epoch: u32,
    /// The `sky_epoch` of the default probe's last capture: behind it, the
    /// default probe shows a sky that is gone and is drawn again first.
    default_epoch: u32,
    /// The `sky_epoch` the capture in progress started under, `None` when it
    /// started during a crossfade (`crossfading`): a default probe drawn
    /// then holds a sky half way, and is drawn once more after it.
    capture_epoch: Option<u32>,
    /// A crossfade to another environment is going
    /// (`EnvSelector::crossfading`, every frame): the local probes wait, the
    /// default probe is drawn again and again (LLReflectionMapManager::pause).
    crossfading: bool,
    updating: Option<Updating>,
    /// Captures a second of the paced refresh (`refresh_rate`): the
    /// `probe_refresh` setting, or `AURORA_PROBE_REFRESH` for this launch.
    pub refresh_per_sec: f32,
    /// How long a completed probe waits before it may be captured again
    /// (`AURORA_PROBE_MIN_INTERVAL`, 2 s by default).
    pub min_interval: Duration,
    /// Captures the paced refresh may draw now, up to 2: the cap bounds
    /// the burst after a hitch, and below it the remainder is kept, so
    /// the pace is the setting's when the frame rate reaches it; below
    /// that, one capture a frame, as in the Second Life viewer.
    refresh_budget: f32,
    /// The sky has a probe ambiance: the captures have an irradiance face
    /// (the renderer's `irr_capture`); without one a probe draws both
    /// passes together, the irradiance one being empty.
    pub irradiance: bool,
    /// The frame is compared with another one (a light painting's sum): no
    /// capture changes the reflections meanwhile.
    pub held: bool,
    /// `waits`, as of the last frame.
    waiting: bool,
    /// `AURORA_PROBE_SPLIT` (`split_mode`).
    split_mode: u8,
    last_scan: Option<Instant>,
    pass: Option<ScanPass>,
    last_frame: Option<Instant>,
    /// The fades' clock at the last frame (`update`'s `fade_now`).
    last_fade: Option<Instant>,
    /// The last scan's anchor (`next_anchor`).
    anchor: Option<Vec3>,
    /// Where the field of automatic probes ends now (`eased_edge`).
    edge: Option<f32>,
    /// How far from the camera automatic probes are placed (m): the
    /// Legacy Viewer keeps every probe of the objects within the draw
    /// distance (LLReflectionMapManager::update sorts them by distance and
    /// keeps the closest RenderReflectionProbeCount); Aurora's probe range
    /// setting, within the draw distance.
    pub range: f32,
}

impl Default for ProbeManager {
    fn default() -> Self {
        ProbeManager {
            level: level::FULL,
            slots: 32,
            set: 0,
            hdr: true,
            probes: HashMap::new(),
            default_complete: false,
            default_last: None,
            sky_epoch: 0,
            default_epoch: 0,
            capture_epoch: None,
            crossfading: false,
            updating: None,
            refresh_per_sec: crate::settings::PROBE_REFRESH_DEFAULT as f32,
            min_interval: min_interval_env(std::env::var("AURORA_PROBE_MIN_INTERVAL").ok().as_deref()),
            refresh_budget: 0.0,
            irradiance: true,
            held: false,
            waiting: false,
            split_mode: split_mode(),
            last_scan: None,
            pass: None,
            last_frame: None,
            last_fade: None,
            anchor: None,
            edge: None,
            range: 512.0,
        }
    }
}

/// Weight of an automatic probe at `distance` (to the camera, minus its
/// radius) in a field that ends at `edge`: 1, then down to 0 over the last
/// [`EDGE_FADE`] of the field, so that the field ends in a blend into the
/// default probe, not on a line around the camera (the Legacy Viewer has the
/// line, further out with its 256 probes). A probe around the camera has its
/// full weight wherever the edge is: with few slots they can all be around it.
fn edge_fade(distance: f32, edge: f32) -> f32 {
    if distance <= 0.0 {
        return 1.0;
    }
    if edge <= 0.0 {
        return 0.0;
    }
    let band = (edge * EDGE_FADE).max(EDGE_FADE_MIN).min(edge);
    ((edge - distance) / band).clamp(0.0, 1.0)
}

/// What an automatic probe weighs in the shaders, from its fade and its place
/// in the field. Cubed: the default probe weighs so little (one over its 64 m
/// and more) that a probe holds most of a point's light down to a few percent
/// of its weight, and a straight fade would do all it shows in its last
/// moments, a step in the light. A difference with the Legacy Viewer, whose
/// mFadeIn is straight and which has no fade out.
fn auto_weight(fade: f32, edge: f32) -> f32 {
    (fade * edge).powi(3)
}

/// The edge of the field after `dt`, going towards `target`: where the slots
/// run out jumps when a probe comes or goes, and far out, where the probes are
/// sparse, two that change places can move it by tens of metres. The ambient
/// light of what is around that edge would pop with it. It comes in slowly:
/// what falls past the slots in the meantime fades out by itself.
fn eased_edge(edge: Option<f32>, target: f32, dt: f32) -> f32 {
    let Some(edge) = edge else {
        return target;
    };
    let eased = edge + (target - edge) * (1.0 - (-dt / EDGE_EASE).exp());
    eased.max(edge - EDGE_IN_SPEED * dt)
}

/// Which of two probes is captured first (check_priority,
/// indra/newview/llreflectionmapmanager.cpp): the one never captured, the
/// closer of two such; else the higher score, its age less a tenth of its
/// distance (update_score), so that a near probe is refreshed more often.
fn capture_order(a: (Option<Instant>, f32), b: (Option<Instant>, f32), now: Instant) -> std::cmp::Ordering {
    let score = |at: Instant, distance: f32| now.duration_since(at).as_secs_f32() - distance * 0.1;
    match (a.0, b.0) {
        (None, None) => a.1.total_cmp(&b.1),
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        (Some(x), Some(y)) => score(y, b.1).total_cmp(&score(x, a.1)),
    }
}

/// The point of the anchor grid the cells are measured from: the nearest to
/// the camera, kept on each axis until the camera is [`ANCHOR_STICK`] from it.
fn next_anchor(previous: Option<Vec3>, eye: Vec3) -> Vec3 {
    let nearest = (eye / ANCHOR_GRID).round() * ANCHOR_GRID;
    let Some(previous) = previous else {
        return nearest;
    };
    let axis = |prev: f32, eye: f32, near: f32| if (eye - prev).abs() <= ANCHOR_STICK { prev } else { near };
    Vec3::new(
        axis(previous.x, eye.x, nearest.x),
        axis(previous.y, eye.y, nearest.y),
        axis(previous.z, eye.z, nearest.z),
    )
}

impl ProbeManager {
    /// The slots, the level and the renderer's probe set of this frame:
    /// another of the three forgets every capture. The set counts on its own:
    /// fewer slots, refused by a full card and made later, are as many as the
    /// probes were already placed in, but hold no capture. It stays the same
    /// while a headset session draws or skips frames (`RenderStats::probe_set`),
    /// and changes when the session begins and ends.
    pub fn follow(&mut self, slots: u32, level: u8, set: u32) {
        if (self.slots, self.level, self.set) != (slots, level, set) {
            (self.slots, self.level, self.set) = (slots, level, set);
            self.reset();
        }
    }

    /// Forget every capture (settings change, teleport).
    pub fn reset(&mut self) {
        self.probes.clear();
        self.default_complete = false;
        self.default_last = None;
        self.updating = None;
        self.last_scan = None;
        self.pass = None;
        self.anchor = None;
        self.edge = None;
    }

    /// Draw every capture again, the default probe first then the closest,
    /// each kept and shown until its new capture replaces it.
    /// handleEnableHDR resets the Legacy Viewer's probes instead: the
    /// reflections and the ambient light they give went away and came back
    /// one probe at a time, the whole scene seeming to reload.
    pub fn refresh(&mut self) {
        for p in self.probes.values_mut() {
            p.last_update = None;
        }
        self.default_last = None;
        self.updating = None;
    }

    /// Another environment took over (`EnvSelector::take_sky_change`): every
    /// capture holds the sky it replaced. As LLReflectionMapManager::reset
    /// and initReflectionMaps of the Second Life viewer and Firestorm:
    /// - the local probes leave the shaders until they are drawn again, so
    ///   that their light comes from the default probe meanwhile, and they
    ///   come back fading in as each is captured, the closest first;
    /// - the default probe keeps its capture shown (SL-20498) and is drawn
    ///   again before anything else. Without this, the ambient light of a
    ///   non-classic sky, which comes from the probes alone, kept the old
    ///   sky for up to two seconds (`DEFAULT_PERIOD`), and the local probes
    ///   longer: the night's darkness in full sun, a shadowed look all over;
    /// - during its crossfade (`set_crossfading`) the local probes wait
    ///   (LLReflectionMapManager::pause), lest they keep a sky half way,
    ///   and the default probe is drawn again and again, following the
    ///   fade, then once more on the settled sky.
    ///
    /// A local probe's capture in progress stops. One of the default probe
    /// goes on, then the default probe is drawn once more (the Second Life
    /// viewer starts it over at each change: changes close together would
    /// keep it from ever finishing).
    pub fn sky_changed(&mut self) {
        for p in self.probes.values_mut() {
            p.complete = false;
            p.last_update = None;
            p.fade = 0.0;
        }
        if self.updating.is_some_and(|u| u.key.is_some()) {
            self.updating = None;
        }
        self.sky_epoch = self.sky_epoch.wrapping_add(1);
    }

    /// Whether a crossfade to another environment is going
    /// (`EnvSelector::crossfading`), told every frame, even while the probes
    /// are not drawn. The Second Life viewer pauses the probes for the
    /// transition's length and lets the pause run on when another
    /// environment cuts that transition short: following the crossfade
    /// itself, the local probes come back as soon as the sky has settled.
    pub fn set_crossfading(&mut self, on: bool) {
        self.crossfading = on;
    }

    /// Probes for the debug overlay: (origin, radius, kind: 0 automatic,
    /// 1 manual sphere, -1 manual box, box world-to-unit transform, captured).
    pub fn debug_list(&self) -> Vec<(Vec3, f32, f32, Mat4, bool)> {
        self.probes
            .values()
            .map(|p| (p.origin, p.radius, p.kind, p.box_inv, p.complete && p.slot.is_some()))
            .collect()
    }

    pub fn counts(&self) -> (usize, usize) {
        let live = || self.probes.values().filter(|p| p.retired.is_none());
        let complete = live().filter(|p| p.complete && p.slot.is_some()).count();
        (live().count(), complete + usize::from(self.default_complete))
    }

    /// Fade out and forget the retired probes whose place is taken: no probe
    /// around them is still waiting for its capture, or [`RETIRE_LIMIT`] has
    /// passed.
    fn retire(&mut self, dt: f32, now: Instant) {
        let waiting: Vec<(Vec3, f32)> = self
            .probes
            .values()
            .filter(|p| p.kind == 0.0 && p.retired.is_none() && !p.complete)
            .map(|p| (p.origin, p.radius))
            .collect();
        let updating_key = self.updating.and_then(|u| u.key);
        let mut updating_forgotten = false;
        self.probes.retain(|k, p| {
            let Some(since) = p.retired else {
                return true;
            };
            let held =
                now.duration_since(since) < RETIRE_LIMIT && p.complete && waiting.iter().any(|(o, r)| o.distance(p.origin) < r + p.radius);
            if !held {
                p.fade -= dt;
            }
            let keep = p.fade > 0.0;
            if !keep && updating_key == Some(*k) {
                updating_forgotten = true;
            }
            keep
        });
        // a capture whose probe is forgotten goes with it: left in place
        // while the paced budget skips this frame's validation, it would
        // resume on a probe recreated under the same cell key and finish
        // the predecessor's faces on its successor
        if updating_forgotten {
            self.updating = None;
        }
    }

    /// Probes to sample and the face to capture this frame.
    /// `sky_ambiance`: the sky's reflection_probe_ambiance, the minimum
    /// ambiance of every probe (LLReflectionMapManager::updateUniforms).
    /// `now`: the world's instant, held while the photo mode freezes the
    /// world. `fade_now`: the probes' fades' own clock, which goes on in a
    /// frozen world (a new sky's probes fade back in there, the camera flies
    /// on among them) and holds only between a photo's parts and a 360°
    /// snapshot's faces, which must match.
    pub fn update(&mut self, scene: &Scene, world: &World, eye: Vec3, sky_ambiance: f32, now: Instant, fade_now: Instant) -> ProbeFrame {
        let step = |last: Option<Instant>, at: Instant| last.map(|t| at.duration_since(t).as_secs_f32()).unwrap_or(0.0).min(0.25);
        let dt = step(self.last_frame, now);
        self.last_frame = Some(now);
        // (never back: a photo's later parts in a frozen world hold an
        // older instant, which would count the time since twice)
        let fade_now = self.last_fade.map_or(fade_now, |t| t.max(fade_now));
        let fade_dt = step(self.last_fade, fade_now);
        self.last_fade = Some(fade_now);
        if self.pass.is_none() && self.last_scan.is_none_or(|t| now.duration_since(t) >= SCAN_PERIOD) {
            self.last_scan = Some(now);
            let anchor = next_anchor(self.anchor, eye);
            self.anchor = Some(anchor);
            self.pass = Some(ScanPass {
                anchor,
                ..Default::default()
            });
        }
        if let Some(mut pass) = self.pass.take() {
            if self.scan_step(&mut pass, scene, world, eye, now) {
                self.commit(pass, world, now);
            } else {
                self.pass = Some(pass);
            }
        }
        self.retire(dt, now);
        // distances, then cube slots for the closest probes (slot 0 = default)
        for p in self.probes.values_mut() {
            p.distance = (p.origin - eye).length() - p.radius;
        }
        let mut order: Vec<Key> = self.probes.keys().copied().collect();
        order.sort_by(|a, b| self.probes[a].distance.total_cmp(&self.probes[b].distance));
        let keep = self.slots.saturating_sub(1) as usize;
        let mut used = vec![false; self.slots as usize];
        if !used.is_empty() {
            used[0] = true;
        }
        for (i, k) in order.iter().enumerate() {
            let updating = self.updating.is_some_and(|u| u.key == Some(*k));
            if let Some(p) = self.probes.get_mut(k) {
                // an automatic probe past the slots fades out before its cube
                // goes, and is back at once if it returns: the default probe's
                // weight is so small that even the end of a fade cut short is
                // a step in the light. A manual probe goes at once, as in
                // LLReflectionMapManager::update.
                let leaving = i >= keep && !updating;
                if leaving {
                    p.fade -= fade_dt;
                }
                if leaving && (p.kind != 0.0 || !p.complete || p.fade <= 0.0) {
                    // free the cube index of distant probes; its capture
                    // time goes with the cube: the probe shows nothing
                    // until it is captured again, so the minimum interval
                    // must not hold that capture back when it returns
                    p.slot = None;
                    p.complete = false;
                    p.last_update = None;
                    p.fade = 0.0;
                } else if let Some(s) = p.slot
                    && let Some(u) = used.get_mut(s as usize)
                {
                    *u = true;
                }
            }
        }
        for k in order.iter().take(keep) {
            if let Some(p) = self.probes.get_mut(k)
                && p.slot.is_none()
                && let Some(free) = used.iter().position(|u| !u)
            {
                used[free] = true;
                p.slot = Some(free as u32);
            }
        }
        for k in order.iter().take(keep) {
            if let Some(p) = self.probes.get_mut(k)
                && p.complete
                && p.retired.is_none()
            {
                p.fade = (p.fade + fade_dt).min(1.0);
            }
        }
        // where the field ends: the farthest probe kept when the slots run
        // out, else the range
        let live: Vec<&Key> = order.iter().filter(|k| self.probes[*k].retired.is_none()).collect();
        let full = (keep > 0 && live.len() > keep).then(|| self.probes[live[keep - 1]].distance);
        let edge = eased_edge(self.edge, full.map_or(self.range, |f| f.min(self.range)), dt);
        self.edge = Some(edge);
        // (a frame's variant is the one its probe's refresh started under,
        // a refresh that finishes on it or that the pace leaves without a
        // capture on it included; without one, the clock's)
        let before = self.updating.map(|u| u.variant);
        let capture = self.next_capture(&order, eye, now, dt);
        let split = self
            .updating
            .map(|u| u.variant)
            .or(before)
            .unwrap_or_else(|| self.split_now(std::time::SystemTime::now()));
        // probe list for the shaders, closest first (refSphere order)
        let mut list = Vec::with_capacity(self.slots as usize);
        list.push(ProbeGpu {
            center_radius: [eye.x, eye.y, eye.z + 64.0, 4096.0],
            params: [sky_ambiance.max(0.0), 1.0, if self.default_complete { 1.0 } else { 0.0 }, 0.0],
            slot: [0; 4],
            box_inv: Mat4::IDENTITY.to_cols_array_2d(),
        });
        for k in &order {
            let Some(p) = self.probes.get(k) else {
                continue;
            };
            let Some(slot) = p.slot.filter(|_| p.complete) else {
                continue;
            };
            if list.len() >= self.slots as usize {
                break;
            }
            // (manual probes do not fade: LLReflectionMapManager keeps or
            // drops them by distance, and they are the creator's)
            let weight = if p.kind == 0.0 {
                auto_weight(p.fade, edge_fade(p.distance, edge))
            } else {
                p.fade
            };
            list.push(ProbeGpu {
                center_radius: [p.origin.x, p.origin.y, p.origin.z, p.radius],
                params: [p.ambiance.max(sky_ambiance), 1.0, weight, p.kind],
                slot: [slot, 0, 0, 0],
                box_inv: p.box_inv.to_cols_array_2d(),
            });
        }
        ProbeFrame {
            enabled: self.default_complete,
            probes: list,
            capture,
            // (`Scene::probe_lights`)
            lights: Vec::new(),
            split,
        }
    }

    /// Pick the probe capture to draw (LLReflectionMapManager::update /
    /// doProbeUpdate): finish the probe in progress, else the default probe
    /// when due, else the first by `capture_order`.
    ///
    /// A capture every frame while a probe kept waits for its first
    /// (arrival, teleport, a probe coming into the slots, a settings change:
    /// `refresh`), as in the Second Life viewer; once they all have one,
    /// the refresh goes at `refresh_per_sec` captures a second (`dt`: time
    /// since the last frame), and a probe that has its capture is not
    /// captured again until `min_interval` passed since the end of its
    /// last refresh (not per face). A
    /// difference with the Second Life viewer: a still scene gives the
    /// same captures, a change shows in the probes later than at a high
    /// frame rate, as soon as the Second Life viewer's pace at the frame
    /// rate the setting matches.
    fn next_capture(&mut self, order: &[Key], eye: Vec3, now: Instant, dt: f32) -> Option<ProbeCapture> {
        // (a probe fading out past the slots is not drawn again)
        let keep = self.slots.saturating_sub(1) as usize;
        let live = |k: &Key| self.probes.get(k).filter(|p| p.slot.is_some() && p.retired.is_none());
        // (after a change of sky, the default probe goes at once, then
        // again and again through a crossfade)
        let waiting = !self.default_complete
            || self.default_last.is_none()
            || self.default_stale()
            || self.crossfading
            || order
                .iter()
                .take(keep)
                .filter_map(live)
                .any(|p| !p.complete || p.last_update.is_none());
        self.waiting = waiting;
        if self.held {
            return None;
        }
        self.refresh_budget = (self.refresh_budget + dt * self.refresh_per_sec).min(2.0);
        if !waiting && self.refresh_budget < 1.0 {
            return None;
        }
        let capture = self.next_face(order, keep, eye, now);
        if !waiting && capture.is_some() {
            self.refresh_budget -= 1.0;
        }
        capture
    }

    /// Whether this frame's captures go one pass a frame: under a sky with
    /// a probe ambiance, unless `AURORA_PROBE_SPLIT` says otherwise.
    fn split_now(&self, now: std::time::SystemTime) -> bool {
        self.irradiance && split_now(self.split_mode, now)
    }

    /// Whether a probe starting now draws one pass a frame: the refresh of
    /// a local probe (`split_now`). A probe's first capture draws both
    /// together, so that a probe coming in (arrival, teleport, a walk) is
    /// ready in six frames, as before; the default probe, which sees the
    /// sky and the terrain only, too.
    fn split_for(&self, key: Option<Key>, now: std::time::SystemTime) -> bool {
        key.is_some_and(|k| self.probes.get(&k).is_some_and(|p| p.complete)) && self.split_now(now)
    }

    /// A probe the view needs has no capture yet, or one of a sky that is gone.
    pub fn waits(&self) -> bool {
        self.waiting
    }

    /// The default probe's capture holds a sky that is gone (`sky_changed`).
    fn default_stale(&self) -> bool {
        self.default_epoch != self.sky_epoch
    }

    /// The next capture of the probe in progress, or of the next probe due.
    fn next_face(&mut self, order: &[Key], keep: usize, eye: Vec3, now: Instant) -> Option<ProbeCapture> {
        if self.updating.is_none() {
            // a new sky: the default probe first, and only it through the
            // crossfade (`sky_changed`)
            let sky_first = self.default_stale() || self.crossfading;
            let default_due =
                sky_first || !self.default_complete || self.default_last.is_none_or(|t| now.duration_since(t) >= DEFAULT_PERIOD);
            let candidate = order
                .iter()
                .take(keep)
                .filter(|k| {
                    self.probes.get(k).is_some_and(|p| {
                        p.slot.is_some() && p.retired.is_none() && p.last_update.is_none_or(|t| now.duration_since(t) >= self.min_interval)
                    })
                })
                .min_by(|a, b| {
                    let (pa, pb) = (&self.probes[a], &self.probes[b]);
                    capture_order((pa.last_update, pa.distance), (pb.last_update, pb.distance), now)
                })
                .copied();
            let first_pass = candidate.is_some_and(|k| self.probes.get(&k).is_some_and(|p| !p.complete));
            let clock = std::time::SystemTime::now();
            let variant = self.split_now(clock);
            self.updating = if default_due && (sky_first || !(self.default_complete && first_pass)) {
                Some(Updating::start(None, variant, false, Vec3::ZERO, 0.0, 1.0))
            } else {
                candidate.map(|k| {
                    let split = self.split_for(Some(k), clock);
                    let p = &self.probes[&k];
                    Updating::start(Some(k), variant, split, p.origin, p.radius, p.near)
                })
            };
            self.capture_epoch = (!self.crossfading).then_some(self.sky_epoch);
        }
        let u = self.updating?;
        let finish = u.finish();
        let first = u.face == 0 && u.pass.irradiance();
        let capture = match u.key {
            None => {
                if finish {
                    self.default_complete = true;
                    self.default_last = Some(now);
                    if let Some(epoch) = self.capture_epoch {
                        self.default_epoch = epoch;
                    }
                }
                Some(ProbeCapture {
                    slot: 0,
                    origin: eye + Vec3::Z * 64.0,
                    near: 1.0,
                    reach: 0.0,
                    face: u.face,
                    sky_only: true,
                    finish,
                    pass: u.pass,
                    first,
                    light_scale: 1.0,
                })
            }
            Some(k) => match self.probes.get_mut(&k) {
                Some(p) if p.slot.is_some() => {
                    let slot = p.slot.unwrap_or(0);
                    if finish {
                        p.complete = true;
                        p.last_update = Some(now);
                    }
                    // the geometry this capture started from (`u`), not the
                    // probe's current one: a scan may have moved the probe
                    // since (`commit`), and the faces already drawn keep the
                    // starting viewpoint
                    Some(ProbeCapture {
                        slot,
                        origin: u.origin,
                        near: u.near,
                        reach: if p.kind == 0.0 {
                            u.radius.max(CAPTURE_REACH)
                        } else {
                            CAPTURE_REACH
                        },
                        face: u.face,
                        sky_only: false,
                        finish,
                        pass: u.pass,
                        first,
                        light_scale: local_light_scale(p.ambiance),
                    })
                }
                // the probe went away or lost its slot: start over next frame
                _ => None,
            },
        };
        self.updating = if capture.is_none() || finish { None } else { Some(u.next()) };
        capture
    }

    /// One slice of the candidate scan; true when the pass has covered every
    /// object of the scene and of the world.
    fn scan_step(&self, pass: &mut ScanPass, scene: &Scene, world: &World, eye: Vec3, now: Instant) -> bool {
        let n = scene.gpu.len();
        if self.level >= level::FULL {
            // object bounds per cell (objects that fit in a 16 m node)
            // (from the anchor, not the camera: walking does not move a
            // large cell's bounds at each scan as objects enter its range)
            let anchor = pass.anchor;
            let end = (pass.next_gpu + n.div_ceil(SCAN_SLICES).max(SCAN_MIN_SLICE)).min(n);
            for g in scene.gpu.get(pass.next_gpu..end).unwrap_or_default() {
                if !auto_candidate(g) || (g.center - anchor).length() > self.range + g.radius {
                    continue;
                }
                let cell = probe_cell(g.center, anchor);
                let lo = g.center - Vec3::splat(g.radius);
                let hi = g.center + Vec3::splat(g.radius);
                pass.cells
                    .entry(cell)
                    .and_modify(|(a, b)| {
                        *a = a.min(lo);
                        *b = b.max(hi);
                    })
                    .or_insert((lo, hi));
            }
            pass.next_gpu = end;
        } else {
            pass.next_gpu = n;
        }
        let slots = world.objects.slots.len();
        if self.level >= level::MANUAL {
            let end = (pass.next_obj + slots.div_ceil(SCAN_SLICES).max(SCAN_MIN_SLICE)).min(slots);
            for idx in pass.next_obj..end {
                let Some(o) = world.objects.get(idx) else {
                    continue;
                };
                // a mirror is a hero probe only, never a cube map of its own
                // (LLVOVolume::updateReflectionProbePtr): its box would show
                // the place without avatars wherever the mirror fades out
                let Some(rp) = o.extra.reflection_probe.filter(|rp| rp.flags & FLAG_MIRROR == 0) else {
                    continue;
                };
                let Some((pos, rot, hud)) = Scene::object_transform(world, idx, now, 0) else {
                    continue;
                };
                if hud || (pos - eye).length() > 256.0 {
                    continue;
                }
                let is_box = rp.flags & FLAG_BOX != 0;
                let (radius, kind, box_inv) = if is_box {
                    let half = o.scale * 0.5;
                    let m = Mat4::from_scale_rotation_translation(half.max(Vec3::splat(0.01)), rot, pos);
                    (half.length(), -1.0, m.inverse())
                } else {
                    (o.scale.x * 0.5, 1.0, Mat4::IDENTITY)
                };
                pass.found.insert(
                    Key::Object(o.full_id),
                    Probe {
                        origin: pos,
                        radius: radius.max(0.1),
                        kind,
                        box_inv,
                        ambiance: rp.ambiance.max(0.0),
                        near: rp.clip_distance.max(0.1),
                        slot: None,
                        complete: false,
                        last_update: None,
                        fade: 0.0,
                        distance: 0.0,
                        retired: None,
                    },
                );
            }
            pass.next_obj = end;
        } else {
            pass.next_obj = slots;
        }
        pass.next_gpu >= scene.gpu.len() && pass.next_obj >= world.objects.slots.len()
    }

    /// A finished pass becomes the candidate probes.
    fn commit(&mut self, pass: ScanPass, world: &World, now: Instant) {
        let ScanPass { cells, mut found, .. } = pass;
        for (cell, (lo, hi)) in cells {
            let mut origin = (lo + hi) * 0.5;
            let half = (hi - lo) * 0.5;
            // radius encompasses all objects, at least 8 m
            let radius = half.length().max(8.0);
            // over the ground, and the near clip (half the radius, at most
            // MAX_AUTO_NEAR) too: lifted by half the radius of a large cell,
            // a probe floated over the canopy or a tunnel's roof and saw
            // the open sky
            let near = (radius * 0.5).clamp(0.1, MAX_AUTO_NEAR);
            let ground = world.ground_height(origin).unwrap_or(f32::MIN) + 2.0;
            origin.z = origin.z.max(ground).max(ground + near);
            found.insert(
                Key::Cell(cell.0, cell.1),
                Probe {
                    origin,
                    radius,
                    kind: 0.0,
                    box_inv: Mat4::IDENTITY,
                    ambiance: 0.0,
                    near,
                    slot: None,
                    complete: false,
                    last_update: None,
                    fade: 0.0,
                    distance: 0.0,
                    retired: None,
                },
            );
        }
        // keep the state of known probes; manual probes track their object
        let mut next = HashMap::with_capacity(found.len());
        for (k, mut p) in found {
            if let Some(old) = self.probes.remove(&k) {
                let moved = (old.origin - p.origin).length() > 0.5 || (old.radius - p.radius).abs() > 0.5;
                p.slot = old.slot;
                // a manual probe that moved is drawn again before it shows,
                // as in the Second Life viewer. An automatic one keeps showing its
                // capture until a new one replaces it, its recapture waiting its
                // turn in the paced refresh like any other: objects entering a
                // large cell would else send a wide area to the default probe at
                // each scan. Its capture time is kept too: cleared, it would look
                // never captured, and every scan a vehicle crossing shifts the
                // cell bounds would recapture it at once, past both the paced
                // refresh and the minimum interval.
                p.complete = old.complete && (!moved || p.kind == 0.0);
                p.last_update = if moved && p.kind != 0.0 { None } else { old.last_update };
                p.fade = if p.complete { old.fade } else { 0.0 };
                // a capture in progress holds faces drawn at the old place:
                // drop it once the probe has moved from where that capture
                // started (in small steps too, which the scan-to-scan
                // `moved` above misses), so it starts over at its first
                // face in the new place instead of finishing a cube from
                // two positions
                let moved_from_start = p.kind != 0.0
                    && self
                        .updating
                        .is_some_and(|u| u.key == Some(k) && ((u.origin - p.origin).length() > 0.5 || (u.radius - p.radius).abs() > 0.5));
                if moved_from_start {
                    self.updating = None;
                    // in the accumulated case the scan-to-scan `moved` above
                    // stayed false, so it kept the capture, its time and
                    // its fade: clear them too, as for a probe that moved
                    // in one step. Kept, the old cube would show until a
                    // paced twelve-face refresh started, which continued
                    // movement could keep cancelling before it finished;
                    // cleared, it is drawn again at once, both passes in
                    // six frames, before it shows
                    p.complete = false;
                    p.last_update = None;
                    p.fade = 0.0;
                }
            }
            next.insert(k, p);
        }
        for (k, mut old) in self.probes.drain() {
            if old.kind == 0.0 && old.complete && old.slot.is_some() {
                old.retired.get_or_insert(now);
                next.insert(k, old);
            }
        }
        self.probes = next;
        // a capture whose probe this reconciliation dropped goes with it,
        // here, not at its next validation: at a low paced rate the
        // budget can skip that validation for several frames, and a probe
        // back under the same key by then (a manual probe's object) would
        // resume the dropped capture at its next face, with the dropped
        // probe's pinned geometry, and be marked complete on a cube that
        // is partly its predecessor's. A retired automatic probe stays
        // in `next`, so its capture is untouched (`retire` cancels it
        // when the probe is forgotten).
        if self.updating.is_some_and(|u| u.key.is_some_and(|k| !self.probes.contains_key(&k))) {
            self.updating = None;
        }
    }
}

/// The automatic probe cell of a point: its level (16 m << level) and its
/// index at that level. A cell is used when its centre is at least its own
/// size from `anchor`, the coarsest level first: about ten cells per
/// doubling of the distance, and since the cells nest, the points of one
/// cell all get it, and no two levels cover the same place.
fn probe_cell(p: Vec3, anchor: Vec3) -> (u8, IVec3) {
    for level in (1..=MAX_LEVEL).rev() {
        let size = CELL * f32::from(1u16 << level);
        let cell = (p / size).floor();
        if ((cell + Vec3::splat(0.5)) * size).distance(anchor) >= size {
            return (level, cell.as_ivec3());
        }
    }
    (0, (p / CELL).floor().as_ivec3())
}

/// Static, non-avatar, in-world objects that fit in a 16 m octree node.
fn auto_candidate(g: &ObjGpu) -> bool {
    !g.faces.is_empty() && !g.is_avatar && g.owner_avatar.is_none() && !g.hud && g.radius <= CELL * 0.5
}

#[cfg(test)]
#[path = "probes_walk.rs"]
mod walk;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Arc;

    #[test]
    fn the_demo_refreshes_its_captures_the_count_asked_then_stops() {
        assert_eq!(demo_refresh_env(None), 0);
        assert_eq!(demo_refresh_env(Some(" 10 ")), 10);
        assert_eq!(demo_refresh_env(Some("1000")), 100);
        for refused in ["-1", "2.5", "on", ""] {
            assert_eq!(demo_refresh_env(Some(refused)), 0, "{refused}");
        }
        let due: Vec<u64> = (0..5000).filter(|&f| refresh_due(f, 3)).collect();
        assert_eq!(due, [600, 1200, 1800]);
        assert!((0..5000).all(|f| !refresh_due(f, 0)));
    }

    #[test]
    fn only_a_high_ambiance_dims_the_local_lights_of_its_capture() {
        for ambiance in [0.0, 1.0, 4.0] {
            assert_eq!(local_light_scale(ambiance), 1.0, "ambiance {ambiance}");
        }
        assert_eq!(local_light_scale(8.0), 0.5);
        assert_eq!(local_light_scale(40.0), 0.1);
    }

    #[test]
    fn probe_cells_grow_with_the_distance() {
        let anchor = Vec3::new(128.0, 128.0, 32.0);
        let size = |p: Vec3| CELL * f32::from(1u16 << probe_cell(p, anchor).0);
        assert_eq!(size(anchor + Vec3::new(5.0, 3.0, 0.0)), 16.0);
        assert!(size(anchor + Vec3::new(100.0, 0.0, 0.0)) >= 32.0);
        assert!(size(anchor + Vec3::new(300.0, 0.0, 0.0)) >= 128.0);
        // the points of a cell share it: nothing in it gets a finer probe
        let far = anchor + Vec3::new(200.0, 40.0, 0.0);
        let (level, cell) = probe_cell(far, anchor);
        let s = CELL * f32::from(1u16 << level);
        let lo = cell.as_vec3() * s;
        for k in 0..64 {
            let t = Vec3::new((k % 4) as f32, ((k / 4) % 4) as f32, (k / 16) as f32) / 4.0 + Vec3::splat(0.1);
            assert_eq!(probe_cell(lo + t * s, anchor), (level, cell));
        }
        // one layer of a forest within 230 m takes less than 64 cells (one
        // per column); a real forest spreads over its height too, about 213
        // on the grid, which needs more slots than the default
        let mut cells = HashSet::new();
        for x in -15..15 {
            for y in -15..15 {
                let p = anchor + Vec3::new(x as f32 * 16.0 + 8.0, y as f32 * 16.0 + 8.0, -20.0);
                if (p - anchor).length() <= 230.0 {
                    cells.insert(probe_cell(p, anchor));
                }
            }
        }
        assert!(cells.len() < 64, "{}", cells.len());
    }

    #[test]
    fn a_probe_past_the_slots_fades_out_before_it_loses_its_cube() {
        let world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let scene = Scene::new(std::path::PathBuf::new(), world.avatar_lib.clone());
        let start = Instant::now();
        let mut m = ProbeManager {
            slots: 3,
            default_complete: true,
            default_last: Some(start),
            last_scan: Some(start),
            last_frame: Some(start),
            last_fade: Some(start),
            ..Default::default()
        };
        // (four probes for two slots: the last two are past them)
        let at = |x: f32, slot: u32| Probe {
            slot: Some(slot),
            last_update: Some(start),
            ..cell_probe(Vec3::new(x, 0.0, 0.0), 1.0, true)
        };
        m.probes.insert(cell_key(0), at(10.0, 1));
        m.probes.insert(cell_key(1), at(20.0, 2));
        let mut far = at(30.0, 4);
        far.fade = 0.5;
        m.probes.insert(cell_key(2), far);
        let manual = Key::Object(Uuid::from_u128(1));
        m.probes.insert(manual, Probe { kind: 1.0, ..at(40.0, 5) });
        let tick = Duration::from_millis(100);
        m.update(&scene, &world, Vec3::ZERO, 0.0, start + tick, start + tick);
        // the automatic one keeps its cube and fades; the manual one goes
        let p = &m.probes[&cell_key(2)];
        assert!(p.complete && p.slot.is_some() && (p.fade - 0.4).abs() < 1e-3, "{}", p.fade);
        assert!(m.probes[&manual].slot.is_none() && !m.probes[&manual].complete);
        // back within the slots: it stays and fades in, with no new capture
        m.probes.remove(&cell_key(0));
        m.update(&scene, &world, Vec3::ZERO, 0.0, start + 2 * tick, start + 2 * tick);
        let p = &m.probes[&cell_key(2)];
        assert!(p.complete && p.slot.is_some() && (p.fade - 0.5).abs() < 1e-3, "{}", p.fade);
        // still past them: at zero, the cube is free
        m.probes.insert(cell_key(0), at(10.0, 1));
        m.probes.insert(cell_key(3), at(15.0, 6));
        m.update(&scene, &world, Vec3::ZERO, 0.0, start + 10 * tick, start + 10 * tick);
        let p = &m.probes[&cell_key(2)];
        assert!(p.slot.is_none() && !p.complete && p.fade == 0.0);
    }

    #[test]
    fn captures_follow_the_legacy_priority() {
        use std::cmp::Ordering::{Greater, Less};
        let now = Instant::now() + Duration::from_secs(100);
        let ago = |s: u64| Some(now - Duration::from_secs(s));
        // never captured first, the closer of two
        assert_eq!(capture_order((None, 500.0), (ago(90), 0.0), now), Less);
        assert_eq!(capture_order((ago(90), 0.0), (None, 500.0), now), Greater);
        assert_eq!(capture_order((None, 5.0), (None, 50.0), now), Less);
        // the older of two at the same distance
        assert_eq!(capture_order((ago(20), 10.0), (ago(10), 10.0), now), Less);
        // a near probe before an older far one: 5 - 0 against 8 - 10
        assert_eq!(capture_order((ago(5), 0.0), (ago(8), 100.0), now), Less);
        // until the far one has waited long enough: 5 - 0 against 16 - 10
        assert_eq!(capture_order((ago(5), 0.0), (ago(16), 100.0), now), Greater);
    }

    #[test]
    fn the_anchor_stays_while_the_camera_crosses_its_rounding_point() {
        let first = next_anchor(None, Vec3::new(15.0, 0.0, 0.0));
        assert_eq!(first, Vec3::ZERO);
        // back and forth over 16 m, where rounding alone would flip it
        for x in [17.0, 15.0, 18.0, 14.0, 20.0] {
            assert_eq!(next_anchor(Some(first), Vec3::new(x, 0.0, 0.0)), first, "{x}");
        }
        let moved = next_anchor(Some(first), Vec3::new(21.0, 0.0, 0.0));
        assert_eq!(moved, Vec3::new(32.0, 0.0, 0.0));
        // and it does not come back at the same point
        assert_eq!(next_anchor(Some(moved), Vec3::new(15.0, 0.0, 0.0)), moved);
        // each axis on its own
        assert_eq!(next_anchor(Some(first), Vec3::new(5.0, -40.0, 3.0)), Vec3::new(0.0, -32.0, 0.0));
    }

    fn cell_probe(origin: Vec3, radius: f32, complete: bool) -> Probe {
        Probe {
            origin,
            radius,
            kind: 0.0,
            box_inv: Mat4::IDENTITY,
            ambiance: 0.0,
            near: 1.0,
            slot: complete.then_some(1),
            complete,
            last_update: None,
            fade: if complete { 1.0 } else { 0.0 },
            distance: 0.0,
            retired: None,
        }
    }

    fn cell_key(x: i32) -> Key {
        Key::Cell(0, IVec3::new(x, 0, 0))
    }

    /// Captures drawn over `frames` frames of `dt` seconds.
    fn faces_over(m: &mut ProbeManager, order: &[Key], start: Instant, frames: u32, dt: f32) -> u32 {
        (1..=frames)
            .filter(|&i| {
                let now = start + Duration::from_secs_f32(i as f32 * dt);
                m.next_capture(order, Vec3::ZERO, now, dt).is_some()
            })
            .count() as u32
    }

    #[test]
    fn a_new_probe_is_captured_a_face_every_frame() {
        let start = Instant::now();
        let mut m = ProbeManager {
            split_mode: 1,
            ..Default::default()
        };
        let mut p = cell_probe(Vec3::ZERO, 10.0, false);
        p.slot = Some(1);
        m.probes.insert(cell_key(0), p);
        let order = [cell_key(0)];
        // the default probe's six faces, then the new probe's six (its
        // first capture draws both passes together), at 240 fps
        assert_eq!(faces_over(&mut m, &order, start, 12, 1.0 / 240.0), 12);
        assert!(m.default_complete && m.probes[&cell_key(0)].complete);
    }

    #[test]
    fn a_probe_draws_its_irradiance_then_its_radiance_one_pass_a_frame() {
        let start = Instant::now();
        let captures = |split_mode: u8, irradiance: bool| {
            let mut m = ProbeManager {
                default_complete: true,
                default_last: Some(start),
                split_mode,
                irradiance,
                // (the pass order, not the pace: a capture every frame)
                refresh_per_sec: 60.0,
                min_interval: Duration::ZERO,
                ..Default::default()
            };
            // a refresh: the probe has its capture
            let mut p = cell_probe(Vec3::ZERO, 10.0, true);
            p.last_update = Some(start);
            m.probes.insert(cell_key(0), p);
            let order = [cell_key(0)];
            let mut out = Vec::new();
            // (at 30 fps the pacing leaves a capture every frame)
            while out.last().is_none_or(|c: &(CapturePass, u32, bool, bool)| !c.3) {
                let c = m
                    .next_capture(&order, Vec3::ZERO, start, 1.0 / 30.0)
                    .expect("a capture every frame");
                assert_eq!(c.slot, 1);
                out.push((c.pass, c.face, c.first, c.finish));
                assert!(out.len() <= 12);
            }
            out
        };
        // the Legacy Viewer's order (doProbeUpdate): the six irradiance
        // faces, the shadow map with the first, then the six radiance
        // faces, the filtering after the last
        let split = captures(1, true);
        let expected: Vec<_> = (0..6)
            .map(|f| (CapturePass::Irradiance, f, f == 0, false))
            .chain((0..6).map(|f| (CapturePass::Radiance, f, false, f == 5)))
            .collect();
        assert_eq!(split, expected);
        // both together, as before
        let both = captures(0, true);
        let expected: Vec<_> = (0..6).map(|f| (CapturePass::Both, f, f == 0, f == 5)).collect();
        assert_eq!(both, expected);
        // a sky without a probe ambiance has no irradiance capture: one
        // capture a face
        assert_eq!(captures(1, false), expected);
        // and a probe's first capture draws both together
        let mut m = ProbeManager {
            default_complete: true,
            default_last: Some(start),
            split_mode: 1,
            ..Default::default()
        };
        let mut p = cell_probe(Vec3::ZERO, 10.0, false);
        p.slot = Some(1);
        m.probes.insert(cell_key(0), p);
        let c = m
            .next_capture(&[cell_key(0)], Vec3::ZERO, start, 1.0 / 240.0)
            .expect("the new probe");
        assert_eq!((c.slot, c.pass, c.first), (1, CapturePass::Both, true));
    }

    #[test]
    fn the_default_probe_draws_both_passes_together() {
        let start = Instant::now();
        let mut m = ProbeManager {
            split_mode: 1,
            ..Default::default()
        };
        for f in 0..6 {
            let c = m.next_capture(&[], Vec3::ZERO, start, 1.0 / 240.0).expect("the default probe");
            assert_eq!((c.slot, c.face, c.pass, c.sky_only), (0, f, CapturePass::Both, true));
            assert_eq!((c.first, c.finish), (f == 0, f == 5));
            // its frames are measured in the variant it started under
            if f < 5 {
                assert_eq!(m.updating.map(|u| u.variant), Some(true));
            }
        }
        assert!(m.default_complete);
    }

    #[test]
    fn in_a_frozen_world_the_probes_still_fade_and_between_a_photos_parts_not() {
        let world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let scene = Scene::new(std::path::PathBuf::new(), world.avatar_lib.clone());
        let start = Instant::now();
        let mut m = ProbeManager {
            slots: 3,
            default_complete: true,
            default_last: Some(start),
            last_scan: Some(start),
            last_frame: Some(start),
            last_fade: Some(start),
            ..Default::default()
        };
        // captured again after a new sky, faded out
        let probe = Probe {
            slot: Some(1),
            last_update: Some(start),
            fade: 0.0,
            ..cell_probe(Vec3::new(10.0, 0.0, 0.0), 1.0, true)
        };
        m.probes.insert(cell_key(0), probe);
        let tick = Duration::from_millis(100);
        // the world's instant held (Freeze world), the fades' clock going on
        m.update(&scene, &world, Vec3::ZERO, 0.0, start, start + tick);
        assert!((m.probes[&cell_key(0)].fade - 0.1).abs() < 1e-3, "{}", m.probes[&cell_key(0)].fade);
        // a photo's later part: the frozen world's older instant, the fade
        // holds
        m.update(&scene, &world, Vec3::ZERO, 0.0, start, start);
        assert!((m.probes[&cell_key(0)].fade - 0.1).abs() < 1e-3, "{}", m.probes[&cell_key(0)].fade);
        // drawn live again 10 ms on: those 10 ms, counted once
        m.update(&scene, &world, Vec3::ZERO, 0.0, start, start + Duration::from_millis(110));
        assert!((m.probes[&cell_key(0)].fade - 0.11).abs() < 1e-3, "{}", m.probes[&cell_key(0)].fade);
    }

    /// The default probe and `n` local probes, all captured at `start`.
    fn settled(start: Instant, n: i32) -> (ProbeManager, Vec<Key>) {
        let mut m = ProbeManager {
            default_complete: true,
            default_last: Some(start),
            split_mode: 1,
            ..Default::default()
        };
        for x in 0..n {
            let mut p = cell_probe(Vec3::new(x as f32 * 16.0, 0.0, 0.0), 8.0, true);
            p.slot = Some(1 + x as u32);
            p.last_update = Some(start);
            m.probes.insert(cell_key(x), p);
        }
        (m, (0..n).map(cell_key).collect())
    }

    /// What the pictures of a photo mode wait for: while they are made no probe is
    /// captured, and one made before is not of this sky, nor of this place.
    #[test]
    fn a_probe_to_capture_is_told_while_they_are_held() {
        let start = Instant::now();
        let (mut m, order) = settled(start, 2);
        let mut t = start;
        captures_over(&mut m, &order, &mut t, 2, 0.016);
        assert!(!m.waits());
        m.sky_changed();
        m.held = true;
        assert!(captures_over(&mut m, &order, &mut t, 3, 0.016).iter().all(Option::is_none));
        assert!(m.waits());
        m.held = false;
        captures_over(&mut m, &order, &mut t, 60, 0.016);
        assert!(!m.waits());
    }

    #[test]
    fn a_set_made_late_is_captured_again_though_the_slots_stay() {
        let start = Instant::now();
        let (mut m, _) = settled(start, 3);
        (m.slots, m.level, m.set) = (256, level::FULL, 1);
        // fewer asked for: refused, so the 256 stay, and 64 of them are used
        m.follow(64, level::FULL, 1);
        assert!(m.probes.is_empty(), "placed again in the slots left");
        // captured meanwhile in the set that stayed
        let (captured, _) = settled(start, 3);
        (m.probes, m.default_complete) = (captured.probes, true);
        m.follow(64, level::FULL, 1);
        assert_eq!(m.probes.len(), 3, "nothing changed: the captures stay");
        // the 64 are made after all: as many slots, and nothing in them
        m.follow(64, level::FULL, 2);
        assert!(m.probes.is_empty() && !m.default_complete, "the new set is captured from the start");
    }

    #[test]
    fn changing_the_level_restarts_the_sky_even_when_the_new_set_is_refused() {
        let now = Instant::now();
        let (mut m, _) = settled(now, 3);
        (m.slots, m.level, m.set) = (8, level::FULL, 1);
        m.updating = Some(Updating::start(Some(cell_key(0)), false, false, Vec3::ZERO, 10.0, 1.0).next());
        // A refused shrink, the shrink made late, then a refused growth
        // and the growth made late. No face finishes the previous cube.
        for (slots, level, set) in [(1, level::NONE, 1), (1, level::NONE, 2), (1, level::FULL, 2), (8, level::FULL, 3)] {
            m.follow(slots, level, set);
            assert!(m.probes.is_empty() && m.updating.is_none() && !m.default_complete);
            let sky = m.next_capture(&[], Vec3::ZERO, now, 0.0).expect("sky");
            assert!(sky.sky_only && sky.first && sky.slot == 0 && sky.face == 0);
            m.follow(slots, level, set);
            assert_eq!(m.next_capture(&[], Vec3::ZERO, now, 0.0).expect("same sky").face, 1);
        }
    }

    #[test]
    fn the_windows_older_set_after_a_headset_session_is_captured_again() {
        let (mut m, _) = settled(Instant::now(), 3);
        // the eyes drew with set 5
        (m.slots, m.level, m.set) = (64, level::FULL, 5);
        m.follow(64, level::FULL, 5);
        assert_eq!(m.probes.len(), 3, "the session goes on");
        // the session ends: the window draws with its own set again
        m.follow(64, level::FULL, 2);
        assert!(
            m.probes.is_empty() && !m.default_complete,
            "none of the captures are in the window's set"
        );
    }

    /// The (slot, face) captured on each of `frames` frames of `dt` after `t`.
    fn captures_over(m: &mut ProbeManager, order: &[Key], t: &mut Instant, frames: usize, dt: f32) -> Vec<Option<(u32, u32)>> {
        (0..frames)
            .map(|_| {
                *t += Duration::from_secs_f32(dt);
                m.next_capture(order, Vec3::ZERO, *t, dt).map(|c| (c.slot, c.face))
            })
            .collect()
    }

    fn slots(captures: &[Option<(u32, u32)>]) -> Vec<Option<u32>> {
        captures.iter().map(|c| c.map(|(slot, _)| slot)).collect()
    }

    #[test]
    fn frames_that_are_compared_have_the_same_reflections() {
        let start = Instant::now();
        let (mut m, order) = settled(start, 2);
        m.refresh();
        let mut t = start;
        m.held = true;
        assert_eq!(captures_over(&mut m, &order, &mut t, 10, 1.0 / 60.0), [None; 10]);
        m.held = false;
        assert!(
            captures_over(&mut m, &order, &mut t, 1, 1.0 / 60.0)[0].is_some(),
            "they wait, no more"
        );
    }

    #[test]
    fn a_new_sky_draws_the_default_probe_first_then_the_local_ones_again() {
        let start = Instant::now();
        let (mut m, order) = settled(start, 2);
        m.sky_changed();
        // the local probes leave the shaders at once, the default one stays
        assert!(m.probes.values().all(|p| !p.complete && p.fade == 0.0 && p.last_update.is_none()));
        assert!(m.default_complete && m.default_stale());
        // the default probe first, though it was drawn just now, then each
        // local probe whole (both passes together), a face every frame
        let mut t = start;
        let got = slots(&captures_over(&mut m, &order, &mut t, 18, 1.0 / 240.0));
        assert_eq!(got[..6], [Some(0); 6], "{got:?}");
        assert_eq!(got[6..12], [Some(1); 6], "{got:?}");
        assert_eq!(got[12..], [Some(2); 6], "{got:?}");
        assert!(!m.default_stale());
        assert!(m.probes.values().all(|p| p.complete && p.last_update.is_some()));
    }

    #[test]
    fn through_a_crossfade_only_the_default_probe_is_drawn_again_and_again() {
        let start = Instant::now();
        let (mut m, order) = settled(start, 1);
        // a crossfade over 31 frames: the default probe's sixth start among
        // them runs on to the 36th, then it is drawn once more on the
        // settled sky
        m.sky_changed();
        m.set_crossfading(true);
        let mut t = start;
        let mut got = slots(&captures_over(&mut m, &order, &mut t, 31, 1.0 / 64.0));
        m.set_crossfading(false);
        got.extend(slots(&captures_over(&mut m, &order, &mut t, 17, 1.0 / 64.0)));
        assert_eq!(got[..42], [Some(0); 42], "{got:?}");
        assert_eq!(got[42..], [Some(1); 6], "{got:?}");
        assert!(m.probes[&order[0]].complete && !m.default_stale());
    }

    #[test]
    fn a_new_sky_during_the_default_probes_capture_draws_it_once_more() {
        let start = Instant::now();
        let (mut m, order) = settled(start, 1);
        // at the pace this test draws: a face a frame at 60 fps
        m.refresh_per_sec = 60.0;
        // the default probe due (two seconds on), drawn a face a frame
        let mut t = start + DEFAULT_PERIOD;
        let dt = 1.0 / 60.0;
        assert_eq!(
            captures_over(&mut m, &order, &mut t, 3, dt),
            [Some((0, 0)), Some((0, 1)), Some((0, 2))]
        );
        m.sky_changed();
        // its capture goes on, then it is drawn whole once more (half of
        // its faces held the old sky), then the local probe
        let got = captures_over(&mut m, &order, &mut t, 15, dt);
        assert_eq!(got[..3], [Some((0, 3)), Some((0, 4)), Some((0, 5))], "{got:?}");
        assert!(got[3..9].iter().enumerate().all(|(f, c)| *c == Some((0, f as u32))), "{got:?}");
        assert_eq!(slots(&got[9..]), [Some(1); 6], "{got:?}");
        assert!(!m.default_stale());
    }

    #[test]
    fn a_new_sky_stops_a_local_probes_capture() {
        let start = Instant::now();
        let (mut m, order) = settled(start, 1);
        // its refresh due at once: one pass a frame, the irradiance first
        if let Some(p) = m.probes.get_mut(&order[0]) {
            p.last_update = None;
        }
        let mut t = start;
        let dt = 1.0 / 240.0;
        assert_eq!(slots(&captures_over(&mut m, &order, &mut t, 2, dt)), [Some(1); 2]);
        m.sky_changed();
        assert!(m.updating.is_none());
        // the default probe, then the local one from its first face, both
        // passes together, as a probe never captured
        assert_eq!(slots(&captures_over(&mut m, &order, &mut t, 6, dt)), [Some(0); 6]);
        let c = m.next_capture(&order, Vec3::ZERO, t, dt).expect("the local probe");
        assert_eq!((c.slot, c.face, c.pass, c.first), (1, 0, CapturePass::Both, true));
    }

    #[test]
    fn a_completed_probe_waits_out_its_minimum_interval() {
        let start = Instant::now();
        let mut m = ProbeManager {
            default_complete: true,
            // (the default probe is not the one measured here)
            default_last: Some(start),
            refresh_per_sec: 240.0,
            min_interval: Duration::from_secs(2),
            ..Default::default()
        };
        let mut p = cell_probe(Vec3::ZERO, 8.0, true);
        p.slot = Some(1);
        p.last_update = Some(start);
        m.probes.insert(cell_key(0), p);
        let order = [cell_key(0)];
        // a whole second at a pace that allows a capture every frame: none
        assert_eq!(faces_over(&mut m, &order, start, 240, 1.0 / 240.0), 0);
        // two seconds after its capture the same probe is taken again, and
        // the default probe (due after the same two seconds) goes first
        let at = start + Duration::from_secs(2);
        let mut got = None;
        for _ in 0..6 {
            got = m.next_capture(&order, Vec3::ZERO, at, 1.0 / 30.0);
        }
        assert_eq!(got.map(|c| c.slot), Some(0));
        // the default probe done, the local one is captured at once: the
        // interval counts from its own last capture, not the default's
        let c = m.next_capture(&order, Vec3::ZERO, at, 1.0 / 30.0).expect("the local probe");
        assert_eq!(c.slot, 1);
    }

    #[test]
    fn probe_min_interval_env_parses_and_clamps() {
        assert_eq!(min_interval_env(Some("2")), Duration::from_secs(2));
        assert_eq!(min_interval_env(Some("0")), Duration::ZERO);
        assert_eq!(min_interval_env(Some("999")), Duration::from_secs(60));
        assert_eq!(min_interval_env(Some("slow")), MIN_REFRESH_INTERVAL);
        assert_eq!(min_interval_env(Some("inf")), MIN_REFRESH_INTERVAL);
        assert_eq!(min_interval_env(None), MIN_REFRESH_INTERVAL);
    }

    #[test]
    fn probe_level_env_parses_and_clamps() {
        assert_eq!(level_env(Some("3")), Some(3));
        assert_eq!(level_env(Some("0")), Some(0));
        assert_eq!(level_env(Some("9")), Some(3));
        assert_eq!(level_env(Some("full")), None);
        assert_eq!(level_env(Some("-1")), None);
        assert_eq!(level_env(None), None);
    }

    #[test]
    fn one_cube_keeps_the_whole_sky_without_local_probes() {
        let mut probes = ProbeManager::default();
        probes.follow(slots_for(level::NONE, 256), level::NONE, 1);
        assert_eq!(probes.slots, 1);
        let now = Instant::now();
        for face in 0..6 {
            let capture = probes.next_capture(&[], Vec3::ZERO, now, 0.0).expect("sky face");
            assert!(capture.sky_only && capture.slot == 0 && capture.face == face);
        }
        assert!(probes.default_complete);
        assert_eq!(slots_for(level::MANUAL, 32), 32);
        assert_eq!(slots_for(level::FULL, 256), 256);
    }

    #[test]
    fn probe_refresh_env_is_wider_than_the_slider() {
        assert_eq!(refresh_env(Some("20")), Some(20.0));
        assert_eq!(refresh_env(Some("0")), Some(1.0));
        assert_eq!(refresh_env(Some("999")), Some(240.0));
        assert_eq!(refresh_env(Some("fast")), None);
        assert_eq!(refresh_env(Some("inf")), None);
        assert_eq!(refresh_env(None), None);
    }

    #[test]
    fn the_probe_split_alternates_by_the_second() {
        let at = |s: u64| std::time::UNIX_EPOCH + Duration::from_secs(s) + Duration::from_millis(400);
        assert!(split_now(1, at(7)) && split_now(1, at(8)));
        assert!(!split_now(0, at(7)) && !split_now(0, at(8)));
        assert!(split_now(2, at(8)) && !split_now(2, at(9)));
    }

    #[test]
    fn captured_probes_are_refreshed_at_the_paced_rate() {
        let start = Instant::now();
        let mut m = ProbeManager {
            default_complete: true,
            default_last: Some(start),
            // (the global pace alone; the minimum interval has its test)
            min_interval: Duration::ZERO,
            ..Default::default()
        };
        // at 20 captures a second, whatever the default is
        m.refresh_per_sec = 20.0;
        for x in 0..4 {
            let mut p = cell_probe(Vec3::new(x as f32 * 16.0, 0.0, 0.0), 8.0, true);
            p.slot = Some(1 + x as u32);
            p.last_update = Some(start);
            m.probes.insert(cell_key(x), p);
        }
        let order: Vec<Key> = (0..4).map(cell_key).collect();
        // one second at 240 fps: about 20 captures, not 240
        let faces = faces_over(&mut m, &order, start, 240, 1.0 / 240.0);
        assert!((19..=20).contains(&faces), "{faces}");
        // the same second at 30 fps: the budget's remainder is kept, so
        // the pace is still the setting's, not a capture every other frame
        let later = start + Duration::from_secs(1);
        let faces = faces_over(&mut m, &order, later, 30, 1.0 / 30.0);
        assert!((19..=20).contains(&faces), "{faces}");
        // at 60 captures a second, 30 fps still captures every frame
        m.refresh_per_sec = 60.0;
        let later = start + Duration::from_secs(2);
        assert_eq!(faces_over(&mut m, &order, later, 30, 1.0 / 30.0), 30);
    }

    #[test]
    fn a_probe_waiting_for_its_capture_lifts_the_pacing() {
        let start = Instant::now();
        let mut m = ProbeManager {
            default_complete: true,
            default_last: Some(start),
            split_mode: 1,
            ..Default::default()
        };
        let mut done = cell_probe(Vec3::ZERO, 8.0, true);
        done.last_update = Some(start);
        m.probes.insert(cell_key(0), done);
        let mut order = vec![cell_key(0)];
        let dt = 1.0 / 240.0;
        assert!(faces_over(&mut m, &order, start, 8, dt) <= 2);
        // a probe comes into the slots: every frame again, the capture in
        // progress then the new probe's six
        let mut new = cell_probe(Vec3::new(16.0, 0.0, 0.0), 8.0, false);
        new.slot = Some(2);
        m.probes.insert(cell_key(1), new);
        order.push(cell_key(1));
        let later = start + Duration::from_secs(1);
        assert_eq!(faces_over(&mut m, &order, later, 6, dt), 6);
        let mut more = 0;
        while !m.probes[&cell_key(1)].complete {
            more += 1;
            assert!(m.next_capture(&order, Vec3::ZERO, later, dt).is_some(), "capture {more} paced");
            // (the refresh in progress had twelve captures at most to
            // go, the new probe six)
            assert!(more <= 12);
        }
        // and `refresh` draws them all again at full speed
        m.refresh();
        assert_eq!(faces_over(&mut m, &order, later, 18, dt), 18);
    }

    #[test]
    fn a_retired_probe_stays_until_the_probes_around_it_are_captured() {
        let now = Instant::now();
        let mut m = ProbeManager::default();
        let mut old = cell_probe(Vec3::ZERO, 50.0, true);
        old.retired = Some(now);
        m.probes.insert(cell_key(0), old);
        m.probes.insert(cell_key(1), cell_probe(Vec3::new(30.0, 0.0, 0.0), 20.0, false));
        // the new probe around it is not captured: full weight
        m.retire(0.5, now);
        assert_eq!(m.probes[&cell_key(0)].fade, 1.0);
        assert_eq!(m.counts().0, 1, "the retired probe is not a candidate");
        // captured: it fades out, then goes
        m.probes.get_mut(&cell_key(1)).expect("new probe").complete = true;
        m.retire(0.5, now);
        assert_eq!(m.probes[&cell_key(0)].fade, 0.5);
        m.retire(0.5, now);
        assert!(!m.probes.contains_key(&cell_key(0)));
    }

    #[test]
    fn a_retired_probe_does_not_wait_for_ever_nor_for_a_probe_elsewhere() {
        let now = Instant::now();
        let mut m = ProbeManager::default();
        let mut old = cell_probe(Vec3::ZERO, 10.0, true);
        old.retired = Some(now);
        m.probes.insert(cell_key(0), old);
        let mut near = cell_probe(Vec3::new(15.0, 0.0, 0.0), 10.0, false);
        near.slot = None;
        m.probes.insert(cell_key(1), near);
        m.retire(0.25, now + RETIRE_LIMIT);
        assert_eq!(m.probes[&cell_key(0)].fade, 0.75, "past the limit");
        m.probes.get_mut(&cell_key(0)).expect("old probe").fade = 1.0;
        m.probes.get_mut(&cell_key(1)).expect("new probe").origin = Vec3::new(500.0, 0.0, 0.0);
        m.retire(0.25, now);
        assert_eq!(m.probes[&cell_key(0)].fade, 0.75, "nothing waits around it");
    }

    #[test]
    fn a_scan_keeps_what_it_no_longer_finds_shown() {
        let world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let now = Instant::now();
        let mut m = ProbeManager::default();
        let cell = |lo: f32, hi: f32| (Vec3::splat(lo), Vec3::splat(hi));
        let pass = |cells: &[((u8, IVec3), (Vec3, Vec3))]| ScanPass {
            cells: cells.iter().copied().collect(),
            ..Default::default()
        };
        let (a, b) = ((0u8, IVec3::ZERO), (1u8, IVec3::ONE));
        m.commit(pass(&[(a, cell(40.0, 50.0))]), &world, now);
        let ka = Key::Cell(a.0, a.1);
        {
            let p = m.probes.get_mut(&ka).expect("probe");
            p.complete = true;
            p.slot = Some(3);
            p.fade = 1.0;
            p.last_update = Some(now);
        }
        // its bounds move: still shown, and its capture time kept, so the
        // paced refresh and the minimum interval still govern it
        m.commit(pass(&[(a, cell(40.0, 60.0))]), &world, now);
        let p = &m.probes[&ka];
        assert!(p.complete && p.fade == 1.0 && p.retired.is_none() && p.slot == Some(3));
        assert_eq!(p.last_update, Some(now));
        // gone from the scan: retired, not dropped; found again: back
        m.commit(pass(&[(b, cell(40.0, 60.0))]), &world, now);
        assert_eq!(m.probes[&ka].retired, Some(now));
        assert!(!m.probes[&Key::Cell(b.0, b.1)].complete);
        m.commit(pass(&[(a, cell(40.0, 60.0))]), &world, now);
        assert!(m.probes[&ka].retired.is_none() && m.probes[&ka].complete);
    }

    #[test]
    fn a_moved_automatic_cell_waits_out_the_minimum_interval() {
        let world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let now = Instant::now();
        let mut m = ProbeManager {
            refresh_per_sec: 240.0,
            min_interval: Duration::from_secs(2),
            ..Default::default()
        };
        let cell = |lo: f32, hi: f32| (Vec3::splat(lo), Vec3::splat(hi));
        let pass = |cells: &[((u8, IVec3), (Vec3, Vec3))]| ScanPass {
            cells: cells.iter().copied().collect(),
            ..Default::default()
        };
        let a = (0u8, IVec3::ZERO);
        m.commit(pass(&[(a, cell(40.0, 50.0))]), &world, now);
        let ka = Key::Cell(a.0, a.1);
        {
            let p = m.probes.get_mut(&ka).expect("probe");
            p.complete = true;
            p.slot = Some(3);
            p.fade = 1.0;
            p.last_update = Some(now);
        }
        // the cell moves a second later (a vehicle crossing it): the
        // capture and its time both stay
        m.commit(pass(&[(a, cell(40.0, 60.0))]), &world, now + Duration::from_secs(1));
        assert_eq!(m.probes[&ka].last_update, Some(now));
        assert!(m.probes[&ka].complete);
        // inside the minimum interval: no capture, budget notwithstanding
        m.default_complete = true;
        m.default_last = Some(now + Duration::from_secs(1));
        let order = [ka];
        assert!(m.next_capture(&order, Vec3::ZERO, now + Duration::from_secs(1), 1.0).is_none());
        // once due, it is captured again (the default probe is not due)
        let c = m
            .next_capture(&order, Vec3::ZERO, now + Duration::from_secs(2), 1.0)
            .expect("the moved cell, due");
        assert_eq!(c.slot, 3);
    }

    #[test]
    fn a_manual_probe_that_moved_is_captured_again_before_it_shows() {
        let world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let now = Instant::now();
        let mut m = ProbeManager::default();
        let id = Uuid::from_u128(7);
        let manual = |x: f32| Probe {
            kind: 1.0,
            ..cell_probe(Vec3::new(x, 0.0, 0.0), 5.0, false)
        };
        m.probes.insert(
            Key::Object(id),
            Probe {
                complete: true,
                slot: Some(2),
                fade: 1.0,
                ..manual(0.0)
            },
        );
        let pass = |x: f32| ScanPass {
            found: [(Key::Object(id), manual(x))].into_iter().collect(),
            ..Default::default()
        };
        m.commit(pass(0.0), &world, now);
        assert!(m.probes[&Key::Object(id)].complete, "it did not move");
        m.commit(pass(3.0), &world, now);
        assert!(!m.probes[&Key::Object(id)].complete);
        // and one no scan finds goes at once
        m.commit(ScanPass::default(), &world, now);
        assert!(!m.probes.contains_key(&Key::Object(id)));
    }

    #[test]
    fn a_capture_in_progress_of_a_moved_manual_probe_starts_over() {
        let world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let now = Instant::now();
        let mut m = ProbeManager::default();
        let id = Uuid::from_u128(11);
        let key = Key::Object(id);
        let manual = |x: f32| Probe {
            kind: 1.0,
            ..cell_probe(Vec3::new(x, 0.0, 0.0), 5.0, false)
        };
        m.probes.insert(
            key,
            Probe {
                complete: true,
                slot: Some(2),
                fade: 1.0,
                last_update: Some(now),
                ..manual(0.0)
            },
        );
        let pass = |x: f32| ScanPass {
            found: [(key, manual(x))].into_iter().collect(),
            ..Default::default()
        };
        // a refresh two faces in, at the old place
        m.updating = Some(Updating::start(Some(key), false, false, Vec3::ZERO, 5.0, 1.0).next().next());
        // still in place: the capture in progress goes on
        m.commit(pass(0.0), &world, now);
        assert_eq!(m.updating.map(|u| u.face), Some(2));
        // moved: the capture in progress is dropped, not finished
        m.commit(pass(3.0), &world, now);
        assert!(m.updating.is_none());
        assert!(!m.probes[&key].complete);
        // and the next capture starts over at the first face, in the new place
        m.default_complete = true;
        m.default_last = Some(now);
        let c = m
            .next_capture(&[key], Vec3::ZERO, now, 1.0)
            .expect("the moved probe, captured again");
        assert_eq!(c.slot, 2);
        assert_eq!(c.face, 0);
        assert_eq!(c.origin, Vec3::new(3.0, 0.0, 0.0));
        assert!(!c.finish);
    }

    #[test]
    fn a_capture_in_progress_of_a_slowly_moving_manual_probe_starts_over() {
        let world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let now = Instant::now();
        let mut m = ProbeManager::default();
        let id = Uuid::from_u128(12);
        let key = Key::Object(id);
        let manual = |x: f32| Probe {
            kind: 1.0,
            ..cell_probe(Vec3::new(x, 0.0, 0.0), 5.0, false)
        };
        m.probes.insert(
            key,
            Probe {
                complete: true,
                slot: Some(2),
                fade: 1.0,
                last_update: Some(now),
                ..manual(0.0)
            },
        );
        let pass = |x: f32| ScanPass {
            found: [(key, manual(x))].into_iter().collect(),
            ..Default::default()
        };
        // a refresh two faces in, from the origin
        m.updating = Some(Updating::start(Some(key), false, false, Vec3::ZERO, 5.0, 1.0).next().next());
        // 0.4 m of movement in one scan is within tolerance: the
        // capture in progress goes on, and its remaining faces keep the
        // geometry it started from
        m.commit(pass(0.4), &world, now);
        assert_eq!(m.updating.map(|u| u.face), Some(2));
        let c = m
            .next_capture(&[key], Vec3::ZERO, now, 1.0)
            .expect("the capture in progress, still going");
        assert_eq!(c.face, 2);
        assert_eq!(c.origin, Vec3::ZERO);
        // another 0.4 m: each scan step was small, but the probe is now
        // 0.8 m from where the capture started, so the capture is
        // dropped instead of finishing a cube from two positions, and
        // the probe is invalidated with it: the capture it kept, its
        // time and its fade go too, though no single scan step moved it
        // past the tolerance (`moved` stayed false)
        m.commit(pass(0.8), &world, now);
        assert!(m.updating.is_none());
        let p = &m.probes[&key];
        assert_eq!(p.origin, Vec3::new(0.8, 0.0, 0.0));
        assert!(!p.complete && p.last_update.is_none() && p.fade == 0.0);
        // and it is captured again at once, both passes together, at
        // its first face in the new place: the minimum interval does
        // not hold it back, per its cleared capture time, even at the
        // same instant
        m.default_complete = true;
        m.default_last = Some(now);
        let c = m
            .next_capture(&[key], Vec3::ZERO, now, 1.0)
            .expect("the invalidated probe, captured again at once");
        assert_eq!(c.slot, 2);
        assert_eq!(c.face, 0);
        assert_eq!(c.pass, CapturePass::Both);
        assert_eq!(c.origin, Vec3::new(0.8, 0.0, 0.0));
        assert!(!c.finish);
    }

    #[test]
    fn an_automatic_capture_in_progress_keeps_the_geometry_it_started_from() {
        let world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let now = Instant::now();
        let mut m = ProbeManager::default();
        let key = cell_key(0);
        m.probes.insert(
            key,
            Probe {
                slot: Some(2),
                ..cell_probe(Vec3::ZERO, 100.0, true)
            },
        );
        // a refresh two faces in, from the origin with a 100 m radius
        m.updating = Some(Updating::start(Some(key), false, false, Vec3::ZERO, 100.0, 1.0).next().next());
        // the cell moves and shrinks under it (a vehicle crossing it):
        // the probe keeps its capture and its shown cube, as before
        let moved = Probe {
            slot: Some(2),
            ..cell_probe(Vec3::new(10.0, 0.0, 0.0), 5.0, true)
        };
        m.commit(
            ScanPass {
                found: [(key, moved)].into_iter().collect(),
                ..Default::default()
            },
            &world,
            now,
        );
        assert_eq!(m.probes[&key].origin, Vec3::new(10.0, 0.0, 0.0));
        assert!(m.probes[&key].complete);
        assert_eq!(m.updating.map(|u| u.face), Some(2), "the automatic capture is not restarted");
        // but its remaining faces are drawn from where it started, with
        // the reach of the radius it started with: one viewpoint a cube
        let c = m
            .next_capture(&[key], Vec3::ZERO, now, 1.0)
            .expect("the automatic capture in progress");
        assert_eq!(c.face, 2);
        assert_eq!(c.origin, Vec3::ZERO);
        assert_eq!(c.reach, 100.0);
        assert_eq!(c.near, 1.0);
    }

    #[test]
    fn a_forgotten_probe_takes_its_capture_in_progress_with_it() {
        let now = Instant::now();
        let mut m = ProbeManager::default();
        let mut old = cell_probe(Vec3::ZERO, 50.0, true);
        old.retired = Some(now);
        old.fade = 0.4;
        m.probes.insert(cell_key(0), old);
        m.updating = Some(Updating::start(Some(cell_key(0)), false, false, Vec3::ZERO, 50.0, 1.0).next());
        // still held elsewhere: the capture is untouched
        m.probes.insert(cell_key(1), cell_probe(Vec3::new(30.0, 0.0, 0.0), 20.0, false));
        m.retire(0.1, now);
        assert!(m.updating.is_some());
        // forgotten: its capture goes with it, so it cannot resume on a
        // probe recreated under the same cell key
        m.probes.get_mut(&cell_key(1)).expect("new probe").complete = true;
        m.retire(0.5, now);
        assert!(!m.probes.contains_key(&cell_key(0)));
        assert!(m.updating.is_none());
    }

    #[test]
    fn a_dropped_probe_takes_its_capture_in_progress_with_it() {
        let world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let now = Instant::now();
        let mut m = ProbeManager::default();
        let id = Uuid::from_u128(13);
        let key = Key::Object(id);
        let manual = |x: f32| Probe {
            kind: 1.0,
            ..cell_probe(Vec3::new(x, 0.0, 0.0), 5.0, false)
        };
        m.probes.insert(
            key,
            Probe {
                complete: true,
                slot: Some(2),
                fade: 1.0,
                last_update: Some(now),
                ..manual(0.0)
            },
        );
        // a refresh one face in, from the origin
        m.updating = Some(Updating::start(Some(key), false, false, Vec3::ZERO, 5.0, 1.0).next());
        // a scan no longer finds it: dropped at once (a manual probe is
        // not retired), and its capture goes with it here, not at the
        // next validation a low paced rate may skip for several frames
        m.commit(ScanPass::default(), &world, now);
        assert!(!m.probes.contains_key(&key));
        assert!(m.updating.is_none());
        // returned under the same key in a new place: a fresh capture
        // from its first face there, not a resume of its predecessor's
        // at the second face from the origin
        m.probes.insert(
            key,
            Probe {
                slot: Some(2),
                ..manual(3.0)
            },
        );
        m.default_complete = true;
        m.default_last = Some(now);
        let c = m
            .next_capture(&[key], Vec3::ZERO, now, 1.0)
            .expect("the returned probe, captured afresh");
        assert_eq!(c.face, 0);
        assert_eq!(c.origin, Vec3::new(3.0, 0.0, 0.0));
    }

    #[test]
    fn a_retired_probes_capture_is_not_cancelled_by_the_scan_that_retires_it() {
        let world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let now = Instant::now();
        let mut m = ProbeManager::default();
        let key = cell_key(0);
        m.probes.insert(
            key,
            Probe {
                slot: Some(2),
                ..cell_probe(Vec3::ZERO, 50.0, true)
            },
        );
        m.updating = Some(Updating::start(Some(key), false, false, Vec3::ZERO, 50.0, 1.0).next());
        // gone from the scan: retired and kept shown, capture untouched
        // (it goes when `retire` forgets the probe, not here)
        m.commit(ScanPass::default(), &world, now);
        assert_eq!(m.probes[&key].retired, Some(now));
        assert_eq!(m.updating.map(|u| u.face), Some(1));
    }

    #[test]
    fn probes_fade_out_at_the_edge_of_the_field() {
        // full weight in the near 70 %, none at the edge, a ramp between
        assert_eq!(edge_fade(10.0, 100.0), 1.0);
        assert!((edge_fade(70.0, 100.0) - 1.0).abs() < 1e-5);
        assert!((edge_fade(85.0, 100.0) - 0.5).abs() < 1e-5);
        assert_eq!(edge_fade(100.0, 100.0), 0.0);
        assert_eq!(edge_fade(120.0, 100.0), 0.0);
        // around the camera: full weight, wherever the edge is
        assert_eq!(edge_fade(-5.0, -5.0), 1.0);
        assert_eq!(edge_fade(-100.0, 100.0), 1.0);
        assert_eq!(edge_fade(0.0, 3.0), 1.0);
        // slots ending close to the camera: no step at its surface, a ramp
        // wider than a metre, and nothing past an edge inside the camera's
        assert_eq!(edge_fade(0.5, 20.0), 1.0);
        assert!((edge_fade(16.0, 20.0) - 0.5).abs() < 1e-5);
        assert!((edge_fade(1.5, 3.0) - 0.5).abs() < 1e-5);
        assert_eq!(edge_fade(5.0, -5.0), 0.0);
    }

    #[test]
    fn an_automatic_probe_ends_its_fade_gently() {
        assert_eq!(auto_weight(1.0, 1.0), 1.0);
        assert_eq!(auto_weight(0.0, 1.0), 0.0);
        assert_eq!(auto_weight(1.0, 0.0), 0.0);
        // a tenth of the way from the end, a thousandth of the weight
        assert!((auto_weight(0.1, 1.0) - 0.001).abs() < 1e-6);
    }

    #[test]
    fn the_edge_of_the_field_eases_to_its_target() {
        assert_eq!(eased_edge(None, 230.0, 0.016), 230.0, "the first frame takes it");
        // the slots run out: from the range towards a closer edge
        let mut edge = 230.0;
        let first = eased_edge(Some(edge), 60.0, 0.016);
        assert!((first - 230.0).abs() < 7.0, "no jump in a frame: {first}");
        for _ in 0..1000 {
            edge = eased_edge(Some(edge), 60.0, 0.016);
        }
        assert!((edge - 60.0).abs() < 1e-1, "{edge}");
        // however far it has to go in, it comes in slowly; out, it eases
        assert!((eased_edge(Some(230.0), 10.0, 0.1) - 228.4).abs() < 1e-3);
        assert!(eased_edge(Some(60.0), 230.0, 0.1) > 90.0);
        // a long frame does not overshoot
        assert!(eased_edge(Some(230.0), 60.0, 100.0) >= 60.0);
    }

    #[test]
    fn only_automatic_probes_fade_at_the_edge() {
        let world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let scene = Scene::new(std::path::PathBuf::new(), world.avatar_lib.clone());
        let now = Instant::now();
        let mut m = ProbeManager {
            slots: 4,
            default_complete: true,
            default_last: Some(now),
            last_scan: Some(now),
            edge: Some(10.0),
            ..Default::default()
        };
        let at = |x: f32| cell_probe(Vec3::new(x, 0.0, 0.0), 1.0, true);
        m.probes.insert(cell_key(0), at(5.0));
        m.probes.insert(Key::Object(Uuid::from_u128(1)), Probe { kind: 1.0, ..at(9.0) });
        m.probes.insert(Key::Object(Uuid::from_u128(2)), Probe { kind: -1.0, ..at(10.0) });
        m.probes.insert(cell_key(1), at(11.0));
        m.probes.insert(cell_key(2), at(400.0));
        for p in m.probes.values_mut() {
            p.last_update = Some(now);
        }
        let frame = m.update(&scene, &world, Vec3::ZERO, 0.0, now, now);
        let weights: Vec<(f32, f32)> = frame.probes[1..].iter().map(|p| (p.params[3], p.params[2])).collect();
        // the first three by distance; both manual ones whole, past the edge
        assert_eq!(weights.len(), 3, "{weights:?}");
        assert_eq!(weights[1], (1.0, 1.0));
        assert_eq!(weights[2], (-1.0, 1.0));
        assert_eq!(weights[0].0, 0.0);
        assert!(weights[0].1 > 0.0 && weights[0].1 <= 1.0, "{weights:?}");
    }

    #[test]
    fn a_probe_that_lost_its_cube_is_captured_again_at_once() {
        // past the kept probes, a manual probe loses its cube at once:
        // it shows nothing until captured again, so coming back within
        // the minimum interval must not wait it out
        let world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let scene = Scene::new(std::path::PathBuf::new(), world.avatar_lib.clone());
        let now = Instant::now();
        let mut m = ProbeManager {
            slots: 3,
            default_complete: true,
            default_last: Some(now),
            last_scan: Some(now),
            min_interval: Duration::from_secs(60),
            split_mode: 1,
            ..Default::default()
        };
        let manual = Key::Object(Uuid::from_u128(7));
        // two completed automatic probes nearer the eye than the manual
        // one: with three slots the manual one is past the kept two
        for (x, k) in [(2.0, cell_key(10)), (4.0, cell_key(11))] {
            let mut p = cell_probe(Vec3::new(x, 0.0, 0.0), 1.0, true);
            p.last_update = Some(now);
            m.probes.insert(k, p);
        }
        let mut p = cell_probe(Vec3::new(50.0, 0.0, 0.0), 1.0, true);
        p.kind = 1.0;
        p.slot = Some(1);
        p.last_update = Some(now);
        m.probes.insert(manual, p);
        m.update(&scene, &world, Vec3::ZERO, 0.0, now, now);
        let p = &m.probes[&manual];
        assert!(p.slot.is_none() && !p.complete && p.last_update.is_none());
        // back within the interval, the nearer probes now far past it:
        // captured at once, the interval counts only probes that kept
        // their capture
        m.probes.get_mut(&manual).expect("the manual probe").origin.x = 1.0;
        m.probes.get_mut(&cell_key(10)).expect("near").origin.x = 400.0;
        m.probes.get_mut(&cell_key(11)).expect("near").origin.x = 401.0;
        let later = now + Duration::from_millis(400);
        let frame = m.update(&scene, &world, Vec3::ZERO, 0.0, later, later);
        assert!(frame.capture.is_some(), "the returning probe waits out the interval");
    }

    #[test]
    fn candidate_scan_is_spread_over_frames() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for ev in crate::demo::events().into_iter().chain(crate::demo::texture_stress_events(3000)) {
            world.apply(ev);
        }
        let scene = Scene::new(std::path::PathBuf::new(), world.avatar_lib.clone());
        let (idx, probe, eye) = world
            .objects
            .iter()
            .find(|(_, o)| o.extra.reflection_probe.is_some() && o.parent_id == 0)
            .map(|(idx, o)| (idx, o.full_id, o.position))
            .expect("demo reflection probe");
        // the demo's only probe is the mirror's, which is no cube map: the
        // whole scan passes over it
        let slots = world.objects.slots.len();
        let mut m = ProbeManager::default();
        let now = Instant::now();
        for _ in 0..slots.div_ceil(SCAN_MIN_SLICE) {
            m.update(&scene, &world, eye, 0.0, now, now);
        }
        assert!(m.pass.is_none(), "scan not finished");
        assert!(!m.probes.contains_key(&Key::Object(probe)), "mirror probe made a cube map");
        // as an ordinary box probe it is found at the end of the scan
        if let Some(rp) = world.objects.get_mut(idx).and_then(|o| o.extra.reflection_probe.as_mut()) {
            rp.flags &= !FLAG_MIRROR;
        }
        let steps = slots.div_ceil(slots.div_ceil(SCAN_SLICES).max(SCAN_MIN_SLICE));
        assert!(steps > 1, "{slots} slots");
        let mut m = ProbeManager::default();
        let now = Instant::now();
        for _ in 1..steps {
            m.update(&scene, &world, eye, 0.0, now, now);
            assert!(!m.probes.contains_key(&Key::Object(probe)), "pass finished too early");
        }
        m.update(&scene, &world, eye, 0.0, now, now);
        assert!(m.probes.contains_key(&Key::Object(probe)));
        // the next pass waits for the scan period
        assert!(m.pass.is_none());
        m.update(&scene, &world, eye, 0.0, now, now);
        assert!(m.pass.is_none());
        m.update(&scene, &world, eye, 0.0, now + SCAN_PERIOD, now + SCAN_PERIOD);
        assert!(m.pass.is_some());
    }
}
