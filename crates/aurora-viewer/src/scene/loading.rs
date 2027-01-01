// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/cloud.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   newview/llviewerobjectlist.cpp, newview/llviewerobjectlist.h,
//   newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Avatars still loading, after LLVOAvatar::updateIsFullyLoaded /
//! getRezzedStatus / processFullyLoadedChange of the Second Life / Firestorm
//! viewer (originally LGPL 2.1, Copyright (C) 2001-2024 Linden Research, Inc. and the
//! Firestorm project): an avatar shows once its bakes are downloaded and its
//! worn objects have arrived and been built, a little after it settles (1 s;
//! the first time, until the textures of what it wears show, 3 s at most;
//! `State::tick_with_slots`); until then it is a particle cloud
//! (Firestorm cloud.xml) with a progress bar under its name.
//! Aurora's logo and hidden modes wait for an outfit that can be drawn:
//! the bound mesh and the visible faces' base colours and alpha. Secondary
//! maps and finer levels of that same mesh can arrive while it is showing.
//!
//! The worn objects to wait for are those the simulator lists with the
//! appearance (mSimAttachments): another avatar shows once as many have
//! come, within the 60 s limit. Ours is not compared with that list
//! (`!isSelf()`), and neither is an avatar the simulator lists nothing for.
//!
//! The limit shows nobody undressed: an avatar of which less than three
//! quarters of the listed objects came waits past it as long as what is missing is being
//! asked for (app/worn_complete.rs, `Scene::set_awaited`), then shows once
//! what came is built ([`AFTER_HOLD`] at most). Firestorm shows it as it is.
//! And one the simulator lists nothing for, of which nothing came, waits a
//! moment for another list ([`LIST_WAIT`]), where Firestorm shows it.
//!
//! What cannot come is not waited for, as in Firestorm: an invisible bake is
//! a defined bake with nothing to download (LLVOAvatar::isTextureDefined,
//! getBakedTextureImage), and a mesh the asset server does not have is not
//! expected (check_object_for_mesh_loading: isMeshAssetUnavaliable). Waiting
//! for them kept the avatar a cloud for the whole 60 s limit.
//!
//! Our own avatar is remembered while no region has it: Firestorm never
//! destroys gAgentAvatarp (LLViewerObjectList::killObject moves it to the
//! agent's region), so arriving from a teleport is not a first appearance
//! and it shows at once. The world keeps it and what it wears across the
//! region change (`ObjectStore::carry`); this covers what is left: an
//! avatar removed all the same, then sent again.

use super::{GeomKey, Scene, avatar, texture_importance};
use crate::frame_par::{self, Grain};
use crate::world::World;
use std::collections::HashMap;
use std::time::Instant;
use uuid::Uuid;

/// An avatar still loading has what it wears walked every frame, hundreds of
/// prims and their faces: tens of microseconds, one avatar a chunk. At an
/// arrival in a busy region (41 avatars at KB, 2026-12-12), walked twice on
/// the main thread, that took 1.1 to 1.7 ms of every frame.
const LOADING_GRAIN: Grain = Grain { chunk: 1, per_helper: 2 };

/// Aurora's logo and hidden modes also suspend motions. Resuming a crowd
/// together starts all those poses and attachment transforms on one frame.
/// Spread that work out even on a warm cache, more so when memory is tight.
/// A pair can always start together. Keep the usual settling and timeouts
/// of the progressive mode independent of this limit.
fn first_pose_slots(crisis: bool) -> usize {
    if crisis { 2 } else { 6 }
}

/// What a loading avatar has of its parts this frame (`Scene::update_loading`),
/// looked up on the frame's helper threads: what it wears is only read.
struct Check {
    /// Its worn objects there (`State::hold`).
    worn: usize,
    /// The worn objects the simulator lists (0 for ours and its copies).
    announced: usize,
    done: u32,
    total: u32,
    missing: Vec<Missing>,
    /// The textures it waits for: the pixels that each will cover, and those
    /// that give it its rank.
    hurry: Vec<(Uuid, f32, f32)>,
    /// The bar's parts (`Bar::progress`).
    parts: f32,
    tex: usize,
    tex_total: usize,
    pending_materials: usize,
}

/// One count per resident and reason, even if a single outfit has hundreds
/// of missing faces. Several reasons can hold the same resident back.
#[derive(Default)]
struct WaitSample {
    deferred: usize,
    oldest_s: u64,
    appearance: usize,
    body: usize,
    bakes: usize,
    outfit: usize,
    geometry: usize,
    base: usize,
    material: usize,
    settling: usize,
    queued: usize,
}

impl WaitSample {
    fn note(&mut self, check: &Check, t: Tick, body_ready: bool, queued: bool) {
        self.deferred += 1;
        self.oldest_s = self.oldest_s.max(t.waited as u64);
        self.appearance += usize::from(check.missing.contains(&Missing::Appearance));
        self.body += usize::from(!body_ready);
        self.bakes += usize::from(check.missing.iter().any(|m| matches!(m, Missing::Bake(..))));
        self.outfit += usize::from(t.outfit_blocked);
        self.geometry += usize::from(check.missing.iter().any(|m| matches!(m, Missing::Geometry(_))));
        self.base += usize::from(check.tex + check.pending_materials < check.tex_total);
        self.material += usize::from(check.pending_materials != 0);
        self.settling += usize::from(!t.still && !queued);
        self.queued += usize::from(queued);
    }

    fn log(&self) {
        // Same opt-in target as "first pixels", without the resident or
        // asset identifiers in the detailed per-avatar diagnostics.
        log::info!(
            target: "aurora_viewer::scene::textures",
            "avatar waiting: deferred={} oldest_s={} appearance={} body={} bakes={} outfit={} geometry={} base={} material={} settling={} queued={}",
            self.deferred, self.oldest_s, self.appearance, self.body, self.bakes, self.outfit, self.geometry,
            self.base, self.material, self.settling, self.queued,
        );
    }
}

/// What the progress bar under a loading avatar's name counts, weighted
/// (`BAR_*`), filled by the walk over what it wears (`Scene::avatar_walk`):
/// its bakes downloaded, the geometry of what it wears built, the base
/// textures on what it wears and the worn objects the simulator lists that have
/// not come yet. Every part counts, so the bar moves as they come instead
/// of waiting at its last step for a part it did not count.
#[derive(Default)]
struct Bar {
    /// First appearances hidden until the outfit can be drawn.
    wait_for_assets: bool,
    /// The textures that are there already are listed too.
    all: bool,
    pending_materials: usize,
    done: f32,
    total: f32,
    /// Its worn objects, HUDs left out.
    worn: usize,
    /// The textures on what it wears, each with its place among those to
    /// hurry (`NOT_LISTED`: not one of them).
    textures: crate::fast_hash::FastMap<Uuid, usize>,
}

/// `Bar::textures`.
const NOT_LISTED: usize = usize::MAX;

impl Bar {
    /// The bar (0..1) once the worn objects listed (`announced`) are
    /// counted, and the textures on what it wears: (shown or unavailable,
    /// total).
    fn progress(mut self, scene: &Scene, announced: usize) -> (f32, usize, usize) {
        let mut shown_textures = 0;
        for t in self.textures.keys() {
            self.total += BAR_TEXTURE;
            if scene.textures.is_settled(t) {
                self.done += BAR_TEXTURE;
                shown_textures += 1;
            }
        }
        self.total += BAR_GEOMETRY * announced.saturating_sub(self.worn) as f32 + BAR_TEXTURE * self.pending_materials as f32;
        let progress = if self.total <= 0.0 { 1.0 } else { self.done / self.total };
        (progress, shown_textures, self.textures.len() + self.pending_materials)
    }
}

/// processFullyLoadedChange: LOADED_DELAY, FIRST_APPEARANCE_CLOUD_MIN_DELAY.
const LOADED_DELAY: f32 = 1.0;
const FIRST_MIN_DELAY: f32 = 3.0;
/// MAX_TEXTURE_WAIT_TIME_SEC / MAX_ATTACHMENT_WAIT_TIME_SEC: shown anyway.
const MAX_WAIT: f32 = 60.0;
/// An avatar that waited past it undressed shows this long at most after
/// three quarters of what it wears came (or was given up): the time to build it.
const AFTER_HOLD: f32 = 15.0;
/// The first list of an avatar that arrives is often empty, the real one
/// coming 1 to 4 s later (28 of 30 times on the grid, 2026-12-01).
const LIST_WAIT: f32 = 5.0;
/// Still a cloud after this long: what is missing goes to the log, once.
const REPORT_AFTER: f32 = 20.0;
/// Weights of the progress bar under a loading avatar's name
/// (`Bar`): a bake, the geometry of a worn prim
/// (or a worn object the simulator lists that has not come), a texture on
/// what it wears.
const BAR_BAKE: f32 = 3.0;
const BAR_GEOMETRY: f32 = 2.0;
const BAR_TEXTURE: f32 = 1.0;
/// Share of the bar the parts fill; the delay before showing fills the rest.
const BAR_PARTS: f32 = 0.9;
/// Usual minimum for the rank of the textures a loading avatar waits for.
const HURRY_PX: f32 = 512.0;
/// With scenery first, even a distant resident gets a first version of
/// the outfit, ranked at this, and the whole-body bakes at double that size.
const FIRST_OUTFIT_PX: f32 = 64.0;

/// What a bake slot asks of an avatar before it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BakeNeed {
    /// No appearance yet for a required slot (LLVOAvatar::getHasMissingParts).
    Undefined,
    /// Nothing to download.
    Nothing,
    /// A baked texture to download.
    Texture(Uuid),
}

/// LLVOAvatar::isTextureDefined: a bake slot is undefined while it holds no
/// texture or the default avatar texture, and only the head, upper and lower
/// bakes are required (getHasMissingParts). IMG_INVISIBLE is a defined bake,
/// an alpha layer hiding the whole part, that is never downloaded
/// (getBakedTextureImage).
fn bake_need(tex: Option<Uuid>, main: bool) -> BakeNeed {
    match tex {
        Some(t) if t == avatar::IMG_INVISIBLE => BakeNeed::Nothing,
        Some(t) if !t.is_nil() && t != avatar::IMG_DEFAULT_AVATAR => BakeNeed::Texture(t),
        _ if main => BakeNeed::Undefined,
        _ => BakeNeed::Nothing,
    }
}

/// Where the geometry of a worn prim stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GeomWait {
    Built,
    Pending,
    /// It cannot come: not expected (the avatar shows without it).
    GivenUp,
}

/// `pending`: asked for and not bound yet. As check_object_for_mesh_loading
/// stops expecting a mesh marked unavailable, it is given up when its asset
/// cannot be had (`unavailable`: missing or invalid mesh asset, sculpt map
/// that cannot be downloaded) or could not be built from it (`build_failed`).
fn geom_wait(pending: bool, unavailable: bool, build_failed: bool) -> GeomWait {
    if !pending {
        GeomWait::Built
    } else if unavailable || build_failed {
        GeomWait::GivenUp
    } else {
        GeomWait::Pending
    }
}

/// Follow the draw records, including the material's alpha mode. In
/// particular a zero-alpha opaque glTF face can still be visible.
pub(super) fn drawn_face(f: &super::FaceDraw) -> bool {
    f.pass != super::Pass::Hidden && f.cmd.index_count >= 3 && !f.water_exclusion()
}

/// While another level or variant is building, the renderer keeps drawing
/// the old one. Only accept an actual drawing of this same worn mesh.
fn bound_worn_lod(g: &super::ObjGpu, wearer: usize) -> bool {
    matches!((g.wanted_geom, g.geom),
        (Some(GeomKey::Mesh { id, .. }), Some(GeomKey::Mesh { id: bound, .. })) if id == bound)
        && g.owner_avatar == Some(wearer)
        && g.faces.iter().any(drawn_face)
}

/// A part an avatar still waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Missing {
    /// A required bake slot is undefined.
    Appearance,
    /// A bake (appearance-service name) being downloaded.
    Bake(&'static str, Uuid),
    /// Geometry of a worn prim (object index).
    Geometry(usize),
}

#[derive(Debug, Clone, Copy)]
struct State {
    /// Remote residents awaiting their first complete frame. The usual
    /// short cloud timeout must not reveal a half-textured outfit.
    wait_for_assets: bool,
    /// Frames ready but still waiting for a first pose, oldest first.
    queued_frames: u32,
    /// Granted a pose for the next frame, still hidden until its sync
    /// confirms that the outfit is complete.
    pose_reserved: bool,
    first_seen: Instant,
    /// Last time it was still loading.
    loading_at: Instant,
    /// Shown fully once (later loads use the short delay).
    shown_once: bool,
    /// Worn objects the simulator lists (mSimAttachments)...
    announced: usize,
    /// ...and as many came once: not compared again
    /// (mLastCloudAttachmentCount reaching the list size).
    all_came: bool,
    /// Last time it was undressed and what it misses awaited.
    held: Option<Instant>,
    /// When its appearance was first there with nothing listed nor worn.
    unlisted: Option<Instant>,
    /// "Still loading" already logged.
    reported: bool,
    /// Progress shown so far (it never goes back when more parts arrive).
    shown: f32,
    /// When each part was last complete (the `shown after` log line).
    timeline: Timeline,
    /// A copy of an avatar already loaded (the animation editor's mirror):
    /// shown once its parts are there, with no settling delay.
    copy: bool,
}

/// When each kind of part of a loading avatar became complete, in seconds
/// since it was first seen, for the `shown after` log line: which part
/// held it back. A part that goes missing again (a worn object arriving
/// later, a new appearance) is cleared and marked again when it completes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Timeline {
    /// Required bakes defined: the appearance has come.
    appearance: Option<f32>,
    /// Bakes downloaded.
    bakes: Option<f32>,
    /// As many worn objects as the simulator lists have come.
    worn: Option<f32>,
    /// Geometry of what it wears built.
    geometry: Option<f32>,
    /// Textures on what it wears shown: (shown, total) at
    /// the last frame before it showed.
    textures: Option<f32>,
    textures_count: (usize, usize),
    /// Nothing missing any more: the delay before showing starts.
    ready: Option<f32>,
}

impl Timeline {
    fn mark(at: &mut Option<f32>, done: bool, t: f32) {
        if !done {
            *at = None;
        } else if at.is_none() {
            *at = Some(t);
        }
    }

    fn describe(&self) -> String {
        let at = |t: Option<f32>| t.map_or_else(|| "not yet".to_owned(), |t| format!("{t:.1} s"));
        let (tex, tex_total) = self.textures_count;
        format!(
            "appearance {}, bakes {}, worn objects {}, geometry {}, ready {}, worn textures {} ({tex} of {tex_total})",
            at(self.appearance),
            at(self.bakes),
            at(self.worn),
            at(self.geometry),
            at(self.ready),
            at(self.textures),
        )
    }
}

/// One frame of an avatar's loading state.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tick {
    /// Seconds since the avatar was first seen.
    waited: f32,
    /// Worn objects the simulator lists have not come yet.
    waiting: bool,
    /// Still waiting for the list itself or for the objects on it.
    outfit_blocked: bool,
    /// Something is still expected: the delay before showing restarts.
    still: bool,
    /// Shown fully.
    loaded: bool,
    /// Shown fully for the first time, this frame...
    first_show: bool,
    /// ...by the time limit, with parts still expected.
    timed_out: bool,
    /// Progress of the delay before showing (0..1).
    delay: f32,
}

impl State {
    fn new(now: Instant) -> State {
        State {
            first_seen: now,
            wait_for_assets: false,
            queued_frames: 0,
            pose_reserved: false,
            loading_at: now,
            shown_once: false,
            announced: 0,
            all_came: false,
            held: None,
            unlisted: None,
            reported: false,
            shown: 0.0,
            timeline: Timeline::default(),
            copy: false,
        }
    }

    /// updateIsFullyLoaded, the worn objects against the simulator's list
    /// (`announced`, 0 for our avatar: not compared), until the avatar has
    /// shown once: fewer than listed are waited for. LL gives up 60 s after
    /// the last one came; here MAX_WAIT ends the wait, sooner.
    fn waiting_for_worn(&mut self, worn: usize, announced: usize) -> bool {
        // processAvatarAppearance: a list of another size starts again
        if self.announced != announced {
            self.announced = announced;
            self.all_came = false;
        }
        if self.shown_once || self.all_came || announced == 0 {
            return false;
        }
        self.all_came = worn >= announced;
        !self.all_came
    }

    /// Less than three quarters of the listed objects came, and the others
    /// may still (`awaited`): the time limit waits.
    fn hold(&mut self, now: Instant, awaited: bool, worn: usize, announced: usize) {
        if awaited && worn * 4 < announced * 3 {
            self.held = Some(now);
        }
    }

    /// processFullyLoadedChange: once nothing is missing (`complete`) and
    /// the worn objects the simulator lists have come, 1 s to settle (late
    /// prims of a linkset, the first LODs); LL's 3..15 s delay (x1.25 for
    /// impostors) only applies while still loading, when the timer is
    /// reset anyway. After MAX_WAIT progressive mode shows whatever is
    /// there. Logo and hidden modes still wait for the actual outfit.
    ///
    /// The first time, the Legacy Viewer waits 3 s (FIRST_APPEARANCE_CLOUD_
    /// MIN_DELAY) for the textures of what it wears, which it does not wait
    /// for otherwise. In progressive mode it shows as soon as they all show
    /// something (`textures`: shown or unavailable), 3 s at most: never
    /// later than the Legacy Viewer, sooner when they come from the cache,
    /// and in cold-cache arrivals at KB on 2026-10-27, almost every avatar
    /// showed after its 3 s with some of them still missing.
    fn tick_with_slots(
        &mut self,
        now: Instant,
        (worn, announced): (usize, usize),
        complete: bool,
        textures: bool,
        posed: bool,
        slots: &mut usize,
    ) -> Tick {
        let waiting = self.waiting_for_worn(worn, announced);
        let waited = now.duration_since(self.first_seen).as_secs_f32();
        let within = |t: Option<Instant>, wait: f32| t.is_some_and(|t| now.duration_since(t).as_secs_f32() < wait);
        let listless = worn == 0 && announced == 0 && !self.shown_once && within(self.unlisted, LIST_WAIT);
        let expecting = !complete || waiting || listless;
        // (`hold`: the limit counts again from there)
        let held = within(self.held, AFTER_HOLD);
        let limit = waited >= MAX_WAIT && !held;
        // The simulator's attachment count can be stale. Keep its normal
        // timeout, but wait for actual assets until loaded or unavailable.
        let still = (expecting && !limit) || (self.wait_for_assets && (!complete || !textures));
        if still {
            self.loading_at = now;
        }
        let delay = if self.shown_once { LOADED_DELAY } else { FIRST_MIN_DELAY };
        let since = now.duration_since(self.loading_at).as_secs_f32();
        let settled = self.copy || since > delay || (!self.shown_once && textures && since > LOADED_DELAY);
        // Check the assets again on every queued frame. A late attachment
        // can take a resident out of the queue without costing anyone a slot.
        let ready = !still && (settled || limit);
        // A reservation covers exactly one frame. A skipped pose competes
        // for the next batch, even if the previous frame had room.
        let needs_slot = ready && self.wait_for_assets && !self.shown_once && !(self.pose_reserved && posed);
        let queued = needs_slot && *slots == 0;
        self.queued_frames = if queued { self.queued_frames.saturating_add(1) } else { 0 };
        self.pose_reserved = needs_slot && !queued;
        if self.pose_reserved {
            *slots -= 1;
        }
        // A reservation permits animation on the next frame. That frame's
        // sync and strict walk can still find a newly arrived attachment.
        let loaded = ready && !needs_slot;
        let first_show = loaded && !self.shown_once;
        if loaded {
            self.shown_once = true;
        }
        Tick {
            waited,
            waiting,
            outfit_blocked: (waiting || listless) && !limit,
            still,
            loaded,
            first_show,
            timed_out: first_show && expecting,
            delay: (since / delay).min(1.0),
        }
    }
}

#[derive(Default)]
pub struct Loading {
    /// Hidden until the first posed frame passes its own readiness check.
    pub(super) deferred: super::FastSet<usize>,
    /// KillObject retains the GPU records of the preceding frame until
    /// sync collects them. Their slots may already have new occupants.
    previously_deferred: super::FastSet<usize>,
    /// Camera used by this frame's pose pass, before the loading survey.
    pub(super) pose_eye: glam::Vec3,
    pub(super) mode: u8,
    states: HashMap<Uuid, State>,
    /// Avatars not fully loaded yet, with their progress (0..1).
    pub progress: HashMap<Uuid, f32>,
    /// Their object indices.
    pub indices: std::collections::HashSet<usize>,
    /// Avatars whose missing worn objects are being asked for.
    awaited: std::collections::HashSet<Uuid>,
    last_sample: Option<Instant>,
}

impl Loading {
    pub(super) fn hides_derez(&self, root: usize, wearer: Option<usize>) -> bool {
        self.previously_deferred.contains(&wearer.unwrap_or(root))
    }

    pub(super) fn skips_pose(&self, id: &Uuid, idx: usize) -> bool {
        self.deferred.contains(&idx) && self.states.get(id).is_none_or(|s| !s.pose_reserved)
    }

    pub(super) fn blocks(&self, idx: usize, clouds: bool) -> bool {
        self.deferred.contains(&idx) || (clouds && self.indices.contains(&idx))
    }
}

impl Scene {
    /// Note first appearances before any motion work. Use the avatar ID
    /// for persistence, never a slot from an earlier frame or region.
    pub fn prepare_avatar_loading(&mut self, world: &World, mode: u8) {
        std::mem::swap(&mut self.loading.deferred, &mut self.loading.previously_deferred);
        self.loading.deferred.clear();
        self.loading.mode = mode;
        if mode == 0 {
            return;
        }
        for (idx, o) in world.objects.avatars() {
            if o.full_id == world.agent_id || world.is_local_copy(&o.full_id) || self.too_complex.contains(&idx) {
                continue;
            }
            if self.loading.states.get(&o.full_id).is_none_or(|s| !s.shown_once) || self.rez.arriving(idx, o.full_id) {
                if let Some(s) = self.loading.states.get_mut(&o.full_id) {
                    s.shown_once = false;
                }
                self.loading.deferred.insert(idx);
            }
        }
    }

    pub fn hides_loading_label(&self, world: &World, idx: usize) -> bool {
        self.loading.mode == 2
            && !self.loading.deferred.is_empty()
            && Self::wearer_avatar(world, idx).is_some_and(|(_, wearer)| self.defers_avatar(wearer))
    }

    pub fn defers_avatar(&self, idx: usize) -> bool {
        self.loading.deferred.contains(&idx)
    }

    /// What is loaded of an avatar: (done, total), what is still missing
    /// (empty when complete) and, when asked for, the textures to hurry with
    /// the pixels that each will cover once it shows (those of its worn
    /// objects: every face is looked up, so only for an avatar not shown yet).
    fn avatar_load_parts(&self, world: &World, idx: usize, hurry: Option<&mut Vec<(Uuid, f32)>>) -> (u32, u32, Vec<Missing>) {
        self.avatar_walk(world, idx, hurry, None)
    }

    /// `avatar_load_parts`, counting the progress bar's parts in the same
    /// walk when asked for (`bar`): a loading avatar's worn prims, hundreds
    /// of them, were walked once for each.
    fn avatar_walk(
        &self,
        world: &World,
        idx: usize,
        mut hurry: Option<&mut Vec<(Uuid, f32)>>,
        mut bar: Option<&mut Bar>,
    ) -> (u32, u32, Vec<Missing>) {
        let Some(av) = world.objects.get(idx) else {
            return (0, 1, vec![Missing::Appearance]);
        };
        let (mut done, mut total, mut missing) = (0u32, 0u32, Vec::new());
        // bakes: defined (getHasMissingParts) and downloaded; only those
        // something shows count (bakes on mesh avatars define unused ones)
        for (te, name, _) in avatar::BAKES {
            let main = matches!(name, "head" | "upper" | "lower");
            match bake_need(world.bake_texture(idx, te), main) {
                BakeNeed::Texture(t) => {
                    if !self.textures.is_wanted(&t) {
                        continue;
                    }
                    total += 1;
                    let loaded = self.textures.is_loaded(&t);
                    if let Some(b) = bar.as_deref_mut() {
                        b.total += BAR_BAKE;
                        if loaded {
                            b.done += BAR_BAKE;
                        }
                    }
                    if loaded {
                        done += 1;
                    } else {
                        if let Some(h) = hurry.as_deref_mut() {
                            h.push((t, self.gpu.get(idx).map_or(f32::INFINITY, |g| self.shown_px(g))));
                        }
                        missing.push(Missing::Bake(name, t));
                    }
                }
                BakeNeed::Undefined => {
                    // no appearance yet
                    total += 1;
                    if let Some(b) = bar.as_deref_mut() {
                        b.total += BAR_BAKE;
                    }
                    missing.push(Missing::Appearance);
                }
                BakeNeed::Nothing => {}
            }
        }
        // worn objects: geometry built (meshes downloaded)
        let (strict, all) = bar.as_ref().map_or((false, false), |b| (b.wait_for_assets, b.all));
        for &att in world.objects.children_of(&av.key) {
            let Some(root) = world.objects.get(att) else {
                continue;
            };
            if (31..=38).contains(&root.attachment_point()) {
                continue; // HUD
            }
            if let Some(b) = bar.as_deref_mut() {
                b.worn += 1;
            }
            let prims = std::iter::once(att).chain(world.objects.children_of(&root.key).iter().copied());
            for p in prims {
                // Under load a worn object can already be in the region's
                // list but still be waiting for its first GPU sync.
                if strict && world.objects.is_arrival(p) {
                    total += 1;
                    missing.push(Missing::Geometry(p));
                    if let Some(b) = bar.as_deref_mut() {
                        b.total += BAR_GEOMETRY;
                    }
                    continue;
                }
                let Some(g) = self.gpu.get(p) else {
                    continue;
                };
                total += 1;
                // geometry asked for and not there yet; why is only looked
                // up for those (this runs for every worn prim, every frame).
                // A generated level of detail made later is not waited for:
                // the level as uploaded is drawn meanwhile (lod_hold.rs), as
                // with the setting off, and an avatar held as a cloud for
                // it would show later than without the setting
                let changing = g.wanted_geom.is_some_and(|k| Some(k) != g.geom) && !g.stands_in();
                let drawn = strict && changing && bound_worn_lod(g, idx);
                let pending = (changing && !drawn) || g.sculpt_wait.is_some();
                // A failed build or mesh counts as finished in both places.
                // A missing sculpt map alone only releases the cloud, not the
                // bar: the sculpt can still show its sphere placeholder.
                let built = bar.is_some() && (drawn || g.geometry_built());
                let given_up = (pending || (bar.is_some() && !built))
                    && g.wanted_geom
                        .is_some_and(|k| self.geom_failed(&k) || matches!(k, GeomKey::Mesh { id, .. } if self.meshes.failed(&id)));
                let unavailable = pending
                    && matches!(g.wanted_geom, Some(GeomKey::Sculpt { .. }))
                    && g.sculpt_wait.is_some_and(|t| self.textures.sculpt_unavailable(&t));
                let wait = geom_wait(pending, unavailable, given_up);
                if wait == GeomWait::Pending {
                    missing.push(Missing::Geometry(p));
                } else {
                    done += 1;
                }
                // the bar counts geometry built or given up for good
                if let Some(b) = bar.as_deref_mut() {
                    b.total += BAR_GEOMETRY;
                    // Even with PBR lighting off, the material defines the
                    // base colour and the alpha mask of glTF clothing.
                    if strict && !given_up && g.faces.iter().any(|f| f.waiting_pbr && drawn_face(f)) {
                        b.pending_materials += 1;
                    }
                    if built || given_up {
                        b.done += BAR_GEOMETRY;
                    }
                }
                // One lookup per texture when tracking the bar: one that
                // several faces show is as large as on the largest of them.
                if bar.is_some() || hurry.is_some() {
                    let mut size = None;
                    let mut covers = |f: &super::FaceDraw| {
                        let object = *size.get_or_insert_with(|| self.shown_px(g));
                        texture_importance::per_repeats(object, f.repeats)
                    };
                    // Secondary maps refine the lighting once the outfit
                    // shows. Neither wait for them nor boost their requests
                    // ahead of other residents' first visible pixels.
                    for f in &g.faces {
                        if strict && !drawn_face(f) {
                            continue;
                        }
                        let t = f.tex_id;
                        if t.is_nil() {
                            continue;
                        }
                        if let Some(&at) = bar.as_deref().and_then(|b| b.textures.get(&t)) {
                            if let Some(listed) = hurry.as_deref_mut().and_then(|h| h.get_mut(at)) {
                                listed.1 = listed.1.max(covers(f));
                            }
                            continue;
                        }
                        let mut at = NOT_LISTED;
                        if let Some(h) = hurry.as_deref_mut()
                            && (all || !self.textures.is_loaded(&t))
                        {
                            at = h.len();
                            h.push((t, covers(f)));
                        }
                        if let Some(b) = bar.as_deref_mut() {
                            b.textures.insert(t, at);
                        }
                    }
                }
            }
        }
        (done, total.max(1), missing)
    }

    /// Whether nothing of an avatar is missing (its bakes downloaded, what
    /// it wears built): the rez effect's line over our own avatar waits
    /// for it after an appearance change.
    pub(super) fn avatar_complete(&self, world: &World, idx: usize) -> bool {
        self.avatar_load_parts(world, idx, None).2.is_empty()
    }

    /// LLVOAvatar::getRezzedStatus, as far as the avatar render info needs
    /// it: 0 an appearance still missing (getHasMissingParts), 1 grey (a
    /// bake not downloaded yet), 2 textured, 4 also everything it wears
    /// built (`worn`: only then is what it wears looked at). Aurora shows a
    /// bake once downloaded, so the Legacy Viewer's 3 (bakes fully
    /// downloaded but something worn missing) reads as 2.
    pub fn avatar_rez_status(&self, world: &World, idx: usize, worn: bool) -> u8 {
        let mut status = 2;
        for (te, name, _) in avatar::BAKES {
            let main = matches!(name, "head" | "upper" | "lower");
            match bake_need(world.bake_texture(idx, te), main) {
                BakeNeed::Undefined => return 0,
                BakeNeed::Texture(t) if self.textures.is_wanted(&t) && !self.textures.is_loaded(&t) => status = 1,
                _ => {}
            }
        }
        if status == 2 && worn && self.avatar_complete(world, idx) {
            status = 4;
        }
        status
    }

    /// Our own avatar fully shown in its new look: not loading, its bakes
    /// downloaded and shown (none held behind the last good one), what it
    /// wears built and its faces' base textures loaded; what the rez effect
    /// waits for after an outfit change. The outfit's batch portraits wait
    /// for it before each photo.
    pub fn own_look_complete(&self, world: &World) -> bool {
        let Some(idx) = world.objects.index_of_uuid(&world.agent_id) else {
            return false;
        };
        !self.loading.indices.contains(&idx)
            && self.gpu.get(idx).is_some_and(|g| !g.faces.is_empty())
            && self.avatar_complete(world, idx)
            && self.worn_textures_loaded(world, idx)
            && !self.holds_bake(&world.agent_id)
    }

    /// Every base texture on what an avatar wears is there. Kept out of
    /// `avatar_walk` so the loading cloud does not wait on it: only the
    /// batch portraits need the outfit's faces fully textured, not just
    /// built. Only the base texture is waited for, as in `avatar_walk`:
    /// secondary maps refine the lighting once the outfit shows. `is_settled`
    /// counts a texture as there when it is loaded (`is_loaded`, as for
    /// bakes), local, unavailable, or viewer-painted (blank, default grey,
    /// transparent): a texture that will never load must not hold a batch
    /// until its limit. A pending PBR material also waits: its default base
    /// texture is nil and would otherwise look settled. HUDs are not in the
    /// portrait, as in `avatar_walk`. Faces that are never drawn (`Hidden`,
    /// as in `avatar_walk`'s strict walk) are not waited for either: nothing
    /// requests their texture once the avatar has shown, so waiting on one
    /// would hold the batch until its limit.
    fn worn_textures_loaded(&self, world: &World, idx: usize) -> bool {
        let Some(av) = world.objects.get(idx) else {
            return false;
        };
        for &att in world.objects.children_of(&av.key) {
            let Some(root) = world.objects.get(att) else {
                continue;
            };
            if (31..=38).contains(&root.attachment_point()) {
                continue; // HUD
            }
            let prims = std::iter::once(att).chain(world.objects.children_of(&root.key).iter().copied());
            for p in prims {
                let Some(g) = self.gpu.get(p) else {
                    continue;
                };
                if g.faces
                    .iter()
                    .any(|f| drawn_face(f) && (f.waiting_pbr || !self.textures.is_settled(&f.tex_id)))
                {
                    return false;
                }
            }
        }
        true
    }

    /// Diagnostic: the first missing parts with the state of what they wait
    /// for (asset ids and fetch states, never a URL).
    fn describe_missing(&self, world: &World, missing: &[Missing]) -> String {
        const SHOWN: usize = 8;
        let mut parts: Vec<String> = missing
            .iter()
            .take(SHOWN)
            .map(|m| match *m {
                Missing::Appearance => "appearance (bake undefined)".to_owned(),
                Missing::Bake(name, id) => format!("bake {name} {id} ({})", self.textures.describe(&id)),
                Missing::Geometry(p) => {
                    let local = world.objects.get(p).map(|o| o.key.local_id).unwrap_or(0);
                    let g = self.gpu.get(p);
                    match (g.and_then(|g| g.wanted_geom), g.and_then(|g| g.sculpt_wait)) {
                        (Some(GeomKey::Mesh { id, lod, alt }), _) => {
                            // (what it draws meanwhile: another level, or
                            // the level as uploaded of lod_hold.rs)
                            let drawn = |k: Option<GeomKey>| match k {
                                Some(GeomKey::Mesh { lod, alt, .. }) => format!("LOD {lod} variant {alt}"),
                                Some(_) => "another shape".to_owned(),
                                None => "nothing".to_owned(),
                            };
                            format!(
                                "geometry of {local}: mesh {id} LOD {lod} variant {alt}, drawing {}, meanwhile {} ({})",
                                drawn(g.and_then(|g| g.geom)),
                                drawn(g.and_then(|g| g.stand_in)),
                                self.meshes.describe(&id)
                            )
                        }
                        (Some(GeomKey::Sculpt { .. }), Some(t)) => {
                            format!("geometry of {local}: sculpt map {t} ({})", self.textures.describe(&t))
                        }
                        _ => format!("geometry of {local}: being built"),
                    }
                }
            })
            .collect();
        if missing.len() > SHOWN {
            parts.push(format!("and {} more", missing.len() - SHOWN));
        }
        parts.join("; ")
    }

    /// Refresh which avatars are still loading (every frame).
    pub fn update_loading(&mut self, world: &World, now: Instant) {
        let mut loading = std::mem::take(&mut self.loading);
        loading.progress.clear();
        loading.indices.clear();
        let mut seen = Vec::new();
        let mut hurry = Vec::new();
        // The avatars to look at, on this thread; what each has of its
        // parts, on the frame's helpers (what it wears is only read); then
        // their states, logs and bars here again, in the same order.
        let mut slots = first_pose_slots(self.textures.in_crisis());
        let sample = !loading.deferred.is_empty()
            && loading
                .last_sample
                .is_none_or(|last| now.saturating_duration_since(last).as_secs() >= 10);
        let mut waiting = WaitSample::default();
        let mut looked = Vec::new();
        for (idx, o) in world.objects.avatars() {
            if !world.parcel_object_visible(idx) {
                continue;
            }
            // silhouettes are not clouded (LL: no cloud for too complex avatars)
            if self.too_complex.contains(&idx) {
                if let Some(s) = loading.states.get_mut(&o.full_id) {
                    s.pose_reserved = false;
                }
                seen.push(o.full_id);
                continue;
            }
            let id = o.full_id;
            seen.push(id);
            let s = loading.states.entry(id).or_insert_with(|| State::new(now));
            // the animation editor's mirror of us (or a Fit lab mannequin) is
            // made of what is already
            // loaded: it shows as soon as its copies are built, with no
            // settling delay
            s.copy = world.is_local_copy(&id);
            // shown once, an avatar is never a cloud again: nothing below
            // would be used, and what it wears was looked up here every
            // frame (a club crowd wears hundreds of prims each)
            if s.shown_once {
                continue;
            }
            looked.push((idx, id, s.queued_frames));
        }
        // New arrivals cannot jump ahead even if object slots are reused
        // or the iteration order changes. The parallel walk preserves order.
        if looked.len() > slots && looked.iter().any(|&(_, _, frames)| frames != 0) {
            looked.sort_unstable_by_key(|&(idx, _, frames)| (std::cmp::Reverse(frames), idx));
        }
        let scene: &Scene = self;
        let checks = frame_par::filter_map_indexed(&looked, LOADING_GRAIN, |_, &(idx, id, _)| {
            let own = id == world.agent_id;
            // the region's objects, and the copies drawn from the cache for
            // those not there yet, each once (world/avatar_cache): an avatar
            // whose objects were kept shows with their copies, where the
            // Legacy Viewer keeps it a cloud until the region sends them
            let worn = world.objects.get(idx).map_or(0, |o| {
                world
                    .objects
                    .children_of(&o.key)
                    .iter()
                    .filter(|&&i| world.objects.get(i).is_some_and(|c| !c.is_client_preview()))
                    .count()
            }) + world.avatar_cache.standing_in(&id);
            // (ours is not compared with the simulator's list: `!isSelf()`,
            // nor the copies of us, mirror and mannequins, which have no HUDs)
            let announced = if own || world.is_local_copy(&id) {
                0
            } else {
                world.announced_attachments(&id)
            };
            // Its missing bakes first, then the textures on what it wears.
            let mut wanted = Vec::new();
            let mut bar = Bar {
                wait_for_assets: loading.deferred.contains(&idx),
                // As rarely as what is drawn says the size of its textures:
                // one that was made small to begin with is then as sharp as
                // it is to be when the avatar shows.
                all: (scene.frame as usize).wrapping_add(idx).is_multiple_of(30),
                ..Bar::default()
            };
            let (done, total, mut missing) = scene.avatar_walk(world, idx, Some(&mut wanted), Some(&mut bar));
            if bar.wait_for_assets {
                missing.retain(|part| !matches!(part, Missing::Bake(_, id) if scene.textures.is_unavailable(id)));
            }
            let (bake_px, outfit_px) = scene.wait_px(idx, bar.wait_for_assets);
            // The walk records every bake before any missing geometry.
            let bake_end = missing.iter().take_while(|m| !matches!(m, Missing::Geometry(_))).count();
            let hurry = wanted
                .into_iter()
                .map(|(t, px)| {
                    let bake = missing[..bake_end].iter().any(|m| matches!(m, Missing::Bake(_, b) if *b == t));
                    let rank = if bake { bake_px } else { outfit_px };
                    (t, px.min(rank), rank)
                })
                .collect();
            // what has come of its parts, weighted, and of the textures on
            // what it wears (the first time, it shows once they are there)
            let pending_materials = bar.pending_materials;
            let (parts, tex, tex_total) = bar.progress(scene, announced);
            Some((
                idx,
                id,
                Check {
                    worn,
                    announced,
                    done,
                    total,
                    missing,
                    hurry,
                    parts,
                    tex,
                    tex_total,
                    pending_materials,
                },
            ))
        });
        for (idx, id, check) in checks {
            let Some(s) = loading.states.get_mut(&id) else {
                continue;
            };
            let own = id == world.agent_id;
            let Check {
                worn,
                announced,
                done,
                total,
                ref missing,
                parts,
                tex,
                tex_total,
                ..
            } = check;
            s.hold(now, loading.awaited.contains(&id), worn, announced);
            if !own && !s.copy && worn == 0 && announced == 0 && !missing.contains(&Missing::Appearance) {
                s.unlisted.get_or_insert(now);
            }
            s.wait_for_assets = loading.deferred.contains(&idx);
            let body_ready = !s.wait_for_assets || self.gpu.get(idx).is_some_and(|g| g.is_avatar && !g.morph_pending);
            // Leave all slots for skeletons that can actually run. A
            // change of camera or pause on the next frame is harmless.
            let eligible = !s.wait_for_assets || self.can_pose_remote(world, &id, idx, loading.pose_eye);
            let mut no_slots = 0;
            let t = s.tick_with_slots(
                now,
                (worn, announced),
                missing.is_empty() && body_ready,
                tex == tex_total,
                s.pose_reserved && self.posed_now.contains(&idx),
                if eligible { &mut slots } else { &mut no_slots },
            );
            if t.first_show && s.wait_for_assets {
                loading.deferred.remove(&idx);
            }
            if sample && s.wait_for_assets && !t.loaded {
                waiting.note(&check, t, body_ready, s.queued_frames != 0);
            }
            let remote = !own && !s.copy;
            hurry.extend(check.hurry.into_iter().map(|(id, px, rank)| (id, px, rank, remote)));
            let appearance = !missing.contains(&Missing::Appearance);
            let tl = &mut s.timeline;
            Timeline::mark(&mut tl.appearance, appearance, t.waited);
            let bakes = appearance && !missing.iter().any(|m| matches!(m, Missing::Bake(..)));
            Timeline::mark(&mut tl.bakes, bakes, t.waited);
            Timeline::mark(&mut tl.worn, !t.waiting, t.waited);
            let geometry = !missing.iter().any(|m| matches!(m, Missing::Geometry(_)));
            Timeline::mark(&mut tl.geometry, geometry, t.waited);
            Timeline::mark(&mut tl.ready, !t.still, t.waited);
            // (for the log: ours has no list to compare with)
            let listed = || if own { String::new() } else { format!(" of {announced} listed") };
            let own = if own { " (own)" } else { "" };
            // diagnostic: still a cloud after a while
            if !t.loaded && s.queued_frames == 0 && t.waited > REPORT_AFTER && !s.reported {
                s.reported = true;
                log::info!(
                    "avatar {id}{own} still loading after {:.0} s: {done}/{total} parts, worn objects {worn}{} (waited for: {}), missing [{}]",
                    t.waited,
                    listed(),
                    t.waiting,
                    self.describe_missing(world, missing)
                );
            }
            if t.timed_out {
                // shown by the time limit: what it was waiting for is the
                // cause to look at
                log::warn!(
                    "avatar {id}{own} shown by the time limit after {:.1} s: {done}/{total} parts, worn objects {worn}{} (waited for: {}), still missing [{}]; {}",
                    t.waited,
                    listed(),
                    t.waiting,
                    self.describe_missing(world, missing),
                    s.timeline.describe()
                );
            } else if t.first_show {
                // (the timeline tells which part held it back)
                log::info!(
                    "avatar {id}{own} shown after {:.1} s, worn objects {worn}{}; {}",
                    t.waited,
                    listed(),
                    s.timeline.describe()
                );
            }
            let tl = &mut s.timeline;
            tl.textures_count = (tex, tex_total);
            Timeline::mark(&mut tl.textures, tex == tex_total, t.waited);
            if !t.loaded && !s.shown_once {
                // the bar: its parts, then the delay before showing (it
                // fills as the avatar is about to show)
                let delay = if t.still { 0.0 } else { t.delay };
                let p = parts * BAR_PARTS + (1.0 - BAR_PARTS) * delay;
                s.shown = s.shown.max(p.min(0.99));
                loading.progress.insert(id, s.shown);
                loading.indices.insert(idx);
            }
        }
        // (ours stays between the region left by a teleport and the next
        // one: forgotten with its object, it was a cloud again for 6 to 8 s
        // at every arrival)
        // (and an avatar the world hides on purpose, derendered or not a
        // friend: put back, it is the same avatar, already shown once, not
        // a first appearance with its 3 s of cloud and grid)
        loading.states.retain(|id, s| {
            if seen.contains(id) {
                return true;
            }
            s.pose_reserved = false;
            *id == world.agent_id || world.derender.hides_resident(id)
        });
        if waiting.deferred != 0 {
            waiting.log();
            loading.last_sample = Some(now);
        }
        self.loading = loading;
        for (t, px, rank, remote) in hurry {
            self.textures.note_usage_waited(&t, px, rank, remote);
        }
    }

    /// The pixels that the textures of `g` will be sized by once it shows
    /// (`build_lists`), before the repeats of each face; infinite while
    /// nothing tells them. What a crowd wears was once asked for at the size
    /// of the whole avatar, 512 pixels at least: two fifths of what a trial on
    /// the main grid decoded (2026-12-23), for objects shown at 30 to 100.
    fn shown_px(&self, g: &super::ObjGpu) -> f32 {
        let Some(view) = self.last_cull.as_ref().filter(|_| g.radius > 0.0) else {
            return f32::INFINITY;
        };
        let (centre, radius) = g.sphere();
        let boost = self.textures.boosts() && view.sphere_visible(centre, radius);
        texture_importance::texture_pixels(view, g.center, g.radius, boost)
    }

    /// Size on screen that ranks the textures a loading avatar waits for
    /// (its missing bakes, the textures on what it wears): the rank
    /// of the meshes it wears (`fetch_priority::mesh` of the avatar's 2.2 m
    /// radius, `sync_plan::mesh_rank_radius`), as the Legacy Viewer sizes a
    /// bake by the avatar's whole pixel area (LLVOAvatar::
    /// addBakedTextureStats, BOOST_AVATAR_BAKED). A body is not drawn while
    /// it loads, so nothing else notes them: ranked at `HURRY_PX`, the bakes
    /// came last, after every worn mesh and most of the scenery (about 30 s
    /// into a cold-cache arrival at KB, the last part of half the avatars).
    fn wait_px(&self, idx: usize, deferred: bool) -> (f32, f32) {
        let first = deferred && self.impostors.focus != Some(idx) && self.textures.scene_priority();
        let pixels = self.last_cull.zip(self.gpu.get(idx)).map_or(0.0, |(view, g)| {
            let (centre, radius) = g.sphere();
            if first && !view.sphere_visible(centre, radius) {
                return 0.0;
            }
            view.pixel_size(centre, super::sync_plan::AVATAR_LOD_RADIUS)
        });
        if first {
            // Keep the size of nearby outfits. A crowd behind the camera
            // need not start every map at 512 px. Once drawn the normal
            // per-face usage pass takes over, including higher resolutions.
            let outfit = pixels.max(FIRST_OUTFIT_PX);
            (2.0 * outfit, outfit)
        } else {
            ((2.0 * pixels).max(HURRY_PX), pixels.max(HURRY_PX))
        }
    }

    /// Avatars whose missing worn objects are being asked for
    /// (app/worn_complete.rs): not shown undressed meanwhile.
    pub fn set_awaited(&mut self, avatars: std::collections::HashSet<Uuid>) {
        self.loading.awaited = avatars;
    }

    /// Avatars to show as clouds (not fully loaded yet).
    pub fn loading_avatars(&self) -> &HashMap<Uuid, f32> {
        &self.loading.progress
    }
}

#[cfg(test)]
mod tests {
    use super::super::{GeomState, ObjGpu};
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use std::sync::Arc;
    use std::time::Duration;

    fn secs(s: f32) -> Duration {
        Duration::from_secs_f32(s)
    }

    impl State {
        /// A single avatar has the whole frame's budget to itself.
        fn tick(&mut self, now: Instant, worn: usize, announced: usize, complete: bool, textures: bool) -> Tick {
            self.tick_with_slots(now, (worn, announced), complete, textures, true, &mut first_pose_slots(false))
        }
    }

    #[test]
    fn timeline_keeps_the_last_completion() {
        let mut tl = Timeline::default();
        Timeline::mark(&mut tl.geometry, false, 0.5);
        assert_eq!(tl.geometry, None);
        Timeline::mark(&mut tl.geometry, true, 1.0);
        Timeline::mark(&mut tl.geometry, true, 1.5);
        assert_eq!(tl.geometry, Some(1.0));
        // a worn object arriving later: missing again, then complete later
        Timeline::mark(&mut tl.geometry, false, 2.0);
        Timeline::mark(&mut tl.geometry, true, 2.5);
        assert_eq!(tl.geometry, Some(2.5));
        tl.textures_count = (3, 4);
        let line = tl.describe();
        assert!(line.contains("geometry 2.5 s"), "{line}");
        assert!(line.contains("bakes not yet"), "{line}");
        assert!(line.contains("worn textures not yet (3 of 4)"), "{line}");
    }

    #[test]
    fn invisible_bake_is_a_defined_bake() {
        let tex = Uuid::from_u128(7);
        // isTextureDefined: only "no texture" and the default avatar texture
        // leave a required slot undefined
        assert_eq!(bake_need(None, true), BakeNeed::Undefined);
        assert_eq!(bake_need(Some(Uuid::nil()), true), BakeNeed::Undefined);
        assert_eq!(bake_need(Some(avatar::IMG_DEFAULT_AVATAR), true), BakeNeed::Undefined);
        // a full alpha layer: defined, and nothing to download
        assert_eq!(bake_need(Some(avatar::IMG_INVISIBLE), true), BakeNeed::Nothing);
        assert_eq!(bake_need(Some(avatar::IMG_INVISIBLE), false), BakeNeed::Nothing);
        assert_eq!(bake_need(Some(tex), true), BakeNeed::Texture(tex));
        assert_eq!(bake_need(Some(tex), false), BakeNeed::Texture(tex));
        // the other slots (eyes, hair, skirt, universal) are optional
        assert_eq!(bake_need(None, false), BakeNeed::Nothing);
        assert_eq!(bake_need(Some(avatar::IMG_DEFAULT_AVATAR), false), BakeNeed::Nothing);
    }

    #[test]
    fn geometry_that_cannot_come_is_given_up() {
        assert_eq!(geom_wait(false, false, false), GeomWait::Built);
        assert_eq!(geom_wait(true, false, false), GeomWait::Pending);
        assert_eq!(geom_wait(true, true, false), GeomWait::GivenUp);
        assert_eq!(geom_wait(true, false, true), GeomWait::GivenUp);
        // built with another LOD while the wanted one failed: nothing to wait for
        assert_eq!(geom_wait(false, true, true), GeomWait::Built);
    }

    #[test]
    fn shows_three_seconds_after_everything_is_there() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        // complete from the start, no worn object listed: 3 s
        let t = s.tick(t0, 4, 0, true, false);
        assert!(!t.still && !t.waiting && !t.loaded);
        let t = s.tick(t0 + secs(1.5), 4, 0, true, false);
        assert!(!t.loaded && t.delay > 0.0 && t.delay < 1.0);
        assert!(!s.tick(t0 + secs(2.9), 4, 0, true, false).loaded);
        let t = s.tick(t0 + secs(3.1), 4, 0, true, false);
        assert!(t.loaded && t.first_show && !t.timed_out);
        assert_eq!(t.delay, 1.0);
        // later frames: shown, no longer "first"
        let t = s.tick(t0 + secs(3.2), 4, 0, true, false);
        assert!(t.loaded && !t.first_show);
    }

    #[test]
    fn shows_after_one_second_once_its_worn_textures_are_there() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        assert!(!s.tick(t0, 4, 0, true, true).loaded);
        // textures there: 1 s to settle, not 3
        assert!(!s.tick(t0 + secs(0.9), 4, 0, true, true).loaded);
        let t = s.tick(t0 + secs(1.1), 4, 0, true, true);
        assert!(t.loaded && t.first_show);
        // a texture still missing: 3 s at most, as before
        let mut s = State::new(t0);
        assert!(!s.tick(t0 + secs(1.1), 4, 0, true, false).loaded);
        assert!(!s.tick(t0 + secs(2.9), 4, 0, true, false).loaded);
        assert!(s.tick(t0 + secs(3.1), 4, 0, true, false).loaded);
        // nothing expected yet: textures change nothing
        let mut s = State::new(t0);
        assert!(!s.tick(t0 + secs(2.0), 4, 0, false, true).loaded);
    }

    #[test]
    fn deferred_appearance_waits_for_real_assets_past_both_timeouts() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        s.wait_for_assets = true;
        assert!(s.tick(t0 + secs(4.0), 2, 2, true, false).still);
        assert!(s.tick(t0 + secs(65.0), 2, 2, true, false).still);
        assert!(s.tick(t0 + secs(66.0), 2, 2, false, true).still);
        assert!(!s.tick(t0 + secs(68.0), 2, 2, true, true).first_show);
        assert!(s.pose_reserved && !s.shown_once);
        assert!(s.tick(t0 + secs(68.1), 2, 2, true, true).first_show);
        // A stale list alone cannot block the resident forever.
        let mut s = State::new(t0);
        s.wait_for_assets = true;
        assert!(!s.tick(t0 + secs(61.0), 2, 3, true, true).loaded);
        assert!(s.tick(t0 + secs(61.1), 2, 3, true, true).loaded);
    }

    #[test]
    fn waiting_sample_counts_residents_once_per_blocker() {
        let t0 = Instant::now();
        let mut state = State::new(t0);
        state.wait_for_assets = true;
        let mut sample = WaitSample::default();
        let mut check = Check {
            worn: 1,
            announced: 2,
            done: 0,
            total: 2,
            missing: vec![Missing::Geometry(1), Missing::Geometry(2)],
            hurry: vec![],
            parts: 0.0,
            tex: 1,
            tex_total: 3,
            pending_materials: 2,
        };
        let t = state.tick(t0 + secs(12.0), 1, 2, false, false);
        sample.note(&check, t, false, false);
        assert_eq!(
            (sample.deferred, sample.oldest_s, sample.body, sample.geometry, sample.outfit),
            (1, 12, 1, 1, 1)
        );
        assert_eq!((sample.material, sample.base), (1, 0), "only material definitions are missing");
        check.pending_materials = 0;
        check.missing.clear();
        let t = state.tick(t0 + secs(75.0), 1, 2, true, false);
        assert!(
            t.still && !t.outfit_blocked,
            "the stale list has timed out, the visible base has not"
        );
        sample.note(&check, t, true, false);
        assert_eq!((sample.deferred, sample.oldest_s, sample.base, sample.outfit), (2, 75, 1, 1));
    }

    #[test]
    fn only_ready_replacements_spend_first_pose_slots_even_after_the_timeout() {
        let t0 = Instant::now();
        let now = t0 + secs(70.0);
        let mut slots = first_pose_slots(true);
        let mut remote = State::new(t0);
        remote.wait_for_assets = true;
        let mut late = remote;
        assert!(late.tick_with_slots(now, (2, 2), true, false, false, &mut slots).still);
        for mut resident in [remote; 2] {
            assert!(!resident.tick_with_slots(now, (2, 2), true, true, false, &mut slots).first_show);
            assert!(resident.pose_reserved && !resident.shown_once);
            assert!(
                resident
                    .tick_with_slots(now + secs(0.1), (2, 2), true, true, true, &mut slots)
                    .first_show
            );
        }
        assert_eq!(slots, 0);
        let t = remote.tick_with_slots(now, (2, 3), true, true, false, &mut slots);
        assert!(!t.loaded && !t.first_show && !t.timed_out && !remote.shown_once);
        assert_eq!(remote.queued_frames, 1);
        // Our avatar, a copy or progressive mode can still start immediately.
        let mut usual = State::new(t0);
        assert!(usual.tick_with_slots(now, (2, 2), true, true, false, &mut slots).first_show);
        let mut slots = first_pose_slots(true);
        let next = now + secs(0.1);
        assert!(remote.tick_with_slots(next, (3, 3), false, true, false, &mut slots).still);
        assert_eq!(remote.queued_frames, 0, "a late attachment needs to load");
        assert!(!late.tick_with_slots(next, (2, 2), true, true, false, &mut slots).first_show);
        assert!(late.pose_reserved);
        assert_eq!(slots, 1);
        // Even a nearby resident can miss its pose (e.g. no palette).
        assert!(!late.tick_with_slots(next, (2, 2), true, true, false, &mut slots).loaded);
        assert_eq!(slots, 0);
        assert!(!late.tick_with_slots(next, (2, 2), true, true, false, &mut slots).loaded);
        assert!(!late.pose_reserved && !late.shown_once);
    }

    fn ready_crowd(count: usize) -> (World, Scene, Vec<usize>) {
        let (mut world, mut scene, _, other) = cloud_self();
        let handle = world.main_region.expect("demo region");
        let aurora_net::NetEvent::Appearance(mut look) = crate::demo::classic_events(&world.avatar_lib.shape_params).remove(1) else {
            panic!("demo resident");
        };
        let mut crowd = Vec::new();
        for k in 0..count as u32 {
            let mut obj = crate::build::replace::demo_update(world.objects.get(other).expect("demo resident"));
            obj.local_id = 100_000 + k;
            obj.full_id = crate::demo::crowd_avatar(k);
            look.avatar_id = obj.full_id;
            world.apply(aurora_net::NetEvent::ObjectUpdates {
                handle,
                objects: vec![obj],
            });
            world.apply(aurora_net::NetEvent::Appearance(look.clone()));
            scene.palette_base(look.avatar_id);
            crowd.push(world.objects.index_of_uuid(&look.avatar_id).expect("resident"));
        }
        scene.gpu.resize_with(world.objects.slots.len(), ObjGpu::default);
        for &idx in &crowd {
            world.objects.settle(idx);
            scene.gpu[idx].is_avatar = true;
        }
        (world, scene, crowd)
    }

    #[test]
    fn skipped_poses_do_not_accumulate_or_block_nearby_residents() {
        let batch = first_pose_slots(false);
        let (mut world, mut scene, crowd) = ready_crowd(2 * batch + 1);
        let now = Instant::now();
        let reserved = |scene: &Scene| scene.loading.states.values().filter(|s| s.pose_reserved).count();
        let frame = |scene: &mut Scene, world: &mut World, t| {
            scene.prepare_avatar_loading(world, 1);
            scene.update_poses(world, glam::Vec3::ZERO, t);
            scene.update_loading(world, t);
        };
        frame(&mut scene, &mut world, now);
        frame(&mut scene, &mut world, now + secs(61.0));
        assert_eq!(reserved(&scene), batch);
        scene.drawing_paused = true;
        for i in 1..=4 {
            frame(&mut scene, &mut world, now + secs(61.0 + i as f32 * 0.1));
            assert_eq!(reserved(&scene), 0);
            assert!(crowd.iter().all(|&idx| scene.defers_avatar(idx)));
        }
        scene.drawing_paused = false;
        let (near, far) = crowd.split_last().expect("crowd");
        for &idx in far {
            scene.gpu[idx].center = glam::Vec3::X * (scene.draw_distance + 64.0);
        }
        frame(&mut scene, &mut world, now + secs(62.0));
        assert_eq!(reserved(&scene), 1);
        assert!(scene.defers_avatar(*near));
        frame(&mut scene, &mut world, now + secs(62.1));
        assert!(scene.posed_now.contains(near) && !scene.defers_avatar(*near));
        for &idx in far {
            scene.gpu[idx].center = glam::Vec3::ZERO;
        }
        frame(&mut scene, &mut world, now + secs(62.2));
        assert_eq!(reserved(&scene), batch);
        frame(&mut scene, &mut world, now + secs(62.3));
        assert_eq!(far.iter().filter(|&&idx| !scene.defers_avatar(idx)).count(), batch);
        assert!(scene.posed_now.contains(near), "the budget only limits first poses");
        frame(&mut scene, &mut world, now + secs(62.4));
        assert!(crowd.iter().all(|&idx| !scene.defers_avatar(idx)));
    }

    #[test]
    fn a_crowd_resumes_in_batches_and_newcomers_cannot_starve_the_queue() {
        let batch = first_pose_slots(false);
        assert!(batch > first_pose_slots(true));
        let (mut world, mut scene, crowd) = ready_crowd(2 * batch + 1);
        // Those in the earliest slots will only be ready on the next frame.
        for &idx in &crowd[..batch] {
            scene.gpu[idx].morph_pending = true;
        }
        let now = Instant::now();
        scene.prepare_avatar_loading(&world, 1);
        scene.update_loading(&world, now);
        scene.update_loading(&world, now + secs(61.0));
        assert!(crowd.iter().all(|&idx| scene.defers_avatar(idx)), "the first pose is next frame");
        scene.prepare_avatar_loading(&world, 2);
        for &idx in &crowd[..batch] {
            scene.gpu[idx].morph_pending = false;
        }
        scene.update_poses(&mut world, glam::Vec3::ZERO, now + secs(61.1));
        scene.update_loading(&world, now + secs(61.1));
        assert_eq!(crowd.iter().filter(|&&idx| scene.defers_avatar(idx)).count(), batch + 1);
        scene.prepare_avatar_loading(&world, 2);
        scene.update_poses(&mut world, glam::Vec3::ZERO, now + secs(61.2));
        scene.update_loading(&world, now + secs(61.2));
        assert!(crowd[batch..].iter().all(|&idx| !scene.defers_avatar(idx)));
        assert_eq!(crowd.iter().filter(|&&idx| scene.defers_avatar(idx)).count(), 1);
        scene.prepare_avatar_loading(&world, 1);
        scene.update_poses(&mut world, glam::Vec3::ZERO, now + secs(61.3));
        scene.update_loading(&world, now + secs(61.3));
        assert!(crowd.iter().all(|&idx| !scene.defers_avatar(idx)));
    }

    #[test]
    fn loading_replacements_skip_remote_motions_and_release_after_the_first_pose() {
        let (mut world, mut scene, own, other) = cloud_self();
        let id = crate::demo::DEMO_LOUP;
        // Supply the other resident's appearance and simulate the initial
        // object sync. The cloud demo only completes our own appearance.
        let appearance = crate::demo::classic_events(&world.avatar_lib.shape_params).remove(1);
        world.apply(appearance);
        for i in 0..world.objects.slots.len() {
            world.objects.settle(i);
        }
        let now = Instant::now();
        scene.palette_base(id);
        scene.palette_base(world.agent_id);
        scene.gpu[other].is_avatar = true;
        for mode in [1, 2] {
            scene.prepare_avatar_loading(&world, mode);
            assert!(!scene.defers_avatar(own));
            assert!(scene.loading.blocks(other, false));
            assert_eq!(scene.hides_loading_label(&world, other), mode == 2);
            scene.update_poses(&mut world, glam::Vec3::ZERO, now);
            assert!(!scene.motions.contains_key(&id));
            assert!(!world.avatar_poses.contains_key(&id));
            assert!(world.avatar_poses.contains_key(&world.agent_id));
        }
        scene.update_loading(&world, now);
        scene.update_loading(&world, now + secs(5.1));
        scene.update_loading(&world, now + secs(6.2));
        assert!(
            scene.defers_avatar(other),
            "never show the rest pose at the end of the loading frame"
        );
        scene.prepare_avatar_loading(&world, 1);
        assert!(scene.defers_avatar(other), "pose first, then check the current outfit");
        scene.update_poses(&mut world, glam::Vec3::ZERO, now + secs(6.3));
        assert!(world.avatar_poses.contains_key(&id));
        assert!(scene.motions.contains_key(&id));
        scene.update_loading(&world, now + secs(6.3));
        assert!(!scene.defers_avatar(other), "{:?}", scene.loading.states.get(&id));
        scene.prepare_avatar_loading(&world, 2);
        assert!(!scene.defers_avatar(other), "a resident already shown stays visible");
    }

    #[test]
    fn a_new_attachment_between_pose_reservation_and_sync_keeps_the_outfit_hidden() {
        let (mut world, mut scene, own, other) = cloud_self();
        let id = crate::demo::DEMO_LOUP;
        let appearance = crate::demo::classic_events(&world.avatar_lib.shape_params).remove(1);
        world.apply(appearance);
        for i in 0..world.objects.slots.len() {
            world.objects.settle(i);
        }
        scene.palette_base(id);
        scene.gpu[other].is_avatar = true;
        let now = Instant::now();
        scene.prepare_avatar_loading(&world, 1);
        scene.update_loading(&world, now);
        scene.update_loading(&world, now + secs(61.0));
        assert!(scene.loading.states[&id].pose_reserved);

        let part = add_part(&mut world, own, other, 100_001);
        assert!(world.objects.is_arrival(part));
        scene.prepare_avatar_loading(&world, 1);
        scene.update_poses(&mut world, glam::Vec3::ZERO, now + secs(61.1));
        assert!(scene.posed_now.contains(&other));
        scene.update_loading(&world, now + secs(61.1));
        assert!(scene.defers_avatar(other));
        assert!(scene.loading.skips_pose(&id, other));
        assert!(!scene.loading.states[&id].shown_once);

        scene.gpu.resize_with(world.objects.slots.len(), ObjGpu::default);
        world.objects.settle(part);
        scene.prepare_avatar_loading(&world, 1);
        scene.update_loading(&world, now + secs(61.2));
        assert!(scene.defers_avatar(other));
        assert!(!scene.loading.skips_pose(&id, other));
        scene.prepare_avatar_loading(&world, 1);
        scene.update_poses(&mut world, glam::Vec3::ZERO, now + secs(61.3));
        scene.update_loading(&world, now + secs(61.3));
        assert!(!scene.defers_avatar(other));
    }

    #[test]
    fn a_removed_resident_and_outfit_keep_the_last_presentation_for_derez() {
        for mode in [0, 1, 2] {
            let (mut world, mut scene, own, other) = cloud_self();
            let part = add_part(&mut world, own, other, 100_001);
            scene.prepare_avatar_loading(&world, mode);
            let key = world.objects.get(other).expect("resident").key;
            world.apply(aurora_net::NetEvent::ObjectsKilled {
                handle: key.region,
                local_ids: vec![key.local_id],
            });
            scene.prepare_avatar_loading(&world, 0);
            assert!(!scene.defers_avatar(other));
            assert_eq!(scene.loading.hides_derez(other, None), mode != 0);
            assert_eq!(scene.loading.hides_derez(part, Some(other)), mode != 0);
            assert!(!scene.loading.hides_derez(own, None));
            scene.prepare_avatar_loading(&world, 1);
            assert!(
                !scene.loading.hides_derez(other, None),
                "only retained GPU records use the old slot"
            );
        }
    }

    #[test]
    fn a_hidden_wearer_hides_text_on_the_entire_attachment() {
        let (mut world, mut scene, own, other) = cloud_self();
        let part = add_part(&mut world, own, other, 100_001);
        let child = add_part(&mut world, own, part, 100_002);
        let loose = add_part(&mut world, own, other, 100_003);
        let mut update = crate::build::replace::demo_update(world.objects.get(loose).expect("object"));
        update.parent_id = 0;
        world.objects.upsert(world.main_region.expect("region"), update);
        for mode in [0, 1, 2] {
            scene.prepare_avatar_loading(&world, mode);
            for idx in [other, part, child] {
                assert_eq!(scene.hides_loading_label(&world, idx), mode == 2);
            }
            assert!(!scene.hides_loading_label(&world, loose));
            assert!(!scene.hides_loading_label(&world, worn(&world, own, 1)));
        }
    }

    #[test]
    fn disabling_a_loading_replacement_releases_the_avatar_immediately() {
        let (world, mut scene, _, other) = cloud_self();
        scene.prepare_avatar_loading(&world, 2);
        assert!(scene.loading.blocks(other, false));
        scene.prepare_avatar_loading(&world, 0);
        assert!(!scene.loading.blocks(other, false));
        assert!(!scene.hides_loading_label(&world, other));
    }

    #[test]
    fn a_copy_of_a_loaded_avatar_shows_once_its_parts_are_there() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        s.copy = true;
        assert!(!s.tick(t0, 2, 0, false, true).loaded, "its copies are being built");
        assert!(s.tick(t0 + secs(0.03), 2, 0, true, true).loaded);
    }

    #[test]
    fn a_missing_part_restarts_the_delay() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        assert!(s.tick(t0 + secs(3.0), 0, 0, false, false).still);
        // complete at 3 s: not shown before 6 s
        assert!(!s.tick(t0 + secs(5.9), 0, 0, true, false).loaded);
        // a mesh changes LOD at 5.95 s: the 3 s start again
        assert!(s.tick(t0 + secs(5.95), 0, 0, false, false).still);
        assert!(!s.tick(t0 + secs(8.9), 0, 0, true, false).loaded);
        assert!(s.tick(t0 + secs(9.0), 0, 0, true, false).loaded);
    }

    #[test]
    fn worn_objects_the_simulator_lists_are_waited_for() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        // 3 listed, 1 here: the others are expected, however long ago the
        // last one came (the blind 2 s of before showed half-dressed avatars)
        let t = s.tick(t0, 1, 3, true, false);
        assert!(t.still && t.waiting);
        assert!(s.tick(t0 + secs(10.0), 1, 3, true, false).waiting);
        assert!(s.tick(t0 + secs(10.5), 2, 3, true, false).waiting);
        // the last one comes: nothing more to wait for, 3 s
        let t = s.tick(t0 + secs(12.0), 3, 3, true, false);
        assert!(!t.still && !t.waiting && !t.loaded);
        // (the delay runs from the last frame it was still loading: 10.5 s)
        assert!(!s.tick(t0 + secs(13.4), 3, 3, true, false).loaded);
        let t = s.tick(t0 + secs(13.6), 3, 3, true, false);
        assert!(t.loaded && t.first_show && !t.timed_out);
    }

    #[test]
    fn listed_worn_objects_that_never_come_end_with_the_time_limit() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        assert!(s.tick(t0, 0, 2, true, false).waiting);
        assert!(s.tick(t0 + secs(30.0), 1, 2, true, false).still);
        let t = s.tick(t0 + secs(59.9), 1, 2, true, false);
        assert!(t.still && t.waiting && !t.loaded);
        let t = s.tick(t0 + secs(60.1), 1, 2, true, false);
        assert!(t.loaded && t.first_show && t.timed_out);
    }

    #[test]
    fn worn_objects_that_all_came_once_are_not_counted_again() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        assert!(!s.tick(t0, 3, 3, true, false).waiting);
        // one is taken off before the avatar shows
        let t = s.tick(t0 + secs(1.0), 2, 3, true, false);
        assert!(!t.waiting && !t.still);
    }

    #[test]
    fn another_list_starts_the_count_again() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        assert!(!s.tick(t0, 2, 2, true, false).waiting);
        // a new appearance lists one more
        let t = s.tick(t0 + secs(1.0), 2, 3, true, false);
        assert!(t.waiting && t.still);
        assert!(!s.tick(t0 + secs(2.0), 3, 3, true, false).waiting);
    }

    #[test]
    fn own_avatar_and_unlisted_ones_do_not_wait_for_worn_objects() {
        let t0 = Instant::now();
        // (ours is given no list: `!isSelf()`)
        let mut s = State::new(t0);
        for (i, worn) in [0, 3, 7, 12].into_iter().enumerate() {
            let t = s.tick(t0 + secs(i as f32 * 0.5), worn, 0, true, false);
            assert!(!t.waiting && !t.still);
        }
        // 3 s after it was complete, whatever came since
        assert!(s.tick(t0 + secs(3.1), 12, 0, true, false).loaded);
    }

    #[test]
    fn worn_objects_coming_after_an_avatar_showed_do_not_hide_it() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        assert!(s.tick(t0 + secs(3.1), 2, 2, true, false).loaded);
        // a new outfit: listed and not here yet
        let t = s.tick(t0 + secs(10.0), 2, 5, true, false);
        assert!(t.loaded && !t.waiting && !t.first_show);
    }

    #[test]
    fn time_limit_shows_an_incomplete_avatar_and_says_so() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        let t = s.tick(t0 + secs(59.9), 0, 0, false, false);
        assert!(t.still && !t.loaded && !t.timed_out);
        let t = s.tick(t0 + secs(60.1), 0, 0, false, false);
        assert!(!t.still && t.loaded && t.first_show && t.timed_out);
        // reported once
        let t = s.tick(t0 + secs(60.2), 0, 0, false, false);
        assert!(t.loaded && !t.first_show && !t.timed_out);
    }

    /// Crowds shown without clothes by the limit (issue #1858).
    #[test]
    fn an_undressed_avatar_waits_past_the_limit_while_its_objects_are_asked_for() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        let at = |s: &mut State, t: f32, awaited: bool, worn: usize, complete: bool| {
            let now = t0 + secs(t);
            s.hold(now, awaited, worn, 20);
            s.tick(now, worn, 20, complete, false)
        };
        assert!(at(&mut s, 0.0, true, 0, true).still);
        for t in [59.0, 61.0, 100.0] {
            assert!(!at(&mut s, t, true, 1, true).loaded, "{t} s");
        }
        assert!(!at(&mut s, 100.5, true, 14, true).loaded);
        // three quarters came, being built: shown with the rest
        assert!(!at(&mut s, 101.0, true, 15, false).loaded);
        assert!(!at(&mut s, 110.0, true, 20, false).loaded);
        assert!(!at(&mut s, 111.0, true, 20, true).loaded);
        let t = at(&mut s, 113.5, true, 20, true);
        assert!(t.loaded && t.first_show && !t.timed_out);
        // the rest or the meshes do not come: shown anyway
        let mut s = State::new(t0);
        at(&mut s, 100.0, true, 14, true);
        assert!(!at(&mut s, 114.9, true, 15, false).loaded);
        assert!(at(&mut s, 115.1, true, 15, false).timed_out);
        // given up: shown as it is
        let mut s = State::new(t0);
        at(&mut s, 170.0, true, 0, true);
        assert!(!at(&mut s, 171.0, false, 0, true).loaded);
        assert!(at(&mut s, 185.1, false, 0, true).timed_out);
        // dressed for the most part at the limit, or not awaited: as before
        for (awaited, worn) in [(true, 15), (false, 0)] {
            let mut s = State::new(t0);
            assert!(!at(&mut s, 59.0, awaited, worn, true).loaded);
            assert!(at(&mut s, 60.1, awaited, worn, true).timed_out);
        }
    }

    #[test]
    fn an_avatar_listed_with_nothing_waits_a_moment_for_its_list() {
        let t0 = Instant::now();
        let at = |s: &mut State, t: f32, worn: usize, announced: usize| s.tick(t0 + secs(t), worn, announced, true, true);
        let empty = || {
            let mut s = State::new(t0);
            s.unlisted = Some(t0);
            s
        };
        // the real list comes: its objects are waited for
        let mut s = empty();
        assert!(!at(&mut s, 2.0, 0, 0).loaded);
        assert!(at(&mut s, 4.0, 0, 12).waiting);
        assert!(!at(&mut s, 12.0, 11, 12).loaded);
        // it wears nothing: shown
        let mut s = empty();
        assert!(!at(&mut s, 4.9, 0, 0).loaded);
        assert!(at(&mut s, 6.0, 0, 0).loaded);
        // something came, listed or not: as before
        let mut s = empty();
        assert!(at(&mut s, 1.1, 1, 0).loaded);
        let mut s = State::new(t0);
        assert!(at(&mut s, 1.1, 0, 0).loaded, "ours");
    }

    #[test]
    fn once_shown_an_avatar_uses_the_short_delay() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        assert!(s.tick(t0 + secs(3.1), 0, 0, true, false).loaded);
        // a new bake to download at 10 s: loading again, 1 s after it is there
        let t = s.tick(t0 + secs(10.0), 0, 0, false, false);
        assert!(t.still && !t.loaded && !t.first_show);
        assert!(!s.tick(t0 + secs(10.9), 0, 0, true, false).loaded);
        let t = s.tick(t0 + secs(11.1), 0, 0, true, false);
        assert!(t.loaded && !t.first_show && !t.timed_out);
    }

    /// The demo region with our avatar dressed by AURORA_DEMO_CLOUD=self.
    fn cloud_self() -> (World, Scene, usize, usize) {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        world.agent_id = crate::demo::DEMO_AGENT;
        for ev in crate::demo::events()
            .into_iter()
            .chain(crate::demo::cloud_self_events(&lib.shape_params))
        {
            world.apply(ev);
        }
        let mut scene = Scene::new(std::path::PathBuf::new(), lib);
        scene.gpu.resize_with(world.objects.slots.len(), ObjGpu::default);
        let own = world.objects.index_of_uuid(&world.agent_id).expect("demo agent");
        let loup = world.objects.index_of_uuid(&crate::demo::DEMO_LOUP).expect("other demo avatar");
        (world, scene, own, loup)
    }

    fn add_part(world: &mut World, own: usize, parent: usize, local_id: u32) -> usize {
        let mut part = crate::build::replace::demo_update(world.objects.get(worn(world, own, 1)).expect("worn prim"));
        let key = world.objects.get(parent).expect("parent").key;
        part.parent_id = key.local_id;
        part.local_id = local_id;
        part.full_id = Uuid::from_u128(local_id.into());
        world.objects.upsert(key.region, part)
    }

    /// Index of the prim our avatar wears on the given attachment point.
    fn worn(world: &World, own: usize, point: u8) -> usize {
        let key = world.objects.get(own).expect("avatar").key;
        *world
            .objects
            .children_of(&key)
            .iter()
            .find(|i| world.objects.get(**i).is_some_and(|o| o.attachment_point() == point))
            .expect("worn object")
    }

    #[test]
    fn avatar_with_an_invisible_head_bake_has_an_appearance() {
        let (world, scene, own, loup) = cloud_self();
        assert_eq!(world.bake_texture(own, 8), Some(avatar::IMG_INVISIBLE));
        let mut hurry = Vec::new();
        let (done, total, missing) = scene.avatar_load_parts(&world, own, Some(&mut hurry));
        assert!(missing.is_empty(), "nothing to wait for: {missing:?}");
        assert_eq!(done, total);
        // an avatar the simulator has no bakes for yet (default avatar
        // texture everywhere) still waits for its appearance
        let mut unbaked = aurora_prim::te::TextureEntry::default();
        for f in &mut unbaked.faces {
            f.texture = avatar::IMG_DEFAULT_AVATAR;
        }
        let mut world = world;
        world.apply(aurora_net::NetEvent::Appearance(aurora_net::AvatarAppearance {
            avatar_id: crate::demo::DEMO_LOUP,
            texture_entry: Some(Arc::new(unbaked)),
            visual_params: world.avatar_lib.shape_params.values_with(&[]),
            cof_version: 1,
            appearance_version: 1,
            hover_height: 0.0,
            attachments: Vec::new(),
        }));
        let (_, _, missing) = scene.avatar_load_parts(&world, loup, Some(&mut hurry));
        assert_eq!(missing, [Missing::Appearance; 3]);
    }

    #[test]
    fn own_avatar_is_not_a_cloud_again_after_a_teleport() {
        let (mut world, mut scene, _, _) = cloud_self();
        let own = world.agent_id;
        let t0 = Instant::now();
        scene.update_loading(&world, t0);
        assert!(scene.loading_avatars().contains_key(&own), "first appearance: a cloud");
        scene.update_loading(&world, t0 + secs(5.1));
        assert!(scene.loading_avatars().is_empty(), "{:?}", scene.loading_avatars());
        // the region left goes with its objects, ours included
        let handle = world.main_region.expect("demo region");
        world.apply(aurora_net::NetEvent::RegionRemoved { handle });
        assert!(world.objects.index_of_uuid(&own).is_none());
        scene.update_loading(&world, t0 + secs(20.0));
        // the destination sends everyone as new objects
        for ev in crate::demo::events()
            .into_iter()
            .chain(crate::demo::cloud_self_events(&world.avatar_lib.shape_params))
        {
            world.apply(ev);
        }
        scene.gpu.resize_with(world.objects.slots.len(), ObjGpu::default);
        scene.update_loading(&world, t0 + secs(23.0));
        let clouds = scene.loading_avatars();
        assert!(!clouds.contains_key(&own), "shown as it arrives");
        // the others are first appearances there, as in Firestorm
        assert!(clouds.contains_key(&crate::demo::DEMO_LOUP));
        // logged out: nothing is remembered for the next session
        world.reset();
        scene.update_loading(&world, t0 + secs(30.0));
        assert!(scene.loading.states.is_empty());
    }

    #[test]
    fn an_avatar_put_back_after_being_hidden_is_not_a_first_appearance() {
        let (mut world, mut scene, _, _) = cloud_self();
        let loup = crate::demo::DEMO_LOUP;
        let t0 = Instant::now();
        scene.update_loading(&world, t0);
        scene.update_loading(&world, t0 + secs(5.1));
        assert!(!scene.loading_avatars().contains_key(&loup), "shown");
        // Show Friends Only takes it out, then puts it back at once
        world.set_friends_only(true);
        assert!(world.objects.index_of_uuid(&loup).is_none());
        scene.update_loading(&world, t0 + secs(6.0));
        world.set_friends_only(false);
        scene.gpu.resize_with(world.objects.slots.len(), ObjGpu::default);
        scene.update_loading(&world, t0 + secs(6.1));
        assert!(!scene.loading_avatars().contains_key(&loup), "no cloud, no grid");
        // a derender entry works the same way (main's path)
        let entry = crate::world::derender::Entry {
            name: String::new(),
            region: String::new(),
            kind: crate::world::derender::Kind::Resident,
            date: 0,
            permanent: false,
        };
        world.derender(loup, entry);
        scene.update_loading(&world, t0 + secs(7.0));
        world.underender(&[loup]);
        scene.gpu.resize_with(world.objects.slots.len(), ObjGpu::default);
        scene.update_loading(&world, t0 + secs(7.1));
        assert!(!scene.loading_avatars().contains_key(&loup));
    }

    #[test]
    fn an_avatar_killed_while_hidden_is_a_first_appearance_when_sent_again() {
        let (mut world, mut scene, _, _) = cloud_self();
        let loup = crate::demo::DEMO_LOUP;
        let handle = world.main_region.expect("region");
        let idx = world.objects.index_of_uuid(&loup).expect("wolf");
        let sent = crate::build::replace::demo_update(world.objects.get(idx).expect("wolf"));
        let t0 = Instant::now();
        scene.update_loading(&world, t0);
        scene.update_loading(&world, t0 + secs(5.1));
        world.set_friends_only(true);
        scene.update_loading(&world, t0 + secs(6.0));
        assert!(scene.loading.states.contains_key(&loup), "remembered while it is away");
        // the simulator kills it: a departure, nothing is kept
        world.apply(aurora_net::NetEvent::ObjectsKilled {
            handle,
            local_ids: vec![sent.local_id],
        });
        scene.update_loading(&world, t0 + secs(7.0));
        assert!(!scene.loading.states.contains_key(&loup));
        // sent again while filtered, then switched off
        world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![sent],
        });
        world.set_friends_only(false);
        scene.gpu.resize_with(world.objects.slots.len(), ObjGpu::default);
        scene.update_loading(&world, t0 + secs(8.0));
        assert!(scene.loading_avatars().contains_key(&loup), "a first appearance again");
    }

    #[test]
    fn a_shown_avatar_is_not_a_cloud_again_when_a_part_goes_missing() {
        let (world, mut scene, own, _) = cloud_self();
        let id = world.agent_id;
        let t0 = Instant::now();
        scene.update_loading(&world, t0);
        scene.update_loading(&world, t0 + secs(5.1));
        assert!(!scene.loading_avatars().contains_key(&id));
        // what it wears changes LOD: its geometry is pending again
        let key = GeomKey::Mesh {
            id: crate::demo::CLOUD_MESH,
            lod: 3,
            alt: 0,
        };
        scene.gpu[worn(&world, own, 1)].wanted_geom = Some(key);
        scene.geom_insert(key, GeomState::Pending);
        assert!(!scene.avatar_complete(&world, own));
        scene.update_loading(&world, t0 + secs(6.0));
        assert!(!scene.loading_avatars().contains_key(&id));
        assert!(!scene.loading.indices.contains(&own));
    }

    #[test]
    fn own_look_waits_for_worn_face_textures() {
        let (world, mut scene, own, _) = cloud_self();
        scene
            .gpu
            .get_mut(own)
            .expect("own gpu")
            .faces
            .push(crate::scene::tests::test_face(crate::scene::Pass::Opaque, false));
        assert!(scene.own_look_complete(&world), "nothing worn textured yet");
        let mesh = worn(&world, own, 1);
        let pending = Uuid::from_u128(0x6504);
        scene.textures.test_used(pending, 1, None);
        let face = crate::scene::FaceDraw {
            tex_id: pending,
            ..crate::scene::tests::test_face(crate::scene::Pass::Opaque, false)
        };
        scene.gpu[mesh].faces.push(face);
        assert!(scene.avatar_complete(&world, own), "geometry is built; only the texture is missing");
        assert!(!scene.own_look_complete(&world), "base texture still downloading");
        scene.textures.test_used(pending, 1, Some(0));
        assert!(scene.own_look_complete(&world), "first pixels are there");
        // a texture the server does not have never blocks the photo
        let gone = Uuid::from_u128(0x6505);
        scene.textures.test_missing(gone);
        scene.gpu[mesh].faces.push(crate::scene::FaceDraw { tex_id: gone, ..face });
        assert!(scene.own_look_complete(&world), "unavailable, as settled");
        // a pending PBR material draws a default with no base texture, which
        // is settled; it must wait for the material itself (#6504)
        let last = scene.gpu[mesh].faces.len() - 1;
        scene.gpu[mesh].faces[last].waiting_pbr = true;
        assert!(!scene.own_look_complete(&world), "the material is still pending");
        scene.gpu[mesh].faces[last].waiting_pbr = false;
        assert!(scene.own_look_complete(&world), "the material is there");
        // a face that is never drawn (Hidden) is not waited for: its texture
        // is never requested once the avatar has shown, and a pending PBR
        // material on it must not hold the batch either
        let hidden_tex = Uuid::from_u128(0x6506);
        scene.textures.test_used(hidden_tex, 1, None);
        let hidden = crate::scene::FaceDraw {
            tex_id: hidden_tex,
            waiting_pbr: true,
            ..crate::scene::tests::test_face(crate::scene::Pass::Hidden, false)
        };
        scene.gpu[mesh].faces.push(hidden);
        assert!(scene.own_look_complete(&world), "a Hidden face holds nothing");
    }

    #[test]
    fn an_awaited_avatar_stays_a_cloud_past_the_limit() {
        let (mut world, mut scene, _, _) = cloud_self();
        let loup = crate::demo::DEMO_LOUP;
        let Some(aurora_net::NetEvent::Appearance(mut look)) =
            crate::demo::classic_events(&world.avatar_lib.shape_params).into_iter().nth(1)
        else {
            panic!("the wolf's appearance");
        };
        look.attachments = (0..20).map(|n| (Uuid::from_u128(0xA77A + n), 5)).collect();
        assert_eq!(look.avatar_id, loup);
        world.apply(aurora_net::NetEvent::Appearance(look));
        let t0 = Instant::now();
        scene.set_awaited([loup].into());
        for t in [0.0, 30.0, 61.0, 120.0] {
            scene.update_loading(&world, t0 + secs(t));
            assert!(scene.loading_avatars().contains_key(&loup), "{t} s");
        }
        scene.set_awaited(Default::default());
        scene.update_loading(&world, t0 + secs(140.0));
        assert!(!scene.loading_avatars().contains_key(&loup), "given up");
    }

    #[test]
    fn unavailable_worn_mesh_is_not_waited_for() {
        let (world, mut scene, own, _) = cloud_self();
        let mesh = worn(&world, own, 1);
        let key = GeomKey::Mesh {
            id: crate::demo::CLOUD_MESH,
            lod: 3,
            alt: 0,
        };
        scene.gpu[mesh].wanted_geom = Some(key);
        scene.geom_insert(key, GeomState::Pending);
        let mut hurry = Vec::new();
        // being downloaded: waited for
        let (_, _, missing) = scene.avatar_load_parts(&world, own, Some(&mut hurry));
        assert_eq!(missing, [Missing::Geometry(mesh)]);
        assert!(scene.describe_missing(&world, &missing).contains("mesh"));
        // the asset server does not have it (404): not expected any more
        scene.meshes.insert_demo_unavailable(crate::demo::CLOUD_MESH);
        let (done, total, missing) = scene.avatar_load_parts(&world, own, Some(&mut hurry));
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(done, total);
    }

    #[test]
    fn a_deferred_outfit_waits_for_the_first_sync_and_visible_base_only() {
        let (mut world, mut scene, own, _) = cloud_self();
        let mesh = worn(&world, own, 1);
        let check = |scene: &Scene, world: &World| {
            let mut bar = Bar {
                wait_for_assets: true,
                ..Bar::default()
            };
            let mut hurry = Vec::new();
            let (_, _, missing) = scene.avatar_walk(world, own, Some(&mut hurry), Some(&mut bar));
            let (_, shown, total) = bar.progress(scene, 0);
            let hurry: Vec<Uuid> = hurry.into_iter().map(|(id, _)| id).collect();
            (missing.contains(&Missing::Geometry(mesh)), total - shown, hurry)
        };
        assert!(check(&scene, &world).0);
        world.objects.settle(mesh);
        let mut face = crate::scene::tests::test_face(crate::scene::Pass::Opaque, false);
        face.pbr_alpha = Some(0);
        scene.gpu[mesh].faces.push(face);
        scene.gpu[mesh].faces[0].waiting_pbr = true;
        assert_eq!(check(&scene, &world), (false, 1, vec![]), "the base and alpha are still unknown");
        scene.gpu[mesh].faces[0].pass = crate::scene::Pass::Hidden;
        assert_eq!(check(&scene, &world), (false, 0, vec![]));
        scene.gpu[mesh].faces.push(face);
        assert_eq!(check(&scene, &world), (false, 0, vec![]), "only the hidden face still waits");
        scene.gpu[mesh].faces.pop();
        let base = Uuid::from_u128(0x4411);
        let detail = Uuid::from_u128(0x4412);
        scene.textures.test_used(base, 1, None);
        scene.textures.test_used(detail, 1, None);
        scene.gpu[mesh].faces[0].tex_id = detail;
        face.tex_id = base;
        face.aux_tex = [detail; 3];
        face.te_alpha = 0.0; // ignored by an opaque glTF material
        scene.gpu[mesh].faces.push(face);
        assert_eq!(check(&scene, &world), (false, 1, vec![base]));
        scene.textures.test_used(base, 1, Some(3));
        assert_eq!(check(&scene, &world), (false, 0, vec![]), "the first pixels suffice");
        scene.gpu[mesh].faces[1].pbr_alpha = None;
        assert_eq!(check(&scene, &world), (false, 0, vec![]), "legacy specular maps can also follow");
    }

    #[test]
    fn a_deferred_outfit_can_show_with_a_bound_level_of_the_same_mesh() {
        let (mut world, mut scene, own, _) = cloud_self();
        let mesh = worn(&world, own, 1);
        world.objects.settle(mesh);
        let pending = |scene: &Scene| {
            let mut bar = Bar {
                wait_for_assets: true,
                ..Bar::default()
            };
            scene
                .avatar_walk(&world, own, None, Some(&mut bar))
                .2
                .contains(&Missing::Geometry(mesh))
        };
        let key = |id, lod, alt| GeomKey::Mesh { id, lod, alt };
        let id = crate::demo::CLOUD_MESH;
        scene.gpu[mesh].wanted_geom = Some(key(id, 3, 0));
        scene.gpu[mesh].owner_avatar = Some(own);
        assert!(pending(&scene));
        scene.gpu[mesh].geom = Some(key(id, 2, 0));
        assert!(pending(&scene), "no draw records");
        scene.gpu[mesh]
            .faces
            .push(crate::scene::tests::test_face(crate::scene::Pass::Opaque, false));
        assert!(!pending(&scene));
        assert!(
            scene.avatar_load_parts(&world, own, None).2.contains(&Missing::Geometry(mesh)),
            "progressive unchanged"
        );
        scene.gpu[mesh].geom = Some(key(id, 3, 1));
        assert!(!pending(&scene), "another variant is also drawable");
        scene.gpu[mesh].owner_avatar = None;
        assert!(pending(&scene));
        scene.gpu[mesh].owner_avatar = Some(own);
        scene.gpu[mesh].geom = Some(key(Uuid::from_u128(0x4413), 2, 0));
        assert!(pending(&scene), "stale geometry from another outfit");
    }

    #[test]
    fn scenery_first_sizes_only_deferred_unfocused_outfits_to_the_view() {
        let (_, mut scene, own, other) = cloud_self();
        let normal = (HURRY_PX, HURRY_PX);
        let distant = (2.0 * FIRST_OUTFIT_PX, FIRST_OUTFIT_PX);
        assert_eq!(scene.wait_px(other, true), normal);
        scene.textures.set_scene_priority(true);
        assert_eq!(scene.wait_px(own, false), normal);
        assert_eq!(scene.wait_px(other, false), normal);
        assert_eq!(scene.wait_px(other, true), distant);
        scene.impostors.focus = Some(other);
        assert_eq!(scene.wait_px(other, true), normal);
        scene.impostors.focus = None;
        scene.last_cull = Some(crate::scene::CullView::new(glam::Mat4::IDENTITY, glam::Vec3::ZERO, 900.0, 1.0));
        scene.gpu[other].center = glam::Vec3::Z;
        let near = scene.wait_px(other, false);
        assert!(near.1 > HURRY_PX);
        assert_eq!(scene.wait_px(other, true), near);
        scene.gpu[other].center = glam::Vec3::Z * 5.0;
        assert_eq!(scene.wait_px(other, true), distant, "outside the frustum");
        scene.gpu[other].center = -glam::Vec3::Z * 30.0;
        let (bake, outfit) = scene.wait_px(other, true);
        assert!(outfit > FIRST_OUTFIT_PX && outfit < HURRY_PX);
        assert_eq!(bake, 2.0 * outfit);
    }

    #[test]
    fn repeated_maps_share_the_progress_bar_and_keep_their_priorities() {
        let (world, mut scene, own, _) = cloud_self();
        let mesh = worn(&world, own, 1);
        let pending = Uuid::from_u128(0x4433);
        let shown = Uuid::from_u128(0x5522);
        let gone = Uuid::from_u128(0x6611);
        scene.textures.test_used(pending, 2, None);
        scene.textures.test_used(shown, 2, Some(0));
        scene.textures.test_missing(gone);
        let face = crate::scene::tests::test_face(crate::scene::Pass::Opaque, false);
        for tex_id in [pending, shown, Uuid::nil(), gone, pending, shown] {
            scene.gpu[mesh].faces.push(crate::scene::FaceDraw { tex_id, ..face });
        }
        let mut hurry = Vec::new();
        let mut bar = Bar::default();
        let parts = scene.avatar_walk(&world, own, Some(&mut hurry), Some(&mut bar));
        let mut expected = Vec::new();
        assert_eq!(parts, scene.avatar_load_parts(&world, own, Some(&mut expected)));
        let ids = |listed: &[(Uuid, f32)]| listed.iter().map(|&(id, _)| id).collect::<Vec<_>>();
        assert_eq!(ids(&expected), [pending, gone, pending]);
        assert_eq!(ids(&hurry), [pending, gone]);
        let (_, settled, total) = bar.progress(&scene, 0);
        assert_eq!((settled, total), (2, 3));
    }

    #[test]
    fn what_a_loading_avatar_wears_is_ranked_as_the_avatar_and_sized_as_it_will_show() {
        let (world, mut scene, own, _) = cloud_self();
        let mesh = worn(&world, own, 1);
        let shoe = Uuid::from_u128(0x4477);
        let face = crate::scene::FaceDraw {
            tex_id: shoe,
            ..crate::scene::tests::test_face(crate::scene::Pass::Opaque, false)
        };
        // the same map on two faces: four times over on the first
        scene.gpu[mesh].faces = vec![crate::scene::FaceDraw { repeats: 4.0, ..face }, face];
        // (one instant for all: some seconds later the avatar shows)
        let now = Instant::now();
        let sizes = |scene: &mut Scene| {
            scene.textures.test_used(shoe, 1, None);
            scene.update_loading(&world, now);
            scene.textures.test_pixels(&shoe)
        };
        assert_eq!(sizes(&mut scene), (HURRY_PX, HURRY_PX), "nothing tells its size yet");
        let lens = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, 0.1);
        let look = glam::camera::rh::view::look_at_mat4(glam::Vec3::ZERO, -glam::Vec3::Z, glam::Vec3::Y);
        let view = crate::scene::CullView::new(lens * look, glam::Vec3::ZERO, 900.0, 1.0);
        scene.last_cull = Some(view);
        for idx in [own, mesh] {
            scene.gpu[idx].center = -glam::Vec3::Z * 20.0;
        }
        scene.gpu[mesh].radius = 0.2;
        let (level, rank) = sizes(&mut scene);
        assert_eq!(rank, HURRY_PX);
        // (as `build_lists` sizes the textures of what is drawn)
        assert_eq!(level, texture_importance::texture_pixels(&view, scene.gpu[mesh].center, 0.2, true));
        assert!((8.0..100.0).contains(&level), "{level}");
        // no finer than the avatar's rank, until it shows
        scene.gpu[mesh].center = -glam::Vec3::Z * 0.5;
        assert_eq!(sizes(&mut scene), (HURRY_PX, HURRY_PX));
    }

    #[test]
    fn what_is_there_already_says_its_size_from_time_to_time_until_the_avatar_shows() {
        let (world, mut scene, own, _) = cloud_self();
        let mesh = worn(&world, own, 1);
        let shoe = Uuid::from_u128(0x4477);
        scene.textures.test_used(shoe, 1, Some(4));
        scene.gpu[mesh].faces = vec![crate::scene::FaceDraw {
            tex_id: shoe,
            ..crate::scene::tests::test_face(crate::scene::Pass::Opaque, false)
        }];
        // (one instant for all: a second later the avatar shows)
        let now = Instant::now();
        let told = (0..60)
            .filter(|&frame| {
                scene.frame = frame;
                scene.textures.test_used(shoe, 1, Some(4));
                scene.update_loading(&world, now);
                scene.textures.test_pixels(&shoe).0 > 0.0
            })
            .count();
        assert_eq!(told, 2);
    }

    #[test]
    fn a_missing_sculpt_map_releases_the_avatar_before_its_placeholder_is_built() {
        let (world, mut scene, own, _) = cloud_self();
        let mesh = worn(&world, own, 1);
        let map = Uuid::from_u128(0x4466);
        scene.textures.test_missing(map);
        scene.gpu[mesh].wanted_geom = Some(GeomKey::Sculpt { hash: 123, lod: 2 });
        scene.gpu[mesh].sculpt_wait = Some(map);
        let progress = |scene: &Scene| {
            let mut bar = Bar::default();
            let (done, total, missing) = scene.avatar_walk(&world, own, None, Some(&mut bar));
            assert!(missing.is_empty());
            assert_eq!(done, total);
            bar.progress(scene, 0).0
        };
        assert!(progress(&scene) < 1.0);
        // (its rest alone, whatever the card shows of it)
        scene.textures.test_used(map, 1, Some(3));
        assert!(scene.textures.demo_missing(&map));
        assert!(progress(&scene) < 1.0);
        scene.gpu[mesh].geom = Some(GeomKey::SculptPlaceholder {
            hash: 123,
            lod: 2,
            part: 0,
        });
        assert_eq!(progress(&scene), 1.0);
    }

    #[test]
    fn the_bar_is_counted_in_the_same_walk_as_the_parts() {
        let (world, mut scene, own, _) = cloud_self();
        let mesh = worn(&world, own, 1);
        let key = GeomKey::Mesh {
            id: crate::demo::CLOUD_MESH,
            lod: 3,
            alt: 0,
        };
        let walk = |scene: &Scene, announced: usize| {
            let mut bar = Bar::default();
            let parts = scene.avatar_walk(&world, own, None, Some(&mut bar));
            // the bar changes nothing of what the parts say
            assert_eq!(parts, scene.avatar_load_parts(&world, own, None));
            let worn = bar.worn;
            (parts, bar.progress(scene, announced).0, worn)
        };
        let ((done, total, missing), complete, worn) = walk(&scene, 0);
        assert!(missing.is_empty() && done == total, "{missing:?}");
        assert!(worn > 0);
        // a worn mesh being downloaded holds the bar back
        scene.gpu[mesh].wanted_geom = Some(key);
        scene.geom_insert(key, GeomState::Pending);
        let ((_, _, missing), waiting, _) = walk(&scene, 0);
        assert_eq!(missing, [Missing::Geometry(mesh)]);
        assert!(waiting < complete, "{waiting} < {complete}");
        // and so does a worn object the simulator lists that has not come
        assert!(walk(&scene, worn + 1).1 < waiting);
        assert_eq!(walk(&scene, worn).1, waiting);
        // the asset server does not have it: counted as there
        scene.meshes.insert_demo_unavailable(crate::demo::CLOUD_MESH);
        let ((_, _, missing), given_up, _) = walk(&scene, 0);
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(given_up, complete);
    }

    #[test]
    fn a_generated_level_made_later_is_not_waited_for() {
        let (world, mut scene, own, _) = cloud_self();
        let mesh = worn(&world, own, 1);
        let level = |alt| GeomKey::Mesh {
            id: crate::demo::CLOUD_MESH,
            lod: 3,
            alt,
        };
        // the lighter version of its high level is held back while the
        // scene loads, and nothing of the level is drawn yet: waited for
        let before = scene.gpu[mesh].geom;
        scene.gpu[mesh].wanted_geom = Some(level(2));
        scene.gpu[mesh].stand_in = Some(level(0));
        let mut hurry = Vec::new();
        let (_, _, missing) = scene.avatar_load_parts(&world, own, Some(&mut hurry));
        assert_eq!(missing, [Missing::Geometry(mesh)]);
        assert!(scene.describe_missing(&world, &missing).contains("meanwhile LOD 3 variant 0"));
        // the level as uploaded is drawn meanwhile: the avatar shows with
        // it, as with the setting off
        scene.gpu[mesh].geom = Some(level(0));
        let (done, total, missing) = scene.avatar_load_parts(&world, own, Some(&mut hurry));
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(done, total);
        // another level drawn is not the one it stands in with
        scene.gpu[mesh].geom = Some(GeomKey::Mesh {
            id: crate::demo::CLOUD_MESH,
            lod: 2,
            alt: 0,
        });
        let (_, _, missing) = scene.avatar_load_parts(&world, own, Some(&mut hurry));
        assert_eq!(missing, [Missing::Geometry(mesh)]);
        scene.gpu[mesh].geom = before;
    }

    #[test]
    fn worn_mesh_that_cannot_be_built_is_not_waited_for() {
        let (world, mut scene, own, _) = cloud_self();
        let mesh = worn(&world, own, 1);
        // the asset arrived, this LOD could not be decoded
        let key = GeomKey::Mesh {
            id: Uuid::from_u128(0x77),
            lod: 2,
            alt: 0,
        };
        scene.gpu[mesh].wanted_geom = Some(key);
        scene.geom_insert(key, GeomState::Failed);
        let mut hurry = Vec::new();
        let (done, total, missing) = scene.avatar_load_parts(&world, own, Some(&mut hurry));
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(done, total);
    }
}
