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
//! is held is kept in the disk cache (`mesh_bytes.rs`).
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
//! one built first follows the setting, the other one is the level the
//! other way (as uploaded, or generated). The scene binds the one the
//! setting asks for now (`variant_wanted`), so that the setting changes what is
//! already drawn, and both stay in memory while objects go from one to the
//! other. What each geometry holds is written by the job that builds it
//! (`MeshEntry::made`).
//!
//! The high level has no fault, but a dense one is lightened too: its first
//! geometry is always the level as uploaded, the others versions generated
//! within the error of an object that does not fill the screen, each
//! lighter than the one before for an object drawn smaller
//! (`scene::high_band`, the last `HIGH_BANDS` of `budgets`). The scene
//! draws the uploaded one up close and the lighter ones farther, several at
//! once when objects of the same mesh stand at different distances; a
//! version is only built once an object asks for it.

use super::fetch_priority::{self, urgent};
use super::jobs::{JobResult, Jobs, mesh_to_faces};
use super::level_cache::{self, Kept, Source};
use super::mesh_bytes::{MeshBytes, ranges_to_fetch};
use super::{BUDGETS, GeomKey, HIGH_BANDS};
use crate::fast_hash::FastMap;
use aurora_assets::material::PbrOverride;
use aurora_assets::mesh_lod::repair::{self, Fault, Plan};
use aurora_assets::{AssetError, MeshFace, MeshHeader, PbrMaterial, SkinInfo};
use aurora_net::fetch::ByteRange;
use aurora_net::{FetchRequest, FetchResult, Fetcher, Lane};
use aurora_render::StagingPool;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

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
    /// What is held of the asset.
    bytes: MeshBytes,
    header: Option<MeshHeader>,
    /// Declared TE slots in the finest LOD held, shared by every instance.
    face_count: Option<(usize, usize)>,
    /// Actual LODs rejected by the full decoder. A local replacement owns a
    /// new mask even when it reuses the asset ID of a still-running job.
    invalid_lods: Arc<AtomicU8>,
    skin: Option<Arc<SkinInfo>>,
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
    /// The enclosed triangles of its high level, per face
    /// (`mesh_lod::enclosed`), for each of its sets of opaque faces
    /// (`set_of`): looked for once, by the first `SHUT` version of the set
    /// to be made, while the others wait for them.
    enclosed: Arc<[OnceLock<Vec<Vec<u32>>>; SHELL_SETS as usize]>,
    /// The opaque faces of its sets after the first (which is all of
    /// them), a bit a face: given to the first objects that ask
    /// (`MeshStreamer::shell_set`), 0 until then.
    shells: Arc<[AtomicU32; SHELL_SETS as usize - 1]>,
    /// Never repaired: a mesh held in memory, drawn as its file has it (an
    /// import shows the levels about to be uploaded), or one a download of
    /// which failed, which no longer waits for its high level.
    plain: bool,
    /// Worn by an avatar (`mark_worn`): the error of its generated levels
    /// is the avatar's (`MeshStreamer::worn_budgets`).
    worn: bool,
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
    building: HashSet<u8>,
    /// Listed in `MeshStreamer::todo`.
    queued: bool,
    /// Size on screen of its largest user, in pixels, and whether one is
    /// ours (`MeshStreamer::need`): the rank of its downloads.
    px: f32,
    own: bool,
    /// Its downloads under way (key, range asked), and the rank they were
    /// last given.
    inflight: Vec<(u64, Option<(usize, usize)>)>,
    sent: f32,
}

impl MeshEntry {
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

    /// The opaque faces the shells of variant `alt` are made of
    /// (`mesh_lod::enclosed`).
    fn shell(&self, alt: u8) -> u32 {
        match set_of(alt) {
            0 => aurora_assets::mesh_lod::enclosed::ALL,
            set => self.shells[usize::from(set) - 1].load(Ordering::Relaxed),
        }
    }

    /// The build of level `lod` (a `wanted_code`: with its variant) tries
    /// generated faces. The first build of a level follows the setting and
    /// the next ones do as it did: a geometry asked for again holds what it
    /// held, and the other variant the opposite. The high level is always
    /// built as uploaded first: its lighter versions are the other variants.
    fn generates(&self, lod: u8) -> bool {
        !self.plain
            && match (lod >> 2, self.made(lod, 0)) {
                (0, MADE_NONE) => self.repair && lod & 3 != 3,
                (0, made) => made == MADE_GENERATED,
                (_, made) => made == MADE_UPLOADED,
            }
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

    /// Every block level `lod` is built from is held.
    fn holds_level(&self, lod: u8) -> bool {
        self.lod_block(lod).is_some_and(|b| self.bytes.holds(b)) && self.rebuild_source(lod).is_none_or(|b| self.bytes.holds(b))
    }

    /// Blocks wanted and not held: the skin, those of the wanted levels
    /// (with the high level behind a level made again from it).
    fn missing(&self) -> Vec<(usize, usize)> {
        let Some(h) = &self.header else {
            return Vec::new();
        };
        let skin = h.skin.filter(|_| self.skin.is_none() && !self.skin_bad);
        skin.into_iter()
            .chain(self.wanted_lods.iter().filter_map(|&lod| self.lod_block(lod)))
            .chain(self.wanted_lods.iter().filter_map(|&lod| self.rebuild_source(lod)))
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
            Stage::New | Stage::ToFetch => true,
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
    skin: Option<Result<SkinInfo, String>>,
    /// Not a mesh: why.
    invalid: Option<String>,
    /// The header goes past the bytes held (larger than the first request).
    truncated: bool,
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
            invalid: Some(why.to_owned()),
            truncated: false,
        }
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
        invalid: None,
        truncated: false,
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
        a.skin = Some(aurora_assets::decode_skin(section).map_err(|e| e.to_string()));
    }
    a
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
}

impl MeshView {
    /// The finest level of detail held, at most `lod`, else the coarsest
    /// held above it.
    pub fn lod_section(&self, lod: usize) -> Option<&[u8]> {
        let held = |l: usize| self.header.lods[l].and_then(|r| self.bytes.section(r));
        (0..=lod.min(3)).rev().find_map(held).or_else(|| (lod.min(3) + 1..4).find_map(held))
    }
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

pub struct MeshStreamer {
    entries: FastMap<Uuid, MeshEntry>,
    /// The meshes `update` has something to do for (`MeshEntry::has_work`),
    /// each listed once. It only visits these: a region leaves thousands of
    /// loaded meshes behind, and walking them all at each frame cost 0.13 ms
    /// for good after one visit to a busy region (7,700 meshes).
    todo: Vec<Uuid>,
    by_key: FastMap<u64, Uuid>,
    next_key: u64,
    /// Downloads to rank again, or to drop (no object wants them any more),
    /// told to the fetcher at the next `update`.
    moved: Vec<(u64, f32)>,
    dropped: Vec<u64>,
    cache_dir: PathBuf,
    pub fetching: usize,
    /// Failures written to the log (the first ones, then one in 50).
    logged_failures: u32,
    /// Bumped whenever a mesh's metadata (header, skin) arrives: skeletons
    /// using worn meshes check their joint offsets again.
    pub meta_generation: u64,
    /// The renderer's staging memory, given to the LOD jobs.
    pub staging: Option<Arc<StagingPool>>,
    /// Bytes of mesh assets downloaded, and requests sent (`counts`).
    pub downloaded: u64,
    pub requests: u64,
    /// When `mesh load:` was last written, and the requests it told.
    logged_at: Option<Instant>,
    logged_requests: u64,
    /// The poor levels are replaced by generated ones: what the first
    /// build of a level makes. The other variants of a level are asked for
    /// by the scene (`variant_wanted`).
    pub repair: bool,
    /// The error a generated level may carry (lowest, low, medium, and the
    /// lighter versions of a dense high level), as a fraction of the mesh's
    /// largest dimension (`scene::lod_error_budgets`).
    pub budgets: [f32; BUDGETS],
    /// The same for a rigged mesh worn by an avatar, in metres
    /// (`scene::worn_error_budgets`).
    pub worn_budgets: [f32; BUDGETS],
}

/// The bit of `GeomKey::Mesh::alt` that marks a lighter version of the
/// high level made without the triangles shut inside the mesh's closed
/// shells (`mesh_lod::enclosed`): `SHUT | band` is version `band` of it,
/// and `SHUT` alone the high level as uploaded less those triangles.
/// Drawn only by an object seen from outside its bounding sphere
/// (`SyncCtx::shut`), the one case they cannot be seen in; in a rigged
/// mesh they are those bound to its joints as their shell is. The shells
/// are made of opaque faces alone, and which faces are opaque is the
/// object's (its textures, its materials): the bits above say which set of
/// faces the version was made for (`set_of`).
pub const SHUT: u8 = 4;

/// The sets of opaque faces a mesh has `SHUT` versions for: all its faces,
/// then the faces of the first objects that have some that let the eye
/// through (`MeshStreamer::shell_set`). Each costs a search and its
/// geometries; few meshes are dressed more ways than this in one place.
pub const SHELL_SETS: u8 = 3;

/// Where `GeomKey::Mesh::alt` holds the set of a `SHUT` version.
const SET_SHIFT: u8 = 3;

/// The lighter version `alt` stands for, with or without `SHUT`.
pub fn band_of(alt: u8) -> u8 {
    (alt & 3).min(HIGH_BANDS)
}

/// The set of opaque faces a `SHUT` version was made for (0: all of them).
pub fn set_of(alt: u8) -> u8 {
    if alt & SHUT != 0 {
        (alt >> SET_SHIFT).min(SHELL_SETS - 1)
    } else {
        0
    }
}

/// The versions of set `set` (`set_of`): `SHUT` and its set.
pub fn shut_series(set: u8) -> u8 {
    SHUT | (set.min(SHELL_SETS - 1) << SET_SHIFT)
}

/// What `alt` holds beside its band: `shut_series`, or 0.
pub fn series_of(alt: u8) -> u8 {
    if alt & SHUT != 0 { shut_series(set_of(alt)) } else { 0 }
}

/// Every variant a level may be built in (`GeomKey::Mesh::alt`): as
/// uploaded, the lighter versions, and each of them made with `SHUT` for
/// each set of opaque faces.
pub fn variants() -> impl Iterator<Item = u8> {
    (0..=HIGH_BANDS).chain((0..SHELL_SETS).flat_map(|set| (0..=HIGH_BANDS).map(move |band| band | shut_series(set))))
}

/// In `MeshEntry::wanted_lods` and `building`: level `lod` of variant
/// `alt` (`GeomKey::Mesh::alt`).
fn wanted_code(lod: u8, alt: u8) -> u8 {
    (lod & 3) | ((series_of(alt) | band_of(alt)) << 2)
}

/// `MeshEntry::made`: the four levels, their other variants, the coarser
/// lighter versions of the high level, then its `SHUT` versions, set after
/// set.
const MADE_SLOTS: usize = 8 + HIGH_BANDS as usize - 1 + (HIGH_BANDS as usize + 1) * SHELL_SETS as usize;
/// `MeshEntry::made`: not built yet.
const MADE_NONE: u8 = 0;
/// The uploaded faces of a level the repair looks at: its other variant
/// tries generated ones.
const MADE_UPLOADED: u8 = 1;
/// The uploaded faces, and nothing else to draw: a level the repair leaves
/// alone, or one it tried and kept. For a lighter `SHUT` version, the faces
/// of the `SHUT` variant itself (the high level less its enclosed
/// triangles), which the objects draw instead.
const MADE_SAME: u8 = 2;
/// Generated faces: the other variant is the level as uploaded.
const MADE_GENERATED: u8 = 3;
/// In the slot of the high level's `SHUT` variant, for a set of opaque
/// faces: the mesh has no enclosed triangle there, so that its `SHUT`
/// versions would hold what the others hold. None is built, the objects
/// draw the others.
const MADE_PLAIN: u8 = 4;

fn made_slot(lod: u8, alt: u8) -> usize {
    match (alt & SHUT != 0 && lod & 3 == 3, band_of(alt)) {
        (false, 0) => usize::from(lod & 3),
        (false, 1) => usize::from(lod & 3) + 4,
        // (only the high level has these)
        (false, band) => 8 + usize::from(band) - 2,
        // (the high level's alone, for each set of opaque faces: as
        // uploaded less its enclosed triangles, then its lighter versions)
        (true, band) => 8 + usize::from(HIGH_BANDS) - 1 + usize::from(set_of(alt)) * (usize::from(HIGH_BANDS) + 1) + usize::from(band),
    }
}

/// The error budget of variant `alt` of level `lod` (`MeshStreamer::budgets`).
fn budget_slot(lod: u8, alt: u8) -> usize {
    if lod & 3 == 3 {
        2 + usize::from(band_of(alt).max(1))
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
    /// `SHUT` versions with triangles enclosed in a closed shell, those
    /// triangles, and the time spent looking for them (once a mesh, with
    /// or without).
    pub shut_levels: u64,
    pub shut_triangles: u64,
    pub shut_ms: f64,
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
static SHUT_LEVELS: AtomicU64 = AtomicU64::new(0);
static SHUT_TRIANGLES: AtomicU64 = AtomicU64::new(0);
static SHUT_MICROS: AtomicU64 = AtomicU64::new(0);
static HIGH_KEPT: AtomicU64 = AtomicU64::new(0);
static HIGH_UPLOADED_TRIANGLES: AtomicU64 = AtomicU64::new(0);
static HIGH_DRAWN_TRIANGLES: AtomicU64 = AtomicU64::new(0);
static HIGH_MICROS: AtomicU64 = AtomicU64::new(0);
static WORN_LEVELS: AtomicU64 = AtomicU64::new(0);
static WORN_UPLOADED_TRIANGLES: AtomicU64 = AtomicU64::new(0);
static WORN_DRAWN_TRIANGLES: AtomicU64 = AtomicU64::new(0);
static FROM_CACHE: AtomicU64 = AtomicU64::new(0);

impl MeshStreamer {
    /// At exit: lets go of the loaded meshes without freeing them, as the
    /// system takes the memory back when the process ends (`ObjectStore::
    /// leak_at_exit`; the mesh data were most of the 29-34 s of #2894 and
    /// #3134). The entries save nothing when dropped: the cache files are
    /// written as the meshes arrive.
    pub(crate) fn leak_at_exit(&mut self) {
        std::mem::forget(std::mem::take(&mut self.entries));
        std::mem::forget(std::mem::take(&mut self.by_key));
        self.todo.clear();
    }

    /// `cache_dir` empty: no disk cache (tests, which run in the crate's
    /// folder: a relative `mesh/` wrote cache files among the sources).
    pub fn new(cache_dir: PathBuf) -> Self {
        if !cache_dir.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(cache_dir.join("mesh"));
        }
        MeshStreamer {
            entries: FastMap::default(),
            todo: Vec::new(),
            by_key: FastMap::default(),
            next_key: 1,
            moved: Vec::new(),
            dropped: Vec::new(),
            cache_dir,
            fetching: 0,
            logged_failures: 0,
            meta_generation: 0,
            staging: None,
            downloaded: 0,
            requests: 0,
            logged_at: None,
            logged_requests: 0,
            repair: false,
            // (those of a level of detail factor of 2 on a screen 1080 high)
            budgets: [0.017, 0.0085, 0.0021, 0.00027, 0.00053, 0.0011],
            worn_budgets: [0.075, 0.037, 0.0094, 0.00064, 0.0017, 0.0039],
        }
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
            shut_levels: SHUT_LEVELS.load(Ordering::Relaxed),
            shut_triangles: SHUT_TRIANGLES.load(Ordering::Relaxed),
            shut_ms: SHUT_MICROS.load(Ordering::Relaxed) as f64 / 1e3,
        }
    }

    /// Ask for a LOD of a mesh; geometry arrives later as `JobResult::Geometry`.
    pub fn want(&mut self, id: Uuid, lod: u8) {
        self.want_variant(id, lod, 0);
    }

    /// `want`, of the level (`alt` false) or of its other variant
    /// (`GeomKey::Mesh::alt`).
    pub fn want_variant(&mut self, id: Uuid, lod: u8, alt: u8) {
        let e = self.entries.entry(id).or_default();
        e.repair = self.repair;
        e.wanted_lods.insert(wanted_code(lod, alt));
        if e.stage == Stage::Unwanted {
            e.stage = Stage::ToFetch;
        }
        Self::attend(&mut self.todo, id, e);
    }

    /// Fetch collision blocks only while the build inspector needs them.
    pub fn want_physics(&mut self, id: Uuid, wanted: bool) {
        let e = self.entries.entry(id).or_default();
        e.wanted_physics = wanted;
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

    /// No object uses the mesh any more (the scene let all its geometries
    /// go). Its downloads still waiting for a slot are dropped, as Firestorm
    /// drops pending mesh requests whose volumes are gone; those already
    /// sent end, and are ignored. Wanted again, what is missing is asked
    /// again.
    pub fn unwant(&mut self, id: &Uuid) {
        let Some(e) = self.entries.get_mut(id) else {
            return;
        };
        e.wanted_lods.clear();
        e.wanted_physics = false;
        e.px = 0.0;
        e.own = false;
        for (key, _) in e.inflight.drain(..) {
            self.by_key.remove(&key);
            self.dropped.push(key);
        }
        if matches!(e.stage, Stage::Fetching | Stage::ToFetch) {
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
        })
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
        self.entries.insert(
            id,
            MeshEntry {
                face_count: finest_face_count(&header, &bytes),
                bytes,
                header: Some(header),
                skin,
                stage: Stage::Known,
                local: true,
                plain: true,
                ..Default::default()
            },
        );
        self.meta_generation += 1;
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
            MADE_UPLOADED if lod & 3 == 3 => {
                let band = band_of(generated);
                // a `SHUT` version, when the object may draw one and the
                // mesh has triangles enclosed by its opaque faces (or is
                // not searched yet): it always has something to lose, at
                // full detail too
                let series = Some(series_of(generated))
                    .filter(|&series| series != 0 && e.made(lod, series) != MADE_PLAIN)
                    .unwrap_or(0);
                // (a lighter version that had too little to lose gives way
                // to a finer one of its series)
                let finer = (1..=band).rev().find(|&alt| e.made(lod, alt | series) != MADE_SAME);
                finer.unwrap_or(0) | series
            }
            MADE_UPLOADED => u8::from(generated > 0 && e.made(lod, 1) != MADE_SAME),
            _ => 0,
        }
    }

    /// The set of opaque faces (`set_of`) an object draws mesh `id` with,
    /// when `opaque` of its faces hide what lies behind them (a bit a
    /// face; `u8::MAX`: all of them): the set of exactly those faces, taken
    /// now if one is free, else the one with the most of them and no
    /// other, whose shells this object closes too. None when there is no
    /// such set: the object draws every triangle.
    pub fn shell_set(&self, id: &Uuid, opaque: u8) -> Option<u8> {
        match opaque {
            0 => return None,
            u8::MAX => return Some(0),
            _ => {}
        }
        let e = self.entries.get(id)?;
        let faces = u32::from(opaque);
        for (set, held) in (1u8..).zip(e.shells.iter()) {
            // (filled in order: a free one comes after those taken)
            match held.compare_exchange(0, faces, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return Some(set),
                Err(taken) if taken == faces => return Some(set),
                Err(_) => {}
            }
        }
        (1u8..)
            .zip(e.shells.iter())
            .map(|(set, held)| (set, held.load(Ordering::Relaxed)))
            .filter(|&(_, held)| held & !faces == 0)
            .max_by_key(|&(_, held)| held.count_ones())
            .map(|(set, _)| set)
    }

    /// The opaque faces the shells of variant `alt` of mesh `id` are made
    /// of (`mesh_lod::enclosed`: a bit a face, or `ALL`).
    pub fn shell_faces(&self, id: &Uuid, alt: u8) -> u32 {
        self.entries
            .get(id)
            .map_or(aurora_assets::mesh_lod::enclosed::ALL, |e| e.shell(alt))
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
        if self.entries.remove(id).is_some() {
            self.meta_generation += 1;
        }
    }

    /// Live snapshots can hold large CPU buffers too: release their last
    /// allocation off the frame thread once geometry retirement is safe.
    pub fn retire_local(&mut self, id: &Uuid, jobs: &Jobs) {
        if let Some(entry) = self.entries.remove(id) {
            self.meta_generation += 1;
            jobs.discard(entry);
        }
    }

    pub fn insert_demo_skin(&mut self, id: Uuid, skin: SkinInfo) {
        self.meta_generation += 1;
        self.entries.insert(
            id,
            MeshEntry {
                skin: Some(Arc::new(skin)),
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

    /// Diagnostic: the state of a mesh asset, without requesting it.
    pub fn describe(&self, id: &Uuid) -> String {
        let Some(e) = self.entries.get(id) else {
            return "not requested".into();
        };
        let state = match e.stage {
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
        let mut building: Vec<u8> = e.building.iter().copied().collect();
        building.sort_unstable();
        format!(
            "{state}, {} bytes held, failures {}{retry}, LODs being built {building:?}",
            e.bytes.held(),
            e.failures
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
        let now = Instant::now();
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
                    fetcher.request(Self::request(key, base, &id, range, lane, priority));
                }
            } else {
                fetcher.reprioritise(key, priority);
            }
        }
        let mut todo = std::mem::take(&mut self.todo);
        for id in todo.drain(..) {
            let Some(e) = self.entries.get_mut(&id) else {
                continue;
            };
            e.queued = false;
            // (a block: whatever stops the visit, the mesh is listed again
            // below while it has work left)
            'visit: {
                if e.retry_at.is_some_and(|t| now < t) {
                    break 'visit;
                }
                match e.stage {
                    Stage::New => {
                        e.stage = Stage::Reading;
                        let path = cache_path(&self.cache_dir, &id);
                        // (a failed read is a cache miss: the mesh is downloaded)
                        jobs.spawn_or(
                            move || {
                                let bytes = path
                                    .and_then(|path| crate::cache::read_touch(path).ok())
                                    .and_then(MeshBytes::decode);
                                crate::deep_profile::mesh_cache_read(bytes.is_some());
                                let timer = crate::deep_profile::timer();
                                let arrival = bytes.map(|bytes| Box::new(arrival(bytes, None, true)));
                                crate::deep_profile::mesh_parsed(timer.filter(|_| arrival.is_some()));
                                JobResult::MeshCache { id, arrival }
                            },
                            move || JobResult::MeshCache { id, arrival: None },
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
                    if e.stage == Stage::Known {
                        Self::build(
                            jobs,
                            id,
                            e,
                            rig,
                            self.staging.as_ref(),
                            (self.budgets, self.worn_budgets),
                            &self.cache_dir,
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
                        for range in ranges_to_fetch(&e.bytes, &uncovered, JOIN_GAP) {
                            let key = FETCH_KIND_MESH | self.next_key;
                            self.next_key += 1;
                            self.by_key.insert(key, id);
                            self.requests += 1;
                            e.inflight.push((key, Some(range)));
                            fetcher.request(Self::request(key, base, &id, Some(range), lane, priority));
                        }
                    }
                    Self::build(
                        jobs,
                        id,
                        e,
                        rig,
                        self.staging.as_ref(),
                        (self.budgets, self.worn_budgets),
                        &self.cache_dir,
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
        // arrival beside those of the `texture load:` line)
        if self.requests != self.logged_requests && self.logged_at.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(10)) {
            self.logged_at = Some(now);
            self.logged_requests = self.requests;
            let (ready, fetching, failed) = self.counts();
            let r = Self::repairs();
            log::info!(
                "mesh load: {} requests, {:.1} MB downloaded since the start; {} meshes loaded, {} downloading, {} failed; \
                 levels of detail: {} rebuilt, {} rebuilt for their shape, {} rebuilt for their texture, {} lightened, \
                 {} kept as uploaded \
                 ({} triangles uploaded, {} drawn, {:.0} ms of jobs); \
                 high levels: {} lightened, {} kept as uploaded ({} triangles uploaded, {} drawn, {:.0} ms of jobs); \
                 of all these, worn by avatars: {} levels ({} triangles uploaded, {} drawn); \
                 {} levels taken back from the disk cache; \
                 {} versions without enclosed triangles ({} triangles left out, {:.1} ms looking for them)",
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
                r.shut_levels,
                r.shut_triangles,
                r.shut_ms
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
        cache_dir: &std::path::Path,
    ) {
        if !e.ready() {
            return;
        }
        let Some(header) = e.header.clone() else {
            return;
        };
        let lods: Vec<u8> = e.wanted_lods.iter().copied().filter(|&lod| e.holds_level(lod)).collect();
        for wanted in lods {
            e.wanted_lods.remove(&wanted);
            if !e.building.insert(wanted) {
                continue;
            }
            let (lod, alt) = (wanted & 3, wanted >> 2);
            let max_error = budgets.get(budget_slot(lod, alt)).copied().filter(|_| e.generates(wanted));
            let level = Level {
                lod,
                alt,
                max_error,
                worn_error: worn_budgets.get(budget_slot(lod, alt)).copied().filter(|_| e.worn),
                plain: e.plain,
                made: e.made.clone(),
                enclosed: e.enclosed.clone(),
                shell: e.shell(alt),
                stored: (!cache_dir.as_os_str().is_empty() && max_error.is_some())
                    .then(|| level_cache::path(cache_dir, &id, lod, alt, e.shell(alt)))
                    .flatten(),
                plain_mark: (!cache_dir.as_os_str().is_empty() && max_error.is_some() && lod == 3 && alt & SHUT != 0)
                    .then(|| level_cache::path(cache_dir, &id, 3, series_of(alt), e.shell(alt)))
                    .flatten(),
            };
            let skin = e.skin.clone();
            let header = header.clone();
            let bytes = e.bytes.clone();
            let invalid_lods = Arc::clone(&e.invalid_lods);
            let rig = rig.clone();
            let pool = staging.cloned();
            jobs.spawn_or(
                move || {
                    let timer = crate::deep_profile::timer();
                    let built = build_mesh_lod(id, &level, &bytes, &header, skin, &rig, &invalid_lods, pool.as_deref());
                    crate::deep_profile::mesh_built(timer);
                    built
                },
                move || JobResult::GeometryFailed {
                    key: GeomKey::Mesh { id, lod, alt },
                },
            );
        }
    }

    pub fn on_fetch(&mut self, r: FetchResult, jobs: &Jobs) {
        let Some(id) = self.by_key.remove(&r.key) else {
            return;
        };
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        e.inflight.retain(|(k, _)| *k != r.key);
        match r.data {
            Ok(data) if !data.is_empty() => {
                self.downloaded += data.len() as u64;
                // (parsed by a job: header and skin; the main thread only
                // keeps the bytes, `on_part`)
                let data = Arc::new(data);
                let bytes = if r.offset == 0 && r.status == 200 {
                    MeshBytes::whole(data)
                } else {
                    let mut b = MeshBytes::default();
                    b.add(r.offset as usize, data);
                    b
                };
                let header = e.header.clone();
                let want_skin = e.skin.is_none() && !e.skin_bad;
                jobs.spawn_or(
                    move || {
                        let timer = crate::deep_profile::timer();
                        let arrival = Box::new(arrival(bytes, header, want_skin));
                        crate::deep_profile::mesh_parsed(timer);
                        JobResult::MeshPart { id, arrival }
                    },
                    move || JobResult::MeshPart {
                        id,
                        arrival: Box::new(MeshArrival::invalid("its parse stopped on a panic")),
                    },
                );
            }
            _ => {
                let missing = r.status == 404;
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
        if self.keep(id, a, true) {
            let (Some(e), Some(path)) = (self.entries.get(&id), cache_path(&self.cache_dir, &id)) else {
                return;
            };
            let bytes = e.bytes.clone();
            jobs.kept().spawn(move || {
                let _ = bytes.save(&path);
                JobResult::Done
            });
        }
    }

    /// The disk cache file of a mesh, parsed by its job (None: not there,
    /// or damaged).
    pub fn on_cache(&mut self, id: Uuid, a: Option<MeshArrival>) {
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        if e.stage != Stage::Reading {
            return;
        }
        let kept = a.is_some_and(|a| self.keep(id, a, false));
        if let Some(e) = self.entries.get_mut(&id) {
            if !kept || e.header.is_none() {
                e.stage = Stage::ToFetch;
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
        if let Some(h) = a.header {
            e.header = Some(h);
            self.meta_generation += 1;
        }
        if e.header.is_some() && matches!(e.stage, Stage::Reading | Stage::Fetching | Stage::ToFetch | Stage::Failed) {
            e.stage = Stage::Known;
        }
        match a.skin {
            Some(Ok(s)) => {
                e.skin = Some(Arc::new(s));
                self.meta_generation += 1;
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

    /// (ready, fetching, failed) mesh assets.
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut c = (0, 0, 0);
        for e in self.entries.values() {
            if e.stage == Stage::Fetching || !e.inflight.is_empty() {
                c.1 += 1;
            } else if e.stage == Stage::Known && e.ready() {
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
    /// its next retry.
    fn fail(&mut self, id: Uuid, backoff: Duration, gone: bool) {
        if let Some(e) = self.entries.get_mut(&id) {
            e.failures += 1;
            // (its levels no longer wait for the high level: as uploaded)
            e.plain = true;
            e.gone = gone;
            e.retry_at = Some(Instant::now() + backoff);
            if e.header.is_none() || gone || e.failures > EXPECTED_FAILURES {
                e.stage = Stage::Failed;
            }
            Self::attend(&mut self.todo, id, e);
        }
    }

    /// The GPU device is lost: the builds under way stage into the old
    /// device's pool and are dropped when they come back
    /// (`Staged::is_from`); the levels are built again when asked.
    pub fn gpu_reset(&mut self) {
        self.staging = None;
        for e in self.entries.values_mut() {
            e.building.clear();
        }
    }

    pub fn on_geometry_done(&mut self, id: &Uuid, lod: u8, alt: u8) {
        if let Some(e) = self.entries.get_mut(id) {
            e.building.remove(&wanted_code(lod, alt));
        }
    }
}

/// One geometry a job builds: level `lod` of a mesh, or another variant.
struct Level {
    lod: u8,
    alt: u8,
    /// Generated faces are tried, within this error.
    max_error: Option<f32>,
    /// A mesh worn by an avatar: the error in metres, in place of
    /// `max_error` once its size as worn is known (`worn_fraction`).
    worn_error: Option<f32>,
    /// A mesh that is never repaired (`MeshEntry::plain`).
    plain: bool,
    made: Arc<[AtomicU8; MADE_SLOTS]>,
    /// `MeshEntry::enclosed`.
    enclosed: Arc<[OnceLock<Vec<Vec<u32>>>; SHELL_SETS as usize]>,
    /// A `SHUT` version: the opaque faces its shells are made of
    /// (`MeshEntry::shell`).
    shell: u32,
    /// Its file in the disk cache (`level_cache`), when there is a cache.
    stored: Option<PathBuf>,
    /// A `SHUT` version: the file of the high level's `SHUT` variant for
    /// its set of opaque faces, which says when the mesh has no enclosed
    /// triangle there (`MADE_PLAIN`).
    plain_mark: Option<PathBuf>,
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
fn worn_fraction(faces: &[MeshFace], skin: &SkinInfo, rig: &super::anim::Rig, metres: f32) -> Option<f32> {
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
    // (a mesh without weights: every joint of its skin)
    let all = !carries.contains(&true);
    let mut stretch: Option<f32> = None;
    for (i, name) in skin.joint_names.iter().enumerate() {
        if !all && !carries.get(i).copied().unwrap_or(false) {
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
    (size.is_finite() && size > 0.0 && metres.is_finite()).then(|| (metres / size).clamp(WORN_FRACTIONS.0, WORN_FRACTIONS.1))
}

/// The faces drawn for level `lod`, built from block `actual`: the uploaded
/// ones, or generated ones (then true) when the level has one of the faults
/// `aurora_assets::mesh_lod::repair` looks for and `max_error` allows it.
/// `count`: the first time this geometry is built, which `Repairs` counts,
/// apart too for a mesh worn by an avatar (`worn`).
#[allow(clippy::too_many_arguments)]
fn repaired(
    id: Uuid,
    lod: u8,
    actual: usize,
    bytes: &MeshBytes,
    header: &MeshHeader,
    faces: Vec<MeshFace>,
    max_error: f32,
    (count, worn): (bool, bool),
) -> (Vec<MeshFace>, bool) {
    let (plan, Some(high_block)) = planned(lod, actual, header) else {
        return (faces, false);
    };
    if plan == Plan::Keep {
        return (faces, false);
    }
    let start = Instant::now();
    let uploaded: usize = faces.iter().map(|f| f.indices.len() / 3).sum();
    let mut fault = None;
    let level = if matches!(plan, Plan::Rebuild | Plan::Check) {
        // (the block is held: the level was not built before it came)
        let high = bytes
            .section(high_block)
            .and_then(|section| aurora_assets::decode_mesh_lod(section).ok());
        high.and_then(|high| {
            // too few triangles for the shape; else, with enough of them,
            // the wrong shape, or the wrong texture on the right one
            let sparse = (plan == Plan::Rebuild).then(|| repair::rebuild(&high, uploaded, lod, max_error));
            sparse.flatten().or_else(|| {
                let (level, found) = repair::reshape(&high, &faces, lod, max_error)?;
                fault = Some(found);
                Some(level)
            })
        })
    } else {
        repair::lighten(&faces, max_error)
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
        return (faces, false);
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
    (level.faces, true)
}

fn triangles(faces: &[MeshFace]) -> usize {
    faces.iter().map(|f| f.indices.len() / 3).sum()
}

fn build_mesh_lod(
    id: Uuid,
    level: &Level,
    bytes: &MeshBytes,
    header: &MeshHeader,
    skin: Option<Arc<SkinInfo>>,
    rig: &super::anim::Rig,
    invalid_lods: &AtomicU8,
    pool: Option<&StagingPool>,
) -> JobResult {
    let (lod, alt) = (level.lod, level.alt);
    let key = GeomKey::Mesh { id, lod, alt };
    let Some(actual) = header.actual_lod(lod as usize) else {
        return JobResult::GeometryFailed { key };
    };
    let Some(range) = header.lods.get(actual).copied().flatten() else {
        return JobResult::GeometryFailed { key };
    };
    let Some(section) = bytes.section(range) else {
        return JobResult::GeometryFailed { key };
    };
    match aurora_assets::decode_mesh_lod(section) {
        Ok(faces) => {
            let made = &level.made[made_slot(lod, alt)];
            let faces = match level.max_error {
                Some(max_error) => {
                    let first = made.load(Ordering::Relaxed) == MADE_NONE;
                    let worn = level
                        .worn_error
                        .zip(skin.as_deref())
                        .and_then(|(metres, skin)| worn_fraction(&faces, skin, rig, metres));
                    // (the high level less its enclosed triangles: nothing
                    // else goes, whatever the error of the first lighter
                    // version, whose budget it is asked with)
                    let shut = alt & SHUT != 0 && lod == 3;
                    let exact = shut && band_of(alt) == 0;
                    let max_error = if exact { 0.0 } else { worn.unwrap_or(max_error) };
                    // a mesh known to have no enclosed triangle has no
                    // `SHUT` version (asked for before it was known)
                    let series = series_of(alt);
                    let plain = || {
                        level.made[made_slot(3, series)].store(MADE_PLAIN, Ordering::Relaxed);
                        JobResult::GeometrySame { key }
                    };
                    if shut && level.made[made_slot(3, series)].load(Ordering::Relaxed) == MADE_PLAIN {
                        return plain();
                    }
                    // (a level the header lets pass costs nothing to decide again)
                    let (plan, high_block) = planned(lod, actual, header);
                    let stored = level.stored.as_deref().filter(|_| plan != Plan::Keep);
                    // where `repaired` makes it from
                    let source = if matches!(plan, Plan::Rebuild | Plan::Check) {
                        Source::High
                    } else {
                        Source::Level
                    };
                    let high = || {
                        high_block
                            .and_then(|block| bytes.section(block))
                            .and_then(|section| aurora_assets::decode_mesh_lod(section).ok())
                    };
                    let kept = stored.and_then(|path| match level_cache::load(path, max_error)? {
                        Kept::Uploaded => Some(None),
                        Kept::Made(from, made) if from == source => match from {
                            Source::High => made.faces(&high()?).map(Some),
                            Source::Level => made.faces(&faces).map(Some),
                        },
                        Kept::Made(..) => None,
                    });
                    let (faces, generated) = match kept {
                        Some(kept) => {
                            if first {
                                FROM_CACHE.fetch_add(1, Ordering::Relaxed);
                            }
                            match kept {
                                Some(made) => (made, true),
                                // (the `SHUT` variant kept as uploaded: it
                                // had no enclosed triangle to leave out)
                                None if exact => return plain(),
                                None => (faces, false),
                            }
                        }
                        None => {
                            // a `SHUT` version is made from the high level
                            // less its enclosed triangles (the same vertices:
                            // the disk cache keeps the numbers of the
                            // uploaded ones), looked for once a mesh and a
                            // set of opaque faces, or known from the disk
                            // cache to be none
                            let (faces, enclosed) = if shut {
                                let lists = level.enclosed[usize::from(set_of(alt))].get_or_init(|| {
                                    let none = level
                                        .plain_mark
                                        .as_deref()
                                        .is_some_and(|path| matches!(level_cache::load(path, 0.0), Some(Kept::Uploaded)));
                                    if none {
                                        return vec![Vec::new(); faces.len()];
                                    }
                                    let start = Instant::now();
                                    let lists = aurora_assets::mesh_lod::enclosed::enclosed_triangles(&faces, level.shell);
                                    SHUT_MICROS.fetch_add(start.elapsed().as_micros() as u64, Ordering::Relaxed);
                                    if lists.iter().all(Vec::is_empty)
                                        && let Some(path) = level.plain_mark.as_deref()
                                    {
                                        level_cache::save(path, 0.0, None);
                                    }
                                    lists
                                });
                                match aurora_assets::mesh_lod::enclosed::leave_out(&faces, lists) {
                                    Some(open) => {
                                        let enclosed = triangles(&faces) - triangles(&open);
                                        (open, enclosed)
                                    }
                                    None => return plain(),
                                }
                            } else {
                                (faces, 0)
                            };
                            let uploaded = (stored.is_some() && source == Source::Level).then(|| faces.clone());
                            let (made, generated) = if exact {
                                (faces, true)
                            } else {
                                // (a `SHUT` version with nothing to
                                // simplify holds the faces of the `SHUT`
                                // variant: `MADE_SAME`)
                                repaired(id, lod, actual, bytes, header, faces, max_error, (first, worn.is_some()))
                            };
                            if shut && generated && first {
                                SHUT_LEVELS.fetch_add(1, Ordering::Relaxed);
                                SHUT_TRIANGLES.fetch_add(enclosed as u64, Ordering::Relaxed);
                            }
                            match stored {
                                Some(path) if generated => {
                                    let from = match source {
                                        Source::High => high(),
                                        Source::Level => uploaded,
                                    };
                                    if let Some(from) = from {
                                        level_cache::save(path, max_error, Some((source, &made, &from)));
                                    }
                                }
                                Some(path) => level_cache::save(path, max_error, None),
                                None => {}
                            }
                            (made, generated)
                        }
                    };
                    made.store(if generated { MADE_GENERATED } else { MADE_SAME }, Ordering::Relaxed);
                    if !generated && lod == 3 {
                        // a finer version, within a smaller error, keeps
                        // more triangles still: not worth its job either
                        // (`variant_wanted` would ask for it next)
                        for finer in 1..band_of(alt) {
                            let _ = level.made[made_slot(3, finer | series)].compare_exchange(
                                MADE_NONE,
                                MADE_SAME,
                                Ordering::Relaxed,
                                Ordering::Relaxed,
                            );
                        }
                    }
                    if !generated && alt != 0 {
                        // the level as uploaded, which its first variant
                        // holds (or less its enclosed triangles, which its
                        // `SHUT` variant holds): nothing to draw from this
                        // one, and nothing to send to the GPU
                        // (`variant_wanted` no longer names it)
                        return JobResult::GeometrySame { key };
                    }
                    faces
                }
                None => {
                    // as uploaded: whether the repair would look at it
                    if alt == 0 && made.load(Ordering::Relaxed) == MADE_NONE {
                        let varies = !level.plain && planned(lod, actual, header).0 != Plan::Keep;
                        made.store(if varies { MADE_UPLOADED } else { MADE_SAME }, Ordering::Relaxed);
                    }
                    faces
                }
            };
            // Rigged meshes are shown in bind pose: apply the bind shape matrix
            // (avatar skeleton space). Static meshes keep normalized object space.
            let xform = skin.as_ref().map(|s| s.bind_shape);
            // joints stay mesh-local: the record's skin bindings map them to the
            // owner's skeleton with this mesh's inverse bind matrices
            let map: Option<Vec<u8>> = skin
                .as_ref()
                .filter(|s| !s.joint_names.is_empty())
                .map(|s| (0..s.joint_names.len()).map(|i| i.min(255) as u8).collect());
            JobResult::geometry(key, mesh_to_faces(&faces, xform, map.as_deref()), (1.0, 0.0), pool)
        }
        Err(e) => {
            invalid_lods.fetch_or(1 << actual, Ordering::Relaxed);
            log::debug!("mesh {id} lod {lod}: {e}");
            JobResult::GeometryFailed { key }
        }
    }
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
        }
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
                                JobResult::Material { id, material }
                            },
                            move || JobResult::Material { id, material: None },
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
                // (a failed parse is a material that does not parse)
                jobs.kept().spawn_or(
                    move || {
                        let material = aurora_assets::parse_material_asset(&d).ok();
                        if material.is_some() {
                            let _ = crate::cache::write(path, &d);
                        }
                        JobResult::Material { id, material }
                    },
                    move || JobResult::Material { id, material: None },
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
                if matches!(r.status, 403 | 404) || e.failures >= MATERIAL_ATTEMPTS {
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

    fn failed(key: u64, status: u16) -> FetchResult {
        FetchResult {
            key,
            status,
            complete: true,
            offset: 0,
            data: Err(format!("HTTP {status}")),
            cancelled: false,
        }
    }

    fn mesh_streamer() -> MeshStreamer {
        let mut s = MeshStreamer::new(PathBuf::new());
        s.budgets = [0.02, 0.01, 0.002, 0.0005, 0.001, 0.002];
        s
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
    fn take_part(s: &mut MeshStreamer, jobs: &Jobs, rx: &crossbeam_channel::Receiver<JobResult>) {
        loop {
            match rx.recv_timeout(Duration::from_secs(10)).expect("job result") {
                JobResult::MeshPart { id, arrival } => return s.on_part(id, *arrival, jobs),
                _ => continue,
            }
        }
    }

    fn reply(key: u64, data: &[u8], offset: usize) -> FetchResult {
        FetchResult {
            key,
            status: 206,
            complete: false,
            offset: offset as u64,
            data: Ok(data.to_vec()),
            cancelled: false,
        }
    }

    /// A level left nearly empty is made again from the high level: its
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
            assert!(generated, "level {lod}");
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
                assert_eq!(generated, scrambled, "level {lod}: {before:?}");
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
        let fraction = |faces: &[MeshFace], skin: &SkinInfo, metres: f32| worn_fraction(faces, skin, &rig, metres);
        // a piece 20 cm across, a body 2 m tall
        near(fraction(&[cube(None)], &sized(0.2), 0.00064), 0.0032);
        near(fraction(&[cube(None)], &sized(2.0), 0.00064), 0.00032);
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
                lod: 3,
                alt: 1,
                max_error: Some(0.00053),
                worn_error,
                plain: false,
                made: Arc::default(),
                enclosed: Arc::default(),
                shell: aurora_assets::mesh_lod::enclosed::ALL,
                stored: None,
                plain_mark: None,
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

    /// A level that differs has two geometries. The one built first follows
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
            let wanted = wanted_code(lod, alt);
            let level = Level {
                lod,
                alt,
                max_error: e.generates(wanted).then_some(s.budgets[budget_slot(lod, alt)]),
                worn_error: None,
                plain: e.plain,
                made: e.made.clone(),
                enclosed: e.enclosed.clone(),
                shell: e.shell(alt),
                stored: None,
                plain_mark: None,
            };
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
            // an opaque object asks for the version without enclosed
            // triangles, at full detail too: this mesh has none, nothing is
            // built and it draws what the others draw
            assert_eq!(s.variant_wanted(&id, 3, HIGH_BANDS | SHUT), HIGH_BANDS | SHUT);
            assert_eq!(s.variant_wanted(&id, 3, SHUT), SHUT);
            assert_eq!(build_level(&mut s, id, 3, HIGH_BANDS | SHUT), 0);
            assert_eq!(s.variant_wanted(&id, 3, HIGH_BANDS | SHUT), HIGH_BANDS);
            assert_eq!(s.variant_wanted(&id, 3, SHUT), 0);
            // (asked for before that was known: nothing either)
            assert_eq!(build_level(&mut s, id, 3, SHUT), 0);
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
        // a mesh with enclosed triangles always has its versions without
        // them, the high level as uploaded less those included; a lighter
        // one that had nothing more to lose gives way to a finer one of
        // them, down to that one
        s.entries[&on].made[made_slot(3, SHUT)].store(MADE_NONE, Ordering::Relaxed);
        assert_eq!(s.variant_wanted(&on, 3, HIGH_BANDS | SHUT), HIGH_BANDS | SHUT);
        assert_eq!(s.variant_wanted(&on, 3, SHUT), SHUT);
        s.entries[&on].made[made_slot(3, SHUT)].store(MADE_GENERATED, Ordering::Relaxed);
        s.entries[&on].made[made_slot(3, HIGH_BANDS | SHUT)].store(MADE_SAME, Ordering::Relaxed);
        assert_eq!(s.variant_wanted(&on, 3, HIGH_BANDS | SHUT), (HIGH_BANDS - 1) | SHUT);
        for band in 1..=HIGH_BANDS {
            s.entries[&on].made[made_slot(3, band | SHUT)].store(MADE_SAME, Ordering::Relaxed);
        }
        assert_eq!(s.variant_wanted(&on, 3, HIGH_BANDS | SHUT), SHUT);
        assert_eq!(s.variant_wanted(&on, 3, 1 | SHUT), SHUT);
        assert_eq!(s.variant_wanted(&on, 3, SHUT), SHUT);
        // (the others are for the objects that may not draw these)
        assert_eq!(s.variant_wanted(&on, 3, HIGH_BANDS), 0);
        // each set of opaque faces has its own: the first objects with
        // faces the eye goes through take the sets left, and one with
        // those faces and more draws the versions of the nearest set
        assert_eq!((s.shell_set(&on, u8::MAX), s.shell_set(&on, 0)), (Some(0), None));
        assert_eq!((s.shell_set(&on, 0b0011), s.shell_set(&on, 0b0001)), (Some(1), Some(2)));
        assert_eq!((s.shell_set(&on, 0b0011), s.shell_set(&on, 0b0111)), (Some(1), Some(1)));
        assert_eq!((s.shell_set(&on, 0b0101), s.shell_set(&on, 0b0100)), (Some(2), None));
        let other = shut_series(1);
        assert_eq!(s.variant_wanted(&on, 3, HIGH_BANDS | other), HIGH_BANDS | other);
        s.entries[&on].made[made_slot(3, other)].store(MADE_PLAIN, Ordering::Relaxed);
        assert_eq!(s.variant_wanted(&on, 3, HIGH_BANDS | other), 0);
        assert_eq!(s.variant_wanted(&on, 3, HIGH_BANDS | SHUT), SHUT);
        s.fail(on, Duration::ZERO, false);
        assert!(s.variant_wanted(&on, 2, 0) == 0 && !s.level_replaced(&on, 2));
    }

    /// Each variant of each level has a slot of its own, and its budget.
    #[test]
    fn every_variant_has_its_slot_and_budget() {
        let mut slots = std::collections::HashSet::new();
        for lod in 0..4u8 {
            let alts: Vec<u8> = if lod == 3 { variants().collect() } else { vec![0, 1] };
            for alt in alts {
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
        // a version without enclosed triangles has its band's error
        assert_eq!(budget_slot(3, 2 | SHUT), budget_slot(3, 2));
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
            assert!(generated);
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
            assert!(generated);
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
            lod: 1,
            alt: 0,
            max_error: None,
            worn_error: None,
            plain: true,
            made: Arc::default(),
            enclosed: Arc::default(),
            shell: aurora_assets::mesh_lod::enclosed::ALL,
            stored: None,
            plain_mark: None,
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
        s.on_cache(id, None);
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
        assert!(s.entries[&id].building.contains(&1));
        assert_eq!(s.requests, 2);

        // near: the whole asset in one request
        let near = Uuid::from_u128(2);
        s.want(near, 3);
        s.update(&jobs, &fetcher, CAP, &rig);
        s.on_cache(near, None);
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
    fn idle_fetcher() -> (tokio::runtime::Runtime, Fetcher) {
        let rt = tokio::runtime::Builder::new_current_thread().build().expect("runtime");
        let (fetcher, _results) = Fetcher::new(rt.handle(), reqwest::Client::new(), 1, Default::default());
        (rt, fetcher)
    }

    const CAP: Option<&str> = Some("https://assets.example/cap");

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
        s.on_cache(id, None);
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
        assert!(s.entries[&loaded].building.contains(&1));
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
    fn rigged_asset(lib: &crate::scene::avatar::AvatarLibrary) -> Vec<u8> {
        let mut model = crate::demo::auto_hover::rigged_model(lib);
        model.normalize().expect("model");
        aurora_assets::import_mesh::encode::asset(
            &[None, None, None, Some(model)],
            None,
            &aurora_assets::import_mesh::process::Physics::default(),
            aurora_assets::import_mesh::encode::Options {
                skin: true,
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

    #[test]
    fn a_mesh_that_failed_again_and_again_still_arrives() {
        let (jobs, rx) = Jobs::new();
        let (_rt, fetcher) = idle_fetcher();
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let asset = rigged_asset(&lib);
        let mut s = mesh_streamer();
        let id = Uuid::from_u128(1);
        // (403: what the fetcher does not retry itself)
        for _ in 0..=EXPECTED_FAILURES {
            let key = mesh_fetching(&mut s, id);
            s.on_fetch(failed(key, 403), &jobs);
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
