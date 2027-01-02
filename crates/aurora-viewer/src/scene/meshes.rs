// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfetchedgltfmaterial.cpp, newview/llfetchedgltfmaterial.h,
//   newview/llgltfmateriallist.cpp, newview/llgltfmateriallist.h,
//   newview/llmeshrepository.cpp, newview/llmeshrepository.h,
//   newview/llviewerassetstorage.cpp, newview/llviewerassetstorage.h,
//   newview/llviewerobject.cpp, newview/llviewerobject.h,
//   newview/llvovolume.cpp, newview/llvovolume.h
//     Copyright (C) 2010-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Mesh assets, downloaded by parts, and GLTF material assets.
//!
//! A mesh drawn below its high level of detail is no longer downloaded
//! whole (every level and its physics, in one request): its header first,
//! then only the blocks that are drawn, a level of detail and the skin, by
//! byte ranges. Port of the requests of LLMeshRepoThread
//! (indra/newview/llmeshrepository.cpp, originally LGPL 2.1):
//! `fetchMeshHeader` asks for the first 4,096 bytes (`MESH_HEADER_SIZE`,
//! the blocks that fit in them come with them), `fetchMeshLOD` and
//! `fetchMeshSkinInfo` the range of one block. Two missing blocks close to
//! each other are asked for in one request.
//!
//! **Different from Firestorm, deliberately:** the first request is sized
//! by the level wanted (`first_request`), and a mesh first wanted at its
//! high level is still downloaded whole, in one request. The blocks of an
//! asset go from the coarsest level to the finest, then the physics and the
//! skin, and the high level is three quarters of the bytes of all meshes:
//! the start of the asset holds the header and the coarser levels.
//! Measured on a local set of 3,000 mesh assets, requests and bytes against
//! the whole assets in one request each: to show the lowest or low level, the first
//! 4 KiB then what is missing take 1.28 and 1.46 requests for 3 and 6 % of
//! the bytes, the first 8 KiB 1.24 and 1.33 for 6 and 8 %; the medium
//! level, 1.85 requests for 22 % with 4 KiB, 1.35 for 32 % with 32 KiB; the
//! high level, 1.86 requests for 80 %: one more round trip before what is
//! near is drawn, for a fifth of its bytes. What is left over one request
//! is mostly the skin of rigged meshes, at the end of the asset. The
//! bytes are parsed by jobs (header, skin): the main thread only keeps
//! them, it no longer copies a whole asset nor parses it in a frame. What
//! is held is kept in the disk cache (`mesh_bytes.rs`, `mesh_pack.rs`).
//!
//! **Generated levels** (`MeshStreamer::repair`, the "Repair poor levels of
//! detail" setting): a level below the high one that its creator left
//! nearly empty, or as heavy as the high level, is replaced by one made by
//! Aurora's simplifier (`aurora_assets::mesh_lod`), in the job that builds
//! its geometry. The fault is suspected from the sizes in the header
//! (`repair::plan`): an empty level is then built once the high level's
//! block came too, a heavy one from its own block. Any other level waits
//! for the high level too and is compared with it (`Plan::Check`,
//! `repair::reshape`): one that has the wrong shape, whatever its
//! triangles, or the right shape under a texture that stands elsewhere on
//! it, is made again from the high level. The Legacy Viewer draws
//! every level as uploaded.
//!
//! A level that differs has two geometries, `GeomKey::Mesh::alt` apart: the
//! one built first, and the level the other way (as uploaded, or
//! generated). The scene binds the one the setting asks for now
//! (`variant_wanted`), so that the setting changes what is already drawn,
//! and both stay in memory while objects go from one to the other. What
//! each geometry holds is written by the job that builds it
//! (`MeshEntry::made`).
//!
//! **Shown as uploaded first** (`MeshStreamer::after_load`): the first
//! geometry of a level is the level as uploaded, built from its own block
//! as with the setting off, so that a mesh appears as soon as it arrived;
//! only a generated level an earlier visit kept in the disk cache
//! (`level_cache`), whose source is held, is taken at once. The generated
//! geometry is the other one, which the scene asks for once an object
//! draws the level, and it is **held back while the scene loads**
//! (`set_hold`, `scene::lod_hold`): neither the high level's block
//! downloaded for it nor its job compete with the meshes and textures
//! still arriving. Before (`AURORA_LOD_AFTER_LOAD=off`), a level was built
//! generated first, and drawn only once the high level's block had come
//! and the simplifier had run: arriving in a busy region, the meshes
//! showed late.
//!
//! A dense high level is drawn as uploaded on the first visit. A later
//! visit may start with a cached variant that fits the current view
//! and the wearer's size. Smaller projections allow lighter versions
//! (`scene::high_band`, the last `HIGH_BANDS` of `budgets`). The scene
//! draws the uploaded one up close and the lighter ones farther, several at
//! once when objects of the same mesh stand at different distances; a
//! version is only built once an object asks for it.

use super::fetch_priority::{self, urgent};
use super::jobs::{JobResult, Jobs, mesh_job_faces};
use super::level_cache::{self, Kind, Source, WornBounds};
use super::mesh_bytes::{MeshBlock, MeshBytes, ranges_to_fetch};
use super::mesh_pack;
use super::tangent_cache;
use super::{BUDGETS, GeomKey, HIGH_BANDS};
use crate::fast_hash::FastMap;
use aurora_assets::material::PbrOverride;
use aurora_assets::mesh_lod::repair::{self, Fault, Plan};
use aurora_assets::{AssetError, MeshFace, MeshHeader, PbrMaterial, SkinInfo};
use aurora_net::fetch::ByteRange;
use aurora_net::{FetchRequest, FetchResult, Fetcher, Lane};
use aurora_render::StagingPool;
use aurora_texture_pack::Pack;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The main thread owns the frame. Only a worker still in that frame
/// and with another worker to spare can start another reduction.
pub(super) struct FollowUp {
    /// Total starts on the same worker, including the first.
    pub limit: usize,
    pub frame: Weak<()>,
    pub until: Instant,
}

struct Reduction {
    key: GeomKey,
    build: u64,
    task: Box<dyn FnOnce() -> JobResult + Send>,
}

type BuildState<'a> = (
    &'a Arc<tangent_cache::Store>,
    &'a mut usize,
    &'a mut usize,
    bool,
    Option<&'a mut Vec<Reduction>>,
);

impl Reduction {
    fn run(self) -> JobResult {
        super::jobs::caught(self.task).unwrap_or(JobResult::GeometryFailed {
            key: self.key,
            build: self.build,
        })
    }
}

/// One worker owns the sequence. Publish completed levels as we go, even
/// if the next one fails. Once interrupted, return every unused ticket.
fn submit_reductions(jobs: &Jobs, tasks: Vec<Reduction>, window: FollowUp) {
    debug_assert!(tasks.len() <= window.limit);
    let mut tasks = tasks.into_iter();
    let Some(first) = tasks.next() else { return };
    let pool = jobs.clone();
    jobs.spawn(move || {
        let mut result = first.run();
        let mut allowed = true;
        for next in tasks {
            if !pool.publish_mesh(result) {
                return JobResult::Done;
            }
            allowed = allowed && window.frame.upgrade().is_some() && Instant::now() < window.until && pool.spare_workers() > 0;
            result = if allowed {
                next.run()
            } else {
                JobResult::GeometryDeferred {
                    key: next.key,
                    build: next.build,
                }
            };
        }
        result
    });
}

mod admission;
mod first_high;
mod idle;
mod rebuilds;

pub(super) use first_high::HighView;

pub const FETCH_KIND_MESH: u64 = 2 << 60;
pub const FETCH_KIND_MATERIAL: u64 = 3 << 60;

/// The first request of a mesh: the start of the asset, its header and the
/// coarser levels, sized by the finest level wanted (None: the whole
/// asset). See the module comment for the measure behind the sizes.
fn first_request(finest_wanted: u8) -> Option<usize> {
    match finest_wanted {
        0 | 1 => Some(8 << 10),
        2 => Some(32 << 10),
        _ => None,
    }
}
/// Failures after which a mesh is no longer waited for: its wearer stops
/// waiting (`MeshStreamer::failed`), a missing asset is no longer asked.
const EXPECTED_FAILURES: u32 = 3;

/// Delay before a download that failed `failures` times in a row is asked
/// again: soon while the mesh is still expected, then slower and slower. A
/// failure here already went through the fetcher's own retries.
///
/// **Different from the Legacy Viewer, deliberately:** a failed download is
/// not retried there (LLMeshHeaderHandler::processFailure and
/// LLMeshLODHandler::processFailure, llmeshrepository.cpp), but the mesh is
/// loaded again as soon as an object sets its volume while it is not loaded
/// (LLVOVolume::setVolume, llvovolume.cpp), a change of level of detail for
/// one. The scene asks for a geometry once, so a timer stands for that here:
/// without it, a burst of errors left a mesh missing until the next session.
fn retry_delay(failures: u32) -> Duration {
    let slow = failures.saturating_sub(EXPECTED_FAILURES + 1).min(4);
    Duration::from_secs(if failures <= EXPECTED_FAILURES {
        5
    } else {
        (30u64 << slow).min(300)
    })
}

/// Two missing blocks this close are asked for in one request.
const JOIN_GAP: usize = 4096;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Stage {
    /// Not looked for yet.
    #[default]
    New,
    /// Its disk cache file is being read.
    Reading,
    /// Its header is to be downloaded.
    ToFetch,
    /// Its header is downloading.
    Fetching,
    /// Its header is known: its blocks are downloaded as they are wanted.
    Known,
    /// Its header did not come, or a block failed again and again.
    Failed,
    /// No object wanted it before its header came: wanted again, it
    /// starts over.
    Unwanted,
}

#[derive(Default)]
struct MeshEntry {
    /// Give an incomplete prefix a chance to share a disk write with
    /// the first usable level. Bytes are available to builds immediately.
    save_after: Option<Instant>,
    /// What is held of the asset.
    bytes: MeshBytes,
    /// Listed once in raw_saves, regardless of how many blocks arrive.
    save_pending: bool,
    /// The active job owns the token until it publishes or unwinds.
    saving: Weak<()>,
    /// The disk cache does not have what it was given last: the disk is full, or
    /// the job has not ended.
    unsaved: Arc<AtomicBool>,
    header: Option<MeshHeader>,
    /// Declared TE slots in the finest LOD held, shared by every instance.
    face_count: Option<(usize, usize)>,
    /// Actual LODs rejected by the full decoder. A local replacement owns a
    /// new mask even when it reuses the asset ID of a still-running job.
    invalid_lods: Arc<AtomicU8>,
    skin: Option<Arc<SkinInfo>>,
    /// Identity of this immutable skin in the streamer. Zero means no skin.
    skin_revision: u64,
    /// Its skin block did not decode: built without it, as when the whole
    /// asset came.
    skin_bad: bool,
    stage: Stage,
    /// Held in memory only (imports, demo fixtures): never downloaded.
    local: bool,
    /// Its poor levels are replaced by generated ones (`MeshStreamer::repair`
    /// when it was last wanted).
    repair: bool,
    /// What the geometries of its levels hold (`MADE_*`), written by the
    /// jobs that build them: the four levels, then their other variants.
    made: Arc<[AtomicU8; MADE_SLOTS]>,
    /// Never repaired: a mesh held in memory, drawn as its file has it (an
    /// import shows the levels about to be uploaded), or one a download of
    /// which failed, which no longer waits for its high level.
    plain: bool,
    /// Worn by an avatar (`mark_worn`): the error of its generated levels
    /// is the avatar's (`MeshStreamer::worn_budgets`).
    worn: bool,
    /// The complete high block was already in the asset cache.
    high_cached: bool,
    first_view: Option<HighView>,
    /// The header is larger than the first request: the whole asset is asked.
    whole: bool,
    retry_at: Option<Instant>,
    failures: u32,
    /// The asset server does not have it, or what it sent is not a mesh:
    /// asked again much later, and not expected meanwhile.
    gone: bool,
    /// Levels asked for and being built: 0 to 3, with the variant above
    /// (`wanted_code`).
    wanted_lods: HashSet<u8>,
    wanted_physics: bool,
    /// Direct requests for mesh bytes (export), independent of the scene.
    external: u16,
    /// The scene holds or waits for a geometry of it: from its first
    /// request (`want_variant`) until the last one goes (`leave_scene`).
    in_scene: bool,
    /// One bit per requested level and variant, retained across GPU evictions.
    prepared: u16,
    rebuilt: u16,
    reused: u16,
    refused: u16,
    /// One dispatch per code. A worker can outlive a GPU or a local mesh.
    building: FastMap<u8, u64>,
    /// Those of `building` that make a generated level, one bit per
    /// `wanted_code`: the others are what is shown first
    /// (`MeshStreamer::first_builds`).
    generating: u16,
    /// The subset started while idle. Keep showing the uploaded level to
    /// new users of these variants until the generated geometry is placed.
    early: u16,
    /// After a missed follow-up, give this mesh a full slot next time.
    needs_slot: bool,
    /// Generated levels asked for while the scene loads (`wanted_code`):
    /// neither downloaded for nor built until they are let go
    /// (`MeshStreamer::set_hold`).
    held: HashSet<u8>,
    /// Lighter versions of the high level asked for while the scene loads
    /// and tried from the disk cache alone, one bit per `wanted_code`
    /// (`tries_kept`): wanted or being built, and not held back.
    kept_tries: u16,
    /// Those the disk cache did not keep: held back like the others, and
    /// not tried again.
    kept_missed: u16,
    /// Its levels are shown as uploaded first (`MeshStreamer::after_load`
    /// when it was last wanted).
    after_load: bool,
    /// Listed in `MeshStreamer::todo`.
    queued: bool,
    /// Counted by the latest admission plan until its last first level goes.
    deferred_first: bool,
    /// Since when its levels are held, listed in `MeshStreamer::held`
    /// with that time.
    held_since: Option<Instant>,
    /// Listed in `MeshStreamer::let_go`.
    watched: bool,
    /// Its number among those that nothing uses any more (`idle::Idle`), 0
    /// when it is not one of them.
    idle: u32,
    /// The finest level that its bytes held when they left the memory. (`face_count`
    /// may tell of a finer one, that the disk lost before that.)
    rested: Option<usize>,
    /// Size on screen of its largest user, in pixels, and whether one is
    /// ours (`MeshStreamer::need`): the rank of its downloads.
    px: f32,
    own: bool,
    /// Its downloads (key, complete range covered) until the parsing job
    /// returns, and the rank last given to the fetcher. A resumed range
    /// includes the prefix we already hold.
    inflight: Vec<(u64, Option<(usize, usize)>)>,
    sent: f32,
}

impl MeshEntry {
    /// Nothing uses it: no geometry of the scene, no export or inspector,
    /// and no job or download of it is under way.
    fn unused(&self) -> bool {
        !self.local
            && !self.in_scene
            && self.external == 0
            && !self.wanted_physics
            && self.wanted_lods.is_empty()
            && self.held.is_empty()
            && self.building.is_empty()
            && self.inflight.is_empty()
            && self.stage != Stage::Reading
    }

    /// Only the first original high, with another worker still available.
    /// The parser checks spare capacity again before continuing.
    fn can_continue_high(&self, jobs: &Jobs, outstanding: usize) -> bool {
        self.header.is_none()
            && self.in_scene
            && !self.local
            && self.wanted_lods.contains(&3)
            && self.building.is_empty()
            && self.made(3, 0) == MADE_NONE
            && !self.high_cached
            && !self.generates(3)
            && self.kept_tries == 0
            && outstanding < jobs.workers()
            && jobs.spare_workers() > 0
    }

    fn begin_build(&mut self, code: u8) -> Option<u64> {
        let std::collections::hash_map::Entry::Vacant(slot) = self.building.entry(code) else {
            return None;
        };
        let build = Self::next_build();
        slot.insert(build);
        Some(build)
    }

    fn next_build() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    fn lane(&self) -> (Lane, f32) {
        if self.own {
            (Lane::Urgent, urgent::OWN)
        } else {
            (Lane::Bulk, fetch_priority::mesh(self.px))
        }
    }

    /// Header and skin known: placed and built as a whole asset was.
    fn ready(&self) -> bool {
        self.header
            .as_ref()
            .is_some_and(|h| h.skin.is_none() || self.skin.is_some() || self.skin_bad)
    }

    /// The block drawn for a level of detail (`actual_lod`), of either
    /// variant.
    fn lod_block(&self, lod: u8) -> Option<(usize, usize)> {
        let h = self.header.as_ref()?;
        h.actual_lod(usize::from(lod & 3)).and_then(|a| h.lods[a])
    }

    /// What the geometry of a level holds, as its last build left it.
    fn made(&self, lod: u8, alt: u8) -> u8 {
        self.made[made_slot(lod, alt)].load(Ordering::Relaxed)
    }

    /// The build of level `lod` (a `wanted_code`: with its variant) tries
    /// generated faces. The first build of a level is the level as uploaded
    /// (`takes_kept` aside; without `after_load` it follows the setting),
    /// and the next ones do as it did: a geometry asked for again holds
    /// what it held, and the other variant the opposite. High slot zero
    /// always denotes the upload, even when a first read supplies a
    /// cached lighter variant in its own slot instead (`initial_high`).
    fn generates(&self, lod: u8) -> bool {
        !self.plain
            && match (lod >> 2, self.made(lod, 0)) {
                (0, MADE_NONE) => self.repair && !self.after_load && lod & 3 != 3,
                (0, made) => made == MADE_GENERATED,
                (_, made) => made == MADE_UPLOADED,
            }
    }

    /// The first build of level `lod`, shown as uploaded first, still takes
    /// the generated level an earlier visit kept in the disk cache when
    /// what it was made from is held: nothing more to download, and no
    /// simplifier.
    fn takes_kept(&self, lod: u8) -> bool {
        !self.plain && self.repair && self.after_load && lod >> 2 == 0 && lod & 3 != 3 && self.made(lod, 0) == MADE_NONE
    }

    /// The generated geometry `lod` was made before and what it is made
    /// from is held, or on the disk (`idle`): with a disk cache (`kept`) its
    /// job reads it back, so it is not held back while the scene loads (a
    /// place seen again).
    fn quick(&self, lod: u8, kept: bool) -> bool {
        kept && self.made(lod, lod >> 2) == MADE_GENERATED && (self.holds_level(lod) || self.rests())
    }

    /// A lighter version of the high level (`code`, a `wanted_code`) asked
    /// for while the scene loads is first tried from the disk cache alone
    /// (`kept`: there is one). The high level it is made from is held,
    /// since it is drawn: a place seen again shows the lighter version at
    /// once, where holding it back drew the dense level meanwhile (on the
    /// grid 36 million triangles at the peak of an arrival, for 16 in the
    /// order before). A job that finds nothing kept makes nothing
    /// (`JobResult::GeometryNotKept`), and the version is held back then.
    fn tries_kept(&self, code: u8, kept: bool) -> bool {
        kept && code & 3 == 3 && code >> 2 > 0 && self.kept_missed & (1 << code) == 0 && self.holds_level(code)
    }

    /// The block of the high level, when level `lod` looks nearly empty
    /// next to it and is made again from it, or is compared with it
    /// (`repair::plan`).
    fn rebuild_source(&self, lod: u8) -> Option<(usize, usize)> {
        if !self.generates(lod) {
            return None;
        }
        let h = self.header.as_ref()?;
        let high = h.actual_lod(3).and_then(|a| h.lods[a])?;
        matches!(repair::plan(lod & 3, self.lod_block(lod)?.1, high.1), Plan::Rebuild | Plan::Check).then_some(high)
    }

    /// Only a dense lower level that reduces its own local triangles.
    /// A check, a reconstruction or a missing block keeps its usual wait.
    fn lone_lighten(&self) -> Option<u8> {
        if self.held.len() != 1 || !self.repair || !self.after_load || self.skin_bad {
            return None;
        }
        let code = *self.held.iter().next()?;
        if !(4..=6).contains(&code) || !self.generates(code) || self.kept_tries & (1 << code) != 0 {
            return None;
        }
        let lod = code & 3;
        let header = self.header.as_ref()?;
        let actual = header.actual_lod(usize::from(lod))?;
        (self.made(lod, 1) == MADE_NONE
            && actual == usize::from(lod)
            && header.actual_lod(3) == Some(3)
            && planned(lod, actual, header).0 == Plan::Lighten
            && self.holds_level(code))
        .then_some(lod)
    }

    fn next_local(&self, id: Uuid, paced: bool, users: Option<&dyn Fn(GeomKey) -> usize>) -> Option<u8> {
        let eligible = self
            .held
            .iter()
            .copied()
            .filter(|&c| self.generates(c) && self.holds_level(c) && (!paced || c & 3 == 3));
        let Some(users) = users else { return eligible.min() };
        // Rank only requests for this same high level. Do not jump a
        // gap: a negative answer would introduce an unasked-for fallback.
        eligible.min_by_key(|&c| {
            let alt = c >> 2;
            let demand = if (1..alt).all(|a| self.held.contains(&wanted_code(3, a)) || self.made(3, a) != MADE_NONE) {
                users(GeomKey::Mesh { id, lod: 3, alt })
            } else {
                0
            };
            (std::cmp::Reverse(demand), c)
        })
    }

    /// What the job that builds geometry `wanted` (a `wanted_code`) is
    /// given.
    fn level(
        &self,
        id: &Uuid,
        wanted: u8,
        (budgets, worn_budgets): (&[f32; BUDGETS], &[f32; BUDGETS]),
        tangents: &Arc<tangent_cache::Store>,
    ) -> Level {
        let cache_dir = &tangents.dir;
        let (lod, alt) = (wanted & 3, wanted >> 2);
        let probe = if cache_dir.as_os_str().is_empty() {
            0
        } else {
            self.initial_high(wanted)
        };
        let choice = alt.max(probe);
        let kept_only = probe != 0 || self.takes_kept(wanted) || self.kept_tries & (1 << wanted) != 0;
        let max_error = budgets
            .get(budget_slot(lod, choice))
            .copied()
            .filter(|_| kept_only || self.generates(wanted));
        let stored = |alt: u8| {
            (!cache_dir.as_os_str().is_empty() && max_error.is_some())
                .then(|| level_cache::path(cache_dir, id, lod, alt))
                .flatten()
        };
        Level {
            tangents: tangents.clone(),
            shared_high: None,
            probe,
            probe_faces: self.face_count.map_or(0, |(_, n)| n as u8),
            passed_finer: lod == 3
                && alt > 1
                && self.early & (1 << wanted) != 0
                && (1..alt).any(|a| self.held.contains(&wanted_code(3, a))),
            lod,
            alt,
            max_error,
            kept_only,
            worn_error: worn_budgets
                .get(budget_slot(lod, choice))
                .copied()
                .filter(|_| self.worn || (probe != 0 && self.skin.is_some())),
            plain: self.plain,
            made: self.made.clone(),
            stored: stored(choice),
            stored_other: (lod != 3 && alt < 2).then(|| stored(alt ^ 1)).flatten(),
        }
    }

    /// A repair of a lower level can need a separate download. Only
    /// a lighter high version whose complete input is held may bypass
    /// the ordinary queue. Its request stays cancellable until dispatch.
    fn release_other(&mut self) -> bool {
        let mut release = 0u16;
        for &code in &self.held {
            if code & 3 != 3 || self.stage != Stage::Known || !self.ready() || !self.generates(code) || !self.holds_level(code) {
                release |= 1 << code;
            }
        }
        if release == 0 {
            return false;
        }
        self.held.retain(|&code| {
            if release & (1 << code) == 0 {
                true
            } else {
                self.wanted_lods.insert(code);
                false
            }
        });
        true
    }

    /// Every block level `lod` is built from is held.
    fn holds_level(&self, lod: u8) -> bool {
        self.lod_block(lod).is_some_and(|b| self.bytes.holds(b)) && self.rebuild_source(lod).is_none_or(|b| self.bytes.holds(b))
    }

    /// Blocks wanted and not held: the skin, those of the wanted levels
    /// (with the high level behind a level made again from it).
    fn missing(&self) -> Vec<(usize, usize)> {
        self.missing_blocks(false)
    }

    /// `missing`; `shown`: only what is shown first waits for, without the
    /// blocks only generated levels ask for.
    fn missing_blocks(&self, shown: bool) -> Vec<(usize, usize)> {
        let Some(h) = &self.header else {
            return Vec::new();
        };
        let skin = h.skin.filter(|_| self.skin.is_none() && !self.skin_bad);
        let levels = || self.wanted_lods.iter().filter(|&&lod| !shown || !self.generates(lod));
        skin.into_iter()
            .chain(levels().filter_map(|&lod| self.lod_block(lod)))
            .chain(levels().filter_map(|&lod| self.rebuild_source(lod)))
            .chain(self.wanted_physics.then_some(h.physics_convex).flatten())
            .chain(self.wanted_physics.then_some(h.physics_mesh).flatten())
            .filter(|b| !self.bytes.holds(*b))
            .collect()
    }

    /// A missing block that no download under way brings.
    fn uncovered(&self) -> Vec<(usize, usize)> {
        let mut missing = self.missing();
        missing.retain(|&(start, len)| {
            !self.inflight.iter().any(|(_, r)| match r {
                None => true,
                Some((s, l)) => *s <= start && s + l >= start + len,
            })
        });
        missing
    }

    /// A wanted level whose blocks are held, once the skin is known.
    fn buildable(&self) -> bool {
        self.ready() && self.wanted_lods.iter().any(|&lod| self.holds_level(lod))
    }

    /// A failed download is asked again at its retry time: while an object
    /// wants the mesh, and a missing asset only a few times.
    fn retries(&self) -> bool {
        (self.failures <= EXPECTED_FAILURES || !self.gone) && (!self.wanted_lods.is_empty() || self.wanted_physics)
    }

    /// `MeshStreamer::update` has something to do for it, now or at its
    /// retry time: a new mesh to read from the disk cache, a header to
    /// download, a block to download or a level to build.
    fn has_work(&self) -> bool {
        match self.stage {
            Stage::New => self.wanted_physics || !self.wanted_lods.is_empty(),
            Stage::ToFetch => true,
            Stage::Known => self.buildable() || (!self.local && !self.uncovered().is_empty()),
            Stage::Failed => self.retries(),
            Stage::Reading | Stage::Fetching | Stage::Unwanted => false,
        }
    }
}

/// What a job made of mesh bytes read from the disk or downloaded: the
/// bytes, and the header and skin found in them.
pub struct MeshArrival {
    bytes: MeshBytes,
    header: Option<MeshHeader>,
    face_count: Option<(usize, usize)>,
    skin: Option<Result<Arc<SkinInfo>, String>>,
    /// First high level already being prepared by the parser.
    started_high: Option<FirstTicket>,
    /// Not a mesh: why.
    invalid: Option<String>,
    /// The header goes past the bytes held (larger than the first request).
    truncated: bool,
    /// Downloaded for generated levels only: its parse is not the scene
    /// loading (`MeshStreamer::loading`).
    extra: bool,
    /// The download this result completes. None on a cache read.
    request: Option<u64>,
}

impl MeshArrival {
    /// Not a mesh, for `why`: no bytes kept, the entry takes the failure
    /// path of an invalid asset (`MeshStreamer::keep`).
    fn invalid(why: &str) -> Self {
        MeshArrival {
            bytes: MeshBytes::default(),
            header: None,
            face_count: None,
            skin: None,
            started_high: None,
            invalid: Some(why.to_owned()),
            truncated: false,
            extra: false,
            request: None,
        }
    }

    /// Its download told that the asset goes no further than `end`. A block
    /// that the header (`known` when it came before) places past that never
    /// comes, however often it is asked for: a level is drawn from another
    /// one, as when the header has none, and a skin counts as an unreadable
    /// one.
    fn ends_at(&mut self, end: usize, known: Option<&MeshHeader>) {
        let Some(header) = self.header.as_ref().or(known) else {
            return;
        };
        let past = |&(start, len): &(usize, usize)| start.saturating_add(len) > end;
        let within = |block: Option<(usize, usize)>| block.filter(|b| !past(b));
        if self.skin.is_none() && header.skin.as_ref().is_some_and(past) {
            self.skin = Some(Err("past the end of the asset".to_owned()));
        }
        let cut = MeshHeader {
            lods: header.lods.map(within),
            physics_convex: within(header.physics_convex),
            physics_mesh: within(header.physics_mesh),
            ..header.clone()
        };
        if cut == *header {
            return;
        }
        if cut.lods.iter().all(Option::is_none) {
            self.invalid = Some("every level is past its end".to_owned());
        }
        self.header = Some(cut);
    }
}

/// Parse what `bytes` holds: the header when they start the asset and it is
/// not known yet (`header`), the skin when wanted and held.
fn arrival(bytes: MeshBytes, header: Option<MeshHeader>, want_skin: bool) -> MeshArrival {
    let mut a = MeshArrival {
        bytes,
        header: None,
        face_count: None,
        skin: None,
        started_high: None,
        invalid: None,
        truncated: false,
        extra: false,
        request: None,
    };
    let header = match header {
        Some(h) => Some(h),
        None => match a.bytes.first().map(aurora_assets::parse_mesh_header) {
            Some(Ok(h)) => {
                a.header = Some(h.clone());
                Some(h)
            }
            Some(Err(AssetError::Truncated(_))) if !a.bytes.is_whole() => {
                a.truncated = true;
                None
            }
            Some(Err(e)) => {
                a.invalid = Some(e.to_string());
                None
            }
            None => None,
        },
    };
    a.face_count = header.as_ref().and_then(|h| finest_face_count(h, &a.bytes));
    if want_skin
        && let Some(range) = header.and_then(|h| h.skin)
        && let Some(section) = a.bytes.section(range)
    {
        a.skin = Some(read_skin(section));
    }
    a
}

fn read_skin(section: &[u8]) -> Result<Arc<SkinInfo>, String> {
    aurora_assets::decode_skin(section).map(Arc::new).map_err(|e| e.to_string())
}

/// Info about a mesh needed for placement.
#[derive(Clone)]
pub struct MeshMeta {
    pub skin: Option<Arc<SkinInfo>>,
    /// Byte size of each LOD (lowest .. high), for the render cost.
    pub lod_bytes: [u32; 4],
}

/// What is held of a mesh, for the readers of its geometry outside the
/// scene (feet on rigged shoes, media faces).
#[derive(Clone)]
pub struct MeshView {
    pub header: MeshHeader,
    pub bytes: MeshBytes,
    pub skin: Option<Arc<SkinInfo>>,
    /// Its skin block did not decode: it will never come.
    pub skin_bad: bool,
}

impl MeshView {
    /// The finest level of detail held, at most `lod`, else the coarsest
    /// held above it.
    pub fn lod_section(&self, lod: usize) -> Option<&[u8]> {
        let held = |l: usize| self.header.lods[l].and_then(|r| self.bytes.section(r));
        (0..=lod.min(3)).rev().find_map(held).or_else(|| (lod.min(3) + 1..4).find_map(held))
    }
}

/// Why a level has no faces to give.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoFaces {
    /// It left the memory, and the disk does not have it any more, or does not answer
    /// (`idle.rs`): it may come back.
    Gone,
    /// There is nothing in it that could be used, and there never will be.
    Bad,
}

/// The finest level of detail held of a mesh, for those who want its triangles
/// outside the scene and away from the frame.
pub struct FinestLevel {
    lod: usize,
    range: (usize, usize),
    bytes: MeshBytes,
    /// Where the disk has it, for one whose file left the memory (`idle.rs`).
    file: Option<(Option<Arc<Pack>>, PathBuf, Uuid)>,
}

impl FinestLevel {
    /// Where its block is in the asset, `(start, length)`: it tells it from another
    /// level, which may be as long.
    pub fn block(&self) -> (usize, usize) {
        self.range
    }

    /// Its number, 0 to 3.
    pub fn lod(&self) -> usize {
        self.lod
    }

    /// The memory has it: the disk is not needed.
    pub fn is_held(&self) -> bool {
        self.file.is_none()
    }

    /// Its faces. On a worker: it may read the disk.
    pub fn decode(&self) -> Result<Vec<MeshFace>, NoFaces> {
        let decode = |bytes: &MeshBytes| Some(bytes.block(self.range)?.decode_lod().map_err(|_| NoFaces::Bad));
        match &self.file {
            Some((pack, file, id)) => mesh_pack::read(pack.as_deref(), file, id)
                .and_then(|bytes| decode(&bytes))
                .unwrap_or(Err(NoFaces::Gone)),
            None => decode(&self.bytes).unwrap_or(Err(NoFaces::Bad)),
        }
    }
}

/// The finest level whose block is there.
fn finest_in(header: &MeshHeader, bytes: &MeshBytes) -> Option<usize> {
    (0..4).rev().find(|&lod| header.lods[lod].is_some_and(|range| bytes.holds(range)))
}

fn finest_face_count(header: &MeshHeader, bytes: &MeshBytes) -> Option<(usize, usize)> {
    header.lods.iter().copied().enumerate().rev().find_map(|(lod, range)| {
        let section = bytes.section(range?)?;
        // Zero marks a held but unreadable LOD; a coarser one cannot stand
        // for it in selection when picking consults the finest held.
        Some((lod, aurora_assets::mesh::mesh_lod_face_count(section).unwrap_or(0)))
    })
}

/// Disk cache file of a mesh asset; None without a disk cache (an empty
/// `cache_dir`).
fn cache_path(cache_dir: &std::path::Path, id: &Uuid) -> Option<PathBuf> {
    (!cache_dir.as_os_str().is_empty()).then(|| crate::cache::path(cache_dir, "mesh", id, "mesh"))
}

/// What the mesh assets in memory hold (`MeshStreamer::held_bytes`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeldBytes {
    /// Those with any of their asset held.
    pub meshes: usize,
    pub bytes: usize,
    /// Of `bytes`, those of the meshes nothing uses any more.
    pub unused: usize,
}

/// A pass over the meshes that adds up what they hold, a part of them at a
/// time: at once, 28,000 meshes took 1.1 ms of a frame, and it would be more
/// where the system moved their memory out to the disk.
#[derive(Default)]
struct HeldPass {
    /// The meshes of this pass, as it started: one that arrives meanwhile
    /// is counted by the next.
    ids: Vec<Uuid>,
    started: bool,
    /// How many of them it has counted.
    counted: usize,
    sum: HeldBytes,
    /// The result of the last whole pass.
    last: HeldBytes,
    /// That pass had meshes to count: those of the login screen have none.
    any: bool,
}

pub struct MeshStreamer {
    /// Times `change_grid` was called: a disk read asked for before is not
    /// taken after.
    grid: u32,
    entries: FastMap<Uuid, MeshEntry>,
    raw_saves: VecDeque<Uuid>,
    held_pass: HeldPass,
    idle: idle::Idle,
    last_skin_revision: u64,
    /// The meshes `update` has something to do for (`MeshEntry::has_work`),
    /// each listed once. It only visits these: a region leaves thousands of
    /// loaded meshes behind, and walking them all at each frame cost 0.13 ms
    /// for good after one visit to a busy region (7,700 meshes).
    todo: Vec<Uuid>,
    admission: admission::Admission,
    rebuilds: rebuilds::Stats,
    by_key: FastMap<u64, Uuid>,
    next_key: u64,
    /// Downloads to rank again, or to drop (no object wants them any more),
    /// told to the fetcher at the next `update`.
    moved: Vec<(u64, f32)>,
    dropped: Vec<u64>,
    tangents: Arc<tangent_cache::Store>,
    /// Where the disk cache has the assets. None: in files.
    pack: Option<Arc<Pack>>,
    pub fetching: usize,
    /// Failures written to the log (the first ones, then one in 50).
    logged_failures: u32,
    /// Headers and skins that changed since the last skeleton check.
    /// A mesh may be worn by several avatars, including held impostors.
    pub(super) changed_meta: HashSet<Uuid>,
    /// The renderer's staging memory, given to the LOD jobs.
    pub staging: Option<Arc<StagingPool>>,
    /// Covers a first upload still inside its parser when the device is lost.
    device_epoch: u64,
    /// Bytes of mesh assets downloaded, and requests sent (`counts`).
    pub downloaded: u64,
    pub requests: u64,
    /// When `mesh load:` was last written, and the requests and the levels
    /// looked at it told.
    logged_at: Option<Instant>,
    logged_requests: u64,
    logged_levels: u64,
    logged_tangents: (u64, u64, u64),
    /// The poor levels are replaced by generated ones. The variants of a
    /// level are asked for by the scene (`variant_wanted`).
    pub repair: bool,
    /// A level is shown as uploaded first, and its generated geometry made
    /// once the scene has loaded (the module comment). False
    /// (`AURORA_LOD_AFTER_LOAD=off`): the order before, a level built
    /// generated first and nothing held back.
    pub after_load: bool,
    /// The scene is loading (`set_hold`): the generated levels asked for
    /// wait in `MeshEntry::held`.
    hold: bool,
    /// The meshes with held levels, the longest held first, each with the
    /// time its wait began (`MeshEntry::held_since`; an entry that names
    /// another time is of a wait that ended: skipped).
    held: VecDeque<(Uuid, Instant)>,
    /// Deadlines in arrival order. Only the matching entry may flush.
    pending_saves: VecDeque<(Uuid, Instant)>,
    /// Next entry for the idle scan. Releases still start at the oldest.
    local_cursor: usize,
    /// The same without room for a batch, when a single level starts now
    /// and then: from the oldest, past those that cannot start yet.
    oldest_cursor: usize,
    /// The time of the frame (`set_hold`): when a wait begins.
    clock: Instant,
    /// The meshes whose generated levels were asked for, or let go, while
    /// the scene was calm, each listed once (`MeshEntry::watched`): those
    /// with no job yet are held back when loading starts again.
    let_go: Vec<Uuid>,
    /// The downloads only generated levels asked for: they are not the
    /// scene loading (`loading`).
    extra_keys: HashSet<u64>,
    /// Jobs whose result is not kept yet: disk cache reads and parses of
    /// what arrived, and builds of what is shown first (not those of
    /// generated levels, `MeshEntry::generating`).
    parsing: usize,
    first_builds: usize,
    /// Including generated levels, for the share of the job pool.
    builds: usize,
    /// Those of `builds` that `dispatch_local` started (`MeshEntry::early`).
    paced: usize,
    /// Lighter versions of high levels tried from the disk cache alone
    /// while the scene loaded (`MeshEntry::tries_kept`), and those of them
    /// it did not keep: for the `mesh load:` line.
    kept_tried: u64,
    kept_not_kept: u64,
    /// The error a generated level may carry (lowest, low, medium, and the
    /// lighter versions of a dense high level), as a fraction of the mesh's
    /// largest dimension (`scene::lod_error_budgets`).
    pub budgets: [f32; BUDGETS],
    /// The same for a rigged mesh worn by an avatar, in metres
    /// (`scene::worn_error_budgets`).
    pub worn_budgets: [f32; BUDGETS],
}

/// In `MeshEntry::wanted_lods` and `building`: level `lod` of variant
/// `alt` (`GeomKey::Mesh::alt`).
fn wanted_code(lod: u8, alt: u8) -> u8 {
    (lod & 3) | (alt.min(HIGH_BANDS) << 2)
}

/// `MeshEntry::made`: the four levels, their other variants, then the
/// coarser lighter versions of the high level.
const MADE_SLOTS: usize = 8 + HIGH_BANDS as usize - 1;
/// `MeshEntry::made`: not built yet.
const MADE_NONE: u8 = 0;
/// The uploaded faces of a level the repair looks at: its other variant
/// tries generated ones.
const MADE_UPLOADED: u8 = 1;
/// The uploaded faces, and nothing else to draw: a level the repair leaves
/// alone, or one it tried and kept.
const MADE_SAME: u8 = 2;
/// Generated faces: the other variant is the level as uploaded.
const MADE_GENERATED: u8 = 3;

fn made_slot(lod: u8, alt: u8) -> usize {
    match alt.min(HIGH_BANDS) {
        0 => usize::from(lod & 3),
        1 => usize::from(lod & 3) + 4,
        // (only the high level has these)
        band => 8 + usize::from(band) - 2,
    }
}

/// The error budget of variant `alt` of level `lod` (`MeshStreamer::budgets`).
fn budget_slot(lod: u8, alt: u8) -> usize {
    if lod & 3 == 3 {
        2 + usize::from(alt.clamp(1, HIGH_BANDS))
    } else {
        usize::from(lod & 3)
    }
}

/// What the generated levels did since the start (`MeshStreamer::repairs`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Repairs {
    /// Levels made again from the high level for their few triangles, for
    /// their shape or for their texture (`repair::reshape`), and levels
    /// lightened.
    pub rebuilt: u64,
    pub reshaped: u64,
    pub retextured: u64,
    pub lightened: u64,
    /// Levels looked at that were fine after all, drawn as uploaded.
    pub kept: u64,
    /// Triangles of the levels replaced, as uploaded and as drawn.
    pub uploaded_triangles: u64,
    pub drawn_triangles: u64,
    /// Time the jobs spent on it, decoding the high level included.
    pub ms: f64,
    /// Dense high levels given a lighter version, and those that had too
    /// little to lose within the error; their triangles as uploaded and in
    /// the lighter version, and the time of these jobs.
    pub high_lightened: u64,
    pub high_kept: u64,
    pub high_uploaded_triangles: u64,
    pub high_drawn_triangles: u64,
    pub high_ms: f64,
    /// Among all of these, the generated levels of meshes worn by avatars
    /// and their triangles, as uploaded and as drawn.
    pub worn_levels: u64,
    pub worn_uploaded_triangles: u64,
    pub worn_drawn_triangles: u64,
    /// Levels taken back from the disk cache (`level_cache`), made in an
    /// earlier session or before the mesh left: none of the above counts
    /// them.
    pub from_cache: u64,
}

static REBUILT: AtomicU64 = AtomicU64::new(0);
static RESHAPED: AtomicU64 = AtomicU64::new(0);
static RETEXTURED: AtomicU64 = AtomicU64::new(0);
static LIGHTENED: AtomicU64 = AtomicU64::new(0);
static KEPT: AtomicU64 = AtomicU64::new(0);
static UPLOADED_TRIANGLES: AtomicU64 = AtomicU64::new(0);
static DRAWN_TRIANGLES: AtomicU64 = AtomicU64::new(0);
static REPAIR_MICROS: AtomicU64 = AtomicU64::new(0);
static HIGH_LIGHTENED: AtomicU64 = AtomicU64::new(0);
static HIGH_KEPT: AtomicU64 = AtomicU64::new(0);
static HIGH_UPLOADED_TRIANGLES: AtomicU64 = AtomicU64::new(0);
static HIGH_DRAWN_TRIANGLES: AtomicU64 = AtomicU64::new(0);
static HIGH_MICROS: AtomicU64 = AtomicU64::new(0);
static WORN_LEVELS: AtomicU64 = AtomicU64::new(0);
static WORN_UPLOADED_TRIANGLES: AtomicU64 = AtomicU64::new(0);
static WORN_DRAWN_TRIANGLES: AtomicU64 = AtomicU64::new(0);
static FROM_CACHE: AtomicU64 = AtomicU64::new(0);

/// The disk cache keeps the generated levels of mesh `id` (`level_cache`).
fn keeps_levels(cache_dir: &std::path::Path, id: &Uuid, code: u8) -> bool {
    !cache_dir.as_os_str().is_empty() && level_cache::path(cache_dir, id, code & 3, code >> 2).is_some()
}

impl MeshStreamer {
    fn log_tangents(&mut self) {
        let stats = self.tangents.stats();
        if stats != self.logged_tangents {
            self.logged_tangents = stats;
            log::info!(
                "mesh tangents: {} faces computed for cache, {} replayed from memory, {} from disk",
                stats.0,
                stats.1,
                stats.2
            );
        }
    }

    /// At exit: lets go of the loaded meshes without freeing them, as the
    /// system takes the memory back when the process ends (`ObjectStore::
    /// leak_at_exit`; the mesh data were most of the 29-34 s of #2894 and
    /// #3134). The entries save nothing when dropped: the cache files are
    /// written as the meshes arrive.
    pub(crate) fn leak_at_exit(&mut self) {
        self.rebuilds.report(Instant::now(), true);
        self.log_tangents();
        std::mem::forget(std::mem::take(&mut self.entries));
        std::mem::forget(std::mem::take(&mut self.by_key));
        self.todo.clear();
        self.admission = Default::default();
        self.held.clear();
        (self.local_cursor, self.oldest_cursor) = (0, 0);
        self.let_go.clear();
    }

    /// `cache_dir` empty: no disk cache (tests, which run in the crate's
    /// folder: a relative `mesh/` wrote cache files among the sources).
    pub fn new(cache_dir: PathBuf) -> Self {
        Self::with_pack(cache_dir, crate::cache::mesh_pack())
    }

    fn with_pack(cache_dir: PathBuf, pack: Option<Arc<Pack>>) -> Self {
        if !cache_dir.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(cache_dir.join("mesh"));
        }
        MeshStreamer {
            grid: 0,
            entries: FastMap::default(),
            raw_saves: VecDeque::new(),
            held_pass: Default::default(),
            idle: Default::default(),
            last_skin_revision: 0,
            todo: Vec::new(),
            admission: Default::default(),
            rebuilds: Default::default(),
            by_key: FastMap::default(),
            next_key: 1,
            moved: Vec::new(),
            dropped: Vec::new(),
            tangents: Arc::new(tangent_cache::Store::new(cache_dir, pack.clone())),
            pack,
            fetching: 0,
            logged_failures: 0,
            changed_meta: HashSet::new(),
            staging: None,
            device_epoch: 0,
            downloaded: 0,
            requests: 0,
            logged_at: None,
            logged_requests: 0,
            logged_levels: 0,
            logged_tangents: (0, 0, 0),
            repair: false,
            after_load: super::lod_hold::longest().is_some(),
            hold: false,
            held: VecDeque::new(),
            pending_saves: VecDeque::new(),
            local_cursor: 0,
            oldest_cursor: 0,
            clock: Instant::now(),
            let_go: Vec::new(),
            extra_keys: HashSet::new(),
            parsing: 0,
            first_builds: 0,
            paced: 0,
            builds: 0,
            kept_tried: 0,
            kept_not_kept: 0,
            // (those of a level of detail factor of 2 on a screen 1080 high)
            budgets: [0.017, 0.0085, 0.0021, 0.00027, 0.00053, 0.0011],
            worn_budgets: [0.075, 0.037, 0.0094, 0.00064, 0.0017, 0.0039],
        }
    }

    /// Another grid's store (`Scene::change_store`): the meshes of the grid
    /// left are forgotten, as the same id can be another mesh there. Those
    /// made on this computer stay. What is still on its way for the others
    /// is cancelled, or finds nothing waiting for it.
    pub fn change_grid(&mut self, cache_dir: PathBuf, jobs: &Jobs) {
        let _ = std::fs::create_dir_all(cache_dir.join("mesh"));
        self.log_tangents();
        self.tangents = Arc::new(tangent_cache::Store::new(cache_dir, self.pack.clone()));
        self.logged_tangents = (0, 0, 0);
        let left: Vec<Uuid> = self.entries.iter().filter(|(_, e)| !e.local).map(|(id, _)| *id).collect();
        let mut old = Vec::with_capacity(left.len());
        self.grid += 1;
        for id in left {
            let Some(e) = self.entries.remove(&id) else { continue };
            self.forget_builds(&e);
            self.changed_meta.insert(id);
            old.push(e);
        }
        jobs.discard(old);
        self.dropped.extend(self.by_key.drain().map(|(key, _)| key));
        self.extra_keys.clear();
        self.moved.clear();
        self.raw_saves.clear();
        self.pending_saves.clear();
        let entries = &self.entries;
        self.held.retain(|(id, _)| entries.contains_key(id));
        (self.local_cursor, self.oldest_cursor) = (0, 0);
        self.let_go.retain(|id| entries.contains_key(id));
        self.todo.retain(|id| entries.get(id).is_some_and(|e| e.queued));
    }

    /// What the generated levels did since the start of the session.
    pub fn repairs() -> Repairs {
        Repairs {
            rebuilt: REBUILT.load(Ordering::Relaxed),
            reshaped: RESHAPED.load(Ordering::Relaxed),
            retextured: RETEXTURED.load(Ordering::Relaxed),
            lightened: LIGHTENED.load(Ordering::Relaxed),
            kept: KEPT.load(Ordering::Relaxed),
            uploaded_triangles: UPLOADED_TRIANGLES.load(Ordering::Relaxed),
            drawn_triangles: DRAWN_TRIANGLES.load(Ordering::Relaxed),
            ms: REPAIR_MICROS.load(Ordering::Relaxed) as f64 / 1e3,
            high_lightened: HIGH_LIGHTENED.load(Ordering::Relaxed),
            high_kept: HIGH_KEPT.load(Ordering::Relaxed),
            high_uploaded_triangles: HIGH_UPLOADED_TRIANGLES.load(Ordering::Relaxed),
            high_drawn_triangles: HIGH_DRAWN_TRIANGLES.load(Ordering::Relaxed),
            high_ms: HIGH_MICROS.load(Ordering::Relaxed) as f64 / 1e3,
            worn_levels: WORN_LEVELS.load(Ordering::Relaxed),
            worn_uploaded_triangles: WORN_UPLOADED_TRIANGLES.load(Ordering::Relaxed),
            worn_drawn_triangles: WORN_DRAWN_TRIANGLES.load(Ordering::Relaxed),
            from_cache: FROM_CACHE.load(Ordering::Relaxed),
        }
    }

    /// Ask for a LOD of a mesh; geometry arrives later as `JobResult::Geometry`.
    pub fn want(&mut self, id: Uuid, lod: u8) {
        self.ask(id, lod, 0);
        if let Some(e) = self.entries.get_mut(&id) {
            let code = wanted_code(lod, 0);
            if code == 3 {
                e.prefer(HighView::default());
            }
            if !e.building.contains_key(&code) {
                e.external |= 1 << code;
            }
        }
    }

    /// `want` for a geometry of the scene, of the level (`alt` false) or of
    /// its other variant (`GeomKey::Mesh::alt`).
    pub fn want_variant(&mut self, id: Uuid, lod: u8, alt: u8) {
        self.entries.entry(id).or_default().in_scene = true;
        self.ask(id, lod, alt);
    }

    /// The scene has a geometry of the mesh: one built for an export, or
    /// asked for and let go meanwhile, gets there without `want_variant`.
    pub(super) fn enter_scene(&mut self, id: &Uuid) {
        if let Some(e) = self.entries.get_mut(id) {
            e.in_scene = true;
        }
    }

    fn ask(&mut self, id: Uuid, lod: u8, alt: u8) {
        let e = self.entries.entry(id).or_default();
        e.repair = self.repair;
        e.after_load = self.after_load;
        let code = wanted_code(lod, alt);
        // The result already on its way serves a new user of the same key.
        // Leaving another request queued could build it again just after
        // on_geometry_done removed it from the in-flight set.
        if e.building.contains_key(&code) {
            return;
        }
        if self.after_load && e.generates(code) && !e.wanted_lods.contains(&code) {
            let kept = keeps_levels(&self.tangents.dir, &id, code);
            if !self.hold || e.quick(code, kept) {
                if !self.hold && !std::mem::replace(&mut e.watched, true) {
                    self.let_go.push(id);
                }
            } else if e.tries_kept(code, kept) {
                // (a short job, which `on_not_kept` ends when nothing is kept)
                e.kept_tries |= 1 << code;
            } else {
                // (its header is known: the level it replaces was built)
                e.held.insert(code);
                Self::park(&mut self.held, id, e, self.clock);
                return;
            }
        }
        e.wanted_lods.insert(code);
        if e.stage == Stage::Unwanted {
            e.stage = Stage::ToFetch;
        }
        Self::attend(&mut self.todo, id, e);
    }

    /// The scene is loading, or calm (`scene::lod_hold`). While it loads,
    /// the generated levels asked for are held back: the uploaded ones are
    /// drawn meanwhile, and neither the high level's block nor the
    /// simplifier compete with what arrives (a lighter version of the high
    /// level is tried from the disk cache first, `MeshEntry::tries_kept`).
    /// Those asked for while it was
    /// calm whose job has not started wait again (a download under way
    /// ends, and its bytes are kept); a job queued or running finishes.
    /// Once calm, `update` lets them all go. `now`: the time of the frame,
    /// from which the levels held next wait.
    pub fn set_hold(&mut self, hold: bool, now: Instant) {
        self.clock = now;
        if hold && !self.hold {
            for id in std::mem::take(&mut self.let_go) {
                let Some(e) = self.entries.get_mut(&id) else {
                    continue;
                };
                e.watched = false;
                let back: Vec<u8> = e
                    .wanted_lods
                    .iter()
                    .copied()
                    .filter(|&code| e.generates(code) && !e.quick(code, keeps_levels(&self.tangents.dir, &id, code)))
                    .filter(|&code| e.kept_tries & (1 << code) == 0)
                    .collect();
                for code in back {
                    if e.tries_kept(code, keeps_levels(&self.tangents.dir, &id, code)) {
                        e.kept_tries |= 1 << code;
                        continue;
                    }
                    e.wanted_lods.remove(&code);
                    e.held.insert(code);
                }
                if !e.held.is_empty() {
                    Self::park(&mut self.held, id, e, now);
                }
            }
        }
        self.hold = hold;
    }

    /// The wait of the held levels of a mesh begins, unless it waits
    /// already.
    fn park(held: &mut VecDeque<(Uuid, Instant)>, id: Uuid, e: &mut MeshEntry, now: Instant) {
        if e.held_since.is_none() {
            e.held_since = Some(now);
            held.push_back((id, now));
        }
    }

    /// Let go the levels of the meshes held since `limit` or before,
    /// although the scene still loads: they waited long enough
    /// (`scene::lod_hold`: a region that never stops streaming). Each mesh
    /// waits its own time: those of a long arrival go as they came, a few
    /// at a frame, where letting all the held ones go with the oldest
    /// flooded the job pool (5,600 meshes at once on the grid: 175 s of
    /// jobs in 20 s, frames of 80 ms). These are not held back again.
    /// How many meshes were let go.
    pub fn release_held_since(&mut self, limit: Instant) -> usize {
        let mut meshes = 0;
        while let Some(&(id, since)) = self.held.front().filter(|(_, since)| *since <= limit) {
            self.held.pop_front();
            self.local_cursor = self.local_cursor.saturating_sub(1);
            self.oldest_cursor = self.oldest_cursor.saturating_sub(1);
            meshes += usize::from(self.let_go_of(id, since, false));
        }
        meshes
    }

    /// Avoid spending later frames walking over finished requests.
    /// VecDeque shifts the shorter side. Bound this work even for a
    /// queue of thousands, keeping the oldest requests at the front.
    const MAX_HELD_SHIFT: usize = 64;

    fn skip_finished(held: &mut VecDeque<(Uuid, Instant)>, index: usize, other: &mut usize) -> usize {
        if index.min(held.len() - 1 - index) <= Self::MAX_HELD_SHIFT {
            held.remove(index);
            // Keep the other scan on the same request.
            if index < *other {
                *other -= 1;
            }
            index
        } else {
            // Let the usual release discard the timestamp in the middle.
            index + 1
        }
    }

    /// Start a few generated levels now, without a fetcher or another
    /// visit through `todo` (new arrivals may take priority next frame).
    /// Bound both the walk and the jobs. Keep the queue in age order,
    /// including meshes awaiting a download or a second local batch.
    pub(super) fn build_held_local(&mut self, jobs: &Jobs, rig: &Arc<super::anim::Rig>, room: usize) -> usize {
        if room == 0 || !self.by_key.is_empty() {
            return 0;
        }
        self.dispatch_local(jobs, rig, room, None)
    }

    /// The builds of generated levels under way, repairs included.
    pub(super) fn generated_builds(&self) -> usize {
        self.builds.saturating_sub(self.first_builds)
    }

    /// The regular queue already tracks demand, cancellation and age.
    /// When pacing the high levels, send the other requests back to
    /// normal admission after their usual wait. Reserve room for primary
    /// meshes even if a network request is still in flight.
    pub(super) fn dispatch_local(
        &mut self,
        jobs: &Jobs,
        rig: &Arc<super::anim::Rig>,
        room: usize,
        pace: Option<super::lod_hold::Pace>,
    ) -> usize {
        self.dispatch_by_demand(jobs, rig, room, pace, None)
    }

    pub(super) fn dispatch_by_demand(
        &mut self,
        jobs: &Jobs,
        rig: &Arc<super::anim::Rig>,
        room: usize,
        pace: Option<super::lod_hold::Pace>,
        users: Option<&dyn Fn(GeomKey) -> usize>,
    ) -> usize {
        self.dispatch_levels(jobs, rig, room, pace, users, None)
    }

    pub(super) fn dispatch_levels(
        &mut self,
        jobs: &Jobs,
        rig: &Arc<super::anim::Rig>,
        room: usize,
        pace: Option<super::lod_hold::Pace>,
        users: Option<&dyn Fn(GeomKey) -> usize>,
        window: Option<FollowUp>,
    ) -> usize {
        let mut group = Vec::new();
        let building = if pace.is_some() { self.generated_builds() } else { 0 };
        let room = room.saturating_sub(building);
        if room == 0 && pace.is_some_and(|p| !p.calm && self.held.front().is_none_or(|&(_, at)| !p.expired(at))) {
            // No work can start and even the oldest request is young.
            // Keep the next eligible mesh at the cursor.
            return 0;
        }
        // Even when the region stays busy, never release a whole batch of
        // expensive variants just because their timer ran out: one, the
        // oldest that can start and not the one the scan has reached. The
        // repairs under way do not keep it back, only another one of these.
        let single = room == 0 && self.paced == 0 && pace.is_some_and(|p| p.overdue);
        let mut started = 0;
        let (cursor, other) = if single {
            (&mut self.oldest_cursor, &mut self.local_cursor)
        } else {
            (&mut self.local_cursor, &mut self.oldest_cursor)
        };
        let mut index = *cursor;
        let queued = self.held.len();
        // Visit each entry at most once, even when wrapping a short queue.
        let scan = if pace.is_some() { 16 } else { super::lod_hold::LOCAL_BATCH };
        for _ in 0..self.held.len().min(scan) {
            if index >= self.held.len() {
                index = 0;
            }
            let (id, since) = self.held[index];
            if single && pace.is_some_and(|p| !p.calm && !p.expired(since)) {
                // From here on every request is too young: the next one to
                // go is at the front.
                index = 0;
                break;
            }
            let Some(e) = self.entries.get_mut(&id).filter(|e| e.held_since == Some(since)) else {
                index = Self::skip_finished(&mut self.held, index, other);
                continue;
            };
            let overdue = pace.is_some_and(|p| p.expired(since));
            if pace.is_some_and(|p| p.calm || overdue) && e.release_other() {
                Self::attend(&mut self.todo, id, e);
                if e.held.is_empty() {
                    e.held_since = None;
                    index = Self::skip_finished(&mut self.held, index, other);
                    continue;
                }
            }
            // Once the scene is calm nothing is left to wait for.
            let slots = if let Some(window) = &window {
                window.limit
            } else {
                room.max(usize::from(single && pace.is_some_and(|p| overdue || p.calm)))
            };
            if started >= slots
                || (window.is_some() && started > 0 && e.needs_slot)
                || e.stage != Stage::Known
                || e.queued
                // (a retry of a level withdrawn since leaves its time behind)
                || e.retry_at.is_some_and(|t| self.clock < t)
                || (e.skin.is_some() && pace.is_none())
                || !e.ready()
                || !e.wanted_lods.is_empty()
                || !e.building.is_empty()
            {
                index += 1;
                continue;
            }
            // Even two workers can start one of several levels. The
            // others keep their original place and maximum wait. A mesh
            // has at most 16 codes. Pick them in a stable order.
            // Once all high builds are finished, the very last request
            // may be a reduction of an already displayed lower level.
            // Use one free slot on the same terms, never the backstop.
            let lower = queued == 1
                && self.repair
                && building == 0
                && !single
                && !overdue
                && pace.is_some_and(|p| !p.calm)
                && users.is_some_and(|count| e.lone_lighten().is_some_and(|lod| count(GeomKey::Mesh { id, lod, alt: 1 }) > 0))
                && jobs.spare_workers() > 1;
            let users = users.filter(|_| jobs.workers() == 2 && !overdue && e.held.len() > 1);
            // The follow-up must belong to a different mesh.
            let entry_limit = if window.is_some() { started + 1 } else { slots };
            while started < entry_limit {
                let Some(code) = e.next_local(id, pace.is_some() && !lower, users) else {
                    break;
                };
                e.held.remove(&code);
                e.wanted_lods.insert(code);
                e.needs_slot = false;
                e.early |= 1 << code;
                started += 1;
            }
            if e.held.is_empty() {
                e.held_since = None;
                index = Self::skip_finished(&mut self.held, index, other);
            } else {
                index += 1;
            }
            if e.wanted_lods.is_empty() {
                continue;
            }
            let before = self.builds;
            Self::build(
                jobs,
                id,
                e,
                rig,
                self.staging.as_ref(),
                (self.budgets, self.worn_budgets),
                (
                    &self.tangents,
                    &mut self.first_builds,
                    &mut self.builds,
                    lower,
                    window.is_some().then_some(&mut group),
                ),
            );
            self.paced += self.builds - before;
            self.admission.depth.also_started(self.builds - before);
            if started == slots {
                break;
            }
        }
        if let Some(window) = window {
            submit_reductions(jobs, group, window);
        }
        *cursor = if single && started > 0 { 0 } else { index };
        started
    }

    /// The scene is calm: every held level is asked for, and held back
    /// again if loading starts before its job does. How many meshes were
    /// let go.
    pub fn release_held(&mut self) -> usize {
        let mut meshes = 0;
        (self.local_cursor, self.oldest_cursor) = (0, 0);
        for (id, since) in std::mem::take(&mut self.held) {
            meshes += usize::from(self.let_go_of(id, since, true));
        }
        meshes
    }

    /// The levels of mesh `id` held since `since` are asked for (`again`:
    /// and held back again if loading starts before their job does).
    /// False: that wait ended already (the mesh is no longer drawn, or
    /// was let go).
    fn let_go_of(&mut self, id: Uuid, since: Instant, again: bool) -> bool {
        let Some(e) = self.entries.get_mut(&id) else {
            return false;
        };
        if e.held_since != Some(since) {
            return false;
        }
        e.held_since = None;
        if e.held.is_empty() {
            return false;
        }
        e.wanted_lods.extend(e.held.drain());
        if again && !std::mem::replace(&mut e.watched, true) {
            self.let_go.push(id);
        }
        Self::attend(&mut self.todo, id, e);
        true
    }

    /// Meshes with generated levels held back.
    pub fn held(&self) -> usize {
        self.held.len()
    }

    /// Since when the mesh held the longest waits.
    pub fn held_since(&self) -> Option<Instant> {
        let waits = |(id, since): &&(Uuid, Instant)| self.entries.get(id).is_some_and(|e| e.held_since == Some(*since));
        self.held.iter().find(waits).map(|(_, since)| *since)
    }

    /// Keep the uploaded level as a stand-in while the generated one is
    /// held back, including an early build that has not reached the GPU.
    pub fn held_back(&self, id: &Uuid, lod: u8, alt: u8) -> bool {
        let code = wanted_code(lod, alt);
        self.entries
            .get(id)
            .is_some_and(|e| e.held.contains(&code) || e.early & (1 << code) != 0)
    }

    /// The generated geometry of level `lod` of mesh `id` takes a while:
    /// its level is to be downloaded for or simplified, perhaps held back
    /// meanwhile. An object with nothing to draw shows the level as
    /// uploaded until it comes (`Scene::stand_in`, lod_hold.rs).
    pub fn slow_variant(&self, id: &Uuid, lod: u8, alt: u8) -> bool {
        let code = wanted_code(lod, alt);
        self.after_load
            && self
                .entries
                .get(id)
                .is_some_and(|e| e.generates(code) && !e.quick(code, keeps_levels(&self.tangents.dir, id, code)))
    }

    /// Meshes are arriving: a download under way that what is shown first
    /// waits for (a header, a level as uploaded, a skin; not the blocks
    /// only generated levels asked for), a disk cache read or a parse whose
    /// result is not kept yet, or a first geometry not on the GPU yet. The
    /// downloads and jobs of the generated levels themselves do not count:
    /// they would hold each other back. Nor does a mesh that cannot be
    /// asked for (no capability yet, a retry time ahead) and holds no level
    /// to build: nothing of it is on its way, and its retry can be minutes
    /// ahead.
    pub fn loading(&self) -> bool {
        self.by_key.len() > self.extra_keys.len() || self.parsing > 0 || self.first_builds > 0 || self.admission.waiting_first > 0
    }

    /// The builds under way of an entry that goes are no longer waited for.
    fn forget_builds(&mut self, e: &MeshEntry) {
        self.admission.waiting_first -= usize::from(e.deferred_first);
        let first = e.building.len().saturating_sub(e.generating.count_ones() as usize);
        self.first_builds = self.first_builds.saturating_sub(first);
        self.builds = self.builds.saturating_sub(e.building.len());
        self.paced = self.paced.saturating_sub((e.early & e.generating).count_ones() as usize);
    }

    /// Fetch collision blocks only while the build inspector needs them.
    pub fn want_physics(&mut self, id: Uuid, wanted: bool) {
        let e = self.entries.entry(id).or_default();
        e.wanted_physics = wanted;
        if !wanted {
            self.admission.withdrawn(e);
        }
        if wanted && e.stage == Stage::Unwanted {
            e.stage = Stage::ToFetch;
        }
        Self::attend(&mut self.todo, id, e);
    }

    /// An object using a mesh covers `px` pixels on screen (`own`: worn by
    /// our avatar). Its downloads still waiting move up to the nearest user;
    /// ours go in the urgent lane.
    pub fn need(&mut self, id: Uuid, px: f32, own: bool) {
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        if px <= e.px && (e.own || !own) {
            return;
        }
        let was = e.lane();
        e.px = e.px.max(px);
        e.own |= own;
        let (lane, priority) = e.lane();
        if e.inflight.is_empty() {
            return;
        }
        if lane != was.0 {
            // (a new request under the same key replaces the waiting one)
            self.moved.extend(e.inflight.iter().map(|(key, _)| (*key, f32::NAN)));
        } else if fetch_priority::changed(e.sent, priority) {
            e.sent = priority;
            self.moved.extend(e.inflight.iter().map(|(key, _)| (*key, priority)));
        }
    }

    /// The scene let the last geometry of the mesh go. An export or
    /// inspector may still need the asset: neither owns a geometry cache
    /// entry, and its requests stay.
    pub(super) fn leave_scene(&mut self, id: &Uuid) {
        let Some(e) = self.entries.get_mut(id) else {
            return;
        };
        // (used until now: the last of those that nothing uses)
        (e.in_scene, e.idle) = (false, 0);
        if e.external == 0 && !e.wanted_physics {
            self.unwant(id);
        }
    }

    /// No object uses the mesh any more (the scene let all its geometries
    /// go). Its downloads still waiting for a slot are dropped, as Firestorm
    /// drops pending mesh requests whose volumes are gone; those already
    /// sent end, and are ignored. Wanted again, what is missing is asked
    /// again.
    pub fn unwant(&mut self, id: &Uuid) {
        let Some(e) = self.entries.get_mut(id) else {
            return;
        };
        e.in_scene = false;
        e.wanted_lods.clear();
        e.external = 0;
        e.held.clear();
        e.held_since = None;
        // (those being built end by themselves)
        e.kept_tries &= e.generating;
        e.wanted_physics = false;
        self.admission.withdrawn(e);
        e.px = 0.0;
        e.own = false;
        // A reply already being parsed is no longer in the fetcher.
        e.inflight.retain(|&(key, _)| {
            if self.by_key.remove(&key).is_some() {
                self.extra_keys.remove(&key);
                self.dropped.push(key);
                false
            } else {
                true
            }
        });
        if e.inflight.is_empty() && matches!(e.stage, Stage::Fetching | Stage::ToFetch) {
            e.stage = Stage::Unwanted;
        }
    }

    /// List a mesh for `update`, once.
    fn attend(todo: &mut Vec<Uuid>, id: Uuid, e: &mut MeshEntry) {
        if !std::mem::replace(&mut e.queued, true) {
            todo.push(id);
        }
    }

    /// What is held of a mesh, once its header is known.
    pub fn view(&self, id: &Uuid) -> Option<MeshView> {
        let e = self.entries.get(id)?;
        Some(MeshView {
            header: e.header.clone()?,
            bytes: e.bytes.clone(),
            skin: e.skin.clone(),
            skin_bad: e.skin_bad,
        })
    }

    /// The finest level of detail held of mesh `id`, by the disk alone if its file left
    /// the memory. None while no level is held.
    pub fn finest_level(&self, id: &Uuid) -> Option<FinestLevel> {
        let e = self.entries.get(id)?;
        let header = e.header.as_ref()?;
        let rests = e.rests();
        let lod = if rests { e.rested } else { finest_in(header, &e.bytes) }?;
        let range = header.lods[lod]?;
        // (the name of a file costs a hash: only for those that need it)
        let file = rests.then(|| cache_path(&self.tangents.dir, id)).flatten();
        Some(FinestLevel {
            lod,
            range,
            bytes: e.bytes.clone(),
            file: file.map(|file| (self.pack.clone(), file, *id)),
        })
    }

    /// The same level (0 to 3), and what decodes its triangles away from the
    /// frame: for the footprints of the maps (`world::footprints`). A rigged
    /// mesh has no triangles to give, whatever is held of it: its shape is
    /// its skeleton's.
    pub fn finest_held(&self, id: &Uuid) -> Option<(u8, impl FnOnce() -> Result<Vec<MeshFace>, NoFaces> + Send + 'static + use<>)> {
        let level = self.finest_level(id)?;
        let e = self.entries.get(id)?;
        let rigged = e.skin.is_some() || e.header.as_ref()?.skin.is_some();
        let lod = if rigged { 3 } else { level.lod as u8 };
        Some((lod, move || if rigged { Err(NoFaces::Bad) } else { level.decode() }))
    }

    /// TE slots of the finest LOD held, including empty material slots.
    pub fn face_count(&self, id: &Uuid) -> Option<usize> {
        let entry = self.entries.get(id)?;
        let (lod, count) = entry.face_count?;
        (count != 0 && entry.invalid_lods.load(Ordering::Relaxed) & (1 << lod) == 0).then_some(count)
    }

    /// LLMeshRepository::getEstTrianglesMax / LLMeshCostData::init: the
    /// largest LOD estimate, also before skin data arrives. Unknown is zero.
    pub fn estimated_max_triangles(&self, id: &Uuid) -> f32 {
        self.entries.get(id).and_then(|e| e.header.as_ref()).map_or(0.0, |h| {
            h.lods
                .iter()
                .map(|lod| (lod.map_or(0, |(_, size)| size) as f32 - 384.0).max(16.0) / 16.0)
                .fold(0.0, f32::max)
        })
    }

    /// A local import can replace both the data and the joint overrides
    /// at the same address under the same ID. Do not retain the old skin
    /// or use its address as an identity.
    pub(super) fn skin_revision(&self, id: &Uuid) -> u64 {
        self.entries
            .get(id)
            .filter(|e| e.ready() && e.skin.is_some())
            .map_or(0, |e| e.skin_revision)
    }

    /// Read the same skin as `meta` without taking an owning reference
    /// for each object in an attachment tree.
    pub(super) fn skin(&self, id: &Uuid) -> Option<&SkinInfo> {
        self.entries.get(id).filter(|e| e.ready())?.skin.as_deref()
    }

    pub fn meta(&self, id: &Uuid) -> Option<MeshMeta> {
        let e = self.entries.get(id).filter(|e| e.ready())?;
        let h = e.header.as_ref()?;
        let lod_bytes = h.lods.map(|l| l.map(|(_, size)| size as u32).unwrap_or(0));
        Some(MeshMeta {
            skin: e.skin.clone(),
            lod_bytes,
        })
    }

    /// What undoes the bind shape a skinned mesh's geometry holds
    /// (`build_mesh_lod`), for an object that draws it without a skeleton;
    /// None for a mesh without a skin (or not known yet) and for a bind
    /// shape that cannot be undone.
    pub fn unbind(&self, id: &Uuid) -> Option<glam::Mat4> {
        let e = self.entries.get(id).filter(|e| e.ready())?;
        let bind = e.skin.as_ref()?.bind_shape;
        (bind.determinant().abs() > 1e-12).then(|| bind.inverse())
    }

    /// In-memory meshes for local previews and offline fixtures; no asset fetch.
    pub fn insert_local(&mut self, id: Uuid, data: Arc<Vec<u8>>, header: MeshHeader, skin: Option<Arc<SkinInfo>>) {
        let bytes = MeshBytes::whole(data);
        self.last_skin_revision += 1;
        let old = self.entries.insert(
            id,
            MeshEntry {
                face_count: finest_face_count(&header, &bytes),
                bytes,
                header: Some(header),
                skin,
                skin_revision: self.last_skin_revision,
                stage: Stage::Known,
                local: true,
                plain: true,
                ..Default::default()
            },
        );
        if let Some(old) = old {
            self.forget_builds(&old);
        }
        self.changed_meta.insert(id);
    }

    /// A mesh held in memory has its poor levels replaced like a downloaded
    /// one (AURORA_DEMO_LOD_REPAIR).
    pub fn repair_local(&mut self, id: &Uuid) {
        if let Some(e) = self.entries.get_mut(id) {
            e.plain = false;
        }
    }

    /// An avatar wears this rigged mesh: the levels generated from now on
    /// take the error of a worn mesh (`worn_budgets`), which the size of
    /// the avatar gives and not the mesh's own. A mesh only seen on an
    /// animated object, whose level comes from its own animated box, keeps
    /// the error of its own size.
    pub fn mark_worn(&mut self, id: &Uuid) {
        if let Some(e) = self.entries.get_mut(id) {
            e.worn = true;
        }
    }

    /// The variant of its geometry (`GeomKey::Mesh::alt`) an object draws
    /// level `lod` of mesh `id` from, when it is to draw the generated
    /// version of the level (`generated` not 0: the repair of poor levels
    /// is on, or for the high level the lighter version the object's size
    /// on screen asks for, `scene::high_band`) or the uploaded one. The
    /// other variant when the level differs and the geometry built first is
    /// not the one asked for now; a lighter version of the high level that
    /// had too little to lose gives way to a finer one.
    pub fn variant_wanted(&self, id: &Uuid, lod: u8, generated: u8) -> u8 {
        let Some(e) = self.entries.get(id).filter(|e| !e.plain) else {
            return 0;
        };
        match e.made(lod, 0) {
            MADE_GENERATED => u8::from(generated == 0),
            MADE_UPLOADED if lod & 3 == 3 => (1..=generated.min(HIGH_BANDS))
                .rev()
                .find(|&band| e.made(lod, band) != MADE_SAME)
                .unwrap_or(0),
            MADE_UPLOADED => u8::from(generated > 0 && e.made(lod, 1) != MADE_SAME),
            _ => 0,
        }
    }

    /// Level `lod` of mesh `id` may be drawn another way when the setting
    /// changes: what is drawn with it is looked at again.
    pub fn level_varies(&self, id: &Uuid, lod: u8) -> bool {
        self.entries
            .get(id)
            .is_some_and(|e| !e.plain && matches!(e.made(lod, 0), MADE_GENERATED | MADE_UPLOADED))
    }

    /// Level `lod` of mesh `id` is known to have generated faces that
    /// replace the uploaded ones when the setting is on.
    pub fn level_replaced(&self, id: &Uuid, lod: u8) -> bool {
        self.entries.get(id).is_some_and(|e| {
            !e.plain
                && match e.made(lod, 0) {
                    MADE_GENERATED => true,
                    MADE_UPLOADED => e.made(lod, 1) == MADE_GENERATED,
                    _ => false,
                }
        })
    }
    pub fn remove_local(&mut self, id: &Uuid) {
        if let Some(old) = self.entries.remove(id) {
            self.forget_builds(&old);
            self.changed_meta.insert(*id);
        }
    }

    /// Live snapshots can hold large CPU buffers too: release their last
    /// allocation off the frame thread once geometry retirement is safe.
    pub fn retire_local(&mut self, id: &Uuid, jobs: &Jobs) {
        if let Some(entry) = self.entries.remove(id) {
            self.forget_builds(&entry);
            self.changed_meta.insert(*id);
            jobs.discard(entry);
        }
    }

    pub fn insert_demo_skin(&mut self, id: Uuid, skin: SkinInfo) {
        self.changed_meta.insert(id);
        self.last_skin_revision += 1;
        let old = self.entries.insert(
            id,
            MeshEntry {
                skin: Some(Arc::new(skin)),
                skin_revision: self.last_skin_revision,
                header: Some(MeshHeader {
                    header_size: 0,
                    lods: [Some((0, 1)); 4],
                    skin: None,
                    physics_convex: None,
                    physics_mesh: None,
                    version: 1,
                    creator: uuid::Uuid::nil(),
                }),
                stage: Stage::Known,
                local: true,
                ..Default::default()
            },
        );
        if let Some(old) = old {
            self.forget_builds(&old);
        }
    }

    /// AURORA_DEMO_CLOUD=self: a mesh the asset server answered 404 for, as
    /// `on_fetch` leaves it (no asset fetch offline).
    pub fn insert_demo_unavailable(&mut self, id: Uuid) {
        self.entries.entry(id).or_default();
        self.fail(id, Duration::from_secs(600), true);
    }

    pub fn insert_demo_static(&mut self, id: Uuid) {
        self.insert_demo_skin(id, SkinInfo::default());
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.skin = None;
        }
    }

    /// The mesh asset is not expected any more: missing on the asset server
    /// or invalid (LLMeshHeaderHandler::processFailure marks every LOD
    /// unavailable at once), or its download failed again and again. It may
    /// still come (`retry_delay`): until then, the retries under way do not
    /// put its wearer back in the cloud.
    pub fn failed(&self, id: &Uuid) -> bool {
        self.entries.get(id).is_some_and(|e| e.gone || e.failures > EXPECTED_FAILURES)
    }

    /// "Reload avatar" (`app/avatar_reload.rs`): a mesh given up or waiting
    /// for its next retry is asked again at once, with its failures
    /// forgotten, as if no download had failed. A mesh loaded or on its way
    /// is left alone. Whether it was asked again.
    pub fn retry_failed(&mut self, id: &Uuid) -> bool {
        let Some(e) = self.entries.get_mut(id).filter(|e| !e.local && e.failures > 0) else {
            return false;
        };
        e.failures = 0;
        e.gone = false;
        e.retry_at = None;
        Self::attend(&mut self.todo, *id, e);
        true
    }

    #[cfg(test)]
    pub(super) fn test_build(&mut self, id: Uuid, lod: u8, alt: u8) -> u64 {
        self.builds += 1;
        self.first_builds += 1;
        self.entries.entry(id).or_default().begin_build(wanted_code(lod, alt)).unwrap()
    }

    /// For the scene's tests: a geometry of the scene uses mesh `id`.
    #[cfg(test)]
    pub(super) fn test_in_scene(&self, id: &Uuid) -> bool {
        self.entries.get(id).is_some_and(|e| e.in_scene)
    }

    /// For the scene's tests: mesh `id` known, its level `lod` built as
    /// uploaded, which the repair would look at.
    #[cfg(test)]
    pub(super) fn test_uploaded_level(&mut self, id: Uuid, lod: u8) {
        let e = self.entries.entry(id).or_default();
        e.stage = Stage::Known;
        e.repair = true;
        e.after_load = true;
        e.made[made_slot(lod, 0)].store(MADE_UPLOADED, Ordering::Relaxed);
    }

    /// A repair under way that never ends.
    #[cfg(test)]
    pub(super) fn test_generated_build(&mut self) {
        self.builds += 1;
    }

    /// Diagnostic: the state of a mesh asset, without requesting it.
    pub fn describe(&self, id: &Uuid) -> String {
        let Some(e) = self.entries.get(id) else {
            return "not requested".into();
        };
        let state = match e.stage {
            Stage::New if e.rests() => "on the disk",
            Stage::New => "new",
            Stage::Reading => "reading the disk cache",
            Stage::ToFetch => "waiting to download",
            Stage::Fetching => "downloading its header",
            Stage::Known if !e.inflight.is_empty() => "downloading blocks",
            Stage::Known if e.ready() => "loaded",
            Stage::Known => "waiting for its skin",
            Stage::Failed if e.gone => "unavailable",
            Stage::Failed => "download failed",
            Stage::Unwanted => "not wanted",
        };
        let retry = e
            .retry_at
            .map(|t| t.saturating_duration_since(Instant::now()).as_secs())
            .filter(|s| *s > 0)
            .map(|s| format!(", retry in {s} s"))
            .unwrap_or_default();
        let sorted = |mut codes: Vec<u8>| {
            codes.sort_unstable();
            codes
        };
        format!(
            "{state}, {} bytes held, failures {}{retry}, LODs being built {:?}, asked for {:?}, held back {:?}",
            e.bytes.held(),
            e.failures,
            sorted(e.building.keys().copied().collect()),
            sorted(e.wanted_lods.iter().copied().collect()),
            sorted(e.held.iter().copied().collect())
        )
    }

    fn request(key: u64, base: &str, id: &Uuid, range: Option<(usize, usize)>, lane: Lane, priority: f32) -> FetchRequest {
        FetchRequest {
            key,
            url: super::textures::asset_url(base, "mesh_id", id),
            range: range.map(|(start, len)| ByteRange {
                start: start as u64,
                end: Some((start + len).saturating_sub(1) as u64),
            }),
            priority,
            lane,
            accept: "application/vnd.ll.mesh",
        }
    }

    pub fn update(&mut self, jobs: &Jobs, fetcher: &Fetcher, viewer_asset: Option<&str>, rig: &Arc<super::anim::Rig>) {
        self.submit_saves(jobs);
        self.rest(jobs);
        let under_way = self.parsing + self.builds;
        let room = self.admission.depth.room(jobs.workers(), jobs.pending(), under_way);
        self.update_with_room(jobs, fetcher, viewer_asset, rig, room);
        self.admission.depth.started(self.parsing + self.builds);
    }

    fn update_with_room(&mut self, jobs: &Jobs, fetcher: &Fetcher, viewer_asset: Option<&str>, rig: &Arc<super::anim::Rig>, room: usize) {
        let now = Instant::now();
        self.rebuilds.report(now, false);
        self.save_due(jobs, now);
        for key in self.dropped.drain(..) {
            fetcher.cancel(key);
        }
        for (key, priority) in self.moved.drain(..) {
            let Some(id) = self.by_key.get(&key).copied() else {
                continue;
            };
            let Some(e) = self.entries.get_mut(&id) else {
                continue;
            };
            if priority.is_nan() {
                // to the other lane: asked again under its key
                if let (Some(base), Some(&(_, range))) = (viewer_asset, e.inflight.iter().find(|(k, _)| *k == key)) {
                    let (lane, priority) = e.lane();
                    e.sent = priority;
                    let range = range.map(|r| e.bytes.request(r));
                    fetcher.request(Self::request(key, base, &id, range, lane, priority));
                }
            } else {
                fetcher.reprioritise(key, priority);
            }
        }
        if !self.hold {
            self.release_held();
        }
        self.admission.plan(&self.todo, &self.entries, now, room);
        let mut todo = std::mem::take(&mut self.todo);
        for (index, id) in todo.drain(..).enumerate() {
            let Some(e) = self.entries.get_mut(&id) else {
                continue;
            };
            e.queued = false;
            let admitted = self.admission.allows(index, e);
            // (a block: whatever stops the visit, the mesh is listed again
            // below while it has work left)
            'visit: {
                if e.retry_at.is_some_and(|t| now < t) {
                    // (only the requests wait: a level already held is drawn)
                    if admitted && !e.gone {
                        Self::build(
                            jobs,
                            id,
                            e,
                            rig,
                            self.staging.as_ref(),
                            (self.budgets, self.worn_budgets),
                            (&self.tangents, &mut self.first_builds, &mut self.builds, false, None),
                        );
                    }
                    break 'visit;
                }
                match e.stage {
                    Stage::New => {
                        if !admitted || !e.has_work() {
                            break 'visit;
                        }
                        let path = cache_path(&self.tangents.dir, &id);
                        // Only an explicit demand for the original, whichever
                        // skin the header reveals. A view can become closer,
                        // never farther (MeshEntry::prefer). Leave every
                        // possible cached lighter version to initial_high.
                        let first = (path.is_some()
                            && matches!(e.first_view, Some(HighView { object: 0, worn: 0 }))
                            && e.wanted_lods.len() == 1
                            && e.inflight.is_empty()
                            && e.can_continue_high(jobs, self.parsing + self.builds))
                        .then(|| FirstUpload {
                            grid: self.grid,
                            device_epoch: self.device_epoch,
                            rig: rig.clone(),
                            level: e.level(&id, 3, (&self.budgets, &self.worn_budgets), &self.tangents),
                            invalid: e.invalid_lods.clone(),
                            pool: self.staging.clone(),
                            jobs: jobs.clone(),
                        });
                        // (known of one whose file left the memory)
                        let header = e.header.clone();
                        let want_skin = e.skin.is_none() && !e.skin_bad;
                        e.stage = Stage::Reading;
                        self.parsing += 1;
                        let pack = self.pack.clone();
                        let grid = self.grid;
                        // (a failed read is a cache miss: the mesh is downloaded)
                        jobs.spawn_or(
                            move || {
                                let bytes = path.and_then(|file| mesh_pack::read(pack.as_deref(), &file, &id));
                                crate::deep_profile::mesh_cache_read(bytes.is_some());
                                let timer = crate::deep_profile::timer();
                                let arrival = bytes.map(|bytes| Box::new(arrival(bytes, header, want_skin)));
                                crate::deep_profile::mesh_parsed(timer.filter(|_| arrival.is_some()));
                                match (first, arrival) {
                                    (Some(first), Some(a)) if a.bytes.is_whole() => first.continue_after_parse(id, a),
                                    (_, arrival) => JobResult::MeshCache { id, grid, arrival },
                                }
                            },
                            move || JobResult::MeshCache { id, grid, arrival: None },
                        );
                        break 'visit;
                    }
                    Stage::Failed if e.retries() => {
                        e.retry_at = None;
                        e.stage = if e.header.is_some() { Stage::Known } else { Stage::ToFetch };
                    }
                    _ => {}
                }
                let Some(base) = viewer_asset.filter(|_| !e.local) else {
                    // (without the capability yet: asked again at the next frame)
                    if admitted && e.stage == Stage::Known {
                        Self::build(
                            jobs,
                            id,
                            e,
                            rig,
                            self.staging.as_ref(),
                            (self.budgets, self.worn_budgets),
                            (&self.tangents, &mut self.first_builds, &mut self.builds, false, None),
                        );
                    }
                    break 'visit;
                };
                if e.stage == Stage::ToFetch {
                    // the start of the asset (fetchMeshHeader), or the whole
                    // asset when its high level is wanted (see above) or its
                    // header is larger than that start
                    let finest = e.wanted_lods.iter().map(|lod| lod & 3).max().unwrap_or(0);
                    let range = first_request(finest).filter(|_| !e.whole).map(|len| (0, len));
                    let key = FETCH_KIND_MESH | self.next_key;
                    self.next_key += 1;
                    self.by_key.insert(key, id);
                    self.requests += 1;
                    e.stage = Stage::Fetching;
                    e.inflight.push((key, range));
                    let (lane, priority) = e.lane();
                    e.sent = priority;
                    fetcher.request(Self::request(key, base, &id, range, lane, priority));
                    break 'visit;
                }
                if e.stage == Stage::Known {
                    // the blocks drawn (fetchMeshLOD, fetchMeshSkinInfo)
                    let uncovered = e.uncovered();
                    if !uncovered.is_empty() {
                        let (lane, priority) = e.lane();
                        e.sent = priority;
                        let shown = e.missing_blocks(true);
                        for range in ranges_to_fetch(&e.bytes, &uncovered, JOIN_GAP) {
                            let key = FETCH_KIND_MESH | self.next_key;
                            self.next_key += 1;
                            self.by_key.insert(key, id);
                            self.requests += 1;
                            e.inflight.push((key, Some(range)));
                            // (it brings nothing of what is shown first)
                            if !shown.iter().any(|b| b.0 < range.0 + range.1 && range.0 < b.0 + b.1) {
                                self.extra_keys.insert(key);
                            }
                            fetcher.request(Self::request(key, base, &id, Some(e.bytes.request(range)), lane, priority));
                        }
                    }
                    if !admitted {
                        break 'visit;
                    }
                    Self::build(
                        jobs,
                        id,
                        e,
                        rig,
                        self.staging.as_ref(),
                        (self.budgets, self.worn_budgets),
                        (&self.tangents, &mut self.first_builds, &mut self.builds, false, None),
                    );
                }
            }
            if e.has_work() {
                Self::attend(&mut self.todo, id, e);
            }
        }
        // (the emptied list keeps its room when nothing was listed again)
        if self.todo.is_empty() {
            self.todo = todo;
        }
        // one entry per download under way
        self.fetching = self.by_key.len();
        // `mesh load:` every 10 s while meshes download (the bytes of an
        // arrival beside those of the `texture load:` line) or generated
        // levels are made: those made once the scene has loaded come after
        // the last request, and the line would never tell them
        let r = Self::repairs();
        let levels = r.rebuilt + r.reshaped + r.retextured + r.lightened + r.kept + r.high_lightened + r.high_kept + r.from_cache;
        if (self.requests != self.logged_requests || levels != self.logged_levels)
            && self.logged_at.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(10))
        {
            self.logged_at = Some(now);
            self.logged_requests = self.requests;
            self.logged_levels = levels;
            self.log_tangents();
            let (ready, fetching, failed) = self.counts();
            log::info!(
                "mesh load: {} requests, {:.1} MB downloaded since the start; {} meshes loaded, {} downloading, {} failed; \
                 levels of detail: {} rebuilt, {} rebuilt for their shape, {} rebuilt for their texture, {} lightened, \
                 {} kept as uploaded \
                 ({} triangles uploaded, {} drawn, {:.0} ms of jobs); \
                 high levels: {} lightened, {} kept as uploaded ({} triangles uploaded, {} drawn, {:.0} ms of jobs); \
                 of all these, worn by avatars: {} levels ({} triangles uploaded, {} drawn);                  {} levels taken back from the disk cache; \
                 lighter high levels tried from the disk cache while the scene loaded: {} taken, {} not kept",
                self.requests,
                self.downloaded as f64 / 1e6,
                ready,
                fetching,
                failed,
                r.rebuilt,
                r.reshaped,
                r.retextured,
                r.lightened,
                r.kept,
                r.uploaded_triangles,
                r.drawn_triangles,
                r.ms,
                r.high_lightened,
                r.high_kept,
                r.high_uploaded_triangles,
                r.high_drawn_triangles,
                r.high_ms,
                r.worn_levels,
                r.worn_uploaded_triangles,
                r.worn_drawn_triangles,
                r.from_cache,
                self.kept_tried - self.kept_not_kept,
                self.kept_not_kept
            );
        }
    }

    /// Build the wanted levels whose blocks are held, once the skin is known.
    fn build(
        jobs: &Jobs,
        id: Uuid,
        e: &mut MeshEntry,
        rig: &Arc<super::anim::Rig>,
        staging: Option<&Arc<StagingPool>>,
        (budgets, worn_budgets): ([f32; BUDGETS], [f32; BUDGETS]),
        (tangents, first_builds, builds, paced_lower, mut chain): BuildState<'_>,
    ) {
        if !e.ready() {
            return;
        }
        let Some(header) = e.header.clone() else {
            return;
        };
        let lods: Vec<u8> = e.wanted_lods.iter().copied().filter(|&lod| e.holds_level(lod)).collect();
        let share = SharedHigh::for_variants(e, &lods, jobs.workers());
        for wanted in lods {
            e.wanted_lods.remove(&wanted);
            e.external &= !(1 << wanted);
            let Some(build) = e.begin_build(wanted) else {
                continue;
            };
            *builds += 1;
            let (lod, alt) = (wanted & 3, wanted >> 2);
            if e.generates(wanted) {
                e.generating |= 1 << wanted;
            } else {
                *first_builds += 1;
            }
            let mut level = e.level(&id, wanted, (&budgets, &worn_budgets), tangents);
            if level.probe != 0 {
                // A miss must not send another worker to the same file.
                // A hit is already covered by MeshEntry::quick.
                e.kept_missed |= 1 << wanted_code(3, level.probe);
            }
            if lod == 3 && alt > 0 && level.max_error.is_some() {
                level.shared_high = share.clone();
            }
            let skin = e.skin.clone();
            let header = header.clone();
            let bytes = e.bytes.clone();
            let invalid_lods = Arc::clone(&e.invalid_lods);
            let rig = rig.clone();
            let pool = staging.cloned();
            let workers = jobs.clone();
            let single_worker = (lod == 3 || paced_lower) && e.early & (1 << wanted) != 0;
            let task = move || {
                let timer = crate::deep_profile::timer();
                let target = MeshTarget {
                    workers,
                    single_worker,
                    pool,
                    timer,
                    build,
                };
                let built = build_mesh_lod(id, &level, &bytes, &header, skin, &rig, &invalid_lods, Some(target));
                // Done means the large mesh worker now owns the timer
                // and the sole geometry result for this level.
                if !matches!(built, JobResult::Done) {
                    crate::deep_profile::mesh_built(timer);
                }
                built
            };
            let key = GeomKey::Mesh { id, lod, alt };
            if let Some(chain) = chain.as_deref_mut() {
                debug_assert!(single_worker && lod == 3 && alt > 0);
                chain.push(Reduction {
                    key,
                    build,
                    task: Box::new(task),
                });
            } else {
                jobs.spawn_or(task, move || JobResult::GeometryFailed { key, build });
            }
        }
    }

    #[cfg(test)]
    fn on_fetch(&mut self, r: FetchResult, jobs: &Jobs) {
        self.receive(r, jobs, None);
    }

    pub(super) fn on_mesh_reply(&mut self, r: FetchResult, jobs: &Jobs, rig: &Arc<super::anim::Rig>) {
        self.receive(r, jobs, Some(rig));
    }

    fn receive(&mut self, r: FetchResult, jobs: &Jobs, rig: Option<&Arc<super::anim::Rig>>) {
        let Some(id) = self.by_key.remove(&r.key) else {
            return;
        };
        let extra = self.extra_keys.remove(&r.key);
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        let key = r.key;
        // The asset ends before the part asked for: a block its header
        // places there does not exist (the Second Life viewer gives such a
        // level up too, LLMeshLODHandler::processFailure).
        if r.status == 416 && r.offset > 0 && e.header.is_some() {
            let mut arrival = arrival(MeshBytes::default(), e.header.clone(), false);
            arrival.ends_at(r.offset as usize, e.header.as_ref());
            arrival.extra = extra;
            arrival.request = Some(key);
            self.parsing += usize::from(!extra);
            self.on_part(id, arrival, jobs);
            return;
        }
        match r.data {
            Ok(data) if !data.is_empty() => {
                self.downloaded += data.len() as u64;
                // (parsed by a job: header and skin; the main thread only
                // keeps the bytes, `on_part`)
                let offset = r.offset as usize;
                let whole = offset == 0 && r.status == 200;
                let prefix = e
                    .inflight
                    .iter()
                    .find(|(k, _)| *k == key)
                    .and_then(|(_, range)| *range)
                    .filter(|_| r.status == 206)
                    .and_then(|range| e.bytes.continuation(range, offset));
                // (only a size the server stated: `r.complete` can be a
                // guess, and a body can be cut)
                let received = offset.saturating_add(data.len());
                let end = r.total.map(|total| received.max(total as usize));
                let header = e.header.clone();
                let want_skin = e.skin.is_none() && !e.skin_bad;
                // The first complete download can supply the uploaded high
                // level without another visit to the scene. The parse already
                // occupies one slot. Only continue when there is spare room,
                // never for an optional reduction or a cached variant.
                let first = rig
                    .filter(|_| {
                        whole
                            && !extra
                            && e.stage == Stage::Fetching
                            && e.inflight.len() == 1
                            && e.can_continue_high(jobs, self.parsing + self.builds)
                    })
                    .map(|rig| FirstUpload {
                        grid: self.grid,
                        device_epoch: self.device_epoch,
                        rig: rig.clone(),
                        level: e.level(&id, 3, (&self.budgets, &self.worn_budgets), &self.tangents),
                        invalid: e.invalid_lods.clone(),
                        pool: self.staging.clone(),
                        jobs: jobs.clone(),
                    });
                self.parsing += usize::from(!extra);
                self.admission.depth.also_started(usize::from(!extra));
                jobs.spawn_or(
                    move || {
                        let timer = crate::deep_profile::timer();
                        // A page sent in place of the asset, whose header is
                        // known: what is held stays, and the block asked for
                        // is still to come.
                        let stranger = whole && header.is_some() && aurora_assets::parse_mesh_header(&data).is_err();
                        let end = end.filter(|_| !stranger);
                        let bytes = if stranger {
                            MeshBytes::default()
                        } else if whole && (header.is_none() || end.is_some()) {
                            MeshBytes::whole(Arc::new(data))
                        } else {
                            MeshBytes::downloaded(offset, data, prefix)
                        };
                        let mut arrival = Box::new(arrival(bytes, header.clone(), want_skin));
                        if let Some(end) = end {
                            arrival.ends_at(end, header.as_ref());
                        }
                        arrival.extra = extra;
                        arrival.request = Some(key);
                        crate::deep_profile::mesh_parsed(timer);
                        if let Some(first) = first {
                            return first.continue_after_parse(id, arrival);
                        }
                        JobResult::MeshPart { id, arrival }
                    },
                    move || JobResult::MeshPart {
                        id,
                        arrival: Box::new(MeshArrival {
                            extra,
                            request: Some(key),
                            ..MeshArrival::invalid("its parse stopped on a panic")
                        }),
                    },
                );
            }
            _ => {
                e.inflight.retain(|(k, _)| *k != key);
                // 403 too: the asset CDN's answer for a key it does not
                // hold (#1859)
                let missing = aurora_net::fetch::asset_missing(r.status);
                let backoff = if missing {
                    Duration::from_secs(600)
                } else {
                    retry_delay(e.failures + 1)
                };
                let why = match &r.data {
                    Err(e) => e.clone(),
                    Ok(_) => "empty response".to_owned(),
                };
                self.log_failure(format_args!("mesh {id}: download failed (HTTP {}, {why})", r.status));
                self.fail(id, backoff, missing);
            }
        }
    }

    /// Bytes downloaded, parsed by their job.
    pub fn on_part(&mut self, id: Uuid, a: MeshArrival, jobs: &Jobs) {
        self.parsing = self.parsing.saturating_sub(usize::from(!a.extra));
        // Until this point an already received block still covers its
        // range. Another LOD asking for it must not start a second request.
        let mut asked = None;
        let mut waiting = None;
        if let Some(key) = a.request {
            let Some(e) = self.entries.get_mut(&id) else {
                return;
            };
            let Some(i) = e.inflight.iter().position(|&(k, _)| k == key) else {
                return;
            };
            let (_, range) = e.inflight.swap_remove(i);
            // (not the start of the asset, asked before its blocks are known)
            asked = range.filter(|_| e.stage != Stage::Fetching).map(|range| (range, e.failures));
            waiting = e.retry_at.filter(|_| !e.gone).map(|at| (at, e.failures));
        }
        if !self.keep(id, a, true) {
            return;
        }
        // The asset goes on, but the reply stopped before the end of a block
        // it was to bring, or brought another part. Asking for it again is
        // a retry like the others, not one more request at each frame.
        if let Some(((start, len), failures)) = asked
            && let Some(e) = self.entries.get_mut(&id)
            && e.missing().iter().any(|b| b.0 >= start && b.0 + b.1 <= start + len)
        {
            e.failures = failures;
            let plain = e.plain;
            self.log_failure(format_args!("mesh {id}: a reply without all of the block asked for"));
            self.fail(id, retry_delay(failures + 1), false);
            // (its lighter and repaired levels still wait for the block)
            if let Some(e) = self.entries.get_mut(&id).filter(|e| e.failures <= EXPECTED_FAILURES) {
                e.plain = plain;
            }
        } else if let Some((at, failures)) = waiting
            && let Some(e) = self.entries.get_mut(&id)
            && !e.uncovered().is_empty()
        {
            // Another block waits for its retry, asked for at the same time
            // as this one: that it came does not bring the retry forward.
            (e.retry_at, e.failures) = (Some(at), failures);
        }
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        if self.tangents.dir.as_os_str().is_empty() {
            return;
        }
        if !e.bytes.is_whole() && !e.wanted_lods.is_empty() && !e.buildable() {
            // Keep the original deadline across multiple replies and
            // allow a slow or failed follow-up to leave a usable prefix.
            if e.save_after.is_none() {
                let until = Instant::now() + Duration::from_millis(650);
                e.save_after = Some(until);
                self.pending_saves.push_back((id, until));
            }
        } else {
            e.save_after = None;
            self.save_raw(jobs, id);
        }
    }

    fn save_due(&mut self, jobs: &Jobs, now: Instant) {
        while let Some(&(_, until)) = self.pending_saves.front()
            && until <= now
        {
            self.save_next_prefix(jobs);
        }
    }

    fn save_next_prefix(&mut self, jobs: &Jobs) {
        if let Some((id, until)) = self.pending_saves.pop_front()
            && let Some(e) = self.entries.get_mut(&id)
            && e.save_after == Some(until)
        {
            e.save_after = None;
            self.save_raw(jobs, id);
        }
    }

    /// There will be no more replies to combine with the prefix. Include
    /// these timers in the bounded shutdown drain even before they expire.
    pub(crate) fn submit_exit_saves(&mut self, jobs: &Jobs) -> usize {
        for _ in 0..self.pending_saves.len().min(64) {
            self.save_next_prefix(jobs);
        }
        self.pending_saves.len() + self.submit_saves(jobs)
    }

    fn save_raw(&mut self, jobs: &Jobs, id: Uuid) {
        if !self.tangents.dir.as_os_str().is_empty()
            && let Some(e) = self.entries.get_mut(&id)
            && !e.local
            && !e.save_pending
        {
            e.save_pending = true;
            self.raw_saves.push_back(id);
            if self.raw_saves.len() == 1 {
                self.submit_saves(jobs);
            }
        }
    }

    /// Keep only ids on overflow. The entry accumulates the asset's
    /// blocks, so a retry takes one snapshot of all replies received.
    fn submit_saves(&mut self, jobs: &Jobs) -> usize {
        for _ in 0..self.raw_saves.len().min(64) {
            let id = self.raw_saves.pop_front().unwrap();
            if let Some(e) = self.entries.get_mut(&id)
                && e.save_pending
            {
                if e.saving.strong_count() != 0 {
                    // Keep the new blocks pending without parking a
                    // second writer behind the first one for this file.
                    self.raw_saves.push_back(id);
                    continue;
                }
                if !jobs.try_raw_write(e.bytes.capacity(), || {
                    let token = Arc::new(());
                    e.saving = Arc::downgrade(&token);
                    let file = crate::cache::path(&self.tangents.dir, "mesh", &id, "mesh");
                    let (pack, bytes, unsaved) = (self.pack.clone(), e.bytes.clone(), e.unsaved.clone());
                    unsaved.store(true, Ordering::Release);
                    move || {
                        let saved = mesh_pack::save(pack.as_deref(), &file, &id, &bytes);
                        unsaved.store(!saved, Ordering::Release);
                        drop(token);
                    }
                }) {
                    self.raw_saves.push_front(id);
                    break;
                }
                e.save_pending = false;
            }
        }
        self.raw_saves.len()
    }

    /// The disk cache file of a mesh, parsed by its job (None: not there,
    /// or damaged).
    pub fn on_cache(&mut self, id: Uuid, grid: u32, a: Option<MeshArrival>) {
        self.parsing = self.parsing.saturating_sub(1);
        if grid != self.grid {
            return;
        }
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        if e.stage != Stage::Reading {
            return;
        }
        let kept = a.is_some_and(|a| self.keep(id, a, false));
        if let Some(e) = self.entries.get_mut(&id) {
            if !kept || e.header.is_none() {
                // A last object can leave during the disk read. Keep its
                // cache miss for next time without launching a download.
                e.stage = if e.wanted_lods.is_empty() && !e.wanted_physics {
                    Stage::Unwanted
                } else {
                    Stage::ToFetch
                };
            }
            Self::attend(&mut self.todo, id, e);
        }
    }

    /// Keep what a job made of bytes; false when they were not a mesh.
    fn keep(&mut self, id: Uuid, a: MeshArrival, downloaded: bool) -> bool {
        let Some(e) = self.entries.get_mut(&id) else {
            return false;
        };
        if let Some(why) = a.invalid {
            if downloaded {
                self.log_failure(format_args!("mesh {id}: invalid asset ({why})"));
                // not a mesh: it will not get better
                self.fail(id, Duration::from_secs(120), true);
            }
            return false;
        }
        if a.truncated {
            // a header larger than the first request (Firestorm assumes
            // 4 KiB is enough): the whole asset
            e.whole = true;
            e.stage = Stage::ToFetch;
            Self::attend(&mut self.todo, id, e);
            return false;
        }
        if a.bytes.is_whole() {
            e.high_cached = false;
            e.face_count = a.face_count;
            e.bytes = a.bytes;
        } else {
            if let Some((lod, count)) = a.face_count
                && e.face_count.is_none_or(|(previous, _)| lod >= previous)
            {
                e.face_count = Some((lod, count));
            }
            for (start, part) in a.bytes.into_parts() {
                e.bytes.add(start, part);
            }
        }
        let mut skin = a.skin;
        if let Some(h) = a.header {
            // The disk cache forgets its oldest records first: it can have lost
            // the start of an asset and still give its other blocks. Those came
            // before this header, which alone tells what they are, and as they
            // are held nothing asks for them again. (Seldom, and a skin is a few
            // kilobytes: not worth a job.)
            if skin.is_none()
                && e.skin.is_none()
                && !e.skin_bad
                && let Some(section) = h.skin.and_then(|range| e.bytes.section(range))
            {
                skin = Some(read_skin(section));
            }
            if let Some((lod, count)) = finest_face_count(&h, &e.bytes)
                && e.face_count.is_none_or(|(previous, _)| lod > previous)
            {
                e.face_count = Some((lod, count));
            }
            e.header = Some(h);
            self.changed_meta.insert(id);
        }
        if !downloaded {
            e.high_cached = e.lod_block(3).is_some_and(|range| e.bytes.holds(range));
        }
        if e.header.is_some() && matches!(e.stage, Stage::Reading | Stage::Fetching | Stage::ToFetch | Stage::Failed) {
            e.stage = Stage::Known;
        }
        match skin {
            Some(Ok(s)) => {
                self.last_skin_revision += 1;
                e.skin = Some(s);
                e.skin_revision = self.last_skin_revision;
                self.changed_meta.insert(id);
            }
            Some(Err(why)) => {
                log::debug!("mesh {id} skin: {why}");
                e.skin_bad = true;
            }
            None => {}
        }
        e.failures = 0;
        e.gone = false;
        e.retry_at = None;
        // The channel delivers metadata before any geometry for it.
        // Cancellation and replacement still win. Without this exact token
        // a result cannot reach the GPU or retire a later request.
        if let Some(FirstTicket { build, device_epoch }) = a.started_high
            && device_epoch == self.device_epoch
            && let std::collections::hash_map::Entry::Vacant(slot) = e.building.entry(3)
            && e.wanted_lods.remove(&3)
        {
            slot.insert(build);
            e.external &= !(1 << 3);
            self.first_builds += 1;
            self.builds += 1;
            self.admission.depth.also_started(1);
        }
        Self::attend(&mut self.todo, id, e);
        true
    }

    fn log_failure(&mut self, msg: std::fmt::Arguments) {
        self.logged_failures += 1;
        let n = self.logged_failures;
        if n <= 20 || n.is_multiple_of(50) {
            log::warn!("{msg} [failure #{n}]");
        }
    }

    /// What the mesh assets in memory hold, for the crash report, as
    /// `count_held` last found it.
    pub fn held_bytes(&self) -> HeldBytes {
        self.held_pass.last
    }

    /// `held_bytes`, or None while there are meshes and no pass has counted
    /// any yet: its zero is not one that was measured.
    pub fn held_counted(&self) -> Option<HeldBytes> {
        (self.held_pass.any || self.entries.is_empty()).then(|| self.held_bytes())
    }

    /// Goes on with the sum of what the meshes hold (every 2 seconds,
    /// `app/crash_state.rs`); true when all of them have been seen, and the
    /// next call starts again.
    pub fn count_held(&mut self) -> bool {
        // (with 28,000 meshes: a pass of 30 seconds, steps of 0.3 ms)
        const AT_ONCE: usize = 2048;
        let pass = &mut self.held_pass;
        if !pass.started {
            // (a step of its own, which reads every key)
            pass.ids.clear();
            pass.ids.extend(self.entries.keys().copied());
            (pass.started, pass.counted, pass.sum) = (true, 0, HeldBytes::default());
            if !pass.ids.is_empty() {
                return false;
            }
        }
        let end = pass.ids.len().min(pass.counted + AT_ONCE);
        for id in &pass.ids[pass.counted..end] {
            let Some(e) = self.entries.get_mut(id) else {
                continue;
            };
            let bytes = e.bytes.held();
            if bytes == 0 {
                continue;
            }
            let unused = e.unused();
            pass.sum.meshes += 1;
            pass.sum.bytes += bytes;
            pass.sum.unused += if unused { bytes } else { 0 };
            self.idle.seen(*id, e, unused);
        }
        pass.counted = end;
        let done = end == pass.ids.len();
        if done {
            (pass.started, pass.last, pass.any) = (false, pass.sum, !pass.ids.is_empty());
            let on_disk = !self.tangents.dir.as_os_str().is_empty();
            self.idle.counted(pass.sum.bytes, pass.sum.unused, on_disk, &self.entries);
        }
        done
    }

    /// (ready, fetching, failed) mesh assets.
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut c = (0, 0, 0);
        for e in self.entries.values() {
            if e.stage == Stage::Fetching || !e.inflight.is_empty() {
                c.1 += 1;
            } else if (e.stage == Stage::Known || e.rests()) && e.ready() {
                c.0 += 1;
            } else if e.stage == Stage::Failed {
                c.2 += 1;
            }
        }
        c
    }

    /// A download that failed, asked again after `backoff`; `gone` when the
    /// asset is missing or invalid (see `failed`). A block that failed more
    /// than three times leaves the mesh failed, as its header does, until
    /// its next retry. So does at once the start of a file that had left the
    /// memory (`rests`) and that the disk cache lost: its header is known, and
    /// nothing would ask for it again.
    fn fail(&mut self, id: Uuid, backoff: Duration, gone: bool) {
        if let Some(e) = self.entries.get_mut(&id) {
            e.failures += 1;
            // (its levels no longer wait for the high level: as uploaded)
            e.plain = true;
            e.gone = gone;
            e.retry_at = Some(Instant::now() + backoff);
            if e.header.is_none() || e.stage == Stage::Fetching || gone || e.failures > EXPECTED_FAILURES {
                e.stage = Stage::Failed;
            }
            Self::attend(&mut self.todo, id, e);
        }
    }

    /// The GPU device is lost. Workers still run, including builds that
    /// return no staged faces. Retire their tickets before asking again.
    pub fn gpu_reset(&mut self) {
        self.device_epoch = self.device_epoch.wrapping_add(1);
        self.staging = None;
        for e in self.entries.values_mut() {
            // (its geometries went with the device: what is still drawn
            // asks for them again)
            e.in_scene = false;
            if !e.building.is_empty() {
                // Old workers may still record their choice of variant.
                e.made = Arc::new(std::array::from_fn(|i| AtomicU8::new(e.made[i].load(Ordering::Relaxed))));
                e.building.clear();
            }
            e.generating = 0;
            e.early = 0;
            e.kept_tries = 0;
        }
        self.first_builds = 0;
        self.builds = 0;
        self.paced = 0;
    }

    /// Only the current dispatch can retire this level and update the
    /// scene. Late results must leave the replacement request pending.
    pub fn on_geometry_done(&mut self, id: &Uuid, lod: u8, alt: u8, build: u64) -> bool {
        let code = wanted_code(lod, alt);
        if let Some(e) = self.entries.get_mut(id)
            && let std::collections::hash_map::Entry::Occupied(slot) = e.building.entry(code)
            && *slot.get() == build
        {
            slot.remove();
            self.builds = self.builds.saturating_sub(1);
            if e.generating & (1 << code) != 0 {
                e.generating &= !(1 << code);
                self.paced = self.paced.saturating_sub(usize::from(e.early & (1 << code) != 0));
                e.early &= !(1 << code);
            } else {
                self.first_builds = self.first_builds.saturating_sub(1);
            }
            if e.kept_tries & (1 << code) != 0 {
                e.kept_tries &= !(1 << code);
                self.kept_tried += 1;
            }
            return true;
        }
        false
    }

    pub(super) fn on_geometry_deferred(&mut self, id: &Uuid, lod: u8, alt: u8, build: u64) -> bool {
        if !self.on_geometry_done(id, lod, alt, build) {
            return false;
        }
        if let Some(e) = self.entries.get_mut(id) {
            e.needs_slot = true;
        }
        true
    }

    /// The lighter version of a high level tried from the disk cache alone
    /// was not kept there (`JobResult::GeometryNotKept`): it is not tried
    /// again, and asked for once more it is held back like the others.
    pub fn on_not_kept(&mut self, id: &Uuid, lod: u8, alt: u8, build: u64) -> bool {
        let before = self.kept_tried;
        if !self.on_geometry_done(id, lod, alt, build) {
            return false;
        }
        self.kept_not_kept += self.kept_tried - before;
        if let Some(e) = self.entries.get_mut(id) {
            let bit = 1 << wanted_code(lod, alt);
            e.kept_tries &= !bit;
            e.kept_missed |= bit;
        }
        true
    }
}

/// One dispatch of high variants of the same mesh, skin and rig. The
/// source is read-only, including joint indices and weights. Each variant
/// produces its own geometry before the bind transform and staging.
#[derive(Default)]
struct SharedHigh {
    /// Only overlapping jobs keep the decoded block alive. A late worker
    /// can decode again without pinning a large mesh in the queue.
    faces: Mutex<Weak<Vec<MeshFace>>>,
    /// Only the size is common. Each distance has its own error in metres.
    worn_size: OnceLock<Option<WornSize>>,
}

impl SharedHigh {
    fn for_variants(entry: &MeshEntry, lods: &[u8], workers: usize) -> Option<Arc<Self>> {
        (lods.len() > 1
            && workers > 1
            && lods
                .iter()
                .filter(|&&c| c & 3 == 3 && c >> 2 > 0 && entry.generates(c) && !entry.building.contains_key(&c))
                .nth(1)
                .is_some())
        .then(Arc::default)
    }

    fn decode(&self, block: &MeshBlock<'_>) -> Result<Arc<Vec<MeshFace>>, AssetError> {
        let mut slot = self.faces.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(faces) = slot.upgrade() {
            return Ok(faces);
        }
        let faces = Arc::new(block.decode_lod()?);
        *slot = Arc::downgrade(&faces);
        Ok(faces)
    }
}

/// One geometry a job builds: level `lod` of a mesh, or another variant.
struct Level {
    tangents: Arc<tangent_cache::Store>,
    shared_high: Option<Arc<SharedHigh>>,
    /// Cached band to try while answering the initial high request.
    /// The key and build token still refer to the original.
    probe: u8,
    /// Number of texture-entry slots in the original high level.
    probe_faces: u8,
    /// This job went ahead of finer requests. Leave their choices open.
    passed_finer: bool,
    lod: u8,
    alt: u8,
    /// Generated faces are tried, within this error.
    max_error: Option<f32>,
    /// Only those the disk cache kept: without them a level's first
    /// geometry is built as uploaded, and its generated variant is the
    /// scene's to ask for (`MeshEntry::takes_kept`); a lighter version of
    /// the high level is not built at all (`MeshEntry::tries_kept`).
    kept_only: bool,
    /// A mesh worn by an avatar: the error in metres, in place of
    /// `max_error` once its size as worn is known (`worn_fraction`).
    worn_error: Option<f32>,
    /// A mesh that is never repaired (`MeshEntry::plain`).
    plain: bool,
    made: Arc<[AtomicU8; MADE_SLOTS]>,
    /// Its file in the disk cache (`level_cache`), when there is a cache.
    stored: Option<PathBuf>,
    /// A level under the high one: the file of its other geometry. Its
    /// generated faces are kept under the geometry that held them when
    /// they were made, the first one in the order before
    /// (`MeshStreamer::after_load`) and the other one since: either file is
    /// read, so that the levels kept by earlier sessions still serve.
    stored_other: Option<PathBuf>,
}

impl Level {
    /// Record the choice for this geometry and any finer high levels.
    fn record_choice(&self, generated: bool) {
        let choice = self.alt.max(self.probe);
        self.made[made_slot(self.lod, choice)].store(if generated { MADE_GENERATED } else { MADE_SAME }, Ordering::Relaxed);
        if !generated && self.lod == 3 && !self.passed_finer {
            // A finer version keeps more triangles still: not worth its
            // job either. Leave any choice already made for it alone.
            for finer in 1..choice {
                let _ = self.made[made_slot(3, finer)].compare_exchange(MADE_NONE, MADE_SAME, Ordering::Relaxed, Ordering::Relaxed);
            }
        }
    }
}

/// What the sizes in the header say of level `lod`, drawn from block
/// `actual` (`repair::plan`), and the block of the high level.
fn planned(lod: u8, actual: usize, header: &MeshHeader) -> (Plan, Option<(usize, usize)>) {
    let block = |level: usize| header.lods.get(level).copied().flatten();
    match (block(actual), header.actual_lod(3).and_then(block)) {
        (Some(level), Some(high)) => (repair::plan(lod, level.1, high.1), Some(high)),
        _ => (Plan::Keep, None),
    }
}

/// The bounds of the error of a mesh worn by an avatar, as a fraction of
/// its size (`worn_fraction`): the upper one is the largest error of any
/// generated level (`scene::lod_error_budgets`), whatever the size found.
const WORN_FRACTIONS: (f32, f32) = (0.0002, 0.05);

/// Use the same measurements for overlapping variants. The requested
/// distance still selects a separate error for each one.
#[derive(Clone, Copy)]
struct WornSize {
    bounds: WornBounds,
    size: f32,
}

/// The error in metres `metres` as the simplifier takes it for a rigged
/// mesh: a fraction of its largest dimension as worn. The simplifier
/// measures the mesh in the creator's proportions (`normalized_scale`); a
/// vertex goes from there to the avatar through the bind shape, the
/// inverse bind matrix of its joint, then the joint (`SkinInfo::bind_pose`,
/// the joints of the default skeleton `rig`). The size as worn is the
/// largest dimension measured, times the largest stretch of that path
/// among the joints that carry a vertex: the largest one keeps the error
/// under `metres` everywhere. The bind shape alone is not that size: a
/// mesh made in centimetres has a bind shape of a hundredth, which its
/// inverse bind matrices undo, and took an error a hundred times too large
/// (human report of 2026-11-17: a body left with a few dozen triangles).
/// None without a size or a joint of the skeleton: the mesh keeps the
/// error of its own size.
fn worn_fraction(size: f32, metres: f32) -> Option<f32> {
    metres
        .is_finite()
        .then(|| (metres / size).clamp(WORN_FRACTIONS.0, WORN_FRACTIONS.1))
}

fn worn_size(faces: &[MeshFace], skin: &SkinInfo, rig: &super::anim::Rig, shared: Option<&SharedHigh>) -> Option<WornSize> {
    let measure = || {
        let bounds = WornBounds::measure(faces);
        Some(WornSize {
            bounds,
            size: bounds.size(skin, rig)?,
        })
    };
    match shared {
        Some(high) => *high.worn_size.get_or_init(measure),
        None => measure(),
    }
}

impl WornBounds {
    fn measure(faces: &[MeshFace]) -> Self {
        let scale = faces.iter().find_map(|f| f.normalized_scale).unwrap_or([1.0; 3]);
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        let mut carries = [false; 256];
        for f in faces.iter().filter(|f| !f.is_empty()) {
            for p in &f.positions {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k] * scale[k]);
                    hi[k] = hi[k].max(p[k] * scale[k]);
                }
            }
            for (joints, weights) in f.joints.iter().zip(&f.weights) {
                for (joint, weight) in joints.iter().zip(weights) {
                    carries[usize::from(*joint)] |= *weight > 0.0;
                }
            }
        }
        let extent = (0..3).map(|k| hi[k] - lo[k]).fold(0f32, f32::max);
        let mut joints = [0; 32];
        for (i, active) in carries.into_iter().enumerate() {
            if active {
                joints[i / 8] |= 1 << (i % 8);
            }
        }
        Self { scale, extent, joints }
    }

    fn size(self, skin: &SkinInfo, rig: &super::anim::Rig) -> Option<f32> {
        let Self { scale, extent, joints } = self;
        // A mesh without weights uses every joint of its skin.
        let all = joints == [0; 32];
        let mut stretch: Option<f32> = None;
        for (i, name) in skin.joint_names.iter().enumerate() {
            if !all && !joints.get(i / 8).is_some_and(|bits| bits & (1 << (i % 8)) != 0) {
                continue;
            }
            let joint = rig.names.get(name).and_then(|&joint| rig.default_world_inv.get(joint));
            let (Some(joint), Some(bind)) = (joint, skin.bind_pose(i)) else {
                continue;
            };
            let worn = joint.inverse() * bind;
            let longest = (0..3)
                .map(|k| worn.col(k).truncate().length() / scale[k].abs())
                .fold(0f32, f32::max);
            stretch = Some(stretch.map_or(longest, |s| if longest.is_nan() { longest } else { s.max(longest) }));
        }
        let size = extent * stretch?;
        (size.is_finite() && size > 0.0).then_some(size)
    }
}

type Faces<'a> = Cow<'a, [MeshFace]>;

/// The faces drawn for level `lod`, built from block `actual`: the uploaded
/// ones, or generated ones when the level has one of the faults
/// `aurora_assets::mesh_lod::repair` looks for and `max_error` allows it.
/// When generated, also return the original source for the level cache:
/// it needs the source indices of the drawn vertices. Reusing the buffers
/// saves a clone of the level or a second decode of the high block.
/// `count`: the first time this geometry is built, which `Repairs` counts,
/// apart too for a mesh worn by an avatar (`worn`).
#[allow(clippy::too_many_arguments)]
fn repaired<'a>(
    id: Uuid,
    lod: u8,
    actual: usize,
    bytes: &MeshBytes,
    header: &MeshHeader,
    faces: impl Into<Faces<'a>>,
    max_error: f32,
    (count, worn): (bool, bool),
) -> (Faces<'a>, Option<level_cache::Origin<'a>>) {
    let faces = faces.into();
    let (plan, Some(high_block)) = planned(lod, actual, header) else {
        return (faces, None);
    };
    if plan == Plan::Keep {
        return (faces, None);
    }
    let start = Instant::now();
    let uploaded: usize = faces.iter().map(|f| f.indices.len() / 3).sum();
    let mut fault = None;
    let mut high_faces = None;
    let level = if matches!(plan, Plan::Rebuild | Plan::Check) {
        // (the block is held: the level was not built before it came)
        high_faces = bytes.block(high_block).and_then(|block| block.decode_lod().ok());
        high_faces.as_deref().and_then(|high| {
            // too few triangles for the shape; else, with enough of them,
            // the wrong shape, or the wrong texture on the right one
            let sparse = (plan == Plan::Rebuild).then(|| repair::rebuild(high, uploaded, lod, max_error));
            sparse.flatten().or_else(|| {
                let (level, found) = repair::reshape(high, &faces, lod, max_error)?;
                fault = Some(found);
                Some(level)
            })
        })
    } else {
        repair::lighten_with_helpers(&faces, max_error, super::jobs::idle_lighten_workers)
    };
    // (the lighter versions of the high levels are counted apart: they
    // take triangles away where the repaired levels mostly add some)
    let high = lod == 3;
    if count {
        let micros = if high { &HIGH_MICROS } else { &REPAIR_MICROS };
        micros.fetch_add(start.elapsed().as_micros() as u64, Ordering::Relaxed);
    }
    let Some(level) = level else {
        if count {
            let kept = if high { &HIGH_KEPT } else { &KEPT };
            kept.fetch_add(1, Ordering::Relaxed);
        }
        return (faces, None);
    };
    if count {
        let (levels, from, to) = match (high, plan) {
            (true, _) => (&HIGH_LIGHTENED, &HIGH_UPLOADED_TRIANGLES, &HIGH_DRAWN_TRIANGLES),
            (false, _) if fault == Some(Fault::Shape) => (&RESHAPED, &UPLOADED_TRIANGLES, &DRAWN_TRIANGLES),
            (false, _) if fault == Some(Fault::Texture) => (&RETEXTURED, &UPLOADED_TRIANGLES, &DRAWN_TRIANGLES),
            (false, Plan::Rebuild) => (&REBUILT, &UPLOADED_TRIANGLES, &DRAWN_TRIANGLES),
            (false, _) => (&LIGHTENED, &UPLOADED_TRIANGLES, &DRAWN_TRIANGLES),
        };
        levels.fetch_add(1, Ordering::Relaxed);
        from.fetch_add(uploaded as u64, Ordering::Relaxed);
        to.fetch_add(level.triangles as u64, Ordering::Relaxed);
        if worn {
            WORN_LEVELS.fetch_add(1, Ordering::Relaxed);
            WORN_UPLOADED_TRIANGLES.fetch_add(uploaded as u64, Ordering::Relaxed);
            WORN_DRAWN_TRIANGLES.fetch_add(level.triangles as u64, Ordering::Relaxed);
        }
    }
    log::debug!(
        "mesh {id} lod {lod}: {plan:?}{}, {uploaded} triangles uploaded, {} drawn (error {:.4}, {:.1} ms)",
        match fault {
            Some(Fault::Shape) => ", wrong shape",
            Some(Fault::Texture) => ", wrong texture",
            None => "",
        },
        level.triangles,
        level.error,
        start.elapsed().as_secs_f64() * 1e3
    );
    let origin = level_cache::Origin {
        faces: high_faces.map(Cow::Owned).unwrap_or(faces),
        vertices: level.source_vertices,
    };
    (Cow::Owned(level.faces), Some(origin))
}

#[derive(Clone, Copy)]
struct FirstTicket {
    build: u64,
    device_epoch: u64,
}

/// The scene needs the original high level of a complete asset. The
/// worker may continue after sending the header, skin and raw bytes.
struct FirstUpload {
    grid: u32,
    device_epoch: u64,
    rig: Arc<super::anim::Rig>,
    level: Level,
    invalid: Arc<AtomicU8>,
    pool: Option<Arc<StagingPool>>,
    jobs: Jobs,
}

impl FirstUpload {
    fn continue_after_parse(self, id: Uuid, mut arrival: Box<MeshArrival>) -> JobResult {
        let metadata = |arrival: Box<MeshArrival>| {
            if arrival.request.is_some() {
                JobResult::MeshPart { id, arrival }
            } else {
                JobResult::MeshCache {
                    id,
                    grid: self.grid,
                    arrival: Some(arrival),
                }
            }
        };
        let Some(header) = arrival.header.as_ref() else {
            return metadata(arrival);
        };
        let skin = arrival.skin.as_ref().and_then(|s| s.as_ref().ok()).cloned();
        if (header.skin.is_some() && skin.is_none())
            || header
                .actual_lod(3)
                .and_then(|lod| header.lods[lod])
                .is_none_or(|range| !arrival.bytes.holds(range))
            || self.jobs.spare_workers() == 0
        {
            return metadata(arrival);
        }
        let header = header.clone();
        let bytes = arrival.bytes.clone();
        let build = MeshEntry::next_build();
        arrival.started_high = Some(FirstTicket {
            build,
            device_epoch: self.device_epoch,
        });
        let key = GeomKey::Mesh { id, lod: 3, alt: 0 };
        self.jobs.continue_mesh(metadata(arrival), key, build, || {
            let timer = crate::deep_profile::timer();
            let target = MeshTarget {
                build,
                single_worker: false,
                workers: self.jobs.clone(),
                pool: self.pool,
                timer,
            };
            let result = build_mesh_lod(id, &self.level, &bytes, &header, skin, &self.rig, &self.invalid, Some(target));
            if !matches!(result, JobResult::Done) {
                crate::deep_profile::mesh_built(timer);
            }
            result
        })
    }
}

struct MeshTarget {
    build: u64,
    single_worker: bool,
    workers: Jobs,
    pool: Option<Arc<StagingPool>>,
    timer: Option<Instant>,
}

fn build_mesh_lod(
    id: Uuid,
    level: &Level,
    bytes: &MeshBytes,
    header: &MeshHeader,
    skin: Option<Arc<SkinInfo>>,
    rig: &super::anim::Rig,
    invalid_lods: &AtomicU8,
    target: Option<MeshTarget>,
) -> JobResult {
    let (lod, alt) = (level.lod, level.alt);
    let key = GeomKey::Mesh { id, lod, alt };
    let build = target.as_ref().map_or(0, |t| t.build);
    let Some(actual) = header.actual_lod(lod as usize) else {
        return JobResult::GeometryFailed { key, build };
    };
    let Some(range) = header.lods.get(actual).copied().flatten() else {
        return JobResult::GeometryFailed { key, build };
    };
    let Some(block) = bytes.block(range) else {
        return JobResult::GeometryFailed { key, build };
    };
    let made = &level.made[made_slot(lod, alt)];
    // Packed joint numbers stay in the mesh palette until skinning. The
    // maximum local joint index is 255, including on an oversized palette.
    const LOCAL_JOINTS: [u8; 256] = {
        let mut map = [0; 256];
        let mut i = 0;
        while i < 256 {
            map[i] = i as u8;
            i += 1;
        }
        map
    };
    let xform = skin.as_ref().map(|s| s.bind_shape);
    let joints = skin
        .as_ref()
        .filter(|s| !s.joint_names.is_empty())
        .map(|s| &LOCAL_JOINTS[..s.joint_names.len().min(256)]);
    let finish = |target: Option<MeshTarget>, faces: Vec<MeshFace>, first_high: u8| {
        let cache = level.tangents.clone();
        let pool = target.as_ref().and_then(|t| t.pool.clone());
        // Once simplification has returned any borrowed workers, keep
        // face preparation on the owner. No tangent helpers or handoff.
        if target.as_ref().is_some_and(|t| t.single_worker) {
            let built = super::jobs::serial_faces(&faces, xform, joints, Some(&cache));
            return JobResult::mesh_geometry(key, build, first_high, built, pool.as_deref());
        }
        let prepare = move |faces| {
            JobResult::mesh_geometry(
                key,
                build,
                first_high,
                mesh_job_faces(faces, xform, joints, Some(cache)),
                pool.as_deref(),
            )
        };
        if let Some(target) = target {
            target.workers.finish_mesh(key, build, faces, target.timer, prepare)
        } else {
            prepare(faces)
        }
    };
    let (plan, high_block) = planned(lod, actual, header);
    let first = made.load(Ordering::Relaxed) == MADE_NONE;
    let cache_hit = || {
        if first {
            FROM_CACHE.fetch_add(1, Ordering::Relaxed);
        }
    };
    let stored = level.stored.as_deref().filter(|_| plan != Plan::Keep);
    let other = level.stored_other.as_deref().filter(|_| plan != Plan::Keep);
    let mut files = [stored, other].into_iter().flatten().filter_map(level_cache::load).peekable();
    let worn = level.worn_error.zip(skin.as_deref());
    let probe = level.probe != 0;
    let high_variant = lod == 3 && (alt > 0 || probe) && plan == Plan::Lighten;

    // A small complete variant can avoid decoding the source even on
    // the first draw. Keep it under its own key. For worn
    // meshes, derive the error from the original bounds and current rig.
    // Without those bounds, leave the file for the normal path below.
    if high_variant
        && (probe || level.made[made_slot(3, 0)].load(Ordering::Relaxed) == MADE_UPLOADED)
        && let Some(error) = level.max_error
        && let Some(file) = files.peek()
        && let Some(asked) = match worn {
            None => Some(error),
            Some((metres, skin)) => file
                .worn
                .map(|b| b.size(skin, rig).and_then(|size| worn_fraction(size, metres)).unwrap_or(error)),
        }
    {
        let fits = file.fits(asked);
        if fits && file.kind == Kind::Uploaded {
            cache_hit();
            level.record_choice(false);
            if !probe {
                return JobResult::GeometrySame { key, build };
            }
        }
        if fits
            && file.kind == Kind::Ready(Source::Level)
            && let Some(faces) = file.faces(None)
            && (!probe || faces.len() == usize::from(level.probe_faces))
        {
            cache_hit();
            level.record_choice(true);
            drop(files);
            return finish(target, faces, level.probe);
        }
        if !fits || file.kind != Kind::Made(Source::Level) {
            files.next();
        }
    }
    let not_kept = level.kept_only && alt > 0;
    if not_kept && files.peek().is_none() {
        return JobResult::GeometryNotKept { key, build };
    }

    let requested = level.max_error.filter(|_| !probe || files.peek().is_some());
    let remember_upload = || {
        if alt == 0 && first {
            let varies = !level.plain && plan != Plan::Keep;
            made.store(if varies { MADE_UPLOADED } else { MADE_SAME }, Ordering::Relaxed);
        }
    };
    let mut shared = None;
    let decoded = match level.shared_high.as_ref().map(|high| high.decode(&block)) {
        Some(Ok(source)) => Ok(Cow::Borrowed(shared.insert(source).as_slice())),
        Some(Err(e)) => Err(e),
        // Only a small unmodified level can release attributes after each
        // face, and one too small for the cache of the tangents, whose names
        // take all the faces. No geometry is published until the whole
        // document validates.
        None if requested.is_none() && block.small() => {
            let mut serial = super::jobs::SerialFaces::new(xform, joints, None);
            match block.decode_each(level.tangents.one_by_one(), &mut |f| serial.push(f)) {
                Ok(None) => {
                    remember_upload();
                    let pool = target.as_ref().and_then(|t| t.pool.as_deref());
                    return JobResult::mesh_geometry(key, build, 0, serial.finish(), pool);
                }
                Ok(Some(faces)) => Ok(Cow::Owned(faces)),
                Err(e) => Err(e),
            }
        }
        None => block.decode_lod().map(Cow::Owned),
    };
    let faces = match decoded {
        Ok(faces) => faces,
        Err(e) => {
            invalid_lods.fetch_or(1 << actual, Ordering::Relaxed);
            log::debug!("mesh {id} lod {lod}: {e}");
            return JobResult::GeometryFailed { key, build };
        }
    };
    let Some(max_error) = requested else {
        remember_upload();
        return finish(target, faces.into_owned(), 0);
    };

    let size = worn.and_then(|(_, skin)| worn_size(&faces, skin, rig, level.shared_high.as_deref()));
    let fraction = size
        .zip(level.worn_error)
        .and_then(|(size, metres)| worn_fraction(size.size, metres));
    let max_error = fraction.unwrap_or(max_error);
    // Where `repaired` makes it from.
    let source = if matches!(plan, Plan::Rebuild | Plan::Check) {
        Source::High
    } else {
        Source::Level
    };
    let kept = files.find_map(|file| {
        if !file.fits(max_error) {
            return None;
        }
        match file.kind {
            Kind::Uploaded => Some(None),
            Kind::Ready(Source::Level) if high_variant => file.faces(None).map(Some),
            Kind::Ready(Source::High) if source == Source::High => {
                // Keep the same availability rule as a list of source
                // numbers. No extra download, no decode of the high block.
                bytes.block(high_block?)?;
                file.faces(None).map(Some)
            }
            Kind::Made(from) if from == source => match from {
                Source::Level => file.faces(Some(&faces)).map(Some),
                Source::High => {
                    let high = bytes.block(high_block?)?.decode_lod().ok()?;
                    file.faces(Some(&high)).map(Some)
                }
            },
            _ => None,
        }
    });
    // A compact entry may have needed the source to reconstruct its faces.
    // Check its slot count just like the ready-to-draw form.
    let kept = kept.filter(|entry| !probe || entry.as_ref().is_none_or(|v| v.len() == usize::from(level.probe_faces)));
    let (faces, generated) = match kept {
        Some(kept) => {
            cache_hit();
            match kept {
                Some(made) => (Cow::Owned(made), true),
                None => (faces, false),
            }
        }
        None if not_kept => return JobResult::GeometryNotKept { key, build },
        None if level.kept_only => {
            made.store(if plan != Plan::Keep { MADE_UPLOADED } else { MADE_SAME }, Ordering::Relaxed);
            return finish(target, faces.into_owned(), 0);
        }
        None => {
            let (made, from) = repaired(id, lod, actual, bytes, header, faces, max_error, (first, fraction.is_some()));
            if let Some(path) = stored {
                let high = if high_variant {
                    Some(level_cache::High {
                        bytes: range.1,
                        worn: size.map(|s| s.bounds),
                    })
                } else if source == Source::High {
                    high_block.map(|(_, bytes)| level_cache::High { bytes, worn: None })
                } else {
                    None
                };
                level_cache::save(
                    target.as_ref().map(|t| &t.workers),
                    path,
                    max_error,
                    from.as_ref().map(|from| (source, made.as_ref(), from)),
                    high,
                );
            }
            (made, from.is_some())
        }
    };
    level.record_choice(generated);
    if !generated && alt > 0 {
        return JobResult::GeometrySame { key, build };
    }
    let faces = faces.into_owned();
    drop(shared); // Release the source before welding and staging.
    if probe && !generated {
        made.store(MADE_UPLOADED, Ordering::Relaxed);
    }
    finish(target, faces, if generated { level.probe } else { 0 })
}

// ------------------------------------------------------------------ materials

/// Downloads of a material before it is given up (transient errors; a
/// missing asset is given up at once).
const MATERIAL_ATTEMPTS: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MatState {
    New,
    /// Reading the disk cache.
    Cache,
    Fetching,
    /// Waiting to (re)download (`retry_at`).
    Retry,
    Ready,
    /// Given up: missing on the asset server, unreadable, or failing.
    Missing,
}

struct MatEntry {
    material: Option<Arc<PbrMaterial>>,
    state: MatState,
    retry_at: Option<Instant>,
    failures: u32,
    /// HTTP status of the last failed download (0: none, or a network
    /// error), for the diagnostics.
    last_status: u16,
    /// Listed in `MaterialStreamer::todo`.
    queued: bool,
}

impl MatEntry {
    fn new() -> Self {
        MatEntry {
            material: None,
            state: MatState::New,
            retry_at: None,
            failures: 0,
            last_status: 0,
            queued: false,
        }
    }

    /// `MaterialStreamer::update` has something to do for it, now or at its
    /// retry time.
    fn has_work(&self) -> bool {
        matches!(self.state, MatState::New | MatState::Retry)
    }
}

/// Where a GLTF material asset stands for the faces using it.
#[derive(Clone, Debug)]
pub enum MaterialStatus {
    Loaded(Arc<PbrMaterial>),
    /// Being read from the disk cache or downloaded.
    Pending,
    /// Given up (missing asset, invalid asset, repeated failures).
    Missing,
}

#[cfg(test)]
impl MaterialStatus {
    fn is_loaded(&self) -> bool {
        matches!(self, MaterialStatus::Loaded(_))
    }
}

/// The material a face with a GLTF material id is drawn with. Port of
/// LLViewerObject::updateTEMaterialTextures / initRenderMaterial and
/// LLGLTFMaterialList::getMaterial (indra/newview, originally LGPL 2.1): such a
/// face is a glTF face from the start and never shows its texture entry's
/// diffuse texture (LLVOVolume even drops it from texture streaming). While
/// the asset loads, the face has LLFetchedGLTFMaterial's default values
/// (white) and its override waits (setTEGLTFMaterialOverride queues it until
/// the fetch completes); an asset that cannot be loaded keeps the default
/// values, with the override on top. Clothing textured through overrides
/// (PRIM_GLTF_BASE_COLOR on a blank material) thus shows the override's
/// texture even when the material asset itself is unavailable.
pub fn render_material(status: &MaterialStatus, ov: Option<&PbrOverride>) -> PbrMaterial {
    let mut m = match status {
        MaterialStatus::Loaded(base) => (**base).clone(),
        MaterialStatus::Pending => return PbrMaterial::default(),
        MaterialStatus::Missing => PbrMaterial::default(),
    };
    if let Some(ov) = ov {
        m.apply_override(ov);
    }
    m
}

pub struct MaterialStreamer {
    entries: HashMap<Uuid, MatEntry>,
    /// The materials `update` has something to do for (`MatEntry::has_work`),
    /// each listed once: it visits these, not every material known.
    todo: Vec<Uuid>,
    by_key: HashMap<u64, Uuid>,
    next_key: u64,
    cache_dir: PathBuf,
    /// Bumped whenever a material arrives or is given up: the faces using
    /// it are rebuilt.
    pub generation: u64,
    /// Materials whose state changed with the generation, since the scene
    /// last took them (mat_changes.rs).
    changed: Vec<Uuid>,
    /// Bumped by each [`MaterialStreamer::change_grid`]: what a job made for
    /// the grid left is not taken (`on_job`).
    grid: u32,
}

/// BLANK_MATERIAL_ASSET_ID has the default glTF appearance without a fetch.
pub const BLANK_MATERIAL: Uuid = Uuid::from_u128(0x968cbad0_4dad_d64e_71b5_72bf13ad051a);

impl MaterialStreamer {
    pub fn new(cache_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(cache_dir.join("mat"));
        MaterialStreamer {
            entries: HashMap::new(),
            todo: Vec::new(),
            by_key: HashMap::new(),
            next_key: 1,
            cache_dir,
            generation: 0,
            changed: Vec::new(),
            grid: 0,
        }
    }

    /// Another grid's store (`Scene::change_store`): every material is
    /// forgotten, as the same id can be another one there.
    pub fn change_grid(&mut self, cache_dir: PathBuf) {
        let _ = std::fs::create_dir_all(cache_dir.join("mat"));
        self.cache_dir = cache_dir;
        self.grid = self.grid.wrapping_add(1);
        self.by_key.clear();
        self.todo.clear();
        self.generation += 1;
        self.changed.extend(self.entries.drain().map(|(id, _)| id));
    }

    /// The materials changed since the last call (mat_changes.rs).
    pub fn take_changed(&mut self, into: &mut Vec<Uuid>) {
        into.append(&mut self.changed);
    }

    /// The material if it is loaded; requests it otherwise.
    pub fn get(&mut self, id: &Uuid) -> Option<Arc<PbrMaterial>> {
        self.entry(id).material.clone()
    }

    /// The material is loaded, without requesting it.
    pub fn is_loaded(&self, id: &Uuid) -> bool {
        self.entries.get(id).is_some_and(|e| e.material.is_some())
    }

    /// Where the material stands; requests it when it is new.
    pub fn resolve(&mut self, id: &Uuid) -> MaterialStatus {
        Self::status_of(self.entry(id))
    }

    /// The entry of a material, new and listed for `update` when unknown.
    fn entry(&mut self, id: &Uuid) -> &mut MatEntry {
        let e = self.entries.entry(*id).or_insert_with(|| {
            let mut entry = MatEntry::new();
            if *id == BLANK_MATERIAL {
                entry.material = Some(Arc::new(PbrMaterial::default()));
                entry.state = MatState::Ready;
            }
            entry
        });
        if e.has_work() {
            Self::attend(&mut self.todo, *id, e);
        }
        e
    }

    /// List a material for `update`, once.
    fn attend(todo: &mut Vec<Uuid>, id: Uuid, e: &mut MatEntry) {
        if !std::mem::replace(&mut e.queued, true) {
            todo.push(id);
        }
    }

    fn status_of(e: &MatEntry) -> MaterialStatus {
        match (&e.material, e.state) {
            (Some(m), _) => MaterialStatus::Loaded(m.clone()),
            (None, MatState::Missing) => MaterialStatus::Missing,
            _ => MaterialStatus::Pending,
        }
    }

    /// A material known locally (offline demo).
    pub fn insert(&mut self, id: Uuid, m: PbrMaterial) {
        let mut e = MatEntry::new();
        e.material = Some(Arc::new(m));
        e.state = MatState::Ready;
        self.entries.insert(id, e);
        self.generation += 1;
        self.changed.push(id);
    }

    /// The material if it is loaded, without requesting it (diagnostics).
    pub fn remove_local(&mut self, id: &Uuid) {
        if self.entries.remove(id).is_some() {
            self.generation += 1;
            self.changed.push(*id);
        }
    }

    pub fn peek(&self, id: &Uuid) -> Option<Arc<PbrMaterial>> {
        self.entries.get(id).and_then(|e| e.material.clone())
    }

    /// Diagnostic: the state of a material, without requesting it.
    pub fn describe(&self, id: &Uuid) -> String {
        let Some(e) = self.entries.get(id) else {
            return "not requested".into();
        };
        let retry = e
            .retry_at
            .map(|t| t.saturating_duration_since(Instant::now()).as_secs())
            .filter(|s| *s > 0)
            .map(|s| format!(", retry in {s} s"))
            .unwrap_or_default();
        match e.state {
            MatState::Ready => "loaded".into(),
            MatState::New | MatState::Cache => "reading the disk cache".into(),
            MatState::Fetching => format!("downloading (failures {})", e.failures),
            MatState::Retry => format!(
                "waiting to download (failures {}, last status {}{retry})",
                e.failures, e.last_status
            ),
            MatState::Missing if e.last_status == 0 && e.failures == 0 => "missing: invalid asset".into(),
            MatState::Missing => format!("missing: HTTP {} after {} attempt(s)", e.last_status, e.failures),
        }
    }

    /// (loaded, pending, missing) materials, for the streaming summary.
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut c = (0, 0, 0);
        for e in self.entries.values() {
            match e.state {
                MatState::Ready => c.0 += 1,
                MatState::Missing => c.2 += 1,
                _ => c.1 += 1,
            }
        }
        c
    }

    pub fn update(&mut self, jobs: &Jobs, fetcher: &Fetcher, viewer_asset: Option<&str>) {
        let now = Instant::now();
        let grid = self.grid;
        let mut todo = std::mem::take(&mut self.todo);
        for id in todo.drain(..) {
            let Some(e) = self.entries.get_mut(&id) else {
                continue;
            };
            e.queued = false;
            if !e.retry_at.is_some_and(|t| now < t) {
                match e.state {
                    MatState::New => {
                        e.state = MatState::Cache;
                        let path = crate::cache::path(&self.cache_dir, "mat", &id, "mat");
                        // (a failed read is a cache miss: the material is downloaded)
                        jobs.spawn_or(
                            move || {
                                let material = crate::cache::read_touch(path)
                                    .ok()
                                    .and_then(|d| aurora_assets::parse_material_asset(&d).ok());
                                JobResult::Material { id, grid, material }
                            },
                            move || JobResult::Material { id, grid, material: None },
                        );
                    }
                    // (without the capability yet: asked again at the next frame)
                    MatState::Retry => {
                        if let Some(base) = viewer_asset {
                            let key = FETCH_KIND_MATERIAL | self.next_key;
                            self.next_key += 1;
                            self.by_key.insert(key, id);
                            e.state = MatState::Fetching;
                            e.retry_at = None;
                            // LLGLTFMaterialList::getMaterial -> LLViewerAssetStorage
                            // (ViewerAsset capability, `material_id=`)
                            fetcher.request(FetchRequest {
                                key,
                                url: super::textures::asset_url(base, "material_id", &id),
                                range: None,
                                priority: urgent::MATERIAL,
                                lane: Lane::Urgent,
                                accept: "*/*",
                            });
                        }
                    }
                    _ => {}
                }
            }
            if e.has_work() {
                Self::attend(&mut self.todo, id, e);
            }
        }
        // (the emptied list keeps its room when nothing was listed again)
        if self.todo.is_empty() {
            self.todo = todo;
        }
    }

    pub fn on_fetch(&mut self, r: FetchResult, jobs: &Jobs) {
        let Some(id) = self.by_key.remove(&r.key) else {
            return;
        };
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        match r.data {
            Ok(d) => {
                let path = crate::cache::path(&self.cache_dir, "mat", &id, "mat");
                let disk = jobs.raw_writer();
                let grid = self.grid;
                // (a failed parse is a material that does not parse)
                jobs.kept().spawn_or(
                    move || {
                        let material = aurora_assets::parse_material_asset(&d).ok();
                        if material.is_some() {
                            disk.keep(path, d);
                        }
                        JobResult::Material { id, grid, material }
                    },
                    move || JobResult::Material { id, grid, material: None },
                );
                e.state = MatState::Fetching;
            }
            Err(_) => {
                // only the status is kept: the error text may hold the
                // capability URL
                e.failures += 1;
                e.last_status = r.status;
                // the asset CDN answers 403 for a missing asset (S3); LL's
                // asset storage does not retry a missing asset either
                if aurora_net::fetch::asset_missing(r.status) || e.failures >= MATERIAL_ATTEMPTS {
                    Self::give_up(&id, e);
                    self.generation += 1;
                    self.changed.push(id);
                } else {
                    e.state = MatState::Retry;
                    e.retry_at = Some(Instant::now() + Duration::from_secs(5));
                    Self::attend(&mut self.todo, id, e);
                }
            }
        }
    }

    /// What a job of `update` or `on_fetch` read, unless the grid changed
    /// since.
    pub fn on_job(&mut self, id: Uuid, grid: u32, material: Option<PbrMaterial>) {
        if grid == self.grid {
            self.on_material(id, material);
        }
    }

    pub fn on_material(&mut self, id: Uuid, material: Option<PbrMaterial>) {
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        match material {
            Some(m) => {
                e.material = Some(Arc::new(m));
                e.state = MatState::Ready;
                e.retry_at = None;
                self.generation += 1;
                self.changed.push(id);
            }
            // cache miss (or unreadable cache file): download it
            None if e.state == MatState::Cache => {
                e.state = MatState::Retry;
                Self::attend(&mut self.todo, id, e);
            }
            // a downloaded asset that does not parse will not get better: LL
            // keeps the default values (onAssetLoadComplete still completes)
            None => {
                Self::give_up(&id, e);
                self.generation += 1;
                self.changed.push(id);
            }
        }
    }

    fn give_up(id: &Uuid, e: &mut MatEntry) {
        e.state = MatState::Missing;
        e.retry_at = None;
        if e.last_status == 0 && e.failures == 0 {
            log::info!("GLTF material {id}: invalid asset; its faces keep the default material and their overrides, like Firestorm");
        } else {
            log::info!(
                "GLTF material {id} unavailable (HTTP {} after {} attempt(s)); its faces keep the default material and their overrides, like Firestorm",
                e.last_status,
                e.failures
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_assets::material::{OVERRIDE_NULL_UUID, TEXTURE_BASE_COLOR};

    fn streamer() -> MaterialStreamer {
        MaterialStreamer {
            entries: HashMap::new(),
            todo: Vec::new(),
            by_key: HashMap::new(),
            next_key: 1,
            cache_dir: PathBuf::new(),
            generation: 0,
            grid: 0,
            changed: Vec::new(),
        }
    }

    /// A download of `id` in flight, as `update` leaves it.
    fn fetching(s: &mut MaterialStreamer, id: Uuid) -> u64 {
        let key = FETCH_KIND_MATERIAL | s.next_key;
        s.next_key += 1;
        s.by_key.insert(key, id);
        if let Some(e) = s.entries.get_mut(&id) {
            e.state = MatState::Fetching;
        }
        key
    }

    pub(super) fn failed(key: u64, status: u16) -> FetchResult {
        FetchResult {
            key,
            status,
            complete: true,
            total: None,
            offset: 0,
            data: Err(format!("HTTP {status}")),
            cancelled: false,
        }
    }

    fn mesh_streamer() -> MeshStreamer {
        let mut s = MeshStreamer::new(PathBuf::new());
        s.budgets = [0.02, 0.01, 0.002, 0.0005, 0.001, 0.002];
        // (whatever AURORA_LOD_AFTER_LOAD says where the tests run)
        s.after_load = true;
        s
    }

    /// A mesh whose header is known, nothing of it built yet.
    fn known_mesh(s: &mut MeshStreamer, id: Uuid, header: &MeshHeader) {
        s.entries.insert(
            id,
            MeshEntry {
                header: Some(header.clone()),
                stage: Stage::Known,
                ..Default::default()
            },
        );
    }

    /// The bytes held for nothing are those of the meshes the scene let go:
    /// not those drawn, whose levels are built and no longer asked for, nor
    /// a mesh held in memory only, which could not be read again.
    #[test]
    fn the_bytes_nothing_uses_are_those_of_the_meshes_let_go() {
        let mut s = mesh_streamer();
        let (drawn, gone, exported, local) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3), Uuid::from_u128(4));
        for (id, len) in [(drawn, 1000), (gone, 200), (exported, 30), (local, 4)] {
            let e = s.entries.entry(id).or_default();
            e.bytes = MeshBytes::whole(Arc::new(vec![0; len]));
            e.stage = Stage::Known;
            e.local = id == local;
        }
        // (an entry that holds nothing is not counted)
        s.want_physics(Uuid::from_u128(5), true);
        for id in [drawn, gone, local] {
            s.want_variant(id, 3, 0);
            // its geometry is built: nothing more is asked for
            s.entries.get_mut(&id).unwrap().wanted_lods.clear();
        }
        s.want(exported, 3);
        let all = HeldBytes {
            meshes: 4,
            bytes: 1234,
            unused: 0,
        };
        assert_eq!(counted(&mut s), all);
        s.leave_scene(&gone);
        s.leave_scene(&local);
        assert_eq!(counted(&mut s), HeldBytes { unused: 200, ..all });
        // the inspector looks at it, then closes
        s.want_physics(gone, true);
        assert_eq!(counted(&mut s), all);
        s.want_physics(gone, false);
        assert_eq!(counted(&mut s).unused, 200);
        // the export has its bytes: nothing else used that mesh
        let e = s.entries.get_mut(&exported).unwrap();
        (e.external, e.wanted_lods) = (0, HashSet::new());
        assert_eq!(counted(&mut s).unused, 230);
        // drawn again, then let go while the inspector looks at it: the
        // inspector's end is the end of its use
        s.want_variant(gone, 2, 0);
        s.entries.get_mut(&gone).unwrap().wanted_lods.clear();
        s.want_physics(gone, true);
        s.leave_scene(&gone);
        assert_eq!(counted(&mut s).unused, 30);
        s.want_physics(gone, false);
        assert_eq!(counted(&mut s).unused, 230);
        // a GPU loss takes every geometry: the mesh drawn counts again as
        // soon as the scene asks for it on the new device
        s.gpu_reset();
        assert_eq!(counted(&mut s).unused, 1230);
        s.want_variant(drawn, 3, 0);
        assert_eq!(counted(&mut s).unused, 230);
    }

    /// A whole new pass over what the meshes hold.
    fn counted(s: &mut MeshStreamer) -> HeldBytes {
        s.held_pass = HeldPass::default();
        while !s.count_held() {}
        s.held_bytes()
    }

    #[test]
    fn what_the_meshes_hold_is_added_up_a_part_at_a_time() {
        let mut s = mesh_streamer();
        let hold = |s: &mut MeshStreamer, n: u128, size: usize| {
            let e = s.entries.entry(Uuid::from_u128(n)).or_default();
            e.bytes = MeshBytes::whole(Arc::new(vec![0; size]));
            e.stage = Stage::Known;
        };
        let held = |meshes, bytes| HeldBytes {
            meshes,
            bytes,
            unused: bytes,
        };
        let pass = |s: &mut MeshStreamer| (0..10).map(|_| s.count_held()).position(|done| done);
        (0..5000).for_each(|n| hold(&mut s, n, 10));
        // the keys, then 2,048 meshes at a time
        assert_eq!(pass(&mut s), Some(3));
        assert_eq!(s.held_bytes(), held(5000, 50_000));
        // those that arrive during a pass are counted by the next
        assert!(!s.count_held());
        (5000..6000).for_each(|n| hold(&mut s, n, 10));
        assert_eq!(pass(&mut s), Some(2));
        assert_eq!(s.held_bytes(), held(5000, 50_000));
        // as many meshes as before, others: the new ones are counted
        for n in 0..1000 {
            s.entries.remove(&Uuid::from_u128(n));
            hold(&mut s, 10_000 + n, 30);
        }
        assert_eq!(pass(&mut s), Some(3));
        assert_eq!(s.held_bytes(), held(6000, 5000 * 10 + 1000 * 30));
        s.entries.clear();
        assert!(s.count_held());
        assert_eq!(s.held_bytes(), HeldBytes::default());
    }

    /// Until a pass has counted meshes, there is no number: the passes of
    /// the login screen, which has none, don't make it a zero.
    #[test]
    fn what_the_meshes_hold_is_not_known_before_the_first_pass_over_them() {
        let mut s = mesh_streamer();
        assert_eq!(s.held_counted(), Some(HeldBytes::default()));
        assert!(s.count_held());
        assert_eq!(s.held_counted(), Some(HeldBytes::default()));
        for n in 0..3000 {
            let e = s.entries.entry(Uuid::from_u128(n)).or_default();
            e.bytes = MeshBytes::whole(Arc::new(vec![0; 10]));
        }
        assert_eq!(s.held_counted(), None);
        // the keys, then the first 2,048 of them
        assert!(!s.count_held() && !s.count_held());
        assert_eq!(s.held_counted(), None);
        assert!(s.count_held());
        assert_eq!(s.held_counted().map(|h| (h.meshes, h.bytes)), Some((3000, 30_000)));
        // the next pass leaves the number of the last one
        assert!(!s.count_held());
        assert_eq!(s.held_counted().map(|h| h.meshes), Some(3000));
        // meshes known, none of them held: a zero that was counted
        s.entries.values_mut().for_each(|e| e.bytes = MeshBytes::default());
        while !s.count_held() {}
        assert_eq!(s.held_counted(), Some(HeldBytes::default()));
    }

    /// A geometry that reaches the scene without having been asked for by
    /// it (built for an export, then drawn) is a use of the mesh.
    #[test]
    fn a_geometry_built_for_an_export_and_drawn_is_a_use() {
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        s.want(id, 3);
        let e = s.entries.get_mut(&id).unwrap();
        (e.external, e.wanted_lods, e.stage) = (0, HashSet::new(), Stage::Known);
        e.bytes = MeshBytes::whole(Arc::new(vec![0; 10]));
        assert_eq!(counted(&mut s).unused, 10);
        s.enter_scene(&id);
        assert_eq!(counted(&mut s).unused, 0);
        s.leave_scene(&id);
        assert_eq!(counted(&mut s).unused, 10);
    }

    /// Triangles of the geometry a job built; None: nothing to upload.
    fn triangles(built: JobResult) -> Option<usize> {
        match built {
            JobResult::Geometry { geom, .. } => Some(
                geom.faces
                    .iter()
                    .flatten()
                    .map(|f| match f {
                        crate::scene::jobs::FaceUpload::Memory(g) => g.indices.len() / 3,
                        crate::scene::jobs::FaceUpload::Staged(_) => 0,
                    })
                    .sum(),
            ),
            _ => None,
        }
    }

    /// The job of geometry (`lod`, `alt`) of mesh `id` as
    /// `MeshStreamer::build` starts it, run here on `bytes`.
    fn run_level(s: &MeshStreamer, rig: &crate::scene::anim::Rig, id: Uuid, (lod, alt): (u8, u8), bytes: &MeshBytes) -> JobResult {
        let e = &s.entries[&id];
        let level = e.level(&id, wanted_code(lod, alt), (&s.budgets, &s.worn_budgets), &s.tangents);
        build_mesh_lod(
            id,
            &level,
            bytes,
            e.header.as_ref().expect("header"),
            None,
            rig,
            &AtomicU8::new(0),
            None,
        )
    }

    /// The bytes of one block of `asset` alone.
    fn block_of(asset: &[u8], block: (usize, usize)) -> MeshBytes {
        let mut bytes = MeshBytes::default();
        bytes.add(block.0, Arc::new(asset[block.0..block.0 + block.1].to_vec()));
        bytes
    }

    /// A download of mesh `id`'s header in flight, as `update` leaves it.
    fn mesh_fetching(s: &mut MeshStreamer, id: Uuid) -> u64 {
        s.want(id, 3);
        let key = FETCH_KIND_MESH | s.next_key;
        s.next_key += 1;
        s.by_key.insert(key, id);
        if let Some(e) = s.entries.get_mut(&id) {
            e.stage = Stage::Fetching;
            e.inflight.push((key, None));
        }
        key
    }

    /// The next mesh part a job parsed, handed to the streamer.
    pub(super) fn take_part(s: &mut MeshStreamer, jobs: &Jobs, rx: &crossbeam_channel::Receiver<JobResult>) {
        loop {
            match rx.recv_timeout(Duration::from_secs(10)).expect("job result") {
                JobResult::MeshPart { id, arrival } => return s.on_part(id, *arrival, jobs),
                _ => continue,
            }
        }
    }

    /// The original job can report Done before the large mesh worker
    /// delivers the geometry. Both messages share one deadline.
    fn next_geometry(rx: &crossbeam_channel::Receiver<JobResult>) -> JobResult {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match rx.recv_deadline(deadline).expect("geometry") {
                JobResult::Done => continue,
                level @ JobResult::Geometry { .. } => return level,
                _ => panic!("expected mesh geometry"),
            }
        }
    }

    pub(super) fn reply(key: u64, data: &[u8], offset: usize) -> FetchResult {
        FetchResult {
            key,
            status: 206,
            complete: false,
            total: None,
            offset: offset as u64,
            data: Ok(data.to_vec()),
            cancelled: false,
        }
    }

    #[test]
    fn another_grid_s_meshes_are_forgotten_and_their_late_replies_ignored() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let asset = rigged_asset(&lib);
        let dir = std::env::temp_dir().join(format!("aurora-mesh-grid-{}", Uuid::new_v4()));
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let mut s = MeshStreamer::new(dir.join("a"));
        let [held, reading, fetching, local] = [1, 2, 3, 4].map(Uuid::from_u128);
        for (id, stage) in [(held, Stage::Known), (reading, Stage::Reading), (local, Stage::Known)] {
            s.entries.insert(
                id,
                MeshEntry {
                    stage,
                    local: id == local,
                    bytes: MeshBytes::whole(Arc::new(asset.clone())),
                    ..Default::default()
                },
            );
        }
        s.parsing = 1;
        let key = mesh_fetching(&mut s, fetching);
        s.change_grid(dir.join("b"), &jobs);
        assert_eq!(s.tangents.dir, dir.join("b"));
        assert!(!s.entries.contains_key(&held) && !s.entries.contains_key(&fetching));
        assert!(s.entries[&local].bytes.is_whole(), "made on this computer");
        assert_eq!(s.dropped, [key], "its download is cancelled");
        assert!(s.todo.iter().all(|id| s.entries.contains_key(id)));
        for id in [held, reading, fetching] {
            assert!(s.changed_meta.contains(&id));
        }
        // the reply and the file of the grid left come after all
        s.on_fetch(reply(key, &asset, 0), &jobs);
        assert!(!s.entries.contains_key(&fetching));
        // wanted again meanwhile, it is read from this grid's store, and the
        // late read of the other one is not taken for it
        s.want(reading, 3);
        s.update(&jobs, &fetcher, CAP, &lib.rig);
        assert_eq!((s.entries[&reading].stage, s.parsing), (Stage::Reading, 2));
        s.on_cache(reading, 0, Some(arrival(MeshBytes::whole(Arc::new(asset)), None, false)));
        assert_eq!((s.entries[&reading].stage, s.parsing), (Stage::Reading, 1));
        assert!(!s.entries[&reading].bytes.is_whole() && s.entries[&reading].header.is_none());
        // (not there: it is downloaded)
        let JobResult::MeshCache { id, grid, arrival: None } = rx.recv_timeout(Duration::from_secs(10)).unwrap() else {
            panic!("a miss in the new store");
        };
        s.on_cache(id, grid, None);
        s.update(&jobs, &fetcher, CAP, &lib.rig);
        assert_eq!(s.entries[&reading].stage, Stage::Fetching);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn another_grid_s_materials_are_forgotten_and_their_late_replies_ignored() {
        let dir = std::env::temp_dir().join(format!("aurora-material-grid-{}", Uuid::new_v4()));
        let mut s = MaterialStreamer::new(dir.join("a"));
        let (held, reading) = (Uuid::from_u128(1), Uuid::from_u128(2));
        s.insert(held, PbrMaterial::default());
        s.get(&reading);
        let (before, generation) = (s.grid, s.generation);
        s.change_grid(dir.join("b"));
        assert!(!s.is_loaded(&held) && s.generation != generation);
        assert!(s.todo.is_empty() && s.changed.contains(&held));
        s.get(&reading);
        s.on_job(reading, before, Some(PbrMaterial::default()));
        assert!(!s.is_loaded(&reading), "read from the store of the grid left");
        s.on_job(reading, s.grid, Some(PbrMaterial::default()));
        assert!(s.is_loaded(&reading));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn original_cache_hit_can_continue_after_admission_but_never_skips_a_variant_or_rewrites_the_file() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let asset = Arc::new(rigged_asset(&lib));
        let (_rt, fetcher) = idle_fetcher();
        let dir = std::env::temp_dir().join(format!("aurora-original-high-{}", Uuid::new_v4()));
        let id = Uuid::new_v4();
        let original = Some(HighView::default());
        let variant = Some(HighView { object: 0, worn: 1 });
        for (threads, view, cancel, direct) in [
            (4, original, false, true),
            (4, original, true, true),
            (4, variant, false, false),
            (4, None, false, false),
            (2, original, false, false),
        ] {
            let (jobs, rx) = Jobs::with_parallelism(threads);
            let mut s = MeshStreamer::new(dir.clone());
            s.after_load = true;
            s.budgets = [0.02, 0.01, 0.002, 0.0005, 0.001, 0.002];
            MeshBytes::whole(asset.clone()).save(&cache_path(&dir, &id).unwrap()).unwrap();
            s.want_variant(id, 3, 0);
            if let Some(view) = view {
                s.entries.get_mut(&id).unwrap().prefer(view);
            }
            s.update_with_room(&jobs, &fetcher, None, &lib.rig, 0);
            assert_eq!(s.entries[&id].stage, Stage::New);
            s.update_with_room(&jobs, &fetcher, None, &lib.rig, 1);
            let JobResult::MeshCache { arrival: Some(a), .. } = rx.recv_timeout(Duration::from_secs(10)).unwrap() else {
                panic!("cache metadata first");
            };
            assert_eq!(a.started_high.is_some(), direct);
            if cancel {
                s.unwant(&id);
            }
            s.on_cache(id, 0, Some(*a));
            assert_eq!(s.parsing, 0);
            assert!(s.meta(&id).unwrap().skin.is_some() && s.raw_saves.is_empty());
            assert_eq!(s.builds, usize::from(direct && !cancel));
            if direct {
                let JobResult::Geometry { geom, .. } = next_geometry(&rx) else {
                    panic!("expected geometry");
                };
                assert_eq!(geom.first_high, 0);
                assert_eq!(s.on_geometry_done(&id, 3, 0, geom.mesh_build), !cancel);
            } else {
                assert!(s.entries[&id].wanted_lods.contains(&3));
            }
            assert_eq!((s.builds, s.first_builds), (0, 0));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn complete_reply_delivers_the_skin_before_the_first_high_without_an_update() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let asset = rigged_asset(&lib);
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(77);
        for cancelled in [false, true] {
            let (jobs, rx) = Jobs::with_parallelism(4);
            let id = if cancelled { Uuid::from_u128(78) } else { id };
            let key = mesh_fetching(&mut s, id);
            s.want_variant(id, 3, 0);
            let mut r = reply(key, &asset, 0);
            r.status = 200;
            r.complete = true;
            s.on_mesh_reply(r, &jobs, &lib.rig);
            if cancelled {
                s.unwant(&id);
            }
            let JobResult::MeshPart { id: got, arrival } = rx.recv_timeout(Duration::from_secs(10)).unwrap() else {
                panic!("metadata first");
            };
            assert_eq!(got, id);
            let token = arrival.started_high.expect("the first level continues").build;
            s.on_part(id, *arrival, &jobs);
            assert!(s.meta(&id).unwrap().skin.is_some());
            assert_eq!(s.builds, usize::from(!cancelled));
            assert_eq!(s.first_builds, s.builds);
            assert_eq!(s.parsing, 0);
            let JobResult::Geometry { key, geom, .. } = next_geometry(&rx) else {
                panic!("expected geometry");
            };
            assert_eq!(key, GeomKey::Mesh { id, lod: 3, alt: 0 });
            assert_eq!(geom.mesh_build, token);
            assert_eq!(geom.first_high, 0);
            assert_eq!(s.on_geometry_done(&id, 3, 0, token), !cancelled);
            assert_eq!(s.builds, 0);
            assert_eq!(s.first_builds, 0);
        }
    }

    #[test]
    fn device_loss_during_parsing_retires_the_continuation_but_keeps_the_request() {
        let (jobs, rx) = Jobs::with_parallelism(4);
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(83);
        let key = mesh_fetching(&mut s, id);
        s.want_variant(id, 3, 0);
        let mut r = reply(key, &rigged_asset(&lib), 0);
        r.status = 200;
        r.complete = true;
        s.on_mesh_reply(r, &jobs, &lib.rig);
        let JobResult::MeshPart { arrival, .. } = rx.recv_timeout(Duration::from_secs(10)).unwrap() else {
            panic!("metadata first")
        };
        let build = arrival.started_high.expect("continued").build;
        s.gpu_reset();
        s.want_variant(id, 3, 0);
        s.on_part(id, *arrival, &jobs);
        let _ = next_geometry(&rx);
        assert!(s.entries[&id].wanted_lods.contains(&3));
        assert_eq!(s.builds, 0);
        assert_eq!(s.first_builds, 0);
        assert!(!s.on_geometry_done(&id, 3, 0, build));
        let (_rt, fetcher) = idle_fetcher();
        s.update(&jobs, &fetcher, None, &lib.rig);
        let JobResult::Geometry { geom, .. } = next_geometry(&rx) else {
            panic!("replacement")
        };
        assert_ne!(geom.mesh_build, build);
        assert!(s.on_geometry_done(&id, 3, 0, geom.mesh_build));
    }

    #[test]
    fn a_partial_download_or_a_single_worker_keeps_the_regular_admission_path() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let asset = rigged_asset(&lib);
        for (threads, status) in [(4, 206), (2, 200)] {
            let (jobs, rx) = Jobs::with_parallelism(threads);
            let mut s = mesh_streamer();
            let id = Uuid::from_u128(79);
            let key = mesh_fetching(&mut s, id);
            s.want_variant(id, 3, 0);
            let mut r = reply(key, &asset, 0);
            r.status = status;
            r.complete = status == 200;
            s.on_mesh_reply(r, &jobs, &lib.rig);
            take_part(&mut s, &jobs, &rx);
            assert!(s.entries[&id].wanted_lods.contains(&3));
            assert_eq!(s.builds, 0);
            assert_eq!(s.parsing, 0);
        }
    }

    #[test]
    fn raw_cache_skips_a_busy_file_but_keeps_its_next_snapshot() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-followup-{}", Uuid::new_v4()));
        let (jobs, _rx) = Jobs::single_worker();
        let mut s = MeshStreamer::new(dir.clone());
        let first = Uuid::new_v4();
        let next = Uuid::new_v4();
        let active = Arc::new(());
        s.entries.entry(first).or_default().saving = Arc::downgrade(&active);
        for id in [first, next] {
            s.entries.entry(id).or_default().bytes = MeshBytes::whole(Arc::new(vec![8; 256]));
            s.save_raw(&jobs, id);
        }
        assert_eq!(s.submit_saves(&jobs), 1);
        assert_eq!(s.raw_saves.front(), Some(&first));
        assert!(!s.entries[&next].save_pending);
        drop(active);
        assert!(jobs.finish_with_mesh_saves(Duration::from_secs(30), || s.submit_saves(&jobs)));
        for id in [first, next] {
            assert_eq!(crate::cache::read(cache_path(&dir, &id).unwrap()).unwrap(), vec![8; 256]);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_mesh_goes_to_the_pack_and_comes_back_from_it_without_a_file() {
        let bench = mesh_pack::Bench::new();
        let dir = std::env::temp_dir().join(format!("aurora-mesh-packed-{}", Uuid::new_v4()));
        let streamer = || MeshStreamer::with_pack(dir.clone(), Some(bench.pack()));
        let (asset, _) = crate::demo::lod_repair::asset(false).unwrap();
        let id = Uuid::new_v4();
        let mut s = streamer();
        let (jobs, _rx) = Jobs::single_worker();
        s.entries.entry(id).or_default().bytes = MeshBytes::whole(Arc::new(asset.clone()));
        s.save_raw(&jobs, id);
        assert!(jobs.finish_with_mesh_saves(Duration::from_secs(60), || s.submit_saves(&jobs)));
        let mut s = streamer();
        let (jobs, rx) = Jobs::single_worker();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        s.want(id, 0);
        s.update_with_room(&jobs, &fetcher, None, &rig, 1);
        let JobResult::MeshCache { arrival: Some(a), .. } = rx.recv_timeout(Duration::from_secs(60)).unwrap() else {
            panic!("it was not read");
        };
        assert!(a.bytes.is_whole() && a.bytes.first() == Some(&asset[..]));
        assert_eq!(std::fs::read_dir(dir.join("mesh")).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn raw_cache_overflow_merges_late_blocks_and_drains_at_exit() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-queue-{}", Uuid::new_v4()));
        let mut s = MeshStreamer::new(dir.clone());
        let (jobs, _rx) = Jobs::single_worker();
        let (release, blocked) = crossbeam_channel::bounded(1);
        assert!(jobs.try_raw_write(usize::MAX, || move || {
            let _ = blocked.recv();
        }));
        let id = Uuid::new_v4();
        let part = Arc::new(vec![8; 5000]);
        s.entries.entry(id).or_default().bytes.add(0, part.clone());
        s.save_raw(&jobs, id);
        s.entries.get_mut(&id).unwrap().bytes.add(7000, Arc::new(vec![3; 128]));
        s.save_raw(&jobs, id);
        assert_eq!(s.raw_saves.len(), 1);
        assert_eq!(Arc::strong_count(&part), 2, "only the entry and this test keep the bytes");
        // More files than the writer accepts at once. No new frame is
        // needed to write them all once the shutdown wait begins.
        let others: Vec<_> = (0..100).map(|_| Uuid::new_v4()).collect();
        for &other in &others {
            s.entries.entry(other).or_default().bytes = MeshBytes::whole(part.clone());
            s.save_raw(&jobs, other);
        }
        assert_eq!(s.submit_saves(&jobs), 101);
        assert_eq!(jobs.pending(), 0);
        assert!(!jobs.finish_with_mesh_saves(Duration::ZERO, || s.submit_saves(&jobs)));
        release.send(()).unwrap();
        assert!(jobs.finish_with_mesh_saves(Duration::from_secs(30), || s.submit_saves(&jobs)));
        assert!(s.raw_saves.is_empty());
        assert!(!s.entries[&id].save_pending);
        let read = |key: &Uuid| crate::cache::read(cache_path(&dir, key).unwrap()).unwrap();
        let merged = MeshBytes::decode(read(&id)).unwrap();
        assert!(merged.holds((0, 5000)) && merged.holds((7000, 128)));
        for other in others {
            assert_eq!(read(&other), *part);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The order before (`AURORA_LOD_AFTER_LOAD=off`): a level left nearly
    /// empty is made again from the high level, its
    /// block is asked with the level's own, and the level is built once
    /// both came. Without the setting, for a mesh held in memory and after
    /// a failed download, the level is built as uploaded, from its block.
    #[test]
    fn an_empty_level_waits_for_the_high_level_it_is_made_from() {
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let (medium, high) = (header.lods[2].expect("medium"), header.lods[3].expect("high"));
        let known = |s: &mut MeshStreamer, id: Uuid| {
            s.entries.insert(
                id,
                MeshEntry {
                    header: Some(header.clone()),
                    stage: Stage::Known,
                    ..Default::default()
                },
            );
            s.want(id, 2);
        };
        let part = |range: (usize, usize)| Arc::new(asset[range.0..range.0 + range.1].to_vec());

        let mut s = mesh_streamer();
        s.after_load = false;
        s.repair = true;
        let id = Uuid::from_u128(1);
        known(&mut s, id);
        assert_eq!(s.entries[&id].missing(), [medium, high]);
        let e = s.entries.get_mut(&id).expect("entry");
        e.bytes.add(medium.0, part(medium));
        assert!(!e.buildable() && e.has_work());
        assert_eq!(e.missing(), [high]);
        e.bytes.add(high.0, part(high));
        assert!(e.buildable());
        // the high level itself has nothing to wait for
        assert_eq!(e.rebuild_source(3), None);

        // a download failed: the level no longer waits
        let failing = Uuid::from_u128(2);
        known(&mut s, failing);
        s.fail(failing, Duration::ZERO, false);
        let e = s.entries.get_mut(&failing).expect("entry");
        assert_eq!(e.missing(), [medium]);
        e.bytes.add(medium.0, part(medium));
        assert!(e.buildable());

        // a mesh held in memory is drawn as its file has it
        let local = Uuid::from_u128(3);
        s.insert_local(local, Arc::new(asset.clone()), header.clone(), None);
        s.want(local, 2);
        assert_eq!(s.entries[&local].rebuild_source(2), None);
        s.repair_local(&local);
        assert_eq!(s.entries[&local].rebuild_source(2), Some(high));

        // the setting off: every level as uploaded
        s.repair = false;
        let plain = Uuid::from_u128(4);
        known(&mut s, plain);
        assert_eq!(s.entries[&plain].missing(), [medium]);
    }

    /// A level whose sizes say nothing against it waits for the high level
    /// too, to be compared with it: with a fair number of triangles and the
    /// wrong shape, it is made again from the high level.
    #[test]
    fn a_level_of_the_wrong_shape_is_made_again_from_the_high_level() {
        use aurora_assets::mesh_lod::deviation::deviation;
        let count = |faces: &[MeshFace]| faces.iter().map(|f| f.indices.len() / 3).sum::<usize>();
        let (asset, _) = crate::demo::lod_repair::misshapen().expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let (medium, high) = (header.lods[2].expect("medium"), header.lods[3].expect("high"));
        let mut s = mesh_streamer();
        // (the order before: the level waits for the high level it is
        // compared with; shown as uploaded first, its other geometry does)
        s.after_load = false;
        let id = Uuid::from_u128(1);
        for (repair, missing) in [(false, vec![medium]), (true, vec![medium, high])] {
            s.repair = repair;
            s.entries.insert(
                id,
                MeshEntry {
                    header: Some(header.clone()),
                    stage: Stage::Known,
                    ..Default::default()
                },
            );
            s.want(id, 2);
            assert_eq!(s.entries[&id].missing(), missing, "repair {repair}");
        }

        let bytes = MeshBytes::whole(Arc::new(asset));
        let level =
            |lod: usize| aurora_assets::decode_mesh_lod(bytes.section(header.lods[lod].expect("level")).expect("held")).expect("faces");
        let top = level(3);
        for (lod, max_error) in [(2u8, 0.0021), (1, 0.0085), (0, 0.017)] {
            let uploaded = level(usize::from(lod));
            // neither nearly empty nor heavy
            assert!(count(&uploaded) * 16 > count(&top) && count(&uploaded) * 8 < count(&top));
            let (drawn, generated) = repaired(
                id,
                lod,
                usize::from(lod),
                &bytes,
                &header,
                uploaded.clone(),
                max_error,
                (false, false),
            );
            assert_eq!(
                generated.as_ref().map(|origin| origin.faces.as_ref()),
                Some(top.as_slice()),
                "level {lod}"
            );
            assert_eq!(drawn.len(), 2, "both materials keep their face");
            assert!(
                count(&drawn) > 40 && count(&drawn) <= count(&top) >> (3 - lod),
                "level {lod}: {} of {}",
                count(&drawn),
                count(&top)
            );
            let (before, after) = (
                deviation(&uploaded, &top).expect("measure"),
                deviation(&drawn, &top).expect("measure"),
            );
            assert!(after * 4.0 < before && after <= max_error, "level {lod}: {after} from {before}");
        }
    }

    /// A level with the right shape and texture coordinates that point
    /// anywhere is made again from the high level, whose texture it keeps;
    /// the same level with its texture in place is the creator's.
    #[test]
    fn a_level_of_the_wrong_texture_is_made_again_from_the_high_level() {
        use aurora_assets::mesh_lod::deviation::measure;
        let count = |faces: &[MeshFace]| faces.iter().map(|f| f.indices.len() / 3).sum::<usize>();
        let id = Uuid::from_u128(1);
        for scrambled in [false, true] {
            let (asset, _) = crate::demo::lod_repair::mistextured(scrambled).expect("asset");
            let header = aurora_assets::parse_mesh_header(&asset).expect("header");
            let bytes = MeshBytes::whole(Arc::new(asset));
            let level =
                |lod: usize| aurora_assets::decode_mesh_lod(bytes.section(header.lods[lod].expect("level")).expect("held")).expect("faces");
            let top = level(3);
            // (as the lowest level it is heavy, and lightened from its own
            // triangles)
            for (lod, max_error) in [(2u8, 0.0021), (1, 0.0085)] {
                let uploaded = level(usize::from(lod));
                assert_eq!(planned(lod, usize::from(lod), &header).0, Plan::Check);
                let before = measure(&uploaded, &top).expect("measure");
                let (drawn, generated) = repaired(
                    id,
                    lod,
                    usize::from(lod),
                    &bytes,
                    &header,
                    uploaded.clone(),
                    max_error,
                    (false, false),
                );
                let after = measure(&drawn, &top).expect("measure");
                assert_eq!(generated.is_some(), scrambled, "level {lod}: {before:?}");
                if scrambled {
                    assert_eq!(drawn.len(), 2, "both materials keep their face");
                    assert!(count(&drawn) <= count(&top) >> (3 - lod), "level {lod}: {}", count(&drawn));
                    let (slid, kept) = (before.texture.expect("texture"), after.texture.expect("texture"));
                    assert!(slid > 0.05 && kept <= max_error, "level {lod}: {kept} from {slid}");
                    assert!(after.shape <= max_error * 1.5, "level {lod}: {}", after.shape);
                }
            }
        }
    }

    /// What an avatar wears takes the error of the avatar, in metres: a
    /// small dense piece loses far more triangles than its own size allows.
    #[test]
    fn a_worn_mesh_takes_the_error_of_its_avatar() {
        use glam::{Mat4, Vec3};
        let cube = |scale: Option<[f32; 3]>| MeshFace {
            positions: vec![[-0.5, -0.5, -0.5], [0.5, 0.5, 0.5], [0.5, -0.5, 0.5]],
            indices: vec![0, 1, 2],
            normalized_scale: scale,
            ..Default::default()
        };
        let near = |fraction: Option<f32>, expected: f32| {
            assert!(
                fraction.is_some_and(|f| (f - expected).abs() < expected * 1e-3),
                "{fraction:?} for {expected}"
            );
        };
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let chest = rig.default_world_inv[rig.names["mChest"]];
        // a skin on the chest: the bind shape, then what the inverse bind
        // matrix adds to the inverse of the joint
        let skin = |bind_shape: Mat4, inverse: Mat4| SkinInfo {
            joint_names: vec!["mChest".to_owned()],
            inverse_bind: vec![chest * inverse],
            bind_shape,
            ..Default::default()
        };
        let sized = |size: f32| skin(Mat4::from_scale(Vec3::splat(size)), Mat4::IDENTITY);
        let fraction = |faces: &[MeshFace], skin: &SkinInfo, metres: f32| {
            worn_size(faces, skin, &rig, None).and_then(|s| worn_fraction(s.size, metres))
        };
        // a piece 20 cm across, a body 2 m tall
        near(fraction(&[cube(None)], &sized(0.2), 0.00064), 0.0032);
        near(fraction(&[cube(None)], &sized(2.0), 0.00064), 0.00032);
        let shared = SharedHigh::default();
        let faces = [cube(None)];
        let short = sized(0.2);
        for metres in [0.00064, 0.0017, 0.0039] {
            assert_eq!(
                worn_size(&faces, &short, &rig, Some(&shared)).and_then(|s| worn_fraction(s.size, metres)),
                fraction(&faces, &short, metres)
            );
        }
        assert!(shared.worn_size.get().is_some_and(Option::is_some));
        assert!(
            worn_size(&faces, &short, &rig, Some(&shared))
                .and_then(|s| worn_fraction(s.size, f32::NAN))
                .is_none()
        );
        // the creator's proportions: 0.4 m along the longest side
        let tall = [cube(Some([1.0, 4.0, 1.0]))];
        let thin = Mat4::from_scale(Vec3::new(0.1, 0.4, 0.1));
        near(fraction(&tall, &skin(thin, Mat4::IDENTITY), 0.002), 0.005);
        // turned on the skeleton, the same
        near(
            fraction(&tall, &skin(Mat4::from_rotation_x(0.7) * thin, Mat4::IDENTITY), 0.002),
            0.005,
        );
        near(fraction(&tall, &skin(thin, Mat4::from_rotation_z(1.1)), 0.002), 0.005);
        // made in centimetres: a bind shape of a hundredth that the inverse
        // bind matrix undoes, or the size in the inverse bind matrix alone
        let hundred = Mat4::from_scale(Vec3::splat(100.0));
        near(
            fraction(&[cube(None)], &skin(Mat4::from_scale(Vec3::splat(0.002)), hundred), 0.00064),
            0.0032,
        );
        near(
            fraction(&[cube(None)], &skin(Mat4::from_scale(Vec3::splat(0.02)), hundred), 0.00064),
            0.00032,
        );
        near(
            fraction(&[cube(None)], &skin(hundred, Mat4::from_scale(Vec3::splat(0.002))), 0.00064),
            0.0032,
        );
        // the joints that carry a vertex count, the largest of them
        let mut two = sized(0.2);
        two.joint_names.push("mHead".to_owned());
        two.inverse_bind
            .push(rig.default_world_inv[rig.names["mHead"]] * Mat4::from_scale(Vec3::splat(10.0)));
        let on = |joint: u8| MeshFace {
            joints: vec![[joint, 0, 0, 0]; 3],
            weights: vec![[1.0, 0.0, 0.0, 0.0]; 3],
            ..cube(None)
        };
        near(fraction(&[on(0)], &two, 0.00064), 0.0032);
        near(fraction(&[on(1)], &two, 0.00064), 0.00032);
        near(fraction(&[on(0), on(1)], &two, 0.00064), 0.00032);
        near(fraction(&[cube(None)], &two, 0.00064), 0.00032);
        // within its bounds, and nothing without a size or a known joint
        near(fraction(&[cube(None)], &sized(0.01), 0.0094), WORN_FRACTIONS.1);
        near(fraction(&[cube(None)], &sized(50.0), 0.00064), WORN_FRACTIONS.0);
        assert!(fraction(&[], &sized(1.0), 0.001).is_none());
        assert!(fraction(&[MeshFace::default()], &sized(1.0), 0.001).is_none());
        assert!(fraction(&[cube(None)], &sized(0.0), 0.001).is_none());
        assert!(fraction(&[cube(None)], &sized(f32::NAN), 0.001).is_none());
        assert!(fraction(&[cube(None)], &sized(1.0), f32::NAN).is_none());
        assert!(fraction(&[cube(Some([0.0; 3]))], &sized(1.0), 0.001).is_none());
        assert!(fraction(&[cube(None)], &SkinInfo::default(), 0.001).is_none());
        let unknown = SkinInfo {
            joint_names: vec!["no such joint".to_owned()],
            ..sized(1.0)
        };
        assert!(fraction(&[cube(None)], &unknown, 0.001).is_none());

        // the job: the lighter version of a dense high level, for a piece
        // 16 cm across on its skeleton and made in centimetres, with and
        // without an avatar
        let (asset, _) = crate::demo::lod_repair::asset(false).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let bytes = MeshBytes::whole(Arc::new(asset));
        let high = aurora_assets::decode_mesh_lod(bytes.section(header.lods[3].expect("high")).expect("held")).expect("faces");
        let scale = Vec3::from(high[0].normalized_scale.unwrap_or([1.0; 3]));
        let skin = Arc::new(skin(Mat4::from_scale(scale * (0.0016 / scale.max_element())), hundred));
        let lighter = |worn_error: Option<f32>| {
            let level = Level {
                tangents: Arc::default(),
                shared_high: None,
                probe: 0,
                probe_faces: 0,
                passed_finer: false,
                lod: 3,
                alt: 1,
                max_error: Some(0.00053),
                kept_only: false,
                worn_error,
                plain: false,
                made: Arc::default(),
                stored: None,
                stored_other: None,
            };
            match build_mesh_lod(
                Uuid::from_u128(7),
                &level,
                &bytes,
                &header,
                Some(skin.clone()),
                &rig,
                &AtomicU8::new(0),
                None,
            ) {
                JobResult::Geometry { geom, .. } => geom
                    .faces
                    .iter()
                    .flatten()
                    .map(|f| match f {
                        crate::scene::jobs::FaceUpload::Memory(g) => g.indices.len() / 3,
                        crate::scene::jobs::FaceUpload::Staged(_) => 0,
                    })
                    .sum::<usize>(),
                _ => 0,
            }
        };
        let uploaded: usize = high.iter().map(|f| f.indices.len() / 3).sum();
        let (own, worn) = (lighter(None), lighter(Some(0.00064)));
        assert!(own > 0 && own * 2 < uploaded, "{own} of {uploaded}");
        assert!(worn > 100 && worn * 3 < own, "{worn} worn, {own} for its own size");
    }

    /// A level that differs has two geometries. In the order before
    /// (`AURORA_LOD_AFTER_LOAD=off`) the one built first follows
    /// the setting and keeps what it holds when it is built again; the
    /// other one is the level the other way, and the scene is told which
    /// one the setting asks for now.
    #[test]
    fn a_level_that_differs_has_both_its_geometries() {
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let count = |built: JobResult| match built {
            JobResult::Geometry { geom, .. } => geom
                .faces
                .iter()
                .flatten()
                .map(|f| match f {
                    crate::scene::jobs::FaceUpload::Memory(g) => g.indices.len() / 3,
                    crate::scene::jobs::FaceUpload::Staged(_) => 0,
                })
                .sum::<usize>(),
            _ => 0,
        };
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let bytes = MeshBytes::whole(Arc::new(asset));
        // what `build` hands to the job for a level asked for
        let build_level = |s: &mut MeshStreamer, id: Uuid, lod: u8, alt: u8| {
            s.want_variant(id, lod, alt);
            let e = &s.entries[&id];
            let level = e.level(&id, wanted_code(lod, alt), (&s.budgets, &s.worn_budgets), &s.tangents);
            count(build_mesh_lod(id, &level, &bytes, &header, None, &rig, &AtomicU8::new(0), None))
        };
        let build = |s: &mut MeshStreamer, id: Uuid, alt: u8| build_level(s, id, 2, alt);
        let known = |s: &mut MeshStreamer, id: Uuid| {
            s.entries.insert(
                id,
                MeshEntry {
                    header: Some(header.clone()),
                    stage: Stage::Known,
                    ..Default::default()
                },
            );
        };

        // the setting on when the level arrives: generated first
        let mut s = mesh_streamer();
        s.after_load = false;
        s.repair = true;
        let on = Uuid::from_u128(1);
        known(&mut s, on);
        assert!(s.variant_wanted(&on, 2, 1) == 0 && !s.level_varies(&on, 2) && !s.level_replaced(&on, 2));
        let generated = build(&mut s, on, 0);
        assert!(generated > 40, "{generated}");
        assert!(s.level_varies(&on, 2) && s.level_replaced(&on, 2));
        assert_eq!(s.variant_wanted(&on, 2, 1), 0);
        // turned off: the other geometry, which is the level as uploaded
        assert_eq!(s.variant_wanted(&on, 2, 0), 1);
        s.repair = false;
        assert_eq!(build(&mut s, on, 1), 8);
        // the first one asked for again holds what it held
        assert_eq!(build(&mut s, on, 0), generated);
        assert!(s.variant_wanted(&on, 2, 0) == 1 && s.variant_wanted(&on, 2, 1) == 0);

        // the setting off when the level arrives: as uploaded first
        let off = Uuid::from_u128(2);
        known(&mut s, off);
        assert_eq!(build(&mut s, off, 0), 8);
        assert!(s.level_varies(&off, 2) && !s.level_replaced(&off, 2));
        assert_eq!(s.variant_wanted(&off, 2, 0), 0);
        // turned on: the other geometry is the generated one
        assert_eq!(s.variant_wanted(&off, 2, 1), 1);
        s.repair = true;
        assert_eq!(build(&mut s, off, 1), generated);
        assert!(s.level_replaced(&off, 2));
        assert_eq!(build(&mut s, off, 0), 8);

        // the high level is built as uploaded first whatever the settings,
        // and a dense one has lighter versions as its other geometries: for
        // the objects that draw them (`generated`, the version their size
        // on screen asks for), not for the close ones; each lighter as it is
        // drawn smaller
        for id in [on, off] {
            assert!(s.variant_wanted(&id, 3, 1) == 0 && s.variant_wanted(&id, 3, 0) == 0);
            let uploaded = build_level(&mut s, id, 3, 0);
            assert!(uploaded > 12_000, "{uploaded}");
            assert!(s.level_varies(&id, 3));
            assert!(s.variant_wanted(&id, 3, 1) == 1 && s.variant_wanted(&id, 3, 0) == 0);
            let lighter = build_level(&mut s, id, 3, 1);
            assert!(lighter > 500 && lighter * 2 < uploaded, "{lighter} of {uploaded}");
            assert!(s.variant_wanted(&id, 3, 1) == 1 && s.variant_wanted(&id, 3, 0) == 0);
            // the coarser versions, asked for by smaller objects
            assert_eq!(s.variant_wanted(&id, 3, 2), 2);
            let smaller = build_level(&mut s, id, 3, 2);
            assert!(smaller > 100 && smaller < lighter, "{smaller} of {lighter}");
            let smallest = build_level(&mut s, id, 3, HIGH_BANDS);
            assert!(smallest > 50 && smallest < smaller, "{smallest} of {smaller}");
            assert_eq!(s.variant_wanted(&id, 3, HIGH_BANDS + 4), HIGH_BANDS);
            // asked for again, each holds what it held
            assert_eq!(build_level(&mut s, id, 3, 0), uploaded);
            assert_eq!(build_level(&mut s, id, 3, 1), lighter);
            assert_eq!(build_level(&mut s, id, 3, 2), smaller);
            s.repair = !s.repair;
        }
        // a coarser version that had too little to lose gives way to a finer one
        s.entries[&on].made[made_slot(3, HIGH_BANDS)].store(MADE_SAME, Ordering::Relaxed);
        assert_eq!(s.variant_wanted(&on, 3, HIGH_BANDS), HIGH_BANDS - 1);
        for band in 1..=HIGH_BANDS {
            s.entries[&on].made[made_slot(3, band)].store(MADE_SAME, Ordering::Relaxed);
        }
        assert_eq!(s.variant_wanted(&on, 3, HIGH_BANDS), 0);
        s.fail(on, Duration::ZERO, false);
        assert!(s.variant_wanted(&on, 2, 0) == 0 && !s.level_replaced(&on, 2));
    }

    /// Shown as uploaded first: with the repair on, the first geometry of a
    /// level is built from its own block as with the setting off, without
    /// the high level's block nor the simplifier; the generated one is the
    /// other geometry, asked for afterwards. A level the repair looks at
    /// and keeps uploads nothing a second time.
    #[test]
    fn a_level_is_first_built_as_uploaded() {
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let (medium, high) = (header.lods[2].expect("medium"), header.lods[3].expect("high"));
        let own = block_of(&asset, medium);
        let whole = MeshBytes::whole(Arc::new(asset));
        let mut s = mesh_streamer();
        s.repair = true;
        let id = Uuid::from_u128(1);
        known_mesh(&mut s, id, &header);
        s.want(id, 2);
        // its own block, not the high level's
        assert_eq!(s.entries[&id].missing(), [medium]);
        s.entries.get_mut(&id).expect("entry").bytes = own.clone();
        assert!(s.entries[&id].buildable());
        // built from that block alone: the sheet as uploaded
        assert_eq!(triangles(run_level(&s, &rig, id, (2, 0), &own)), Some(8));
        assert!(s.level_varies(&id, 2) && !s.level_replaced(&id, 2));
        // the scene then asks for the other geometry, the generated one,
        // which waits for the high level
        assert_eq!((s.variant_wanted(&id, 2, 1), s.variant_wanted(&id, 2, 0)), (1, 0));
        s.want_variant(id, 2, 1);
        assert_eq!(s.entries[&id].missing(), [high]);
        assert!(!s.entries[&id].holds_level(wanted_code(2, 1)));
        let generated = triangles(run_level(&s, &rig, id, (2, 1), &whole)).expect("geometry");
        assert!(generated > 40, "{generated}");
        assert!(s.level_replaced(&id, 2));
        // asked for again, each holds what it held
        assert_eq!(triangles(run_level(&s, &rig, id, (2, 0), &whole)), Some(8));
        assert_eq!(triangles(run_level(&s, &rig, id, (2, 1), &whole)), Some(generated));
        assert_eq!((s.variant_wanted(&id, 2, 1), s.variant_wanted(&id, 2, 0)), (1, 0));

        // a level the repair compares with the high level and keeps: the
        // geometry built first already holds these faces
        let (asset, _) = crate::demo::lod_repair::mistextured(false).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let whole = MeshBytes::whole(Arc::new(asset));
        let kept = Uuid::from_u128(2);
        known_mesh(&mut s, kept, &header);
        s.want(kept, 2);
        let uploaded = triangles(run_level(&s, &rig, kept, (2, 0), &whole)).expect("geometry");
        assert!(uploaded > 40, "{uploaded}");
        assert_eq!(s.variant_wanted(&kept, 2, 1), 1);
        s.want_variant(kept, 2, 1);
        let other = GeomKey::Mesh { id: kept, lod: 2, alt: 1 };
        assert!(matches!(run_level(&s, &rig, kept, (2, 1), &whole), JobResult::GeometrySame { key, .. } if key == other));
        assert_eq!(s.variant_wanted(&kept, 2, 1), 0);
        assert!(!s.level_replaced(&kept, 2));

        // the setting off, a mesh held in memory, a failed download: as
        // uploaded, and no other geometry
        s.repair = false;
        let off = Uuid::from_u128(3);
        known_mesh(&mut s, off, &header);
        s.want(off, 2);
        assert!(!s.entries[&off].takes_kept(wanted_code(2, 0)));
        assert_eq!(triangles(run_level(&s, &rig, off, (2, 0), &whole)), Some(uploaded));
        assert_eq!(s.variant_wanted(&off, 2, 0), 0);
    }

    /// The generated level an earlier visit kept in the disk cache is taken
    /// at once by the first build, when what it was made from is held: a
    /// level made from its own block always, one made from the high level
    /// only when that block is there. Otherwise the level as uploaded.
    #[test]
    fn a_generated_level_kept_on_disk_is_taken_at_once() {
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let dir = std::env::temp_dir().join(format!("aurora-lod-after-load-{}", Uuid::new_v4()));
        let mut s = MeshStreamer::new(dir.clone());
        s.budgets = [0.02, 0.01, 0.002, 0.0005, 0.001, 0.002];
        s.after_load = true;
        s.repair = true;
        // collapsed: made again from the high level; heavy: lightened from
        // its own block
        for (collapsed, id) in [(true, Uuid::from_u128(1)), (false, Uuid::from_u128(2))] {
            let (asset, _) = crate::demo::lod_repair::asset(collapsed).expect("asset");
            let header = aurora_assets::parse_mesh_header(&asset).expect("header");
            let own = block_of(&asset, header.lods[2].expect("medium"));
            let whole = MeshBytes::whole(Arc::new(asset));
            // a first visit: as uploaded, then generated and kept on disk
            known_mesh(&mut s, id, &header);
            s.want(id, 2);
            let uploaded = triangles(run_level(&s, &rig, id, (2, 0), &own)).expect("geometry");
            s.want_variant(id, 2, 1);
            let generated = triangles(run_level(&s, &rig, id, (2, 1), &whole)).expect("geometry");
            assert!(generated > 40 && generated != uploaded, "{generated} of {uploaded}");
            // a later session, the level's own block alone
            known_mesh(&mut s, id, &header);
            s.want(id, 2);
            assert!(s.entries[&id].takes_kept(wanted_code(2, 0)));
            let first = triangles(run_level(&s, &rig, id, (2, 0), &own)).expect("geometry");
            if collapsed {
                assert_eq!(first, uploaded);
                assert!(s.level_varies(&id, 2) && !s.level_replaced(&id, 2));
                assert_eq!(s.variant_wanted(&id, 2, 1), 1);
            } else {
                assert_eq!(first, generated);
                assert!(s.level_replaced(&id, 2));
                // (the other geometry is then the level as uploaded)
                assert_eq!((s.variant_wanted(&id, 2, 1), s.variant_wanted(&id, 2, 0)), (0, 1));
            }
            // the mesh seen up close before: its high level is held
            known_mesh(&mut s, id, &header);
            s.want(id, 2);
            assert_eq!(triangles(run_level(&s, &rig, id, (2, 0), &whole)), Some(generated));
            assert!(s.level_replaced(&id, 2));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// While the scene loads, a lighter version of the high level is tried
    /// from the disk cache alone: taken at once when an earlier visit kept
    /// it; when nothing is kept, or for another error, its job makes
    /// nothing and the version is held back like the other generated
    /// levels, not tried a second time.
    #[test]
    fn a_lighter_high_level_kept_on_disk_is_taken_while_the_scene_loads() {
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let dir = std::env::temp_dir().join(format!("aurora-lod-kept-try-{}", Uuid::new_v4()));
        let mut s = MeshStreamer::new(dir.clone());
        s.budgets = [0.02, 0.01, 0.002, 0.0005, 0.001, 0.002];
        s.after_load = true;
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let whole = MeshBytes::whole(Arc::new(asset));
        let (at, id) = (Instant::now(), Uuid::from_u128(1));
        let lighter = wanted_code(3, 1);
        // the job of the one geometry asked for, started as `build` starts
        // it and run here: a job of the pool may wait for seconds while
        // every test runs
        let next = |s: &mut MeshStreamer| {
            let e = s.entries.get_mut(&id).expect("entry");
            let code = e.wanted_lods.iter().next().copied().expect("a geometry asked for");
            e.wanted_lods.remove(&code);
            e.begin_build(code).unwrap();
            if e.generates(code) {
                e.generating |= 1 << code;
            } else {
                s.first_builds += 1;
            }
            run_level(s, &rig, id, (code & 3, code >> 2), &whole)
        };
        // the mesh arrives and its high level is drawn as uploaded
        let arrive = |s: &mut MeshStreamer| {
            known_mesh(s, id, &header);
            s.entries.get_mut(&id).expect("entry").bytes = whole.clone();
            s.want(id, 3);
            let uploaded = triangles(next(s)).expect("geometry");
            s.on_geometry_done(&id, 3, 0, s.entries[&id].building[&wanted_code(3, 0)]);
            assert_eq!(s.variant_wanted(&id, 3, 1), 1);
            uploaded
        };

        // a first visit while the scene loads: tried, and not the scene
        // loading; nothing is kept, so nothing is made
        s.set_hold(true, at);
        let uploaded = arrive(&mut s);
        s.want_variant(id, 3, 1);
        assert!(!s.held_back(&id, 3, 1) && s.slow_variant(&id, 3, 1) && s.held() == 0);
        let tried = next(&mut s);
        assert!(s.entries[&id].building.contains_key(&lighter) && !s.loading());
        assert!(matches!(
            tried,
            JobResult::GeometryNotKept {
                key: GeomKey::Mesh { lod: 3, alt: 1, .. },
                ..
            }
        ));
        s.on_not_kept(&id, 3, 1, s.entries[&id].building[&wanted_code(3, 1)]);
        assert!(s.entries[&id].building.is_empty() && s.entries[&id].made(3, 1) == MADE_NONE);
        assert_eq!((s.kept_tried, s.kept_not_kept), (1, 1));
        // asked for again: held back, and made once let go
        s.want_variant(id, 3, 1);
        assert!(s.held_back(&id, 3, 1) && s.held() == 1 && s.entries[&id].wanted_lods.is_empty());
        assert_eq!(s.release_held_since(at), 1);
        let made = triangles(next(&mut s)).expect("geometry");
        s.on_geometry_done(&id, 3, 1, s.entries[&id].building[&wanted_code(3, 1)]);
        assert!(made > 500 && made * 2 < uploaded, "{made} of {uploaded}");
        assert_eq!((s.kept_tried, s.kept_not_kept), (1, 1));

        // a later visit while the scene loads: taken from the disk cache
        assert_eq!(arrive(&mut s), uploaded);
        s.want_variant(id, 3, 1);
        assert!(!s.held_back(&id, 3, 1) && s.held() == 0);
        assert_eq!(triangles(next(&mut s)), Some(made));
        s.on_geometry_done(&id, 3, 1, s.entries[&id].building[&wanted_code(3, 1)]);
        assert_eq!((s.kept_tried, s.kept_not_kept), (2, 1));
        assert!(s.entries[&id].kept_tries == 0 && s.entries[&id].made(3, 1) == MADE_GENERATED);

        // asked for while the scene was calm, and loading starts again
        // before its job does: tried all the same, not held back
        arrive(&mut s);
        s.set_hold(false, at);
        s.want_variant(id, 3, 1);
        s.set_hold(true, at);
        assert!(!s.held_back(&id, 3, 1) && s.entries[&id].wanted_lods.contains(&lighter));
        assert_eq!(triangles(next(&mut s)), Some(made));
        s.on_geometry_done(&id, 3, 1, s.entries[&id].building[&wanted_code(3, 1)]);
        // no object draws the mesh any more: nothing of it stays tried
        arrive(&mut s);
        s.want_variant(id, 3, 1);
        assert!(s.entries[&id].kept_tries != 0);
        s.unwant(&id);
        assert!(s.entries[&id].kept_tries == 0 && s.entries[&id].wanted_lods.is_empty());

        // kept for a larger error than the one allowed now: nothing is
        // made while the scene loads
        s.budgets[budget_slot(3, 1)] /= 8.0;
        arrive(&mut s);
        s.want_variant(id, 3, 1);
        assert!(matches!(next(&mut s), JobResult::GeometryNotKept { .. }));
        s.on_not_kept(&id, 3, 1, s.entries[&id].building[&wanted_code(3, 1)]);
        s.want_variant(id, 3, 1);
        assert!(s.held_back(&id, 3, 1));

        // a level under the high one is not tried: its first geometry took
        // what the disk cache kept (`takes_kept`)
        s.entries[&id].made[made_slot(2, 0)].store(MADE_UPLOADED, Ordering::Relaxed);
        s.want_variant(id, 2, 1);
        assert!(s.held_back(&id, 2, 1) && s.entries[&id].kept_tries == 0);
        // the scene is calm: asked for as it always was
        s.budgets[budget_slot(3, 1)] *= 8.0;
        arrive(&mut s);
        s.set_hold(false, at);
        s.want_variant(id, 3, 1);
        assert!(s.entries[&id].kept_tries == 0 && s.entries[&id].wanted_lods.contains(&lighter));
        assert_eq!(triangles(next(&mut s)), Some(made));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn small_high_variants_reopen_without_decoding_and_recheck_the_worn_size() {
        use crate::scene::jobs::FaceUpload;
        use glam::{Mat4, Vec3};
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(false).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let bytes = MeshBytes::whole(Arc::new(asset));
        let high = aurora_assets::decode_mesh_lod(bytes.section(header.lods[3].unwrap()).unwrap()).unwrap();
        let on_chest = |size| {
            Arc::new(SkinInfo {
                joint_names: vec!["mChest".into()],
                inverse_bind: vec![rig.default_world_inv[rig.names["mChest"]]],
                bind_shape: Mat4::from_scale(Vec3::splat(size)),
                ..Default::default()
            })
        };
        let size = worn_size(&high, &on_chest(1.0), &rig, None).unwrap().size;
        let id = Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("aurora-lod-small-{id}"));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("test.lv33");
        let mut level = Level {
            tangents: Arc::default(),
            shared_high: None,
            probe: 0,
            probe_faces: 0,
            passed_finer: false,
            lod: 3,
            alt: 3,
            max_error: Some(0.001),
            kept_only: false,
            worn_error: Some(0.006 * size),
            plain: false,
            made: Arc::default(),
            stored: Some(path.clone()),
            stored_other: None,
        };
        let build = |level: &Level, scale| build_mesh_lod(id, level, &bytes, &header, Some(on_chest(scale)), &rig, &AtomicU8::new(0), None);
        let prepared = |built| {
            let JobResult::Geometry { geom, .. } = built else {
                panic!("no geometry")
            };
            geom.faces
                .into_iter()
                .map(|upload| {
                    upload.map(|upload| {
                        let FaceUpload::Memory(g) = upload else {
                            panic!("unexpected staging")
                        };
                        let vertices = g
                            .vertices
                            .into_iter()
                            .map(|v| (v.pos.map(f32::to_bits), v.normal, v.uv.map(f32::to_bits)))
                            .collect::<Vec<_>>();
                        let skin = g.skin.map(|s| s.into_iter().map(|v| (v.joints, v.weights)).collect::<Vec<_>>());
                        (g.indices, vertices, skin)
                    })
                })
                .collect::<Vec<_>>()
        };
        level.made[made_slot(3, 0)].store(MADE_UPLOADED, Ordering::Relaxed);
        let first = prepared(build(&level, 1.0));
        assert_eq!(level_cache::load(&path).unwrap().kind, Kind::Ready(Source::Level));
        // A cache hit for a first view must reproduce every attribute
        // without preparing the full level. A new worn size disqualifies it.
        let mut initial = Level {
            tangents: level.tangents.clone(),
            shared_high: Some(Arc::default()),
            probe: 3,
            probe_faces: high.len() as u8,
            passed_finer: false,
            lod: 3,
            alt: 0,
            max_error: level.max_error,
            kept_only: true,
            worn_error: level.worn_error,
            plain: false,
            made: Arc::default(),
            stored: level.stored.clone(),
            stored_other: None,
        };
        let cached = build(&initial, 1.0);
        let JobResult::Geometry { ref geom, key, .. } = cached else {
            panic!("expected a cache hit")
        };
        assert_eq!(key, GeomKey::Mesh { id, lod: 3, alt: 0 });
        assert_eq!(geom.first_high, 3);
        assert_eq!(first, prepared(cached));
        assert_eq!(initial.made[made_slot(3, 0)].load(Ordering::Relaxed), MADE_NONE);
        assert!(initial.shared_high.as_ref().unwrap().faces.lock().unwrap().ptr_eq(&Weak::new()));
        initial.made = Arc::default();
        initial.probe_faces = 0;
        let wrong_count = build(&initial, 1.0);
        assert!(matches!(&wrong_count,JobResult::Geometry{geom,..} if geom.first_high == 0));
        assert_eq!(
            triangles(wrong_count).unwrap(),
            high.iter().map(|f| f.indices.len() / 3).sum::<usize>()
        );
        initial.made = Arc::default();
        initial.probe_faces = high.len() as u8;
        let fallback = build(&initial, 3.0);
        assert!(matches!(&fallback,JobResult::Geometry{geom,..} if geom.first_high == 0));
        assert_eq!(
            triangles(fallback).unwrap(),
            high.iter().map(|f| f.indices.len() / 3).sum::<usize>()
        );
        assert_eq!(initial.made[made_slot(3, 0)].load(Ordering::Relaxed), MADE_UPLOADED);
        assert_eq!(initial.made[made_slot(3, 3)].load(Ordering::Relaxed), MADE_NONE);
        let shared = Arc::new(SharedHigh::default());
        level.shared_high = Some(shared.clone());
        level.kept_only = true;
        level.made[made_slot(3, 3)].store(MADE_NONE, Ordering::Relaxed);
        assert!(matches!(build(&level, 3.0), JobResult::GeometryNotKept { .. }));
        assert_eq!(level.made[made_slot(3, 3)].load(Ordering::Relaxed), MADE_NONE);
        assert_eq!(first, prepared(build(&level, 1.0)));
        assert_eq!(level.made[made_slot(3, 3)].load(Ordering::Relaxed), MADE_GENERATED);
        level.kept_only = false;
        assert_eq!(first, prepared(build(&level, 1.0)));
        assert!(shared.faces.lock().unwrap().ptr_eq(&Weak::new()));
        assert!(shared.worn_size.get().is_none());
        // A worn variant that was too expensive to keep can skip the
        // second decode too. A larger avatar still needs a finer level.
        let high = level_cache::High {
            bytes: 1 << 20,
            worn: Some(WornBounds::measure(&high)),
        };
        assert!(level_cache::save(
            None,
            &path,
            worn_fraction(size, 0.006 * size).unwrap(),
            None,
            Some(high)
        ));
        initial.made = Arc::default();
        let original = build(&initial, 1.0);
        assert!(matches!(&original, JobResult::Geometry{geom,..} if geom.first_high == 0));
        assert_eq!(initial.made[made_slot(3, 0)].load(Ordering::Relaxed), MADE_UPLOADED);
        assert_eq!(initial.made[made_slot(3, 3)].load(Ordering::Relaxed), MADE_SAME);
        level.kept_only = true;
        level.made[made_slot(3, 3)].store(MADE_NONE, Ordering::Relaxed);
        assert!(matches!(build(&level, 3.0), JobResult::GeometryNotKept { .. }));
        assert!(matches!(build(&level, 1.0), JobResult::GeometrySame { .. }));
        assert_eq!(level.made[made_slot(3, 3)].load(Ordering::Relaxed), MADE_SAME);
        assert!(shared.faces.lock().unwrap().ptr_eq(&Weak::new()));
        assert!(shared.worn_size.get().is_none());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn a_cached_decision_to_keep_the_high_level_needs_no_second_decode() {
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(false).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let bytes = MeshBytes::whole(Arc::new(asset));
        let id = Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("aurora-lod-decision-{id}"));
        std::fs::create_dir(&dir).expect("cache directory");
        let path = dir.join("test.lv33");
        let shared = Arc::new(SharedHigh::default());
        let mut level = Level {
            tangents: Arc::default(),
            shared_high: Some(shared.clone()),
            probe: 0,
            probe_faces: 0,
            passed_finer: false,
            lod: 3,
            alt: 3,
            max_error: Some(0.001),
            kept_only: true,
            worn_error: None,
            plain: false,
            made: Arc::default(),
            stored: Some(path.clone()),
            stored_other: None,
        };
        let build = |level: &Level, skin| build_mesh_lod(id, level, &bytes, &header, skin, &rig, &AtomicU8::new(0), None);
        level.made[made_slot(3, 0)].store(MADE_UPLOADED, Ordering::Relaxed);
        level.made[made_slot(3, 1)].store(MADE_GENERATED, Ordering::Relaxed);
        // The size matches even when the error does not.
        assert!(level_cache::save(None, &path, 0.002, None, None));
        assert!(matches!(build(&level, None), JobResult::GeometryNotKept { .. }));
        assert_eq!(level.made[made_slot(3, 3)].load(Ordering::Relaxed), MADE_NONE);
        assert!(level_cache::save(None, &path, 0.001, None, None));
        assert!(matches!(build(&level, None), JobResult::GeometrySame { .. }));
        assert_eq!(
            [1, 2, 3].map(|alt| level.made[made_slot(3, alt)].load(Ordering::Relaxed)),
            [MADE_GENERATED, MADE_SAME, MADE_SAME]
        );
        // Even a dropped source would have left a weak reference.
        assert!(shared.faces.lock().unwrap().ptr_eq(&Weak::new()));
        // The size as worn must be measured before accepting the decision.
        level.worn_error = Some(0.0005);
        assert!(matches!(build(&level, Some(Arc::default())), JobResult::GeometrySame { .. }));
        assert!(shared.worn_size.get().is_some());
        assert!(!shared.faces.lock().unwrap().ptr_eq(&Weak::new()));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    /// While the scene loads, a generated level asked for is neither
    /// downloaded for nor built; the level as uploaded is. Let go once
    /// calm, held back again when loading starts before its job does, let
    /// go for good after waiting long enough; its download and its job are
    /// not the scene loading.
    #[test]
    fn generated_levels_wait_while_the_scene_loads() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let (medium, high) = (header.lods[2].expect("medium"), header.lods[3].expect("high"));
        let mut s = mesh_streamer();
        s.repair = true;
        let at = Instant::now();
        let id = Uuid::from_u128(1);
        known_mesh(&mut s, id, &header);
        // its medium level was built as uploaded
        let e = s.entries.get_mut(&id).expect("entry");
        e.bytes = block_of(&asset, medium);
        e.made[made_slot(2, 0)].store(MADE_UPLOADED, Ordering::Relaxed);
        let generated = wanted_code(2, 1);

        // the scene loads: the generated one waits, nothing is asked for it
        s.set_hold(true, at);
        s.want_variant(id, 2, 1);
        assert!(s.held() == 1 && s.held_back(&id, 2, 1) && s.slow_variant(&id, 2, 1));
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.entries[&id].inflight.is_empty() && s.entries[&id].building.is_empty());
        assert!(!s.loading());
        // the level as uploaded does not wait, and its build is the scene
        // loading until its geometry is placed
        s.want_variant(id, 2, 0);
        assert!(!s.held_back(&id, 2, 0) && !s.slow_variant(&id, 2, 0));
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.entries[&id].building.contains_key(&wanted_code(2, 0)) && s.loading());
        s.on_geometry_done(&id, 2, 0, s.entries[&id].building[&wanted_code(2, 0)]);
        assert!(!s.loading() && s.held_back(&id, 2, 1));

        // calm: let go, and the high level's block is asked for, which is
        // not the scene loading
        s.set_hold(false, at);
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.held() == 0 && !s.held_back(&id, 2, 1));
        let (key, range) = s.entries[&id].inflight[0];
        let (start, len) = range.expect("a range");
        assert!(start <= high.0 && start + len >= high.0 + high.1, "{range:?} for {high:?}");
        assert!(!s.loading());

        // loading starts again before the block came: held back again; the
        // download ends and its bytes are kept
        s.set_hold(true, at);
        assert!(s.held_back(&id, 2, 1) && s.entries[&id].inflight.len() == 1);
        s.on_fetch(reply(key, &asset[start..start + len], start), &jobs);
        // (nor is the parse of what came for it the scene loading)
        assert!(!s.loading());
        take_part(&mut s, &jobs, &rx);
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.entries[&id].bytes.holds(high) && s.entries[&id].building.is_empty());

        // held long enough: let go although the scene loads, and its job,
        // not the scene loading either, is not held back again
        assert_eq!(s.release_held_since(at), 1);
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.entries[&id].building.contains_key(&generated) && s.held() == 0);
        assert!(!s.loading());
        s.set_hold(false, at);
        s.set_hold(true, at);
        assert!(!s.held_back(&id, 2, 1) && s.entries[&id].building.contains_key(&generated));
        s.on_geometry_done(&id, 2, 1, s.entries[&id].building[&wanted_code(2, 1)]);
        assert!(!s.loading());

        // no object draws the mesh any more: nothing of it stays held
        s.entries[&id].made[made_slot(2, 1)].store(MADE_NONE, Ordering::Relaxed);
        s.want_variant(id, 2, 1);
        assert!(s.held_back(&id, 2, 1));
        s.unwant(&id);
        assert!(!s.held_back(&id, 2, 1));
        s.set_hold(false, at);
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.held() == 0 && s.entries[&id].wanted_lods.is_empty());

        // the order before: nothing waits
        s.after_load = false;
        s.set_hold(true, at);
        s.want_variant(id, 2, 1);
        assert!(!s.held_back(&id, 2, 1) && s.entries[&id].wanted_lods.contains(&generated));
    }

    #[test]
    fn concurrent_high_variants_can_share_a_rigged_source() {
        let library = crate::scene::avatar::AvatarLibrary::load();
        let asset = rigged_asset(&library);
        let header = aurora_assets::parse_mesh_header(&asset).expect("rigged asset");
        let bytes = MeshBytes::whole(Arc::new(asset));
        let range = header.lods[3].expect("high");
        let high = bytes.block(range).expect("block");
        let skin = bytes.section(header.skin.expect("skin")).expect("block");
        let mut entry = MeshEntry {
            skin: Some(Arc::new(aurora_assets::decode_skin(skin).expect("skin"))),
            worn: true,
            ..Default::default()
        };
        let variants = [wanted_code(3, 1), wanted_code(3, 2)];
        assert!(SharedHigh::for_variants(&entry, &variants, 2).is_none());
        entry.made[made_slot(3, 0)].store(MADE_UPLOADED, Ordering::Relaxed);
        assert!(SharedHigh::for_variants(&entry, &variants, 1).is_none());
        assert!(SharedHigh::for_variants(&entry, &[variants[0], wanted_code(2, 1)], 2).is_none());
        let shared = SharedHigh::for_variants(&entry, &variants, 2).expect("two high variants");
        let first = shared.decode(&high).expect("first");
        let second = shared.decode(&high).expect("second");
        assert!(Arc::ptr_eq(&first, &second));
        assert!(first.iter().any(|f| !f.weights.is_empty() && f.joints.len() == f.weights.len()));
        assert_eq!(
            *first,
            aurora_assets::decode_mesh_lod(bytes.section(range).unwrap()).expect("independent decode")
        );
        entry.begin_build(variants[0]).expect("first build");
        assert!(SharedHigh::for_variants(&entry, &variants, 2).is_none());
    }

    #[test]
    fn high_variants_share_only_while_the_source_is_in_use() {
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let bytes = MeshBytes::whole(Arc::new(asset));
        let high = bytes.block(header.lods[3].expect("high")).expect("block");
        let shared = SharedHigh::default();
        let a = shared.decode(&high).expect("first band");
        let b = shared.decode(&high).expect("second band");
        assert!(Arc::ptr_eq(&a, &b));
        let weak = Arc::downgrade(&a);
        drop((a, b));
        assert!(weak.upgrade().is_none());
        assert!(shared.decode(&bytes.block((0, 0)).unwrap()).is_err());
    }

    #[test]
    fn skipping_a_finer_request_preserves_its_choice_even_after_a_negative_answer() {
        let id = Uuid::from_u128(62);
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let mut s = mesh_streamer();
        known_mesh(&mut s, id, &header);
        s.test_uploaded_level(id, 3);
        let e = s.entries.get_mut(&id).unwrap();
        e.bytes = MeshBytes::whole(Arc::new(asset));
        let [near, mid, far] = [1, 2, 3].map(|alt| wanted_code(3, alt));
        let users = |key| match key {
            GeomKey::Mesh { alt, .. } => [0, 8, 24, 28][usize::from(alt)],
            _ => unreachable!(),
        };
        e.held.extend([near, far]);
        // A missing band would become a new fallback after a rejection.
        assert_eq!(e.next_local(id, true, Some(&users)), Some(near));
        for decided in [MADE_GENERATED, MADE_SAME] {
            e.made[made_slot(3, 2)].store(decided, Ordering::Relaxed);
            assert_eq!(e.next_local(id, true, Some(&users)), Some(far));
        }
        e.made[made_slot(3, 2)].store(MADE_NONE, Ordering::Relaxed);
        e.held.insert(mid);
        assert_eq!(e.next_local(id, true, None), Some(near));
        assert_eq!(e.next_local(id, true, Some(&|_| 3)), Some(near));
        assert_eq!(e.next_local(id, true, Some(&users)), Some(far));
        e.held.remove(&far);
        e.early |= 1 << far;
        let level = e.level(&id, far, (&s.budgets, &s.worn_budgets), &s.tangents);
        e.held.remove(&mid);
        level.record_choice(false);
        assert_eq!([1, 2, 3].map(|alt| e.made(3, alt)), [MADE_NONE, MADE_NONE, MADE_SAME]);
        assert_eq!(s.variant_wanted(&id, 3, 2), 2);
        // No earlier request: ordinary inference still applies.
        let e = s.entries.get_mut(&id).unwrap();
        e.held.remove(&near);
        e.early |= 1 << mid;
        e.level(&id, mid, (&s.budgets, &s.worn_budgets), &s.tangents).record_choice(false);
        assert_eq!(s.variant_wanted(&id, 3, 3), 0);
    }

    #[test]
    fn only_a_requested_local_reduction_can_take_the_last_spare_slot() {
        use super::super::lod_hold::Pace;
        let (jobs, rx) = Jobs::with_parallelism(4);
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(false).expect("dense mesh");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let medium = header.lods[2].expect("medium");
        let id = Uuid::from_u128(65);
        let key = GeomKey::Mesh { id, lod: 2, alt: 1 };
        let mut s = mesh_streamer();
        s.repair = true;
        s.set_hold(true, Instant::now());
        known_mesh(&mut s, id, &header);
        s.test_uploaded_level(id, 2);
        s.test_uploaded_level(id, 3);
        s.want_variant(id, 2, 1);
        let e = s.entries.get_mut(&id).unwrap();
        assert_eq!(planned(2, 2, &header).0, Plan::Lighten);
        assert_eq!(e.lone_lighten(), None, "missing medium block");

        // For these two header sizes both inputs are held. The plan
        // itself excludes them, even though neither needs a download.
        let only_medium = block_of(&asset, medium);
        e.bytes = MeshBytes::whole(Arc::new(asset));
        for (size, plan) in [(1, Plan::Rebuild), (medium.1 / 4, Plan::Check)] {
            e.header.as_mut().unwrap().lods[2] = Some((medium.0, size));
            assert_eq!(planned(2, 2, e.header.as_ref().unwrap()).0, plan);
            assert!(e.holds_level(wanted_code(2, 1)));
            assert_eq!(e.lone_lighten(), None);
        }
        e.header = Some(header);
        e.bytes = only_medium;
        assert_eq!(e.lone_lighten(), Some(2));

        let pace = Some(Pace {
            calm: false,
            overdue: false,
            limit: None,
        });
        let users = |k| usize::from(k == key);
        assert_eq!(s.dispatch_local(&jobs, &rig, 1, pace), 0);
        assert_eq!(s.dispatch_by_demand(&jobs, &rig, 1, pace, Some(&|_| 0)), 0);
        assert!(s.cancel_queued_level(key));
        assert_eq!(s.held(), 0);
        assert_eq!(s.dispatch_by_demand(&jobs, &rig, 1, pace, Some(&users)), 0);
        s.want_variant(id, 2, 1);
        assert_eq!(s.dispatch_by_demand(&jobs, &rig, 0, pace, Some(&users)), 0);
        assert_eq!(s.dispatch_by_demand(&Jobs::single_worker().0, &rig, 1, pace, Some(&users)), 0);
        {
            // A job without a pending result still needs its worker.
            let (occupied, _) = Jobs::with_parallelism(4);
            let (_release, wait) = std::sync::mpsc::channel::<()>();
            occupied.run(move || {
                let _ = wait.recv();
            });
            assert_eq!(s.dispatch_by_demand(&occupied, &rig, 1, pace, Some(&users)), 0);
        }
        assert_eq!(s.dispatch_by_demand(&jobs, &rig, 1, pace, Some(&users)), 1);
        assert_eq!((s.held(), s.builds, s.first_builds, s.paced), (0, 1, 0, 1));
        assert!(s.held_back(&id, 2, 1));
        let JobResult::Geometry { key: built, geom, .. } = next_geometry(&rx) else {
            panic!("missing build")
        };
        assert_eq!(built, key);
        assert!(s.on_geometry_done(&id, 2, 1, geom.mesh_build));
        assert!(s.level_replaced(&id, 2));
        assert_eq!((s.builds, s.paced, s.requests), (0, 0, 0));
        assert!(s.todo.is_empty() && s.by_key.is_empty() && !s.held_back(&id, 2, 1));
    }

    #[test]
    fn follow_up_discards_finished_entries_near_either_end_with_bounded_moves() {
        let now = Instant::now();
        let n = 2 * MeshStreamer::MAX_HELD_SHIFT + 3;
        let mut held: VecDeque<_> = (0..n).map(|i| (Uuid::from_u128(i as u128), now)).collect();
        let middle = MeshStreamer::MAX_HELD_SHIFT + 1;
        let expected = held.clone();
        let mut other = middle;
        assert_eq!(MeshStreamer::skip_finished(&mut held, middle, &mut other), middle + 1);
        assert_eq!(held, expected);
        assert_eq!(other, middle);
        let mut rest = expected;
        for (i, next) in [(middle + 1, middle), (middle - 1, middle - 1), (middle - 1, middle - 1)] {
            rest.remove(i);
            assert_eq!(MeshStreamer::skip_finished(&mut held, i, &mut other), i);
            assert_eq!(held, rest);
            assert_eq!(other, next);
        }
    }

    #[test]
    fn follow_up_checks_the_frame_between_results_and_reports_each_build() {
        let wait = Duration::from_secs(10);
        let key = GeomKey::Mesh {
            id: Uuid::from_u128(65),
            lod: 3,
            alt: 1,
        };
        let (jobs, results) = Jobs::with_parallelism(4);
        let frame = Arc::new(());
        let window = FollowUp {
            frame: Arc::downgrade(&frame),
            until: Instant::now() + wait,
            limit: 3,
        };
        let (start, ready) = std::sync::mpsc::channel();
        let (running, entered) = std::sync::mpsc::channel();
        let first = Reduction {
            key,
            build: 1,
            task: Box::new(move || JobResult::GeometrySame { key, build: 1 }),
        };
        let second = Reduction {
            key,
            build: 2,
            task: Box::new(move || {
                running.send(()).unwrap();
                ready.recv_timeout(wait).expect("first result not delivered");
                panic!("reduction failed");
            }),
        };
        let third = Reduction {
            key,
            build: 3,
            task: Box::new(move || JobResult::GeometrySame { key, build: 3 }),
        };
        submit_reductions(&jobs, vec![first, second, third], window);
        entered.recv_timeout(wait).expect("second operation did not start");
        assert!(matches!(results.try_recv(), Ok(JobResult::GeometrySame { build: 1, .. })));
        drop(frame);
        start.send(()).expect("second reduction");
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::GeometryFailed { build: 2, .. })));
        assert!(matches!(
            results.recv_timeout(wait),
            Ok(JobResult::GeometryDeferred { build: 3, .. })
        ));
        assert!(results.try_recv().is_err());
    }

    #[test]
    fn follow_up_can_include_an_old_request_but_never_extends_a_backstop() {
        use super::super::lod_hold::Pace;
        let (jobs, rx) = Jobs::with_parallelism(4);
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let asset = Arc::new(asset);
        let mut s = mesh_streamer();
        let at = Instant::now();
        s.set_hold(true, at);
        let ids = [67, 68, 69].map(Uuid::from_u128);
        for id in ids {
            known_mesh(&mut s, id, &header);
            s.test_uploaded_level(id, 3);
            s.entries.get_mut(&id).unwrap().bytes = MeshBytes::whole(asset.clone());
            s.want_variant(id, 3, 1);
        }
        let pace = Some(Pace {
            calm: false,
            overdue: true,
            limit: Some(at + Duration::from_secs(31)),
        });
        let finish = |s: &mut MeshStreamer, expected| {
            let JobResult::Geometry { key, geom, .. } = next_geometry(&rx) else {
                panic!("missing geometry")
            };
            assert_eq!(
                key,
                GeomKey::Mesh {
                    id: expected,
                    lod: 3,
                    alt: 1
                }
            );
            assert!(s.on_geometry_done(&expected, 3, 1, geom.mesh_build));
        };
        assert_eq!(s.dispatch_levels(&jobs, &rig, 0, pace, None, None), 1);
        finish(&mut s, ids[0]);
        let frame = Arc::new(());
        let window = FollowUp {
            frame: Arc::downgrade(&frame),
            until: Instant::now() + Duration::from_secs(10),
            limit: 2,
        };
        assert_eq!(s.dispatch_levels(&jobs, &rig, 1, pace, None, Some(window)), 2);
        finish(&mut s, ids[1]);
        finish(&mut s, ids[2]);
        assert_eq!((s.held(), s.builds, s.first_builds, s.paced), (0, 0, 0, 0));
    }

    #[test]
    fn follow_up_must_yield_to_another_frame_a_deadline_or_an_arrival() {
        let wait = Duration::from_secs(10);
        let id = Uuid::from_u128(65);
        let key = GeomKey::Mesh { id, lod: 3, alt: 1 };
        for (in_frame, on_time, busy) in [(true, true, false), (false, true, false), (true, false, false), (true, true, true)] {
            let (jobs, results) = Jobs::with_parallelism(4);
            let (_release, wait_for_release) = std::sync::mpsc::channel::<()>();
            if busy {
                jobs.run(move || {
                    let _ = wait_for_release.recv();
                });
            }
            let frame = Arc::new(());
            let window = FollowUp {
                limit: 2,
                frame: Arc::downgrade(&frame),
                until: if on_time { Instant::now() + wait } else { Instant::now() },
            };
            if !in_frame {
                drop(frame);
            }
            let (sent, received) = std::sync::mpsc::channel();
            let tasks = [1, 2].map(|build| {
                let sent = sent.clone();
                Reduction {
                    key,
                    build,
                    task: Box::new(move || {
                        sent.send((build, std::thread::current().id())).unwrap();
                        JobResult::GeometrySame { key, build }
                    }),
                }
            });
            submit_reductions(&jobs, Vec::from(tasks), window);
            assert!(matches!(results.recv_timeout(wait), Ok(JobResult::GeometrySame { build: 1, .. })));
            let (first, worker) = received.recv_timeout(wait).unwrap();
            assert_eq!(first, 1);
            let second = results.recv_timeout(wait).expect("second result");
            if in_frame && on_time && !busy {
                assert!(matches!(second, JobResult::GeometrySame { build: 2, .. }));
                assert_eq!(received.recv_timeout(wait).unwrap(), (2, worker));
            } else {
                assert!(matches!(second, JobResult::GeometryDeferred { build: 2, .. }));
                assert!(received.try_recv().is_err());
            }
        }
    }

    #[test]
    fn follow_up_releases_its_ticket_and_only_retries_in_a_full_slot() {
        use super::super::lod_hold::Pace;
        let (jobs, rx) = Jobs::with_parallelism(4);
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let asset = Arc::new(asset);
        let mut s = mesh_streamer();
        s.set_hold(true, Instant::now());
        let [first, second, third] = [70, 71, 72].map(Uuid::from_u128);
        for id in [first, second, third] {
            known_mesh(&mut s, id, &header);
            s.test_uploaded_level(id, 3);
            s.entries.get_mut(&id).unwrap().bytes = MeshBytes::whole(asset.clone());
            s.want_variant(id, 3, 1);
        }
        let pace = Some(Pace {
            calm: false,
            overdue: false,
            limit: None,
        });
        let expired = || {
            Some(FollowUp {
                limit: 2,
                frame: Weak::new(),
                until: Instant::now(),
            })
        };
        let key = |id| GeomKey::Mesh { id, lod: 3, alt: 1 };
        let finish = |s: &mut MeshStreamer, id| {
            let JobResult::Geometry { key: actual, geom, .. } = next_geometry(&rx) else {
                panic!("missing build")
            };
            assert_eq!(actual, key(id));
            assert!(s.on_geometry_done(&id, 3, 1, geom.mesh_build));
        };
        assert_eq!(s.dispatch_levels(&jobs, &rig, 1, pace, None, expired()), 2);
        assert_eq!((s.held(), s.builds, s.first_builds, s.paced), (1, 2, 0, 2));
        finish(&mut s, first);
        let Ok(JobResult::GeometryDeferred { key: deferred, build }) = rx.recv_timeout(Duration::from_secs(10)) else {
            panic!("expired window")
        };
        assert_eq!(deferred, key(second));
        assert!(s.on_geometry_deferred(&second, 3, 1, build));
        assert!(!s.on_geometry_deferred(&second, 3, 1, build));
        s.want_variant(second, 3, 1);
        assert_eq!((s.held(), s.builds, s.paced), (2, 0, 0));
        assert_eq!(s.dispatch_levels(&jobs, &rig, 1, pace, None, expired()), 1);
        finish(&mut s, third);
        assert_eq!(s.dispatch_levels(&jobs, &rig, 1, pace, None, expired()), 1);
        assert!(!s.on_geometry_deferred(&second, 3, 1, build));
        finish(&mut s, second);
        assert_eq!((s.held(), s.builds, s.first_builds, s.paced), (0, 0, 0, 0));
    }

    #[test]
    fn one_slot_serves_current_demand_and_preserves_the_original_wait_and_ticket() {
        use super::super::lod_hold::Pace;
        let (jobs, rx) = Jobs::with_parallelism(4);
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(63);
        s.set_hold(true, Instant::now());
        known_mesh(&mut s, id, &header);
        s.test_uploaded_level(id, 3);
        s.entries.get_mut(&id).unwrap().bytes = MeshBytes::whole(Arc::new(asset));
        for alt in 1..=3 {
            s.want_variant(id, 3, alt);
        }
        let since = s.held_since().expect("held");
        let band = |alt| GeomKey::Mesh { id, lod: 3, alt };
        let users = |key| if key == band(3) { 28 } else { 8 };
        let pace = Some(Pace {
            calm: false,
            overdue: false,
            limit: None,
        });
        s.set_hold(true, since + std::time::Duration::from_secs(1));
        assert_eq!(s.dispatch_by_demand(&jobs, &rig, 1, pace, Some(&users)), 1);
        assert_eq!((s.builds, s.first_builds, s.paced), (1, 0, 1));
        assert_eq!(s.dispatch_by_demand(&jobs, &rig, 1, pace, Some(&users)), 0);
        let JobResult::Geometry { key, geom, .. } = next_geometry(&rx) else {
            panic!("missing build")
        };
        assert_eq!(key, band(3));
        assert!(s.on_geometry_done(&id, 3, 3, geom.mesh_build));
        assert_eq!((s.builds, s.first_builds, s.paced), (0, 0, 0));
        s.set_hold(true, since + std::time::Duration::from_secs(2));
        assert_eq!(s.held_since(), Some(since));
        assert!(s.cancel_queued_level(band(2)));
        s.want_variant(id, 3, 2);
        assert_eq!(s.held_since(), Some(since));
        // Once the wait expires, even a new surge of demand cannot pass the near band.
        let users = |key| usize::from(key == band(2));
        let expired = Some(Pace {
            calm: false,
            overdue: true,
            limit: Some(since),
        });
        assert_eq!(s.dispatch_by_demand(&jobs, &rig, 1, expired, Some(&users)), 1);
        let JobResult::Geometry { key, geom, .. } = next_geometry(&rx) else {
            panic!("missing build")
        };
        assert_eq!(key, band(1));
        s.gpu_reset();
        let ticket = s.test_build(id, 3, 1);
        assert!(!s.on_geometry_done(&id, 3, 1, geom.mesh_build));
        assert!(s.on_geometry_done(&id, 3, 1, ticket));
        assert!(s.cancel_queued_level(band(2)));
        assert_eq!((s.held(), s.builds, s.paced), (0, 0, 0));
    }

    #[test]
    fn one_spare_slot_builds_a_worn_high_version_during_an_unrelated_fetch() {
        use super::super::lod_hold::Pace;
        let (jobs, rx) = Jobs::new();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let asset = Arc::new(asset);
        let mut s = mesh_streamer();
        let now = Instant::now();
        s.set_hold(true, now);
        let [one, two, three, fetching] = [41, 42, 43, 44].map(Uuid::from_u128);
        s.by_key.insert(0, fetching);
        for id in [one, two, three] {
            known_mesh(&mut s, id, &header);
            let e = s.entries.get_mut(&id).unwrap();
            e.bytes = MeshBytes::whole(asset.clone());
            e.skin = Some(Arc::new(SkinInfo::default()));
            e.worn = true;
            s.test_uploaded_level(id, 3);
            s.want_variant(id, 3, 1);
        }
        let pace = Some(Pace {
            calm: false,
            overdue: false,
            limit: None,
        });
        assert_eq!(s.dispatch_local(&jobs, &rig, 0, pace), 0);
        assert_eq!(s.local_cursor, 0);
        assert_eq!(s.dispatch_local(&jobs, &rig, 1, pace), 1);
        assert_eq!(s.dispatch_local(&jobs, &rig, 1, pace), 0);
        assert_eq!(s.held(), 2);
        assert!(s.held_back(&one, 3, 1) && s.held_back(&two, 3, 1));
        assert_eq!(s.requests, 0);
        assert!(s.todo.is_empty());
        let level = next_geometry(&rx);
        let JobResult::Geometry { ref geom, key, .. } = level else {
            panic!("missing build")
        };
        assert_eq!(key, GeomKey::Mesh { id: one, lod: 3, alt: 1 });
        assert!(s.on_geometry_done(&one, 3, 1, geom.mesh_build));
        let expected = triangles(level);
        assert!(expected.is_some_and(|n| n > 40));
        // Without any room a single level still goes, one job after the
        // other: once it waited long enough, or once the scene is calm.
        for (calm, limit, go) in [(false, None, 0), (false, Some(now), 1), (true, None, 1)] {
            let pace = |overdue| Some(Pace { calm, overdue, limit });
            let held = s.held();
            assert_eq!(s.dispatch_local(&jobs, &rig, 0, pace(false)), 0);
            assert_eq!(s.dispatch_local(&jobs, &rig, 0, pace(true)), go, "calm: {calm}");
            assert_eq!(s.dispatch_local(&jobs, &rig, 0, pace(true)), 0, "one at a time");
            assert_eq!(s.held(), held - go);
            if go == 0 {
                continue;
            }
            let level = next_geometry(&rx);
            let JobResult::Geometry { ref geom, key, .. } = level else {
                panic!("missing build")
            };
            let GeomKey::Mesh { id, .. } = key else { panic!("not a mesh") };
            assert!(s.on_geometry_done(&id, 3, 1, geom.mesh_build));
            assert_eq!(triangles(level), expected);
        }
        assert_eq!(s.held(), 0);
    }

    /// Without room a single level starts now and then: the one that waited
    /// the longest among those that can start, wherever the scan for the
    /// other levels stands.
    #[test]
    fn without_room_the_oldest_request_that_can_start_goes_first() {
        use super::super::lod_hold::Pace;
        let (jobs, rx) = Jobs::new();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let asset = Arc::new(asset);
        let mut s = mesh_streamer();
        s.set_hold(true, Instant::now());
        let ids: Vec<_> = (100..120).map(Uuid::from_u128).collect();
        for (i, &id) in ids.iter().enumerate() {
            known_mesh(&mut s, id, &header);
            let e = s.entries.get_mut(&id).expect("entry");
            e.bytes = MeshBytes::whole(asset.clone());
            // (the first 17 wait for another level)
            if i < 17 {
                e.wanted_lods.insert(0);
            }
            s.test_uploaded_level(id, 3);
            s.want_variant(id, 3, 1);
        }
        let pace = |overdue| {
            Some(Pace {
                calm: true,
                overdue,
                limit: None,
            })
        };
        let next = |s: &mut MeshStreamer| {
            // the scan goes on meanwhile
            assert_eq!(s.dispatch_local(&jobs, &rig, 0, pace(false)), 0);
            let frames = (1..=3)
                .find(|_| s.dispatch_local(&jobs, &rig, 0, pace(true)) == 1)
                .expect("one starts");
            let level = next_geometry(&rx);
            let JobResult::Geometry { ref geom, key, .. } = level else {
                panic!("missing build")
            };
            let GeomKey::Mesh { id, .. } = key else { panic!("not a mesh") };
            assert!(s.on_geometry_done(&id, 3, 1, geom.mesh_build));
            (id, frames)
        };
        assert_eq!(s.dispatch_local(&jobs, &rig, 0, pace(false)), 0);
        assert_eq!(s.local_cursor, 16);
        // (16 entries at each frame, the walk goes on at the next one)
        assert_eq!(next(&mut s), (ids[17], 2));
        s.entries.get_mut(&ids[0]).expect("entry").wanted_lods.clear();
        assert_eq!(next(&mut s), (ids[0], 1));
        assert_eq!(next(&mut s), (ids[18], 2));
        assert_eq!(next(&mut s), (ids[19], 2));
        for id in &ids[1..17] {
            s.entries.get_mut(id).expect("entry").wanted_lods.clear();
        }
        assert_eq!(next(&mut s), (ids[1], 1));
    }

    /// The repairs that keep a single worker busy do not hold the lighter
    /// versions back for as long as they last: one of these still starts at
    /// its time, and the next one only once it is done.
    #[test]
    fn a_lighter_version_does_not_wait_for_every_repair() {
        use super::super::lod_hold::Pace;
        let (jobs, rx) = Jobs::new();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let asset = Arc::new(asset);
        let mut s = mesh_streamer();
        s.set_hold(true, Instant::now());
        let ids = [1, 2].map(Uuid::from_u128);
        for id in ids {
            known_mesh(&mut s, id, &header);
            s.entries.get_mut(&id).expect("entry").bytes = MeshBytes::whole(asset.clone());
            s.test_uploaded_level(id, 3);
            s.want_variant(id, 3, 1);
        }
        let pace = Some(Pace {
            calm: true,
            overdue: true,
            limit: None,
        });
        // (repairs under way, never done in this test)
        s.builds += 5;
        for id in ids {
            assert_eq!(s.dispatch_local(&jobs, &rig, 0, pace), 1);
            assert_eq!((s.paced, s.dispatch_local(&jobs, &rig, 0, pace)), (1, 0), "one at a time");
            let JobResult::Geometry { geom, key, .. } = next_geometry(&rx) else {
                panic!("missing build")
            };
            assert!(matches!(key, GeomKey::Mesh { id: built, .. } if built == id));
            assert!(s.on_geometry_done(&id, 3, 1, geom.mesh_build));
            assert_eq!((s.paced, s.builds), (0, 5));
        }
        // one whose mesh goes, or whose device is lost, is not waited for
        for reset in [false, true] {
            let e = s.entries.get_mut(&ids[0]).expect("entry");
            e.begin_build(7).expect("build");
            (e.generating, e.early) = (1 << 7, 1 << 7);
            (s.paced, s.builds) = (1, 1);
            if reset {
                s.gpu_reset();
            } else {
                let e = s.entries.remove(&ids[0]).expect("entry");
                s.forget_builds(&e);
                s.entries.insert(ids[0], e);
                s.entries.get_mut(&ids[0]).expect("entry").building.clear();
            }
            assert_eq!((s.paced, s.builds), (0, 0));
        }
    }

    /// While the scene loads, the requests that waited long enough are at
    /// the front: one that cannot start does not send the search through
    /// all the young ones, and one withdrawn does not make it skip another.
    #[test]
    fn without_room_the_search_stays_among_the_requests_that_waited_long_enough() {
        use super::super::lod_hold::Pace;
        let (jobs, rx) = Jobs::new();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let asset = Arc::new(asset);
        let mut s = mesh_streamer();
        let first = Instant::now();
        let at = |i: usize| first + Duration::from_secs(i as u64);
        let ids: Vec<_> = (200..260).map(Uuid::from_u128).collect();
        for (i, &id) in ids.iter().enumerate() {
            s.set_hold(true, at(i));
            known_mesh(&mut s, id, &header);
            let e = s.entries.get_mut(&id).expect("entry");
            e.bytes = MeshBytes::whole(asset.clone());
            // (the first 17 wait for another level)
            if i < 17 {
                e.wanted_lods.insert(0);
            }
            s.test_uploaded_level(id, 3);
            s.want_variant(id, 3, 1);
        }
        let start = |s: &mut MeshStreamer, limit: usize| {
            let pace = Some(Pace {
                calm: false,
                overdue: true,
                limit: Some(at(limit)),
            });
            (s.dispatch_local(&jobs, &rig, 0, pace) == 1).then(|| {
                let level = next_geometry(&rx);
                let JobResult::Geometry { ref geom, key, .. } = level else {
                    panic!("missing build")
                };
                let GeomKey::Mesh { id, .. } = key else { panic!("not a mesh") };
                assert!(s.on_geometry_done(&id, 3, 1, geom.mesh_build));
                id
            })
        };
        // the oldest cannot start, the others are too young
        for _ in 0..5 {
            assert_eq!(start(&mut s, 0), None);
            assert_eq!(s.oldest_cursor, 0);
        }
        s.entries.get_mut(&ids[1]).expect("entry").wanted_lods.clear();
        assert_eq!(start(&mut s, 1), Some(ids[1]));
        // the search has passed the first 16 when the oldest is withdrawn
        assert_eq!(start(&mut s, 18), None);
        assert_eq!(s.oldest_cursor, 16);
        assert!(s.cancel_queued_level(GeomKey::Mesh {
            id: ids[0],
            lod: 3,
            alt: 1
        }));
        assert_eq!(s.oldest_cursor, 15);
        assert_eq!(start(&mut s, 18), Some(ids[17]));
    }

    #[test]
    fn paced_high_versions_keep_a_lower_repair_and_a_missing_source_in_normal_admission() {
        use super::super::lod_hold::Pace;
        let (jobs, _rx) = Jobs::new();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let [held, missing] = [51, 52].map(Uuid::from_u128);
        let mut s = mesh_streamer();
        s.set_hold(true, Instant::now());
        for id in [held, missing] {
            known_mesh(&mut s, id, &header);
            s.test_uploaded_level(id, 3);
            s.want_variant(id, 3, 1);
        }
        s.entries.get_mut(&held).unwrap().bytes = MeshBytes::whole(Arc::new(asset));
        s.test_uploaded_level(held, 2);
        s.want_variant(held, 2, 1);
        let pace = Some(Pace {
            calm: true,
            overdue: false,
            limit: None,
        });
        assert_eq!(s.dispatch_local(&jobs, &rig, 0, pace), 0);
        assert!(s.held_back(&held, 3, 1));
        assert!(!s.held_back(&held, 2, 1));
        assert!(s.entries[&held].wanted_lods.contains(&wanted_code(2, 1)));
        assert!(s.entries[&missing].wanted_lods.contains(&wanted_code(3, 1)));
        assert_eq!(s.todo, [held, missing]);
        assert!(s.cancel_queued_level(GeomKey::Mesh { id: held, lod: 3, alt: 1 }));
        assert_eq!(s.held(), 0);
    }

    #[test]
    fn local_work_resumes_past_skinned_meshes_and_preserves_release_order() {
        let (jobs, rx) = Jobs::new();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let asset = Arc::new(asset);
        let mut s = mesh_streamer();
        s.repair = true;
        let at = Instant::now();
        let ids = [1, 2, 3, 4, 5, 6].map(Uuid::from_u128);
        for (i, id) in ids.into_iter().enumerate() {
            s.set_hold(true, at + Duration::from_millis(i as u64));
            known_mesh(&mut s, id, &header);
            let e = s.entries.get_mut(&id).unwrap();
            e.bytes = MeshBytes::whole(asset.clone());
            e.made[made_slot(2, 0)].store(MADE_UPLOADED, Ordering::Relaxed);
            s.want_variant(id, 2, 1);
            if i < 4 {
                s.entries.get_mut(&id).unwrap().skin = Some(Arc::new(SkinInfo::default()));
            }
        }
        let order = s.held.clone();
        assert_eq!(s.build_held_local(&jobs, &rig, 1), 0, "only four checks per batch");
        assert_eq!(s.held, order);
        assert_eq!(s.build_held_local(&jobs, &rig, 0), 0);
        assert_eq!(s.build_held_local(&jobs, &rig, 1), 1, "resume at the fifth mesh");
        assert_eq!(s.entries[&ids[4]].building.len(), 1);
        assert!(s.entries[&ids[5]].building.is_empty());
        assert_eq!(s.held_since(), Some(at));
        assert_eq!(s.release_held_since(at), 1);
        assert_eq!(s.build_held_local(&jobs, &rig, 1), 1, "the front moved");
        assert_eq!(s.entries[&ids[5]].building.len(), 1);
        assert_eq!(s.release_held(), 3);
        assert_eq!(s.todo, ids[..4]);
        assert_eq!(s.requests, 0);
        for _ in 0..2 {
            assert!(triangles(next_geometry(&rx)).is_some_and(|n| n > 40));
        }
    }

    #[test]
    fn local_work_wraps_past_a_cancelled_wait_and_resets_after_release() {
        let (jobs, rx) = Jobs::new();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let mut s = mesh_streamer();
        s.repair = true;
        let at = Instant::now();
        s.set_hold(true, at);
        let ids = [1, 2, 3, 4, 5].map(Uuid::from_u128);
        for id in ids {
            known_mesh(&mut s, id, &header);
            s.entries[&id].made[made_slot(2, 0)].store(MADE_UPLOADED, Ordering::Relaxed);
            s.want_variant(id, 2, 1);
        }
        assert_eq!(s.build_held_local(&jobs, &rig, 1), 0);
        // The last wait was cancelled. A block for the oldest mesh
        // arrived in the meantime, so the scan has to wrap around.
        s.unwant(&ids[4]);
        s.entries.get_mut(&ids[0]).unwrap().bytes = MeshBytes::whole(Arc::new(asset));
        assert_eq!(s.build_held_local(&jobs, &rig, 1), 1);
        assert!(triangles(next_geometry(&rx)).is_some_and(|n| n > 40));
        assert_eq!(s.build_held_local(&jobs, &rig, 1), 0);
        assert_eq!(s.release_held(), 3);
        assert_eq!(s.todo, ids[1..4]);
        assert_eq!(s.local_cursor, 0);
        assert_eq!(s.requests, 0);
    }

    #[test]
    fn local_work_counts_levels_and_never_asks_for_missing_blocks() {
        let (jobs, rx) = Jobs::single_worker();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let mut s = mesh_streamer();
        s.repair = true;
        let at = Instant::now();
        s.set_hold(true, at);
        let (missing, ready) = (Uuid::from_u128(1), Uuid::from_u128(2));
        for id in [missing, ready] {
            known_mesh(&mut s, id, &header);
            s.entries[&id].made[made_slot(2, 0)].store(MADE_UPLOADED, Ordering::Relaxed);
            s.want_variant(id, 2, 1);
        }
        s.entries.get_mut(&missing).unwrap().bytes = block_of(&asset, header.lods[2].expect("medium"));
        let e = s.entries.get_mut(&ready).unwrap();
        e.bytes = MeshBytes::whole(Arc::new(asset));
        e.made[made_slot(3, 0)].store(MADE_UPLOADED, Ordering::Relaxed);
        s.want_variant(ready, 3, 1);
        assert_eq!(s.build_held_local(&jobs, &rig, 0), 0);
        s.entries.get_mut(&ready).unwrap().retry_at = Some(at + Duration::from_secs(10));
        assert_eq!(s.build_held_local(&jobs, &rig, 4), 0);
        let e = s.entries.get_mut(&ready).unwrap();
        e.retry_at = None;
        e.skin = Some(Arc::new(SkinInfo::default()));
        assert_eq!(s.build_held_local(&jobs, &rig, 4), 0, "a skin can recruit helpers");
        s.entries.get_mut(&ready).unwrap().skin = None;
        // Backoff on another mesh must not block a local job. Its
        // pending retry stays in place, without any extra requests.
        let retry = Uuid::from_u128(3);
        known_mesh(&mut s, retry, &header);
        let e = s.entries.get_mut(&retry).unwrap();
        e.retry_at = Some(at + Duration::from_secs(10));
        MeshStreamer::attend(&mut s.todo, retry, e);
        assert_eq!(s.build_held_local(&jobs, &rig, 1), 1);
        assert_eq!(s.entries[&ready].building.len(), 1);
        assert_eq!(s.entries[&ready].held_since, Some(at));
        assert_eq!(s.entries[&ready].held.len(), 1);
        // Objects changing level while these jobs run still get the
        // uploaded geometry, including while its replacement awaits upload.
        assert!(s.held_back(&ready, 2, 1) && s.held_back(&ready, 3, 1));
        assert_eq!(s.todo, [retry]);
        assert!(s.by_key.is_empty() && !s.loading());
        assert_eq!(s.held_since(), Some(at));
        assert!(s.held_back(&missing, 2, 1));
        assert_eq!(s.build_held_local(&jobs, &rig, 4), 0);
        assert_eq!(s.requests, 0);
        let level = next_geometry(&rx);
        let JobResult::Geometry { ref geom, key, .. } = level else {
            panic!("missing build")
        };
        assert_eq!(key, GeomKey::Mesh { id: ready, lod: 2, alt: 1 });
        assert!(s.on_geometry_done(&ready, 2, 1, geom.mesh_build));
        assert!(triangles(level).is_some_and(|n| n > 40));
        assert!(!s.held_back(&ready, 2, 1) && s.held_back(&ready, 3, 1));
        assert_eq!(s.build_held_local(&jobs, &rig, 1), 1);
        assert_eq!(s.entries[&ready].held_since, None);
        let level = next_geometry(&rx);
        assert!(matches!(level, JobResult::Geometry { key: GeomKey::Mesh { id, lod: 3, alt: 1 }, .. } if id == ready));
        assert!(triangles(level).is_some_and(|n| n > 40));
        assert!(s.held_back(&ready, 3, 1));
        s.gpu_reset();
        assert!(!s.held_back(&ready, 3, 1));
        assert_eq!(s.release_held_since(at), 1);
        assert_eq!(s.todo, [retry, missing]);
    }

    /// A mesh arriving is the scene loading at each of its steps: the disk
    /// cache read, the downloads, the parses, the first build. A mesh that
    /// cannot be asked for yet, or failed and waits for its retry, is not.
    #[test]
    fn a_mesh_arriving_is_the_scene_loading() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        // (its low level comes with the start of the asset)
        assert!(header.lods[1].is_some_and(|(start, len)| start + len <= 8 << 10));
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        assert!(!s.loading());
        s.want(id, 1);
        // the disk cache read
        s.update(&jobs, &fetcher, None, &rig);
        assert!(s.loading());
        s.on_cache(id, 0, None);
        // not in the cache, and no capability yet: nothing can come
        s.update(&jobs, &fetcher, None, &rig);
        assert!(s.by_key.is_empty() && !s.loading());
        // its header downloads, then is parsed
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.by_key.len() == 1 && s.loading());
        let key = s.entries[&id].inflight[0].0;
        s.on_fetch(reply(key, &asset[..8 << 10], 0), &jobs);
        assert!(s.by_key.is_empty() && s.loading());
        take_part(&mut s, &jobs, &rx);
        // the low level came with the header: built, and placed
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.entries[&id].building.contains_key(&1) && s.loading());
        s.on_geometry_done(&id, 1, 0, s.entries[&id].building[&wanted_code(1, 0)]);
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(!s.loading());

        // a failed mesh waits for its retry time: not loading meanwhile
        let failing = Uuid::from_u128(2);
        s.want(failing, 1);
        s.update(&jobs, &fetcher, CAP, &rig);
        s.on_cache(failing, 0, None);
        s.fail(failing, Duration::from_secs(60), false);
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(!s.loading());
        // a lost GPU device forgets the builds under way
        s.want(id, 1);
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.loading());
        s.gpu_reset();
        assert!(!s.loading());
    }

    /// Each variant of each level has a slot of its own, and its budget.
    #[test]
    fn every_variant_has_its_slot_and_budget() {
        let mut slots = std::collections::HashSet::new();
        for lod in 0..4u8 {
            for alt in 0..=if lod == 3 { HIGH_BANDS } else { 1 } {
                assert!(slots.insert(made_slot(lod, alt)), "{lod} {alt}");
                assert!(made_slot(lod, alt) < MADE_SLOTS);
                assert_eq!(wanted_code(lod, alt) & 3, lod);
                assert_eq!(wanted_code(lod, alt) >> 2, alt);
                assert!(budget_slot(lod, alt) < BUDGETS);
            }
        }
        assert_eq!(slots.len(), MADE_SLOTS);
        assert_eq!(budget_slot(1, 1), 1);
        assert_eq!(
            (budget_slot(3, 0), budget_slot(3, 1), budget_slot(3, HIGH_BANDS)),
            (3, 3, BUDGETS - 1)
        );
    }

    /// What the job draws for a poor level: a collapsed one takes the shape
    /// of the high level back, a heavy one loses most of its triangles. The
    /// high level, dense here, has a lighter version within its finer error.
    #[test]
    fn a_poor_level_is_drawn_from_generated_faces() {
        let count = |faces: &[MeshFace]| faces.iter().map(|f| f.indices.len() / 3).sum::<usize>();
        let id = Uuid::from_u128(5);
        for (collapsed, lod, max_error) in [(true, 2u8, 0.002), (true, 0, 0.02), (false, 2, 0.002), (false, 0, 0.02)] {
            let (asset, _) = crate::demo::lod_repair::asset(collapsed).expect("asset");
            let header = aurora_assets::parse_mesh_header(&asset).expect("header");
            let bytes = MeshBytes::whole(Arc::new(asset));
            let level =
                |lod: usize| aurora_assets::decode_mesh_lod(bytes.section(header.lods[lod].expect("level")).expect("held")).expect("faces");
            let (uploaded, high) = (level(usize::from(lod)), count(&level(3)));
            let (drawn, generated) = repaired(
                id,
                lod,
                usize::from(lod),
                &bytes,
                &header,
                uploaded.clone(),
                max_error,
                (false, false),
            );
            let expected = if collapsed { level(3) } else { uploaded.clone() };
            assert_eq!(generated.as_ref().map(|origin| origin.faces.as_ref()), Some(expected.as_slice()));
            assert_eq!(drawn.len(), 2, "both materials keep their face");
            let (before, after) = (count(&uploaded), count(&drawn));
            if collapsed {
                assert_eq!(before, 8);
                assert!(after > 40 && after <= high >> (3 - lod), "level {lod}: {after} of {high}");
            } else {
                assert_eq!(before, high);
                assert!(after * 2 < before && after > 40, "level {lod}: {after} of {before}");
            }
            // the high level: lightened from its own triangles, less than
            // a level drawn smaller
            let (top, generated) = repaired(id, 3, 3, &bytes, &header, level(3), 0.0005, (false, false));
            assert_eq!(generated.as_ref().map(|origin| origin.faces.as_ref()), Some(level(3).as_slice()));
            assert_eq!(top.len(), 2, "both materials keep their face");
            assert!(count(&top) * 2 < high && count(&top) > after, "{} of {high}, {after}", count(&top));
        }
    }

    #[test]
    fn linking_triangle_estimates_use_header_sizes_before_skin_arrives() {
        let mut streamer = MeshStreamer::new(PathBuf::new());
        let id = Uuid::from_u128(2706);
        assert_eq!(streamer.estimated_max_triangles(&id), 0.0);
        let header = MeshHeader {
            header_size: 100,
            lods: [None, Some((100, 400)), Some((500, 1984)), Some((2484, 1184))],
            skin: Some((3668, 100)),
            physics_convex: None,
            physics_mesh: None,
            version: 1,
            creator: uuid::Uuid::nil(),
        };
        streamer.entries.insert(
            id,
            MeshEntry {
                header: Some(header),
                ..Default::default()
            },
        );
        assert!(streamer.meta(&id).is_none(), "skin is not loaded");
        assert_eq!(
            streamer.estimated_max_triangles(&id),
            100.0,
            "largest LOD, minus 384 metadata bytes, at 16 bytes per triangle"
        );
    }

    #[test]
    fn selection_sees_the_finest_face_count_with_the_bytes_including_empty_te_slots() {
        use aurora_llsd::{Llsd, llsd_map};
        use std::io::Write;
        let zip = |raw: &[u8]| {
            let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            zlib.write_all(raw).unwrap();
            zlib.finish().unwrap()
        };
        let section = |n| zip(&aurora_llsd::to_binary(&Llsd::Array(vec![llsd_map! { "NoGeometry" => true }; n])));
        let (low, high) = (section(2), section(5));
        let header_bytes = aurora_llsd::to_binary(&llsd_map! {
            "lowest_lod" => llsd_map! { "offset" => 0, "size" => low.len() as i32 },
            "high_lod" => llsd_map! { "offset" => low.len() as i32, "size" => high.len() as i32 },
        });
        let header = aurora_assets::parse_mesh_header(&header_bytes).unwrap();
        let whole = Arc::new([header_bytes.as_slice(), &low, &high].concat());
        let partial = |start, data| {
            let mut bytes = MeshBytes::default();
            bytes.add(start, Arc::new(data));
            bytes
        };
        let id = Uuid::from_u128(52);
        let mut meshes = mesh_streamer();
        meshes.want(id, 3);
        assert_eq!(meshes.face_count(&id), None);
        let coarse = partial(0, [header_bytes.as_slice(), &low].concat());
        assert!(meshes.keep(id, arrival(coarse.clone(), None, false), true));
        assert_eq!(meshes.face_count(&id), Some(2));
        let fine = partial(header_bytes.len() + low.len(), high);
        assert!(meshes.keep(id, arrival(fine, Some(header.clone()), false), true));
        assert!(meshes.keep(id, arrival(coarse, None, false), true));
        assert_eq!(meshes.face_count(&id), Some(5));

        // A complete disk-cache hit exposes the same count in the same frame.
        let cached = Uuid::from_u128(53);
        meshes.want(cached, 3);
        assert!(meshes.keep(cached, arrival(MeshBytes::whole(whole.clone()), None, false), false));
        assert_eq!(meshes.face_count(&cached), Some(5));

        // An unreadable body can have a plausible prefix. Its geometry job
        // revokes that count, including through LOD fallback (1 -> 0).
        let mut bad = vec![b'[', 0, 0, 0, 3];
        bad.extend([b'!'; 100]);
        let bad = zip(&bad);
        let mut bad_header = header.clone();
        bad_header.lods = [Some((0, bad.len())), None, None, None];
        meshes.insert_local(id, Arc::new(bad), bad_header, None);
        assert_eq!(meshes.face_count(&id), Some(3));
        let e = &meshes.entries[&id];
        let bytes = e.bytes.clone();
        let invalid = e.invalid_lods.clone();
        let bad_header = e.header.clone().unwrap();
        // level 1 as uploaded
        let level = Level {
            tangents: Arc::default(),
            shared_high: None,
            probe: 0,
            probe_faces: 0,
            passed_finer: false,
            lod: 1,
            alt: 0,
            max_error: None,
            kept_only: false,
            worn_error: None,
            plain: true,
            made: Arc::default(),
            stored: None,
            stored_other: None,
        };
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        assert!(matches!(
            build_mesh_lod(id, &level, &bytes, &bad_header, None, &rig, &invalid, None),
            JobResult::GeometryFailed { .. }
        ));
        assert_eq!(meshes.face_count(&id), None);
        meshes.insert_local(id, whole, header, None);
        let _ = build_mesh_lod(id, &level, &bytes, &bad_header, None, &rig, &invalid, None);
        assert_eq!(
            meshes.face_count(&id),
            Some(5),
            "an earlier local revision cannot invalidate its replacement"
        );
    }

    #[test]
    fn shutdown_saves_an_incomplete_prefix_before_its_deadline() {
        let dir = std::env::temp_dir().join(format!("aurora-prefix-exit-{}", Uuid::new_v4()));
        let mut s = MeshStreamer::new(dir.clone());
        let (jobs, _rx) = Jobs::single_worker();
        let (asset, _) = crate::demo::lod_repair::asset(false).unwrap();
        let head = (0, aurora_assets::parse_mesh_header(&asset).unwrap().header_size);
        let id = Uuid::new_v4();
        s.want(id, 0);
        s.on_part(id, arrival(block_of(&asset, head), None, false), &jobs);
        assert_eq!(s.pending_saves.len(), 1);
        assert!(jobs.finish_with_mesh_saves(Duration::from_secs(30), || s.submit_exit_saves(&jobs)));
        assert!(s.pending_saves.is_empty() && s.raw_saves.is_empty());
        let file = crate::cache::read(cache_path(&dir, &id).unwrap()).unwrap();
        assert!(MeshBytes::decode(file).unwrap().holds(head));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_prefix_waits_only_for_the_first_usable_block_or_its_deadline() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-prefix-{}", Uuid::new_v4()));
        let mut s = MeshStreamer::new(dir.clone());
        let (jobs, _rx) = Jobs::new();
        let (asset, _) = crate::demo::lod_repair::asset(false).unwrap();
        let header = aurora_assets::parse_mesh_header(&asset).unwrap();
        let block = header.lods[0].unwrap();
        let head = (0, header.header_size);
        let ids = [Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3)];
        for id in ids {
            s.want(id, 0);
            s.on_part(id, arrival(block_of(&asset, head), None, false), &jobs);
            assert!(s.entries[&id].save_after.is_some());
            assert!(s.entries[&id].bytes.holds(head));
        }
        let first = s.pending_saves.front().unwrap().1;
        s.save_due(&jobs, first - Duration::from_millis(1));
        assert_eq!(s.pending_saves.len(), 3);
        s.on_part(ids[0], arrival(block_of(&asset, block), Some(header.clone()), false), &jobs);
        assert!(s.entries[&ids[0]].save_after.is_none());
        assert!(s.entries[&ids[0]].buildable());
        s.unwant(&ids[1]);
        s.insert_local(ids[2], Arc::new(asset), header, None);
        s.save_due(&jobs, s.pending_saves.back().unwrap().1);
        assert!(s.pending_saves.is_empty());
        assert!(jobs.finish_for_exit(Duration::from_secs(30)));
        let read = |id| crate::cache::read(cache_path(&dir, &id).unwrap()).ok().and_then(MeshBytes::decode);
        let complete = read(ids[0]).unwrap();
        assert!(complete.holds(head) && complete.holds(block));
        let partial = read(ids[1]).unwrap();
        assert!(partial.holds(head) && !partial.holds(block));
        assert!(read(ids[2]).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_download_awaiting_parse_still_covers_its_range() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(false).unwrap();
        let header = aurora_assets::parse_mesh_header(&asset).unwrap();
        let block = header.lods[0].unwrap();
        let end = block.0 + block.1;
        let split = block.0 + 4096;
        assert!(split < end && split <= 32 << 10);
        let mut s = mesh_streamer();
        for (i, whole) in [false, true].into_iter().enumerate() {
            let id = Uuid::from_u128(49 + i as u128);
            known_mesh(&mut s, id, &header);
            s.entries.get_mut(&id).unwrap().bytes.add(0, Arc::new(asset[..split].to_vec()));
            s.want(id, 0);
            s.update(&jobs, &fetcher, CAP, &rig);
            let e = &s.entries[&id];
            let (key, range) = e.inflight[0];
            assert_eq!(range, Some(block));
            assert_eq!(e.bytes.request(block), (split, end - split));
            let result = if whole {
                FetchResult {
                    status: 200,
                    complete: true,
                    total: Some(asset.len() as u64),
                    ..reply(key, &asset, 0)
                }
            } else {
                reply(key, &asset[split..end], split)
            };
            s.on_fetch(result, &jobs);
            assert!(!s.by_key.contains_key(&key));
            // Another frame before the parse result is consumed, including
            // withdrawal and a new user in a higher priority lane.
            s.unwant(&id);
            assert!(s.dropped.is_empty());
            s.want(id, 0);
            s.need(id, 100., true);
            s.update(&jobs, &fetcher, CAP, &rig);
            assert_eq!(s.requests, i as u64 + 1);
            assert!(s.entries[&id].uncovered().is_empty());
            take_part(&mut s, &jobs, &rx);
            let e = &s.entries[&id];
            assert!(e.inflight.is_empty());
            assert_eq!(e.bytes.is_whole(), whole);
            assert_eq!(e.bytes.section(block), Some(&asset[block.0..end]));
            assert!(e.buildable());
            s.unwant(&id);
        }
    }

    #[test]
    fn a_reply_being_parsed_cannot_replace_a_new_local_mesh() {
        let (jobs, rx) = Jobs::new();
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(51);
        let (asset, _) = crate::demo::lod_repair::asset(true).unwrap();
        let key = mesh_fetching(&mut s, id);
        s.on_fetch(
            FetchResult {
                status: 200,
                complete: true,
                ..reply(key, &asset, 0)
            },
            &jobs,
        );
        let (local, _) = crate::demo::lod_repair::asset(false).unwrap();
        let header = aurora_assets::parse_mesh_header(&local).unwrap();
        let local = Arc::new(local);
        s.insert_local(id, local.clone(), header, None);
        take_part(&mut s, &jobs, &rx);
        assert_eq!(s.parsing, 0);
        assert_eq!(s.entries[&id].bytes.first(), Some(local.as_slice()));
    }

    #[test]
    fn a_far_mesh_comes_by_parts_and_a_near_one_whole() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let rig = lib.rig.clone();
        let mut model = crate::demo::auto_hover::rigged_model(&lib);
        model.normalize().expect("model");
        let asset = aurora_assets::import_mesh::encode::asset(
            &[None, None, None, Some(model)],
            None,
            &aurora_assets::import_mesh::process::Physics::default(),
            aurora_assets::import_mesh::encode::Options {
                skin: true,
                ..Default::default()
            },
        )
        .expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let (high, skin) = (header.lods[3].expect("high"), header.skin.expect("skin"));

        // far: the start of the asset first, sized for a coarse level
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        s.want(id, 1);
        s.update(&jobs, &fetcher, CAP, &rig);
        s.on_cache(id, 0, None);
        s.update(&jobs, &fetcher, CAP, &rig);
        let (key, range) = s.entries[&id].inflight[0];
        assert_eq!(range, Some((0, 8 << 10)));
        // its reply holds the header only: placed nowhere yet (skin missing)
        s.on_fetch(reply(key, &asset[..header.header_size], 0), &jobs);
        take_part(&mut s, &jobs, &rx);
        assert_eq!(s.entries[&id].stage, Stage::Known);
        assert!(s.meta(&id).is_none());
        // the level drawn (the only one, high) and the skin after it: one request
        s.update(&jobs, &fetcher, CAP, &rig);
        let asked: Vec<_> = s.entries[&id].inflight.iter().map(|(_, r)| *r).collect();
        let (start, end) = (high.0.min(skin.0), (high.0 + high.1).max(skin.0 + skin.1));
        assert_eq!(asked, [Some((start, end - start))]);
        let key = s.entries[&id].inflight[0].0;
        s.on_fetch(reply(key, &asset[start..end], start), &jobs);
        take_part(&mut s, &jobs, &rx);
        assert!(s.meta(&id).is_some_and(|m| m.skin.is_some()));
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.entries[&id].building.contains_key(&1));
        assert_eq!(s.requests, 2);

        // near: the whole asset in one request
        let near = Uuid::from_u128(2);
        s.want(near, 3);
        s.update(&jobs, &fetcher, CAP, &rig);
        s.on_cache(near, 0, None);
        s.update(&jobs, &fetcher, CAP, &rig);
        assert_eq!(s.entries[&near].inflight[0].1, None);
    }

    /// A skinned mesh rezzed in the world: its geometry is built with the
    /// bind shape (`build_mesh_lod`), and `unbind` brings it back into the
    /// unit box its object's scale fills, as the Legacy Viewer draws it.
    #[test]
    fn unbind_brings_a_skinned_mesh_back_into_its_object_box() {
        use glam::Vec3;
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let mut model = crate::demo::auto_hover::rigged_model(&lib);
        model.normalize().expect("model");
        let encode = |skin| {
            aurora_assets::import_mesh::encode::asset(
                &[None, None, None, Some(model.clone())],
                None,
                &aurora_assets::import_mesh::process::Physics::default(),
                aurora_assets::import_mesh::encode::Options {
                    skin,
                    ..Default::default()
                },
            )
            .expect("asset")
        };
        let (asset, plain) = (encode(true), encode(false));
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let skin = aurora_assets::decode_skin(aurora_assets::mesh::section_bytes(&asset, header.skin.expect("skin")).expect("skin"))
            .expect("skin");
        let bind = skin.bind_shape;
        let mut s = mesh_streamer();
        let (rigged, still) = (Uuid::from_u128(1), Uuid::from_u128(2));
        s.insert_local(rigged, Arc::new(asset.clone()), header.clone(), Some(Arc::new(skin)));
        let plain_header = aurora_assets::parse_mesh_header(&plain).expect("header");
        s.insert_local(still, Arc::new(plain), plain_header, None);
        assert!(s.unbind(&still).is_none());
        let unbind = s.unbind(&rigged).expect("unbind");

        let high = aurora_assets::mesh::section_bytes(&asset, header.lods[3].expect("high")).expect("high");
        let faces = aurora_assets::decode_mesh_lod(high).expect("faces");
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for p in faces.iter().flat_map(|f| &f.positions) {
            let built = bind.transform_point3(Vec3::from_array(*p));
            // the geometry as built lies on the skeleton, metres away
            let drawn = unbind.transform_point3(built);
            (lo, hi) = (lo.min(drawn), hi.max(drawn));
        }
        assert!(
            lo.cmpge(Vec3::splat(-0.501)).all() && hi.cmple(Vec3::splat(0.501)).all(),
            "{lo} {hi}"
        );
        assert!((hi - lo).cmpgt(Vec3::splat(0.99)).all(), "{lo} {hi}");
        assert!(bind.transform_point3(Vec3::ZERO).length() > 0.5);
    }

    /// Without a cache folder (the tests' streamers) a mesh is neither read
    /// from nor written to a disk cache: the tests run in the crate's folder,
    /// where a relative `mesh/` put cache files among the sources.
    #[test]
    fn without_a_cache_folder_there_is_no_disk_cache() {
        let id = Uuid::from_u128(1);
        assert_eq!(cache_path(std::path::Path::new(""), &id), None);
        assert_eq!(
            cache_path(std::path::Path::new("cache"), &id),
            Some(
                PathBuf::from("cache")
                    .join("mesh")
                    .join(format!("{}.mesh", crate::cache::file_name(&id)))
            )
        );
    }

    /// A fetcher whose requests go nowhere: its runtime is never driven.
    pub(super) fn idle_fetcher() -> (tokio::runtime::Runtime, Fetcher) {
        let rt = tokio::runtime::Builder::new_current_thread().build().expect("runtime");
        let (fetcher, _results) = Fetcher::new(rt.handle(), reqwest::Client::new(), 1, Default::default());
        (rt, fetcher)
    }

    const CAP: Option<&str> = Some("https://assets.example/cap");

    #[test]
    fn a_full_job_pool_leaves_reads_and_builds_queued_but_downloads_start() {
        let (jobs, _rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let mut s = mesh_streamer();
        let [read, build, network] = [1, 2, 3].map(Uuid::from_u128);
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        s.insert_local(build, Arc::new(asset), header, None);
        s.want(read, 1);
        s.want(build, 1);
        s.want(network, 1);
        s.entries.get_mut(&network).unwrap().stage = Stage::ToFetch;
        s.update_with_room(&jobs, &fetcher, CAP, &rig, 0);
        assert_eq!(s.entries[&network].stage, Stage::Fetching);
        assert_eq!(s.todo, [read, build]);
        assert_eq!((s.parsing, s.builds), (0, 0));
        s.unwant(&network);
        assert!(s.loading(), "deferred first builds still hold the generated levels");
        s.need(build, 10.0, true);
        s.update_with_room(&jobs, &fetcher, CAP, &rig, 1);
        assert_eq!((s.parsing, s.builds), (0, 1));
        assert_eq!(s.todo, [read]);
        s.on_geometry_done(&build, 1, 0, s.entries[&build].building[&wanted_code(1, 0)]);
        s.update_with_room(&jobs, &fetcher, CAP, &rig, 1);
        assert_eq!((s.parsing, s.builds), (1, 0));
        assert_eq!(s.entries[&read].stage, Stage::Reading);
        assert!(s.todo.is_empty());
    }

    #[test]
    fn withdrawing_the_last_deferred_first_level_ends_loading_immediately() {
        let (jobs, _rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let mut s = mesh_streamer();
        let [id, other] = [1, 2].map(Uuid::from_u128);
        let key = |lod| GeomKey::Mesh { id, lod, alt: 0 };
        s.want_variant(id, 1, 0);
        s.want_variant(id, 2, 0);
        s.want_variant(other, 1, 0);
        s.update_with_room(&jobs, &fetcher, CAP, &rig, 0);
        assert!(s.cancel_queued_level(key(1)));
        assert!(s.loading());
        s.unwant(&other);
        assert!(s.loading());
        assert!(s.cancel_queued_level(key(2)));
        assert!(!s.loading());

        s.want_variant(id, 1, 0);
        s.update_with_room(&jobs, &fetcher, CAP, &rig, 0);
        assert!(s.loading());
        s.unwant(&id);
        assert!(!s.loading());
    }

    #[test]
    fn cache_reads_follow_priority_and_oldest_first_without_losing_a_waiter() {
        let (jobs, _rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let mut s = mesh_streamer();
        let [old, cancelled, small, medium, large, own] = [1, 2, 3, 4, 5, 6].map(Uuid::from_u128);
        for id in [old, cancelled, small, medium, large, own] {
            s.want(id, 1);
        }
        s.need(large, 500.0, false);
        s.need(medium, 200.0, false);
        s.need(own, 10.0, true);
        for id in [own, large, medium, old, small] {
            s.update_with_room(&jobs, &fetcher, CAP, &rig, 0);
            s.update_with_room(&jobs, &fetcher, CAP, &rig, 1);
            assert_eq!(s.entries[&id].stage, Stage::Reading);
            s.unwant(&cancelled);
        }
        assert_eq!(s.parsing, 5);
        assert!(s.todo.is_empty());
        assert_eq!(s.entries[&cancelled].stage, Stage::New);
        s.want(cancelled, 1);
        s.update_with_room(&jobs, &fetcher, CAP, &rig, 1);
        assert_eq!(s.entries[&cancelled].stage, Stage::Reading);
    }

    #[test]
    fn physics_shape_blocks_are_requested_only_while_inspecting_without_forcing_visual_lods() {
        let asset = super::super::physics_shapes::demo_asset(false).unwrap();
        let header = aurora_assets::parse_mesh_header(&asset).unwrap();
        let id = Uuid::from_u128(778);
        let mut streamer = mesh_streamer();
        streamer.entries.insert(
            id,
            MeshEntry {
                header: Some(header.clone()),
                stage: Stage::Known,
                ..Default::default()
            },
        );
        assert!(streamer.entries[&id].missing().is_empty());
        streamer.want_physics(id, true);
        let entry = &streamer.entries[&id];
        assert!(entry.wanted_lods.is_empty());
        assert_eq!(entry.missing(), [header.physics_convex.unwrap(), header.physics_mesh.unwrap()]);
        streamer.want_physics(id, false);
        assert!(streamer.entries[&id].missing().is_empty());
    }

    #[test]
    fn a_mesh_download_follows_its_nearest_user_and_goes_with_the_last() {
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(5);
        let key = mesh_fetching(&mut s, id);
        if let Some(e) = s.entries.get_mut(&id) {
            e.sent = fetch_priority::mesh(40.0);
        }
        s.need(id, 40.0, false);
        // a user a little nearer: not worth telling the fetcher
        s.need(id, 50.0, false);
        assert!(s.moved.is_empty());
        // one much nearer: ranked again; a farther one changes nothing
        s.need(id, 400.0, false);
        s.need(id, 10.0, false);
        assert_eq!(s.moved, [(key, fetch_priority::mesh(400.0))]);
        // worn by us: asked again in the urgent lane
        s.need(id, 10.0, true);
        assert_eq!(s.entries[&id].lane(), (Lane::Urgent, urgent::OWN));
        assert!(s.moved[1].1.is_nan());
        // no object wants it any more: the waiting download goes
        s.unwant(&id);
        assert_eq!(s.dropped, [key]);
        assert_eq!(s.entries[&id].stage, Stage::Unwanted);
        assert!(!s.by_key.contains_key(&key));
        assert!(!s.entries[&id].has_work());
        // wanted again: downloaded again, at its new rank
        s.want(id, 1);
        assert_eq!(s.entries[&id].stage, Stage::ToFetch);
        assert_eq!(s.entries[&id].lane(), (Lane::Bulk, fetch_priority::mesh(0.0)));
    }

    #[test]
    fn update_only_visits_the_meshes_that_have_work() {
        let (jobs, _rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let mut s = mesh_streamer();
        // a region's worth of loaded meshes: nothing to visit
        for i in 0..2000 {
            s.insert_demo_skin(Uuid::from_u128(1000 + i), SkinInfo::default());
        }
        assert!(s.todo.is_empty());
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.todo.is_empty());

        // a new mesh is listed once, however often it is asked for
        let id = Uuid::from_u128(1);
        s.want(id, 2);
        s.want(id, 3);
        assert_eq!(s.todo, [id]);
        // its disk cache is read: it waits for the answer, off the list
        s.update(&jobs, &fetcher, CAP, &rig);
        assert_eq!(s.entries[&id].stage, Stage::Reading);
        assert!(s.todo.is_empty());
        // not in the cache, and no capability yet: asked again at each frame
        s.on_cache(id, 0, None);
        assert_eq!(s.todo, [id]);
        s.update(&jobs, &fetcher, None, &rig);
        assert_eq!(s.todo, [id]);
        // downloaded once the capability is there
        s.update(&jobs, &fetcher, CAP, &rig);
        assert_eq!(s.entries[&id].stage, Stage::Fetching);
        assert_eq!(s.fetching, 1);
        assert!(s.todo.is_empty());
        // a failed download stays listed until its retry
        let key = *s.by_key.keys().next().expect("download");
        s.on_fetch(failed(key, 503), &jobs);
        assert_eq!(s.todo, [id]);
        s.update(&jobs, &fetcher, CAP, &rig);
        assert_eq!(s.entries[&id].stage, Stage::Failed, "not before its retry time");
        assert_eq!(s.todo, [id]);
        assert_eq!(s.fetching, 0);
        s.entries.get_mut(&id).expect("entry").retry_at = Some(Instant::now());
        s.update(&jobs, &fetcher, CAP, &rig);
        assert_eq!(s.entries[&id].stage, Stage::Fetching);
        assert!(s.todo.is_empty());
        // no longer expected after the fourth failure, still asked again
        for _ in 0..3 {
            let key = *s.by_key.keys().next().expect("download");
            s.on_fetch(failed(key, 503), &jobs);
            s.entries.get_mut(&id).expect("entry").retry_at = Some(Instant::now());
            s.update(&jobs, &fetcher, CAP, &rig);
        }
        assert!(s.failed(&id));
        assert_eq!(s.entries[&id].stage, Stage::Fetching);
        assert!(s.todo.is_empty());
        // no object wants it any more: off the list until one does
        let key = *s.by_key.keys().next().expect("download");
        s.on_fetch(failed(key, 503), &jobs);
        s.unwant(&id);
        s.entries.get_mut(&id).expect("entry").retry_at = Some(Instant::now());
        s.update(&jobs, &fetcher, CAP, &rig);
        assert_eq!(s.entries[&id].stage, Stage::Failed);
        assert_eq!(s.fetching, 0);
        assert!(s.todo.is_empty());
        s.want(id, 2);
        assert_eq!(s.todo, [id]);
        s.update(&jobs, &fetcher, CAP, &rig);
        assert_eq!(s.entries[&id].stage, Stage::Fetching);
        let key = *s.by_key.keys().next().expect("download");
        s.on_fetch(failed(key, 503), &jobs);
        s.unwant(&id);
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.todo.is_empty());

        // a LOD asked of a loaded mesh lists it for the frame that builds it
        let loaded = Uuid::from_u128(1000);
        s.entries.get_mut(&loaded).expect("entry").bytes = MeshBytes::whole(Arc::new(vec![0]));
        s.want(loaded, 1);
        assert_eq!(s.todo, [loaded]);
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.entries[&loaded].building.contains_key(&1));
        assert!(s.todo.is_empty());
    }

    #[test]
    fn update_only_visits_the_materials_that_have_work() {
        let (jobs, _rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let mut s = streamer();
        for i in 0..500 {
            s.insert(Uuid::from_u128(1000 + i), PbrMaterial::default());
        }
        assert!(s.resolve(&Uuid::from_u128(1000)).is_loaded());
        assert!(s.todo.is_empty());

        // a new material is listed once, however often it is asked for
        let id = Uuid::from_u128(1);
        s.resolve(&id);
        s.get(&id);
        assert_eq!(s.todo, [id]);
        // its disk cache is read: it waits for the answer, off the list
        s.update(&jobs, &fetcher, CAP);
        assert_eq!(s.entries[&id].state, MatState::Cache);
        s.resolve(&id);
        assert!(s.todo.is_empty());
        // a cache miss: downloaded when the capability is there
        s.on_material(id, None);
        assert_eq!(s.todo, [id]);
        s.update(&jobs, &fetcher, None);
        assert_eq!(s.entries[&id].state, MatState::Retry);
        assert_eq!(s.todo, [id]);
        s.update(&jobs, &fetcher, CAP);
        assert_eq!(s.entries[&id].state, MatState::Fetching);
        assert!(s.todo.is_empty());
        // a failed download stays listed until its retry
        let key = *s.by_key.keys().next().expect("download");
        s.on_fetch(failed(key, 503), &jobs);
        assert_eq!(s.todo, [id]);
        s.update(&jobs, &fetcher, CAP);
        assert_eq!(s.entries[&id].state, MatState::Retry, "not before its retry time");
        assert_eq!(s.todo, [id]);
        // loaded at last: nothing left to visit
        s.on_material(id, Some(PbrMaterial::default()));
        s.update(&jobs, &fetcher, CAP);
        assert!(s.todo.is_empty());
        assert!(s.resolve(&id).is_loaded());
        assert!(s.todo.is_empty());
    }

    #[test]
    fn missing_or_invalid_mesh_is_not_expected_at_once() {
        let (jobs, rx) = Jobs::new();
        let mut s = mesh_streamer();
        // the asset server does not have it: its wearer does not wait for it
        let missing = Uuid::from_u128(1);
        let key = mesh_fetching(&mut s, missing);
        assert!(!s.failed(&missing), "being downloaded");
        s.on_fetch(failed(key, 404), &jobs);
        assert!(s.failed(&missing));
        assert!(s.describe(&missing).starts_with("unavailable"), "{}", s.describe(&missing));
        // the asset CDN's 403 for a key it does not hold is the same
        // missing asset, asked again in ten minutes, not in a few seconds
        // as a transient error (#1859)
        let refused = Uuid::from_u128(5);
        let key = mesh_fetching(&mut s, refused);
        s.on_fetch(failed(key, 403), &jobs);
        assert!(s.failed(&refused));
        assert!(s.entries[&refused].retry_at.expect("retry time") - Instant::now() > Duration::from_secs(590));
        // a transient error is retried: expected until the fourth failure
        let flaky = Uuid::from_u128(2);
        for attempt in 1..=4 {
            let key = mesh_fetching(&mut s, flaky);
            s.on_fetch(failed(key, 503), &jobs);
            assert_eq!(s.failed(&flaky), attempt > 3, "attempt {attempt}");
        }
        // what arrived is not a mesh
        let junk = Uuid::from_u128(3);
        let key = mesh_fetching(&mut s, junk);
        s.on_fetch(
            FetchResult {
                key,
                status: 200,
                complete: true,
                total: None,
                offset: 0,
                data: Ok(vec![1, 2, 3]),
                cancelled: false,
            },
            &jobs,
        );
        // (told once its job looked at it)
        take_part(&mut s, &jobs, &rx);
        assert!(s.failed(&junk));
        assert_eq!(s.describe(&Uuid::from_u128(4)), "not requested");
    }

    /// A rigged mesh asset with its high level of detail.
    pub(super) fn rigged_asset(lib: &crate::scene::avatar::AvatarLibrary) -> Vec<u8> {
        asset_of(lib, true, 1)
    }

    /// The same mesh, with its `skin` or without: its so many finest levels are alike.
    pub(super) fn asset_of(lib: &crate::scene::avatar::AvatarLibrary, skin: bool, levels: usize) -> Vec<u8> {
        let mut model = crate::demo::auto_hover::rigged_model(lib);
        model.normalize().expect("model");
        aurora_assets::import_mesh::encode::asset(
            &std::array::from_fn(|lod| (lod + levels >= 4).then(|| model.clone())),
            None,
            &aurora_assets::import_mesh::process::Physics::default(),
            aurora_assets::import_mesh::encode::Options {
                skin,
                ..Default::default()
            },
        )
        .expect("asset")
    }

    #[test]
    fn retries_slow_down_and_never_stop_for_long() {
        let secs: Vec<u64> = (1..=9).map(|n| retry_delay(n).as_secs()).collect();
        assert_eq!(secs, [5, 5, 5, 30, 60, 120, 240, 300, 300]);
        assert_eq!(retry_delay(u32::MAX).as_secs(), 300);
    }

    /// The disk cache is full: the record with the start of the asset was the
    /// oldest and has left, those of its skin and levels are still there. They are
    /// read before the header is known, and nothing asks for them again.
    #[test]
    fn a_skin_the_disk_gave_before_the_header_is_read_once_it_comes() {
        let (jobs, rx) = Jobs::new();
        let asset = rigged_asset(&crate::scene::avatar::AvatarLibrary::load());
        let header = aurora_assets::parse_mesh_header(&asset).expect("a header");
        let (skin, high) = (header.skin.expect("a skin"), header.lods[3].expect("a level"));
        for damaged in [false, true] {
            let mut s = mesh_streamer();
            let id = Uuid::from_u128(1);
            s.want(id, 3);
            s.entries.get_mut(&id).expect("entry").stage = Stage::Reading;
            let mut held = block_of(&asset, high);
            held.add(
                skin.0,
                Arc::new(if damaged {
                    vec![1; skin.1]
                } else {
                    asset[skin.0..skin.0 + skin.1].to_vec()
                }),
            );
            s.on_cache(id, 0, Some(arrival(held, None, true)));
            assert!(s.entries[&id].stage == Stage::ToFetch && !s.entries[&id].ready());

            // (its start alone: neither the skin nor a level is in that reply)
            let key = mesh_fetching(&mut s, id);
            s.on_fetch(reply(key, &asset[..header.header_size], 0), &jobs);
            take_part(&mut s, &jobs, &rx);
            let e = &s.entries[&id];
            assert!(e.missing().is_empty(), "every block is held");
            assert!(e.ready() && e.buildable(), "{}", s.describe(&id));
            assert_eq!((e.skin.is_some(), e.skin_bad), (!damaged, damaged));
            assert!(e.face_count.is_some_and(|(lod, faces)| lod == 3 && faces > 0));
        }
    }

    #[test]
    fn a_mesh_that_failed_again_and_again_still_arrives() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let asset = rigged_asset(&lib);
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        // (401: what the fetcher does not retry itself, and not a missing
        // asset, which 403 is since #1859)
        for _ in 0..=EXPECTED_FAILURES {
            let key = mesh_fetching(&mut s, id);
            s.on_fetch(failed(key, 401), &jobs);
        }
        assert!(s.failed(&id), "its wearer no longer waits for it");
        let wait = s.entries[&id].retry_at.expect("retry time") - Instant::now();
        assert!(wait > Duration::from_secs(5) && wait <= Duration::from_secs(30), "{wait:?}");

        // not before its time, then asked again, and still not waited for
        s.update(&jobs, &fetcher, CAP, &lib.rig);
        assert_eq!(s.entries[&id].stage, Stage::Failed);
        assert_eq!(s.todo, [id]);
        s.entries.get_mut(&id).expect("entry").retry_at = Some(Instant::now());
        s.update(&jobs, &fetcher, CAP, &lib.rig);
        assert_eq!(s.entries[&id].stage, Stage::Fetching);
        assert!(s.failed(&id), "a retry does not put its wearer back in the cloud");

        // the asset server answers at last: expected and loaded again
        let key = *s.by_key.keys().next().expect("download");
        s.on_fetch(
            FetchResult {
                key,
                status: 200,
                complete: true,
                total: None,
                offset: 0,
                data: Ok(asset),
                cancelled: false,
            },
            &jobs,
        );
        take_part(&mut s, &jobs, &rx);
        assert!(!s.failed(&id));
        assert_eq!(s.entries[&id].stage, Stage::Known);
        assert_eq!(s.entries[&id].failures, 0);
        assert!(s.entries[&id].ready());
    }

    #[test]
    fn a_block_that_failed_again_and_again_is_asked_again() {
        let (jobs, _rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let asset = rigged_asset(&lib);
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        s.want(id, 3);
        let e = s.entries.get_mut(&id).expect("entry");
        e.header = Some(aurora_assets::parse_mesh_header(&asset).expect("header"));
        e.stage = Stage::Known;
        while s.entries[&id].failures <= EXPECTED_FAILURES {
            s.entries.get_mut(&id).expect("entry").retry_at = Some(Instant::now());
            s.update(&jobs, &fetcher, CAP, &lib.rig);
            assert_eq!(s.entries[&id].stage, Stage::Known);
            let keys: Vec<u64> = s.by_key.keys().copied().collect();
            assert!(!keys.is_empty(), "its blocks are asked");
            for key in keys {
                s.on_fetch(failed(key, 503), &jobs);
            }
        }
        assert_eq!(s.entries[&id].stage, Stage::Failed);
        assert!(s.failed(&id));
        s.entries.get_mut(&id).expect("entry").retry_at = Some(Instant::now());
        s.update(&jobs, &fetcher, CAP, &lib.rig);
        assert_eq!(s.entries[&id].stage, Stage::Known);
        assert!(!s.by_key.is_empty(), "its blocks are asked again");
    }

    /// A header that places its high level and its skin past the end of the
    /// asset: the reply that ends there says so, once. The mesh is drawn from
    /// the level it has, without a skin, and nothing is asked for again.
    #[test]
    fn a_block_past_the_end_of_its_asset_is_asked_once() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let good = aurora_assets::parse_mesh_header(&asset).expect("header");
        let mut header = good.clone();
        let start = asset.len() - 1000;
        header.lods[3] = Some((start, 5000));
        header.skin = Some((start + 100, 9000));
        header.physics_convex = Some((start, 1001));
        for whole in [false, true] {
            let mut s = mesh_streamer();
            let id = Uuid::from_u128(1);
            known_mesh(&mut s, id, &header);
            s.entries
                .get_mut(&id)
                .expect("entry")
                .bytes
                .add(0, Arc::new(asset[..start].to_vec()));
            s.want(id, 3);
            s.update(&jobs, &fetcher, CAP, &lib.rig);
            // the two blocks joined, up to the end the header claims
            let (key, range) = s.entries[&id].inflight[0];
            assert_eq!((s.requests, range), (1, Some((start, 9100))));
            let mut r = if whole {
                reply(key, &asset, 0)
            } else {
                reply(key, &asset[start..], start)
            };
            r.total = Some(asset.len() as u64);
            if whole {
                r.status = 200;
            }
            s.on_fetch(r, &jobs);
            take_part(&mut s, &jobs, &rx);
            let e = &s.entries[&id];
            let known = e.header.as_ref().expect("header");
            assert_eq!(known.lods, [good.lods[0], good.lods[1], good.lods[2], None]);
            assert_eq!((known.skin, known.physics_convex), (header.skin, None));
            assert!(e.skin_bad && e.ready() && e.missing().is_empty());
            assert_eq!((e.stage, e.failures, e.retry_at), (Stage::Known, 0, None));
            for _ in 0..50 {
                s.update(&jobs, &fetcher, CAP, &lib.rig);
            }
            assert_eq!(s.requests, 1);
            // the high level is built from the one below it
            assert!(s.entries[&id].building.contains_key(&3));
            assert!(triangles(next_geometry(&rx)).is_some_and(|n| n > 0));
        }
    }

    /// The first reply states the size of the asset: the blocks its header
    /// places after it are not asked for at all.
    #[test]
    fn the_size_of_the_asset_rules_out_the_blocks_after_it() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let good = aurora_assets::parse_mesh_header(&asset).expect("header");
        let mut header = good.clone();
        header.lods = [good.lods[0], None, None, Some((asset.len(), 5000))];
        header.skin = Some((asset.len() + 7000, 900));
        let block = good.lods[0].expect("lowest");
        for (total, complete) in [(Some(asset.len() as u64), false), (None, false)] {
            let mut s = mesh_streamer();
            let id = Uuid::from_u128(1);
            known_mesh(&mut s, id, &header);
            s.entries.get_mut(&id).expect("entry").skin_bad = true;
            s.want(id, 0);
            s.update(&jobs, &fetcher, CAP, &rig);
            let (key, range) = s.entries[&id].inflight[0];
            assert_eq!((s.requests, range), (1, Some(block)));
            let mut r = reply(key, &asset[block.0..block.0 + block.1], block.0);
            (r.total, r.complete) = (total, complete);
            s.on_fetch(r, &jobs);
            take_part(&mut s, &jobs, &rx);
            let known = s.entries[&id].header.clone().expect("header");
            assert_eq!(known.lods[3].is_none(), total.is_some());
            s.want(id, 3);
            s.update(&jobs, &fetcher, CAP, &rig);
            assert_eq!(s.requests, if total.is_some() { 1 } else { 2 });
        }
    }

    /// A request that starts at the end of the asset or after it is refused
    /// (HTTP 416): its blocks are given up at once. The start is the first
    /// byte not held when the block goes on from the bytes held, as after a
    /// partial file of the disk cache.
    #[test]
    fn a_refused_part_gives_up_the_blocks_after_the_end() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let good = aurora_assets::parse_mesh_header(&asset).expect("header");
        let end = asset.len();
        // (an asset that stops there, in the block that goes on from it)
        let short = 6000;
        assert!(good.lods[0].is_some_and(|b| b.0 + b.1 <= short - 2000));
        for (held, high, skin, refused) in [
            (end, (end, 5000), (end + 5000, 900), end),
            (end, (end + 300, 5000), (end + 5300, 900), end + 300),
            (short, (short - 2000, 5000), (short + 3000, 900), short),
        ] {
            let mut header = good.clone();
            header.lods = [good.lods[0], None, None, Some(high)];
            header.skin = Some(skin);
            let mut s = mesh_streamer();
            let id = Uuid::from_u128(1);
            known_mesh(&mut s, id, &header);
            let e = s.entries.get_mut(&id).expect("entry");
            e.bytes.add(0, Arc::new(asset[..held].to_vec()));
            s.want(id, 3);
            s.update(&jobs, &fetcher, CAP, &rig);
            let e = &s.entries[&id];
            let (key, range) = e.inflight[0];
            let (start, _) = e.bytes.request(range.expect("a part"));
            assert_eq!((s.requests, start), (1, refused));
            s.on_fetch(
                FetchResult {
                    status: 416,
                    complete: true,
                    ..reply(key, &[], start)
                },
                &jobs,
            );
            let e = &s.entries[&id];
            let known = e.header.as_ref().expect("header");
            assert_eq!(known.lods, [good.lods[0], None, None, None]);
            assert_eq!((e.stage, e.failures, e.retry_at), (Stage::Known, 0, None));
            assert!(e.skin_bad && e.buildable());
            assert_eq!(s.parsing, 0);
            for _ in 0..20 {
                s.update(&jobs, &fetcher, CAP, &rig);
            }
            assert_eq!(s.requests, 1);
            assert!(s.entries[&id].building.contains_key(&3), "built from the lowest level");
            assert!(triangles(next_geometry(&rx)).is_some_and(|n| n > 0));
        }
    }

    /// Only a size that the server states takes blocks away: an answer that
    /// merely looks complete leaves the header alone.
    #[test]
    fn an_answer_that_only_looks_complete_keeps_the_header() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let part = header.lods[0].map(|b| b.0 + b.1).expect("lowest");
        for total in [None, Some(asset.len() as u64)] {
            let mut s = mesh_streamer();
            let id = Uuid::from_u128(1);
            let key = mesh_fetching(&mut s, id);
            s.want(id, 3);
            let mut r = reply(key, &asset[..part], 0);
            (r.total, r.complete) = (total, true);
            s.on_fetch(r, &jobs);
            take_part(&mut s, &jobs, &rx);
            let e = &s.entries[&id];
            assert_eq!((e.stage, e.header.as_ref()), (Stage::Known, Some(&header)));
            assert!(!e.skin_bad);
            s.update(&jobs, &fetcher, CAP, &rig);
            assert_eq!(s.entries[&id].inflight[0].1, header.lods[3], "asked for by its range");
        }
    }

    /// A whole answer cut where its connection closed states no size: the
    /// header keeps every level, and the missing one is asked for.
    #[test]
    fn a_whole_answer_cut_short_keeps_the_header() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let part = header.lods[0].map(|b| b.0 + b.1).expect("lowest");
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        let key = mesh_fetching(&mut s, id);
        let mut r = reply(key, &asset[..part], 0);
        r.status = 200;
        s.on_fetch(r, &jobs);
        take_part(&mut s, &jobs, &rx);
        let e = &s.entries[&id];
        assert_eq!((e.stage, e.header.as_ref()), (Stage::Known, Some(&header)));
        s.update(&jobs, &fetcher, CAP, &rig);
        assert_eq!(s.entries[&id].inflight[0].1, header.lods[3]);
    }

    /// A page sent in place of the asset, once its header is known: nothing
    /// held is lost, no level is given up, and the block is asked for again
    /// after the usual delay.
    #[test]
    fn a_page_in_place_of_the_asset_changes_nothing() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let (low, high) = (header.lods[0].expect("lowest"), header.lods[3].expect("high"));
        let page = vec![b'<'; low.0 + low.1];
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        known_mesh(&mut s, id, &header);
        let held = asset[..low.0 + low.1].to_vec();
        s.entries.get_mut(&id).expect("entry").bytes.add(0, Arc::new(held));
        s.want(id, 3);
        s.update(&jobs, &fetcher, CAP, &rig);
        let mut r = reply(s.entries[&id].inflight[0].0, &page, 0);
        (r.status, r.complete, r.total) = (200, true, Some(page.len() as u64));
        s.on_fetch(r, &jobs);
        take_part(&mut s, &jobs, &rx);
        let e = s.entries.get_mut(&id).expect("entry");
        assert_eq!((e.stage, e.failures, e.gone), (Stage::Known, 1, false));
        assert_eq!(
            (e.header.as_ref(), e.bytes.section(low)),
            (Some(&header), Some(&asset[low.0..low.0 + low.1]))
        );
        assert!(!e.skin_bad && e.retry_at.is_some());
        e.retry_at = Some(Instant::now());
        s.update(&jobs, &fetcher, CAP, &rig);
        let (key, range) = s.entries[&id].inflight[0];
        assert_eq!(range, Some(high));
        s.on_fetch(reply(key, &asset[high.0..high.0 + high.1], high.0), &jobs);
        take_part(&mut s, &jobs, &rx);
        assert!(s.entries[&id].buildable());
    }

    /// A whole answer cut short once the header and the high level are held:
    /// the high level stays, and only the medium one waits for its retry. If
    /// that one is withdrawn meanwhile, the lighter version of the high level
    /// starts once the retry time has passed.
    #[test]
    fn a_whole_answer_cut_short_leaves_what_is_held() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let (medium, high) = (header.lods[2].expect("medium"), header.lods[3].expect("high"));
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        known_mesh(&mut s, id, &header);
        let held = asset[high.0..high.0 + high.1].to_vec();
        s.entries.get_mut(&id).expect("entry").bytes.add(high.0, Arc::new(held));
        s.want_variant(id, 2, 0);
        s.update(&jobs, &fetcher, CAP, &rig);
        let mut r = reply(s.entries[&id].inflight[0].0, &asset[..medium.0 + 10], 0);
        r.status = 200;
        s.on_fetch(r, &jobs);
        take_part(&mut s, &jobs, &rx);
        let e = s.entries.get_mut(&id).expect("entry");
        assert_eq!((e.header.as_ref(), e.failures), (Some(&header), 1));
        assert!(e.bytes.holds(high) && !e.bytes.holds(medium) && !e.bytes.is_whole());
        let retry = e.retry_at.expect("retry time");
        // Closer again before the retry: nothing is missing any more, and the
        // lighter version of the high level starts once that time has passed.
        assert!(s.cancel_queued_level(GeomKey::Mesh { id, lod: 2, alt: 0 }));
        s.set_hold(true, retry - Duration::from_millis(1));
        s.test_uploaded_level(id, 3);
        s.want_variant(id, 3, 1);
        s.update(&jobs, &fetcher, CAP, &rig);
        let pace = super::super::lod_hold::Pace {
            calm: true,
            overdue: true,
            limit: None,
        };
        assert_eq!(s.dispatch_local(&jobs, &rig, 0, Some(pace)), 0);
        s.set_hold(true, retry);
        assert_eq!(s.dispatch_local(&jobs, &rig, 0, Some(pace)), 1);
    }

    /// The reply stops inside the second of the two blocks it was to bring.
    /// The first one is drawn without waiting for the retry, and the mesh
    /// can still have its lighter version.
    #[test]
    fn a_short_reply_holds_back_only_the_block_it_did_not_bring() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let (medium, high) = (header.lods[2].expect("medium"), header.lods[3].expect("high"));
        assert_eq!(medium.0 + medium.1, high.0);
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        known_mesh(&mut s, id, &header);
        s.want(id, 2);
        s.want(id, 3);
        s.update(&jobs, &fetcher, CAP, &rig);
        let (key, range) = s.entries[&id].inflight[0];
        assert_eq!(range, Some((medium.0, medium.1 + high.1)));
        s.on_fetch(reply(key, &asset[medium.0..high.0 + high.1 / 2], medium.0), &jobs);
        take_part(&mut s, &jobs, &rx);
        for _ in 0..20 {
            s.update(&jobs, &fetcher, CAP, &rig);
        }
        let e = &s.entries[&id];
        assert!(e.retry_at.is_some_and(|t| t > Instant::now()) && !e.plain);
        assert_eq!((s.requests, e.building.len()), (1, 1));
        assert!(e.building.contains_key(&2) && e.wanted_lods.contains(&3));
        assert!(triangles(next_geometry(&rx)).is_some_and(|n| n > 0));
    }

    /// Two blocks asked for at the same time: the one that comes does not
    /// bring forward the retry of the one that came short, which clears the
    /// failures once it is there.
    #[test]
    fn a_block_that_comes_leaves_the_retry_of_another_one() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let (low, high) = (header.lods[0].expect("lowest"), header.lods[3].expect("high"));
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        known_mesh(&mut s, id, &header);
        for lod in [3, 0] {
            s.want(id, lod);
            s.update(&jobs, &fetcher, CAP, &rig);
        }
        let asked: Vec<_> = s.entries[&id].inflight.clone();
        assert_eq!(asked.iter().map(|a| a.1).collect::<Vec<_>>(), [Some(high), Some(low)]);
        s.on_fetch(reply(asked[0].0, &asset[high.0..high.0 + high.1 / 2], high.0), &jobs);
        take_part(&mut s, &jobs, &rx);
        let at = s.entries[&id].retry_at.expect("retry time");
        s.on_fetch(reply(asked[1].0, &asset[low.0..low.0 + low.1], low.0), &jobs);
        take_part(&mut s, &jobs, &rx);
        for _ in 0..20 {
            s.update(&jobs, &fetcher, CAP, &rig);
        }
        let e = s.entries.get_mut(&id).expect("entry");
        assert_eq!((e.retry_at, e.failures, s.requests), (Some(at), 1, 2));
        assert!(e.building.contains_key(&0), "the one that came is drawn");
        e.retry_at = Some(Instant::now());
        s.update(&jobs, &fetcher, CAP, &rig);
        let (key, range) = s.entries[&id].inflight[0];
        assert_eq!(range, Some(high));
        s.on_fetch(reply(key, &asset[high.0..high.0 + high.1], high.0), &jobs);
        take_part(&mut s, &jobs, &rx);
        let e = &s.entries[&id];
        assert_eq!((e.retry_at, e.failures), (None, 0));
        assert!(e.buildable());
    }

    /// Nothing the header names is in the asset: not a mesh, and given up
    /// after a few tries like the other unreadable ones.
    #[test]
    fn a_mesh_with_every_level_past_its_end_is_given_up() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let end = header.header_size + 10;
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        for attempt in 1..=EXPECTED_FAILURES + 1 {
            let key = mesh_fetching(&mut s, id);
            let mut r = reply(key, &asset[..end], 0);
            r.total = Some(end as u64);
            s.on_fetch(r, &jobs);
            take_part(&mut s, &jobs, &rx);
            let e = &s.entries[&id];
            assert_eq!((e.stage, e.failures, e.gone), (Stage::Failed, attempt, true));
            assert_eq!(e.retries(), attempt <= EXPECTED_FAILURES);
        }
        s.entries.get_mut(&id).expect("entry").retry_at = Some(Instant::now());
        s.update(&jobs, &fetcher, CAP, &rig);
        assert!(s.failed(&id) && s.requests == 0);
    }

    /// Replies that stop short although the asset goes on wait longer and
    /// longer, like downloads that fail, and the block that comes at last
    /// clears them.
    #[test]
    fn a_reply_that_stops_short_is_a_failure_with_its_delay() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let (asset, _) = crate::demo::lod_repair::asset(true).expect("asset");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        let block = header.lods[3].expect("high");
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        known_mesh(&mut s, id, &header);
        s.want(id, 3);
        for attempt in 1..=EXPECTED_FAILURES + 2 {
            for _ in 0..20 {
                s.update(&jobs, &fetcher, CAP, &rig);
            }
            assert_eq!(s.requests, u64::from(attempt), "one request until the retry time");
            let (key, _) = s.entries[&id].inflight[0];
            s.on_fetch(reply(key, &asset[block.0..block.0 + block.1 / 2], block.0), &jobs);
            take_part(&mut s, &jobs, &rx);
            let e = s.entries.get_mut(&id).expect("entry");
            assert_eq!(e.failures, attempt);
            assert_eq!(e.header.as_ref(), Some(&header), "the level is still expected");
            let wait = e.retry_at.expect("retry time") - Instant::now();
            assert!(wait <= retry_delay(attempt) && wait + Duration::from_secs(2) > retry_delay(attempt));
            e.retry_at = Some(Instant::now());
        }
        s.update(&jobs, &fetcher, CAP, &rig);
        let (key, _) = s.entries[&id].inflight[0];
        s.on_fetch(reply(key, &asset[block.0..block.0 + block.1], block.0), &jobs);
        take_part(&mut s, &jobs, &rx);
        let e = &s.entries[&id];
        assert_eq!((e.stage, e.failures, e.retry_at), (Stage::Known, 0, None));
        assert!(e.buildable());
    }

    #[test]
    fn a_missing_mesh_is_only_asked_a_few_times() {
        let (jobs, _rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        for attempt in 1..=EXPECTED_FAILURES + 1 {
            let key = mesh_fetching(&mut s, id);
            s.on_fetch(failed(key, 404), &jobs);
            let e = &s.entries[&id];
            assert!(e.retry_at.expect("retry time") - Instant::now() > Duration::from_secs(590));
            assert_eq!(e.retries(), attempt <= EXPECTED_FAILURES, "attempt {attempt}");
        }
        s.entries.get_mut(&id).expect("entry").retry_at = Some(Instant::now());
        s.update(&jobs, &fetcher, CAP, &rig);
        assert_eq!(s.entries[&id].stage, Stage::Failed);
        assert!(s.todo.is_empty());
        assert!(s.by_key.is_empty());
    }

    #[test]
    fn reload_asks_a_given_up_mesh_again_at_once() {
        let (jobs, _rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let rig = crate::scene::avatar::AvatarLibrary::load().rig.clone();
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        for _ in 0..=EXPECTED_FAILURES {
            let key = mesh_fetching(&mut s, id);
            s.on_fetch(failed(key, 404), &jobs);
        }
        assert!(s.failed(&id));
        assert!(!s.entries[&id].retries());
        // no wait for its retry time (ten minutes for a missing asset)
        assert!(s.retry_failed(&id));
        assert!(!s.failed(&id));
        s.update(&jobs, &fetcher, CAP, &rig);
        assert_eq!(s.entries[&id].stage, Stage::Fetching);
        assert!(!s.by_key.is_empty(), "asked again");
        // a mesh on its way, unknown or held in memory is left alone
        assert!(!s.retry_failed(&id));
        assert!(!s.retry_failed(&Uuid::from_u128(2)));
        let local = Uuid::from_u128(3);
        s.insert_demo_static(local);
        assert!(!s.retry_failed(&local));
    }

    fn denim_override() -> PbrOverride {
        let mut ov = PbrOverride::default();
        ov.textures[TEXTURE_BASE_COLOR] = Uuid::from_u128(0xd3e1);
        ov.base_color_factor = Some([0.5, 0.6, 1.0, 1.0]);
        ov
    }

    #[test]
    fn pending_material_is_the_default_without_override() {
        let m = render_material(&MaterialStatus::Pending, Some(&denim_override()));
        assert_eq!(m, PbrMaterial::default());
        assert_eq!(m.base_color_texture, None, "drawn white, never with the texture entry");
    }

    #[test]
    fn missing_material_keeps_the_override() {
        let m = render_material(&MaterialStatus::Missing, Some(&denim_override()));
        assert_eq!(m.base_color_texture, Some(Uuid::from_u128(0xd3e1)));
        assert_eq!(m.base_color_factor, [0.5, 0.6, 1.0, 1.0]);
        assert_eq!(m.metallic_factor, 1.0, "LLGLTFMaterial defaults elsewhere");
        assert_eq!(render_material(&MaterialStatus::Missing, None), PbrMaterial::default());
    }

    #[test]
    fn loaded_material_takes_the_override_on_top() {
        let base = PbrMaterial {
            base_color_texture: Some(Uuid::from_u128(7)),
            normal_texture: Some(Uuid::from_u128(8)),
            roughness_factor: 0.25,
            ..Default::default()
        };
        let m = render_material(&MaterialStatus::Loaded(Arc::new(base.clone())), Some(&denim_override()));
        assert_eq!(m.base_color_texture, Some(Uuid::from_u128(0xd3e1)));
        assert_eq!(m.normal_texture, base.normal_texture);
        assert_eq!(m.roughness_factor, 0.25);
        let mut clear = PbrOverride::default();
        clear.textures[TEXTURE_BASE_COLOR] = OVERRIDE_NULL_UUID;
        let m = render_material(&MaterialStatus::Loaded(Arc::new(base)), Some(&clear));
        assert_eq!(m.base_color_texture, None);
    }

    #[test]
    fn missing_asset_is_given_up_at_once() {
        let (jobs, _rx) = Jobs::new();
        let mut s = streamer();
        let id = Uuid::from_u128(1);
        assert!(matches!(s.resolve(&id), MaterialStatus::Pending));
        let key = fetching(&mut s, id);
        let gen0 = s.generation;
        s.on_fetch(failed(key, 403), &jobs);
        assert!(matches!(s.resolve(&id), MaterialStatus::Missing));
        assert!(s.generation > gen0, "faces using it are rebuilt with their overrides");
        assert_eq!(s.counts(), (0, 0, 1));
        assert!(s.describe(&id).contains("HTTP 403"));
    }

    #[test]
    fn transient_errors_retry_then_give_up() {
        let (jobs, _rx) = Jobs::new();
        let mut s = streamer();
        let id = Uuid::from_u128(2);
        s.resolve(&id);
        for attempt in 1..MATERIAL_ATTEMPTS {
            let key = fetching(&mut s, id);
            s.on_fetch(failed(key, 503), &jobs);
            assert!(matches!(s.resolve(&id), MaterialStatus::Pending), "attempt {attempt}");
            assert_eq!(s.entries[&id].state, MatState::Retry);
        }
        let key = fetching(&mut s, id);
        s.on_fetch(failed(key, 0), &jobs);
        assert!(matches!(s.resolve(&id), MaterialStatus::Missing));
    }

    #[test]
    fn cache_miss_downloads_and_invalid_asset_is_missing() {
        let mut s = streamer();
        let id = Uuid::from_u128(3);
        s.resolve(&id);
        s.entries.get_mut(&id).expect("entry").state = MatState::Cache;
        s.on_material(id, None);
        assert_eq!(s.entries[&id].state, MatState::Retry, "a cache miss is not a failure");
        s.entries.get_mut(&id).expect("entry").state = MatState::Fetching;
        s.on_material(id, None);
        assert!(matches!(s.resolve(&id), MaterialStatus::Missing));
        assert_eq!(s.describe(&id), "missing: invalid asset");
        let other = Uuid::from_u128(4);
        s.resolve(&other);
        s.on_material(other, Some(PbrMaterial::default()));
        assert!(matches!(s.resolve(&other), MaterialStatus::Loaded(_)));
        assert_eq!(s.counts(), (1, 0, 1));
    }
}
