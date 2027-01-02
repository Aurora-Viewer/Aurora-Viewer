// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/avatar/avatarSkinV.glsl,
//   newview/llskinningutil.cpp, newview/llskinningutil.h, llmath/llvolume.cpp,
//   llmath/llvolume.h,
//   newview/app_settings/shaders/class1/deferred/materialV.glsl
//     Copyright (C) 2007-2015, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llvovolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Background work (rayon) and its results.

mod vertices;
use aurora_mesh::build::{Bounds as MeshBounds, Shared as MeshSetup};
use vertices::mesh_vertices;
pub(crate) use vertices::vertex_mode_name;

use super::GeomKey;
use super::animesh::JointBounds;
use super::picking::PickFace;
use aurora_render::{SkinVertex, StagedMesh, StagingPool, Vertex};
use crossbeam_channel::{Receiver, Sender};
use glam::Vec3;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlphaKind {
    #[default]
    Opaque,
    Mask,
    Blend,
}

pub struct SculptMap {
    pub width: u32,
    pub height: u32,
    pub components: u8,
    pub pixels: Vec<u8>,
}

pub use aurora_mesh::build::Geometry as FaceGeom;

pub type FaceData = Option<FaceGeom>;

/// Where a face's data waits for the GPU.
pub enum FaceUpload {
    /// Written into the renderer's staging memory by the job: the main
    /// thread only records the copies.
    Staged(StagedMesh),
    /// Kept in memory for a main-thread write (staging memory full, or a
    /// geometry built on the main thread).
    Memory(FaceGeom),
}

impl FaceUpload {
    pub(super) fn counts(&self) -> (u32, u32) {
        match self {
            Self::Staged(s) => (s.vertex_count, s.index_count),
            Self::Memory(g) => (g.vertices.len() as u32, g.indices.len() as u32),
        }
    }
}

/// A built geometry with everything the main thread would otherwise
/// compute when it arrives: the picking copy of its triangles, the bounds
/// of its skinned vertices per joint, and its vertex data staged for the
/// GPU when the renderer's staging memory has room.
pub struct PreparedGeom {
    /// Mesh build that owns this result, including while it waits for
    /// staging or upload. Zero for geometry outside the mesh streamer.
    pub mesh_build: u64,
    /// A cached high variant delivered instead of the original during first placement.
    pub first_high: u8,
    pub faces: Vec<Option<FaceUpload>>,
    /// None only for mesh jobs started before staging was available.
    pub(super) skin_slots: Option<Box<[(usize, aurora_render::SkinSlotSample)]>>,
    pub min: Vec3,
    pub max: Vec3,
    pub joint_bounds: Vec<JointBounds>,
    pub pick_faces: Vec<Option<PickFace>>,
}

/// A joint is one byte in the parallel stream. Keep each box in two
/// vectors and use their fourth lanes to mark boxes that received a point.
fn skin_joint_bounds(faces: &[FaceData]) -> Vec<JointBounds> {
    use glam::Vec4;
    if !faces.iter().flatten().any(|f| f.skin.is_some()) {
        return Vec::new();
    }
    let mut boxes = [(Vec4::splat(f32::INFINITY), Vec4::splat(f32::NEG_INFINITY)); 256];
    for f in faces.iter().flatten() {
        if let Some(skin) = &f.skin {
            for (v, s) in f.vertices.iter().zip(skin) {
                let p = Vec3::from_array(v.pos).extend(1.0);
                for (&joint, &w) in s.joints.iter().zip(&s.weights) {
                    if w != 0 {
                        let (lo, hi) = &mut boxes[joint as usize];
                        // Vec3 takes the second operand on ties and unordered
                        // comparisons: what is not a number leaves the box as
                        // it was. SSE does too, other SIMD min/max can differ.
                        if cfg!(target_feature = "sse2") {
                            *lo = p.min(*lo);
                            *hi = p.max(*hi);
                        } else {
                            *lo = Vec4::select(p.cmplt(*lo), p, *lo);
                            *hi = Vec4::select(p.cmpgt(*hi), p, *hi);
                        }
                    }
                }
            }
        }
    }
    boxes
        .into_iter()
        .enumerate()
        .filter_map(|(joint, (lo, hi))| {
            (hi.w == 1.0).then_some(JointBounds {
                joint: joint as u8,
                min: lo.truncate(),
                max: hi.truncate(),
            })
        })
        .collect()
}

/// A cache-friendly triangle order can still jump between distant parts
/// of both vertex streams, particularly after welding a scattered asset.
/// Sample 16 short runs so well-ordered clothes pay no full scan or copy.
fn scattered_indices(indices: &[u16]) -> bool {
    if indices.len() < 8192 {
        return false;
    }
    let mut jumps = 0;
    for run in indices.chunks(indices.len().div_ceil(16)) {
        jumps += run.windows(2).take(64).filter(|p| p[0].abs_diff(p[1]) > 1024).count();
    }
    jumps >= 16 * 64 / 4
}

/// The two-influence shader reads a pair. A pair spread over three or
/// four slots can use the same path. Preserve the first slot and the
/// order of every nonzero term, including for motion and picking.
fn pack_skin_pairs(skin: &mut [SkinVertex]) {
    for s in skin {
        let [_, y, z, w] = s.weights;
        if y == 0 && (z != 0) != (w != 0) {
            let other = if z != 0 { 2 } else { 3 };
            s.weights.swap(1, other);
            s.joints.swap(1, other);
        }
    }
}

/// Number vertices in order of first use. Never change which corner gets
/// which attributes, the order of the triangles (including blended ones),
/// or the split vertices along a seam. The body uses vertex-indexed morph
/// tables, so only uploaded mesh assets are eligible. Return the original
/// indices for picking when the GPU needs its own numbering.
fn localize_skin_vertices(face: &mut FaceGeom) -> Option<Vec<u16>> {
    let FaceGeom { vertices, indices, skin } = face;
    let skin = skin.as_mut()?;
    let n = vertices.len();
    // On small faces both streams are cheap to fetch even when scattered.
    // At 6,144 vertices they already occupy 216 KiB between them.
    if !(6144..=65536).contains(&n)
        || skin.len() != n
        || !scattered_indices(indices)
        || indices.iter().copied().max().is_some_and(|i| usize::from(i) >= n)
    {
        return None;
    }
    // 65535 is a valid vertex, including in the output.
    let mut remap = vec![u32::MAX; n];
    let mut ordered = Vec::with_capacity(n);
    let mut weights = Vec::with_capacity(n);
    // Two different index streams are needed here. Copy sequentially and
    // renumber in place, keeping the scatter loop off freshly allocated pages.
    let original = indices.clone();
    for index in indices {
        let i = usize::from(*index);
        if remap[i] == u32::MAX {
            remap[i] = ordered.len() as u32;
            ordered.push(vertices[i]);
            weights.push(skin[i]);
        }
        *index = remap[i] as u16;
    }
    if ordered.len() < n {
        for (i, &id) in remap.iter().enumerate() {
            if id == u32::MAX {
                ordered.push(vertices[i]);
                weights.push(skin[i]);
            }
        }
    }
    *vertices = ordered;
    *skin = weights;
    Some(original)
}

impl PreparedGeom {
    /// Every face staged was staged in `pool`: false for data of a GPU
    /// device lost since (app/gpu_recovery.rs); faces kept in memory are
    /// always good.
    pub fn staged_in(&self, pool: Option<&StagingPool>) -> bool {
        self.faces.iter().flatten().all(|f| match f {
            FaceUpload::Staged(s) => pool.is_some_and(|pool| s.data.is_from(pool)),
            FaceUpload::Memory(_) => true,
        })
    }

    /// `pick`: keep a copy of the triangles for ray picking (not for the
    /// avatar's own body parts).
    pub fn new(faces: Vec<FaceData>, min: Vec3, max: Vec3, pick: bool, pool: Option<&StagingPool>) -> Self {
        Self::prepare(faces, min, max, pick, pool, false)
    }

    pub(super) fn mesh(faces: Vec<FaceData>, min: Vec3, max: Vec3, pool: Option<&StagingPool>) -> Self {
        Self::prepare(faces, min, max, true, pool, true)
    }

    fn prepare(mut faces: Vec<FaceData>, min: Vec3, max: Vec3, pick: bool, pool: Option<&StagingPool>, mesh: bool) -> Self {
        let joint_bounds = skin_joint_bounds(&faces);
        let mut pick_faces = Vec::with_capacity(if pick { faces.len() } else { 0 });
        let policy = pool.and_then(StagingPool::skin_slot_weights);
        let mut skin_slots = Vec::new();
        for (face_index, face) in faces.iter_mut().enumerate() {
            let Some(f) = face else {
                if pick {
                    pick_faces.push(None);
                }
                continue;
            };
            // Picking and joint bounds use the input numbering. Only
            // the GPU copy uses the new numbering.
            let pick_vertices = pick.then(|| {
                (
                    f.vertices.iter().map(|v| v.pos).collect(),
                    f.vertices.iter().map(|v| v.uv).collect(),
                )
            });
            let own_normals = pick && f.skin.is_none() && aurora_render::own_normals(&f.vertices, &f.indices);
            let mut original = None;
            if mesh && let Some(skin) = &mut f.skin {
                pack_skin_pairs(skin);
                if legacy_triangle_order() {
                    original = localize_skin_vertices(f);
                }
                // The staging copy and the table use the same final vertex numbering.
                if let Some(policy) = policy
                    && let Some(skin) = f.skin.as_deref()
                    && skin.len() == f.vertices.len()
                    && let Some(table) = policy.prepare(skin, &f.indices)
                {
                    skin_slots.push((face_index, table));
                }
            }
            // in the GPU's numbering, so after the renumbering above
            let worn = (mesh && super::worn_motion::keep_sources())
                .then_some(f.skin.as_ref())
                .flatten()
                .map(|skin| {
                    Box::new(super::worn_motion::WornSource {
                        positions: f.vertices.iter().map(|v| v.pos).collect(),
                        skin: skin.clone(),
                        indices: f.indices.clone(),
                    })
                });
            if let Some((positions, uvs)) = pick_vertices {
                // In the usual case the picker can take the index vector
                // after the GPU copy. Only a renumbered face has two lists.
                pick_faces.push(Some(PickFace {
                    own_normals,
                    worn,
                    ..PickFace::new(positions, uvs, original.unwrap_or_default())
                }));
            }
        }
        // Upload all material faces together when they fit. This does
        // not combine their draw calls or change any material slots.
        let asked = std::time::Instant::now();
        let mut together = pool
            .filter(|_| mesh && !mesh_pool_closing())
            .and_then(|pool| StagedMesh::together(pool, &faces));
        if let Some(batch) = &together {
            super::texture_trace::mesh_staged(asked, batch.iter().any(Option::is_some));
        }
        let faces = faces
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                let mut f = f?;
                let staged = if let Some(batch) = &mut together {
                    batch[i].take()
                } else {
                    // After the final save no frames can return staging
                    // chunks. Avoid a separate timeout per remaining face.
                    let asked = std::time::Instant::now();
                    let one = pool
                        .filter(|_| !mesh_pool_closing())
                        .and_then(|pool| StagedMesh::new(pool, &f.vertices, f.skin.as_deref(), &f.indices));
                    super::texture_trace::mesh_staged(asked, one.is_some());
                    one
                };
                if let Some(Some(face)) = pick_faces.get_mut(i)
                    && face.indices.is_empty()
                {
                    face.indices = if staged.is_some() {
                        std::mem::take(&mut f.indices)
                    } else {
                        f.indices.clone()
                    };
                }
                Some(match staged {
                    Some(staged) => FaceUpload::Staged(staged),
                    None => FaceUpload::Memory(f),
                })
            })
            .collect();
        PreparedGeom {
            mesh_build: 0,
            first_high: 0,
            faces,
            skin_slots: (!mesh || pool.is_some()).then(|| skin_slots.into_boxed_slice()),
            min,
            max,
            joint_bounds,
            pick_faces,
        }
    }

    /// Every staged face can be copied (no job still writes in its chunk).
    pub fn ready(&self) -> bool {
        self.faces
            .iter()
            .flatten()
            .all(|f| !matches!(f, FaceUpload::Staged(s) if !s.data.ready()))
    }
}

pub enum JobResult {
    Geometry {
        key: GeomKey,
        geom: PreparedGeom,
        /// LLVolume::getSurfaceArea (sculpts; 1 otherwise).
        area: f32,
        /// The swept grid's area of prims and sculpts (surface_area.rs).
        grid_area: f32,
    },
    GeometryFailed {
        key: GeomKey,
        build: u64,
    },
    /// The generated variant of a mesh level was tried and the level kept
    /// as uploaded (`meshes::build_mesh_lod`): the other geometry of the
    /// level holds these faces already, nothing is uploaded a second time.
    GeometrySame {
        key: GeomKey,
        build: u64,
    },
    /// An optional follow-up did not start. Release its reservation
    /// and queue it again only if the geometry is still pending.
    GeometryDeferred {
        key: GeomKey,
        build: u64,
    },
    /// A lighter version of a mesh's high level was tried from the disk
    /// cache alone while the scene loads, and none is kept there
    /// (`meshes::MeshEntry::tries_kept`): nothing was made.
    GeometryNotKept {
        key: GeomKey,
        build: u64,
    },
    Texture {
        id: Uuid,
        discard: u8,
        /// Bytes of the file it was made from (`texture_early::Picture`).
        from: usize,
        /// Levels kept in memory (all of them unless `staged`).
        mips: Vec<(u32, u32, Vec<u8>)>,
        /// The chain written into the renderer's staging memory by the job.
        staged: Option<aurora_render::StagedTexture>,
        alpha: AlphaKind,
        /// The image has an alpha channel (2 or 4 components), whatever its values.
        alpha_channel: bool,
        pick_mask: Option<super::textures::PickMask>,
        /// The pixels that a shape takes, and whether they are those of the
        /// whole file (`textures::handed`).
        sculpt: Option<(Arc<SculptMap>, bool)>,
    },
    /// What a worker made of a texture of `epoch` (`Entry::epoch`): its
    /// `Texture` or its `TextureFailed`.
    TextureMade {
        id: Uuid,
        epoch: u32,
        made: Box<JobResult>,
    },
    TextureFailed {
        id: Uuid,
        /// A failed retry records the source before the frame gets the result.
        rejection: Option<super::textures::RejectedSource>,
    },
    /// A derived normal, fully prepared and staged on the worker. Its slot
    /// stays stable across progressive updates; epoch rejects old source jobs.
    LegacyBump {
        id: Uuid,
        epoch: u32,
        revision: super::textures::PreviewRevision,
        discard: u8,
        size: Option<(u32, u32)>,
        staged: Option<aurora_render::StagedTexture>,
        mips: Vec<(u32, u32, Vec<u8>)>,
    },
    /// The record of a texture in the disk cache gives nothing
    /// (`texture_pack.rs`): it is made from its file.
    TextureLost {
        id: Uuid,
        why: super::texture_pack::Missed,
    },
    /// The JPEG 2000 data of a texture read from the disk cache (none: not
    /// there).
    TextureCache {
        id: Uuid,
        data: Option<Vec<u8>>,
        complete: bool,
    },
    /// A provisional picture is made of a download on its way
    /// (texture_arrival.rs); a worker took one that is whole, or gives it
    /// back to the frame.
    TextureGrows(Box<super::textures::Grows>),
    TextureArrived(Box<super::textures::Arrived>),
    TextureReply(Box<aurora_net::FetchResult>),
    /// A mesh's disk cache file, parsed (None: not there, or damaged).
    MeshCache {
        id: Uuid,
        /// `MeshStreamer::grid` when it was asked for.
        grid: u32,
        arrival: Option<Box<super::meshes::MeshArrival>>,
    },
    /// Bytes of a mesh downloaded, parsed.
    MeshPart {
        id: Uuid,
        arrival: Box<super::meshes::MeshArrival>,
    },
    Material {
        id: Uuid,
        /// `MaterialStreamer::grid` when it was asked for.
        grid: u32,
        material: Option<aurora_assets::PbrMaterial>,
    },
    /// Work whose result was delivered through another channel.
    Done,
}

/// Start of a thread that works beside the frame, for later (saves, writes, housekeeping): below
/// normal priority, and off the cores kept for the frame (sys_probe/cores.rs).
pub(crate) fn background_pool_thread() {
    below_normal_priority();
    crate::sys_probe::cores::register_background_thread();
}

/// The most workers that are at normal priority: PCs of up to twelve logical processors.
const FEW: usize = 10;

/// Start of a worker of the pool, which makes what the scene waits for (textures, meshes, poses).
/// Where there are only a few `workers`, on Windows, they are at normal priority, level with the
/// other programs and one step behind the frame's threads (frame_priority.rs). One step below
/// normal, as they all were before those were raised, two of them only had what the whole PC left:
/// on two cores that other programs kept busy each waited for a processor nearly half of the time,
/// its texture half made. On four logical processors, two of them taken by other programs, half of
/// the demo's arrival is there after 4.5 s instead of 7.5, all of it after 8.8 instead of 11.7, and
/// the frames are as short (2026-12-25).
///
/// What a frame waits for must not be at normal priority then: it would wait for a processor behind
/// them. The sea's maps were (water_fft.rs, `OceanThreads`): one frame in ten took 27 ms or more.
///
/// Many of them stay below normal: they would fill the PC, and the threads of the card's driver,
/// which are at normal priority, would wait for a processor behind them (one time in a hundred
/// 14 ms late beside 22 workers on a busy PC, instead of 0.5; beside 6 or 10, 0.5 as before).
/// What has to be on time among our own threads is one step above (the voice, `main.rs`): a
/// thread at normal priority that wakes up by itself every 10 ms is then 7 ms late.
fn worker_thread(workers: usize) {
    if !beside_the_others(workers) {
        below_normal_priority();
    }
    crate::sys_probe::cores::register_background_thread();
}

/// Never where the frame's threads are at normal priority themselves
/// (`AURORA_FRAME_PRIORITY=normal`, Linux). `AURORA_JOBS_PRIORITY=normal` or `below` to compare.
fn beside_the_others(workers: usize) -> bool {
    static ASKED: std::sync::LazyLock<Option<bool>> = std::sync::LazyLock::new(|| {
        let asked = std::env::var("AURORA_JOBS_PRIORITY").ok()?;
        match asked.trim() {
            "normal" => Some(true),
            "below" => Some(false),
            _ => None,
        }
    });
    cfg!(windows) && aurora_render::frame_priority::raised() && ASKED.unwrap_or(workers <= FEW)
}

/// What nobody waits for gives way to the frame, to the workers and to the other programs.
/// Idle cores still go to it.
pub(crate) fn below_normal_priority() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        // SAFETY: `GetCurrentThread` returns the calling thread's
        // pseudo-handle, always valid for it; `SetThreadPriority` only
        // reads that handle and an integer.
        unsafe {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
    }
    // Linux: the nice value is per thread there, and the scheduler shares
    // the cores by weight rather than by strict priority as Windows does
    // (a step of nice is ~1.25× less weight). +10 over the nice the thread
    // was created with leaves it about a tenth of a frame thread's weight
    // (110 / 1024): "frame first", without starving the decodes (the
    // AURORA_DEMO_STREAM arrival loads in the same time).
    // Lowering needs no privilege, unlike the frame's raise, which Linux
    // leaves out (frame_priority.rs). With the default autogroups the nice
    // value only weighs threads of the same session: the jobs give way to
    // the viewer's own frame threads, not to other programs. A renice of the
    // process by gamemode, which comes after the start, may undo or shift it.
    #[cfg(target_os = "linux")]
    // SAFETY: `gettid` has no precondition; `getpriority` and
    // `setpriority` only read integers, for the calling thread's own id.
    unsafe {
        let tid = libc::gettid() as libc::id_t;
        let nice = libc::getpriority(libc::PRIO_PROCESS, tid);
        libc::setpriority(libc::PRIO_PROCESS, tid, (nice + 10).min(19));
    }
}

impl JobResult {
    pub(super) fn mesh_geometry(
        key: GeomKey,
        build: u64,
        first_high: u8,
        (faces, min, max): (Vec<FaceData>, Vec3, Vec3),
        pool: Option<&StagingPool>,
    ) -> Self {
        let mut geom = PreparedGeom::mesh(faces, min, max, pool);
        geom.mesh_build = build;
        geom.first_high = first_high;
        JobResult::Geometry {
            key,
            geom,
            area: 1.0,
            grid_area: 0.0,
        }
    }

    /// A geometry built by a job, prepared for the GPU on the job's thread.
    pub fn geometry(
        key: GeomKey,
        (faces, min, max): (Vec<FaceData>, Vec3, Vec3),
        (area, grid_area): (f32, f32),
        pool: Option<&StagingPool>,
    ) -> Self {
        let geom = match key {
            GeomKey::AvatarPart(_) | GeomKey::AvatarMorph { .. } => PreparedGeom::new(faces, min, max, false, pool),
            _ => PreparedGeom::new(faces, min, max, true, pool),
        };
        JobResult::Geometry {
            key,
            geom,
            area,
            grid_area,
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: `execute` runs its work on the calling thread: on a loaded CI
    /// runner a UI test could wait more than 5 s for its preview job.
    static EXECUTE_INLINE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: run what `Jobs::execute` is given on this thread, synchronously,
/// until the guard is dropped (a harness run with one test thread reuses it).
#[cfg(test)]
#[must_use]
pub fn execute_inline_on_this_thread() -> ExecuteInline {
    EXECUTE_INLINE.set(true);
    ExecuteInline
}

#[cfg(test)]
pub struct ExecuteInline;

#[cfg(test)]
impl Drop for ExecuteInline {
    fn drop(&mut self) {
        EXECUTE_INLINE.set(false);
    }
}

#[derive(Clone)]
pub struct Jobs {
    tx: Sender<JobResult>,
    pub in_flight: Arc<AtomicUsize>,
    /// Background pool, apart from the global one used by the frame
    /// (the parallel loops of frame_par.rs): a frame never waits behind a
    /// JPEG 2000 decode or a disk read.
    pool: Arc<rayon::ThreadPool>,
    /// One texture decode can progress while mesh builds occupy a small
    /// pool. Shared by all clones, created only on the first busy arrival.
    texture_worker: Arc<OnceLock<Option<TextureWorker>>>,
    /// One large level can spend seconds in MikkTSpace. Keep a small,
    /// bounded queue separate from the workers that decode ordinary meshes.
    large_mesh_worker: Arc<OnceLock<Option<LargeMeshWorker>>>,
    /// Free slots for queued and running picking hierarchies. Shared by
    /// support and hover rays, including every clone of this pool.
    pub(super) pick_slots: Arc<AtomicUsize>,
    /// Admission pause for picking hierarchies (the select-traces
    /// benchmark's saturated round, picking.rs `hold_pick_slots`): while
    /// set, no pick asks for a build, however many slots completed jobs
    /// hand back. Slot accounting itself is untouched.
    pub(super) pick_paused: Arc<AtomicBool>,
    /// With just one worker a batch of disk writes would still stop every
    /// decode. In that case alone give kept batches their own thread.
    save_pool: Arc<rayon::ThreadPool>,
    /// Raw mesh read/merge/write jobs never queue behind decodes or count
    /// as decode demand. Only the scene submits them, including at exit.
    raw: RawWriter,
    /// Generated levels have a separate compression and write queue.
    /// All clones share the same limit.
    mesh_writer: Arc<OnceLock<Option<rayon::ThreadPool>>>,
    mesh_queued: Arc<std::sync::atomic::AtomicU64>,
    /// Dedicated writes must drain at shutdown without using a decode slot.
    mesh_writes: Arc<AtomicUsize>,
    /// What the main thread hands over to be freed (`discard`).
    trash: Sender<Box<dyn Send>>,
    /// All jobs, a batch's dispatcher included, and the workers at the common
    /// work of the textures ([`Self::call_workers`], [`Beside::work_before`]),
    /// which may hold staging memory: waited for at quit
    /// (`finish_with_mesh_saves`). The writes of `raw` and `mesh_writer` have
    /// counts of their own, waited for too. Apart from `in_flight`, which a job
    /// gives back before its result is sent.
    busy: Arc<AtomicUsize>,
    /// Those of `busy` that are not for the workers of `pool`
    /// (`texture_worker`, `large_mesh_worker`, `save_pool`).
    aside: Arc<AtomicUsize>,
    /// Those that call a worker of `pool` to the common work and that none
    /// has begun ([`Self::call_workers`]).
    calls: Arc<AtomicUsize>,
    /// The work that the workers share with the jobs, once there is one.
    common: Arc<OnceLock<Weak<dyn CommonWork>>>,
    /// Set at quit: a result job not started yet goes without running,
    /// unless it was queued through `kept`.
    closing: Arc<AtomicBool>,
    /// Set once no frame is expected again: once a confirmed quit has
    /// drawn its last frame, or at the latest at the start of the shutdown
    /// (before its saves), and with `closing` in any case. A
    /// `run_skipped_at_quit` job not started yet goes without running.
    /// Never cleared: a frame still drawn after it (a teleport that ends
    /// during the logout wait asks for another capture) goes without them.
    frames_over: Arc<AtomicBool>,
}

/// The threads that write downloaded files to the disk cache, apart from the
/// workers of the pool. A new file may take a tenth of a second, however
/// small it is: an antivirus reads it first.
#[derive(Clone)]
pub(super) struct RawWriter {
    threads: Arc<OnceLock<Option<rayon::ThreadPool>>>,
    /// How many there are, once a first file needs them.
    count: usize,
    /// Bytes of the files that wait.
    reserved: Arc<std::sync::atomic::AtomicU64>,
    /// Those files: written before the viewer ends.
    writes: Arc<AtomicUsize>,
    /// Those of them that are meshes.
    meshes: Arc<AtomicUsize>,
}

impl RawWriter {
    const LIMIT: u64 = 48 << 20;

    fn new(workers: usize) -> RawWriter {
        RawWriter {
            threads: Arc::default(),
            count: workers.div_ceil(4).min(4),
            reserved: Arc::default(),
            writes: Arc::default(),
            meshes: Arc::default(),
        }
    }

    /// None: the system could not start them.
    fn threads(&self) -> Option<&rayon::ThreadPool> {
        let start = || {
            rayon::ThreadPoolBuilder::new()
                .num_threads(self.count)
                .thread_name(|i| format!("aurora-mesh-writer-{i}"))
                .start_handler(|_| background_pool_thread())
                .panic_handler(job_stopped)
                .build()
                .map_err(|e| log::warn!("mesh cache writer: {e}; allowing one save at a time"))
                .ok()
        };
        self.threads.get_or_init(start).as_ref()
    }

    fn file(&self, pool: &rayon::ThreadPool, charge: crate::cache::Reservation, save: impl FnOnce() + Send + 'static) {
        pool.spawn_fifo(counted(Busy::new(&self.writes), move || {
            let _charge = charge;
            save();
        }));
    }

    /// Writes the bytes of a downloaded asset later. The worker that calls
    /// it has given what it made of them first (but for a material, which
    /// comes just after): the animations of a crowd once held every worker
    /// of an arrival while they were written, and nobody moved meanwhile.
    /// Only when too many bytes wait, on a disk that does not follow, does
    /// the worker write them itself.
    pub(super) fn keep(&self, path: std::path::PathBuf, bytes: Vec<u8>) {
        let charge = crate::cache::Reservation::claim(&self.reserved, bytes.capacity().saturating_add(4096), Self::LIMIT);
        let save = move || {
            // (the asset is downloaded again at the next visit)
            if let Err(e) = crate::cache::write(&path, &bytes) {
                log::debug!("asset not kept on disk: {e}");
            }
        };
        match self.threads().zip(charge) {
            Some((threads, charge)) => self.file(threads, charge, save),
            None => save(),
        }
    }
}

/// What the workers of the pool have to do.
#[derive(Clone)]
struct Load {
    busy: Arc<AtomicUsize>,
    aside: Arc<AtomicUsize>,
    calls: Arc<AtomicUsize>,
    texture_worker: Arc<OnceLock<Option<TextureWorker>>>,
    workers: usize,
}

impl Load {
    /// Jobs that have a worker of the pool or wait for one.
    fn jobs(&self) -> usize {
        self.busy.load(Ordering::Relaxed).saturating_sub(self.aside.load(Ordering::Relaxed))
    }

    /// Jobs wait for a worker. The calls to the common work that nobody has
    /// answered yet are not such jobs: it does not give way to itself.
    fn others_wait(&self) -> bool {
        self.jobs().saturating_sub(self.calls.load(Ordering::Relaxed)) > self.workers
    }

    /// The part of the workers that the common work has while others wait:
    /// half of them, none of a pool of one, and the one that is lent.
    fn part(&self) -> usize {
        let half = if self.workers > 1 { self.workers.div_ceil(2) } else { 0 };
        half + self.lent()
    }

    /// Workers with nothing to do.
    fn idle(&self) -> usize {
        self.workers.saturating_sub(self.jobs())
    }

    /// One when the texture worker, which is not of the pool, is at work.
    fn lent(&self) -> usize {
        let worker = self.texture_worker.get().and_then(Option::as_ref);
        usize::from(worker.is_some_and(|worker| worker.taken.load(Ordering::Relaxed)))
    }
}

/// What a worker called by [`Jobs::call_workers`] needs of the pool.
pub(super) struct Crew {
    closing: Arc<AtomicBool>,
    load: Load,
    /// This is the thread of [`Jobs::texture_worker`], which no other job
    /// waits for.
    lent: bool,
    /// The thread is in the middle of another job, which waits for it.
    inside: bool,
}

impl Crew {
    /// The quit has begun: nobody takes the results any more.
    pub(super) fn closing(&self) -> bool {
        self.closing.load(Ordering::Relaxed)
    }

    /// Jobs wait for a worker, or this very one is waited for.
    pub(super) fn others_wait(&self) -> bool {
        self.inside || self.load.others_wait()
    }

    /// How many may stay at the common work while others wait: half of the
    /// pool, and none when that is its only worker, which gives its place
    /// and is called again. The texture worker stays, and nobody leaves
    /// because of it.
    pub(super) fn share(&self) -> usize {
        match () {
            () if self.lent => usize::MAX,
            () if self.inside => 0,
            () => self.load.part(),
        }
    }

    /// Workers with nothing to do.
    pub(super) fn idle(&self) -> usize {
        self.load.idle()
    }
}

/// A work that the workers of the pool share with the jobs (the decodes that
/// wait, decode_queue.rs). They come when they are called and leave when
/// others wait ([`Crew`]). A call waits for its turn among the jobs, so each
/// worker also looks there before its next job, and goes first when the
/// common work has less than its part of them.
pub(super) trait CommonWork: Send + Sync {
    /// Something waits there with fewer than `part` workers at it: this one
    /// is counted in.
    fn take_in(&self, part: usize) -> bool;
    /// What a worker that was counted in does.
    fn help(self: Arc<Self>, crew: &Crew);
}

/// What a worker of the pool needs to go to the common work by itself.
#[derive(Clone)]
struct Beside {
    common: Arc<OnceLock<Weak<dyn CommonWork>>>,
    load: Load,
    in_flight: Arc<AtomicUsize>,
    closing: Arc<AtomicBool>,
}

thread_local! {
    /// Set on the workers of the pool, and on no other thread.
    static BESIDE: RefCell<Option<Beside>> = const { RefCell::new(None) };
    /// Jobs that this thread is at: more than one when a job waits for a
    /// parallel loop of its own (rayon's `join`) and the thread runs others
    /// meanwhile, inside it.
    static AT_JOBS: Cell<usize> = const { Cell::new(0) };
}

/// This thread is at a job until this is dropped.
struct AtAJob;

impl AtAJob {
    fn new() -> Self {
        AT_JOBS.set(AT_JOBS.get() + 1);
        Self
    }
}

impl Drop for AtAJob {
    fn drop(&mut self) {
        AT_JOBS.set(AT_JOBS.get() - 1);
    }
}

impl Beside {
    /// The common work, when this worker, which is about to begin a job, goes
    /// there first.
    fn first() -> Option<(Beside, Arc<dyn CommonWork>)> {
        if AT_JOBS.get() > 0 {
            return None;
        }
        BESIDE.with_borrow(|beside| {
            let beside = beside.as_ref()?;
            let common = beside.common.get()?.upgrade()?;
            let goes = !beside.closing.load(Ordering::Relaxed) && common.take_in(beside.load.part());
            goes.then(|| (beside.clone(), common))
        })
    }

    /// `job`: the one that this worker gives back to the pool meanwhile.
    /// Counted in before that: once the quit has seen no job left, none
    /// comes.
    fn work_before(self, common: Arc<dyn CommonWork>, job: impl FnOnce() + Send + 'static) {
        let _counted = (Busy::new(&self.load.busy), Busy::new(&self.in_flight), AtAJob::new());
        rayon::spawn(job);
        let crew = Crew {
            closing: self.closing,
            load: self.load,
            lent: false,
            inside: false,
        };
        common.help(&crew);
    }
}

struct TextureWorker {
    pool: rayon::ThreadPool,
    taken: Arc<AtomicBool>,
}

const LARGE_MESH_LIMIT: usize = 4;
const LARGE_MESH_BYTES: usize = 8 << 20;
const LARGE_MESH_THREAD: &str = "aurora-large-mesh";

fn isolate_large_meshes() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("AURORA_ISOLATE_LARGE_MESHES").as_deref() != Ok("0"))
}

pub(super) fn on_large_mesh_worker() -> bool {
    std::thread::current().name() == Some(LARGE_MESH_THREAD)
}

/// Opening the resource monitor also starts timers, without enabling logs.
pub(super) fn mesh_profile_log() -> bool {
    static LOG: OnceLock<bool> = OnceLock::new();
    *LOG.get_or_init(|| std::env::var_os("AURORA_PROFILE").is_some())
}

struct LargeMeshWorker {
    pool: rayon::ThreadPool,
    active: Arc<AtomicUsize>,
}

/// Count the running level too. A dropped or panicking job releases its slot.
struct LargeMeshSlot(Arc<AtomicUsize>);

impl Drop for LargeMeshSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

impl LargeMeshWorker {
    fn new(jobs: &Jobs) -> Option<Self> {
        let state = MeshPool {
            in_flight: jobs.in_flight.clone(),
            closing: jobs.closing.clone(),
        };
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .thread_name(|_| LARGE_MESH_THREAD.into())
            .start_handler(move |_| {
                worker_thread(1);
                MESH_POOL.set(Some(state.clone()));
            })
            .panic_handler(job_stopped)
            .build()
            .inspect_err(|e| log::warn!("large mesh worker: {e}, using the shared pool"))
            .ok()?;
        Some(Self {
            pool,
            active: Arc::default(),
        })
    }

    fn claim(&self) -> Option<LargeMeshSlot> {
        self.active
            .try_update(Ordering::Acquire, Ordering::Relaxed, |n| (n < LARGE_MESH_LIMIT).then_some(n + 1))
            .ok()?;
        Some(LargeMeshSlot(self.active.clone()))
    }
}

/// Check the decoded level, including generated LODs. A compressed byte
/// count says little about the number of corners at a seam. Count actual
/// vector capacities so the four admitted levels hold at most 32 MiB of
/// decoded buffers between them. Never scan vertices or probe the cache here.
fn large_mesh_candidate(faces: &Vec<aurora_assets::MeshFace>) -> Option<usize> {
    let corners = faces
        .iter()
        .filter(|f| {
            let n = f.positions.len();
            (1..=65536).contains(&n) && f.normals.len() == n && f.uvs.len() == n
        })
        .map(|f| f.indices.len())
        .max()?;
    if corners < 65536 {
        return None;
    }
    fn bytes<T>(v: &Vec<T>) -> usize {
        v.capacity() * size_of::<T>()
    }
    let mut total = faces.capacity() * size_of::<aurora_assets::MeshFace>();
    for f in faces {
        total += bytes(&f.positions) + bytes(&f.normals) + bytes(&f.uvs) + bytes(&f.indices) + bytes(&f.joints) + bytes(&f.weights);
        if total > LARGE_MESH_BYTES {
            return None;
        }
    }
    Some(corners)
}

impl TextureWorker {
    fn new() -> Option<Self> {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .thread_name(|_| "aurora-texture".into())
            .start_handler(|_| worker_thread(1))
            .panic_handler(job_stopped)
            .build()
            .inspect_err(|e| log::warn!("texture worker: {e}; using the shared pool"))
            .ok()?;
        Some(Self {
            pool,
            taken: Arc::default(),
        })
    }

    fn claim(&self) -> Option<TextureSlot> {
        self.taken
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()?;
        Some(TextureSlot(self.taken.clone()))
    }
}

/// Returned before the result can admit another decode, including on panic.
struct TextureSlot(Arc<AtomicBool>);

impl Drop for TextureSlot {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// A job counted for shutdown, from its queuing until its work and
/// everything the work held are gone.
struct Busy(Arc<AtomicUsize>);

impl Busy {
    fn new(busy: &Arc<AtomicUsize>) -> Busy {
        busy.fetch_add(1, Ordering::Relaxed);
        Busy(busy.clone())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        // (Release: what the job freed is seen freed by the quit's wait)
        self.0.fetch_sub(1, Ordering::Release);
    }
}

/// The result jobs of [`Jobs::kept`]: they write to the disk cache, so the
/// quit runs them rather than dropping them unstarted.
pub struct Kept<'a>(&'a Jobs);

impl Kept<'_> {
    pub fn spawn(&self, f: impl FnOnce() -> JobResult + Send + 'static) {
        self.0.spawn_job(f, || JobResult::Done, true);
    }

    pub fn spawn_or(&self, f: impl FnOnce() -> JobResult + Send + 'static, failed: impl FnOnce() -> JobResult + Send + 'static) {
        self.0.spawn_job(f, failed, true);
    }

    pub fn spawn_many<T: Send + 'static>(&self, items: Vec<T>, f: impl Fn(T) -> JobResult + Send + Sync + 'static) {
        self.0.spawn_batch(items, f, true);
    }
}

/// `work` as a pool job counted in `busy`. Calling `work` consumes it: its
/// captures, a staging pool's last reference among them, and a result it
/// could not send are dropped before the count is given back.
///
/// The common work may need the worker more ([`CommonWork`]): the job then
/// goes back to the pool, before those that nobody has taken, and the next
/// worker to come free has it.
fn counted(busy: impl Send + 'static, work: impl FnOnce() + Send + 'static) -> impl FnOnce() + Send + 'static {
    let name = std::any::type_name_of_val(&work);
    move || {
        let job = move || {
            let _at_it = AtAJob::new();
            let began = std::time::Instant::now();
            work();
            super::texture_trace::job(name, began);
            drop(busy);
        };
        match Beside::first() {
            None => job(),
            Some((beside, common)) => beside.work_before(common, job),
        }
    }
}

/// Run `work` on a job's thread; None when it panics. The panic hook
/// (logging.rs) has already logged the panic with its backtrace, as for the
/// other panics the viewer survives (settings/saver.rs): the caller turns
/// None into its asset's failure result. Costs nothing measurable when
/// nothing panics (no allocation, one call frame).
pub fn caught<T>(work: impl FnOnce() -> T) -> Option<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
        Ok(r) => Some(r),
        Err(_) => {
            log::warn!("background job stopped on a panic (above); its asset is marked failed");
            None
        }
    }
}

/// The pool's panic handler, for the jobs that are not wrapped in
/// [`caught`] (`run`, `execute`): the panic is logged by the hook and the
/// pool's thread goes on with the next job.
fn job_stopped(_: Box<dyn std::any::Any + Send>) {
    log::warn!("background job stopped on a panic (above); the viewer goes on");
}

/// The thread that frees what `Jobs::discard` receives, until every `Jobs`
/// is gone. If it cannot start, `discard` frees in place.
fn start_trash_thread() -> Sender<Box<dyn Send>> {
    let (tx, rx) = crossbeam_channel::unbounded::<Box<dyn Send>>();
    // (normal priority: behind the decode jobs it could fall behind what the
    // main thread hands over)
    let spawned = std::thread::Builder::new().name("aurora-trash".into()).spawn(move || {
        for garbage in rx {
            drop(garbage);
        }
    });
    if let Err(e) = spawned {
        log::warn!("trash thread: {e}; freeing on the calling thread");
    }
    tx
}

impl Jobs {
    pub fn new() -> (Jobs, Receiver<JobResult>) {
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        Self::with_parallelism(threads)
    }

    /// Exercise the small-machine handoff independently of the test host.
    #[cfg(test)]
    pub(super) fn single_worker() -> (Jobs, Receiver<JobResult>) {
        Self::with_parallelism(2)
    }

    /// As when the thread of the texture worker cannot start.
    #[cfg(test)]
    pub(super) fn without_texture_worker(&self) {
        assert!(self.texture_worker.set(None).is_ok(), "it was there");
    }

    pub(super) fn with_parallelism(threads: usize) -> (Jobs, Receiver<JobResult>) {
        let (tx, rx) = crossbeam_channel::unbounded();
        let in_flight = Arc::new(AtomicUsize::new(0));
        let closing = Arc::new(AtomicBool::new(false));
        let mesh_pool = MeshPool {
            in_flight: in_flight.clone(),
            closing: closing.clone(),
        };
        let fallback = mesh_pool.clone();
        let (busy, aside, calls) = <(Arc<AtomicUsize>, Arc<AtomicUsize>, Arc<AtomicUsize>)>::default();
        let (texture_worker, common) = (Arc::default(), Arc::default());
        let beside = |workers| Beside {
            common: Arc::clone(&common),
            load: Load {
                busy: busy.clone(),
                aside: aside.clone(),
                calls: calls.clone(),
                texture_worker: Arc::clone(&texture_worker),
                workers,
            },
            in_flight: in_flight.clone(),
            closing: closing.clone(),
        };
        let workers = threads.saturating_sub(2).max(1);
        let (of_the_pool, of_the_only_one) = (beside(workers), beside(1));
        // (without a panic handler, rayon ends the process when a job panics)
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .thread_name(|i| format!("aurora-jobs-{i}"))
            .start_handler(move |_| {
                worker_thread(workers);
                MESH_POOL.set(Some(mesh_pool.clone()));
                BESIDE.set(Some(of_the_pool.clone()));
            })
            .panic_handler(job_stopped)
            .build()
            .map(Arc::new)
            .unwrap_or_else(|e| {
                log::warn!("background pool: {e}; falling back to one thread");
                // a pool of one thread cannot fail in practice; keep going
                Arc::new(
                    rayon::ThreadPoolBuilder::new()
                        .num_threads(1)
                        .start_handler(move |_| {
                            MESH_POOL.set(Some(fallback.clone()));
                            BESIDE.set(Some(of_the_only_one.clone()));
                        })
                        .panic_handler(job_stopped)
                        .build()
                        .expect("one-thread pool"),
                )
            });
        let save_pool = if pool.current_num_threads() == 1 {
            rayon::ThreadPoolBuilder::new()
                .num_threads(1)
                .thread_name(|_| "aurora-saves".into())
                .start_handler(|_| background_pool_thread())
                .panic_handler(job_stopped)
                .build()
                .map(Arc::new)
                .unwrap_or_else(|_| pool.clone())
        } else {
            pool.clone()
        };
        (
            Jobs {
                tx,
                in_flight,
                // Leave at least half the workers available for assets on
                // a burst of new faces. Even a one-worker pool can progress.
                pick_slots: Arc::new(AtomicUsize::new((pool.current_num_threads() / 2).max(1))),
                pick_paused: Arc::new(AtomicBool::new(false)),
                pool,
                texture_worker,
                large_mesh_worker: Arc::default(),
                save_pool,
                raw: RawWriter::new(workers),
                mesh_writer: Arc::default(),
                mesh_queued: Arc::default(),
                mesh_writes: Arc::default(),
                trash: start_trash_thread(),
                busy,
                aside,
                calls,
                common,
                closing,
                frames_over: Arc::new(AtomicBool::new(false)),
            },
            rx,
        )
    }

    /// Deliver an intermediate result. A closed receiver ends the entire sequence.
    pub(super) fn publish_mesh(&self, part: JobResult) -> bool {
        self.tx.send(part).is_ok()
    }

    /// Deliver the first result before continuing the same job. A geometry failure
    /// after this point must retire its own build, never send a second part.
    pub(super) fn continue_mesh(&self, part: JobResult, key: GeomKey, build: u64, finish: impl FnOnce() -> JobResult) -> JobResult {
        if !self.publish_mesh(part) {
            return JobResult::Done;
        }
        caught(finish).unwrap_or(JobResult::GeometryFailed { key, build })
    }

    /// A job whose result comes back through the results. A panic in it
    /// sends `Done`: give a decode its failure result with [`Self::spawn_or`].
    pub fn spawn(&self, f: impl FnOnce() -> JobResult + Send + 'static) {
        self.spawn_or(f, || JobResult::Done);
    }

    /// A job that sends `failed()` instead when it panics, so that its asset
    /// takes the failure path (retry, refetch) rather than waiting forever
    /// for a result. `in_flight` is given back either way.
    pub fn spawn_or(&self, f: impl FnOnce() -> JobResult + Send + 'static, failed: impl FnOnce() -> JobResult + Send + 'static) {
        self.spawn_job(f, failed, false);
    }

    /// Transfer the whole level before starting its tangents. No cache slot,
    /// staging buffer or helper is held by the submitting worker. Saturation
    /// keeps the work on its original thread, without any retry or wait.
    pub(super) fn finish_mesh(
        &self,
        key: GeomKey,
        build: u64,
        faces: Vec<aurora_assets::MeshFace>,
        start: Option<std::time::Instant>,
        finish: impl FnOnce(Vec<aurora_assets::MeshFace>) -> JobResult + Send + 'static,
    ) -> JobResult {
        if self.workers() <= 4
            && isolate_large_meshes()
            && let Some(corners) = large_mesh_candidate(&faces)
            && let Some(worker) = self.large_mesh_worker.get_or_init(|| LargeMeshWorker::new(self))
            && let Some(slot) = worker.claim()
        {
            let queued = start.map(|_| std::time::Instant::now());
            self.spawn_on(
                &worker.pool,
                move || {
                    let _slot = slot;
                    // The mesh timer already covers decoding. Exclude only the
                    // queue wait before the second half of this job began.
                    let wait = queued.map(|t| t.elapsed());
                    let built = finish(faces);
                    if let (Some(start), Some(wait)) = (start, wait) {
                        crate::deep_profile::mesh_built(Some(start + wait));
                        static COUNT: AtomicUsize = AtomicUsize::new(0);
                        let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
                        if (n <= 8 || n.is_power_of_two()) && mesh_profile_log() {
                            log::info!(
                                "large mesh: count={n} corners={corners} wait_ms={:.1} worker_ms={:.1}",
                                wait.as_secs_f64() * 1000.,
                                (start + wait).elapsed().as_secs_f64() * 1000.
                            );
                        }
                    }
                    built
                },
                move || JobResult::GeometryFailed { key, build },
                false,
            );
            // Only the second job reports a geometry result.
            JobResult::Done
        } else {
            finish(faces)
        }
    }

    /// A slot in the streamer's decode budget counts a queued job too.
    /// A burst of meshes can occupy every such slot for seconds before
    /// any texture starts. On up to four workers, lend one busy pool a
    /// single background worker, never a queue of its own. Batch reads
    /// and the remaining decodes keep their ordinary parallelism.
    pub(super) fn spawn_texture_or(
        &self,
        f: impl FnOnce() -> JobResult + Send + 'static,
        failed: impl FnOnce() -> JobResult + Send + 'static,
    ) {
        if let Some((worker, slot)) = self.texture_slot() {
            self.spawn_on(
                &worker.pool,
                move || {
                    let _slot = slot;
                    f()
                },
                failed,
                false,
            );
        } else {
            self.spawn_or(f, failed);
        }
    }

    /// The texture worker, when it is free to come.
    fn texture_slot(&self) -> Option<(&TextureWorker, TextureSlot)> {
        if !self.texture_worker_is_free() {
            return None;
        }
        let worker = self.texture_worker.get_or_init(TextureWorker::new).as_ref()?;
        worker.claim().map(|slot| (worker, slot))
    }

    /// Every worker of a small pool is busy, and the texture worker is not.
    pub(super) fn texture_worker_is_free(&self) -> bool {
        let workers = self.workers();
        let taken = |worker: &Option<TextureWorker>| worker.as_ref().is_none_or(|w| w.taken.load(Ordering::Relaxed));
        workers <= 4
            && self.busy.load(Ordering::Relaxed) >= workers
            && !self.closing.load(Ordering::Relaxed)
            && !self.texture_worker.get().is_some_and(taken)
    }

    pub(super) fn workers(&self) -> usize {
        self.pool.current_num_threads()
    }

    /// Counts the jobs given to `pool`: each is counted while what this
    /// returns for it is held.
    fn counter(&self, pool: &rayon::ThreadPool) -> impl Fn() -> (Option<Busy>, Busy) + Send + use<> {
        let aside = (!std::ptr::eq(pool, &*self.pool)).then(|| self.aside.clone());
        let busy = self.busy.clone();
        move || (aside.as_ref().map(Busy::new), Busy::new(&busy))
    }

    fn load(&self) -> Load {
        Load {
            busy: self.busy.clone(),
            aside: self.aside.clone(),
            calls: self.calls.clone(),
            texture_worker: self.texture_worker.clone(),
            workers: self.workers(),
        }
    }

    /// Workers that a common work ([`Self::call_workers`]) would have at once.
    pub(super) fn idle(&self) -> usize {
        self.load().idle()
    }

    /// How many workers a common work may have at once: half of the pool
    /// while other jobs wait, and the texture worker besides once it is at
    /// it.
    pub(super) fn crew(&self, workers: usize) -> usize {
        let load = self.load();
        let pool = if load.others_wait() { workers.div_ceil(2) } else { workers };
        pool + load.lent()
    }

    /// The workers go to `work` by themselves from now on, before the jobs
    /// that wait, while it has less than its part of them.
    pub(super) fn share_with(&self, work: Weak<dyn CommonWork>) {
        if self.common.set(work).is_err() {
            log::warn!("the workers of the pool share one common work already");
        }
    }

    /// Calls `n` workers to a common work (the decodes that wait,
    /// decode_queue.rs): each runs `work`, which hands over what it finishes
    /// by itself. The first of them is the texture worker when the others of
    /// a small pool are busy, as for [`Self::spawn_texture_or`].
    pub(super) fn call_workers(&self, n: usize, work: impl Fn(&Crew) + Clone + Send + 'static) {
        // (once the quit waits: the network goes on a little longer, and its
        // replies call too)
        if self.closing.load(Ordering::Relaxed) {
            return;
        }
        for _ in 0..n {
            // (counted until it is over, or stopped by a panic)
            let (work, in_flight) = (work.clone(), Busy::new(&self.in_flight));
            let (pool, slot) = match self.texture_slot() {
                Some((worker, slot)) => (&worker.pool, Some(slot)),
                None => (&*self.pool, None),
            };
            let mut crew = Crew {
                closing: self.closing.clone(),
                load: self.load(),
                lent: slot.is_some(),
                inside: false,
            };
            let waits = slot.is_none().then(|| Busy::new(&self.calls));
            pool.spawn(counted(self.counter(pool)(), move || {
                drop(waits);
                let (_slot, _in_flight) = (slot, in_flight);
                crew.inside = AT_JOBS.get() > 1;
                if !crew.closing() {
                    work(&crew);
                }
            }));
        }
    }

    /// Count work already queued too, including tasks without a result.
    pub(super) fn spare_workers(&self) -> usize {
        if self.frames_over.load(Ordering::Relaxed) {
            return 0;
        }
        self.workers().saturating_sub(self.busy.load(Ordering::Acquire))
    }

    /// Optional work also yields to jobs without a result (including
    /// picking), which `pending` does not count.
    pub(super) fn idle_workers(&self) -> usize {
        if self.busy.load(Ordering::Acquire) == 0 && !self.frames_over.load(Ordering::Relaxed) {
            self.workers()
        } else {
            0
        }
    }

    /// Generated levels never acquire the raw asset's merge lock. Count
    /// the FIFO for shutdown and reserve space even for an empty marker.
    pub(super) fn save_mesh(&self, capacity: usize, save: impl FnOnce() + Send + 'static) {
        const LIMIT: u64 = 48 << 20;
        if self.closing.load(Ordering::Relaxed) {
            return;
        }
        let writer = self.mesh_writer.get_or_init(|| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(1)
                .thread_name(|_| "aurora-mesh-writer".into())
                .start_handler(|_| background_pool_thread())
                .panic_handler(job_stopped)
                .build()
                .ok()
        });
        if let Some(writer) = writer
            && let Some(charge) = crate::cache::Reservation::claim(&self.mesh_queued, capacity.saturating_add(4096), LIMIT)
        {
            writer.spawn_fifo(counted(Busy::new(&self.mesh_writes), move || {
                let _charge = charge;
                save();
            }));
        } else {
            // Keep the existing back pressure on a slow disk or if the
            // writer could not start. Never block the frame for a slot.
            self.kept().spawn(move || {
                save();
                JobResult::Done
            });
        }
    }

    /// On a full queue the streamer keeps just the asset id and retries
    /// with its latest blocks. Build the snapshot only after reservation.
    pub(super) fn try_raw_write<F>(&self, capacity: usize, prepare: impl FnOnce() -> F) -> bool
    where
        F: FnOnce() + Send + 'static,
    {
        let raw = &self.raw;
        // A short queue lets subsequent blocks join a waiting asset. (The
        // small files that `keep` brings, hundreds with a crowd, have the
        // limit in bytes alone.)
        if raw.meshes.load(Ordering::Relaxed) >= 64 {
            return false;
        }
        let writer = raw.threads();
        // An oversized asset can run alone. If the OS could not start a
        // writer, also allow only one job on the existing pool, ever.
        let size = if writer.is_some() {
            capacity.saturating_add(4096).min(RawWriter::LIMIT as usize)
        } else {
            RawWriter::LIMIT as usize
        };
        let Some(charge) = crate::cache::Reservation::claim(&raw.reserved, size, RawWriter::LIMIT) else {
            return false;
        };
        let (save, mesh) = (prepare(), Busy::new(&raw.meshes));
        raw.file(writer.unwrap_or(&self.pool), charge, move || {
            let _mesh = mesh;
            save();
        });
        true
    }

    /// Writes for the next visit what a job of the pool has just downloaded
    /// ([`RawWriter::keep`]).
    pub(super) fn raw_writer(&self) -> RawWriter {
        self.raw.clone()
    }

    /// The result jobs that write to the disk cache, or remove from it: run
    /// even once the quit has begun, and waited for like the others (a
    /// "Refresh textures" whose removal went unrun would find the stale file
    /// at the next start).
    pub fn kept(&self) -> Kept<'_> {
        Kept(self)
    }

    /// `kept`: the job runs even once the quit has begun.
    fn spawn_job(&self, f: impl FnOnce() -> JobResult + Send + 'static, failed: impl FnOnce() -> JobResult + Send + 'static, kept: bool) {
        self.spawn_on(&self.pool, f, failed, kept);
    }

    fn spawn_on(
        &self,
        pool: &rayon::ThreadPool,
        f: impl FnOnce() -> JobResult + Send + 'static,
        failed: impl FnOnce() -> JobResult + Send + 'static,
        kept: bool,
    ) {
        // (after the quit's wait: dropped here, on the closing thread)
        if self.closing.load(Ordering::Relaxed) {
            return;
        }
        let (tx, closing) = (self.tx.clone(), self.closing.clone());
        let n = self.in_flight.clone();
        n.fetch_add(1, Ordering::Relaxed);
        pool.spawn(counted(self.counter(pool)(), move || {
            if !kept && closing.load(Ordering::Relaxed) {
                n.fetch_sub(1, Ordering::Relaxed);
                return;
            }
            let r = caught(f).unwrap_or_else(failed);
            n.fetch_sub(1, Ordering::Relaxed);
            let _ = tx.send(r);
        }));
    }

    /// UI file imports share the workers' pool without feeding their results
    /// into the scene's geometry/texture result channel.
    pub fn execute(&self, work: impl FnOnce() + Send + 'static) {
        #[cfg(test)]
        if EXECUTE_INLINE.get() {
            work();
            return;
        }
        self.pool.spawn(counted(Busy::new(&self.busy), work));
    }

    /// A job that reports by itself (it fills something it shares with the
    /// scene): nothing comes back through the results.
    pub fn run(&self, f: impl FnOnce() + Send + 'static) {
        self.pool.spawn(counted(Busy::new(&self.busy), f));
    }

    /// A [`Self::run`] job whose work only the next frames would use (an
    /// image staged again for drawing): once the quit has drawn its last
    /// frame ([`Self::no_more_frames`]), it does not start, and what it
    /// captured is freed before the quit's wait counts it done. A LiveMesh
    /// restage could otherwise hold the close for a second, one image after
    /// the other waiting for staging memory no frame will give back
    /// (`StagingPool::stage`).
    pub fn run_skipped_at_quit(&self, f: impl FnOnce() + Send + 'static) {
        // (no frame to come: dropped here, on the caller's thread)
        if self.frames_over.load(Ordering::Relaxed) {
            return;
        }
        let frames_over = self.frames_over.clone();
        self.pool.spawn(counted(Busy::new(&self.busy), move || {
            if !frames_over.load(Ordering::Relaxed) {
                f();
            }
        }));
    }

    /// Once a confirmed quit has drawn its last frame (while it waits for
    /// the logout reply), and at the start of the shutdown, before its
    /// saves: no frame is expected again, so the `run_skipped_at_quit`
    /// jobs not started yet go without running. The result jobs still run
    /// until the quit's wait (`finish_with_mesh_saves`): the saves may need
    /// them.
    pub fn no_more_frames(&self) {
        self.frames_over.store(true, Ordering::Relaxed);
    }

    /// One job per item, queued with a single wake-up of the pool: a burst
    /// of small jobs (the cache reads of a few hundred new textures) costs
    /// the main thread one `spawn` instead of one each.
    ///
    /// The batch's job queues the items from inside the pool, in order
    /// (`spawn_fifo`), and returns: no pool thread ever waits for them. A
    /// parallel loop here did wait (rayon's `join`), and a waiting thread
    /// runs other queued jobs meanwhile, the next batches' loops among them:
    /// they nested on its stack without bound, until a login among 116,000
    /// objects overflowed its 2 MB (#1689).
    pub fn spawn_many<T: Send + 'static>(&self, items: Vec<T>, f: impl Fn(T) -> JobResult + Send + Sync + 'static) {
        self.spawn_batch(items, f, false);
    }

    /// `kept`: the items run even once the quit has begun.
    fn spawn_batch<T: Send + 'static>(&self, items: Vec<T>, f: impl Fn(T) -> JobResult + Send + Sync + 'static, kept: bool) {
        if items.is_empty() || self.closing.load(Ordering::Relaxed) {
            return;
        }
        let (tx, closing) = (self.tx.clone(), self.closing.clone());
        let n = self.in_flight.clone();
        n.fetch_add(items.len(), Ordering::Relaxed);
        let f = Arc::new(f);
        // (the batch's job is counted until it has queued its items and
        // dropped its own `f`, which can hold the staging memory; each item
        // is counted before it is queued, so the count never falls to zero
        // in between)
        let pool = if kept { &self.save_pool } else { &self.pool };
        let count = self.counter(pool);
        pool.spawn(counted(count(), move || {
            for item in items {
                let (f, tx, n, closing) = (f.clone(), tx.clone(), n.clone(), closing.clone());
                // (on a pool thread: queued in this pool)
                rayon::spawn_fifo(counted(count(), move || {
                    if !kept && closing.load(Ordering::Relaxed) {
                        n.fetch_sub(1, Ordering::Relaxed);
                        return;
                    }
                    // (an item with a failure result of its own wraps its
                    // work in `caught`)
                    let r = caught(|| f(item)).unwrap_or(JobResult::Done);
                    n.fetch_sub(1, Ordering::Relaxed);
                    let _ = tx.send(r);
                }));
            }
        }));
    }

    /// Free `value` on the trash thread. Releasing decoded pixels, J2C data
    /// or picking triangles on the main thread costs it far more than the
    /// work itself while the jobs allocate on every core: the heap
    /// serializes large blocks, so a handful of frees of 16–256 KB waited
    /// 1–3 ms behind them (measured in `TextureStreamer::upload`, where the
    /// time budget could not see it). A thread of its own rather than the
    /// pool: behind a long queue of jobs the garbage would pile up.
    pub fn discard<T: Send + 'static>(&self, value: T) {
        // (without the thread, the value comes back in the error and is
        // freed here, as before)
        let _ = self.trash.send(Box::new(value));
    }

    pub fn pending(&self) -> usize {
        self.in_flight.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub fn finish_for_exit(&self, longest: std::time::Duration) -> bool {
        self.finish_with_mesh_saves(longest, || 0)
    }

    /// At quit, before the process ends: the result jobs not started yet go
    /// without running (their results would come to no one), and the jobs
    /// running are waited for, at most `longest`. A job still running when
    /// the process ran `exit` crashed it with the NVIDIA driver on Linux: a
    /// texture decode held the last reference to the renderer's staging
    /// memory, and dropping it destroyed the device's command pools on the
    /// job's thread (`vkDestroyCommandPool`) while the main thread was in the
    /// driver's own exit handler (libGLX_nvidia). False when time ran out.
    pub fn finish_with_mesh_saves(&self, longest: std::time::Duration, mut submit: impl FnMut() -> usize) -> bool {
        let started = std::time::Instant::now();
        self.no_more_frames();
        // Release, for the quit's test: it lets the workers go once it sees
        // `closing` (Acquire), and they then see `frames_over` too. The
        // workers read both Relaxed: one that misses them still runs its
        // job, which the wait below counts.
        self.closing.store(true, Ordering::Release);
        // A decode can enqueue a write before releasing its own count.
        // Observe the producers first, then any writes they left behind.
        // The frame loop no longer feeds the bounded writer. Drain the
        // remaining asset ids within the same shutdown deadline.
        let mut outstanding = || {
            let waiting = submit();
            waiting + self.busy.load(Ordering::Acquire) + self.mesh_writes.load(Ordering::Acquire) + self.raw.writes.load(Ordering::Acquire)
        };
        let mut busy = outstanding();
        if busy == 0 {
            return true;
        }
        log::info!("waiting for {busy} background job(s) before closing");
        while busy > 0 {
            if started.elapsed() >= longest {
                log::warn!(
                    "{} background job(s) still running after {} s: left to the process",
                    busy,
                    longest.as_secs()
                );
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            busy = outstanding();
        }
        log::info!("background jobs done in {} ms", started.elapsed().as_millis());
        true
    }

    /// Holds `held` until `hold` after the quit's wait for the jobs has
    /// begun (`finish_with_mesh_saves`), counted like a job, for the demo's
    /// `AURORA_DEMO_JOB_HOLD`. It waits on a thread of its own, not on the
    /// pool's: with three CPUs or fewer the pool has one worker, which the
    /// hold would keep from the scene's jobs until the quit.
    pub fn hold_past_quit(&self, hold: std::time::Duration, held: impl Send + 'static) {
        let busy = Busy::new(&self.busy);
        let closing = self.closing.clone();
        let spawned = std::thread::Builder::new().name("aurora-demo-hold".into()).spawn(move || {
            while !closing.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            std::thread::sleep(hold);
            drop(held);
            drop(busy);
        });
        if let Err(e) = spawned {
            log::warn!("AURORA_DEMO_JOB_HOLD: no thread for the hold: {e}");
        }
    }
}

/// Values to free off the main thread, gathered over a step and handed to
/// the trash thread in one go ([`Jobs::discard`]).
pub struct Trash<T: Send + 'static>(Vec<T>);

impl<T: Send + 'static> Default for Trash<T> {
    fn default() -> Self {
        Trash(Vec::new())
    }
}

impl<T: Send + 'static> Trash<T> {
    pub fn push(&mut self, value: T) {
        self.0.push(value);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Hand what was gathered to the trash thread (nothing when empty).
    pub fn empty(&mut self, jobs: &Jobs) {
        if !self.0.is_empty() {
            jobs.discard(std::mem::take(&mut self.0));
        }
    }
}

/// Classify texture alpha: fully opaque, binary (mask) or smooth (blend).
pub fn classify_alpha(rgba: &[u8]) -> AlphaKind {
    classify_texture_alpha(rgba, true).0
}

#[cfg(test)]
fn reference_texture_alpha(rgba: &[u8]) -> (AlphaKind, bool) {
    let mut transparent = 0usize;
    let mut partial = 0usize;
    let mut i = 3;
    while i < rgba.len() {
        let a = rgba[i];
        if a < 250 {
            transparent += 1;
            if a > 12 && a < 243 {
                partial += 1;
            }
        }
        i += 4;
    }
    let alpha = if transparent == 0 {
        AlphaKind::Opaque
    } else if partial * 20 < transparent && partial * 50 < rgba.len() / 4 {
        AlphaKind::Mask
    } else {
        AlphaKind::Blend
    };
    let keep = alpha != AlphaKind::Opaque || rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 255);
    (alpha, keep)
}

/// Return the render class and whether BC7 must encode alpha. An alpha of
/// 250..=254 is classed opaque, but a Mask material with cutoff 255 still
/// discards it (#2276). Firestorm's LLVolumeGeometryManager::registerFace
/// (indra/newview/llvovolume.cpp) divides the material cutoff by 255.
/// The RGB encoder cannot preserve that distinction. Track it in the same pass.
pub(super) fn classify_texture_alpha(rgba: &[u8], alpha_channel: bool) -> (AlphaKind, bool) {
    if !alpha_channel {
        return (AlphaKind::Opaque, false);
    }
    let pixels = rgba.as_chunks::<4>().0;
    let mut transparent = 0usize;
    let mut partial = 0usize;
    let mut alpha_and = 255u32;
    let blend_at = pixels.len().div_ceil(50);
    // Keep counters in 32-bit lanes and only check for early exit between blocks.
    for block in pixels.chunks(4096) {
        let mut block_transparent = 0u32;
        let mut block_partial = 0u32;
        for pixel in block {
            // Load whole RGBA words so the compiler can vectorize across pixels.
            let a = u32::from_le_bytes(*pixel) >> 24;
            block_transparent += u32::from(a < 250);
            block_partial += u32::from((13..243).contains(&a));
            alpha_and &= a;
        }
        transparent += block_transparent as usize;
        partial += block_partial as usize;
        // Once at least 2% of the whole image is partial, it cannot be a mask.
        if partial >= blend_at {
            return (AlphaKind::Blend, true);
        }
    }
    if transparent == 0 {
        (AlphaKind::Opaque, alpha_and != 255)
    } else if partial * 20 < transparent {
        (AlphaKind::Mask, true)
    } else {
        (AlphaKind::Blend, true)
    }
}

/// Aurora Weather's foliage classifier (debris.rs, the canopy map):
/// whether an RGBA8 image `w` x `h` (a level of about 32 to 64 px) looks
/// like leaves: holes in its alpha (masked or blended, neither all solid nor
/// all clear), many fine edges between solid and clear texels (leaves, not
/// a decal or a window), and the average colour of its solid texels in the
/// range of foliage hues, green through autumn's yellow, orange and red
/// browns, neither grey nor blue. Run once per texture (`TextureStreamer`
/// keeps the verdict by id); a fence or a lace curtain of a leafy colour
/// can pass, which the exclusion list is for.
pub fn classify_foliage(rgba: &[u8], w: u32, h: u32) -> bool {
    let (w, h) = (w as usize, h as usize);
    if w < 4 || h < 4 || rgba.len() < w * h * 4 {
        return false;
    }
    let solid = |x: usize, y: usize| rgba[(y * w + x) * 4 + 3] >= 128;
    let (mut opaque, mut edges) = (0usize, 0usize);
    let mut sum = [0f64; 3];
    for y in 0..h {
        for x in 0..w {
            if solid(x, y) {
                opaque += 1;
                let i = (y * w + x) * 4;
                for c in 0..3 {
                    sum[c] += f64::from(rgba[i + c]);
                }
            }
            if x + 1 < w && solid(x, y) != solid(x + 1, y) {
                edges += 1;
            }
            if y + 1 < h && solid(x, y) != solid(x, y + 1) {
                edges += 1;
            }
        }
    }
    let n = w * h;
    let cover = opaque as f32 / n as f32;
    if !(0.12..=0.97).contains(&cover) || opaque == 0 {
        return false;
    }
    // edges for every texel: a few big shapes have under 0.1 (a disc a
    // third of the image wide, 0.08), a mass of leaves several times that
    // (at this level's size)
    if (edges as f32 / n as f32) < 0.12 {
        return false;
    }
    let [r, g, b] = sum.map(|c| (c / opaque as f64 / 255.0) as f32);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    if max < 0.04 || max - min < 0.06 || (max - min) / max < 0.15 {
        // black or grey
        return false;
    }
    let hue = if max == r {
        60.0 * ((g - b) / (max - min)).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / (max - min) + 2.0)
    } else {
        60.0 * ((r - g) / (max - min) + 4.0)
    };
    // red-brown (autumn) through yellow and green to teal-green
    hue <= 165.0 || hue >= 350.0
}

/// The level of `mips` (RGBA8 or BC7 blocks, told apart by their size) the
/// foliage classifier reads: the largest of 64 px or less, as RGBA8.
pub fn foliage_level(mips: &[(u32, u32, Vec<u8>)]) -> Option<(Vec<u8>, u32, u32)> {
    let (w, h, data) = mips.iter().find(|(w, h, _)| (*w).max(*h) <= 64).or(mips.last())?;
    let (w, h) = (*w, *h);
    let rgba_len = (w as usize) * (h as usize) * 4;
    if data.len() == rgba_len {
        return Some((data.clone(), w, h));
    }
    aurora_render::bc7::decode_level(data, w, h).map(|px| (px, w, h))
}

#[cfg(test)]
fn reference_rgba(components: u8, data: &[u8], pixels: usize) -> Vec<u8> {
    let c = components.max(1) as usize;
    let mut out = Vec::with_capacity(pixels * 4);
    for p in 0..pixels {
        let s = &data[(p * c).min(data.len())..((p + 1) * c).min(data.len())];
        let px = match (c, s) {
            (1, [l]) => [*l, *l, *l, 255],
            (2, [l, a]) => [*l, *l, *l, *a],
            (3, [r, g, b]) => [*r, *g, *b, 255],
            (_, [r, g, b, a, ..]) => [*r, *g, *b, *a],
            _ => [128, 128, 128, 255],
        };
        out.extend_from_slice(&px);
    }
    out
}

/// Expand 1-4 component pixels to RGBA8.
pub fn to_rgba(components: u8, data: &[u8], pixels: usize) -> Vec<u8> {
    // Match the format once, then write whole RGBA pixels. Flattening
    // the arrays reuses the allocation. A missing pixel stays grey.
    const MISSING: [u8; 4] = [128, 128, 128, 255];
    let mut out: Vec<[u8; 4]> = match components {
        0 | 1 => data.iter().take(pixels).map(|&l| [l, l, l, 255]).collect(),
        2 => data.as_chunks::<2>().0.iter().take(pixels).map(|&[l, a]| [l, l, l, a]).collect(),
        3 => data
            .as_chunks::<3>()
            .0
            .iter()
            .take(pixels)
            .map(|&[r, g, b]| [r, g, b, 255])
            .collect(),
        4 => data.as_chunks::<4>().0.iter().take(pixels).copied().collect(),
        // Keep the first four channels even for a short final pixel.
        n => data
            .chunks(usize::from(n))
            .take(pixels)
            .map(|p| p.first_chunk::<4>().copied().unwrap_or(MISSING))
            .collect(),
    };
    if out.len() < pixels {
        // A truncated last pixel should not double a large allocation.
        out.reserve_exact(pixels - out.len());
        out.resize(pixels, MISSING);
    }
    out.into_flattened()
}

/// Convert prim/sculpt volume faces into GPU vertex data.
pub fn volume_to_faces(mesh: &aurora_prim::VolumeMesh) -> (Vec<FaceData>, Vec3, Vec3) {
    let mut min = Vec3::splat(f32::MAX);
    let mut max = Vec3::splat(f32::MIN);
    let faces = mesh
        .faces
        .iter()
        .map(|f| {
            if f.positions.is_empty() || f.indices.len() < 3 {
                return None;
            }
            let mut verts: Vec<Vertex> = f
                .positions
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let v = Vec3::from_array(*p);
                    min = min.min(v);
                    max = max.max(v);
                    let n = f.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]);
                    let uv = f.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
                    Vertex::new(*p, n, uv)
                })
                .collect();
            if !f.uvs.is_empty() {
                super::tangents::pack_volume_tangents(&mut verts, &f.indices);
            }
            Some(FaceGeom {
                vertices: verts,
                indices: f.indices.clone(),
                skin: None,
            })
        })
        .collect();
    if min.x > max.x {
        min = Vec3::splat(-0.5);
        max = Vec3::splat(0.5);
    }
    (faces, min, max)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MeshOrder {
    Adaptive,
    Baseline,
    Asset,
}

fn mesh_order() -> MeshOrder {
    static ORDER: OnceLock<MeshOrder> = OnceLock::new();
    *ORDER.get_or_init(|| match std::env::var("AURORA_MESH_ORDER").unwrap_or_default().trim() {
        "asset" => MeshOrder::Asset,
        "baseline" => MeshOrder::Baseline,
        _ => MeshOrder::Adaptive,
    })
}

pub(crate) fn mesh_order_name() -> &'static str {
    match mesh_order() {
        MeshOrder::Adaptive => "adaptive",
        MeshOrder::Baseline => "baseline",
        MeshOrder::Asset => "asset",
    }
}

/// Both ordering algorithms preserve the Second Life viewer's triangle order
/// (the adaptive one can leave a face in the order of its asset).
/// Only the asset-order comparison bypasses sorting and skin localization.
pub fn legacy_triangle_order() -> bool {
    mesh_order() != MeshOrder::Asset
}

/// Convert decoded mesh faces, optionally applying a transform (bind shape)
/// and remapping skin joints to rig indices (`joint_map[mesh joint] = palette index`).
pub fn mesh_to_faces(
    faces: &[aurora_assets::MeshFace],
    xform: Option<glam::Mat4>,
    joint_map: Option<&[u8]>,
) -> (Vec<FaceData>, Vec3, Vec3) {
    serial_faces(faces, xform, joint_map, None)
}

pub(super) fn serial_faces(
    faces: &[aurora_assets::MeshFace],
    xform: Option<glam::Mat4>,
    joint_map: Option<&[u8]>,
    cache: Option<&Arc<super::tangent_cache::Store>>,
) -> (Vec<FaceData>, Vec3, Vec3) {
    let level = cache.and_then(|store| store.level(faces, xform));
    let mut serial = SerialFaces::new(xform, joint_map, level.as_ref());
    serial.faces.reserve_exact(faces.len());
    for face in faces {
        serial.push(face);
    }
    let built = serial.finish();
    if let Some(level) = level {
        level.keep();
    }
    built
}

// Only sequential faces can share the input vertex vector. Once welded,
// every output has its own final vertices. A face drawn without splitting
// takes the input vector instead.
thread_local! {
    static BASE_VERTICES: std::cell::RefCell<Vec<Vertex>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) struct SerialFaces<'a> {
    setup: MeshSetup,
    /// What the cache keeps of the level that these faces are.
    level: Option<&'a super::tangent_cache::Level>,
    bounds: MeshBounds,
    base: Vec<Vertex>,
    faces: Vec<FaceData>,
}

impl<'a> SerialFaces<'a> {
    pub(super) fn new(xform: Option<glam::Mat4>, joints: Option<&[u8]>, level: Option<&'a super::tangent_cache::Level>) -> Self {
        Self {
            setup: MeshSetup::new(xform, joints),
            level,
            bounds: MeshBounds::default(),
            base: BASE_VERTICES.take(),
            faces: Vec::new(),
        }
    }

    pub(super) fn push(&mut self, f: &aurora_assets::MeshFace) {
        let ready = mesh_vertices(f, &self.setup, &mut self.bounds, &mut self.base);
        let kept = self.level.map(|level| (level, self.faces.len()));
        let face = ready.then(|| finish_face(f, &mut self.base, &self.setup, kept));
        self.faces.push(face);
    }

    pub(super) fn finish(self) -> (Vec<FaceData>, Vec3, Vec3) {
        if self.base.capacity() <= 8192 {
            BASE_VERTICES.set(self.base);
        }
        let MeshBounds { min, max } = self.bounds;
        if min.x > max.x {
            return (self.faces, Vec3::splat(-0.5), Vec3::splat(0.5));
        }
        (self.faces, min, max)
    }
}

pub(crate) fn order_mesh(indices: &mut [u16], count: usize) {
    let order = mesh_order();
    if order == MeshOrder::Asset || indices.len() < 6 || !indices.len().is_multiple_of(3) {
        return;
    }
    let start = crate::deep_profile::timer();
    let p22 = if order == MeshOrder::Adaptive {
        aurora_assets::adaptive_triangle_order(indices, count)
    } else {
        aurora_assets::legacy_triangle_order(indices, count);
        false
    };
    crate::deep_profile::mesh_ordered(start, p22, indices.len() / 3);
}

/// How the tangent cache can reproduce the order of the drawn triangles.
pub(super) enum CacheOrder {
    Same,
    Sources(Vec<u32>),
    /// The legacy sorter gives no source numbers. Keep the welded indices
    /// for the seams and repeat the sort when reading.
    SortOnRead(Vec<u16>),
}

/// Exchanging duplicate triples can leave the bytes unchanged. Triangle
/// `drawn[i]` came from position `sources[i]`. Compare it with the triangle
/// now in that position to detect a change without keeping a second copy.
fn same_triangle_order(drawn: &[u16], sources: &[u32]) -> bool {
    let triangles = drawn.as_chunks::<3>().0;
    sources
        .iter()
        .enumerate()
        .all(|(i, &from)| i == from as usize || triangles[i] == triangles[from as usize])
}

pub(super) fn order_mesh_for_cache(indices: &mut [u16], count: usize) -> CacheOrder {
    match mesh_order() {
        MeshOrder::Asset => CacheOrder::Same,
        MeshOrder::Adaptive => {
            let start = crate::deep_profile::timer();
            let ordered = aurora_assets::mesh::adaptive_triangle_order_with_sources(indices, count);
            crate::deep_profile::mesh_ordered(start, ordered.is_some(), indices.len() / 3);
            match ordered {
                Some(ids) if !same_triangle_order(indices, &ids) => CacheOrder::Sources(ids),
                _ => CacheOrder::Same,
            }
        }
        MeshOrder::Baseline => {
            let original = indices.to_vec();
            order_mesh(indices, count);
            if indices[..] == original[..] {
                CacheOrder::Same
            } else {
                CacheOrder::SortOnRead(original)
            }
        }
    }
}

#[cfg(test)]
fn face_skin(f: &aurora_assets::MeshFace, sources: Option<&[u16]>, joint_map: Option<&[u8]>) -> Option<Vec<SkinVertex>> {
    MeshSetup::new(None, joint_map).skin(f, sources)
}

fn finish_face(
    f: &aurora_assets::MeshFace,
    base: &mut Vec<Vertex>,
    setup: &MeshSetup,
    kept: Option<(&super::tangent_cache::Level, usize)>,
) -> FaceGeom {
    let xform = setup.matrix();
    let welded = match kept {
        Some((level, slot)) => level.weld(slot, f, base, xform),
        None => super::tangents::generate(f, base, xform).map(super::tangent_cache::ordered),
    };
    let (vertices, indices, sources) = if let Some(welded) = welded {
        (welded.vertices, welded.indices, Some(welded.sources))
    } else {
        let mut indices = f.indices.clone();
        order_mesh(&mut indices, base.len());
        (std::mem::take(base), indices, None)
    };
    let skin = setup.skin(f, sources.as_deref());
    FaceGeom { vertices, indices, skin }
}

#[derive(Clone, Default)]
struct MeshPool {
    /// Estimate of worker demand, the workers at the common work of the
    /// textures included.
    in_flight: Arc<AtomicUsize>,
    closing: Arc<AtomicBool>,
}

thread_local! {
    static MESH_POOL: std::cell::RefCell<Option<MeshPool>> = const { std::cell::RefCell::new(None) };
}

fn mesh_pool_closing() -> bool {
    MESH_POOL.with_borrow(|p| p.as_ref().is_some_and(|p| p.closing.load(Ordering::Relaxed)))
}

pub(super) fn idle_mesh_workers() -> usize {
    let Some(jobs) = MESH_POOL.with_borrow(|p| {
        p.as_ref()
            .filter(|p| !p.closing.load(Ordering::Relaxed))
            .map(|p| p.in_flight.load(Ordering::Relaxed))
    }) else {
        return 0;
    };
    rayon::current_num_threads().saturating_sub(jobs.max(1))
}

/// Count jobs without a result (e.g. picking) too. A lone reduction can
/// borrow even the second worker of a small pool. Otherwise divide the
/// slack, leaving some room for arrivals. Helpers check between batches.
pub(super) fn idle_lighten_workers() -> usize {
    BESIDE.with_borrow(|slot| {
        let Some(pool) = slot.as_ref().filter(|p| !p.closing.load(Ordering::Relaxed)) else {
            return 0;
        };
        let demand = pool.load.jobs().max(pool.in_flight.load(Ordering::Relaxed)).max(1);
        let free = pool.load.workers.saturating_sub(demand);
        if demand == 1 { free } else { free.saturating_sub(1) / demand }
    })
}

fn mesh_helpers(faces: &[aurora_assets::MeshFace]) -> usize {
    if faces.len() < 2 {
        return 0;
    }
    mesh_helper_limit(faces, idle_mesh_workers())
}

/// Bound the extra MikkTSpace scratch space per mesh, even when the
/// asset contains several very large material faces.
fn mesh_helper_limit(faces: &[aurora_assets::MeshFace], idle: usize) -> usize {
    const DENSE: usize = 2048;
    const LARGE: usize = 65536;
    if idle == 0 || faces.iter().map(|f| f.positions.len()).sum::<usize>() > 131072 {
        return 0;
    }
    let dense = faces
        .iter()
        .filter(|f| {
            let n = f.positions.len();
            f.indices.len() >= 3 * DENSE && (1..=65536).contains(&n) && f.normals.len() == n && f.uvs.len() == n
        })
        .count();
    // At most one extra MikkTSpace table for the largest meshes,
    // and never two tables for faces above 65,536 triangles.
    let cap = if faces.iter().map(|f| f.indices.len()).sum::<usize>() <= 3 * LARGE {
        3
    } else if faces.iter().filter(|f| f.indices.len() > 3 * LARGE).count() <= 1 {
        1
    } else {
        0
    };
    idle.min(cap).min(dense.saturating_sub(1))
}

/// The owner can always finish the whole queue. Late helpers see it empty.
/// Never wait in a Rayon join on this pool, which could nest other asset
/// jobs on this thread's stack (#1689).
pub(super) fn mesh_job_faces(
    faces: Vec<aurora_assets::MeshFace>,
    xform: Option<glam::Mat4>,
    joint_map: Option<&[u8]>,
    cache: Option<Arc<super::tangent_cache::Store>>,
) -> (Vec<FaceData>, Vec3, Vec3) {
    // Independent material faces can use spare workers with or without a bind transform.
    let helpers = mesh_helpers(&faces);
    if helpers == 0 {
        return serial_faces(&faces, xform, joint_map, cache.as_ref());
    }

    let level = cache.and_then(|store| store.level(&faces, xform)).map(Arc::new);
    let setup = MeshSetup::new(xform, joint_map);
    let mut bounds = MeshBounds::default();
    let mut out: Vec<FaceData> = (0..faces.len()).map(|_| None).collect();
    // Reduce positions in the original order, including ties and NaNs.
    let mut work: Vec<_> = faces
        .into_iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let mut verts = Vec::new();
            mesh_vertices(&f, &setup, &mut bounds, &mut verts).then_some((i, f, verts))
        })
        .collect();
    // Start the large faces first. The output order is still by face slot.
    work.sort_unstable_by_key(|(_, f, _)| std::cmp::Reverse(f.indices.len()));
    let (submit, tasks) = crossbeam_channel::bounded(work.len());
    let (send, results) = crossbeam_channel::bounded(work.len());
    for (i, f, v) in work {
        submit.send((i, f, v, level.clone(), send.clone())).expect("mesh queue open");
    }
    drop((submit, send));
    let run = move || {
        let prepared = &setup;
        for (i, f, mut v, level, reply) in &tasks {
            // (what a face that fails leaves in `level` is not kept)
            let face = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                finish_face(&f, &mut v, prepared, level.as_deref().map(|level| (level, i)))
            }));
            let _ = reply.send((i, face));
        }
    };
    for _ in 0..helpers {
        rayon::spawn(run.clone());
    }
    run();
    // Only the tasks themselves hold senders. A helper still waiting for a
    // worker holds no result open and no reference to a mesh after the drain.
    let mut failure = None;
    for (i, result) in results {
        match result {
            Ok(face) => out[i] = Some(face),
            Err(panic) => failure = Some(panic),
        }
    }
    if let Some(panic) = failure {
        std::panic::resume_unwind(panic);
    }
    // Each task let go of the level before its answer: this one is the last.
    if let Some(level) = level.and_then(Arc::into_inner) {
        level.keep();
    }
    let MeshBounds { mut min, mut max } = bounds;
    if min.x > max.x {
        min = Vec3::splat(-0.5);
        max = Vec3::splat(0.5);
    }
    (out, min, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exchanges_of_identical_triangles_can_leave_draw_order_unchanged() {
        let drawn = [0, 1, 2, 1, 2, 0, 0, 1, 2];
        assert!(same_triangle_order(&drawn, &[]));
        assert!(same_triangle_order(&drawn, &[0, 1, 2]));
        assert!(same_triangle_order(&drawn, &[2, 1, 0]));
        assert!(!same_triangle_order(&drawn, &[1, 0, 2]));
        assert!(!same_triangle_order(&drawn, &[2, 0, 1]));
    }

    /// The priority of the thread that calls this.
    #[cfg(windows)]
    fn priority() -> i32 {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};
        // SAFETY: the calling thread's pseudo-handle is always valid for it.
        unsafe { GetThreadPriority(GetCurrentThread()) }
    }

    /// What the scene waits for is made level with the other programs where a few workers make it,
    /// behind them where there are many; what nobody waits for is always behind.
    #[test]
    #[cfg(windows)]
    fn a_few_workers_are_level_with_the_other_programs() {
        use windows_sys::Win32::System::Threading::{THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL};
        let of_a_job = |processors| {
            let (jobs, _results) = Jobs::with_parallelism(processors);
            let (tell, told) = std::sync::mpsc::channel();
            jobs.run(move || tell.send(priority()).expect("the test waits"));
            told.recv().expect("a job runs")
        };
        for few in [2, 4, FEW + 2] {
            assert_eq!(of_a_job(few), THREAD_PRIORITY_NORMAL, "{few} processors");
        }
        for many in [FEW + 3, 24] {
            assert_eq!(of_a_job(many), THREAD_PRIORITY_BELOW_NORMAL, "{many} processors");
        }
        let texture = TextureWorker::new().expect("a thread");
        assert_eq!(texture.pool.install(priority), THREAD_PRIORITY_NORMAL);
        let (jobs, _results) = Jobs::with_parallelism(4);
        let large = LargeMeshWorker::new(&jobs).expect("a thread");
        assert_eq!(large.pool.install(priority), THREAD_PRIORITY_NORMAL);
        let aside = std::thread::spawn(|| {
            background_pool_thread();
            priority()
        });
        assert_eq!(aside.join().expect("no panic"), THREAD_PRIORITY_BELOW_NORMAL);
    }

    #[test]
    fn streamed_faces_reuse_only_scratch_and_keep_the_draw_and_skin_order() {
        let triangle = aurora_assets::MeshFace {
            positions: vec![[-0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 1.0]],
            indices: vec![0, 1, 2, 2, 1, 3],
            joints: vec![[1, 2, 3, 0]; 4],
            weights: vec![[0.5, 0.25, 0.25, 0.0]; 4],
            normalized_scale: Some([1.0, 0.5, 1.5]),
        };
        let plain = aurora_assets::MeshFace {
            normals: vec![],
            uvs: vec![],
            joints: vec![],
            weights: vec![],
            ..triangle.clone()
        };
        let faces = [triangle.clone(), Default::default(), plain, triangle];
        let xf = Some(glam::Mat4::from_scale(Vec3::new(1.0, 2.0, -0.5)));
        let joints = [7, 3, 6];
        let mut stream = SerialFaces::new(xf, Some(&joints), None);
        for f in &faces {
            stream.push(f);
        }
        let (out, lo, hi) = stream.finish();
        assert_eq!((lo, hi), (Vec3::ZERO, Vec3::new(1.0, 2.0, 0.0)));
        assert_eq!(out.len(), faces.len());
        assert!(out[1].is_none());
        for i in [0, 2, 3] {
            let a = out[i].as_ref().unwrap();
            let (one, _, _) = mesh_to_faces(&faces[i..=i], xf, Some(&joints));
            let b = one[0].as_ref().unwrap();
            assert_eq!(a.indices, b.indices);
            let vertex = |v: &Vertex| (v.pos.map(f32::to_bits), v.normal, v.uv.map(f32::to_bits));
            assert!(a.vertices.iter().map(vertex).eq(b.vertices.iter().map(vertex)));
            let weights = |s: &SkinVertex| (s.joints, s.weights);
            assert_eq!(a.skin.is_some(), b.skin.is_some());
            assert!(a.skin.iter().flatten().map(weights).eq(b.skin.iter().flatten().map(weights)));
        }
        assert!(out[0].as_ref().unwrap().vertices.len() > 4);
        assert!(out[2].as_ref().unwrap().vertices.iter().all(|v| v.uv == [0.0, 0.0]));
    }

    #[test]
    fn packing_skin_pairs_keeps_the_order_of_every_nonzero_weight() {
        for mask in 0u8..16 {
            let mut s = SkinVertex {
                joints: [3, 5, 7, 11],
                weights: std::array::from_fn(|i| if mask & (1 << i) == 0 { 0 } else { 100 + i as u16 }),
            };
            let pairs = |s: SkinVertex| s.joints.into_iter().zip(s.weights).filter(|(_, w)| *w != 0).collect::<Vec<_>>();
            let before = s;
            pack_skin_pairs(std::slice::from_mut(&mut s));
            assert_eq!(s.joints[0], before.joints[0]);
            assert_eq!(s.weights[0], before.weights[0]);
            assert_eq!(pairs(s), pairs(before));
            if (mask >> 1).count_ones() == 1 {
                assert_eq!(&s.weights[2..], &[0, 0]);
            }
        }
    }

    #[test]
    fn deferred_upload_and_pick_keep_their_indices_and_face_slots() {
        let face = FaceGeom {
            vertices: [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]
                .into_iter()
                .map(|[x, y]| Vertex::new([x, y, 0.0], [0.0, 0.0, 1.0], [y, x]))
                .collect(),
            indices: vec![2, 0, 1],
            skin: None,
        };
        let prepared = PreparedGeom::mesh(vec![None, Some(face), None], Vec3::ZERO, Vec3::ONE, None);
        let [None, Some(pick), None] = prepared.pick_faces.as_slice() else {
            panic!("pick slots changed")
        };
        let [None, Some(FaceUpload::Memory(gpu)), None] = prepared.faces.as_slice() else {
            panic!("upload slots changed")
        };
        assert_eq!(gpu.indices, [2, 0, 1]);
        assert_eq!(pick.indices, gpu.indices);
        assert!(pick.own_normals, "a flat face");
        for &i in &pick.indices {
            let i = usize::from(i);
            assert_eq!(pick.positions[i], gpu.vertices[i].pos);
            assert_eq!(pick.uvs[i], gpu.vertices[i].uv);
        }
        // The two-sided collision trace must also hit from below.
        let accel = pick.accel.get_or_build(&pick.positions, &pick.indices);
        let origin = Vec3::new(0.25, 0.5, -1.0);
        let (hit, tri) = accel
            .nearest_hit(&pick.positions, &pick.indices, origin, Vec3::Z, true, f32::INFINITY)
            .unwrap();
        assert_eq!(tri, [2, 0, 1]);
        assert_eq!((hit.t, hit.u, hit.v), (1.0, 0.25, 0.25));
    }

    #[test]
    fn dense_skin_fetch_keeps_every_corner_and_the_original_pick_indices() {
        let vertex = |i: u16| Vertex {
            pos: [f32::from(i), -0.0, -1.0],
            normal: [0, 0, 127, i as i8],
            uv: [0.25, f32::from(i) / 65535.0],
        };
        let skin = |i: u16| SkinVertex {
            joints: [i as u8, 0, 1, 2],
            weights: [i, u16::MAX - i, 0, 0],
        };
        let mut order: Vec<_> = (0..=u16::MAX).map(|i| i.wrapping_mul(19321)).collect();
        order.extend([0, u16::MAX]);
        assert!(scattered_indices(&order));
        let face = FaceGeom {
            vertices: (0..=u16::MAX).map(vertex).collect(),
            skin: Some((0..=u16::MAX).map(skin).collect()),
            indices: order.clone(),
        };
        let prepared = PreparedGeom::mesh(vec![Some(face)], Vec3::ZERO, Vec3::ONE, None);
        let pick = prepared.pick_faces[0].as_ref().unwrap();
        assert_eq!(pick.indices, order);
        let Some(FaceUpload::Memory(gpu)) = &prepared.faces[0] else {
            panic!("no face")
        };
        assert_eq!(gpu.vertices.len(), 65536);
        assert_eq!(gpu.indices.len(), order.len());
        if legacy_triangle_order() {
            assert_eq!(gpu.indices[65535], u16::MAX);
            assert!(!scattered_indices(&gpu.indices));
        } else {
            assert_eq!(gpu.indices, order);
        }
        for (&old, &new) in order.iter().zip(&gpu.indices) {
            let v = gpu.vertices[usize::from(new)];
            let s = gpu.skin.as_ref().unwrap()[usize::from(new)];
            assert_eq!(pick.positions[usize::from(old)].map(f32::to_bits), v.pos.map(f32::to_bits));
            assert_eq!(pick.uvs[usize::from(old)], v.uv);
            assert_eq!(v.pos.map(f32::to_bits), vertex(old).pos.map(f32::to_bits));
            assert_eq!(v.normal, vertex(old).normal);
            assert_eq!(v.uv, vertex(old).uv);
            assert_eq!(s.joints, skin(old).joints);
            assert_eq!(s.weights, skin(old).weights);
        }
    }

    #[test]
    fn skin_fetch_keeps_unused_vertices_and_never_partly_remaps_a_bad_face() {
        let mut face = FaceGeom {
            vertices: (0..6144)
                .map(|i| Vertex {
                    pos: [i as f32; 3],
                    ..Default::default()
                })
                .collect(),
            skin: Some(vec![SkinVertex::default(); 6144]),
            indices: [6000, 1, 4000].repeat(3000),
        };
        face.indices.push(6144);
        let before = face.indices.clone();
        assert!(localize_skin_vertices(&mut face).is_none());
        assert_eq!(face.indices, before);
        face.indices.pop();
        assert_eq!(localize_skin_vertices(&mut face).unwrap(), &before[..before.len() - 1]);
        assert_eq!(face.indices, [0, 1, 2].repeat(3000));
        assert_eq!(face.vertices.len(), 6144);
        assert_eq!(face.vertices[0].pos, [6000.0; 3]);
        assert_eq!(face.vertices[3].pos, [0.0; 3]);
        assert_eq!(face.vertices[6143].pos, [6143.0; 3]);
    }

    #[test]
    fn body_and_morph_uploads_keep_the_vertex_numbers_of_the_morph_bank() {
        let indices = [6000, 1, 4000].repeat(3000);
        assert!(scattered_indices(&indices));
        let skin = SkinVertex {
            joints: [3, 5, 7, 11],
            weights: [32768, 0, 32767, 0],
        };
        for key in [GeomKey::AvatarPart(1), GeomKey::AvatarMorph { part: 1, weights: 72 }] {
            let face = FaceGeom {
                vertices: (0..6144)
                    .map(|i| Vertex {
                        pos: [i as f32; 3],
                        ..Default::default()
                    })
                    .collect(),
                indices: indices.clone(),
                skin: Some(vec![skin; 6144]),
            };
            let data = (vec![Some(face)], Vec3::ZERO, Vec3::ONE);
            let JobResult::Geometry { geom, .. } = JobResult::geometry(key, data, (1.0, 0.0), None) else {
                panic!("body upload missing")
            };
            assert!(geom.pick_faces.is_empty());
            let Some(FaceUpload::Memory(gpu)) = &geom.faces[0] else {
                panic!("body face missing")
            };
            assert_eq!(gpu.indices, indices);
            assert!(gpu.vertices.iter().enumerate().all(|(i, v)| v.pos == [i as f32; 3]));
            assert!(
                gpu.skin
                    .as_ref()
                    .unwrap()
                    .iter()
                    .all(|s| s.joints == skin.joints && s.weights == skin.weights)
            );
        }
    }

    #[test]
    fn joint_boxes_keep_vertex_order_on_ties_and_leave_nan_out() {
        let positions = [
            [-0.0, 0.0, f32::NAN],
            [0.0, -0.0, f32::INFINITY],
            [-0.0, 0.0, f32::NEG_INFINITY],
            [0.0, -0.0, f32::NAN],
        ];
        for n in 1..=positions.len() {
            let face = FaceGeom {
                vertices: positions[..n].iter().map(|&pos| Vertex { pos, ..Vertex::default() }).collect(),
                indices: Vec::new(),
                skin: Some(vec![
                    SkinVertex {
                        joints: [0, 1, 255, 1],
                        weights: [0, 0, 1, 0]
                    };
                    n
                ]),
            };
            let bounds = skin_joint_bounds(&[Some(face)]);
            let none = (Vec3::INFINITY, Vec3::NEG_INFINITY);
            let (lo, hi) = positions[..n]
                .iter()
                .copied()
                .map(Vec3::from_array)
                .fold(none, |(lo, hi), p| (p.min(lo), p.max(hi)));
            assert!(!lo.is_nan() && !hi.is_nan());
            let bits = |v: Vec3| v.to_array().map(f32::to_bits);
            assert_eq!(bounds.len(), 1);
            assert_eq!(bounds[0].joint, 255);
            assert_eq!(bits(bounds[0].min), bits(lo));
            assert_eq!(bits(bounds[0].max), bits(hi));
        }
    }

    #[test]
    fn joint_boxes_cover_every_weighted_byte_across_faces() {
        let face = |positions: &[[f32; 3]], skin| {
            Some(FaceGeom {
                vertices: positions.iter().map(|&p| Vertex::new(p, [0.0, 0.0, 1.0], [0.0; 2])).collect(),
                indices: Vec::new(),
                skin,
            })
        };
        let rigid = face(&[[90.0; 3]], None);
        assert!(skin_joint_bounds(&[None, rigid]).is_empty());
        let positions: Vec<_> = (0..=u8::MAX).map(|j| [f32::from(j); 3]).collect();
        let influences = (0..=u8::MAX)
            .map(|j| SkinVertex {
                joints: [j, 0, 255, j],
                weights: [1, 0, 0, 65534],
            })
            .collect();
        let split = SkinVertex {
            joints: [0, 255, 254, 1],
            weights: [0, 1, 0, 65534],
        };
        let bounds = skin_joint_bounds(&[
            face(&positions, Some(influences)),
            None,
            face(&[[-2.0, 3.0, 0.0]], Some(vec![split])),
        ]);
        assert_eq!(bounds.len(), 256);
        for b in bounds {
            let p = Vec3::splat(f32::from(b.joint));
            let (lo, hi) = if matches!(b.joint, 1 | 255) {
                let s = Vec3::new(-2.0, 3.0, 0.0);
                (p.min(s), p.max(s))
            } else {
                (p, p)
            };
            assert_eq!(b.min, lo);
            assert_eq!(b.max, hi);
        }
    }

    #[test]
    fn dense_faces_only_share_spare_capacity_within_the_mesh_limits() {
        let face = |vertices: usize, triangles: usize| aurora_assets::MeshFace {
            positions: vec![[0.0; 3]; vertices],
            normals: vec![[0.0; 3]; vertices],
            uvs: vec![[0.0; 2]; vertices],
            indices: vec![0; 3 * triangles],
            ..Default::default()
        };
        let mut faces = vec![face(1024, 2048); 5];
        assert_eq!(mesh_helper_limit(&faces, 0), 0);
        assert_eq!(mesh_helper_limit(&faces, 2), 2);
        assert_eq!(mesh_helper_limit(&faces, 8), 3);
        faces[1] = face(1024, 65537);
        assert_eq!(mesh_helper_limit(&faces, 8), 1);
        faces[2] = face(1024, 65537);
        assert_eq!(mesh_helper_limit(&faces, 8), 0);
        let mut large = vec![face(65536, 32768); 2];
        assert_eq!(mesh_helper_limit(&large, 2), 1);
        large.push(face(1, 0));
        assert_eq!(mesh_helper_limit(&large, 2), 0);
    }

    #[test]
    fn lighten_helpers_share_idle_capacity_and_yield_to_other_jobs() {
        assert_eq!(idle_lighten_workers(), 0);
        for (threads, shared) in [(4, 0), (6, 0), (10, 2)] {
            let (jobs, _rx) = Jobs::with_parallelism(threads);
            let owner = Busy::new(&jobs.busy);
            let free = jobs.workers() - 1;
            assert_eq!(jobs.pool.install(idle_lighten_workers), free);
            let other = Busy::new(&jobs.busy);
            assert_eq!(jobs.pool.install(idle_lighten_workers), shared);
            assert_eq!(jobs.pool.install(idle_mesh_workers), free);
            drop(other);
            jobs.in_flight.store(2, Ordering::Relaxed);
            assert_eq!(jobs.pool.install(idle_lighten_workers), shared);
            jobs.in_flight.store(0, Ordering::Relaxed);
            drop(owner);
            assert_eq!(jobs.pool.install(idle_lighten_workers), free);
            assert!(jobs.finish_for_exit(std::time::Duration::from_secs(5)));
            assert_eq!(jobs.pool.install(idle_lighten_workers), 0);
        }
    }

    #[test]
    fn mesh_staging_keeps_backpressure_through_the_last_save() {
        let (jobs, _rx) = Jobs::new();
        assert!(!jobs.pool.install(mesh_pool_closing));
        jobs.no_more_frames();
        assert!(!jobs.pool.install(mesh_pool_closing));
        assert!(jobs.finish_for_exit(std::time::Duration::from_secs(5)));
        assert!(jobs.pool.install(mesh_pool_closing));
        assert!(!mesh_pool_closing());
    }

    #[test]
    fn mesh_job_keeps_the_serial_bounds_slots_and_corner_attributes() {
        let mut panel = aurora_assets::MeshFace::default();
        for y in 0..=32u16 {
            for x in 0..=32u16 {
                let (u, v) = (f32::from(x) / 32.0, f32::from(y) / 32.0);
                panel.positions.push([u, v, -0.0]);
                panel.normals.push([0.0, 0.0, 1.0]);
                panel.uvs.push([u, v]);
                panel.joints.push([0, 1, 2, 255]);
                panel.weights.push([u, 0.0, 1.0 - u, 0.0]);
                if x != 0 && y != 0 {
                    let i = y * 33 + x;
                    panel.indices.extend([i - 34, i - 33, i - 1, i - 1, i - 33, i]);
                }
            }
        }
        let mut mirrored = panel.clone();
        for p in &mut mirrored.positions {
            p[0] = -p[0];
            p[2] = 0.0;
        }
        // Force the last face to start first.
        mirrored.indices.extend([0, 1, 33]);
        let faces = vec![panel, aurora_assets::MeshFace::default(), mirrored];
        let xform = Some(glam::Mat4::from_scale(Vec3::new(0.75, -1.5, 1.0)));
        let map = vec![1, 9, 7];
        for (xform, map) in [(xform, Some(map)), (None, None)] {
            let (a, lo, hi) = mesh_to_faces(&faces, xform, map.as_deref());
            assert_eq!(mesh_helpers(&faces), 0);
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(2)
                .start_handler(|_| MESH_POOL.set(Some(MeshPool::default())))
                .build()
                .unwrap();
            let (b, min, max) = pool.install(|| {
                assert_eq!(mesh_helpers(&faces), 1);
                let store = Arc::new(super::super::tangent_cache::Store::memory());
                mesh_job_faces(faces.clone(), xform, map.as_deref(), Some(store.clone()));
                let replay = mesh_job_faces(faces.clone(), xform, map.as_deref(), Some(store.clone()));
                assert_eq!(store.stats(), (2, 2, 0));
                replay
            });
            let bits = |v: Vec3| v.to_array().map(f32::to_bits);
            assert_eq!((bits(lo), bits(hi)), (bits(min), bits(max)));
            assert_eq!(a.len(), b.len());
            for (a, b) in a.iter().zip(&b) {
                assert_eq!(a.is_some(), b.is_some());
                if let (Some(a), Some(b)) = (a, b) {
                    assert_eq!(a.indices, b.indices);
                    let vertex = |v: &Vertex| (v.pos.map(f32::to_bits), v.normal, v.uv.map(f32::to_bits));
                    assert!(a.vertices.iter().map(vertex).eq(b.vertices.iter().map(vertex)));
                    let weights = |s: &SkinVertex| (s.joints, s.weights);
                    assert_eq!(a.skin.is_some(), b.skin.is_some());
                    assert!(a.skin.iter().flatten().map(weights).eq(b.skin.iter().flatten().map(weights)));
                }
            }
        }
    }

    #[test]
    fn a_split_skin_preserves_sources_and_clamps_the_palette() {
        let mut f = aurora_assets::MeshFace {
            positions: vec![[0.; 3]; 4],
            joints: vec![[0, 1, 2, 3], [7, 254, 255, 1], [9, 0, 2, 3], [1, 2, 3, 4]],
            weights: vec![[1., 0., 0., 0.], [0.2, 0.3, 0.4, 0.1], [0.5, 0.5, 0., 0.], [0., 0., 0.5, 0.5]],
            ..Default::default()
        };
        let sources = [1, 3, 1, 0, 3, 1];
        let map: Vec<_> = (0..300).map(|i| (31 + i * 19) as u8).collect();
        for n in [1, 3, 10, 255, 256, 300] {
            let joints = &map[..n];
            let out = face_skin(&f, Some(&sources), Some(joints)).unwrap();
            assert_eq!(out.len(), sources.len());
            for (p, &source) in out.iter().zip(&sources) {
                let i = source as usize;
                assert_eq!(p.joints, f.joints[i].map(|j| joints[(j as usize).min(n - 1)]));
                assert_eq!(p.weights, f.weights[i].map(aurora_render::pack_skin_weight));
            }
        }
        f.weights.pop();
        let fallback = face_skin(&f, Some(&sources), Some(&map)).unwrap();
        assert_eq!(fallback.len(), sources.len());
        assert!(fallback.iter().all(|p| p.joints == [map[0]; 4] && p.weights == [u16::MAX, 0, 0, 0]));
        assert!(face_skin(&f, Some(&sources), Some(&[])).is_none());
        assert!(face_skin(&f, None, None).is_none());
    }

    #[test]
    fn a_rigged_face_with_missing_weights_initializes_every_vertex() {
        let face = aurora_assets::MeshFace {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            ..Default::default()
        };
        let (faces, _, _) = mesh_to_faces(std::slice::from_ref(&face), None, Some(&[7, 3]));
        let geom = faces[0].as_ref().unwrap();
        let skin = geom.skin.as_ref().unwrap();
        assert_eq!(skin.len(), geom.vertices.len());
        assert!(skin.iter().all(|s| s.joints == [7; 4] && s.weights == [u16::MAX, 0, 0, 0]));
        let (faces, _, _) = mesh_to_faces(&[face], None, None);
        assert!(faces[0].as_ref().unwrap().skin.is_none());
    }

    #[test]
    fn rigged_skin_parity_bounds_indices_before_mapping_and_keeps_weights() {
        let face = aurora_assets::MeshFace {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            joints: vec![[0, 1, 2, 0], [3, 254, 255, 1], [2, 0, 1, 255]],
            weights: vec![[0.25; 4], [0.5, 0.25, 0.25, 0.0], [1.0, 0.0, 0.0, 0.0]],
            ..Default::default()
        };
        let (faces, _, _) = mesh_to_faces(std::slice::from_ref(&face), None, Some(&[7, 3, 9]));
        let vertices = faces[0].as_ref().unwrap().skin.as_ref().unwrap();
        assert_eq!(vertices[0].joints, [7, 3, 9, 7], "valid indices retain their mapping");
        assert_eq!(
            vertices[1].joints,
            [9, 9, 9, 3],
            "invalid indices clamp to the last mesh joint before mapping"
        );
        assert_eq!(vertices[1].weights, [32768, 16384, 16384, 0]);
        assert_eq!(vertices[2].joints, [9, 7, 3, 9]);
        let (faces, _, _) = mesh_to_faces(&[face], None, Some(&[]));
        assert!(faces[0].as_ref().unwrap().skin.is_none(), "an empty palette cannot skin vertices");
    }

    /// A 32 x 32 image: `leaf(x, y)` solid or clear, solid texels `rgb`.
    fn image(rgb: [u8; 3], leaf: impl Fn(usize, usize) -> bool) -> Vec<u8> {
        let mut px = Vec::with_capacity(32 * 32 * 4);
        for y in 0..32 {
            for x in 0..32 {
                let a = if leaf(x, y) { 255 } else { 0 };
                px.extend_from_slice(&[rgb[0], rgb[1], rgb[2], a]);
            }
        }
        px
    }

    #[test]
    fn foliage_is_a_leafy_colour_with_many_fine_holes() {
        // speckled leaves: a hash pattern, about half solid
        let speckled = |x: usize, y: usize| !(x * 7 + y * 13 + (x * y) % 5).is_multiple_of(3);
        assert!(classify_foliage(&image([60, 110, 30], speckled), 32, 32), "green leaves");
        assert!(classify_foliage(&image([170, 90, 20], speckled), 32, 32), "autumn leaves");
        // the same holes in grey (a chain-link fence) or blue: not leaves
        assert!(!classify_foliage(&image([120, 120, 120], speckled), 32, 32), "grey");
        assert!(!classify_foliage(&image([40, 60, 160], speckled), 32, 32), "blue");
        // a green decal: one solid disc in the middle, few edges
        let disc = |x: usize, y: usize| (x as f32 - 15.5).hypot(y as f32 - 15.5) < 10.0;
        assert!(!classify_foliage(&image([60, 110, 30], disc), 32, 32), "a decal");
        // all solid or all clear: no holes
        assert!(!classify_foliage(&image([60, 110, 30], |_, _| true), 32, 32));
        assert!(!classify_foliage(&image([60, 110, 30], |_, _| false), 32, 32));
        // too small or short data
        assert!(!classify_foliage(&[0; 16], 2, 2));
    }

    #[test]
    fn the_foliage_level_is_the_largest_of_64_px_or_less_in_rgba() {
        let mips = vec![
            (128, 128, vec![0u8; 128 * 128 * 4]),
            (64, 64, vec![7u8; 64 * 64 * 4]),
            (32, 32, vec![0u8; 32 * 32 * 4]),
        ];
        let (px, w, h) = foliage_level(&mips).expect("a level");
        assert_eq!((w, h, px[0]), (64, 64, 7));
        // BC7 blocks are decoded
        let bc7 = vec![(8, 8, vec![0u8; 4 * 16])];
        let (px, w, h) = foliage_level(&bc7).expect("decoded");
        assert_eq!((w, h, px.len()), (8, 8, 8 * 8 * 4));
        assert!(foliage_level(&[]).is_none());
    }

    #[test]
    fn alpha_classes() {
        let opaque = vec![255u8; 64];
        assert_eq!(classify_alpha(&opaque), AlphaKind::Opaque);
        let mut mask = vec![255u8; 400];
        for i in (3..200).step_by(4) {
            mask[i] = 0;
        }
        assert_eq!(classify_alpha(&mask), AlphaKind::Mask);
        let mut blend = vec![255u8; 400];
        for i in (3..400).step_by(4) {
            blend[i] = 128;
        }
        assert_eq!(classify_alpha(&blend), AlphaKind::Blend);
    }

    #[test]
    fn alpha_class_thresholds_are_strict_across_blocks() {
        let classify = |total, transparent, partial| {
            let mut px = [0, 0, 0, 255u8].repeat(total);
            for (i, p) in px.as_chunks_mut::<4>().0.iter_mut().rev().take(transparent).enumerate() {
                p[3] = if i < partial { 13 } else { 12 };
            }
            classify_alpha(&px)
        };
        // At least 2% of all pixels, or at least 5% of the transparent ones.
        assert_eq!(classify(50, 21, 1), AlphaKind::Blend);
        assert_eq!(classify(51, 21, 1), AlphaKind::Mask);
        assert_eq!(classify(51, 20, 1), AlphaKind::Blend);
        assert_eq!(classify(8193, 8193, 163), AlphaKind::Mask);
        assert_eq!(classify(8193, 8193, 164), AlphaKind::Blend);
        for (a, class) in [(242, AlphaKind::Blend), (243, AlphaKind::Mask), (249, AlphaKind::Mask)] {
            assert_eq!(classify_alpha(&[0, 0, 0, a]), class);
        }
        let mut px = [0, 0, 0, 255u8].repeat(4097);
        *px.last_mut().unwrap() = 254;
        assert_eq!(classify_texture_alpha(&px, true), (AlphaKind::Opaque, true));
    }

    #[test]
    fn channel_expansion_and_alpha_match_the_scalar_reference() {
        let bytes: Vec<u8> = (0..=255).collect();
        for channels in 0..=6 {
            for len in 0..=bytes.len() {
                let src = &bytes[..len];
                assert_eq!(to_rgba(channels, src, 31), reference_rgba(channels, src, 31));
            }
        }
        for alpha in 0..=255 {
            let mut px = [0, 0, 0, 255u8].repeat(4097);
            px[3] = alpha;
            assert_eq!(classify_texture_alpha(&px, true), reference_texture_alpha(&px));
            assert_eq!(classify_texture_alpha(&px[..7], true), reference_texture_alpha(&px[..7]));
        }
    }

    #[test]
    fn rgb_expansion_handles_short_and_extra_pixels() {
        let data = [1, 2, 3, 4, 5, 6, 7, 8, 9];
        assert!(to_rgba(3, &data, 0).is_empty());
        assert_eq!(to_rgba(3, &data, 2), [1, 2, 3, 255, 4, 5, 6, 255]);
        for len in 3..6 {
            assert_eq!(to_rgba(3, &data[..len], 2), [1, 2, 3, 255, 128, 128, 128, 255]);
        }
        assert_eq!(to_rgba(0, &data, 1), [1, 1, 1, 255]);
        assert_eq!(to_rgba(2, &data[..3], 2), [1, 1, 1, 2, 128, 128, 128, 255]);
        assert_eq!(to_rgba(4, &data[..7], 2), [1, 2, 3, 4, 128, 128, 128, 255]);
        assert_eq!(to_rgba(5, &data, 2), [1, 2, 3, 4, 6, 7, 8, 9]);
    }

    #[test]
    fn rgba_expand() {
        assert_eq!(to_rgba(1, &[10, 20], 2), vec![10, 10, 10, 255, 20, 20, 20, 255]);
        assert_eq!(to_rgba(3, &[1, 2, 3], 1), vec![1, 2, 3, 255]);
    }

    /// #1689: many batches at once (a login among 116,000 objects) must not
    /// nest on a pool thread's stack. Each item notes how deep its thread's
    /// stack is; the deepest must stay near the shallowest.
    #[test]
    fn batches_of_jobs_do_not_nest_on_a_thread_stack() {
        use std::collections::HashMap;
        use std::sync::Mutex;
        let (jobs, results) = Jobs::new();
        // per thread: the lowest and highest address of a local seen
        let seen: Arc<Mutex<HashMap<std::thread::ThreadId, (usize, usize)>>> = Arc::default();
        let elsewhere = Arc::new(AtomicUsize::new(0));
        let (batches, items) = (200usize, 64usize);
        for _ in 0..batches {
            let seen = seen.clone();
            let elsewhere = elsewhere.clone();
            jobs.spawn_many((0..items).collect(), move |_| {
                // on the background pool, never on the frame's (frame_par.rs)
                if !std::thread::current().name().is_some_and(|n| n.starts_with("aurora-jobs-")) {
                    elsewhere.fetch_add(1, Ordering::Relaxed);
                }
                let local = 0u8;
                let at = std::hint::black_box(&local) as *const u8 as usize;
                std::thread::sleep(std::time::Duration::from_micros(50));
                let mut seen = seen.lock().expect("lock");
                let e = seen.entry(std::thread::current().id()).or_insert((at, at));
                e.0 = e.0.min(at);
                e.1 = e.1.max(at);
                JobResult::Done
            });
        }
        for _ in 0..batches * items {
            results.recv_timeout(std::time::Duration::from_secs(30)).expect("every job reports");
        }
        let deepest = seen.lock().expect("lock").values().map(|(lo, hi)| hi - lo).max().unwrap_or(0);
        assert!(deepest < 64 * 1024, "jobs nested {deepest} bytes deep on one thread's stack");
        assert_eq!(elsewhere.load(Ordering::Relaxed), 0, "jobs ran outside the background pool");
    }

    #[test]
    fn optional_jobs_yield_even_to_work_without_a_result_and_to_quit() {
        let (jobs, _) = Jobs::with_parallelism(4);
        assert_eq!(jobs.idle_workers(), 2);
        let busy = Busy::new(&jobs.busy);
        assert_eq!(jobs.pending(), 0);
        assert_eq!(jobs.idle_workers(), 0);
        drop(busy);
        assert_eq!(jobs.idle_workers(), 2);
        jobs.no_more_frames();
        assert_eq!(jobs.idle_workers(), 0);
    }

    #[test]
    fn large_mesh_admission_counts_only_complete_faces_and_bounds_allocations() {
        let mut faces = vec![aurora_assets::MeshFace {
            positions: vec![[0.; 3]; 3],
            normals: vec![[0.; 3]; 3],
            uvs: vec![[0.; 2]; 3],
            indices: vec![0; 65535],
            ..Default::default()
        }];
        assert_eq!(large_mesh_candidate(&faces), None);
        faces[0].indices.extend([0, 1, 2]);
        assert_eq!(large_mesh_candidate(&faces), Some(65538));
        faces[0].uvs.clear();
        assert_eq!(large_mesh_candidate(&faces), None);
        faces[0].uvs.resize(3, [0.; 2]);
        // Even a second face with empty streams can retain a large allocation.
        faces.push(aurora_assets::MeshFace {
            indices: Vec::with_capacity(LARGE_MESH_BYTES / size_of::<u16>()),
            ..Default::default()
        });
        assert_eq!(large_mesh_candidate(&faces), None);
    }

    #[test]
    fn large_mesh_does_not_hold_the_only_shared_worker_or_overfill_the_queue() {
        if !isolate_large_meshes() {
            return;
        }
        let (jobs, results) = Jobs::with_parallelism(2);
        let wait = std::time::Duration::from_secs(30);
        let key = GeomKey::Mesh {
            id: Uuid::nil(),
            lod: 3,
            alt: 0,
        };
        let level = || {
            vec![aurora_assets::MeshFace {
                positions: vec![[0.; 3]; 3],
                normals: vec![[0.; 3]; 3],
                uvs: vec![[0.; 2]; 3],
                indices: vec![0; 65538],
                ..Default::default()
            }]
        };
        let (started, ready) = crossbeam_channel::bounded(1);
        let (release, blocked) = crossbeam_channel::bounded(1);
        let pool = jobs.clone();
        jobs.spawn(move || {
            pool.finish_mesh(key, 1, level(), None, move |faces| {
                assert!(on_large_mesh_worker());
                assert_eq!(faces[0].indices.len(), 65538);
                started.send(()).unwrap();
                blocked.recv_timeout(wait).unwrap();
                JobResult::GeometrySame { key, build: 1 }
            })
        });
        ready.recv_timeout(wait).unwrap();
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::Done)));
        // The slow continuation is still blocked. A short job can finish.
        jobs.spawn(|| JobResult::Done);
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::Done)));
        assert_eq!(jobs.pending(), 1);
        let worker = jobs.large_mesh_worker.get().unwrap().as_ref().unwrap();
        let slots: Vec<_> = (1..LARGE_MESH_LIMIT).map(|_| worker.claim().unwrap()).collect();
        assert!(worker.claim().is_none());
        let inline = jobs.finish_mesh(key, 2, level(), None, move |_| JobResult::GeometrySame { key, build: 2 });
        assert!(matches!(inline, JobResult::GeometrySame { .. }));
        drop(slots);
        release.send(()).unwrap();
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::GeometrySame { key: got, build: 1 }) if got == key));
        assert_eq!(jobs.pending(), 0);
        assert_eq!(worker.active.load(Ordering::Acquire), 0);
        assert!(jobs.finish_for_exit(wait));
    }

    #[test]
    fn queued_mesh_writes_leave_the_decode_pool_free_and_finish_at_exit() {
        let (jobs, results) = Jobs::with_parallelism(2);
        let wait = std::time::Duration::from_secs(30);
        let (release, blocked) = crossbeam_channel::bounded(1);
        let (post, receive) = crossbeam_channel::unbounded();
        let start = post.clone();
        jobs.save_mesh(1024, move || {
            start.send(1).unwrap();
            let _ = blocked.recv();
        });
        assert_eq!(receive.recv_timeout(wait), Ok(1));
        let next = post.clone();
        jobs.clone().save_mesh(2048, move || next.send(2).unwrap());
        assert_eq!(jobs.pending(), 0);
        assert_eq!(jobs.idle_workers(), jobs.workers());
        assert_eq!(jobs.spare_workers(), jobs.workers());
        assert!(jobs.mesh_queued.load(Ordering::Relaxed) >= 3072);
        jobs.spawn(|| JobResult::Done);
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::Done)));
        // A job over the byte limit can still use the existing pool.
        jobs.save_mesh(usize::MAX, move || post.send(3).unwrap());
        assert_eq!(receive.recv_timeout(wait), Ok(3));
        assert!(!jobs.finish_for_exit(std::time::Duration::ZERO));
        release.send(()).unwrap();
        assert!(jobs.finish_for_exit(wait));
        assert_eq!(receive.recv_timeout(wait), Ok(2));
        assert_eq!(jobs.mesh_queued.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn raw_cache_allows_only_one_save_if_the_writer_cannot_start() {
        let (jobs, _) = Jobs::with_parallelism(4);
        assert!(jobs.raw.threads.set(None).is_ok());
        let (release, blocked) = crossbeam_channel::bounded(1);
        assert!(jobs.try_raw_write(1, || move || {
            let _ = blocked.recv();
        }));
        assert!(!jobs.try_raw_write(1, || || {}));
        release.send(()).unwrap();
        assert!(jobs.finish_for_exit(std::time::Duration::from_secs(30)));
        assert_eq!(jobs.raw.reserved.load(Ordering::Acquire), 0);
    }

    #[test]
    fn raw_cache_backpressure_never_uses_the_only_decoder() {
        let (jobs, results) = Jobs::with_parallelism(2);
        let wait = std::time::Duration::from_secs(30);
        let (release, blocked) = crossbeam_channel::bounded(1);
        let (post, started) = crossbeam_channel::bounded(1);
        // Even a single oversized asset must make progress, alone.
        assert!(jobs.try_raw_write(usize::MAX, || move || {
            post.send(std::thread::current().name().unwrap().to_owned()).unwrap();
            let _ = blocked.recv();
        }));
        assert!(started.recv_timeout(wait).unwrap().starts_with("aurora-mesh-writer-"));
        assert_eq!(jobs.raw.reserved.load(Ordering::Relaxed), 48 << 20);
        for _ in 0..1056 {
            assert!(!jobs.clone().try_raw_write(1, || -> fn() { panic!("prepared on overflow") }));
        }
        assert_eq!(jobs.pending(), 0);
        assert_eq!(jobs.busy.load(Ordering::Relaxed), 0);
        jobs.spawn_texture_or(|| JobResult::Done, || unreachable!());
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::Done)));
        assert!(jobs.texture_worker.get().is_none());
        assert!(!jobs.finish_for_exit(std::time::Duration::ZERO));
        release.send(()).unwrap();
        assert!(jobs.finish_for_exit(wait));
        assert_eq!(jobs.raw.reserved.load(Ordering::Acquire), 0);
    }

    #[test]
    fn a_downloaded_asset_is_written_apart_from_the_workers_that_made_it() {
        let folder = std::env::temp_dir().join(format!("aurora-raw-writer-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let (jobs, results) = Jobs::with_parallelism(2);
        let wait = std::time::Duration::from_secs(60);
        let (release, blocked) = crossbeam_channel::bounded(1);
        let (post, started) = crossbeam_channel::bounded(1);
        // (the one thread of a pool of this size)
        assert!(jobs.try_raw_write(1, || move || {
            post.send(()).unwrap();
            let _ = blocked.recv();
        }));
        started.recv_timeout(wait).unwrap();
        let files = ["a", "b"].map(|name| folder.join(name));
        for (n, path) in files.iter().enumerate() {
            let (writer, path) = (jobs.raw_writer(), path.clone());
            jobs.kept().spawn(move || {
                writer.keep(path, vec![n as u8; 100]);
                JobResult::Done
            });
            // (the only worker is free again though the disk is busy)
            assert!(matches!(results.recv_timeout(wait), Ok(JobResult::Done)));
        }
        assert!(files.iter().all(|path| !path.exists()));
        // Too much waits: the one that brings more writes it.
        let large = folder.join("large");
        jobs.raw_writer().keep(large.clone(), vec![7; RawWriter::LIMIT as usize]);
        assert_eq!(crate::cache::read(&large).unwrap().len(), RawWriter::LIMIT as usize);
        assert!(!jobs.finish_for_exit(std::time::Duration::ZERO), "the quit waits for the files");
        release.send(()).unwrap();
        assert!(jobs.finish_for_exit(wait));
        for (n, path) in files.iter().enumerate() {
            assert_eq!(crate::cache::read(path).unwrap(), vec![n as u8; 100]);
        }
        assert_eq!(jobs.raw.reserved.load(Ordering::Acquire), 0);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_small_files_that_wait_leave_the_meshes_their_places() {
        let folder = std::env::temp_dir().join(format!("aurora-raw-writer-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let (jobs, _results) = Jobs::with_parallelism(2);
        let (release, blocked) = crossbeam_channel::bounded(1);
        // (the one thread of a pool of this size)
        assert!(jobs.try_raw_write(1, || move || {
            let _ = blocked.recv();
        }));
        for n in 0..70 {
            jobs.raw_writer().keep(folder.join(n.to_string()), vec![n; 10]);
        }
        assert!((1..64).all(|_| jobs.try_raw_write(1, || || {})));
        assert!(!jobs.try_raw_write(1, || -> fn() { panic!("prepared on overflow") }), "64 meshes");
        release.send(()).unwrap();
        // (70 files, one after the other)
        assert!(jobs.finish_for_exit(std::time::Duration::from_secs(120)));
        assert_eq!(jobs.raw.meshes.load(Ordering::Acquire), 0);
        assert!((0..70u8).all(|n| crate::cache::read(folder.join(n.to_string())).is_ok_and(|bytes| bytes == [n; 10])));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_texture_decode_progresses_while_the_only_shared_worker_is_busy() {
        let (jobs, results) = Jobs::with_parallelism(2);
        let wait = std::time::Duration::from_secs(30);
        // When the pool is free there is no extra thread.
        jobs.spawn_texture_or(|| JobResult::Done, || unreachable!());
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::Done)));
        assert!(jobs.texture_worker.get().is_none());
        let (started, ready) = crossbeam_channel::bounded(1);
        let (release, blocked) = crossbeam_channel::bounded(1);
        jobs.spawn(move || {
            started.send(()).unwrap();
            let _ = blocked.recv();
            JobResult::Done
        });
        ready.recv_timeout(wait).expect("shared pool occupied");

        // A failed job frees the dedicated slot before its result arrives.
        let id = Uuid::from_u128(42);
        jobs.spawn_texture_or(|| panic!("decoder bug"), move || JobResult::TextureFailed { id, rejection: None });
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::TextureFailed { id: got, .. }) if got == id));
        jobs.clone().spawn_texture_or(|| JobResult::Done, || unreachable!());
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::Done)));
        assert_eq!(jobs.pending(), 1);
        release.send(()).unwrap();
        assert!(jobs.finish_for_exit(wait));
        assert_eq!(jobs.pending(), 0);
    }

    #[test]
    fn a_worker_is_lent_to_a_common_work_when_the_small_pool_is_busy() {
        let (jobs, _results) = Jobs::with_parallelism(2);
        let wait = std::time::Duration::from_secs(60);
        // a free pool: one of its own, and half of it is no more than that
        let (told, heard) = crossbeam_channel::unbounded();
        let tell = {
            let told = told.clone();
            move |crew: &Crew| {
                let name = std::thread::current().name().unwrap_or_default().to_owned();
                told.send((name, crew.others_wait(), crew.share(), crew.idle())).unwrap();
            }
        };
        assert_eq!((jobs.crew(1), jobs.texture_worker_is_free()), (1, false));
        jobs.call_workers(1, tell.clone());
        let (name, others, share, idle) = heard.recv_timeout(wait).unwrap();
        assert!(name.starts_with("aurora-jobs-"), "{name}");
        assert_eq!((others, share, idle), (false, 0, 0));
        assert!(jobs.texture_worker.get().is_none());
        while jobs.pending() > 0 || jobs.busy.load(Ordering::Acquire) > 0 {
            std::thread::yield_now();
        }
        // a busy one: the thread of its own, that keeps nobody waiting
        let (release, blocked) = crossbeam_channel::bounded::<()>(0);
        let (started, ready) = crossbeam_channel::bounded(1);
        jobs.execute(move || {
            started.send(()).unwrap();
            let _ = blocked.recv();
        });
        ready.recv_timeout(wait).unwrap();
        assert!(jobs.texture_worker_is_free());
        let of_the_pool = Crew {
            closing: jobs.closing.clone(),
            load: jobs.load(),
            lent: false,
            inside: false,
        };
        assert_eq!(of_the_pool.share(), 0, "its only worker leaves");
        let slot = jobs.texture_slot().map(|(_, slot)| slot).unwrap();
        assert_eq!(of_the_pool.share(), 1, "but not because of the one that is lent");
        drop(slot);
        let (go, wait_for_it) = crossbeam_channel::bounded::<()>(0);
        let (began, begun) = crossbeam_channel::bounded(2);
        jobs.call_workers(2, move |crew| {
            began.send(()).unwrap();
            let _ = wait_for_it.recv();
            tell(crew);
        });
        begun.recv_timeout(wait).expect("the one lent has it");
        assert_eq!(jobs.crew(1), 2, "half of the pool, and the one lent");
        assert!(!jobs.texture_worker_is_free());
        assert!(!jobs.finish_for_exit(std::time::Duration::ZERO), "the quit counts it");
        drop(go);
        let (name, others, share, idle) = heard.recv_timeout(wait).unwrap();
        assert_eq!(name, "aurora-texture");
        // (the second call waits for the pool: it is not one of the others)
        assert_eq!((others, share, idle), (false, usize::MAX, 0));
        drop(release);
        assert!(jobs.finish_for_exit(wait));
        assert_eq!((jobs.pending(), jobs.aside.load(Ordering::Acquire)), (0, 0));
        // larger pools have enough of their own
        let (jobs, _results) = Jobs::with_parallelism(8);
        assert_eq!((jobs.crew(6), jobs.texture_slot().is_none()), (6, true));
    }

    /// A common work that takes every worker it may have while it `waits`,
    /// and holds them until its gate opens.
    struct Hungry {
        waits: AtomicBool,
        crew: AtomicUsize,
        came: Sender<(bool, usize)>,
        gate: Receiver<()>,
    }

    impl CommonWork for Hungry {
        fn take_in(&self, part: usize) -> bool {
            let one_more = |n| (n < part).then_some(n + 1);
            self.waits.load(Ordering::Relaxed) && self.crew.try_update(Ordering::Relaxed, Ordering::Relaxed, one_more).is_ok()
        }

        fn help(self: Arc<Self>, crew: &Crew) {
            self.came.send((crew.others_wait(), crew.share())).unwrap();
            let _ = self.gate.recv();
            self.crew.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// Six workers and their common work, with what tells who came to it and
    /// what opens its gate.
    fn hungry() -> (Jobs, Arc<Hungry>, Receiver<(bool, usize)>, Sender<()>) {
        let (jobs, _results) = Jobs::with_parallelism(8);
        let (came, heard) = crossbeam_channel::unbounded();
        let (open, gate) = crossbeam_channel::bounded(0);
        let work = Arc::new(Hungry {
            waits: AtomicBool::new(true),
            crew: AtomicUsize::new(0),
            came,
            gate,
        });
        let common: Weak<Hungry> = Arc::downgrade(&work);
        jobs.share_with(common);
        (jobs, work, heard, open)
    }

    #[test]
    fn half_of_the_workers_go_to_the_common_work_before_the_jobs_that_were_there_first() {
        let (jobs, work, came, open) = hungry();
        work.waits.store(false, Ordering::Relaxed);
        let wait = std::time::Duration::from_secs(60);
        let (free, busy) = crossbeam_channel::bounded::<()>(0);
        for _ in 0..6 {
            let busy = busy.clone();
            jobs.run(move || {
                let _ = busy.recv();
            });
        }
        // each of these keeps its worker
        let (end, held) = crossbeam_channel::bounded::<()>(0);
        let (began, begun) = crossbeam_channel::unbounded();
        for n in 0..100 {
            let (began, held) = (began.clone(), held.clone());
            jobs.run(move || {
                began.send(n).unwrap();
                let _ = held.recv();
            });
        }
        work.waits.store(true, Ordering::Relaxed);
        drop(free);
        for _ in 0..3 {
            assert_eq!(came.recv_timeout(wait), Ok((true, 3)), "a part of six, and others wait");
        }
        let mut first: Vec<usize> = (0..3).map(|_| begun.recv_timeout(wait).unwrap()).collect();
        assert!(came.is_empty() && begun.is_empty(), "nobody else is free");
        // nothing waits there any more: the jobs that they put back come next
        work.waits.store(false, Ordering::Relaxed);
        drop(open);
        first.extend((0..3).map(|_| begun.recv_timeout(wait).unwrap()));
        first.sort_unstable();
        assert_eq!(first, [0, 1, 2, 3, 4, 5]);
        drop(end);
        assert!(jobs.finish_for_exit(wait));
        let mut all: Vec<usize> = first.into_iter().chain(begun.try_iter()).collect();
        all.sort_unstable();
        assert_eq!(all, (0..100).collect::<Vec<_>>(), "each job once");
        assert_eq!((jobs.pending(), work.crew.load(Ordering::Relaxed)), (0, 0));
    }

    #[test]
    fn a_worker_in_the_middle_of_a_job_never_goes_to_the_common_work() {
        let (jobs, work, came, _open) = hungry();
        work.waits.store(false, Ordering::Relaxed);
        let wait = std::time::Duration::from_secs(60);
        let (end, held) = crossbeam_channel::bounded::<()>(0);
        let (began, begun) = crossbeam_channel::unbounded();
        for _ in 0..5 {
            let (began, held) = (began.clone(), held.clone());
            jobs.run(move || {
                began.send(()).unwrap();
                let _ = held.recv();
            });
        }
        (0..5).for_each(|_| begun.recv_timeout(wait).unwrap());
        // the sixth waits for a part of its own job, and runs others meanwhile
        let (told, heard) = crossbeam_channel::unbounded();
        let inside = jobs.clone();
        jobs.run(move || {
            work.waits.store(true, Ordering::Relaxed);
            let tell = told.clone();
            inside.run(move || tell.send((false, 0)).unwrap());
            inside.call_workers(1, move |crew| told.send((crew.others_wait(), crew.share())).unwrap());
            while rayon::yield_now() == Some(rayon::Yield::Executed) {}
            work.waits.store(false, Ordering::Relaxed);
        });
        // that job at once, and a call that gives its place back
        let mut both: Vec<(bool, usize)> = (0..2).map(|_| heard.recv_timeout(wait).unwrap()).collect();
        both.sort_unstable();
        assert_eq!(both, [(false, 0), (true, 0)]);
        drop(end);
        assert!(jobs.finish_for_exit(wait));
        assert!(came.is_empty());
    }

    #[test]
    fn calls_that_wait_are_not_jobs_that_wait() {
        let (jobs, _results) = Jobs::with_parallelism(8);
        let wait = std::time::Duration::from_secs(60);
        let (end, held) = crossbeam_channel::bounded::<()>(0);
        let hold = |n| {
            let held = held.clone();
            jobs.call_workers(n, move |_| {
                let _ = held.recv();
            });
        };
        hold(9);
        // six hold the workers, or will: the three others are calls as well
        assert_eq!((jobs.crew(6), jobs.idle()), (6, 0));
        jobs.run(|| ());
        while jobs.calls.load(Ordering::Relaxed) > 3 {
            std::thread::yield_now();
        }
        assert_eq!(jobs.crew(6), 3, "that one waits");
        drop(end);
        assert!(jobs.finish_for_exit(wait));
        assert_eq!(jobs.calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_common_work_that_panics_is_no_longer_counted() {
        let (jobs, _results) = Jobs::with_parallelism(2);
        let wait = std::time::Duration::from_secs(60);
        let (began, begun) = crossbeam_channel::bounded(1);
        jobs.call_workers(1, move |_| {
            began.send(()).unwrap();
            panic!("a bug of the workshop");
        });
        begun.recv_timeout(wait).expect("a worker has it");
        assert!(jobs.finish_for_exit(wait));
        assert_eq!((jobs.pending(), jobs.busy.load(Ordering::Acquire)), (0, 0));
    }

    /// A worker of the pool that is at something else until the sender goes.
    fn holds_the_only_worker(jobs: &Jobs) -> Sender<()> {
        let (release, blocked) = crossbeam_channel::bounded::<()>(0);
        jobs.run(move || {
            let _ = blocked.recv();
        });
        release
    }

    #[test]
    fn nobody_is_called_after_the_quits_wait() {
        let (jobs, _results) = Jobs::with_parallelism(2);
        assert!(jobs.finish_for_exit(std::time::Duration::from_secs(60)));
        // (a call would wait for that one)
        let _busy = holds_the_only_worker(&jobs);
        jobs.call_workers(1, |_| ());
        assert_eq!(jobs.pending(), 0);
    }

    #[test]
    fn a_worker_called_before_the_quit_does_not_begin_after_it() {
        let (jobs, _results) = Jobs::with_parallelism(2);
        jobs.without_texture_worker();
        let busy = holds_the_only_worker(&jobs);
        let (told, heard) = crossbeam_channel::unbounded::<()>();
        jobs.call_workers(1, move |_| told.send(()).unwrap());
        assert!(!jobs.finish_for_exit(std::time::Duration::ZERO), "the quit waits for both");
        drop(busy);
        assert!(jobs.finish_for_exit(std::time::Duration::from_secs(60)));
        assert!(heard.recv().is_err(), "it began");
    }

    #[test]
    fn only_one_decode_can_leave_the_shared_pool_and_quit_counts_it() {
        let (jobs, results) = Jobs::with_parallelism(2);
        let wait = std::time::Duration::from_secs(30);
        let (release, blocked) = crossbeam_channel::bounded(1);
        jobs.run(move || {
            let _ = blocked.recv();
        });
        let (started, ready) = crossbeam_channel::bounded(1);
        let (finish, held) = crossbeam_channel::bounded(1);
        jobs.spawn_texture_or(
            move || {
                started.send(()).unwrap();
                let _ = held.recv();
                JobResult::Done
            },
            || unreachable!(),
        );
        ready.recv_timeout(wait).expect("texture worker occupied");
        let id = Uuid::from_u128(7);
        jobs.clone()
            .spawn_texture_or(move || JobResult::TextureFailed { id, rejection: None }, || unreachable!());
        assert_eq!(jobs.pending(), 2);
        release.send(()).unwrap();
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::TextureFailed { id: got, .. }) if got == id));
        assert_eq!(jobs.pending(), 1);
        assert!(!jobs.finish_for_exit(std::time::Duration::ZERO));
        finish.send(()).unwrap();
        assert!(jobs.finish_for_exit(wait));
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::Done)));
        assert_eq!(jobs.pending(), 0);
    }

    #[test]
    fn one_decode_worker_can_make_progress_while_a_kept_save_waits() {
        let (jobs, results) = Jobs::with_parallelism(2);
        assert_eq!(jobs.workers(), 1);
        let wait = std::time::Duration::from_secs(10);
        let (started, ready) = crossbeam_channel::bounded(1);
        let (resume, paused) = crossbeam_channel::bounded(1);
        jobs.kept().spawn_many(vec![()], move |()| {
            started.send(()).unwrap();
            let _ = paused.recv();
            JobResult::Done
        });
        ready.recv_timeout(wait).unwrap();
        let id = Uuid::from_u128(42);
        jobs.spawn(move || JobResult::TextureFailed { id, rejection: None });
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::TextureFailed { id: got, .. }) if got == id));
        resume.send(()).unwrap();
        assert!(jobs.finish_for_exit(wait));
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::Done)));
    }

    /// A job that panics leaves the viewer running: its result is its
    /// failure (or `Done`), `in_flight` is given back, and the pool goes on
    /// with the next jobs.
    #[test]
    fn a_panicking_job_sends_a_failure_and_is_counted_as_finished() {
        let (jobs, results) = Jobs::new();
        let id = Uuid::from_u128(7);
        let wait = std::time::Duration::from_secs(30);
        jobs.spawn_or(|| panic!("decoder bug"), move || JobResult::TextureFailed { id, rejection: None });
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::TextureFailed { id: got, .. }) if got == id));
        jobs.spawn(|| panic!("decoder bug"));
        assert!(matches!(results.recv_timeout(wait), Ok(JobResult::Done)));
        // in a batch: the item that panics comes back as `Done`, the others
        // as they are
        jobs.spawn_many(vec![0u32, 1, 2], move |i| {
            if i == 1 {
                panic!("decoder bug");
            }
            JobResult::TextureFailed {
                id: Uuid::from_u128(i.into()),
                rejection: None,
            }
        });
        let (mut done, mut others) = (0, 0);
        for _ in 0..3 {
            match results.recv_timeout(wait) {
                Ok(JobResult::Done) => done += 1,
                Ok(JobResult::TextureFailed { .. }) => others += 1,
                _ => panic!("every item sends a result"),
            }
        }
        assert_eq!((done, others), (1, 2));
        assert_eq!(caught(|| -> u8 { panic!("decoder bug") }), None);
        assert_eq!(caught(|| 3), Some(3));
        // a job with no result: the pool's handler keeps its thread alive
        let (tx, rx) = std::sync::mpsc::channel();
        jobs.run(|| panic!("decoder bug"));
        jobs.run(move || tx.send(()).expect("receiver"));
        rx.recv_timeout(wait).expect("the pool still runs jobs");
        assert_eq!(jobs.pending(), 0, "every job is counted as finished");
    }

    /// Tells on which thread it is dropped.
    struct Probe(std::sync::mpsc::Sender<std::thread::ThreadId>);

    impl Drop for Probe {
        fn drop(&mut self) {
            let _ = self.0.send(std::thread::current().id());
        }
    }

    /// At quit, a running job is waited for until what it held is freed:
    /// the captures of an `execute`, a `run` or a result job, and a result
    /// no one takes any more. The last reference to the renderer's staging
    /// memory, dropped on a job's thread while the process ran `exit`,
    /// crashed the viewer.
    #[test]
    fn the_quit_waits_until_the_running_jobs_freed_what_they_held() {
        type Start = fn(&Jobs, Probe, std::sync::mpsc::Sender<()>);
        let kinds: [(&str, Start); 3] = [
            ("execute", |jobs, held, started| jobs.execute(move || hold(&held, &started))),
            ("run", |jobs, held, started| jobs.run(move || hold(&held, &started))),
            ("spawn", |jobs, held, started| {
                jobs.spawn(move || {
                    hold(&held, &started);
                    JobResult::Done
                })
            }),
        ];
        let wait = std::time::Duration::from_secs(30);
        for (kind, start) in kinds {
            let (jobs, results) = Jobs::new();
            drop(results);
            let (tx, freed) = std::sync::mpsc::channel();
            let (started_tx, started) = std::sync::mpsc::channel();
            start(&jobs, Probe(tx), started_tx);
            started.recv_timeout(wait).unwrap_or_else(|_| panic!("{kind}: job started"));
            assert!(jobs.finish_for_exit(wait), "{kind}");
            freed
                .try_recv()
                .unwrap_or_else(|_| panic!("{kind}: freed before the wait returned"));
            assert_eq!(jobs.busy.load(Ordering::Relaxed), 0, "{kind}");
        }

        // (no one reads the results at quit: the result is refused, and
        // dropped, on the job's thread)
        let (jobs, results) = Jobs::new();
        drop(results);
        let sculpt = Arc::new(SculptMap {
            width: 1,
            height: 1,
            components: 1,
            pixels: vec![0],
        });
        let result = Arc::downgrade(&sculpt);
        let (started_tx, started) = std::sync::mpsc::channel();
        jobs.spawn(move || {
            let _ = started_tx.send(());
            std::thread::sleep(std::time::Duration::from_millis(300));
            JobResult::Texture {
                id: Uuid::from_u128(9),
                discard: 0,
                from: usize::MAX,
                mips: vec![],
                staged: None,
                alpha: AlphaKind::Opaque,
                alpha_channel: false,
                pick_mask: None,
                sculpt: Some((sculpt, true)),
            }
        });
        started.recv_timeout(wait).expect("job started");
        assert!(jobs.finish_for_exit(wait));
        assert!(result.upgrade().is_none(), "a refused result outlived the wait");
    }

    /// Holds `held` past the job's start, long enough for a quit not
    /// waiting for it to return first.
    fn hold(held: &Probe, started: &std::sync::mpsc::Sender<()>) {
        let _held = held;
        let _ = started.send(());
        std::thread::sleep(std::time::Duration::from_millis(300));
    }

    /// Once the quit started, a result job still queued goes without
    /// running, unless it was queued through `kept` (a disk cache write),
    /// and one asked for after the wait is dropped on the caller's thread:
    /// nothing is left for the process's end.
    #[test]
    fn the_quit_drops_the_result_jobs_not_started() {
        let (jobs, _results) = Jobs::new();
        let threads = jobs.pool.current_num_threads();
        let (release_tx, release) = crossbeam_channel::unbounded::<()>();
        let (started_tx, started) = std::sync::mpsc::channel();
        for _ in 0..threads {
            let (release, started_tx) = (release.clone(), started_tx.clone());
            jobs.run(move || {
                let _ = started_tx.send(());
                // (until the sender goes)
                let _ = release.recv();
            });
        }
        let wait = std::time::Duration::from_secs(30);
        for _ in 0..threads {
            started.recv_timeout(wait).expect("every pool thread busy");
        }
        let ran = Arc::new(AtomicBool::new(false));
        let r = ran.clone();
        jobs.spawn(move || {
            r.store(true, Ordering::Relaxed);
            JobResult::Done
        });
        let r = ran.clone();
        jobs.spawn_many(vec![1u8, 2], move |_| {
            r.store(true, Ordering::Relaxed);
            JobResult::Done
        });
        let kept = Arc::new(AtomicUsize::new(0));
        let k = kept.clone();
        jobs.kept().spawn(move || {
            k.fetch_add(1, Ordering::Relaxed);
            JobResult::Done
        });
        let k = kept.clone();
        jobs.kept().spawn_many(vec![1u8, 2], move |_| {
            k.fetch_add(1, Ordering::Relaxed);
            JobResult::Done
        });
        let r = ran.clone();
        let (tx, skipped_dropped) = std::sync::mpsc::channel();
        let held = Probe(tx);
        jobs.run_skipped_at_quit(move || {
            let _held = &held;
            r.store(true, Ordering::Relaxed);
        });
        // the quit starts while they wait for a thread: the pool's threads
        // are let go once `finish_for_exit` marked the pool as closing
        let closing = jobs.closing.clone();
        let releaser = std::thread::spawn(move || {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
            // (Acquire: the workers let go below also see `frames_over`)
            while !closing.load(Ordering::Acquire) {
                assert!(std::time::Instant::now() < until, "the quit never marked the pool as closing");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            drop(release_tx);
        });
        assert!(jobs.finish_for_exit(wait));
        releaser.join().expect("the pool marked as closing");
        assert!(!ran.load(Ordering::Relaxed), "a queued job ran after the quit");
        // (what the skipped job held was freed before the wait returned)
        assert!(skipped_dropped.try_recv().is_ok(), "a skipped job still held its captures");
        assert_eq!(kept.load(Ordering::Relaxed), 3, "a kept job went unrun");
        assert_eq!(jobs.pending(), 0);
        let (tx, dropped_on) = std::sync::mpsc::channel();
        let late = Probe(tx);
        jobs.spawn(move || {
            let _late = &late;
            JobResult::Done
        });
        let on = dropped_on.recv_timeout(wait).expect("dropped");
        assert_eq!(on, std::thread::current().id());
        let (tx, dropped_on) = std::sync::mpsc::channel();
        let late = Probe(tx);
        jobs.run_skipped_at_quit(move || {
            let _late = &late;
        });
        let on = dropped_on.recv_timeout(wait).expect("dropped");
        assert_eq!(on, std::thread::current().id());
        assert_eq!(jobs.busy.load(Ordering::Relaxed), 0);
    }

    /// From the start of the shutdown, before the quit's wait, a frame job
    /// still queued goes without running and one asked for is dropped on
    /// the caller's thread, while the result jobs still run (the saves may
    /// need them).
    #[test]
    fn the_shutdown_skips_the_frame_jobs_before_the_quit() {
        let (jobs, _results) = Jobs::new();
        let threads = jobs.pool.current_num_threads();
        let (release_tx, release) = crossbeam_channel::unbounded::<()>();
        let (started_tx, started) = std::sync::mpsc::channel();
        for _ in 0..threads {
            let (release, started_tx) = (release.clone(), started_tx.clone());
            jobs.run(move || {
                let _ = started_tx.send(());
                // (until the sender goes)
                let _ = release.recv();
            });
        }
        let wait = std::time::Duration::from_secs(30);
        for _ in 0..threads {
            started.recv_timeout(wait).expect("every pool thread busy");
        }
        let skipped_ran = Arc::new(AtomicBool::new(false));
        let r = skipped_ran.clone();
        let (tx, skipped_dropped) = std::sync::mpsc::channel();
        let held = Probe(tx);
        jobs.run_skipped_at_quit(move || {
            let _held = &held;
            r.store(true, Ordering::Relaxed);
        });
        let result_ran = Arc::new(AtomicBool::new(false));
        let r = result_ran.clone();
        jobs.spawn(move || {
            r.store(true, Ordering::Relaxed);
            JobResult::Done
        });
        jobs.no_more_frames();
        drop(release_tx);
        let until = std::time::Instant::now() + wait;
        while jobs.busy.load(Ordering::Acquire) > 0 {
            assert!(std::time::Instant::now() < until, "the jobs never ended");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!skipped_ran.load(Ordering::Relaxed), "a frame job ran after the shutdown began");
        assert!(skipped_dropped.try_recv().is_ok(), "a skipped job still held its captures");
        assert!(result_ran.load(Ordering::Relaxed), "a result job went unrun before the quit's wait");
        let (tx, dropped_on) = std::sync::mpsc::channel();
        let late = Probe(tx);
        jobs.run_skipped_at_quit(move || {
            let _late = &late;
        });
        let on = dropped_on.recv_timeout(wait).expect("dropped");
        assert_eq!(on, std::thread::current().id());
    }

    #[test]
    fn discarded_values_are_freed_on_another_thread() {
        let (jobs, _results) = Jobs::new();
        let (tx, rx) = std::sync::mpsc::channel();
        // one value, then a gathered batch
        jobs.discard(Probe(tx.clone()));
        let mut trash = Trash::default();
        trash.empty(&jobs);
        trash.push(Probe(tx.clone()));
        trash.push(Probe(tx));
        assert_eq!(trash.len(), 2);
        trash.empty(&jobs);
        assert_eq!(trash.len(), 0);
        let here = std::thread::current().id();
        for _ in 0..3 {
            let dropped_on = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("value freed");
            assert_ne!(dropped_on, here);
        }
    }

    /// The demo's hold is counted by the quit's wait, holds nothing back
    /// before the quit, then lasts its time past it, which the wait runs
    /// out on; and it holds on a thread of its own: every pool worker is
    /// free at once for the scene's jobs.
    #[test]
    fn the_demo_hold_outlasts_the_quit_off_the_pool() {
        /// Tells when its drop began, then is held until the test lets it
        /// go and tells on which thread it was dropped: the hold lasts as
        /// long as the test needs, whatever the scheduling.
        struct Held {
            entered: std::sync::mpsc::Sender<std::time::Instant>,
            release: std::sync::mpsc::Receiver<()>,
            dropped: std::sync::mpsc::Sender<Option<String>>,
        }
        impl Drop for Held {
            fn drop(&mut self) {
                let _ = self.entered.send(std::time::Instant::now());
                // Only on the hold's thread: dropped on the test's (no
                // thread for the hold), it would wait for itself; the test
                // then fails on the count instead.
                if std::thread::current().name() == Some("aurora-demo-hold") {
                    // (the test's sender, dropped if it fails, lets it go too)
                    let _ = self.release.recv();
                }
                let _ = self.dropped.send(std::thread::current().name().map(str::to_owned));
            }
        }
        let (jobs, _results) = Jobs::new();
        let (entered_tx, entered) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        let (dropped_tx, dropped) = std::sync::mpsc::channel();
        let held = Held {
            entered: entered_tx,
            release: release_rx,
            dropped: dropped_tx,
        };
        let hold = std::time::Duration::from_millis(200);
        jobs.hold_past_quit(hold, held);
        // counted on this thread, before any job runs
        assert_eq!(jobs.busy.load(Ordering::Acquire), 1, "the hold is not counted");
        // (a loaded runner can keep one of the workers waiting for seconds)
        let wait = std::time::Duration::from_secs(30);
        // One job per worker, meeting at a barrier: they all get past it
        // only if every worker is free at the same time.
        let workers = jobs.pool.current_num_threads();
        let all_free = std::sync::Arc::new(std::sync::Barrier::new(workers));
        let (ran_tx, ran) = std::sync::mpsc::channel();
        for _ in 0..workers {
            let (ran_tx, all_free) = (ran_tx.clone(), all_free.clone());
            jobs.run(move || {
                all_free.wait();
                let _ = ran_tx.send(());
            });
        }
        for _ in 0..workers {
            ran.recv_timeout(wait).expect("a pool worker taken by the hold");
        }
        // each job is uncounted only after its send: the hold alone from here
        let until = std::time::Instant::now() + wait;
        while jobs.busy.load(Ordering::Acquire) > 1 {
            assert!(std::time::Instant::now() < until, "the workers' jobs still counted");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(
            entered.recv_timeout(std::time::Duration::from_millis(50)).is_err(),
            "the hold let go before the quit"
        );
        let quit = std::time::Instant::now();
        assert!(
            !jobs.finish_for_exit(std::time::Duration::from_millis(20)),
            "the quit's wait outlasted the hold"
        );
        let at = entered.recv_timeout(wait).expect("the hold let go");
        // (20 ms of slack: a sleep may end a little early on the clock
        // `Instant` reads; without the wait for the quit it ends 50 ms or
        // more short, without the sleep about 200 ms)
        let slack = std::time::Duration::from_millis(20);
        assert!(
            at.duration_since(quit) + slack >= hold,
            "the hold did not last its time past the quit"
        );
        // its value is still being dropped: the quit's wait must not end yet
        assert_eq!(
            jobs.busy.load(Ordering::Acquire),
            1,
            "the hold uncounted before its value was dropped"
        );
        let _ = release.send(());
        let on = dropped.recv_timeout(wait).expect("the hold ended");
        assert_eq!(on.as_deref(), Some("aurora-demo-hold"));
        let until = std::time::Instant::now() + wait;
        while jobs.busy.load(Ordering::Acquire) > 0 {
            assert!(std::time::Instant::now() < until, "the hold still counted once it ended");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}
