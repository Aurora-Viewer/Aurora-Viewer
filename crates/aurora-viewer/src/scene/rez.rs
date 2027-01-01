// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewerobject.cpp, newview/llviewerobject.h,
//   llprimitive/object_flags.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The rez effect (Preferences › Aurora, "Rez effect"): nothing shows grey
//! while it loads. A face whose texture has not come (its slot still points
//! at the grey placeholder) is drawn as a glowing grid by the shader itself
//! (`rez_still_grey` in object.wgsl), near or far, from its first frame, and
//! fades into its texture the moment that texture shows its first pixels
//! (`Scene::rez_first_texels`): no face waits for another, nothing is ever
//! grey, and nothing is followed on the CPU for it. The colors run along
//! the brand gradient of the theme (`Palette::aurora_gradient`). A texture
//! that will not come (missing on the asset server, failing again and
//! again) leaves the grid for the grey the Legacy Viewer shows in its place
//! (`textures::MISSING`, `TextureStreamer::show_unavailable`).
//!
//! On top, the events get a whole-object effect (`DrawRecord::rez`, from
//! the units below): a bright line rising from the bottom to the top
//! (`MAX_SWEEPS` at once, near and big enough on the screen), its faces in
//! the glow pass too (`FaceDraw::rez_glow`), which spreads its light.
//!
//! Avatars: the grid replaces the loading cloud (`loading.rs`) while an
//! avatar's appearance and what it wears load, then one line goes over it
//! and what it wears, from its feet. One that was out of view is followed as
//! long as it is a cloud, and gets its grid when it comes into view. After
//! `AVATAR_GRID_LIMIT` ours, and one `loading.rs` is done with, shows
//! anyway, never as a cloud again; another keeps its grid until loaded (the
//! limit showed crowds undressed). Ours gets the line when the loading or
//! teleport screen lifts. An avatar already shown never goes back to the
//! grid: when its appearance changes (its bakes, or several worn items at
//! once) it stays as it is (a new bake waits behind the last good one,
//! `shown_bakes.rs`) until the new look is complete, then the line goes
//! over it (`Unit::outfit`). Leaving
//! (KillObject), an avatar or a deleted object gets the reverse, a derez:
//! the line comes down and leaves the grid, then it goes; its last frame
//! stays drawn that long (`Scene::collect_garbage` waits for it), never
//! more, and a slot taken again ends it at once.
//!
//! A rez in the world gets the whole object in the grid until it has
//! loaded, then the line: ours (FLAGS_CREATE_SELECTED, set by the simulator
//! on the first update of what we create, as
//! LLViewerObject::processUpdateMessage reads it) or someone else's (a new
//! object near the camera in a region we have been watching for a while:
//! the simulator sends no "just rezzed" mark for those); a quick line when
//! it is ready at once. A linkset or an avatar with what it wears is one
//! effect, driven from its root; whatever path syncs a new object
//! (`Scene::after_full_sync`) tells it.
//!
//! An object streaming in (a region arriving) waits for nothing: its faces
//! leave the grid one by one as their textures come. The biggest on the
//! screen get a glint (`rez_mode::GLINT`): the line passing over it as soon
//! as its geometry is there, hiding nothing, on `GLINT_LINES` of the
//! lines so that the events always find one.
//!
//! A line is only for what the camera sees: in view, near and big enough
//! on the screen, and not behind a wall (`Scene::segment_blocked`, a few
//! rays from the eye when the line would start); otherwise a fade, or
//! nothing.
//!
//! Nothing for: what loaded behind the loading or teleport screen, a
//! second visit of the same object (LOD switches, texture reloads),
//! temporary objects (bullets), what leaves with a region (our teleport) or
//! in a burst.

use super::Scene;
use aurora_net::RegionHandle;
use aurora_render::{Renderer, rez_mode};
use glam::{Quat, Vec3};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Length of the line's rise: longer for a taller object, within these
/// bounds (`sweep_for`); the records keep it a little longer so its last
/// frame is drawn.
const SWEEP_MIN: Duration = Duration::from_millis(550);
const SWEEP_MAX: Duration = Duration::from_millis(800);
const SWEEP_TAIL: Duration = Duration::from_millis(60);
/// Lines running at once; beyond, an object fades in from its grid.
pub const MAX_SWEEPS: usize = 6;
/// Loaded but no line free: waits this long for one, then fades in.
const SLOT_WAIT: Duration = Duration::from_millis(400);
const AVATAR_SLOT_WAIT: Duration = Duration::from_millis(400);
/// From the grid to the textures without a line.
pub const FADE: Duration = Duration::from_millis(150);
/// Farther than this, or smaller on the screen than this many pixels: the
/// grid, then a fade, no line.
const MAX_DISTANCE: f32 = 48.0;
const MIN_PIXELS: f32 = 24.0;
/// The same for avatars (whose grid stands for the cloud farther away).
const AVATAR_DISTANCE: f32 = 96.0;
const AVATAR_PIXELS: f32 = 12.0;
/// Length of a derez, how long a killed object's last frame stays drawn.
pub const DEREZ: Duration = Duration::from_millis(700);
/// More objects than this killed at once: no derez (a burst, a cleanup).
const MAX_KILLS: usize = 24;
/// Loaded within this long of its grid (from the caches): a fade, never a
/// line, so an arrival with thousands of cached objects is no firework.
const HOLOGRAM_AFTER: Duration = Duration::from_millis(300);
/// The grid of a rezzed object stays at least this long before the line:
/// its lines trace in from the base in the first 0.2 s (`REZ_INTRO` in
/// object.wgsl).
const MIN_HOLOGRAM: Duration = Duration::from_millis(300);
/// A rezzed object ready at once (from the caches, a copy in the build
/// tools) gets a quick line instead.
const QUICK_SWEEP: Duration = Duration::from_millis(300);
/// What an avatar puts on or takes off once it has been there this long
/// rezzes or derezzes on it; this many items within `OUTFIT_WINDOW` (or
/// its bakes changing) are an outfit change: one line over the avatar.
const WORN_AFTER: Duration = Duration::from_secs(4);
const OUTFIT_ITEMS: usize = 3;
const OUTFIT_WINDOW: Duration = Duration::from_millis(1500);
/// Still loading after this long: revealed anyway. An avatar out of view
/// that long is forgotten, once it is not a cloud.
const OBJECT_LIMIT: Duration = Duration::from_secs(8);
const AVATAR_GRID_LIMIT: Duration = Duration::from_secs(20);
const AVATAR_LIMIT: Duration = Duration::from_secs(30);
/// An avatar's new look still incomplete after this long: no line for it.
const OUTFIT_LIMIT: Duration = Duration::from_secs(10);
/// Glints: lines they may take at once (the others stay for the events),
/// how big on the screen an arriving object must be, how long after its
/// arrival it may get one, and how many arrivals are kept for it.
const GLINT_LINES: usize = MAX_SWEEPS - 2;
const GLINT_PIXELS: f32 = 64.0;
const GLINT_WINDOW: Duration = Duration::from_secs(4);
const GLINT_CANDIDATES: usize = 4096;
/// Candidates tried behind walls a frame (rays: `SEEN_POINTS` each at most).
const GLINT_TRIES: usize = 4;
/// Points of a unit a ray is cast to (`Scene::rez_seen`).
const SEEN_POINTS: usize = 6;
/// A new object is taken for a rez once its region and our view have been
/// there this long (what comes before is the region streaming in), and
/// within this distance of the camera.
const SETTLED: Duration = Duration::from_secs(8);
const REZ_NEAR: f32 = 40.0;
/// Prims looked at a frame in turn, for the time limits (what loads is
/// looked at when it does: `Rez::note_ready`).
const CHECKS_PER_FRAME: usize = 400;

/// Update flags of an object (object_flags.h).
const FLAGS_USE_PHYSICS: u32 = 1 << 0;
const FLAGS_TEMPORARY_ON_REZ: u32 = 1 << 29;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    /// Followed, nothing shown yet.
    Waiting,
    /// The grid, since then.
    Hologram(Instant),
    /// The line, started then.
    Sweep(Instant),
    /// From the grid to the textures without a line, started then.
    Fade(Instant),
    /// Killed: the line coming down, started then.
    Derez(Instant),
}

struct Unit {
    id: Uuid,
    avatar: bool,
    /// Just rezzed in the world (ours or someone else's).
    rezzed: bool,
    /// An avatar already shown whose appearance changed: never the grid,
    /// the line once its new look is complete.
    outfit: bool,
    /// A glint over an object arriving (no grid, nothing hidden).
    glint: bool,
    /// Arrived, or came into view (the later).
    since: Instant,
    /// Length of its line or fade, once started.
    sweep: Duration,
    phase: Phase,
    /// Its prims (the root first): a linkset, an avatar and what it wears.
    members: Vec<usize>,
    /// What their records hold, and whether their faces are in the glow
    /// pass for it (the lines, and the grids near enough for one).
    value: [u32; 4],
    glow: bool,
    waiting_line: Option<Instant>,
}

/// What the effect counted (the demo's log, the report of the
/// preferences' test).
#[derive(Debug, Default, Clone, Copy)]
pub struct RezStats {
    pub holograms: u32,
    pub sweeps: u32,
    /// Glints over objects arriving.
    pub glints: u32,
    /// Lines not started: the unit was behind a wall.
    pub hidden: u32,
    /// From the grid to the textures without a line.
    pub fades: u32,
    /// Loaded with every line busy: a fade instead.
    pub no_line: u32,
    pub rezzed: u32,
    pub derezzed: u32,
    /// Worn items rezzed or derezzed on their avatar, outfit changes.
    pub worn: u32,
    pub outfits: u32,
    /// Faces that left the grid the shader drew for them, as their
    /// texture came.
    pub face_fades: u32,
    /// Units followed at the last update (the grids, lines and fades).
    pub units: usize,
}

#[derive(Default)]
pub struct Rez {
    /// The option (and not "reduce motion"); off, the records hold nothing.
    pub enabled: bool,
    /// Every start and end in the log (demo).
    pub log: bool,
    pub stats: RezStats,
    /// Objects synced for the first time since the last update.
    arrivals: Vec<usize>,
    /// Objects arriving that may get a glint: slot, id, arrival.
    glint_candidates: VecDeque<(usize, Uuid, Instant)>,
    /// Units to look at now: one of their textures showed its first
    /// pixels or their geometry was built.
    ready: Vec<usize>,
    watching_since: Option<Instant>,
    units: HashMap<usize, Unit>,
    member_of: HashMap<usize, usize>,
    /// Units loading, looked at in turn; units sweeping (a line or a
    /// derez); units fading.
    queue: VecDeque<usize>,
    sweeping: Vec<usize>,
    fading: Vec<usize>,
    /// When each region's first object came.
    regions: HashMap<RegionHandle, Instant>,
    /// Avatars present, since when, and their appearance (their bakes) at
    /// the last look, to see it change.
    avatars_seen: HashMap<Uuid, (Instant, u64)>,
    /// Avatars the world hides on purpose (derendered, or not a friend with
    /// Show Friends Only) that were seen before: put back, they simply
    /// reappear, they are not an arrival.
    away: HashSet<Uuid>,
    /// Avatars shown by the grid's time limit while still loading: never a
    /// cloud again.
    revealed: HashSet<usize>,
    /// Worn items that came lately, by avatar (an outfit change brings
    /// several at once).
    worn_lately: HashMap<usize, Vec<(Instant, usize)>>,
    /// Prims whose records must lose the effect (their unit is gone).
    to_clear: Vec<usize>,
    /// Faces fading from the grid into their texture: record, the value
    /// written, until when.
    face_fades: Vec<(u32, [u32; 4], Instant)>,
    /// When the counts last went to the log.
    logged_at: Option<Instant>,
    /// A look for some objects or avatars by id, whatever the frame's
    /// (the demo's side-by-side comparison, `AURORA_DEMO_REZ_EFFECT=styles`).
    pub styles: HashMap<Uuid, u32>,
    /// Those of them followed, by slot (a derez finds its look there).
    styled: HashMap<usize, u32>,
}

/// The records' value of a phase: x its start on the animation clock, y
/// its mode (bits 0–7), the line's length in ms (8–19) and a look of its
/// own (20–23, 0: the frame's), z and w bottom and height (f32 bits).
pub fn record_value(mode: u32, start_ms: u32, sweep: Duration, bottom: f32, height: f32) -> [u32; 4] {
    let ms = (sweep.as_millis() as u32).min(0xFFF);
    [start_ms, mode | ms << 8, bottom.to_bits(), height.to_bits()]
}

/// `value` with a look of its own (`AURORA_REZ_STYLE`'s numbers; 0 keeps
/// the frame's).
fn with_style(mut value: [u32; 4], style: u32) -> [u32; 4] {
    value[1] = value[1] & !(0xF << 20) | (style & 0xF) << 20;
    value
}

/// How long the line takes to rise over `height` metres: a little longer
/// for a building than for a cup.
pub fn sweep_for(height: f32) -> Duration {
    let ms = 520.0 + 60.0 * height.max(0.0);
    Duration::from_millis(ms as u64).clamp(SWEEP_MIN, SWEEP_MAX)
}

/// How well the camera sees an object `pixels` wide on the screen whose
/// direction makes `cos_axis` with the view's axis: its size, down to 40 %
/// at the edge of the view (`cos_half_fov`), where a line is barely seen.
pub fn view_score(pixels: f32, cos_axis: f32, cos_half_fov: f32) -> f32 {
    let centre = if cos_half_fov < 1.0 {
        ((cos_axis - cos_half_fov) / (1.0 - cos_half_fov)).clamp(0.0, 1.0)
    } else {
        1.0
    };
    pixels * (0.4 + 0.6 * centre)
}

/// Whether a new object (a root, not worn) is a rez in the world rather
/// than the region streaming in: ours by its flag (which the simulator
/// sends to its creator only), someone else's by being new near us in a
/// region we have been watching for a while. Temporary and fast physical
/// objects (bullets, debris) are not.
pub fn is_fresh_rez(update_flags: u32, settled_for: Option<Duration>, distance: f32, speed: f32) -> bool {
    if update_flags & FLAGS_TEMPORARY_ON_REZ != 0 || update_flags & FLAGS_USE_PHYSICS != 0 && speed > 2.0 {
        return false;
    }
    if update_flags & crate::build::FLAGS_CREATE_SELECTED != 0 {
        return true;
    }
    settled_for.is_some_and(|d| d >= SETTLED) && distance <= REZ_NEAR
}

/// Vertical half extent of a box of `scale` turned by `rot`.
fn half_height(scale: Vec3, rot: Quat) -> f32 {
    let (x, y, z) = (rot * Vec3::X, rot * Vec3::Y, rot * Vec3::Z);
    0.5 * (x.z.abs() * scale.x + y.z.abs() * scale.y + z.z.abs() * scale.z)
}

/// Faces take an effect's `value` (or lose it, at zero): their records,
/// and their place in the glow pass when `glow` asks for it, which only
/// the effect gave them (`FaceDraw::rez_glow`). Whether one changed its
/// glow.
pub(super) fn rez_faces(renderer: &mut Renderer, faces: &mut [super::FaceDraw], value: [u32; 4], glow: bool) -> bool {
    let want = glow && value[1] != rez_mode::NONE;
    let mut changed = false;
    for f in faces {
        renderer.records.set_rez(f.record, value);
        if want && !f.glow {
            f.glow = true;
            f.rez_glow = true;
            changed = true;
        } else if !want && f.rez_glow {
            f.glow = false;
            f.rez_glow = false;
            changed = true;
        }
    }
    changed
}

/// What a unit does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Stay,
    Hologram,
    Sweep,
    /// The short line of what was ready at once.
    Quick,
    /// From the grid to the textures, no line.
    Fade,
    /// Shown as before (and forgotten).
    Drop,
}

/// Since when a unit waits and since when its grid has been there, for
/// their time limits: they do not count for an avatar still `loading`
/// (loading.rs, which has its own).
fn times(phase: Phase, loading: bool, since: Instant, now: Instant) -> (Duration, Duration) {
    if loading {
        return (Duration::ZERO, Duration::ZERO);
    }
    let in_phase = match phase {
        Phase::Hologram(t) => now.duration_since(t),
        _ => Duration::ZERO,
    };
    (now.duration_since(since), in_phase)
}

/// The decision for a unit not sweeping yet. `outfit`: an avatar already
/// shown whose look changed; `near`: in view, near and big enough for a
/// line; `age`: since it arrived or we started watching; `in_phase`:
/// since its grid showed.
#[allow(clippy::too_many_arguments)]
fn next_step(
    phase: Phase,
    avatar: bool,
    outfit: bool,
    rezzed: bool,
    loaded: bool,
    near: bool,
    watching: bool,
    age: Duration,
    in_phase: Duration,
) -> Step {
    if !watching {
        // behind a loading screen: what is ready simply shows
        return if loaded && !avatar || outfit { Step::Drop } else { Step::Stay };
    }
    match phase {
        Phase::Waiting if outfit => {
            // drawn as it is meanwhile (its old bakes, what has come of
            // its new items): the line over the new look once complete,
            // when it is seen
            if loaded && near {
                Step::Sweep
            } else if loaded || age > OUTFIT_LIMIT {
                Step::Drop
            } else {
                Step::Stay
            }
        }
        Phase::Waiting if avatar => {
            // (out of view or far: the cloud, as before)
            if !near {
                if age > AVATAR_LIMIT { Step::Drop } else { Step::Stay }
            } else if loaded {
                Step::Sweep
            } else {
                Step::Hologram
            }
        }
        Phase::Waiting => {
            // a rezzed object ready at once (the others start in the grid)
            if !loaded {
                Step::Hologram
            } else if near {
                Step::Quick
            } else {
                Step::Drop
            }
        }
        Phase::Hologram(_) if avatar => {
            // an avatar's grid stays until it can really be drawn (the
            // signal that ends its cloud: `loading.rs`), so the line never
            // ends on a cloud or a grey body; past the limit it shows anyway
            if loaded || in_phase >= AVATAR_GRID_LIMIT {
                if near { Step::Sweep } else { Step::Fade }
            } else {
                Step::Stay
            }
        }
        Phase::Hologram(_) => {
            // (still loading, or the grid of a rezzed object shown a moment)
            if !loaded && in_phase < OBJECT_LIMIT || rezzed && in_phase < MIN_HOLOGRAM {
                Step::Stay
            } else if !rezzed && loaded && in_phase < HOLOGRAM_AFTER || !near {
                // from the caches, or no line for it
                Step::Fade
            } else {
                Step::Sweep
            }
        }
        Phase::Sweep(_) | Phase::Fade(_) | Phase::Derez(_) => Step::Stay,
    }
}

impl Rez {
    /// An avatar of the world seen again: whether it starts a unit and
    /// whether that one is an outfit change.
    fn avatar_look(&mut self, id: Uuid, look: u64, now: Instant, watching: bool, ours: bool, lifted: bool) -> (bool, bool) {
        let Some((since, seen)) = self.avatars_seen.get_mut(&id) else {
            self.avatars_seen.insert(id, (now, look));
            return (true, false);
        };
        if self.away.remove(&id) {
            // put back after the world hid it: the same avatar, already on
            // screen before, with no effect (what it wears is not "put on"
            // either: it is not settled again for a while)
            *since = now;
            *seen = look;
            return (false, false);
        }
        // an outfit change (its bakes), once it has been there a while: one
        // line over it once its new look is there; ours also when the
        // loading or teleport screen lifts (as an arrival)
        let changed = *seen != look && watching && now.duration_since(*since) >= WORN_AFTER;
        *seen = look;
        if changed {
            self.stats.outfits += 1;
        }
        let arrival = ours && lifted;
        (changed || arrival, changed && !arrival)
    }

    /// The avatars gone from the world are forgotten, except those it keeps
    /// out on purpose (`hidden`): they are `away`, and put back they are not
    /// an arrival.
    fn keep_away(&mut self, present: &HashSet<Uuid>, hidden: impl Fn(&Uuid) -> bool) {
        self.avatars_seen.retain(|id, _| present.contains(id) || hidden(id));
        for id in self.avatars_seen.keys() {
            if !present.contains(id) {
                self.away.insert(*id);
            }
        }
        self.away.retain(|id| self.avatars_seen.contains_key(id));
    }

    /// An object synced for the first time (`Scene::sync_arrivals`).
    pub fn arrived(&mut self, idx: usize) {
        if self.enabled {
            self.arrivals.push(idx);
        }
    }

    /// Prim `idx` may have finished loading (a texture's first pixels, its
    /// geometry built): its unit is looked at this frame.
    pub fn note_ready(&mut self, idx: usize) {
        if let Some(&root) = self.member_of.get(&idx) {
            self.ready.push(root);
        }
    }

    /// What the records of prim `idx` hold, and whether its faces glow for
    /// it, for faces built again.
    pub fn value_of(&self, idx: usize) -> Option<([u32; 4], bool)> {
        let root = self.member_of.get(&idx)?;
        self.units.get(root).map(|u| (u.value, u.glow)).filter(|(v, _)| v[1] != 0)
    }

    /// Prim `idx` leaves the scene.
    pub fn forget(&mut self, idx: usize) {
        self.styled.remove(&idx);
        self.revealed.remove(&idx);
        if let Some(root) = self.member_of.remove(&idx)
            && let Some(u) = self.units.get_mut(&root)
        {
            u.members.retain(|&m| m != idx);
        }
        if let Some(u) = self.units.remove(&idx) {
            for m in u.members {
                if m != idx {
                    self.member_of.remove(&m);
                    self.to_clear.push(m);
                }
            }
        }
    }

    /// Lines running.
    pub fn sweeping(&self) -> usize {
        self.sweeping.len()
    }

    /// Switching presentation while the first grid is already visible
    /// must cover that resident too, without hiding later outfit changes.
    pub(super) fn arriving(&self, idx: usize, id: Uuid) -> bool {
        self.units
            .get(&idx)
            .is_some_and(|u| u.avatar && !u.outfit && u.id == id && matches!(u.phase, Phase::Waiting | Phase::Hologram(_)))
    }

    /// Avatar `idx` is drawn by the effect (its grid, its line or its
    /// fade), or was shown by the grid's time limit: no cloud for it, and
    /// not hidden while it loads.
    pub fn shows_avatar(&self, idx: usize) -> bool {
        self.revealed.contains(&idx)
            || self
                .units
                .get(&idx)
                .is_some_and(|u| u.avatar && matches!(u.phase, Phase::Hologram(_) | Phase::Sweep(_) | Phase::Fade(_)))
    }

    /// Slot `idx` of a killed object is still being derezzed: its GPU
    /// state waits.
    pub fn holds(&self, idx: usize, now: Instant) -> bool {
        self.member_of
            .get(&idx)
            .and_then(|r| self.units.get(r))
            .is_some_and(|u| matches!(u.phase, Phase::Derez(t) if now.duration_since(t) < DEREZ + SWEEP_TAIL))
    }

    fn add_unit(&mut self, root: usize, unit: Unit) {
        if let Some(&style) = self.styles.get(&unit.id) {
            self.styled.insert(root, style);
        }
        for &m in &unit.members {
            self.member_of.insert(m, root);
        }
        self.units.insert(root, unit);
        self.queue.push_back(root);
    }

    fn remove_unit(&mut self, root: usize) -> Option<Unit> {
        let u = self.units.remove(&root)?;
        for m in &u.members {
            self.member_of.remove(m);
        }
        Some(u)
    }

    fn style_of(&self, root: usize) -> u32 {
        self.styled.get(&root).copied().unwrap_or(0)
    }
}

/// Quick rez/derez durations for Show / Hide (`snapshot::isolate`) transitions.
const ISOLATE_SWEEP: Duration = Duration::from_millis(280);
const ISOLATE_DEREZ: Duration = Duration::from_millis(380);
/// Caps so mass-hiding a dense region never spikes blended face sorting.
const ISOLATE_MAX_ROOTS: usize = 20;
const ISOLATE_MAX_FACES: usize = 1200;
const ISOLATE_SINGLE_MAX_FACES: usize = 2400;

struct SavedFacePass {
    record: u32,
    pass: super::Pass,
    alpha_blend: bool,
    alpha_mask: Option<bool>,
}

struct IsolateFade {
    hiding: bool,
    started: Instant,
    duration: Duration,
    members: Vec<usize>,
    targets: Vec<(usize, (bool, bool))>,
    saved_passes: Vec<(usize, Vec<SavedFacePass>)>,
}

#[derive(Default)]
pub(super) struct IsolateFades {
    active: Vec<IsolateFade>,
    held_visible: HashSet<usize>,
    values: HashMap<usize, [u32; 4]>,
}

impl IsolateFades {
    pub(super) fn holds_visible(&self, idx: usize) -> bool {
        self.held_visible.contains(&idx)
    }

    pub(super) fn owns(&self, idx: usize) -> bool {
        self.held_visible.contains(&idx) || self.values.contains_key(&idx) || self.active.iter().any(|f| f.members.contains(&idx))
    }

    /// Keep a hiding fade's saved classification in step when `reclassify_slots`
    /// updates a face after texture pixels arrive mid-fade, and defer
    /// `Blend -> Opaque/Mask` transitions so faces stay blended until the fade ends.
    pub(super) fn sync_saved_pass(
        &mut self,
        idx: usize,
        record: u32,
        old_pass: super::Pass,
        pass: super::Pass,
        alpha_blend: bool,
        alpha_mask: bool,
    ) -> bool {
        let defer_blend = old_pass == super::Pass::Blend && !matches!(pass, super::Pass::Blend | super::Pass::Hidden);
        for fade in &mut self.active {
            if !fade.hiding || !fade.members.contains(&idx) {
                continue;
            }
            if let Some((_, saved)) = fade.saved_passes.iter_mut().find(|(m, _)| *m == idx) {
                if let Some(entry) = saved.iter_mut().find(|s| s.record == record) {
                    entry.pass = pass;
                    entry.alpha_blend = alpha_blend;
                    entry.alpha_mask = Some(alpha_mask);
                    return true;
                }
                if defer_blend {
                    saved.push(SavedFacePass {
                        record,
                        pass,
                        alpha_blend,
                        alpha_mask: Some(alpha_mask),
                    });
                    return true;
                }
            } else if defer_blend {
                fade.saved_passes.push((
                    idx,
                    vec![SavedFacePass {
                        record,
                        pass,
                        alpha_blend,
                        alpha_mask: Some(alpha_mask),
                    }],
                ));
                return true;
            }
        }
        false
    }

    pub(super) fn value_of(&self, idx: usize) -> Option<([u32; 4], bool)> {
        self.values.get(&idx).copied().map(|v| (v, true))
    }

    pub(super) fn forget(&mut self, idx: usize) {
        self.held_visible.remove(&idx);
        self.values.remove(&idx);
        for f in &mut self.active {
            f.members.retain(|&m| m != idx);
            f.targets.retain(|(m, _)| *m != idx);
            f.saved_passes.retain(|(m, _)| *m != idx);
        }
        self.active.retain(|f| !f.members.is_empty());
    }

    /// Keep a hiding object's derez fade blended across a mid-fade geometry
    /// rebuild (`Scene::finish_faces`, `preserve_saved = false`) or LOD fade
    /// completion (`Scene::end_lod_fade`, `preserve_saved = true`).
    pub(super) fn rebuild_hiding_faces(
        &mut self,
        idx: usize,
        renderer: &mut Renderer,
        faces: &mut [super::FaceDraw],
        promote: bool,
        preserve_saved: bool,
    ) {
        let Some(fade) = self.active.iter_mut().find(|f| f.hiding && f.members.contains(&idx)) else {
            return;
        };
        let mut kept: Vec<SavedFacePass> = Vec::new();
        if preserve_saved {
            for (m, saved) in &mut fade.saved_passes {
                if *m == idx {
                    kept.extend(saved.drain(..).filter(|s| faces.iter().any(|f| f.record == s.record)));
                }
            }
        }
        fade.saved_passes.retain(|(m, _)| *m != idx);
        if promote {
            let (newly_saved, _) = promote_derez_faces(renderer, idx, faces);
            for entry in newly_saved {
                if !kept.iter().any(|s| s.record == entry.record) {
                    kept.push(entry);
                }
            }
        }
        if !kept.is_empty() {
            fade.saved_passes.push((idx, kept));
        }
    }
}

fn promote_derez_faces(renderer: &mut Renderer, idx: usize, faces: &mut [super::FaceDraw]) -> (Vec<SavedFacePass>, bool) {
    let mut saved = Vec::new();
    let mut changed = false;
    for (fi, f) in faces.iter_mut().enumerate() {
        if f.pass == super::Pass::Hidden || f.pass == super::Pass::Blend {
            continue;
        }
        let orig_pass = f.pass;
        f.pass = super::Pass::Blend;
        changed = true;
        let mut orig_alpha_blend = false;
        if let Some(mut r) = renderer.records.get(f.record).copied() {
            orig_alpha_blend = (r.flags[0] & aurora_render::flags::ALPHA_BLEND) != 0;
            r.flags[0] |= aurora_render::flags::ALPHA_BLEND;
            renderer.records.set(f.record, r);
        }
        renderer.records.set_face(f.record, super::cull_face(f, idx, fi == 0));
        saved.push(SavedFacePass {
            record: f.record,
            pass: orig_pass,
            alpha_blend: orig_alpha_blend,
            alpha_mask: None,
        });
    }
    (saved, changed)
}

impl Scene {
    fn finish_isolate_fade(&mut self, renderer: &mut Renderer, world: &crate::world::World, fade: IsolateFade, use_targets: bool) {
        for (m, saved) in &fade.saved_passes {
            if self.rez.units.contains_key(m) || self.rez.member_of.contains_key(m) {
                continue;
            }
            let lod_fading = self.lod_fade.is_fading(*m);
            let Some(g) = self.gpu.get_mut(*m) else {
                continue;
            };
            let mut changed = false;
            let mut reclassified = false;
            for (fi, f) in g.faces.iter_mut().enumerate() {
                if let Some(orig) = saved.iter().find(|s| s.record == f.record) {
                    f.pass = orig.pass;
                    if let Some(mut r) = renderer.records.get(f.record).copied() {
                        if orig.alpha_blend {
                            r.flags[0] |= aurora_render::flags::ALPHA_BLEND;
                        } else {
                            r.flags[0] &= !aurora_render::flags::ALPHA_BLEND;
                        }
                        if let Some(mask) = orig.alpha_mask {
                            if mask {
                                r.flags[0] |= aurora_render::flags::ALPHA_MASK;
                            } else {
                                r.flags[0] &= !aurora_render::flags::ALPHA_MASK;
                            }
                            reclassified = true;
                        }
                        renderer.records.set(f.record, r);
                    }
                    let face = super::cull_face(f, *m, fi == 0);
                    renderer
                        .records
                        .set_face(f.record, if lod_fading { super::lod_fade::routed(face) } else { face });
                    changed = true;
                }
            }
            if changed {
                g.special = super::is_special(&g.faces);
                self.list_index.set(*m, g);
                if reclassified {
                    self.pick.changed(*m);
                }
            }
        }
        let clear: Vec<usize> = fade
            .members
            .iter()
            .copied()
            .filter(|m| !self.rez.units.contains_key(m) && !self.rez.member_of.contains_key(m))
            .collect();
        self.write_rez(renderer, &clear, [0; 4], false);
        for m in &clear {
            for f in self.lod_fade.old_faces(*m) {
                renderer.records.set_rez(f.record, [0; 4]);
            }
        }

        if fade.hiding {
            if use_targets {
                for &(m, out) in &fade.targets {
                    let anchor = self.anchors.of(m);
                    if let Some(g) = self.gpu.get_mut(m)
                        && (g.hidden, g.unseen) != out
                    {
                        (g.hidden, g.unseen) = out;
                        renderer.cull.objects.set(m, g.cull_object(m, anchor));
                    }
                }
            } else {
                for &m in &fade.members {
                    let Some(hud) = self.gpu.get(m).map(|g| g.hud) else {
                        continue;
                    };
                    let out = self.photo_isolation_out(world, m, hud);
                    let anchor = self.anchors.of(m);
                    if let Some(g) = self.gpu.get_mut(m)
                        && (g.hidden, g.unseen) != out
                    {
                        (g.hidden, g.unseen) = out;
                        renderer.cull.objects.set(m, g.cull_object(m, anchor));
                    }
                }
            }
        }
    }

    pub(super) fn cancel_isolate_fades_for_diff(&mut self, renderer: &mut Renderer, world: &crate::world::World) {
        if self.iso_fades.active.is_empty() {
            return;
        }
        self.iso_fades.held_visible.clear();
        self.iso_fades.values.clear();
        let active = std::mem::take(&mut self.iso_fades.active);
        for fade in active {
            self.finish_isolate_fade(renderer, world, fade, true);
        }
    }

    fn flush_isolate_fades(&mut self, renderer: &mut Renderer, world: &crate::world::World) {
        if self.iso_fades.active.is_empty() {
            return;
        }
        self.iso_fades.held_visible.clear();
        self.iso_fades.values.clear();
        let active = std::mem::take(&mut self.iso_fades.active);
        for fade in active {
            self.finish_isolate_fade(renderer, world, fade, false);
        }
    }

    fn update_isolate_fades(&mut self, renderer: &mut Renderer, world: &crate::world::World, covered: bool, now: Instant) {
        if self.iso_fades.active.is_empty() {
            return;
        }
        if !self.rez.enabled || covered || self.isolate_fade_flush || self.held_at.is_some() {
            self.flush_isolate_fades(renderer, world);
            return;
        }
        let mut finished = Vec::new();
        let mut i = 0;
        while i < self.iso_fades.active.len() {
            let done = {
                let f = &self.iso_fades.active[i];
                now.duration_since(f.started) >= f.duration + SWEEP_TAIL
            };
            if done {
                finished.push(self.iso_fades.active.swap_remove(i));
            } else {
                i += 1;
            }
        }
        for fade in finished {
            for &m in &fade.members {
                self.iso_fades.held_visible.remove(&m);
                self.iso_fades.values.remove(&m);
            }
            self.finish_isolate_fade(renderer, world, fade, false);
        }
    }

    pub(super) fn start_isolate_fades(
        &mut self,
        renderer: &mut Renderer,
        world: &crate::world::World,
        hiding: Vec<(usize, (bool, bool))>,
        showing: Vec<usize>,
    ) {
        let apply_hidden = |scene: &mut Scene, renderer: &mut Renderer, targets: &[(usize, (bool, bool))]| {
            for &(idx, out) in targets {
                let anchor = scene.anchors.of(idx);
                if let Some(g) = scene.gpu.get_mut(idx)
                    && (g.hidden, g.unseen) != out
                {
                    (g.hidden, g.unseen) = out;
                    renderer.cull.objects.set(idx, g.cull_object(idx, anchor));
                }
            }
        };
        let Some(view) = self.last_cull else {
            apply_hidden(self, renderer, &hiding);
            return;
        };
        let root_of = |idx: usize| -> usize {
            let mut cur = idx;
            while let Some(o) = world.objects.get(cur)
                && o.parent_id != 0
                && let Some(p) = world.objects.parent_of(o)
                && p != cur
            {
                cur = p;
            }
            cur
        };

        struct Group {
            root: usize,
            hiding: bool,
            members: Vec<usize>,
            targets: Vec<(usize, (bool, bool))>,
            face_count: usize,
            distance: f32,
        }

        let mut grouped: HashMap<(usize, bool), (Vec<usize>, Vec<(usize, (bool, bool))>)> = HashMap::new();
        for (idx, out) in hiding {
            let entry = grouped.entry((root_of(idx), true)).or_default();
            entry.0.push(idx);
            entry.1.push((idx, out));
        }
        for idx in showing {
            let entry = grouped.entry((root_of(idx), false)).or_default();
            entry.0.push(idx);
        }

        let mut candidates = Vec::new();
        for ((root, is_hiding), (members, targets)) in grouped {
            let busy = members
                .iter()
                .any(|m| self.rez.units.contains_key(m) || self.rez.member_of.contains_key(m));
            if busy {
                if is_hiding {
                    apply_hidden(self, renderer, &targets);
                }
                continue;
            }
            let mut visible = false;
            let mut distance = f32::MAX;
            let (rv, rd) = self.rez_visible(&view, root);
            if rv {
                visible = true;
                distance = rd;
            } else {
                for &m in &members {
                    let (mv, md) = self.rez_visible(&view, m);
                    if mv {
                        visible = true;
                        distance = distance.min(md);
                    }
                }
            }
            let face_count: usize = members.iter().filter_map(|&m| self.gpu.get(m)).map(|g| g.faces.len()).sum();
            if !visible || face_count == 0 {
                if is_hiding {
                    apply_hidden(self, renderer, &targets);
                }
                continue;
            }
            candidates.push(Group {
                root,
                hiding: is_hiding,
                members,
                targets,
                face_count,
                distance,
            });
        }

        candidates.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        let now = Instant::now();
        let ms = renderer.anim_clock().ms(now);
        let mut started_roots = 0usize;
        let mut started_faces = 0usize;

        for cand in candidates {
            let face_limit = if started_roots == 0 {
                ISOLATE_SINGLE_MAX_FACES
            } else {
                ISOLATE_MAX_FACES
            };
            if started_roots >= ISOLATE_MAX_ROOTS || started_faces + cand.face_count > face_limit {
                if cand.hiding {
                    apply_hidden(self, renderer, &cand.targets);
                }
                continue;
            }
            let Some((mut lo, height)) = self.gpu_bounds(&cand.members) else {
                if cand.hiding {
                    apply_hidden(self, renderer, &cand.targets);
                }
                continue;
            };
            let mut hi = lo + height;
            let avatar = world.objects.get(cand.root).is_some_and(|o| o.is_avatar());
            if avatar && let Some(g) = self.gpu.get(cand.root) {
                let c = g.center.z;
                lo = lo.max(c - 1.1);
                hi = hi.min(c + 1.2);
            }
            let duration = if cand.hiding { ISOLATE_DEREZ } else { ISOLATE_SWEEP };
            let mode = if cand.hiding { rez_mode::DEREZ } else { rez_mode::SWEEP };
            let style = self.rez.style_of(cand.root);
            let value = with_style(record_value(mode, ms, duration, lo, (hi - lo).max(0.05)), style);

            let mut saved_passes = Vec::new();
            if cand.hiding {
                for &m in &cand.members {
                    let Some(g) = self.gpu.get_mut(m) else {
                        continue;
                    };
                    let (saved, changed) = promote_derez_faces(renderer, m, &mut g.faces);
                    if changed {
                        g.special = true;
                        self.list_index.set(m, g);
                    }
                    if !saved.is_empty() {
                        saved_passes.push((m, saved));
                    }
                    self.iso_fades.held_visible.insert(m);
                }
            }
            self.write_rez(renderer, &cand.members, value, true);
            for &m in &cand.members {
                for f in self.lod_fade.old_faces(m) {
                    renderer.records.set_rez(f.record, value);
                }
                self.iso_fades.values.insert(m, value);
            }
            self.iso_fades.active.push(IsolateFade {
                hiding: cand.hiding,
                started: now,
                duration,
                members: cand.members,
                targets: cand.targets,
                saved_passes,
            });
            started_roots += 1;
            started_faces += cand.face_count;
        }
    }
}

/// What a frame's look at the units knows.
struct Frame<'a> {
    world: &'a crate::world::World,
    view: &'a super::CullView,
    now: Instant,
    /// The animation clock (ms) now.
    ms: u32,
    watching: bool,
    watching_since: Instant,
}

impl Scene {
    /// The records of `members` hold `value`; their faces glow for it when
    /// `glow` says so.
    fn write_rez(&mut self, renderer: &mut Renderer, members: &[usize], value: [u32; 4], glow: bool) {
        for &m in members {
            let Some(g) = self.gpu.get_mut(m) else {
                continue;
            };
            if rez_faces(renderer, &mut g.faces, value, glow) {
                g.special = super::is_special(&g.faces);
                self.list_index.set(m, g);
            }
        }
    }

    /// Whether every prim of `members` shows its own textures (or never
    /// will: a texture the asset server does not have), as the loading
    /// cloud counts them (`TextureStreamer::is_settled`). The blank,
    /// transparent and default grey textures are painted by the viewer and
    /// never downloaded: counted as still loading, one face on them held an
    /// avatar's grid until `AVATAR_GRID_LIMIT` and a rezzed or worn
    /// object's until `OBJECT_LIMIT` (#6537).
    /// A prim whose geometry will never come (a mesh that cannot be built)
    /// counts as settled too.
    fn members_loaded(&self, members: &[usize]) -> bool {
        members.iter().all(|&m| {
            let Some(g) = self.gpu.get(m) else {
                return true;
            };
            let failed =
                |k: super::GeomKey| self.geom_failed(&k) || matches!(k, super::GeomKey::Mesh { id, .. } if self.meshes.failed(&id));
            (g.geometry_built() || g.wanted_geom.is_some_and(failed)) && g.faces.iter().all(|f| self.textures.is_settled(&f.tex_id))
        })
    }

    /// Bottom and height of what `members` cover, in the world.
    fn rez_bounds(world: &crate::world::World, members: &[usize], avatar: bool, now: Instant) -> Option<(f32, f32)> {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for (i, &m) in members.iter().enumerate() {
            let Some(o) = world.objects.get(m) else {
                continue;
            };
            let Some((pos, rot, hud)) = Self::object_transform(world, m, now, 0) else {
                continue;
            };
            if hud {
                continue;
            }
            if avatar {
                // the avatar's own size; what it wears hangs within it
                if i == 0 {
                    let h = o.scale.z.max(0.5) * 0.5;
                    lo = lo.min(pos.z - h - 0.08);
                    hi = hi.max(pos.z + h + 0.15);
                }
                continue;
            }
            let h = half_height(o.visual_scale(), rot);
            lo = lo.min(pos.z - h);
            hi = hi.max(pos.z + h);
        }
        (lo <= hi).then_some((lo, (hi - lo).max(0.05)))
    }

    /// Bottom and height of a unit: from its drawn spheres for a worn item
    /// (whose prim sizes say little of a rigged mesh), else from its prims.
    fn unit_bounds(&self, world: &crate::world::World, root: usize, members: &[usize], avatar: bool, now: Instant) -> Option<(f32, f32)> {
        let worn = !avatar && self.gpu.get(root).is_some_and(|g| g.owner_avatar.is_some());
        if worn {
            self.gpu_bounds(members)
        } else {
            Self::rez_bounds(world, members, avatar, now)
        }
    }

    /// The prims of a unit rooted at `root`: an avatar with what it wears
    /// (no HUD), or a linkset.
    fn rez_members(world: &crate::world::World, root: usize) -> Vec<usize> {
        let mut out = vec![root];
        let Some(o) = world.objects.get(root) else {
            return out;
        };
        for &c in world.objects.children_of(&o.key) {
            out.push(c);
            if o.is_avatar() {
                let Some(att) = world.objects.get(c) else {
                    continue;
                };
                // (nor the copies drawn from the cache, world/avatar_cache:
                // drawn as they are, they never hold the avatar's line)
                if (31..=38).contains(&att.attachment_point()) || crate::world::avatar_cache::is_copy(att.key) {
                    out.pop();
                    continue;
                }
                out.extend_from_slice(world.objects.children_of(&att.key));
            }
        }
        out
    }

    /// Whether `root` is in view, near and big enough for a line (and its
    /// distance).
    fn rez_visible(&self, view: &super::CullView, root: usize) -> (bool, f32) {
        let Some(g) = self.gpu.get(root) else {
            return (false, f32::MAX);
        };
        let (far, px) = if g.is_avatar {
            (AVATAR_DISTANCE, AVATAR_PIXELS)
        } else {
            (MAX_DISTANCE, MIN_PIXELS)
        };
        let distance = g.center.distance(view.eye);
        let visible = !g.hud && distance <= far && view.sphere_visible(g.center, g.radius) && view.pixel_size(g.center, g.radius) >= px;
        (visible, distance)
    }

    /// The loading clouds of the avatars the effect draws go at once: a
    /// stopped cloud's particles lived on for seconds over the grid and
    /// past the line.
    pub fn drop_rez_clouds(&mut self, world: &crate::world::World) {
        let ids: Vec<Uuid> = self
            .rez
            .units
            .keys()
            .chain(self.rez.revealed.iter())
            .filter(|&&i| self.rez.shows_avatar(i))
            .chain(self.loading.deferred.iter())
            .filter_map(|&i| world.objects.get(i).map(|o| o.full_id))
            .collect();
        if !ids.is_empty() {
            self.particles.drop_clouds(&ids);
        }
    }

    /// Hash of an avatar's bakes, to see its appearance change.
    fn own_look(world: &crate::world::World, idx: usize) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for (te, _, _) in super::avatar::BAKES {
            world.bake_texture(idx, te).hash(&mut h);
        }
        h.finish()
    }

    /// An avatar to follow from now: arriving, or already shown with a new
    /// look (`outfit`).
    fn avatar_unit(id: Uuid, idx: usize, now: Instant, outfit: bool) -> Unit {
        Unit {
            id,
            avatar: true,
            rezzed: false,
            outfit,
            glint: false,
            since: now,
            sweep: Duration::ZERO,
            phase: Phase::Waiting,
            members: vec![idx],
            value: [0; 4],
            glow: false,
            waiting_line: None,
        }
    }

    /// Bottom and height of what `members` cover, from their drawn
    /// spheres.
    fn gpu_bounds(&self, members: &[usize]) -> Option<(f32, f32)> {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for &m in members {
            if let Some(g) = self.gpu.get(m)
                && !g.faces.is_empty()
            {
                lo = lo.min(g.center.z - g.radius);
                hi = hi.max(g.center.z + g.radius);
            }
        }
        (lo <= hi).then_some((lo, (hi - lo).max(0.05)))
    }

    /// The faces of a derez are drawn blended while it lasts, so its grid
    /// can fade out (`rez_alpha` in object.wgsl); the object is gone after.
    fn derez_blended(&mut self, renderer: &mut Renderer, members: &[usize]) {
        for &m in members {
            let Some(g) = self.gpu.get_mut(m) else {
                continue;
            };
            let mut changed = false;
            for (fi, f) in g.faces.iter_mut().enumerate() {
                if f.pass == super::Pass::Hidden || f.pass == super::Pass::Blend {
                    continue;
                }
                f.pass = super::Pass::Blend;
                changed = true;
                if let Some(mut r) = renderer.records.get(f.record).copied() {
                    r.flags[0] |= aurora_render::flags::ALPHA_BLEND;
                    renderer.records.set(f.record, r);
                }
                renderer.records.set_face(f.record, super::cull_face(f, m, fi == 0));
            }
            if changed {
                g.special = true;
                self.list_index.set(m, g);
            }
        }
    }

    /// Objects the simulator killed (`ObjectStore::killed`): a derez for
    /// those in view, near, within the lines free, unless too many went at
    /// once. Their slots are released once it is over
    /// (`Scene::collect_garbage`). Several worn items taken off one avatar
    /// at once are an outfit change: no derez, its line comes once the new
    /// outfit is there.
    pub(super) fn note_kills(&mut self, renderer: &mut Renderer, world: &crate::world::World, kills: Vec<Vec<usize>>, now: Instant) {
        if !self.rez.enabled || self.rez.watching_since.is_none() || kills.len() > MAX_KILLS {
            return;
        }
        let Some(view) = self.last_cull else {
            return;
        };
        let ms = renderer.anim_clock().ms(now);
        let mut taken_off: HashMap<usize, usize> = HashMap::new();
        for members in &kills {
            if let Some(a) = members.first().and_then(|&r| self.gpu.get(r)).and_then(|g| g.owner_avatar) {
                *taken_off.entry(a).or_default() += 1;
            }
        }
        for members in kills {
            let Some(&root) = members.first() else {
                continue;
            };
            let wearer = self.gpu.get(root).and_then(|g| g.owner_avatar);
            // These are the old draw records. The resident may already
            // have left the world or their slot may have been reused.
            if self.loading.hides_derez(root, wearer) {
                continue;
            }
            if wearer.is_some_and(|a| taken_off.get(&a).copied().unwrap_or(0) >= OUTFIT_ITEMS) {
                continue;
            }
            if self.rez.sweeping.len() >= MAX_SWEEPS {
                self.rez.stats.no_line += 1;
                break;
            }
            let (visible, _) = self.rez_visible(&view, root);
            if !visible || self.gpu.get(root).is_none_or(|g| g.faces.is_empty() && !g.is_avatar) {
                continue;
            }
            if !self.rez_seen(world, view.eye, &members, now) {
                self.rez.stats.hidden += 1;
                continue;
            }
            // (its own effect, if one ran, gives way)
            if let Some(old) = self.rez.remove_unit(root) {
                self.rez.queue.retain(|&r| r != root);
                self.rez.sweeping.retain(|&r| r != root);
                self.rez.fading.retain(|&r| r != root);
                self.write_rez(renderer, &old.members, [0; 4], false);
            }
            let Some((mut lo, height)) = self.gpu_bounds(&members) else {
                continue;
            };
            let mut hi = lo + height;
            let avatar = self.gpu[root].is_avatar;
            if avatar {
                // (an avatar's sphere holds its arms: its height is smaller)
                let c = self.gpu[root].center.z;
                lo = lo.max(c - 1.1);
                hi = hi.min(c + 1.2);
            }
            let style = self.rez.style_of(root);
            let value = with_style(record_value(rez_mode::DEREZ, ms, DEREZ, lo, (hi - lo).max(0.05)), style);
            let unit = Unit {
                id: Uuid::nil(),
                avatar,
                rezzed: false,
                outfit: false,
                glint: false,
                since: now,
                sweep: DEREZ,
                phase: Phase::Derez(now),
                members: members.clone(),
                value,
                glow: true,
                waiting_line: None,
            };
            for &m in &members {
                self.rez.member_of.insert(m, root);
            }
            self.rez.units.insert(root, unit);
            self.rez.sweeping.push(root);
            self.rez.stats.derezzed += 1;
            if wearer.is_some() {
                self.rez.stats.worn += 1;
            }
            if self.rez.log {
                log::info!(
                    "rez effect: derez of {} prims{}",
                    members.len(),
                    if avatar {
                        " (avatar)"
                    } else if wearer.is_some() {
                        " (worn)"
                    } else {
                        ""
                    }
                );
            }
            self.derez_blended(renderer, &members);
            self.write_rez(renderer, &members, value, true);
        }
    }

    /// Textures that showed their first pixels
    /// (`TextureStreamer::take_first_texels`), by slot: an object followed
    /// by a unit is looked at; any other face using one leaves the grid the
    /// shader drew for it through a short fade into its texture.
    pub(super) fn rez_first_texels(&mut self, renderer: &mut Renderer, slots: &[u32]) {
        if !self.rez.enabled || slots.is_empty() {
            return;
        }
        let now = Instant::now();
        // (no bounds: the shader takes the face's own, `rez_height`)
        let fade = record_value(rez_mode::FADE, renderer.anim_clock().ms(now), FADE, 0.0, 0.0);
        let watching = self.rez.watching_since.is_some();
        let mut users = Vec::new();
        for &slot in slots {
            users.clear();
            users.extend(self.slot_users.range((slot, 0)..=(slot, u32::MAX)).map(|&(_, i)| i as usize));
            for &idx in &users {
                if self.rez.member_of.contains_key(&idx) {
                    self.rez.note_ready(idx);
                    continue;
                }
                // (behind a loading screen it simply shows)
                let Some(g) = self.gpu.get(idx).filter(|_| watching) else {
                    continue;
                };
                for f in g.faces.iter().filter(|f| f.base_slot == slot) {
                    if renderer.records.get(f.record).is_some_and(|r| r.rez[1] == rez_mode::NONE) {
                        renderer.records.set_rez(f.record, fade);
                        self.rez.face_fades.push((f.record, fade, now + FADE + SWEEP_TAIL));
                        self.rez.stats.face_fades += 1;
                    }
                }
            }
        }
    }

    /// A unit's grid starts now: bounds for its gradient, the records, its
    /// glow when it is near enough for a line.
    fn start_hologram(&mut self, renderer: &mut Renderer, rez: &mut Rez, f: &Frame, root: usize) {
        let near = self.rez_visible(f.view, root).0;
        let Some(u) = rez.units.get_mut(&root) else {
            return;
        };
        if u.avatar {
            u.members = Self::rez_members(f.world, root);
        }
        let members = u.members.clone();
        let avatar = u.avatar;
        let (bottom, height) = self.unit_bounds(f.world, root, &members, avatar, f.now).unwrap_or((0.0, 1.0));
        let style = rez.style_of(root);
        let Some(u) = rez.units.get_mut(&root) else {
            return;
        };
        u.phase = Phase::Hologram(f.now);
        u.value = with_style(record_value(rez_mode::HOLOGRAM, f.ms, Duration::ZERO, bottom, height), style);
        u.glow = near;
        let (v, glow) = (u.value, u.glow);
        for &m in &members {
            rez.member_of.insert(m, root);
        }
        rez.stats.holograms += 1;
        self.write_rez(renderer, &members, v, glow);
    }

    /// Look at a unit not sweeping yet and move it on. Whether it stays in
    /// the queue.
    fn rez_look_at(&mut self, renderer: &mut Renderer, rez: &mut Rez, f: &Frame, root: usize) -> bool {
        let Some(u) = rez.units.get(&root) else {
            return false;
        };
        if matches!(u.phase, Phase::Sweep(_) | Phase::Fade(_) | Phase::Derez(_)) {
            return false;
        }
        if f.world.objects.get(root).is_none_or(|o| o.full_id != u.id) {
            if let Some(u) = rez.remove_unit(root) {
                self.write_rez(renderer, &u.members, [0; 4], false);
            }
            return false;
        }
        let loaded = if u.avatar {
            // (ours, and a new look: its bakes downloaded and shown too)
            let complete = u.id == f.world.agent_id || u.outfit;
            // (one drawn from the cache shows as it is once out of its
            // cloud: no grid over what is real while its copies are not,
            // world/avatar_cache)
            let cached = f.world.avatar_cache.draws(&u.id);
            !self.loading.indices.contains(&root)
                && self.gpu.get(root).is_some_and(|g| !g.faces.is_empty())
                && (cached
                    || (!complete || self.avatar_complete(f.world, root) && !self.holds_bake(&u.id))
                        && self.members_loaded(u.members.get(1..).unwrap_or_default()))
        } else {
            self.members_loaded(&u.members)
        };
        let (near, _) = self.rez_visible(f.view, root);
        // (ours: the grid's limit, as before)
        let loading = u.avatar && u.id != f.world.agent_id && self.hide_loading && self.loading.indices.contains(&root);
        let (age, in_phase) = times(u.phase, loading && !u.outfit, u.since.max(f.watching_since), f.now);
        let mut step = next_step(u.phase, u.avatar, u.outfit, u.rezzed, loaded, near, f.watching, age, in_phase);
        let quick = step == Step::Quick;
        if quick {
            step = Step::Sweep;
        }
        if step == Step::Sweep && rez.sweeping.len() >= MAX_SWEEPS {
            // every line busy: the grid waits a little for one, then fades
            let Some(u) = rez.units.get_mut(&root) else {
                return false;
            };
            let waited = *u.waiting_line.get_or_insert(f.now);
            let wait = if u.avatar { AVATAR_SLOT_WAIT } else { SLOT_WAIT };
            let waited_enough = f.now.duration_since(waited) >= wait;
            step = if u.phase == Phase::Waiting && !u.outfit {
                // (a quick line for what was ready at once, or nothing)
                if u.avatar { Step::Hologram } else { Step::Drop }
            } else if waited_enough {
                rez.stats.no_line += 1;
                // (a new look is drawn already: nothing to fade from)
                if u.outfit { Step::Drop } else { Step::Fade }
            } else {
                Step::Stay
            };
        }
        if step == Step::Sweep && !self.rez_seen(f.world, f.view.eye, &rez.units[&root].members, f.now) {
            // behind a wall: no line nobody sees
            rez.stats.hidden += 1;
            step = if rez.units[&root].phase == Phase::Waiting {
                Step::Drop
            } else {
                Step::Fade
            };
        }
        let avatar = u_avatar(rez, root);
        if avatar && matches!(step, Step::Sweep | Step::Fade) && self.loading.indices.contains(&root) {
            // shown by the grid's time limit while still loading
            rez.revealed.insert(root);
        }
        match step {
            Step::Stay => {
                // an avatar in the grid: what it wears joins it as it comes
                if let Some(u) = rez.units.get_mut(&root)
                    && u.avatar
                    && matches!(u.phase, Phase::Hologram(_))
                {
                    let members = Self::rez_members(f.world, root);
                    let (v, glow) = (u.value, u.glow);
                    let new: Vec<usize> = members.iter().copied().filter(|m| !u.members.contains(m)).collect();
                    u.members = members;
                    for &m in &new {
                        rez.member_of.insert(m, root);
                    }
                    self.write_rez(renderer, &new, v, glow);
                }
                true
            }
            Step::Drop => {
                if let Some(u) = rez.remove_unit(root) {
                    self.write_rez(renderer, &u.members, [0; 4], false);
                }
                false
            }
            Step::Hologram => {
                self.start_hologram(renderer, rez, f, root);
                true
            }
            Step::Fade => {
                let style = rez.style_of(root);
                let Some(u) = rez.units.get_mut(&root) else {
                    return false;
                };
                u.phase = Phase::Fade(f.now);
                u.sweep = FADE;
                // (the grid's bounds: its gradient fades as it was)
                let (bottom, height) = (f32::from_bits(u.value[2]), f32::from_bits(u.value[3]));
                u.value = with_style(record_value(rez_mode::FADE, f.ms, FADE, bottom, height), style);
                u.glow = false;
                let (members, v) = (u.members.clone(), u.value);
                rez.stats.fades += 1;
                self.write_rez(renderer, &members, v, false);
                rez.fading.push(root);
                false
            }
            Step::Quick | Step::Sweep => {
                let Some(u) = rez.units.get_mut(&root) else {
                    return false;
                };
                if u.avatar {
                    // what it wears now
                    u.members = Self::rez_members(f.world, root);
                }
                let (members, avatar) = (u.members.clone(), u.avatar);
                let Some((bottom, height)) = self.unit_bounds(f.world, root, &members, avatar, f.now) else {
                    if let Some(u) = rez.remove_unit(root) {
                        self.write_rez(renderer, &u.members, [0; 4], false);
                    }
                    return false;
                };
                let style = rez.style_of(root);
                let Some(u) = rez.units.get_mut(&root) else {
                    return false;
                };
                u.phase = Phase::Sweep(f.now);
                u.sweep = if quick { QUICK_SWEEP } else { sweep_for(height) };
                // (a new look is drawn already: the line hides nothing of it)
                let mode = if u.outfit { rez_mode::GLINT } else { rez_mode::SWEEP };
                u.value = with_style(record_value(mode, f.ms, u.sweep, bottom, height), style);
                u.glow = true;
                rez.stats.sweeps += 1;
                if rez.log {
                    log::info!(
                        "rez effect: line over {} ({} prims, {height:.2} m high{})",
                        u.id,
                        u.members.len(),
                        if u.avatar { ", avatar" } else { "" }
                    );
                }
                let v = u.value;
                for &m in &members {
                    rez.member_of.insert(m, root);
                }
                self.write_rez(renderer, &members, v, true);
                rez.sweeping.push(root);
                false
            }
        }
    }

    /// Once a frame, after the sync and the avatars' loading: new units
    /// from what arrived, the next phase of those followed, their records.
    /// `covered`: a loading or teleport screen hides the world.
    pub fn update_rez(
        &mut self,
        renderer: &mut Renderer,
        world: &crate::world::World,
        view: &super::CullView,
        covered: bool,
        now: Instant,
    ) {
        self.update_isolate_fades(renderer, world, covered, now);
        let mut rez = std::mem::take(&mut self.rez);
        for m in rez.to_clear.drain(..) {
            self.write_rez(renderer, &[m], [0; 4], false);
        }
        // faces done fading into their texture (a record built again or
        // taken by another face since holds something else: left alone)
        rez.face_fades.retain(|&(record, value, until)| {
            if now < until && rez.enabled {
                return true;
            }
            if renderer.records.get(record).is_some_and(|r| r.rez == value) {
                renderer.records.set_rez(record, [0; 4]);
            }
            false
        });
        if !rez.enabled {
            let roots: Vec<usize> = rez.units.keys().copied().collect();
            for root in roots {
                if let Some(u) = rez.remove_unit(root) {
                    self.write_rez(renderer, &u.members, [0; 4], false);
                }
            }
            rez.queue.clear();
            rez.sweeping.clear();
            rez.fading.clear();
            rez.arrivals.clear();
            rez.glint_candidates.clear();
            rez.ready.clear();
            rez.revealed.clear();
            rez.watching_since = None;
            rez.stats.units = 0;
            self.rez = rez;
            return;
        }
        let watching = !covered;
        let watching_since = if watching {
            *rez.watching_since.get_or_insert(now)
        } else {
            rez.watching_since = None;
            now
        };
        let watched_for = watching.then(|| now.duration_since(watching_since));
        let f = Frame {
            world,
            view,
            now,
            ms: renderer.anim_clock().ms(now),
            watching,
            watching_since,
        };

        // avatars coming into view (behind a loading screen too: they get
        // the grid or the line once it lifts)
        let mut present = HashSet::new();
        let lifted = watching && watched_for == Some(Duration::ZERO);
        for (idx, o) in world.objects.avatars() {
            present.insert(o.full_id);
            let look = Self::own_look(world, idx);
            let ours = o.full_id == world.agent_id;
            if self.defers_avatar(idx) {
                // The first complete frame goes straight to the normal
                // appearance. Do not start a grid for late attachments.
                rez.avatars_seen.insert(o.full_id, (now, look));
                if let Some(unit) = rez.remove_unit(idx) {
                    self.write_rez(renderer, &unit.members, [0; 4], false);
                }
                continue;
            }
            // the animation editor's mirror of us (or a Fit lab mannequin) is
            // a copy made of what is
            // already on the screen: no arrival grid or line over it (nor
            // over what it wears, which comes with it)
            if world.is_local_copy(&o.full_id) && !rez.avatars_seen.contains_key(&o.full_id) {
                rez.avatars_seen.insert(o.full_id, (now, look));
                continue;
            }
            let (start, outfit) = rez.avatar_look(o.full_id, look, now, watching, ours, lifted);
            if start && !rez.units.contains_key(&idx) && !self.iso_fades.owns(idx) {
                rez.add_unit(idx, Self::avatar_unit(o.full_id, idx, now, outfit));
            }
        }
        rez.keep_away(&present, |id| world.derender.hides_resident(id));
        let revealed: Vec<usize> = rez.revealed.iter().copied().collect();
        for idx in revealed {
            // (back in the store's avatars, or gone: the slot is someone else's)
            if world.objects.get(idx).is_none_or(|o| !o.is_avatar()) {
                rez.revealed.remove(&idx);
            }
        }
        rez.worn_lately.retain(|_, l| {
            l.retain(|(t, _)| now.duration_since(*t) < OUTFIT_WINDOW);
            !l.is_empty()
        });

        // objects synced for the first time
        for idx in std::mem::take(&mut rez.arrivals) {
            // (a copy drawn from the cache shows as it is: no grid, no line,
            // and never one of its avatar's members, world/avatar_cache)
            let Some(o) = world.objects.get(idx).filter(|o| !crate::world::avatar_cache::is_copy(o.key)) else {
                continue;
            };
            let region_since = *rez.regions.entry(o.key.region).or_insert(now);
            if self.defers_avatar(idx) || rez.member_of.contains_key(&idx) || rez.units.contains_key(&idx) || self.iso_fades.owns(idx) {
                continue;
            }
            if o.parent_id != 0 {
                // a prim of a linkset followed already (or worn: its
                // avatar's effect takes it while it runs)
                let parent = world.objects.parent_of(o);
                // (the parent may be a prim of the unit, as the root of
                // something worn by an avatar followed)
                let unit_root = parent.and_then(|p| {
                    if rez.units.contains_key(&p) {
                        Some(p)
                    } else {
                        rez.member_of.get(&p).copied()
                    }
                });
                if let Some(r) = unit_root
                    && let Some(u) = rez.units.get_mut(&r)
                {
                    u.members.push(idx);
                    let (v, glow) = (u.value, u.glow);
                    rez.member_of.insert(idx, r);
                    self.write_rez(renderer, &[idx], v, glow);
                    continue;
                }
                // put on by an avatar there for a while: it rezzes on it,
                // or the avatar does when it is an outfit change
                let Some(avatar) = parent.filter(|&p| world.objects.get(p).is_some_and(|a| a.is_avatar())) else {
                    continue;
                };
                if self.defers_avatar(avatar) || self.iso_fades.owns(avatar) {
                    continue;
                }
                // (the region's object of a copy drawn from the cache takes
                // its place as it is: it was on the screen already)
                if world
                    .objects
                    .get(avatar)
                    .is_some_and(|a| world.avatar_cache.replaced_by(&a.full_id, o.full_id, o.attachment_item_id()))
                {
                    continue;
                }
                let settled = world
                    .objects
                    .get(avatar)
                    .and_then(|a| rez.avatars_seen.get(&a.full_id))
                    .is_some_and(|(since, _)| now.duration_since(*since) >= WORN_AFTER);
                if !watching || !settled || (31..=38).contains(&o.attachment_point()) || !self.rez_visible(view, avatar).0 {
                    continue;
                }
                let lately = rez.worn_lately.entry(avatar).or_default();
                lately.push((now, idx));
                if lately.len() >= OUTFIT_ITEMS {
                    let items: Vec<usize> = lately.iter().map(|&(_, i)| i).collect();
                    for item in items {
                        if let Some(u) = rez.remove_unit(item) {
                            self.write_rez(renderer, &u.members, [0; 4], false);
                        }
                    }
                    let Rez {
                        queue,
                        sweeping,
                        fading,
                        units,
                        ..
                    } = &mut rez;
                    queue.retain(|r| units.contains_key(r));
                    sweeping.retain(|r| units.contains_key(r));
                    fading.retain(|r| units.contains_key(r));
                    if let Some(a) = world.objects.get(avatar) {
                        rez.stats.outfits += 1;
                        rez.add_unit(avatar, Self::avatar_unit(a.full_id, avatar, now, true));
                    }
                    continue;
                }
                rez.stats.worn += 1;
                rez.add_unit(idx, self.object_unit(world, idx, o.full_id, true, now));
                if !self.members_loaded(&Self::rez_members(world, idx)) {
                    self.start_hologram(renderer, &mut rez, &f, idx);
                }
                continue;
            }
            // (not placed yet, as a prim waiting for its parent: no rez near
            // us, its own flag aside)
            let distance = Self::object_transform(world, idx, now, 0).map_or(f32::MAX, |(pos, _, _)| pos.distance(view.eye));
            let settled_for = watched_for.map(|w| w.min(now.duration_since(region_since)));
            let rezzed = is_fresh_rez(o.update_flags, settled_for, distance, o.velocity.length());
            // (an object streaming in waits for nothing: its faces still
            // grey are the grid on their own; the biggest on the screen
            // get a glint, `start_glints`)
            if !rezzed {
                if watching && !o.is_avatar() && o.update_flags & FLAGS_TEMPORARY_ON_REZ == 0 {
                    if rez.glint_candidates.len() >= GLINT_CANDIDATES {
                        rez.glint_candidates.pop_front();
                    }
                    rez.glint_candidates.push_back((idx, o.full_id, now));
                }
                continue;
            }
            let members = Self::rez_members(world, idx);
            if members.iter().any(|&m| self.iso_fades.owns(m)) {
                continue;
            }
            let loaded = self.members_loaded(&members);
            if rezzed {
                rez.stats.rezzed += 1;
                if rez.log {
                    log::info!("rez effect: object {} rezzed {distance:.1} m away", o.full_id);
                }
            }
            rez.add_unit(idx, self.object_unit(world, idx, o.full_id, rezzed, now));
            if !loaded {
                self.start_hologram(renderer, &mut rez, &f, idx);
            }
        }

        // lines and fades running
        for list in [false, true] {
            let mut i = 0;
            loop {
                let roots = if list { &mut rez.fading } else { &mut rez.sweeping };
                let Some(&root) = roots.get(i) else {
                    break;
                };
                let done = rez.units.get(&root).is_none_or(|u| match u.phase {
                    Phase::Sweep(s) | Phase::Derez(s) | Phase::Fade(s) => now.duration_since(s) >= u.sweep + SWEEP_TAIL,
                    _ => true,
                });
                if done {
                    let roots = if list { &mut rez.fading } else { &mut rez.sweeping };
                    roots.swap_remove(i);
                    if let Some(u) = rez.remove_unit(root) {
                        // (a derez leaves its slots to `collect_garbage`)
                        if !matches!(u.phase, Phase::Derez(_)) {
                            self.write_rez(renderer, &u.members, [0; 4], false);
                        }
                    }
                } else {
                    i += 1;
                }
            }
        }

        // what may have finished loading, then the others in turn (for
        // their time limits)
        let mut ready = std::mem::take(&mut rez.ready);
        ready.sort_unstable();
        ready.dedup();
        for root in ready {
            self.rez_look_at(renderer, &mut rez, &f, root);
        }
        let mut checks = 0;
        let mut looked = 0;
        let queued = rez.queue.len();
        while looked < queued && checks < CHECKS_PER_FRAME {
            looked += 1;
            let Some(root) = rez.queue.pop_front() else {
                break;
            };
            checks += rez.units.get(&root).map_or(0, |u| u.members.len().max(1));
            if self.rez_look_at(renderer, &mut rez, &f, root) {
                rez.queue.push_back(root);
            }
        }
        if watching {
            self.start_glints(renderer, &mut rez, &f);
        } else {
            rez.glint_candidates.clear();
        }
        rez.stats.units = rez.units.len();
        // (what it did, every half minute, for the grid tests)
        if rez.logged_at.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(30)) {
            rez.logged_at = Some(now);
            let s = rez.stats;
            log::info!(
                "rez effect: {} faces out of the grid, {} grids, {} lines, {} glints, {} fades ({} with every line busy), {} behind a wall, {} derez, {} worn, {} outfits, {} followed now, {} avatars shown by the time limit",
                s.face_fades,
                s.holograms,
                s.sweeps,
                s.glints,
                s.fades,
                s.no_line,
                s.hidden,
                s.derezzed,
                s.worn,
                s.outfits,
                s.units,
                rez.revealed.len()
            );
        }
        // what the effect draws is neither a cloud nor hidden
        self.loading.indices.retain(|&i| !rez.shows_avatar(i));
        self.rez = rez;
    }

    /// Whether the camera sees something of the prims `members` (the root
    /// first): a ray from `eye` to the centre of the root, above or below
    /// it, or to one of its biggest other prims meets no surface of the
    /// world on its way (`segment_blocked`, its own prims aside).
    fn rez_seen(&self, world: &crate::world::World, eye: Vec3, members: &[usize], now: Instant) -> bool {
        let mut points: Vec<Vec3> = Vec::with_capacity(SEEN_POINTS);
        if let Some(g) = members.first().and_then(|&r| self.gpu.get(r)) {
            let up = Vec3::Z * g.radius * 0.5;
            points.extend([g.center, g.center + up, g.center - up]);
        }
        let mut others: Vec<(f32, Vec3)> = members
            .iter()
            .skip(1)
            .filter_map(|&m| self.gpu.get(m))
            .filter(|g| !g.faces.is_empty())
            .map(|g| (g.radius, g.center))
            .collect();
        others.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let room = SEEN_POINTS.saturating_sub(points.len());
        points.extend(others.iter().take(room).map(|o| o.1));
        points.is_empty() || points.iter().any(|&p| !self.segment_blocked(world, eye, p, members, now))
    }

    /// Glints over the objects arriving that the camera sees best, on the
    /// lines `GLINT_LINES` leaves them: once their geometry is there, the
    /// biggest on the screen first (`view_score`), and not behind a wall;
    /// the others simply show.
    fn start_glints(&mut self, renderer: &mut Renderer, rez: &mut Rez, f: &Frame) {
        rez.glint_candidates
            .retain(|&(idx, id, at)| f.now.duration_since(at) < GLINT_WINDOW && f.world.objects.get(idx).is_some_and(|o| o.full_id == id));
        let running = rez.sweeping.iter().filter(|r| rez.units.get(r).is_some_and(|u| u.glint)).count();
        let free = GLINT_LINES
            .saturating_sub(running)
            .min(MAX_SWEEPS.saturating_sub(rez.sweeping.len()));
        if free == 0 || rez.glint_candidates.is_empty() {
            return;
        }
        let mut scored: Vec<(f32, usize)> = rez
            .glint_candidates
            .iter()
            .enumerate()
            .filter_map(|(k, &(idx, _, _))| {
                if rez.units.contains_key(&idx) || rez.member_of.contains_key(&idx) || self.iso_fades.owns(idx) {
                    return None;
                }
                let g = self.gpu.get(idx)?;
                let built = !g.faces.is_empty() && g.geometry_built();
                if !built || g.hud || g.owner_avatar.is_some() {
                    return None;
                }
                if g.center.distance(f.view.eye) > MAX_DISTANCE || !f.view.sphere_visible(g.center, g.radius) {
                    return None;
                }
                let pixels = f.view.pixel_size(g.center, g.radius);
                if pixels < GLINT_PIXELS {
                    return None;
                }
                let axis = f.view.forward.dot((g.center - f.view.eye).normalize_or_zero());
                Some((view_score(pixels, axis, f.view.cos_half_fov), k))
            })
            .collect();
        scored.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let mut started = 0;
        let mut tried = Vec::new();
        for &(_, k) in scored.iter().take(GLINT_TRIES) {
            if started == free {
                break;
            }
            tried.push(k);
            let (root, id, _) = rez.glint_candidates[k];
            let members = Self::rez_members(f.world, root);
            if !self.rez_seen(f.world, f.view.eye, &members, f.now) {
                rez.stats.hidden += 1;
                continue;
            }
            let Some((bottom, height)) = Self::rez_bounds(f.world, &members, false, f.now) else {
                continue;
            };
            let sweep = sweep_for(height);
            let value = with_style(record_value(rez_mode::GLINT, f.ms, sweep, bottom, height), rez.style_of(root));
            for &m in &members {
                rez.member_of.insert(m, root);
            }
            if rez.log {
                log::info!("rez effect: glint over {id} ({} prims, {height:.2} m high)", members.len());
            }
            self.write_rez(renderer, &members, value, true);
            rez.units.insert(
                root,
                Unit {
                    id,
                    avatar: false,
                    rezzed: false,
                    outfit: false,
                    glint: true,
                    since: f.now,
                    sweep,
                    phase: Phase::Sweep(f.now),
                    members,
                    value,
                    glow: true,
                    waiting_line: None,
                },
            );
            rez.sweeping.push(root);
            rez.stats.glints += 1;
            started += 1;
        }
        // (one try each: one behind a wall now stays there for its moment)
        tried.sort_unstable();
        for k in tried.into_iter().rev() {
            rez.glint_candidates.remove(k);
        }
    }

    /// A unit for an object (a root) arriving or put on.
    fn object_unit(&self, world: &crate::world::World, idx: usize, id: Uuid, rezzed: bool, now: Instant) -> Unit {
        Unit {
            id,
            avatar: false,
            rezzed,
            outfit: false,
            glint: false,
            since: now,
            sweep: Duration::ZERO,
            phase: Phase::Waiting,
            members: Self::rez_members(world, idx),
            value: [0; 4],
            glow: false,
            waiting_line: None,
        }
    }
}

/// Whether unit `root` is an avatar's.
fn u_avatar(rez: &Rez, root: usize) -> bool {
    rez.units.get(&root).is_some_and(|u| u.avatar)
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);
    const MS100: Duration = Duration::from_millis(100);

    /// A scene whose first prim is drawn with one face of texture `tex`.
    fn one_face(tex: Uuid) -> Scene {
        let lib = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut scene = Scene::new(std::path::PathBuf::new(), lib);
        scene.gpu.resize_with(1, super::super::ObjGpu::default);
        let mut face = crate::scene::tests::test_face(crate::scene::Pass::Opaque, false);
        face.tex_id = tex;
        scene.gpu[0].faces.push(face);
        scene
    }

    #[test]
    fn a_face_that_downloads_nothing_does_not_keep_the_grid() {
        for tex in [
            Uuid::nil(),
            aurora_prim::te::BLANK_TEXTURE,
            aurora_prim::te::TRANSPARENT_TEXTURE,
            crate::scene::avatar::IMG_INVISIBLE,
            aurora_prim::te::WATER_EXCLUSION_TEXTURE,
            aurora_prim::te::IMG_DEFAULT,
        ] {
            assert!(one_face(tex).members_loaded(&[0]), "{tex}");
        }
        assert!(!one_face(Uuid::from_u128(0x77)).members_loaded(&[0]), "still downloading");
    }

    #[test]
    fn a_mesh_that_cannot_be_built_does_not_keep_the_grid() {
        let mut scene = one_face(Uuid::nil());
        let key = super::super::GeomKey::Mesh {
            id: Uuid::from_u128(0x77),
            lod: 2,
            alt: 0,
        };
        scene.gpu[0].wanted_geom = Some(key);
        assert!(!scene.members_loaded(&[0]), "not built yet");
        // the asset arrived, this LOD could not be decoded
        scene.geom_insert(key, super::super::GeomState::Failed);
        assert!(scene.members_loaded(&[0]));
    }

    #[test]
    fn an_avatar_the_world_hid_on_purpose_is_not_an_arrival_when_put_back() {
        let t0 = Instant::now();
        let id = Uuid::from_u128(5);
        let mut rez = Rez::default();
        // seen for the first time: an arrival
        assert_eq!(rez.avatar_look(id, 1, t0, true, false, false), (true, false));
        let later = t0 + Duration::from_secs(30);
        assert_eq!(rez.avatar_look(id, 1, later, true, false, false), (false, false));
        // hidden on purpose: remembered while away
        let none = HashSet::new();
        rez.keep_away(&none, |_| true);
        assert!(rez.avatars_seen.contains_key(&id));
        // put back: no unit, and what it wears is not settled for a while
        let back = later + Duration::from_secs(5);
        assert_eq!(rez.avatar_look(id, 1, back, true, false, false), (false, false));
        assert_eq!(rez.avatars_seen[&id].0, back);
        // killed by the simulator (not hidden by us): forgotten, a new
        // arrival when it comes again
        rez.keep_away(&none, |_| false);
        assert!(rez.avatars_seen.is_empty() && rez.away.is_empty());
        assert_eq!(rez.avatar_look(id, 1, back, true, false, false), (true, false));
    }

    #[test]
    fn the_record_value_packs_mode_and_bounds() {
        let v = record_value(rez_mode::SWEEP, 1234, Duration::from_millis(640), 21.5, 1.8);
        assert_eq!(v[0], 1234);
        assert_eq!(v[1] & 0xFF, rez_mode::SWEEP);
        assert_eq!(v[1] >> 8, 640);
        let styled = with_style(v, 3);
        assert_eq!(styled[1] & 0xFF, rez_mode::SWEEP);
        assert_eq!(styled[1] >> 8 & 0xFFF, 640);
        assert_eq!(styled[1] >> 20, 3);
        assert_eq!(f32::from_bits(v[2]), 21.5);
        assert_eq!(f32::from_bits(v[3]), 1.8);
    }

    #[test]
    fn a_rez_is_ours_by_its_flag_or_new_near_us_in_a_watched_region() {
        let create = crate::build::FLAGS_CREATE_SELECTED;
        // ours, flagged: even right after arriving, a little farther
        assert!(is_fresh_rez(create, None, 30.0, 0.0));
        // someone else's: near, once the region has streamed in
        assert!(is_fresh_rez(0, Some(SETTLED), 10.0, 0.0));
        assert!(!is_fresh_rez(0, Some(SETTLED - Duration::from_millis(1)), 10.0, 0.0));
        assert!(!is_fresh_rez(0, Some(SETTLED), REZ_NEAR + 1.0, 0.0));
        assert!(!is_fresh_rez(0, None, 10.0, 0.0), "behind a loading screen");
        // bullets and temporary debris never
        assert!(!is_fresh_rez(FLAGS_TEMPORARY_ON_REZ | create, Some(SETTLED), 1.0, 0.0));
        assert!(!is_fresh_rez(FLAGS_USE_PHYSICS, Some(SETTLED), 1.0, 30.0));
        assert!(is_fresh_rez(FLAGS_USE_PHYSICS, Some(SETTLED), 1.0, 0.5), "a physical box dropped");
    }

    #[test]
    fn behind_the_loading_screen_what_is_ready_just_shows() {
        let h = Phase::Hologram(Instant::now());
        assert_eq!(next_step(h, false, false, false, true, true, false, S, S), Step::Drop);
        assert_eq!(next_step(h, false, false, false, false, true, false, S, S), Step::Stay);
        // (an avatar waits for the screen to lift)
        assert_eq!(next_step(Phase::Waiting, true, false, false, true, true, false, S, S), Step::Stay);
    }

    #[test]
    fn the_grid_fades_or_gets_the_line_once_loaded() {
        let h = Phase::Hologram(Instant::now());
        // still loading: the grid stays, far or near
        assert_eq!(next_step(h, false, false, false, false, true, true, S, S), Step::Stay);
        assert_eq!(next_step(h, false, false, false, false, false, true, S, S), Step::Stay);
        // from the caches, within a moment: a fade, no line
        assert_eq!(next_step(h, false, false, false, true, true, true, MS100, MS100), Step::Fade);
        // loaded later: the line when near, else a fade
        assert_eq!(next_step(h, false, false, false, true, true, true, S, S), Step::Sweep);
        assert_eq!(next_step(h, false, false, false, true, false, true, S, S), Step::Fade);
        // still loading at the limit: shown anyway
        assert_eq!(
            next_step(h, false, false, false, false, true, true, OBJECT_LIMIT, OBJECT_LIMIT),
            Step::Sweep
        );
        assert_eq!(
            next_step(h, false, false, false, false, false, true, OBJECT_LIMIT, OBJECT_LIMIT),
            Step::Fade
        );
        // a rezzed object shows its grid a moment, then its line
        assert_eq!(next_step(h, false, false, true, true, true, true, S, MS100), Step::Stay);
        assert_eq!(next_step(h, false, false, true, true, true, true, S, MIN_HOLOGRAM), Step::Sweep);
    }

    #[test]
    fn a_rezzed_object_ready_at_once_gets_a_quick_line() {
        let w = Phase::Waiting;
        assert_eq!(
            next_step(w, false, false, true, true, true, true, Duration::ZERO, Duration::ZERO),
            Step::Quick
        );
        // far: nothing (it is ready: no grey to hide)
        assert_eq!(
            next_step(w, false, false, true, true, false, true, Duration::ZERO, Duration::ZERO),
            Step::Drop
        );
        assert_eq!(
            next_step(w, false, false, true, false, true, true, Duration::ZERO, Duration::ZERO),
            Step::Hologram
        );
    }

    #[test]
    fn an_avatar_loads_in_the_grid_then_gets_the_line() {
        let w = Phase::Waiting;
        // loading in view: the grid instead of the cloud
        assert_eq!(
            next_step(w, true, false, false, false, true, true, S, Duration::ZERO),
            Step::Hologram
        );
        assert_eq!(
            next_step(w, true, false, false, true, true, true, Duration::ZERO, Duration::ZERO),
            Step::Sweep
        );
        // out of view: the cloud as before, until it comes into view
        assert_eq!(next_step(w, true, false, false, true, false, true, S, Duration::ZERO), Step::Stay);
        assert_eq!(
            next_step(w, true, false, false, false, false, true, AVATAR_LIMIT + S, Duration::ZERO),
            Step::Drop
        );
        let h = Phase::Hologram(Instant::now());
        assert_eq!(next_step(h, true, false, false, false, true, true, S, S), Step::Stay);
        assert_eq!(next_step(h, true, false, false, true, true, true, S, S), Step::Sweep);
        assert_eq!(next_step(h, true, false, false, true, false, true, S, S), Step::Fade);
        // still loading at the grid's limit: shown anyway
        let long = AVATAR_GRID_LIMIT;
        assert_eq!(next_step(h, true, false, false, false, true, true, long, long), Step::Sweep);
        // what it wears still coming: not undressed, whatever the limit,
        // and followed out of view until it can be drawn
        let t0 = Instant::now();
        let late = t0 + AVATAR_LIMIT * 5;
        for (loading, grid, unseen) in [(false, Step::Sweep, Step::Drop), (true, Step::Stay, Step::Stay)] {
            let step = |phase, near| {
                let (age, in_phase) = times(phase, loading, t0, late);
                next_step(phase, true, false, false, false, near, true, age, in_phase)
            };
            assert_eq!(step(Phase::Hologram(t0), true), grid);
            assert_eq!(step(w, false), unseen);
            assert_eq!(step(w, true), Step::Hologram, "in view at last");
        }
    }

    #[test]
    fn an_avatar_with_a_new_look_never_goes_back_to_the_grid() {
        let w = Phase::Waiting;
        // still loading its new look, seen or not: drawn as it is, no grid
        for near in [true, false] {
            assert_eq!(next_step(w, true, true, false, false, near, true, S, Duration::ZERO), Step::Stay);
        }
        // complete: the line when seen, else nothing
        assert_eq!(next_step(w, true, true, false, true, true, true, S, Duration::ZERO), Step::Sweep);
        assert_eq!(next_step(w, true, true, false, true, false, true, S, Duration::ZERO), Step::Drop);
        // never complete: given up
        assert_eq!(
            next_step(w, true, true, false, false, true, true, OUTFIT_LIMIT + S, Duration::ZERO),
            Step::Drop
        );
        // behind a loading screen: nothing to show
        assert_eq!(next_step(w, true, true, false, false, true, false, S, Duration::ZERO), Step::Drop);
    }

    #[test]
    fn the_biggest_in_the_middle_of_the_view_comes_first() {
        let cos_half = 0.6;
        // straight ahead: its size
        assert_eq!(view_score(100.0, 1.0, cos_half), 100.0);
        // at the edge of the view: 40 % of it, past it no less
        assert!((view_score(100.0, cos_half, cos_half) - 40.0).abs() < 1e-4);
        assert!((view_score(100.0, 0.0, cos_half) - 40.0).abs() < 1e-4);
        // a big one at the edge still beats a small one ahead
        assert!(view_score(300.0, cos_half, cos_half) > view_score(100.0, 1.0, cos_half));
        // no view axis known: the size alone
        assert_eq!(view_score(80.0, 0.0, 1.0), 80.0);
    }

    #[test]
    fn a_taller_object_takes_a_little_longer() {
        assert_eq!(sweep_for(0.3), SWEEP_MIN);
        assert!(sweep_for(1.8) > SWEEP_MIN && sweep_for(1.8) < SWEEP_MAX);
        assert_eq!(sweep_for(40.0), SWEEP_MAX);
    }

    #[test]
    fn the_height_of_a_turned_box() {
        let s = Vec3::new(4.0, 2.0, 0.5);
        assert!((half_height(s, Quat::IDENTITY) - 0.25).abs() < 1e-5);
        // on its side, its 2 m stand up
        let r = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        assert!((half_height(s, r) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn a_unit_forgotten_clears_its_other_prims() {
        let mut rez = Rez {
            enabled: true,
            ..Default::default()
        };
        rez.add_unit(
            1,
            Unit {
                id: Uuid::from_u128(1),
                avatar: false,
                rezzed: true,
                outfit: false,
                glint: false,
                since: Instant::now(),
                sweep: Duration::ZERO,
                phase: Phase::Waiting,
                members: vec![1, 2, 3],
                value: record_value(rez_mode::HOLOGRAM, 0, Duration::ZERO, 0.0, 1.0),
                glow: false,
                waiting_line: None,
            },
        );
        assert!(rez.value_of(3).is_some());
        // a texture of prim 2 showed: its root is looked at
        rez.note_ready(2);
        assert_eq!(rez.ready, [1]);
        rez.forget(3);
        assert!(rez.value_of(3).is_none(), "a prim gone");
        assert!(rez.value_of(2).is_some());
        rez.forget(1);
        assert!(rez.value_of(2).is_none(), "its root gone");
        assert_eq!(rez.to_clear, [2]);
    }

    #[test]
    fn built_in_textures_never_hold_the_grid() {
        use crate::scene::avatar::{AvatarLibrary, IMG_INVISIBLE};
        use crate::scene::{FaceDraw, ObjGpu, Pass};
        use aurora_prim::te::{BLANK_TEXTURE, IMG_DEFAULT, TRANSPARENT_TEXTURE};
        let mut scene = Scene::new(std::path::PathBuf::new(), std::sync::Arc::new(AvatarLibrary::load()));
        scene.gpu.resize_with(1, ObjGpu::default);
        let face = crate::scene::tests::test_face(Pass::Opaque, false);
        let set = |scene: &mut Scene, ids: &[Uuid]| {
            scene.gpu[0].faces = ids.iter().map(|&tex_id| FaceDraw { tex_id, ..face }).collect();
            scene.members_loaded(&[0])
        };
        // painted by the viewer, never downloaded (a worn mesh on the blank
        // texture, a transparent root prim, the default grey): nothing to
        // wait for, the line comes as soon as the rest is there
        let built_in = [Uuid::nil(), BLANK_TEXTURE, TRANSPARENT_TEXTURE, IMG_INVISIBLE, IMG_DEFAULT];
        assert!(set(&mut scene, &built_in));
        // a texture downloading still holds it; shown or never coming, not
        let (coming, shown, gone) = (Uuid::from_u128(0x4433), Uuid::from_u128(0x5522), Uuid::from_u128(0x6611));
        scene.textures.test_used(coming, 1, None);
        scene.textures.test_used(shown, 1, Some(0));
        scene.textures.test_missing(gone);
        assert!(!set(&mut scene, &[BLANK_TEXTURE, coming]));
        assert!(set(&mut scene, &[BLANK_TEXTURE, shown, gone]));
    }
}
