// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llcommon/indra_constants.h, newview/llagent.cpp, newview/llagent.h,
//   newview/llagentwearables.cpp, newview/llagentwearables.h,
//   newview/llappearancemgr.cpp, newview/llappearancemgr.h,
//   llimage/llimagej2c.cpp, llimage/llimagej2c.h,
//   newview/llviewermessage.cpp, newview/llviewertexlayer.cpp,
//   newview/llvoavatarself.cpp, newview/llvoavatarself.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, legacy baking kept for
//     OpenSim), Beq Janus (FS:Beq, bakes on mesh on OpenSim) and Ubit
//     Umarov (patch provided, bakes on mesh only with a universal)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Our own bakes, where the region does not bake (OpenSim: no
//! `UpdateAvatarAppearance`, but `UploadBakedTexture`). As the Legacy
//! Viewer does without central baking (LLVOAvatarSelf,
//! LLViewerTexLayerSetBuffer, LLAgent::sendAgentSetAppearance; llvoavatarself.cpp,
//! llviewertexlayer.cpp, llagent.cpp, originally LGPL 2.1): what is worn is
//! composed into every bake (`wearable_editor::bake`, the self preview's
//! compositor), each bake is encoded and uploaded, then the appearance goes
//! out with them, the visual parameters and the avatar's size.
//!
//! The frame thread only watches the Current Outfit folder, asks for the
//! wearables and their textures, and hands the work over: composing and
//! encoding run on the scene's workers. A change of what is worn starts
//! again, after a moment for a burst of changes to settle.
//!
//! Before baking, the region is asked for the bakes it keeps for what is
//! worn (AgentCachedTexture, LLAgentWearables::queryWearableCache and
//! LLAgent::processAgentCachedTextureResponse): OpenSim keeps each face's
//! cache key with the appearance, across logins, so a login in the same
//! outfit, or a change of one layer, only composes and uploads what the
//! region lacks.
//!
//! An arrival — a finished teleport — starts a round even for an idle outfit:
//! the bakes we sent stand for the grid we left, not for this one. Firestorm
//! re-sends the appearance on the same event (process_agent_movement_complete,
//! llviewermessage.cpp — "set the appearance on teleport since the new sim does
//! not know what you look like") and keeps its own legacy bakes for grids
//! without central baking. The grid's name — read once the region's
//! SimulatorFeatures have answered — chooses between the two: a region on the
//! grid we sent on is asked what it keeps and reuses it, which it really holds;
//! a region arrived at on another grid, or one that never names itself, is not
//! trusted with that claim — its record of our bakes may be stale, the assets
//! gone or white — so every bake is composed and uploaded fresh, as a rebake
//! does. A walked crossing ends no teleport and starts no round: the
//! simulator's child agent carries our appearance and bake UUIDs to the region
//! arrived at, which re-sends them to its neighbours.

use crate::scene::Scene;
use crate::scene::avatar::{IMG_DEFAULT_AVATAR, IMG_INVISIBLE};
use crate::wearable_editor::bake;
use crate::world::World;
use aurora_assets::wearable::Wearable;
use aurora_net::NetCommand;
use aurora_net::local_bakes::{AVATAR_FACES, Appearance, BAKES, Destination, Dispatch, Round, UNIVERSAL, cache_id};
use aurora_render::Renderer;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// A burst of outfit changes (a whole outfit worn) gives one bake.
const SETTLE: Duration = Duration::from_secs(1);
/// Wearable assets asked for at once.
const ASKED_AT_ONCE: usize = 4;
/// Aurora bounds worker failures separately from upload failures. Both use
/// the existing upload backoff (4, 8, 16 seconds), like Firestorm's growing
/// delay for final uploads in LLViewerTexLayerSetBuffer::isReadyToUpload.
const RETRIES: u32 = 3;
/// On every attempt, allow time for a slow texture fetch (up to 60 s per
/// request) and a subsequent fetch. Only check again once a second.
const SOURCE_WAIT: Duration = Duration::from_secs(120);
const SOURCE_POLL: Duration = Duration::from_secs(1);
/// A bake may be the last user of a missing texture. Give the streamer
/// another chance to fetch or decode it after 30, 60 and 120 seconds.
const SOURCE_PAUSE: Duration = Duration::from_secs(30);
/// Reads of a worn wearable before the bake goes without it.
const WEARABLE_TRIES: u32 = 3;
/// Least time between two rebakes the region or the outfit sync asks for.
const REBAKE_COOLDOWN: Duration = Duration::from_secs(30);
/// How long the region may take to say which bakes it keeps, before
/// everything is baked anyway.
const QUERY_WAIT: Duration = Duration::from_secs(5);
/// Wearable types, as `bake.rs` numbers them.
const SKIRT: u8 = 12;

enum Failure {
    Composition,
    Upload,
}

enum Reply {
    /// One bake: encoded, or invisible (nothing of it shows).
    Bake {
        te: usize,
        j2c: Option<Vec<u8>>,
    },
    /// All bakes sent; the visual parameters and the avatar's size.
    Done {
        params: Vec<u8>,
        height: f32,
    },
    Failed(String),
}

#[derive(Default)]
pub struct LocalBakes {
    assets: HashMap<(Uuid, Uuid), Wearable>,
    requested: HashSet<(Uuid, Uuid)>,
    /// Failed reads of a worn wearable: past [`WEARABLE_TRIES`] it is left
    /// out of the bake, as the self preview leaves a mismatched one.
    failed: HashMap<(Uuid, Uuid), u32>,
    /// What is worn, (item, asset), in the folder's layer order.
    inputs: Vec<(Uuid, Uuid)>,
    /// The worn wearables' (type, asset), for the cache keys.
    worn_kinds: Vec<(u8, Uuid)>,
    generation: Arc<AtomicU64>,
    /// Earliest start or next source check. None while running or idle.
    dirty: Option<Instant>,
    /// Fixed on the first unready source after settling or retry backoff.
    source_deadline: Option<Instant>,
    /// Once the wait expires, release the textures. A matching notification
    /// can wake the round even after its last scheduled reacquisition.
    source_watch: Option<Arc<crate::scene::textures::BakeWatch>>,
    reacquire_at: Option<Instant>,
    reacquisitions: u32,
    job: Option<crossbeam_channel::Receiver<Reply>>,
    /// Textures the job reads, held while it may.
    wanted: HashSet<Uuid>,
    held: HashSet<Uuid>,
    /// Uploads in flight: request -> bake face.
    uploads: HashMap<Uuid, usize>,
    /// Circuit advertised by the session, even before its seed replies.
    current: Option<Destination>,
    /// The round now running, for the destination the session advertises.
    destination: Option<Round>,
    /// The network thread confirms dispatch to the intended circuit.
    dispatched: Option<crossbeam_channel::Receiver<Dispatch>>,
    /// Faces already available for this outfit here (cached, uploaded or invisible).
    baked: HashMap<usize, Uuid>,
    /// Faces the job will send, and the parameters once it is done.
    expected: HashSet<usize>,
    finished: Option<(Vec<u8>, f32)>,
    compose_retries: u32,
    upload_retries: u32,
    /// Only the first failed upload of an attempt consumes a retry.
    upload_failed: bool,
    /// Bakes sent, for our own avatar to show (`take_sent`).
    sent: Option<HashMap<usize, Uuid>>,
    /// The last rebake asked for, and whether bakes went out since: a region
    /// that keeps asking gets one rebake per bake sent, 30 s apart at most.
    last_rebake: Option<Instant>,
    rebake_pending: bool,
    /// The outfit last sent: a server bake asked for it is not redone.
    sent_inputs: Option<Vec<(Uuid, Uuid)>>,
    /// Whether the region was asked for this outfit's bakes and the question
    /// still open (its serial and when it went).
    queried: bool,
    query: Option<(i32, Instant)>,
    serial: i32,
    /// Teleports the session has finished when we last looked: an advance is
    /// an arrival, and an arrival starts a round even for an idle outfit.
    teleports: u64,
    /// The grid the bakes and the appearance sent stand for, once its name was
    /// confirmed: an arrival elsewhere — or on a grid that never names itself
    /// — is not trusted with the claim to keep them.
    sent_grid: Option<String>,
    /// The arrival round waits for the region's grid name (its
    /// SimulatorFeatures) until this instant: a region that never names itself
    /// is still baked for, fresh, once the wait expires.
    grid_wait: Option<Instant>,
    /// The round now running is for a grid just arrived at that cannot be
    /// trusted to keep our bakes — its record of ours may be stale, its assets
    /// gone or white — and every bake is composed and uploaded fresh, as a
    /// rebake does. Set when an arrival lands on another grid, or on one that
    /// never names itself; cleared once the fresh appearance is sent, so a
    /// crossing or an outfit change before then keeps it and a later round
    /// asks again.
    fresh_grid: bool,
}

/// The grid the main region says it is on, once its SimulatorFeatures have
/// answered (`features_known`): the grid its GridURL names. A region that
/// names none is the login grid while no region of the session has named one —
/// a grid whose regions send no GridURL must not re-bake at every teleport —
/// but once any region has named its grid, an unnamed one may be a Hypergrid
/// arrival that does not say so and is not trusted: None. None before the
/// answer too, for a region that has not spoken would be taken for home. The
/// same rule as `far_terrain::grid_sure`.
fn grid_now(world: &World) -> Option<String> {
    let region = world.main()?;
    if !region.features_known {
        return None;
    }
    // The grid this region names for itself. An unnamed region is the login
    // grid only while nothing has ever been named (grid_named); once a region
    // of the session has named its grid, an unnamed one may be a Hypergrid
    // arrival and is not trusted — None sends the wait into a fresh round.
    match crate::grids::authority(&region.opensim.grid_url) {
        Some(grid) => Some(grid),
        None if !world.grid_named => world.home_grid.clone(),
        None => None,
    }
}

impl LocalBakes {
    /// Invalidate queued commands on a handoff, even if the viewer sees
    /// two crossings between frames. An idle outfit stays idle. The
    /// pending request and its cooldown belong to the whole session.
    pub fn set_destination(&mut self, current: Destination, now: Instant) {
        if self.current.replace(current).is_some_and(|old| old != current) && (self.destination.is_some() || self.dirty.is_some()) {
            self.restart();
            self.dirty = Some(now + SETTLE);
        }
    }

    /// A request queued before a handoff cannot cancel the new region's work.
    pub fn rebake_from(&mut self, world: &World, source: &Destination, now: Instant) -> bool {
        self.current == Some(*source) && world.main_region == Some(source.handle) && self.rebake(now)
    }

    /// The region lacks one of our bakes (RebakeAvatarTextures): bake
    /// everything again, without asking it what it keeps. Once per bake
    /// sent and [`REBAKE_COOLDOWN`] apart: a region that keeps asking, for a
    /// bake it keeps refusing, makes no endless loop of bakes and uploads.
    /// False when the request is let go.
    pub fn rebake(&mut self, now: Instant) -> bool {
        if self.rebake_pending || self.last_rebake.is_some_and(|at| now.duration_since(at) < REBAKE_COOLDOWN) {
            log::info!("local bake: rebake let go, one already asked for since the last bake sent");
            return false;
        }
        self.rebake_pending = true;
        self.last_rebake = Some(now);
        self.restart();
        self.queried = true;
        self.dirty = Some(now);
        true
    }

    /// The server is asked to bake (RequestServerAppearance): nothing to do
    /// when this outfit is sent or on its way, which baked it twice at
    /// each login.
    pub fn refresh(&mut self) {
        if self.dirty.is_some() || self.destination.is_some() || self.sent_inputs.as_ref() == Some(&self.inputs) {
            return;
        }
        self.restart();
        self.dirty = Some(Instant::now());
    }

    /// A new round: ask the region again.
    fn restart(&mut self) {
        self.cancel();
        self.reacquisitions = 0;
        self.compose_retries = 0;
        self.upload_retries = 0;
        self.upload_failed = false;
        self.queried = false;
        self.query = None;
    }

    /// AgentCachedTextureResponse: the region's bakes for the faces asked,
    /// a nil texture for those it lacks.
    pub fn cached_answer(&mut self, serial: i32, faces: &[(u8, Uuid)]) {
        if self.query.is_none_or(|(asked, _)| asked != serial) {
            return;
        }
        self.query = None;
        self.baked = faces
            .iter()
            .filter(|(_, texture)| !texture.is_nil())
            .map(|(te, texture)| (usize::from(*te), *texture))
            .collect();
        log::info!("local bake: the region keeps {} of {} bakes", self.baked.len(), faces.len());
    }

    pub fn loaded(&mut self, item: Uuid, asset: Uuid, result: &Result<Vec<u8>, String>) {
        let key = (item, asset);
        if !self.requested.remove(&key) {
            return;
        }
        match result.as_ref().ok().and_then(|bytes| Wearable::parse(bytes).ok()) {
            Some(wearable) => {
                self.assets.insert(key, wearable);
            }
            None => {
                let tries = self.failed.entry(key).or_default();
                *tries += 1;
                log::warn!("local bake: a worn wearable could not be read ({tries} of {WEARABLE_TRIES})");
            }
        }
    }

    pub fn uploaded(&mut self, request: Uuid, result: &Result<Uuid, String>) -> bool {
        let Some(te) = self.uploads.remove(&request) else {
            return false;
        };
        match result {
            Ok(id) => {
                self.baked.insert(te, *id);
            }
            Err(reason) => {
                log::warn!("local bake: face {te} not uploaded: {reason}");
                if !self.upload_failed {
                    self.upload_failed = true;
                    self.retry(Instant::now(), Failure::Upload);
                }
            }
        }
        true
    }

    /// Logout: nothing of this session's outfit is kept. The next login
    /// wears the same items, which would otherwise look unchanged and
    /// never be baked (#1985). A job still composing stops, and the
    /// textures it held are let go: the scene keeps its textures across
    /// sessions.
    pub fn end_session(&mut self, scene: &mut Scene) {
        for id in self.reset() {
            scene.textures.release(&id);
        }
    }

    /// The state of a new session; the textures held until now.
    fn reset(&mut self) -> HashSet<Uuid> {
        self.cancel();
        std::mem::take(self).held
    }

    /// A worn wearable the bake still waits for: not read yet, and not
    /// given up on.
    fn still_reading(&self, key: (Uuid, Uuid)) -> bool {
        !self.assets.contains_key(&key) && self.failed.get(&key).copied().unwrap_or(0) < WEARABLE_TRIES
    }

    fn stop_worker(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.job = None;
        self.finished = None;
    }

    fn cancel(&mut self) {
        self.stop_worker();
        self.destination = None;
        self.dispatched = None;
        self.uploads.clear();
        self.baked.clear();
        self.expected.clear();
        self.wanted.clear();
        self.dirty = None;
        self.source_deadline = None;
        self.source_watch = None;
        self.reacquire_at = None;
    }

    fn give_up(&mut self) {
        self.cancel();
        // A later RebakeAvatarTextures may start over past the cooldown.
        self.rebake_pending = false;
    }

    fn retry(&mut self, now: Instant, failure: Failure) {
        let retries = match failure {
            Failure::Composition => &mut self.compose_retries,
            Failure::Upload => &mut self.upload_retries,
        };
        if *retries == RETRIES {
            log::warn!("local bake: retry limit reached");
            self.give_up();
            return;
        }
        *retries += 1;
        // A pending upload can fail after the worker. Honour both delays.
        let next = now + Duration::from_secs(2 << *retries);
        self.dirty = Some(self.dirty.unwrap_or(now).max(next));
        // Keep this outfit's successful faces and pending requests. The
        // worker channel and its snapshots belong to just one attempt.
        self.stop_worker();
    }

    /// Once a frame: watch the outfit, ask for what is missing, start the
    /// job when everything is there, and send what it gave.
    pub fn update(&mut self, world: &World, scene: &mut Scene) -> Vec<NetCommand> {
        if !world.bakes_locally() {
            // nothing to read for a bake: `apply` lets the textures go
            self.wanted.clear();
            return Vec::new();
        }
        self.update_at(world, scene, Instant::now())
    }

    fn update_at(&mut self, world: &World, scene: &mut Scene, now: Instant) -> Vec<NetCommand> {
        let mut commands = Vec::new();
        let Some(cof) = crate::world::appearance::cof(&world.inventory) else {
            return commands;
        };
        let mut links = crate::world::appearance::folder_links(&world.inventory, cof);
        // the folder's layer order (LLAppearanceMgr's "@n" descriptions)
        links.sort_by_key(|link| {
            link.desc
                .strip_prefix('@')
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or(u32::MAX)
        });
        let worn: Vec<_> = links
            .iter()
            .filter(|link| !link.folder)
            .filter_map(|link| world.inventory.items.get(&link.target))
            .filter(|item| matches!(item.asset_type, 5 | 13))
            .cloned()
            .collect();
        let inputs: Vec<_> = worn.iter().map(|item| (item.id, item.asset_id)).collect();
        if self.inputs != inputs {
            self.inputs = inputs;
            self.restart();
            self.dirty = Some(now + SETTLE);
        }
        // An arrival — a finished teleport — starts a round even for an idle
        // outfit: the region arrived at may be on another grid, and the bakes
        // we sent stand for the grid we left. Firestorm re-sends the appearance
        // on the same event (process_agent_movement_complete,
        // llviewermessage.cpp). A local teleport within the same simulator
        // changes nothing, and only the last arrival is classified: a local
        // teleport can hide a Hypergrid arrival while we wait for capabilities.
        // (LLAgent::handleTeleportFinished)
        let arrivals = world.teleports_finished.wrapping_sub(self.teleports);
        self.teleports = world.teleports_finished;
        if arrivals > 0 && (arrivals > 1 || !world.arrived_by_local_teleport) {
            self.restart();
            self.queried = self.rebake_pending;
            self.dirty = Some(now + SETTLE);
            self.grid_wait = Some(now + QUERY_WAIT);
        }
        // A retry can outlive a crossing. Check before draining even a
        // completed worker, so the new simulator never gets the old faces.
        if world.teleporting || (self.dirty.is_none() && self.job.is_none() && self.destination.is_none()) {
            return commands;
        }
        let Some(current) = self.current.filter(|owner| Some(owner.handle) == world.main_region) else {
            return commands;
        };
        self.destination.get_or_insert_with(|| Round::new(current));
        if let Some(receipt) = &self.dispatched {
            match receipt.try_recv() {
                Ok(Dispatch::Sent) => {
                    log::info!("local bake: appearance sent with {} bakes", self.baked.len());
                    self.sent = Some(std::mem::take(&mut self.baked));
                    self.sent_inputs = Some(self.inputs.clone());
                    self.rebake_pending = false;
                    self.destination = None;
                    // The bakes just sent stand for this grid now. The
                    // fresh-round flag ends here: a crossing or an outfit
                    // change before this point kept it, and a later round on
                    // this grid asks the region what it keeps.
                    self.fresh_grid = false;
                    self.sent_grid = grid_now(world);
                }
                // A failed write does not invalidate this circuit's bakes.
                Ok(Dispatch::Unsent) => self.retry(now, Failure::Upload),
                Ok(Dispatch::Stale) | Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    // A crossing and back can fit between frames. If we
                    // never see the intermediate region, revalidate here
                    // after the normal upload delay instead of getting stuck.
                    self.baked.clear();
                    self.queried = self.rebake_pending;
                    self.retry(now, Failure::Upload);
                }
                Err(crossbeam_channel::TryRecvError::Empty) => return commands,
            }
            self.dispatched = None;
            return commands;
        }
        if let Some(watch) = &self.source_watch {
            if !watch.changed() {
                if self.reacquire_at.is_none_or(|at| now < at) {
                    return commands;
                }
                self.reacquisitions += 1;
            }
            self.reacquire_at = None;
            self.source_watch = None;
            self.dirty = Some(now);
        }
        self.receive(&mut commands, now);
        let Some(start) = self.dirty else {
            return commands;
        };
        // Prefetch during the initial settle. Once waiting on sources,
        // observe the next poll even if no worker or upload has failed.
        let retrying = self.compose_retries != 0 || self.upload_retries != 0;
        if (retrying || self.source_deadline.is_some()) && (now < start || !self.uploads.is_empty()) {
            return commands;
        }
        for item in &worn {
            let key = (item.id, item.asset_id);
            if !self.assets.contains_key(&key)
                && !self.requested.contains(&key)
                && self.failed.get(&key).copied().unwrap_or(0) < WEARABLE_TRIES
                && self.requested.len() < ASKED_AT_ONCE
            {
                self.requested.insert(key);
                commands.push(NetCommand::PreviewInventoryItem(item.clone()));
            }
        }
        // waiting for the wearables still read; one that failed every try is
        // left out rather than holding the bake for good
        if worn.iter().any(|item| self.still_reading((item.id, item.asset_id))) {
            return commands;
        }
        // a wearable whose asset is not of its item's type is left out, as
        // the self preview does
        let pairs: Vec<(Uuid, Wearable)> = worn
            .iter()
            .filter_map(|item| {
                let value = self.assets.get(&(item.id, item.asset_id))?;
                (u32::from(value.kind) == item.flags & 0xff).then(|| (item.asset_id, value.clone()))
            })
            .collect();
        self.worn_kinds = pairs.iter().map(|(asset, value)| (value.kind, *asset)).collect();
        let values: Vec<Wearable> = pairs.into_iter().map(|(_, value)| value).collect();
        // Legacy rules: no skirt bake without a skirt; the bakes of bakes on
        // mesh only with a universal (LLAgent::sendAgentSetAppearance)
        let skirt = values.iter().any(|value| value.kind == SKIRT);
        let universal = values.iter().any(|value| value.kind == UNIVERSAL);
        let expected: HashSet<usize> = BAKES
            .iter()
            .map(|b| usize::from(b.te))
            .filter(|te| (*te != 19 || skirt) && (*te < 40 || universal))
            .collect();
        // The grid's name, read only once the region's SimulatorFeatures have
        // answered: before that the grid is unknown and the round waits. An
        // unnamed region is the login grid while no region of the session has
        // named one (grid_now), so a grid that never names itself reuses rather
        // than re-baking; but once one has been named, an unnamed region may be
        // a Hypergrid arrival, and for it the wait expires into a fresh round.
        if let Some(until) = self.grid_wait {
            let grid = grid_now(world);
            let grid_known = grid.is_some();
            if !grid_known && now < until {
                return commands;
            }
            self.grid_wait = None;
            self.fresh_grid = !grid.is_some_and(|g| self.sent_grid.as_deref() == Some(g.as_str()));
            match (self.fresh_grid, grid_known) {
                (true, false) => log::warn!("local bake: the region never said which grid it is on, baking every bake fresh"),
                (true, true) => log::info!("local bake: a new grid, baking every bake fresh"),
                (false, _) => log::info!("local bake: a new region, asking what it keeps"),
            }
        }
        if !self.queried && !self.fresh_grid {
            self.queried = true;
            let keys: Vec<(Uuid, u8)> = BAKES
                .iter()
                .filter(|b| expected.contains(&usize::from(b.te)))
                .filter_map(|b| cache_id(b, |kind| self.worn(kind)).map(|id| (id, b.te)))
                .collect();
            if !keys.is_empty()
                && let Some(destination) = &self.destination
            {
                self.serial = self.serial.wrapping_add(1);
                self.query = Some((self.serial, now));
                commands.push(NetCommand::QueryCachedBakes {
                    permit: destination.permit(),
                    serial: self.serial,
                    keys,
                });
            }
        }
        if let Some((_, asked)) = self.query {
            if now.duration_since(asked) < QUERY_WAIT {
                return commands;
            }
            log::warn!("local bake: the region did not say which bakes it keeps");
            self.query = None;
        }
        let compose: HashSet<usize> = expected.iter().filter(|te| !self.baked.contains_key(te)).copied().collect();
        // As in the wearable preview, only read slots of the faces being
        // composed. A refreshed texture on a completed face cannot block them.
        let mut sources = HashMap::new();
        let mut ready = true;
        // It waits for the finest picture of each texture, then takes what there
        // is (LLViewerTexLayerSetBuffer::isReadyToUpload). A face is uploaded
        // once: Firestorm, the only reference viewer that still bakes, sends one
        // that took what there was again once its textures are final (doUpload),
        // and gives the region no valid key for it until then
        // (LLAgent::sendAgentSetAppearance).
        let late = self.source_deadline.is_some_and(|at| now >= at);
        self.wanted.clear();
        for (&slot, &texture) in values.iter().flat_map(|value| &value.textures) {
            if crate::wearable_editor::slot_bake(slot).is_none_or(|te| !compose.contains(&te))
                || texture.is_nil()
                || matches!(texture, IMG_DEFAULT_AVATAR | IMG_INVISIBLE | aurora_prim::te::BLANK_TEXTURE)
                || !self.wanted.insert(texture)
            {
                continue;
            }
            scene.textures.note_usage(&texture, f32::MAX);
            let source = scene.textures.bake_source(&texture);
            ready &= source.bake_final(texture) || (late && source.bake_ready(texture));
            sources.insert(texture, source);
        }
        if now < start {
            return commands;
        }
        if !ready {
            // A refresh can still be loading. Keep the textures held, but
            // take fresh snapshots at the next check without spending a retry.
            let deadline = *self.source_deadline.get_or_insert_with(|| now + SOURCE_WAIT);
            if now >= deadline {
                let missing: HashSet<_> = sources
                    .iter()
                    .filter_map(|(&id, source)| (!source.bake_ready(id)).then_some(id))
                    .collect();
                // Without a reference the streamer cannot initiate a new
                // request. Respect its own backoff, even for missing assets.
                self.reacquire_at = (self.reacquisitions < RETRIES).then(|| {
                    let earliest = now + SOURCE_PAUSE * (1 << self.reacquisitions);
                    missing
                        .iter()
                        .filter_map(|id| scene.textures.bake_retry_at(id))
                        .fold(earliest, Instant::max)
                });
                self.source_watch = Some(scene.textures.watch_bake_sources(missing));
                self.source_deadline = None;
                self.dirty = None;
                self.wanted.clear();
                self.rebake_pending = false;
            } else {
                self.dirty = Some((now + SOURCE_POLL).min(deadline));
            }
            return commands;
        }
        self.baked.retain(|te, _| expected.contains(te));
        self.expected = expected;
        let lib = world.avatar_lib.clone();
        let token = self.generation.clone();
        let generation = token.load(Ordering::Relaxed);
        let (tx, rx) = crossbeam_channel::unbounded();
        self.job = Some(rx);
        self.upload_failed = false;
        self.dirty = None;
        self.source_deadline = None;
        log::info!(
            "local bake: {} wearables into {} bakes, {} already available",
            values.len(),
            self.expected.len(),
            self.baked.len()
        );
        scene.jobs.execute(move || {
            if let Err(reason) = compose_all(&token, generation, &lib, values, sources, &compose, &tx) {
                let _ = tx.send(Reply::Failed(reason));
            }
        });
        commands
    }

    fn receive(&mut self, commands: &mut Vec<NetCommand>, now: Instant) {
        let (Some(job), Some(destination)) = (&self.job, &self.destination) else {
            return;
        };
        let mut gone = false;
        loop {
            match job.try_recv() {
                Ok(Reply::Bake { te, j2c: Some(j2c) }) => {
                    let request = Uuid::new_v4();
                    self.uploads.insert(request, te);
                    commands.push(NetCommand::UploadBake {
                        permit: destination.permit(),
                        request,
                        j2c,
                    });
                }
                Ok(Reply::Bake { te, j2c: None }) => {
                    self.baked.insert(te, IMG_INVISIBLE);
                }
                Ok(Reply::Done { params, height }) => self.finished = Some((params, height)),
                Ok(Reply::Failed(reason)) => {
                    log::warn!("local bake: {reason}");
                    gone = true;
                    break;
                }
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    gone = self.finished.is_none();
                    break;
                }
            }
        }
        if gone {
            self.retry(now, Failure::Composition);
            if self.dirty.is_none() {
                // No attempt left to use uploads queued in this frame.
                commands.clear();
            }
            return;
        }
        if self.uploads.is_empty()
            && let Some((params, height)) = &self.finished
            && self.expected.iter().all(|te| self.baked.contains_key(te))
        {
            let (dispatched, receipt) = crossbeam_channel::bounded(1);
            commands.push(NetCommand::SetAppearance {
                permit: destination.permit(),
                appearance: Box::new(self.appearance(params.clone(), *height)),
                dispatched,
            });
            self.dispatched = Some(receipt);
            // the bakes are out: their textures need not stay at top priority
            self.wanted.clear();
            self.job = None;
            self.finished = None;
            self.uploads.clear();
            self.expected.clear();
        }
    }

    /// The appearance of the bakes made (LLAgent::sendAgentSetAppearance).
    fn appearance(&self, params: Vec<u8>, height: f32) -> Appearance {
        let mut te = aurora_prim::te::TextureEntry::default();
        for (i, face) in te.faces.iter_mut().enumerate().take(AVATAR_FACES) {
            face.texture = self.baked.get(&i).copied().unwrap_or(IMG_DEFAULT_AVATAR);
        }
        let cache = BAKES
            .iter()
            .filter(|b| self.baked.contains_key(&usize::from(b.te)))
            .filter_map(|b| cache_id(b, |kind| self.worn(kind)).map(|id| (id, b.te)))
            .collect();
        Appearance {
            // DEFAULT_AGENT_DEPTH, DEFAULT_AGENT_WIDTH (indra_constants.h)
            size: glam::Vec3::new(0.45, 0.60, height),
            cache,
            texture_entry: aurora_prim::te::pack_texture_entry(&te, AVATAR_FACES),
            params,
        }
    }

    /// The worn assets of one wearable type, in layer order.
    fn worn(&self, kind: u8) -> Vec<Uuid> {
        self.worn_kinds
            .iter()
            .filter(|(k, _)| *k == kind)
            .map(|(_, asset)| *asset)
            .collect()
    }

    /// The bakes just sent, once: our own avatar shows them.
    pub fn take_sent(&mut self) -> Option<HashMap<usize, Uuid>> {
        self.sent.take()
    }

    /// Hold the textures the job reads, as the self preview does.
    pub fn apply(&mut self, scene: &mut Scene, renderer: &mut Renderer) {
        for id in self.held.difference(&self.wanted) {
            scene.textures.release(id);
        }
        for id in self.wanted.difference(&self.held) {
            scene.textures.acquire(renderer, *id, crate::scene::textures::TexSource::Asset);
        }
        self.held.clone_from(&self.wanted);
        for id in &self.held {
            scene.textures.note_usage_fixed(id, f32::MAX);
        }
    }
}

/// The job: every bake the region lacks composed and encoded, then the
/// visual parameters and the body's height from the same wearables.
fn compose_all(
    token: &AtomicU64,
    generation: u64,
    lib: &crate::scene::avatar::AvatarLibrary,
    values: Vec<Wearable>,
    sources: HashMap<Uuid, crate::scene::textures::BakeSource>,
    compose: &HashSet<usize>,
    tx: &crossbeam_channel::Sender<Reply>,
) -> Result<(), String> {
    let defs = bake::definitions()?;
    let mut owned = std::collections::BTreeMap::new();
    for value in &values {
        owned.extend(defs.owned(value));
    }
    let params = lib.shape_params.transmit_values(&owned);
    let global = lib.shape_params.weights(&params);
    let worn: Vec<_> = values
        .into_iter()
        .map(|value| {
            let weights = lib.shape_params.weights_with(&params, &defs.owned(&value));
            bake::Worn { value, weights }
        })
        .collect();
    let mut images: HashMap<_, _> = sources
        .into_iter()
        .map(|(id, source)| {
            source
                .bake_image(id)
                .map(|image| (id, image))
                .ok_or_else(|| format!("texture {id} is unavailable"))
        })
        .collect::<Result<_, _>>()?;
    images.insert(
        aurora_prim::te::BLANK_TEXTURE,
        Arc::new(aurora_render::preview::Image {
            size: [1, 1],
            rgba: vec![255; 4].into(),
        }),
    );
    images.insert(
        IMG_INVISIBLE,
        Arc::new(aurora_render::preview::Image {
            size: [1, 1],
            rgba: vec![0; 4].into(),
        }),
    );
    for region in defs.regions.iter().filter(|region| compose.contains(&region.te)) {
        if token.load(Ordering::Relaxed) != generation {
            return Ok(());
        }
        let rgba = bake::compose(defs, region, region.size, &worn, &global, &images)?;
        // LLViewerTexLayerSet::isVisible: nothing of the layer set shows
        let j2c = if rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0) {
            None
        } else {
            // lossy, as LLImageJ2C's default for bakes
            Some(aurora_assets::j2k::encode_texture_j2k(region.size, region.size, 4, &rgba, false).map_err(|e| e.to_string())?)
        };
        if tx.send(Reply::Bake { te: region.te, j2c }).is_err() {
            return Ok(());
        }
    }
    let shape = lib.shape_params.shape(&params, &lib.rig);
    let (_, height) = crate::scene::shape::body_size(&lib.rig, &shape.local_pos, &shape.scale);
    let _ = tx.send(Reply::Done { params, height });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Only the eyes need composing. The other four faces came from the
    // region. A resident texture without a backing file passes bake_ready
    // but cannot be read on the worker.
    fn local_outfit(now: Instant) -> (World, Scene, LocalBakes, Uuid) {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let region = world.main_region.expect("region");
        world.regions.get_mut(&region).unwrap().caps = Arc::new(
            ["UploadBakedTexture", "FetchInventoryDescendents2"]
                .into_iter()
                .map(|name| (name.to_owned(), "https://cap.invalid/".to_owned()))
                .collect(),
        );
        assert!(world.bakes_locally());
        let inv = &mut world.inventory;
        crate::world::appearance::seed_demo(inv, world.agent_id);
        let cof = crate::world::appearance::cof(inv).unwrap();
        let eyes = Uuid::from_u128(713);
        inv.folders
            .get_mut(&cof)
            .unwrap()
            .items
            .retain(|link| inv.items[link].asset_id == eyes);
        let key = (eyes, inv.items[&eyes].asset_id);
        let texture = Uuid::new_v4();
        let data = format!("LLWearable version 22\nEyes\n\ntype 3\nparameters 0\ntextures 1\n3 {texture}\n");
        let bakes = LocalBakes {
            current: Some(Destination::new(region)),
            assets: HashMap::from([(key, Wearable::parse(data.as_bytes()).unwrap())]),
            inputs: vec![key],
            dirty: Some(now),
            queried: true,
            baked: [8, 9, 10, 20].into_iter().map(|te| (te, Uuid::from_u128(te as u128))).collect(),
            ..Default::default()
        };
        let mut scene = Scene::new(
            std::env::temp_dir().join(format!("aurora-bake-{texture}")),
            world.avatar_lib.clone(),
        );
        scene.textures.test_used(texture, 1, Some(0));
        (world, scene, bakes, texture)
    }

    /// The region's SimulatorFeatures have answered: it is on `grid`, and the
    /// bakes we sent stand for `sent` (None: never confirmed).
    fn region_grid(world: &mut World, bakes: &mut LocalBakes, grid: &str, sent: Option<&str>) {
        world.home_grid = Some(grid.to_owned());
        let region = world.main_region.unwrap();
        let region = world.regions.get_mut(&region).unwrap();
        region.features_known = true;
        region.opensim.grid_url = format!("http://{grid}/");
        bakes.sent_grid = sent.map(str::to_owned);
    }

    fn upload(commands: &[NetCommand]) -> Uuid {
        let [NetCommand::UploadBake { request, j2c, .. }] = commands else {
            panic!("expected exactly one upload")
        };
        assert!(!j2c.is_empty());
        *request
    }

    fn dispatch(bakes: &mut LocalBakes, world: &World, scene: &mut Scene, now: Instant, outcome: Dispatch) {
        let commands = bakes.update_at(world, scene, now);
        let [NetCommand::SetAppearance { dispatched, .. }] = commands.as_slice() else {
            panic!("expected exactly one appearance");
        };
        assert!(bakes.take_sent().is_none() && bakes.sent_inputs.is_none());
        bakes.refresh();
        assert!(bakes.update_at(world, scene, now).is_empty(), "still waiting for dispatch");
        dispatched.send(outcome).unwrap();
        assert!(bakes.update_at(world, scene, now).is_empty());
        let accepted = outcome == Dispatch::Sent;
        assert_eq!(bakes.sent_inputs.is_some(), accepted);
        assert_eq!(bakes.sent.is_some(), accepted);
    }

    fn supply_pixels(scene: &mut Scene, texture: Uuid) {
        scene.textures.set_local_pixels(
            texture,
            Arc::new(aurora_render::preview::Image {
                size: [1, 1],
                rgba: vec![255; 4].into(),
            }),
        );
    }

    fn fail_eye_upload(bakes: &mut LocalBakes) -> Instant {
        let request = Uuid::from_u128(17);
        bakes.dirty = None;
        bakes.uploads.insert(request, 11);
        assert!(bakes.uploaded(request, &Err("failed".into())));
        bakes.dirty.unwrap()
    }

    #[test]
    fn initial_source_wait_prefetches_without_moving_the_settle_time() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let now = Instant::now();
        let start = now + SETTLE;
        let (world, mut scene, mut bakes, texture) = local_outfit(start);
        scene.textures.test_used(texture, 1, None);
        assert!(bakes.update_at(&world, &mut scene, now).is_empty());
        assert_eq!(bakes.wanted, HashSet::from([texture]));
        assert_eq!(bakes.dirty, Some(start));
        assert!(bakes.source_deadline.is_none());
        supply_pixels(&mut scene, texture);
        assert!(bakes.update_at(&world, &mut scene, start - Duration::from_millis(1)).is_empty());
        assert!(bakes.job.is_none());
        assert!(bakes.update_at(&world, &mut scene, start).is_empty());
        assert!(bakes.job.is_some() && bakes.source_deadline.is_none());
    }

    #[test]
    fn initial_source_wait_polls_once_a_second_without_spending_retries() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let now = Instant::now();
        let start = now + SETTLE;
        let (world, mut scene, mut bakes, texture) = local_outfit(start);
        scene.textures.test_used(texture, 1, None);
        assert!(bakes.update_at(&world, &mut scene, now).is_empty());
        assert!(bakes.update_at(&world, &mut scene, start).is_empty());
        assert_eq!(bakes.source_deadline, Some(start + SOURCE_WAIT));
        let poll = start + SOURCE_POLL;
        assert_eq!(bakes.dirty, Some(poll));
        supply_pixels(&mut scene, texture);
        assert!(bakes.update_at(&world, &mut scene, poll - Duration::from_millis(1)).is_empty());
        assert!(bakes.job.is_none());
        assert!(bakes.update_at(&world, &mut scene, poll).is_empty());
        assert!(bakes.job.is_some() && bakes.source_deadline.is_none());
        assert_eq!((bakes.compose_retries, bakes.upload_retries), (0, 0));
        let request = upload(&bakes.update_at(&world, &mut scene, poll));
        assert!(bakes.uploaded(request, &Ok(Uuid::from_u128(123))));
        dispatch(&mut bakes, &world, &mut scene, poll, Dispatch::Sent);
    }

    #[test]
    fn a_bake_waits_for_the_finest_pictures_then_takes_what_there_is() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let now = Instant::now();
        for comes in [true, false] {
            let (world, mut scene, mut bakes, texture) = local_outfit(now);
            // a quarter of its size, the rest is on its way
            scene.textures.test_used(texture, 1, Some(2));
            assert!(bakes.update_at(&world, &mut scene, now).is_empty());
            let deadline = now + SOURCE_WAIT;
            assert_eq!((bakes.job.is_some(), bakes.source_deadline), (false, Some(deadline)));
            let mut at = deadline;
            if comes {
                scene.textures.test_used(texture, 1, Some(0));
                at = now + SOURCE_POLL;
            }
            assert!(bakes.update_at(&world, &mut scene, at - Duration::from_millis(1)).is_empty());
            assert!(bakes.job.is_none());
            assert!(bakes.update_at(&world, &mut scene, at).is_empty());
            assert!(bakes.job.is_some(), "it comes: {comes}");
            assert!(bakes.source_deadline.is_none() && bakes.source_watch.is_none());
        }
    }

    #[test]
    fn a_failed_worker_retries_the_same_outfit() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let now = Instant::now();
        let (world, mut scene, mut bakes, texture) = local_outfit(now);
        assert!(bakes.update_at(&world, &mut scene, now).is_empty());
        assert!(bakes.job.is_some());
        assert!(bakes.update_at(&world, &mut scene, now).is_empty());
        let retry = now + Duration::from_secs(4);
        assert_eq!(bakes.dirty, Some(retry));
        assert!(bakes.job.is_none());
        bakes.refresh();
        supply_pixels(&mut scene, texture);
        assert!(bakes.update_at(&world, &mut scene, retry - Duration::from_millis(1)).is_empty());
        assert!(bakes.job.is_none());
        assert!(bakes.update_at(&world, &mut scene, retry).is_empty());
        let request = upload(&bakes.update_at(&world, &mut scene, retry));
        assert!(bakes.update_at(&world, &mut scene, retry).is_empty(), "waiting for upload");
        let eyes = Uuid::from_u128(123);
        assert!(bakes.uploaded(request, &Ok(eyes)));
        assert!(!bakes.uploaded(request, &Err("late".into())));
        dispatch(&mut bakes, &world, &mut scene, retry, Dispatch::Sent);
        let sent = bakes.take_sent().unwrap();
        assert_eq!(sent[&11], eyes);
        assert_eq!(sent[&8], Uuid::from_u128(8));
        bakes.refresh();
        assert!(bakes.update_at(&world, &mut scene, retry + REBAKE_COOLDOWN).is_empty());
        assert!(bakes.job.is_none() && bakes.dirty.is_none() && bakes.wanted.is_empty());
    }

    #[test]
    fn a_slow_texture_recovers_after_an_upload_failure_without_spending_composition_retries() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let (world, mut scene, mut bakes, texture) = local_outfit(Instant::now());
        let retry = fail_eye_upload(&mut bakes);
        scene.textures.test_used(texture, 1, None);
        // The old schedule counted these four readiness checks as failures.
        for elapsed in [0, 4, 12, 28] {
            assert!(bakes.update_at(&world, &mut scene, retry + Duration::from_secs(elapsed)).is_empty());
            assert!(bakes.job.is_none());
            assert!(bakes.wanted.contains(&texture));
        }
        let ready = retry + Duration::from_secs(40);
        assert!(bakes.update_at(&world, &mut scene, ready - SOURCE_POLL).is_empty());
        supply_pixels(&mut scene, texture);
        // Even fresh pixels wait for the next poll.
        assert!(bakes.update_at(&world, &mut scene, ready - Duration::from_millis(1)).is_empty());
        assert!(bakes.job.is_none());
        assert!(bakes.update_at(&world, &mut scene, ready).is_empty());
        assert!(bakes.job.is_some(), "the retry must still run once the texture is ready");
        assert!(bakes.source_deadline.is_none());
        assert_eq!((bakes.compose_retries, bakes.upload_retries), (0, 1));
        let next = upload(&bakes.update_at(&world, &mut scene, ready));
        assert!(bakes.uploaded(next, &Ok(Uuid::from_u128(123))));
        dispatch(&mut bakes, &world, &mut scene, ready, Dispatch::Sent);
        assert!(bakes.update_at(&world, &mut scene, ready).is_empty());
    }

    #[test]
    fn a_persistently_missing_source_stops_and_allows_a_later_region_request() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let now = Instant::now();
        let (world, mut scene, mut bakes, _) = local_outfit(now);
        assert!(bakes.rebake(now));
        assert!(bakes.update_at(&world, &mut scene, now).is_empty());
        assert!(bakes.update_at(&world, &mut scene, now).is_empty());
        let mut at = now;
        for delay in [4, 8, 16] {
            at += Duration::from_secs(delay);
            assert_eq!(bakes.dirty, Some(at));
            assert!(!bakes.rebake(at), "one rebake is already pending");
            assert!(bakes.update_at(&world, &mut scene, at).is_empty());
            assert!(bakes.job.is_some());
            assert!(bakes.update_at(&world, &mut scene, at).is_empty());
        }
        assert!(bakes.job.is_none() && bakes.dirty.is_none() && bakes.wanted.is_empty());
        assert!(!bakes.rebake(at), "still within the cooldown");
        let later = now + REBAKE_COOLDOWN;
        assert!(bakes.update_at(&world, &mut scene, later).is_empty());
        assert!(bakes.job.is_none());
        assert!(bakes.rebake(later));
        assert_eq!(bakes.compose_retries, 0);
        assert!(bakes.queried && bakes.baked.is_empty());
    }

    #[test]
    fn a_source_wait_expires_once_and_releases_a_forced_rebake() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let now = Instant::now();
        let (world, mut scene, mut bakes, texture) = local_outfit(now);
        assert!(bakes.rebake(now));
        assert!(bakes.update_at(&world, &mut scene, now).is_empty());
        assert!(bakes.update_at(&world, &mut scene, now).is_empty());
        scene.textures.test_used(texture, 1, None);
        let retry = now + Duration::from_secs(4);
        let deadline = retry + SOURCE_WAIT;
        assert!(bakes.update_at(&world, &mut scene, retry).is_empty());
        assert_eq!(bakes.dirty, Some(retry + SOURCE_POLL));
        assert!(bakes.update_at(&world, &mut scene, deadline - Duration::from_millis(1)).is_empty());
        assert_eq!(bakes.dirty, Some(deadline));
        assert!(!bakes.rebake(deadline), "still pending despite the elapsed cooldown");
        assert!(bakes.update_at(&world, &mut scene, deadline).is_empty());
        assert_eq!((bakes.compose_retries, bakes.upload_retries), (1, 0));
        assert!(bakes.dirty.is_none() && !bakes.rebake_pending && bakes.wanted.is_empty());
        supply_pixels(&mut scene, Uuid::from_u128(42));
        assert!(bakes.update_at(&world, &mut scene, deadline + SOURCE_POLL).is_empty());
        assert!(bakes.job.is_none() && bakes.source_deadline.is_none());
        assert!(bakes.rebake(deadline + SOURCE_POLL));
        assert!(bakes.source_watch.is_none());
    }

    #[test]
    fn a_lone_bake_reacquires_its_source_after_the_streamer_backoff() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let (world, mut scene, mut bakes, texture) = local_outfit(Instant::now());
        let retry = fail_eye_upload(&mut bakes);
        scene.textures.test_used(texture, 1, None);
        let deadline = retry + SOURCE_WAIT;
        let available = deadline + Duration::from_secs(60);
        scene.textures.test_bake_backoff(texture, available);
        assert!(bakes.update_at(&world, &mut scene, retry).is_empty());
        assert!(bakes.update_at(&world, &mut scene, deadline).is_empty());
        assert!(bakes.wanted.is_empty());
        scene.textures.release(&texture);
        // There is no other consumer or outstanding request to wake the bake.
        assert!(bakes.update_at(&world, &mut scene, available - SOURCE_POLL).is_empty());
        assert!(bakes.wanted.is_empty());
        assert!(bakes.update_at(&world, &mut scene, available).is_empty());
        assert_eq!(bakes.wanted, HashSet::from([texture]), "apply will acquire it again");
        assert_eq!(bakes.reacquisitions, 1);
        assert_eq!((bakes.compose_retries, bakes.upload_retries), (0, 1));
        supply_pixels(&mut scene, texture);
        let ready = available + SOURCE_POLL;
        assert!(bakes.update_at(&world, &mut scene, ready).is_empty());
        let request = upload(&bakes.update_at(&world, &mut scene, ready));
        assert!(bakes.uploaded(request, &Ok(Uuid::from_u128(123))));
        dispatch(&mut bakes, &world, &mut scene, ready, Dispatch::Sent);
    }

    #[test]
    fn fresh_pixels_wake_a_bake_before_its_scheduled_reacquisition() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let (world, mut scene, mut bakes, texture) = local_outfit(Instant::now());
        let retry = fail_eye_upload(&mut bakes);
        scene.textures.test_used(texture, 1, None);
        let deadline = retry + SOURCE_WAIT;
        assert!(bakes.update_at(&world, &mut scene, retry).is_empty());
        assert!(bakes.update_at(&world, &mut scene, deadline).is_empty());
        supply_pixels(&mut scene, texture);
        assert!(bakes.update_at(&world, &mut scene, deadline + SOURCE_POLL).is_empty());
        assert!(bakes.job.is_some() && bakes.reacquire_at.is_none());
        assert_eq!(bakes.reacquisitions, 0);
    }

    #[test]
    fn late_pixels_wake_the_same_outfit_once_after_bounded_reacquisitions() {
        check_bounded_reacquisitions(true);
    }

    #[test]
    fn initial_source_wait_releases_textures_and_bounds_reacquisitions() {
        check_bounded_reacquisitions(false);
    }

    fn check_bounded_reacquisitions(after_upload_failure: bool) {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let now = Instant::now();
        let (world, mut scene, mut bakes, texture) = local_outfit(now);
        let start = if after_upload_failure { fail_eye_upload(&mut bakes) } else { now };
        scene.textures.test_used(texture, 1, None);
        let mut deadline = start + SOURCE_WAIT;
        assert!(bakes.update_at(&world, &mut scene, start).is_empty());
        for delay in [30, 60, 120] {
            assert!(bakes.update_at(&world, &mut scene, deadline).is_empty());
            assert!(bakes.dirty.is_none() && bakes.wanted.is_empty());
            let wake = deadline + Duration::from_secs(delay);
            assert_eq!(bakes.reacquire_at, Some(wake));
            assert!(bakes.update_at(&world, &mut scene, wake).is_empty());
            assert_eq!(bakes.wanted, HashSet::from([texture]));
            deadline = wake + SOURCE_WAIT;
        }
        assert!(bakes.update_at(&world, &mut scene, deadline).is_empty());
        assert!(bakes.reacquire_at.is_none());
        assert_eq!(bakes.reacquisitions, RETRIES);
        assert!(bakes.dirty.is_none() && bakes.wanted.is_empty() && bakes.job.is_none());
        bakes.refresh();
        supply_pixels(&mut scene, Uuid::from_u128(42));
        let late = deadline + SOURCE_WAIT * 2;
        assert!(bakes.update_at(&world, &mut scene, late).is_empty());
        assert!(bakes.dirty.is_none() && bakes.job.is_none());
        supply_pixels(&mut scene, texture);
        assert!(bakes.update_at(&world, &mut scene, late).is_empty());
        assert!(bakes.job.is_some() && bakes.source_watch.is_none());
        assert_eq!((bakes.compose_retries, bakes.upload_retries), (0, u32::from(after_upload_failure)));
        let request = upload(&bakes.update_at(&world, &mut scene, late));
        assert!(bakes.uploaded(request, &Ok(Uuid::from_u128(123))));
        dispatch(&mut bakes, &world, &mut scene, late, Dispatch::Sent);
        assert_eq!(bakes.take_sent().unwrap()[&11], Uuid::from_u128(123));
        supply_pixels(&mut scene, texture);
        assert!(bakes.update_at(&world, &mut scene, late + SOURCE_WAIT).is_empty());
        assert!(bakes.job.is_none() && bakes.dirty.is_none());
    }

    #[test]
    fn a_new_outfit_drops_a_sleeping_bake_even_if_pixels_arrive_in_the_same_frame() {
        let (mut world, mut scene, mut bakes, texture) = local_outfit(Instant::now());
        let retry = fail_eye_upload(&mut bakes);
        scene.textures.test_used(texture, 1, None);
        let deadline = retry + SOURCE_WAIT;
        assert!(bakes.update_at(&world, &mut scene, retry).is_empty());
        assert!(bakes.update_at(&world, &mut scene, deadline).is_empty());
        assert!(bakes.source_watch.is_some());
        let cof = crate::world::appearance::cof(&world.inventory).unwrap();
        world.inventory.folders.get_mut(&cof).unwrap().items.clear();
        supply_pixels(&mut scene, texture);
        let change = deadline + SOURCE_POLL;
        assert!(bakes.update_at(&world, &mut scene, change).is_empty());
        assert!(bakes.source_watch.is_none() && bakes.job.is_none() && bakes.baked.is_empty());
        assert!(bakes.reacquire_at.is_none());
        assert_eq!(bakes.reacquisitions, 0);
        assert_eq!(bakes.dirty, Some(change + SETTLE));
    }

    #[test]
    fn changing_outfits_cancels_a_source_wait_before_the_next_poll() {
        let (mut world, mut scene, mut bakes, texture) = local_outfit(Instant::now());
        let retry = fail_eye_upload(&mut bakes);
        scene.textures.test_used(texture, 1, None);
        assert!(bakes.update_at(&world, &mut scene, retry).is_empty());
        assert!(bakes.source_deadline.is_some());
        let cof = crate::world::appearance::cof(&world.inventory).unwrap();
        world.inventory.folders.get_mut(&cof).unwrap().items.clear();
        let change = retry + Duration::from_millis(1);
        supply_pixels(&mut scene, texture);
        assert!(bakes.update_at(&world, &mut scene, change).is_empty());
        assert!(bakes.source_deadline.is_none() && bakes.wanted.is_empty());
        assert_eq!(bakes.dirty, Some(change + SETTLE));
        assert_eq!((bakes.compose_retries, bakes.upload_retries), (0, 0));
        assert!(bakes.job.is_none() && bakes.baked.is_empty());
    }

    #[test]
    fn an_outfit_change_discards_the_retry_and_late_results() {
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, _) = local_outfit(now);
        let (tx, rx) = crossbeam_channel::unbounded();
        bakes.job = Some(rx);
        bakes.dirty = None;
        tx.send(Reply::Bake {
            te: 11,
            j2c: Some(vec![1]),
        })
        .unwrap();
        tx.send(Reply::Failed("encode".into())).unwrap();
        let request = upload(&bakes.update_at(&world, &mut scene, now));
        assert!(
            tx.send(Reply::Done {
                params: vec![],
                height: 1.8
            })
            .is_err()
        );
        assert_eq!(bakes.compose_retries, 1);
        let generation = bakes.generation.load(Ordering::Relaxed);
        let cof = crate::world::appearance::cof(&world.inventory).unwrap();
        world.inventory.folders.get_mut(&cof).unwrap().items.clear();
        let change = now + Duration::from_secs(1);
        assert!(bakes.update_at(&world, &mut scene, change).is_empty());
        assert_ne!(bakes.generation.load(Ordering::Relaxed), generation);
        assert!(!bakes.uploaded(request, &Ok(Uuid::from_u128(12))));
        assert_eq!(bakes.dirty, Some(change + SETTLE));
        assert_eq!((bakes.compose_retries, bakes.upload_retries), (0, 0));
        assert!(bakes.inputs.is_empty() && bakes.baked.is_empty() && bakes.sent.is_none());
    }

    #[test]
    fn a_partial_bake_waits_for_uploads_and_does_not_send_a_face_twice() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let now = Instant::now();
        let (world, mut scene, mut bakes, _) = local_outfit(now);
        let (tx, rx) = crossbeam_channel::unbounded();
        bakes.job = Some(rx);
        bakes.dirty = None;
        tx.send(Reply::Bake {
            te: 11,
            j2c: Some(vec![1]),
        })
        .unwrap();
        drop(tx); // worker disappeared before Done
        let request = upload(&bakes.update_at(&world, &mut scene, now));
        let retry = now + Duration::from_secs(4);
        assert!(bakes.update_at(&world, &mut scene, retry).is_empty());
        assert!(bakes.job.is_none() && bakes.dirty == Some(retry));
        assert!(bakes.uploaded(request, &Ok(Uuid::from_u128(123))));
        assert!(bakes.update_at(&world, &mut scene, retry).is_empty());
        dispatch(&mut bakes, &world, &mut scene, retry, Dispatch::Sent);
        assert_eq!(bakes.take_sent().unwrap()[&11], Uuid::from_u128(123));
    }

    #[test]
    fn a_failed_socket_write_retries_the_appearance_without_another_upload() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let now = Instant::now();
        let (world, mut scene, mut bakes, _) = local_outfit(now);
        let eyes = Uuid::from_u128(123);
        bakes.baked.insert(11, eyes);
        assert!(bakes.update_at(&world, &mut scene, now).is_empty());
        dispatch(&mut bakes, &world, &mut scene, now, Dispatch::Unsent);
        assert_eq!(bakes.baked[&11], eyes);
        assert_eq!(bakes.upload_retries, 1);
        let retry = now + Duration::from_secs(4);
        assert!(bakes.update_at(&world, &mut scene, retry - SOURCE_POLL).is_empty());
        assert!(bakes.job.is_none());
        assert!(bakes.update_at(&world, &mut scene, retry).is_empty());
        dispatch(&mut bakes, &world, &mut scene, retry, Dispatch::Sent);
        assert_eq!(bakes.take_sent().unwrap()[&11], eyes);
    }

    #[test]
    fn a_rejected_dispatch_rechecks_the_cache_even_if_the_viewer_missed_the_crossing() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let now = Instant::now();
        let (world, mut scene, mut bakes, _) = local_outfit(now);
        bakes.baked.insert(11, Uuid::from_u128(123));
        assert!(bakes.update_at(&world, &mut scene, now).is_empty());
        dispatch(&mut bakes, &world, &mut scene, now, Dispatch::Stale);
        assert!(bakes.baked.is_empty() && bakes.take_sent().is_none());
        assert!(bakes.update_at(&world, &mut scene, now + SETTLE).is_empty());
        let retry = now + Duration::from_secs(4);
        let commands = bakes.update_at(&world, &mut scene, retry);
        assert!(matches!(commands.as_slice(), [NetCommand::QueryCachedBakes { .. }]));
        let first = bakes.serial;
        bakes.set_destination(Destination::new(world.main_region.unwrap()), retry + SETTLE);
        let commands = bakes.update_at(&world, &mut scene, retry + SETTLE);
        assert!(matches!(commands.as_slice(), [NetCommand::QueryCachedBakes { .. }]));
        assert_ne!(bakes.serial, first);
        bakes.cached_answer(first, &[(11, Uuid::from_u128(123))]);
        assert!(bakes.baked.is_empty() && bakes.query.is_some());
        assert!(bakes.sent_inputs.is_none());
    }

    #[test]
    fn a_replacement_seed_waits_for_its_capabilities_then_queries_once() {
        use aurora_net::NetEvent;
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, _) = local_outfit(now);
        let handle = world.main_region.unwrap();
        let caps = world.regions[&handle].caps.clone();
        let replacement = Destination::new(handle);
        let event = NetEvent::BakeDestination {
            destination: replacement,
            caps: Arc::default(),
        };
        let Some(NetEvent::BakeDestination { destination, .. }) = world.apply(event) else {
            panic!("the viewer needs the replacement destination");
        };
        bakes.set_destination(destination, now);
        assert!(!world.bakes_locally());
        assert!(bakes.update(&world, &mut scene).is_empty());
        assert!(!bakes.queried && bakes.query.is_none());
        world.apply(NetEvent::Capabilities { handle, caps });
        assert!(world.bakes_locally());
        let ready = now + SETTLE + QUERY_WAIT;
        let commands = bakes.update_at(&world, &mut scene, ready);
        assert!(matches!(commands.as_slice(), [NetCommand::QueryCachedBakes { permit, .. }] if permit.destination() == Some(replacement)));
        assert!(bakes.update_at(&world, &mut scene, ready).is_empty());
    }

    #[test]
    fn a_handoff_before_dispatch_invalidates_the_queued_command_and_its_receipt() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let now = Instant::now();
        let (world, mut scene, mut bakes, _) = local_outfit(now);
        bakes.baked.insert(11, Uuid::from_u128(123));
        assert!(bakes.update_at(&world, &mut scene, now).is_empty());
        let commands = bakes.update_at(&world, &mut scene, now);
        let [NetCommand::SetAppearance { permit, dispatched, .. }] = commands.as_slice() else {
            panic!("expected an appearance");
        };
        let previous = bakes.current.unwrap();
        bakes.set_destination(previous, now);
        assert!(permit.destination().is_some(), "a repeated seed keeps the round");
        bakes.set_destination(Destination::new(previous.handle), now);
        assert!(permit.destination().is_none());
        assert!(dispatched.send(Dispatch::Sent).is_err());
        let next = bakes.update_at(&world, &mut scene, now);
        assert!(matches!(next.as_slice(), [NetCommand::QueryCachedBakes { .. }]));
        assert!(bakes.sent.is_none() && bakes.sent_inputs.is_none());
    }

    #[test]
    fn a_queued_rebake_from_an_old_simulator_cannot_cancel_the_current_upload() {
        let now = Instant::now();
        let (mut world, _, mut bakes, _) = local_outfit(now);
        let region = world.regions.get_mut(&world.main_region.unwrap()).unwrap();
        let previous = Destination::new(region.handle);
        let current = bakes.current.unwrap();
        // The current circuit may ask before its capabilities arrive.
        region.caps = Arc::default();
        let request = Uuid::from_u128(19);
        bakes.uploads.insert(request, 11);
        assert!(!bakes.rebake_from(&world, &previous, now));
        assert!(bakes.uploads.contains_key(&request) && bakes.last_rebake.is_none());
        assert!(bakes.rebake_from(&world, &current, now));
        assert!(bakes.uploads.is_empty() && bakes.rebake_pending);
    }

    #[test]
    fn a_retry_reads_only_slots_for_missing_faces() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, eyes) = local_outfit(now);
        // One alpha wearable spans three faces. The upper texture is no
        // longer ready and the lower one would fail on the worker.
        let key = bakes.inputs[0];
        let item = world.inventory.items.get_mut(&key.0).unwrap();
        item.flags = 13;
        item.asset_type = 5;
        let upper = Uuid::new_v4();
        let lower = Uuid::new_v4();
        let data = format!("LLWearable version 22\nAlpha\n\ntype 13\nparameters 0\ntextures 3\n22 {upper}\n21 {lower}\n24 {eyes}\n");
        bakes.assets.insert(key, Wearable::parse(data.as_bytes()).unwrap());
        scene.textures.test_used(lower, 1, Some(0));
        supply_pixels(&mut scene, eyes);
        let retry = fail_eye_upload(&mut bakes);
        assert!(bakes.update_at(&world, &mut scene, retry).is_empty());
        assert_eq!(bakes.wanted, HashSet::from([eyes]));
        let next = upload(&bakes.update_at(&world, &mut scene, retry));
        assert_eq!(bakes.uploads[&next], 11);
        assert_eq!(bakes.compose_retries, 0);
    }

    #[test]
    fn a_grid_change_during_backoff_discards_old_faces_and_uploads() {
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, _) = local_outfit(now);
        region_grid(&mut world, &mut bakes, "home.example", Some("home.example"));
        let (tx, rx) = crossbeam_channel::unbounded();
        bakes.job = Some(rx);
        bakes.dirty = None;
        tx.send(Reply::Bake {
            te: 11,
            j2c: Some(vec![1]),
        })
        .unwrap();
        drop(tx);
        let request = upload(&bakes.update_at(&world, &mut scene, now));
        assert_eq!(bakes.compose_retries, 1);
        let change = now + Duration::from_secs(1);
        // A local teleport stays on the same simulator.
        world.teleports_finished += 1;
        world.arrived_by_local_teleport = true;
        assert!(bakes.update_at(&world, &mut scene, change).is_empty());
        assert!(bakes.uploads.contains_key(&request));
        // A Hypergrid destination can reuse the previous region's handle.
        world.teleports_finished += 1;
        world.arrived_by_local_teleport = false;
        let commands = bakes.update_at(&world, &mut scene, change);
        assert!(matches!(commands.as_slice(), [NetCommand::QueryCachedBakes { .. }]));
        assert!(bakes.baked.is_empty());
        assert!(!bakes.uploaded(request, &Ok(Uuid::from_u128(123))));
        assert_eq!(bakes.dirty, Some(change + SETTLE));
        assert_eq!(bakes.compose_retries, 0);
        // Two arrivals before the next update, only the last known local.
        let previous = bakes.serial;
        world.teleports_finished += 2;
        world.arrived_by_local_teleport = true;
        let commands = bakes.update_at(&world, &mut scene, change);
        assert!(matches!(commands.as_slice(), [NetCommand::QueryCachedBakes { .. }]));
        bakes.cached_answer(previous, &[(11, Uuid::from_u128(123))]);
        assert!(bakes.baked.is_empty() && bakes.query.is_some());
    }

    #[test]
    fn a_crossing_discards_a_completed_worker_before_sending() {
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, _) = local_outfit(now);
        let (tx, rx) = crossbeam_channel::unbounded();
        bakes.job = Some(rx);
        bakes.dirty = None;
        assert!(bakes.update_at(&world, &mut scene, now).is_empty());
        tx.send(Reply::Done {
            params: vec![],
            height: 1.8,
        })
        .unwrap();
        world.teleporting = true;
        assert!(bakes.update_at(&world, &mut scene, now).is_empty());
        assert!(bakes.job.is_some());
        world.teleporting = false;
        let old = world.main_region.unwrap();
        let mut region = world.regions.remove(&old).unwrap();
        region.handle += 1;
        world.main_region = Some(region.handle);
        bakes.set_destination(Destination::new(region.handle), now);
        world.regions.insert(region.handle, region);
        let commands = bakes.update_at(&world, &mut scene, now);
        assert!(matches!(commands.as_slice(), [NetCommand::QueryCachedBakes { .. }]));
        assert!(bakes.job.is_none() && bakes.sent.is_none());
    }

    #[test]
    fn a_late_upload_failure_observes_both_retry_delays() {
        let now = Instant::now();
        let request = Uuid::from_u128(1);
        let mut bakes = LocalBakes {
            uploads: HashMap::from([(request, 8)]),
            upload_retries: 1,
            ..Default::default()
        };
        bakes.retry(now, Failure::Composition);
        assert_eq!(bakes.dirty, Some(now + Duration::from_secs(4)));
        assert!(bakes.uploaded(request, &Err("failed".into())));
        assert_eq!((bakes.compose_retries, bakes.upload_retries), (1, 2));
        assert!(bakes.dirty.unwrap() >= now + Duration::from_secs(8));
    }

    #[test]
    fn upload_failures_share_one_retry_and_a_region_rebake_supersedes_it() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let [first, second, third] = [1, 2, 3].map(Uuid::from_u128);
        let mut bakes = LocalBakes {
            job: Some(rx),
            uploads: HashMap::from([(first, 8), (second, 9), (third, 10)]),
            compose_retries: RETRIES,
            ..Default::default()
        };
        assert!(bakes.uploaded(first, &Err("failed".into())));
        assert!(tx.send(Reply::Failed("late".into())).is_err());
        let retry = bakes.dirty.unwrap();
        assert!(bakes.uploaded(second, &Err("failed".into())));
        assert_eq!(bakes.dirty, Some(retry));
        assert_eq!(bakes.upload_retries, 1);
        assert!(bakes.rebake(retry));
        assert!(!bakes.uploaded(third, &Ok(Uuid::from_u128(123))));
        assert_eq!((bakes.compose_retries, bakes.upload_retries), (0, 0));
        assert!(bakes.queried && bakes.baked.is_empty());
    }

    fn baked(faces: &[(usize, Uuid)], worn: &[(u8, Uuid)]) -> Appearance {
        let bakes = LocalBakes {
            baked: faces.iter().copied().collect(),
            worn_kinds: worn.to_vec(),
            ..Default::default()
        };
        bakes.appearance(vec![1, 2, 3], 1.8)
    }

    #[test]
    fn a_new_session_bakes_the_same_outfit_again() {
        let worn = vec![(Uuid::from_u128(1), Uuid::from_u128(2))];
        let mut bakes = LocalBakes {
            inputs: worn.clone(),
            worn_kinds: vec![(1, Uuid::from_u128(2))],
            baked: [(8, Uuid::from_u128(8))].into_iter().collect(),
            sent: Some(HashMap::new()),
            sent_inputs: Some(worn.clone()),
            queried: true,
            serial: 4,
            upload_retries: 2,
            compose_retries: 1,
            ..Default::default()
        };
        bakes.held.insert(Uuid::from_u128(5));
        let running = bakes.generation.clone();
        let released = bakes.reset();
        assert_eq!(
            released.into_iter().collect::<Vec<_>>(),
            [Uuid::from_u128(5)],
            "the textures held are let go"
        );
        assert_ne!(running.load(Ordering::Relaxed), 0, "the job of the session left stops");
        assert!(bakes.inputs.is_empty(), "the same items count as a change at the next login");
        assert!(bakes.baked.is_empty() && bakes.sent.is_none() && bakes.dirty.is_none());
        assert_eq!((bakes.upload_retries, bakes.compose_retries), (0, 0));
        assert_ne!(bakes.inputs, worn);
        assert!(bakes.sent_inputs.is_none(), "a server bake asked at the next login is not skipped");
        assert!(!bakes.queried && bakes.query.is_none(), "the next region is asked what it keeps");
    }

    #[test]
    fn a_new_region_is_asked_what_it_keeps() {
        // the bakes and the appearance sent stand for the region we left: an
        // arrival starts a round for the region arrived in, as a login does,
        // keeping the wearables already read
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, _) = local_outfit(now);
        region_grid(&mut world, &mut bakes, "home.example", Some("home.example"));
        bakes.sent_inputs = Some(bakes.inputs.clone());
        let inputs = bakes.inputs.clone();
        world.teleports_finished += 1;
        world.arrived_by_local_teleport = false;
        let commands = bakes.update_at(&world, &mut scene, now);
        assert!(bakes.dirty.is_some(), "an arrival starts a round");
        assert!(bakes.baked.is_empty(), "the bakes of the region left are not kept for it");
        assert!(!bakes.fresh_grid, "the grid we sent on is asked what it keeps");
        assert!(matches!(commands.as_slice(), [NetCommand::QueryCachedBakes { .. }]));
        assert_eq!(bakes.inputs, inputs, "the same items are worn on it");
        assert!(bakes.sent_inputs.is_some(), "until it is sent again nothing claims otherwise");
    }

    #[test]
    fn the_same_place_on_another_grid_starts_a_round() {
        // the handle is the region's place, and another grid can put its
        // region at the same place: the grid tells them apart. An arrival on
        // another grid bakes every bake fresh — the claim to keep our bakes
        // is not trusted.
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, _) = local_outfit(now);
        region_grid(&mut world, &mut bakes, "elsewhere.example", Some("home.example"));
        world.teleports_finished += 1;
        world.arrived_by_local_teleport = false;
        let commands = bakes.update_at(&world, &mut scene, now);
        assert!(bakes.dirty.is_some(), "the same place on another grid is a new region");
        assert!(bakes.fresh_grid, "a region arrived at on another grid bakes fresh");
        assert!(
            !commands.iter().any(|c| matches!(c, NetCommand::QueryCachedBakes { .. })),
            "a fresh round does not ask"
        );
    }

    #[test]
    fn a_walked_crossing_starts_no_round_of_its_own() {
        // Firestorm re-sends the appearance after a teleport, not after a
        // walked crossing: the simulator's child agent carries our appearance
        // and bake UUIDs to the region walked into, which re-sends them to its
        // neighbours. A walked crossing ends no teleport, so an idle outfit
        // stays idle.
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, _) = local_outfit(now);
        region_grid(&mut world, &mut bakes, "home.example", Some("home.example"));
        bakes.dirty = None; // idle: the outfit is sent and nothing is owed
        // A walked crossing: the region changes, no teleport finishes.
        let old = world.main_region.unwrap();
        let mut region = world.regions.remove(&old).unwrap();
        region.handle += 1;
        world.main_region = Some(region.handle);
        bakes.set_destination(Destination::new(region.handle), now);
        world.regions.insert(region.handle, region);
        assert!(bakes.dirty.is_none(), "a walked crossing starts no round");
        let commands = bakes.update_at(&world, &mut scene, now);
        assert!(bakes.dirty.is_none(), "a walked crossing starts no round");
        assert!(!commands.iter().any(|c| matches!(c, NetCommand::QueryCachedBakes { .. })));
    }

    #[test]
    fn the_first_region_of_a_session_starts_no_round_of_its_own() {
        // a login's round starts with the outfit, not the region: the arrival
        // counter has not advanced, so nothing starts a round of its own
        let now = Instant::now();
        let (world, mut scene, mut bakes, _) = local_outfit(now);
        bakes.dirty = None;
        let commands = bakes.update_at(&world, &mut scene, now);
        assert!(bakes.dirty.is_none(), "the first region of a session starts no round of its own");
        assert!(bakes.grid_wait.is_none());
        assert!(commands.is_empty());
    }

    #[test]
    fn the_fresh_grid_flag_is_cleared_after_a_send() {
        // the flag ends when the fresh appearance has really been sent: a
        // crossing or an outfit change before then keeps it, and a later round
        // on this grid asks the region what it keeps
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, _) = local_outfit(now);
        region_grid(&mut world, &mut bakes, "home.example", Some("home.example"));
        bakes.fresh_grid = true;
        let (tx, rx) = crossbeam_channel::unbounded();
        bakes.dispatched = Some(rx);
        tx.send(Dispatch::Sent).unwrap();
        bakes.update_at(&world, &mut scene, now);
        assert!(!bakes.fresh_grid, "the flag ends when the fresh appearance is sent");
        assert_eq!(
            bakes.sent_grid.as_deref(),
            Some("home.example"),
            "the bakes sent stand for this grid"
        );
    }

    #[test]
    fn a_crossing_before_the_send_keeps_the_fresh_round() {
        // a second crossing before the send must not lose the fresh round: the
        // flag stays set, and the restarted round still bakes fresh rather than
        // trusting the new region's claim
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, _) = local_outfit(now);
        region_grid(&mut world, &mut bakes, "home.example", Some("home.example"));
        bakes.fresh_grid = true; // an arrival on another grid, classified fresh
        // A walked crossing: no teleport finishes, the region changes.
        let old = world.main_region.unwrap();
        let mut region = world.regions.remove(&old).unwrap();
        region.handle += 1;
        world.main_region = Some(region.handle);
        bakes.set_destination(Destination::new(region.handle), now);
        world.regions.insert(region.handle, region);
        assert!(bakes.fresh_grid, "a crossing before the send keeps the fresh round");
        let commands = bakes.update_at(&world, &mut scene, now + SETTLE);
        assert!(bakes.fresh_grid, "the fresh round survives the crossing");
        assert!(
            !commands.iter().any(|c| matches!(c, NetCommand::QueryCachedBakes { .. })),
            "a fresh round does not ask"
        );
    }

    #[test]
    fn the_grid_name_arriving_after_the_region_starts_one_round_not_two() {
        // the grid is read only once the region's SimulatorFeatures have
        // answered: an arrival before that waits for the name instead of
        // reading the login grid and classifying fresh, then restarting when
        // the real name arrives — one round, not two
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, _) = local_outfit(now);
        world.teleports_finished += 1;
        world.arrived_by_local_teleport = false;
        let arrive = now + SETTLE;
        let commands = bakes.update_at(&world, &mut scene, arrive);
        assert!(bakes.dirty.is_some(), "the arrival starts a round");
        assert!(bakes.grid_wait.is_some(), "the round waits for the region's grid name");
        assert!(!bakes.fresh_grid, "the grid is not read before it is known");
        assert!(
            !commands.iter().any(|c| matches!(c, NetCommand::QueryCachedBakes { .. })),
            "no question before the grid is known"
        );
        // The region's SimulatorFeatures answer: it is on the grid we sent on.
        region_grid(&mut world, &mut bakes, "home.example", Some("home.example"));
        let commands = bakes.update_at(&world, &mut scene, arrive + SETTLE);
        assert!(bakes.grid_wait.is_none(), "the grid name resolves the wait");
        assert!(!bakes.fresh_grid, "the grid we sent on is asked what it keeps");
        assert!(
            matches!(commands.as_slice(), [NetCommand::QueryCachedBakes { .. }]),
            "one round asks once"
        );
    }

    #[test]
    fn an_arrival_on_the_same_handle_with_no_grid_url_starts_a_round() {
        // a Hypergrid arrival can land on the same region handle, and a region
        // that never answers SimulatorFeatures has no GridURL: the arrival
        // still starts a round, and once the wait for a name expires the
        // unnamed grid is not trusted, so every bake is composed fresh
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, _) = local_outfit(now);
        region_grid(&mut world, &mut bakes, "home.example", Some("home.example"));
        let region = world.main_region.unwrap();
        let region = world.regions.get_mut(&region).unwrap();
        region.features_known = false;
        region.opensim.grid_url = String::new();
        world.teleports_finished += 1;
        world.arrived_by_local_teleport = false;
        let arrive = now + SETTLE;
        bakes.update_at(&world, &mut scene, arrive);
        assert!(bakes.dirty.is_some(), "the arrival starts a round on the same handle");
        assert!(bakes.grid_wait.is_some(), "the round waits for a grid name that will not come");
        // The wait expires: a grid that never names itself is not trusted.
        let later = arrive + QUERY_WAIT + SETTLE;
        let commands = bakes.update_at(&world, &mut scene, later);
        assert!(bakes.fresh_grid, "a grid that never names itself bakes fresh");
        assert!(bakes.grid_wait.is_none(), "the wait is resolved");
        assert!(
            !commands.iter().any(|c| matches!(c, NetCommand::QueryCachedBakes { .. })),
            "a fresh round does not ask"
        );
    }

    #[test]
    fn an_answer_without_a_grid_url_is_not_the_home_grid() {
        // the region's SimulatorFeatures answered — features_known is true — but
        // it named no grid, and a region of the session named one before it
        // (grid_named): a foreign arrival that cannot name itself, so an empty
        // GridURL must not fall back to the home grid or it would be trusted with
        // the bakes we sent on the home grid and stay white. The wait expires
        // into a fresh round.
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, _) = local_outfit(now);
        region_grid(&mut world, &mut bakes, "home.example", Some("home.example"));
        world.grid_named = true; // a region of the session named its grid before
        let region = world.main_region.unwrap();
        let region = world.regions.get_mut(&region).unwrap();
        region.opensim.grid_url = String::new(); // answered, but named no grid
        world.teleports_finished += 1;
        world.arrived_by_local_teleport = false;
        let arrive = now + SETTLE;
        bakes.update_at(&world, &mut scene, arrive);
        assert!(bakes.dirty.is_some(), "the arrival starts a round");
        assert!(bakes.grid_wait.is_some(), "the round waits for a grid name");
        // The wait expires: a region that named no grid is not trusted.
        let later = arrive + QUERY_WAIT + SETTLE;
        let commands = bakes.update_at(&world, &mut scene, later);
        assert!(bakes.fresh_grid, "a region that names no grid bakes fresh");
        assert!(bakes.grid_wait.is_none(), "the wait is resolved");
        assert!(
            !commands.iter().any(|c| matches!(c, NetCommand::QueryCachedBakes { .. })),
            "a fresh round does not ask"
        );
    }

    #[test]
    fn a_grid_that_never_names_itself_reuses_rather_than_rebaking() {
        // a grid whose regions send no GridURL, and no region of the session has
        // named one (grid_named false): an unnamed region is the login grid, so a
        // teleport between two of its own regions asks what it keeps and reuses —
        // at once, with no wait and no fresh re-bake. Otherwise every teleport on
        // such a grid would compose and upload every bake.
        let now = Instant::now();
        let (mut world, mut scene, mut bakes, _) = local_outfit(now);
        region_grid(&mut world, &mut bakes, "home.example", Some("home.example"));
        let region = world.main_region.unwrap();
        let region = world.regions.get_mut(&region).unwrap();
        region.opensim.grid_url = String::new(); // answered, but named no grid
        // grid_named stays false: no region of the session has named a grid.
        world.teleports_finished += 1;
        world.arrived_by_local_teleport = false;
        let arrive = now + SETTLE;
        let commands = bakes.update_at(&world, &mut scene, arrive);
        assert!(!bakes.fresh_grid, "the unnamed region is the login grid, not a new grid");
        assert!(bakes.grid_wait.is_none(), "the grid is known at once: no wait");
        assert!(
            commands.iter().any(|c| matches!(c, NetCommand::QueryCachedBakes { .. })),
            "the region is asked what it keeps"
        );
    }

    #[test]
    fn only_a_full_answer_from_a_region_that_does_not_bake_bakes_locally() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let region = world.main_region.expect("region");
        let mut with = |caps: &[&str]| {
            world.regions.get_mut(&region).expect("region").caps =
                Arc::new(caps.iter().map(|c| ((*c).to_owned(), "https://cap.invalid/".to_owned())).collect());
            world.bakes_locally()
        };
        assert!(with(&["UploadBakedTexture", "FetchInventoryDescendents2"]), "OpenSim");
        assert!(
            !with(&["UploadBakedTexture", "FetchInventoryDescendents2", "UpdateAvatarAppearance"]),
            "a region that bakes"
        );
        assert!(!with(&["UploadBakedTexture"]), "a neighbour's partial seed answer");
    }

    #[test]
    fn a_new_destination_keeps_the_session_rebake_guards() {
        let now = Instant::now();
        let (world, mut scene, mut bakes, _) = local_outfit(now);
        let first = bakes.current.unwrap();
        assert!(bakes.rebake_from(&world, &first, now));
        let renewed = Destination::new(first.handle);
        let change = now + Duration::from_secs(1);
        bakes.set_destination(renewed, change);
        assert!(bakes.rebake_pending);
        assert!(matches!(
            bakes.update_at(&world, &mut scene, change).as_slice(),
            [NetCommand::QueryCachedBakes { .. }]
        ));
        let after = now + REBAKE_COOLDOWN;
        assert!(!bakes.rebake_from(&world, &renewed, after), "a request is still in progress");

        // Even when the previous round ended early, a new seed does not
        // shorten its cooldown or by itself start another idle round.
        let (world, _, mut bakes, _) = local_outfit(now);
        assert!(bakes.rebake(now));
        bakes.give_up();
        let renewed = Destination::new(world.main_region.unwrap());
        bakes.set_destination(renewed, change);
        assert!(bakes.dirty.is_none());
        assert!(!bakes.rebake_from(&world, &renewed, change));
        assert!(bakes.rebake_from(&world, &renewed, after));
    }

    #[test]
    fn a_region_that_keeps_asking_gets_one_rebake_per_bake_sent() {
        let mut bakes = LocalBakes::default();
        let t0 = Instant::now();
        assert!(bakes.rebake(t0));
        assert!(!bakes.rebake(t0 + Duration::from_secs(1)), "one already asked for");
        // the bakes went out (`receive`)
        bakes.rebake_pending = false;
        assert!(!bakes.rebake(t0 + Duration::from_secs(10)), "within the cooldown");
        assert!(bakes.rebake(t0 + REBAKE_COOLDOWN + Duration::from_secs(1)));
    }

    #[test]
    fn a_bake_given_up_on_lets_a_later_rebake_through() {
        let mut bakes = LocalBakes::default();
        let t0 = Instant::now();
        assert!(bakes.rebake(t0));
        bakes.upload_retries = RETRIES;
        let request = Uuid::from_u128(1);
        bakes.uploads.insert(request, 0);
        assert!(bakes.uploaded(request, &Err("refused".into())));
        assert!(!bakes.rebake(t0 + Duration::from_secs(1)), "within the cooldown");
        assert!(
            bakes.rebake(t0 + REBAKE_COOLDOWN + Duration::from_secs(1)),
            "not stuck until the outfit changes"
        );
    }

    #[test]
    fn a_wearable_that_never_reads_is_left_out_instead_of_holding_the_bake() {
        let mut bakes = LocalBakes::default();
        let key = (Uuid::from_u128(1), Uuid::from_u128(2));
        for _ in 0..WEARABLE_TRIES {
            assert!(bakes.still_reading(key));
            bakes.requested.insert(key);
            bakes.loaded(key.0, key.1, &Err("unreadable".into()));
        }
        assert!(!bakes.still_reading(key), "given up on after {WEARABLE_TRIES} reads");
        bakes.requested.insert(key);
        bakes.loaded(key.0, key.1, &Ok(b"not a wearable".to_vec()));
        assert!(!bakes.still_reading(key));
    }

    #[test]
    fn faces_without_a_bake_say_default_avatar() {
        let head = Uuid::from_u128(8);
        let a = baked(&[(8, head), (11, IMG_INVISIBLE)], &[(1, Uuid::from_u128(100))]);
        let te = aurora_prim::te::parse_texture_entry(&a.texture_entry).expect("texture entry");
        assert_eq!(te.face(8).texture, head);
        assert_eq!(te.face(11).texture, IMG_INVISIBLE);
        for face in [0, 7, 9, 19, 20, 40, 44] {
            assert_eq!(te.face(face).texture, IMG_DEFAULT_AVATAR, "face {face}");
        }
        assert_eq!((a.size.x, a.size.y, a.size.z), (0.45, 0.60, 1.8));
        assert_eq!(a.params, [1, 2, 3]);
    }

    #[test]
    fn only_the_answer_to_the_open_question_counts() {
        let mut bakes = LocalBakes {
            query: Some((2, Instant::now())),
            ..Default::default()
        };
        bakes.cached_answer(1, &[(8, Uuid::from_u128(80))]);
        assert!(bakes.baked.is_empty() && bakes.query.is_some(), "an older question's answer");
        bakes.cached_answer(2, &[(8, Uuid::from_u128(80)), (9, Uuid::nil())]);
        assert_eq!(bakes.baked, HashMap::from([(8, Uuid::from_u128(80))]), "nil: the region lacks it");
        assert!(bakes.query.is_none());
    }

    #[test]
    fn a_server_bake_of_the_outfit_sent_is_not_redone() {
        let outfit = vec![(Uuid::from_u128(1), Uuid::from_u128(2))];
        let mut bakes = LocalBakes {
            inputs: outfit.clone(),
            sent_inputs: Some(outfit),
            ..Default::default()
        };
        bakes.refresh();
        assert!(bakes.dirty.is_none());
        // another outfit than the one sent is baked, asking the region first
        bakes.inputs.push((Uuid::from_u128(3), Uuid::from_u128(4)));
        bakes.refresh();
        assert!(bakes.dirty.is_some() && !bakes.queried);
    }

    #[test]
    fn a_bake_the_region_lacks_is_redone_without_asking() {
        let mut bakes = LocalBakes {
            baked: HashMap::from([(8, Uuid::from_u128(80))]),
            ..Default::default()
        };
        assert!(bakes.rebake(Instant::now()));
        assert!(bakes.dirty.is_some() && bakes.queried && bakes.baked.is_empty());
    }

    #[test]
    fn only_bakes_made_of_something_worn_carry_a_cache_key() {
        // a skin (type 1) feeds the head; nothing feeds the eyes' bake here
        let a = baked(&[(8, Uuid::from_u128(8)), (11, Uuid::from_u128(11))], &[(1, Uuid::from_u128(100))]);
        assert_eq!(a.cache.iter().map(|(_, te)| *te).collect::<Vec<_>>(), [8]);
        let expected = cache_id(&BAKES[0], |kind| if kind == 1 { vec![Uuid::from_u128(100)] } else { Vec::new() });
        assert_eq!(Some(a.cache[0].0), expected);
    }
}
