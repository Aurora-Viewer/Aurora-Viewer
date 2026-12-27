// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lllocalbitmaps.cpp, newview/lllocalgltfmaterials.h
//     Copyright (C) 2011-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/vjlocalmesh.cpp
//     Copyright (C) 2022, Vaalith Jinn
//     Authors: Vaalith Jinn
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Local previews, following LLLocalBitmap, LLLocalGLTFMaterial and
//! VJLocalMeshObject (indra/newview, originally LGPL 2.1). File checks,
//! decoding, geometry, mips and staging are worker jobs.

use super::*;
use aurora_render::{StagedTexture, StagingPool};
use std::time::{Duration, Instant, SystemTime};

pub(super) mod scene;

pub struct Texture {
    pub id: Uuid,
    pub texels: Texels,
    pub alpha: crate::scene::jobs::AlphaKind,
    pub has_alpha: bool,
}
/// A local texture's mip chain, on its way to the GPU.
pub enum Texels {
    /// Written by the job into the staging pool: the main thread only
    /// records the copies.
    Staged(StagedTexture),
    /// What the pool could not take: a chain larger than one of its regions
    /// (a 2048² RGBA chain is 22 MB, and a chunk of a card with little memory
    /// 16 MB: #5131), more than an import may keep of it ([`share`]), all of it
    /// still busy with the world's textures after [`STAGE_TRIES`], or no pool
    /// yet. The main thread writes it, one 2048² chain a frame at most
    /// ([`MAIN_THREAD_BYTES`]), as
    /// legacy_bump_stream.rs keeps the chains too large for a chunk for the
    /// streamer's budgeted writes: a local texture is a file the user
    /// chose, never dropped nor shrunk below what the Second Life viewer
    /// and Firestorm show (LLLocalBitmap::decodeBitmap keeps up to 2048, as
    /// here).
    Mips(Vec<(u32, u32, Vec<u8>)>),
}
/// Bytes of kept chains the main thread writes in a frame, past the first
/// one: a 2048² RGBA chain (22.4 MB) and nothing more, or several smaller.
pub const MAIN_THREAD_BYTES: u64 = 24 << 20;
/// Whether a texture whose main-thread write is `bytes` goes this frame,
/// after `written` bytes of kept chains: a staged one always, the first
/// kept chain of a frame always, the next ones within [`MAIN_THREAD_BYTES`].
pub fn writes_this_frame(written: u64, bytes: u64) -> bool {
    bytes == 0 || written == 0 || written + bytes <= MAIN_THREAD_BYTES
}
/// Tries at staging a chain that the pool may take ([`share`]), each waiting
/// up to the pool's own wait (100 ms, or a second at most where the frames
/// are slow) for some of it to come back, before the chain is kept for the
/// main thread: a busy region keeps all of it in use for a moment.
const STAGE_TRIES: usize = 5;
impl Texels {
    /// The texels can be copied: always for a kept chain and for one staged in
    /// the memory of the PC, once its chunk is unmapped for one in a chunk.
    pub fn ready(&self) -> bool {
        match self {
            Texels::Staged(staged) => staged.data.ready(),
            Texels::Mips(_) => true,
        }
    }
    /// Staged in another pool than `pool`: one made for a GPU device since
    /// lost (gpu_recovery.rs), never to be copied with the new one.
    pub fn stale(&self, pool: &StagingPool) -> bool {
        matches!(self, Texels::Staged(staged) if !staged.data.is_from(pool))
    }
    /// What the main thread writes for them: nothing for a staged chain.
    pub fn main_thread_bytes(&self) -> u64 {
        match self {
            Texels::Staged(_) => 0,
            Texels::Mips(mips) => mips.iter().map(|(_, _, data)| data.len() as u64).sum(),
        }
    }
    /// Write them into `slot`; false when the renderer refuses them (size,
    /// or a page video memory could not make).
    pub fn upload(&self, renderer: &mut aurora_render::Renderer, slot: u32) -> bool {
        match self {
            Texels::Staged(staged) => renderer.replace_texture_staged(slot, staged),
            Texels::Mips(mips) => {
                let levels: Vec<_> = mips
                    .iter()
                    .map(|(width, height, data)| aurora_render::MipLevel {
                        width: *width,
                        height: *height,
                        data,
                    })
                    .collect();
                renderer.replace_texture(slot, &levels)
            }
        }
    }
}
/// Bytes that an RGBA mip chain takes in the staging pool, rows padded as it
/// lays them out.
fn staged_bytes(mips: &[(u32, u32, Vec<u8>)]) -> u64 {
    let sizes = mips.iter().map(|(width, height, _)| (*width, *height));
    aurora_render::upload::level_layout(aurora_render::TexelFormat::Rgba8, sizes).1
}
/// Whether an import that holds `held` bytes of a pool of `all` bytes may take
/// `bytes` more, in one region of `max_region` at most. It holds them until
/// its last texture is ready and the frame has taken them all: a quarter of
/// the pool, so that the world's textures go on meanwhile, or one chain.
fn share(bytes: u64, held: u64, (max_region, all): (u64, u64)) -> bool {
    bytes <= max_region && (held == 0 || held + bytes <= all / 4)
}
/// Stage a local texture's mip chain in the pool, or keep it for the main
/// thread when the pool cannot take it (see [`Texels::Mips`]). `held`: what
/// this import has there.
fn texels(pool: Option<&StagingPool>, mips: Vec<(u32, u32, Vec<u8>)>, held: &mut u64) -> Texels {
    let bytes = staged_bytes(&mips);
    // (not for it: no wait first)
    let Some(pool) = pool.filter(|pool| share(bytes, *held, (pool.largest_region_bytes(), pool.bytes()))) else {
        return Texels::Mips(mips);
    };
    let refs: Vec<_> = mips.iter().map(|(w, h, data)| (*w, *h, data.as_slice())).collect();
    match (0..STAGE_TRIES).find_map(|_| StagedTexture::new(pool, &refs)) {
        Some(staged) => {
            *held += bytes;
            Texels::Staged(staged)
        }
        None => Texels::Mips(mips),
    }
}
pub struct Prepared {
    pub entry: Uuid,
    pub generation: u64,
    pub textures: Vec<Texture>,
    pub images: HashMap<Uuid, Arc<aurora_render::preview::Image>>,
    pub material: Option<PbrMaterial>,
    pub meshes: Vec<Mesh>,
    pub scene_size: Option<glam::Vec3>,
    /// Textures already written by an earlier frame: kept chains past the
    /// frame's budget wait for the next ones ([`MAIN_THREAD_BYTES`]).
    pub installed: Vec<Uuid>,
    /// One of them was refused by the renderer.
    pub refused: bool,
    /// A mesh's faces' two looks (by material index, then a plain white one
    /// for a face without a material): `UPLOAD_LOOK`, what its upload gives
    /// them (the diffuse colour, and the diffuse texture with "Include
    /// textures"), and `FULL_LOOK`, the file's whole PBR material.
    pub mesh_materials: Vec<Option<[(Uuid, PbrMaterial); 2]>>,
}
pub struct Mesh {
    pub id: Uuid,
    pub data: Arc<Vec<u8>>,
    pub header: aurora_assets::MeshHeader,
    pub skin: Option<Arc<aurora_assets::SkinInfo>>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Target {
    pub entry: Uuid,
    pub model: usize,
    pub use_scale: bool,
    #[serde(default)]
    pub scene: bool,
}
impl Target {
    pub fn mesh(&self, entry: &Entry) -> Option<(Uuid, Option<glam::Vec3>)> {
        if self.scene {
            Some((*entry.local_mesh_ids.last()?, Some(entry.local_scene_size?)))
        } else {
            // A reload with fewer models must not bind an old model index
            // to the assembly appended after the individual assets.
            let count = entry
                .local_mesh_ids
                .len()
                .checked_sub(usize::from(entry.local_scene_size.is_some()))?;
            Some((*entry.local_mesh_ids.get(..count)?.get(self.model)?, None))
        }
    }
}
/// A preview anchor sent whose placement was dropped (cancelled, its row
/// gone, another placement armed): its prim still comes back, and must not
/// complete a later placement.
pub struct Unclaimed {
    pub at: std::time::Instant,
    pub scale: glam::Vec3,
    /// Where it was placed (the world frame of `Created::position`).
    pub point: glam::Vec3,
    pub known: HashSet<Uuid>,
}

/// A prim flagged created-selected for us: its id, its local id (the
/// region counts them up as it makes prims), its size and its place in the
/// world frame.
#[derive(Clone, Copy, Debug)]
pub struct Created {
    pub id: Uuid,
    pub local_id: u32,
    pub scale: glam::Vec3,
    pub position: glam::Vec3,
}

/// Whether a created prim can be the anchor cube sent with `scale` at
/// `point` (`crate::build::created_fits`): a prim another Create click made
/// elsewhere, or of another size, is not it.
fn fits(prim: &Created, scale: glam::Vec3, point: Option<glam::Vec3>) -> bool {
    crate::build::created_fits(prim.scale, prim.position, scale, point)
}

/// The anchor's prim, as `poll_local_rez` chooses it: `Rez::anchor_prim`,
/// except a prim that an earlier request also fits, one the build tools
/// stopped waiting for (`late`, `BuildTool::take_late`: the same size and
/// place). The region answers in the order asked, so that prim is the
/// earlier request's: it is claimed, so nothing takes it, and the anchor
/// waits for its own (or gives up after its 15 s).
pub fn anchor_target(rez: &Rez, claimed: &mut HashSet<Uuid>, created: &[Created], mut late: impl FnMut(&Created) -> bool) -> Option<Uuid> {
    loop {
        let id = rez.anchor_prim(claimed, created)?;
        let prim = created.iter().find(|prim| prim.id == id)?;
        if !late(prim) {
            return Some(id);
        }
        log::info!("import: created prim {id} answers an earlier request, not the preview anchor");
        claimed.insert(id);
    }
}

/// The prims that answer dropped anchors, the oldest anchor first (the
/// region answers in the order asked): each takes the first created prim of
/// its size it did not know, in the order the region made them (its local
/// ids count up; the object list's slots are reused in any order), into
/// `claimed`; an anchor unanswered for 15 s (the build tools' wait) is
/// forgotten. Returns how many prims were claimed. (No anchor is sent
/// while an earlier prim is on its way, `BuildTool::creating`.)
pub fn claim(unclaimed: &mut Vec<Unclaimed>, claimed: &mut HashSet<Uuid>, created: &[Created], now: std::time::Instant) -> usize {
    unclaimed.retain(|anchor| now.saturating_duration_since(anchor.at).as_secs() < 15);
    let mut created = created.to_vec();
    created.sort_by_key(|prim| prim.local_id);
    let before = unclaimed.len();
    unclaimed.retain(|anchor| {
        let found = created
            .iter()
            .find(|prim| !anchor.known.contains(&prim.id) && !claimed.contains(&prim.id) && fits(prim, anchor.scale, Some(anchor.point)));
        match found {
            Some(prim) => {
                claimed.insert(prim.id);
                false
            }
            None => true,
        }
    });
    before - unclaimed.len()
}

impl Rez {
    /// The anchor cube was sent now, of `scale`, to `point`: the prims
    /// flagged created-selected until now (`known`) are not its own, those
    /// that came while the pointer looked for its place included.
    pub fn sent(&mut self, now: std::time::Instant, scale: glam::Vec3, point: glam::Vec3, known: HashSet<Uuid>) {
        self.anchor = Some(Anchor::Sent(now));
        self.scale = Some(scale);
        self.point = Some(point);
        self.known = known;
    }

    /// The anchor cube's prim among the created ones: a prim it did not
    /// know, not claimed by a dropped anchor, of its size and where it was
    /// placed; the first the region made.
    pub fn anchor_prim(&self, claimed: &HashSet<Uuid>, created: &[Created]) -> Option<Uuid> {
        let scale = self.scale?;
        created
            .iter()
            .filter(|prim| !self.known.contains(&prim.id) && !claimed.contains(&prim.id) && fits(prim, scale, self.point))
            .min_by_key(|prim| prim.local_id)
            .map(|prim| prim.id)
    }
}
pub struct Rez {
    pub entry: Uuid,
    pub known: HashSet<Uuid>,
    /// A preview anchor (the dock's Preview): the next world
    /// click places a plain cube, as a Create tool click, without the build
    /// tools; the prim is then found by its create-selected flag.
    pub anchor: Option<Anchor>,
    /// The anchor cube's size as sent: the region's reply names no
    /// request, so a prim another Create click made, arriving first with
    /// the same flag, is told apart by its size and its place (`point`).
    pub scale: Option<glam::Vec3>,
    /// Where the anchor cube was placed, in the world frame.
    pub point: Option<glam::Vec3>,
}

/// The root prims flagged created-selected for us now, where they stand in
/// the world frame. FLAGS_CREATE_SELECTED is addressed to the creating
/// client only (LLViewerObjectList::processObjectUpdate).
pub fn created_prims(world: &crate::world::World) -> Vec<Created> {
    world
        .objects
        .iter()
        .map(|(_, object)| object)
        .filter(|object| {
            object.pcode == aurora_prim::params::LL_PCODE_VOLUME
                && object.parent_id == 0
                && object.update_flags & crate::build::FLAGS_CREATE_SELECTED != 0
        })
        .map(|object| Created {
            id: object.full_id,
            local_id: object.key.local_id,
            scale: object.scale,
            position: world.region_offset(object.key.region).unwrap_or_default() + object.position,
        })
        .collect()
}

/// The prims flagged created-selected for us now: a new one is ours.
pub fn created_known(world: &crate::world::World) -> HashSet<Uuid> {
    world
        .objects
        .iter()
        .filter(|(_, object)| object.update_flags & crate::build::FLAGS_CREATE_SELECTED != 0)
        .map(|(_, object)| object.full_id)
        .collect()
}

impl Imports {
    /// The placement given up; an anchor already sent is remembered until
    /// its prim answers, so that prim never completes a later placement.
    pub fn drop_local_rez(&mut self) {
        if let Some(rez) = self.local_rez.take()
            && let (Some(Anchor::Sent(at)), Some(scale)) = (rez.anchor, rez.scale)
        {
            self.anchors_dropped.push(Unclaimed {
                at,
                scale,
                point: rez.point.unwrap_or(glam::Vec3::NAN),
                known: rez.known,
            });
        }
    }

    /// The size of the mesh an armed preview anchor will carry, as it is
    /// uploaded (the model's size times the window's scale; the whole
    /// scene's for a scene preview): the anchor's cube takes it, so the
    /// mesh, which fills its prim, keeps its proportions (human report,
    /// 2026-12-04: a cube stretched it). A scene's size is the one its
    /// current preparation gave: a size kept from before a reload with
    /// other bounds is not used, and the click waits (`send_anchor`).
    pub fn anchor_size(&self) -> Option<glam::Vec3> {
        let rez = self.local_rez.as_ref()?;
        rez.anchor?;
        let entry = self.entries.iter().find(|entry| entry.id == rez.entry)?;
        if entry.local_scene {
            return entry
                .local_scene_size
                .filter(|_| entry.local_published && entry.local_generation == entry.preview_generation);
        }
        let Some(Source::Mesh(draft)) = &entry.source else { return None };
        // `local_model` is the instance chosen in the list, not its model
        draft
            .scene
            .instances
            .get(entry.local_model)
            .map(|i| i.transform.to_scale_rotation_translation().0.abs() * draft.options.scale)
    }

    /// The local mesh an armed preview anchor will carry: what the
    /// placement hologram draws in place of the cube.
    pub fn anchor_mesh(&self) -> Option<Uuid> {
        if !self.anchor_armed() {
            return None;
        }
        let rez = self.local_rez.as_ref()?;
        let entry = self.entries.iter().find(|entry| entry.id == rez.entry)?;
        let target = Target {
            entry: entry.id,
            model: instance_model(entry),
            use_scale: entry.local_use_scale,
            scene: entry.local_scene,
        };
        target.mesh(entry).map(|(asset, _)| asset)
    }

    /// Whether the next world click places a preview anchor: only while the
    /// import window is open. Closed by a shortcut before its close is run
    /// (Ctrl+U), the click is the world's again; an anchor already sent is
    /// still followed (`poll_rez`).
    pub fn anchor_armed(&self) -> bool {
        self.open && self.local_rez.as_ref().is_some_and(|rez| rez.anchor == Some(Anchor::Armed))
    }

    /// The armed preview anchor's click on `point` of the Create tool's
    /// surface (`App::place_preview_anchor`): a plain cube of `size`, sent
    /// as a Create tool click. Not while a prim asked before is on its way
    /// (`BuildTool::creating`), nor where a request the region may still
    /// answer could make a prim of its size (`BuildTool::late_near`): the
    /// region names no request, so that prim could be taken for the
    /// anchor's. The rez then waits for its prim, with the prims known at
    /// the send. True when the ObjectAdd went out (to flush).
    #[allow(clippy::too_many_arguments)]
    pub fn send_anchor(
        &mut self,
        build: &mut crate::build::BuildTool,
        world: &mut crate::world::World,
        s: &crate::build::BuildSettings,
        size: Option<glam::Vec3>,
        point: glam::Vec3,
        target: Option<usize>,
        cursor: (f32, f32),
        now: Instant,
    ) -> bool {
        // the mesh's own size, once its preparation has given it: a cube of
        // another size would be sent, and the mesh fitted down into it
        let Some(size) = size else {
            self.message = aurora_i18n::tr!("import-try-anchor-preparing").into();
            return false;
        };
        let size = Some(size);
        // the size the ObjectAdd carries (BuildTool::place)
        let settings = crate::build::BuildTool::anchor_settings(s, size);
        let scale = world.prim_limits().clamp3(glam::Vec3::from_array(settings.new_prim_size));
        let waiting = aurora_i18n::tr!("import-try-anchor-wait");
        if build.creating(now) || build.late_near(scale, point, now) {
            self.message = waiting.into();
            return false;
        }
        // a prim asked here long ago could still come: placed only once the
        // person clicks there again (`BuildTool::late_unsure_near`)
        let unsure = aurora_i18n::tr!("import-try-anchor-unsure");
        if build.late_unsure_near(scale, point, now) {
            let confirmed = self.anchor_confirm.is_some_and(|(at, place)| {
                now.saturating_duration_since(at) < ANCHOR_CONFIRM && place.distance(point) <= scale.length() + 1.0
            });
            if !confirmed {
                self.anchor_confirm = Some((now, point));
                self.message = unsure.into();
                return false;
            }
        }
        let confirmed = self.anchor_confirm.take().is_some();
        if self.message == waiting || self.message == unsure || self.message == aurora_i18n::tr!("import-try-anchor-preparing") {
            self.message.clear();
        }
        log::info!("import: preview anchor placed at {point:?}");
        if !build.place_anchor(world, s, size, Some(point), target, cursor) {
            return false;
        }
        // the person said to place it over the late requests there: they no
        // longer hold this place (only once the anchor really went out)
        if confirmed {
            build.forget_late_near(scale, point);
        }
        let known = created_known(world);
        if let Some(rez) = self.local_rez.as_mut() {
            rez.sent(now, scale, point, known);
        }
        true
    }

    /// What the app runs each frame (`App::poll_local_rez`): `poll_rez`,
    /// then the prim found takes the row's preview. The row is returned,
    /// for the app to publish it.
    pub fn place_rez(
        &mut self,
        build: &mut crate::build::BuildTool,
        world: &mut crate::world::World,
        s: &crate::build::BuildSettings,
        escape: bool,
        now: std::time::Instant,
    ) -> Option<Uuid> {
        let (pending, target) = self.poll_rez(build, world, s, escape, now)?;
        self.target_local(pending.entry, target, &[], true);
        Some(pending.entry)
    }

    /// The rez on its way, each frame (`App::poll_local_rez`), after the
    /// build tools' update: the prims of dropped anchors are claimed first
    /// (`BuildTool::claim_dropped`), then the rez's own prim is looked for:
    /// a preview anchor's by its size and place (`BuildTool::anchor_target`;
    /// with the tools closed it is not selected), else the selected prim a
    /// Create tool click made. Returns the rez and its prim once found; an
    /// anchor's prim takes the new objects' look. An armed pointer is put
    /// back by Escape (`escape`) or by opening the build tools; an anchor
    /// with no prim after 15 s was refused by the region, as the build tools
    /// stop waiting then.
    pub fn poll_rez(
        &mut self,
        build: &mut crate::build::BuildTool,
        world: &mut crate::world::World,
        s: &crate::build::BuildSettings,
        escape: bool,
        now: Instant,
    ) -> Option<(Rez, Uuid)> {
        // the anchors' places follow the world frame across a teleport or a
        // crossing; a logout ends their wait
        match crate::build::follow_origin(&mut self.anchor_frame, world.main_origin()) {
            crate::build::FrameMove::Same => {}
            crate::build::FrameMove::Moved(shift) => {
                for dropped in &mut self.anchors_dropped {
                    dropped.point += shift;
                }
                if let Some(point) = self.local_rez.as_mut().and_then(|rez| rez.point.as_mut()) {
                    *point += shift;
                }
                if let Some((_, point)) = self.anchor_confirm.as_mut() {
                    *point += shift;
                }
            }
            crate::build::FrameMove::Gone => {
                self.anchors_dropped.clear();
                self.anchor_confirm = None;
                if self
                    .local_rez
                    .as_ref()
                    .is_some_and(|rez| matches!(rez.anchor, Some(Anchor::Sent(_))))
                {
                    self.local_rez = None;
                }
            }
        }
        // a copy or a rez asked while the anchor was on its way: given up,
        // nothing tells its prim from theirs (`BuildTool::expect_copies`)
        if build.take_anchor_abandoned() {
            self.anchors_dropped.clear();
            if self
                .local_rez
                .as_ref()
                .is_some_and(|rez| matches!(rez.anchor, Some(Anchor::Sent(_))))
            {
                self.local_rez = None;
                self.message = aurora_i18n::tr!("import-try-anchor-overlap").into();
            }
        }
        if !self.anchors_dropped.is_empty() {
            let created = created_prims(world);
            build.claim_dropped(&mut self.anchors_dropped, &mut self.anchors_claimed, &created, now);
        }
        let pending = self.local_rez.as_ref()?;
        if self.entries.iter().all(|e| e.id != pending.entry) {
            self.drop_local_rez();
            return None;
        }
        if pending.anchor == Some(Anchor::Armed) {
            if build.open || escape {
                self.local_rez = None;
            }
            return None;
        }
        let target = if pending.anchor.is_some() {
            let created = created_prims(world);
            build.anchor_target(pending, &mut self.anchors_claimed, &created, now)
        } else {
            build
                .selection
                .iter()
                .filter_map(|key| world.objects.index_of(key))
                .filter_map(|index| world.objects.get(index))
                .find(|object| {
                    object.pcode == aurora_prim::params::LL_PCODE_VOLUME
                        && object.owner_id == world.agent_id
                        && object.parent_id == 0
                        && object.update_flags & crate::build::FLAGS_CREATE_SELECTED != 0
                        && !pending.known.contains(&object.full_id)
                        && !self.anchors_claimed.contains(&object.full_id)
                })
                .map(|object| object.full_id)
        };
        let Some(target) = target else {
            match pending.anchor {
                Some(Anchor::Sent(at)) if now.saturating_duration_since(at).as_secs() >= 15 => {
                    self.local_rez = None;
                    self.message = aurora_i18n::tr!("import-try-anchor-failed").into();
                }
                Some(_) => {}
                None if !build.open || build.tool != crate::build::Tool::Create => {
                    self.local_rez = None;
                    self.message.clear();
                }
                None => {}
            }
            return None;
        };
        let pending = self.local_rez.take()?;
        if pending.anchor.is_some()
            && let Some(index) = world.objects.index_of_uuid(&target)
        {
            let at = world.objects.get(index).map(|object| object.position);
            log::info!("import: preview anchor {target} created at {at:?}");
            build.apply_anchor_defaults(world, index, s);
        }
        Some((pending, target))
    }
}

/// Where a preview anchor stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// The pointer is ready: the next click in the world places it.
    Armed,
    /// Placed: the region's prim is awaited since then.
    Sent(std::time::Instant),
}

#[derive(Default)]
pub struct AppearanceStatus {
    pub faces: HashMap<usize, u64>,
    pub textures: usize,
    pub materials: usize,
    pub remembered_objects: usize,
}

impl Imports {
    /// Only applied appearances count: loading a file into the library alone
    /// must not announce that it is replacing a surface in the world.
    pub fn appearance_status(&self, objects: &crate::world::objects::ObjectStore) -> AppearanceStatus {
        let ids: HashSet<_> = self.local_appearance_targets.keys().map(|(id, _)| *id).collect();
        let mut status = AppearanceStatus {
            remembered_objects: ids.len(),
            ..Default::default()
        };
        let mut textures = HashSet::new();
        let mut materials = HashSet::new();
        for id in ids {
            let Some(index) = objects.index_of_uuid(&id) else { continue };
            let Some(object) = objects.get(index) else { continue };
            let mut mask = 0u64;
            for face in 0..aurora_prim::te::MAX_TES {
                if let Some(appearance) = object.local_appearance(face) {
                    mask |= 1u64.checked_shl(face as u32).unwrap_or(0);
                    for (id, material) in appearance.entries() {
                        if material {
                            materials.insert(id);
                        } else {
                            textures.insert(id);
                        }
                    }
                }
            }
            if mask != 0 {
                status.faces.insert(index, mask);
            }
        }
        status.textures = textures.len();
        status.materials = materials.len();
        status
    }

    /// Clear this account/grid's applications, including absent objects, while
    /// keeping the local library, source files and local mesh geometry intact.
    pub fn clear_all_appearance_targets(&mut self, objects: &mut crate::world::objects::ObjectStore) {
        self.sync_local_duplicate_bindings(objects);
        objects.cancel_local_duplicates();
        let ids: Vec<_> = self
            .local_appearance_targets
            .keys()
            .map(|(id, _)| *id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        self.local_appearance_targets.clear();
        self.persistence.attachments.clear();
        self.clear_appearance_targets(objects, &ids, None);
        self.save_local_registry(true);
    }
}
/// The model of the instance a row's preview shows (`Entry::local_model`
/// is the instance chosen in the list, several of which can share a model).
pub fn instance_model(entry: &Entry) -> usize {
    match &entry.source {
        Some(Source::Mesh(draft)) => draft.scene.instances.get(entry.local_model).map_or(0, |instance| instance.model),
        _ => 0,
    }
}
pub type Stamp = Vec<(PathBuf, Option<(SystemTime, u64)>)>;
pub fn stamp(paths: &[PathBuf]) -> Stamp {
    paths
        .iter()
        .map(|path| {
            (
                path.clone(),
                std::fs::metadata(path)
                    .ok()
                    .and_then(|m| m.modified().ok().map(|time| (time, m.len()))),
            )
        })
        .collect()
}
/// How long before a read a file must have been saved for its stamp taken
/// after the read to stand for the version read: file times can be coarse
/// (two seconds on FAT), and a save can still be landing.
const SETTLED: Duration = Duration::from_secs(2);
/// Stamps taken after a read that began at `started`, of files that had no
/// stamp before it (found while reading: a mesh's textures, a glTF's
/// buffers, a document's maps). A file last saved well before the read is
/// the version read; one saved since may have changed during the read, so
/// it has no stamp and is loaded again at the next check.
pub fn stamp_since(paths: &[PathBuf], started: SystemTime) -> Stamp {
    stamp(paths)
        .into_iter()
        .map(|(path, value)| {
            let settled = value.filter(|(modified, _)| modified.checked_add(SETTLED).is_some_and(|settled| settled <= started));
            (path, settled)
        })
        .collect()
}
/// The stamps of two sets of reads together: a file both read with
/// different stamps is held in an older version by one of them, so it has
/// no stamp and is loaded again at the next check.
pub fn merge(first: &Stamp, second: &Stamp) -> Stamp {
    let mut merged = first.clone();
    for (path, value) in second {
        match merged.iter_mut().find(|(seen, _)| seen == path) {
            Some((_, kept)) if kept != value => *kept = None,
            Some(_) => {}
            None => merged.push((path.clone(), *value)),
        }
    }
    merged
}
/// Reloads of a changed file that may fail in a row before the watch gives
/// up until the file changes again (LL_LOCAL_UPDATE_RETRIES,
/// indra/newview/lllocalbitmaps.cpp): painting programs lock or rewrite the
/// file while they export it.
pub const RELOAD_RETRIES: u8 = 5;
pub struct Watch {
    pub paths: Vec<PathBuf>,
    /// The files as last loaded. Like LLLocalBitmap::updateSelf, a new stamp
    /// is only accepted once its reload has started, and only kept once that
    /// reload succeeded, so an export is never skipped.
    pub stamp: Stamp,
    pub next: Instant,
    pub pending: bool,
    /// Failed reloads of the current change (LLLocalBitmap::mUpdateRetries).
    pub failures: u8,
    /// Whether the reload under way was started by this watch, not by the
    /// Reload button: only those are retried quietly, as the Legacy Viewer
    /// only retries inside its timer (LLLocalBitmapMgr::doUpdates).
    pub auto: bool,
}
impl Watch {
    /// Moved to another entry (Add to the upload, and back): a check
    /// running for the old one is answered to it, so the new owner checks
    /// again now, from the same stamp.
    pub fn moved(mut self) -> Self {
        self.pending = false;
        self.next = Instant::now();
        self
    }
    /// A watch over `paths` whose stamps are those `known` has for them
    /// (the stamps of their read): a file with none gets none, so the first
    /// check loads it again. Asks nothing of the disk, so it is built on the
    /// frame loop too: a folder on a network share can take seconds to
    /// answer.
    pub fn new(mut paths: Vec<PathBuf>, known: &Stamp) -> Self {
        paths.sort();
        paths.dedup();
        let stamp = paths
            .iter()
            .map(|path| {
                let seen = known.iter().find(|(seen, _)| seen == path).and_then(|(_, value)| *value);
                (path.clone(), seen)
            })
            .collect();
        Self {
            stamp,
            paths,
            next: Instant::now() + Duration::from_secs(3),
            pending: false,
            failures: 0,
            auto: false,
        }
    }
    /// For a watch rebuilt over the files a row reads now: a stamp describes
    /// a read, never a later save. A file keeps its stamp in `kept` (the
    /// one the watch noticed, or one taken before its read); a file with no
    /// such stamp gets none, so the next check loads it again. Its stamp now
    /// could be of a save the read never saw, even one with an older time.
    /// The read succeeded: its retries start over.
    pub fn baseline(&mut self, kept: &Stamp) {
        for (path, value) in &mut self.stamp {
            *value = kept.iter().find(|(seen, _)| seen == path).and_then(|(_, before)| *before);
        }
        self.failures = 0;
    }
    /// A watch stamped from the disk now, as a test sets the scene up.
    #[cfg(test)]
    pub fn stamped(paths: Vec<PathBuf>) -> Self {
        let now = stamp(&paths);
        Self::new(paths, &now)
    }
    /// A local preview's watch over one more file (a map set from a file),
    /// read with `read` (its stamp from before its read, or the one its
    /// own row holds): a file the watch already has with another stamp is
    /// held in two versions and is loaded again (`merge`); the entry's
    /// `read_stamp` takes the new one. Nothing is asked of the disk.
    /// `watch` and `read_stamp` are the entry's.
    pub fn add(watch: &mut Option<Self>, read_stamp: &mut Stamp, path: PathBuf, read: &Stamp) {
        let (mut paths, known) = watch.take().map_or_else(Default::default, |watch| (watch.paths, watch.stamp));
        paths.push(path);
        read_stamp.retain(|(seen, _)| !read.iter().any(|(new, _)| new == seen));
        read_stamp.extend(read.iter().cloned());
        *watch = Some(Self::new(paths, &merge(&known, read)));
    }
    /// After a failed reload: true while the next check should try again.
    /// The last stamp tried is forgotten so that the unchanged file still
    /// counts as changed.
    pub fn failed(&mut self) -> bool {
        self.failures = self.failures.saturating_add(1);
        if self.failures > RELOAD_RETRIES {
            return false;
        }
        self.stamp.clear();
        true
    }
}
fn prepare(
    id: Uuid,
    generation: u64,
    source: &Source,
    options: import_texture::Options,
    pool: Option<&StagingPool>,
) -> Result<Prepared, String> {
    let mut prepared = Prepared {
        entry: id,
        generation,
        textures: Vec::new(),
        images: HashMap::new(),
        material: None,
        meshes: Vec::new(),
        scene_size: None,
        installed: Vec::new(),
        refused: false,
        mesh_materials: Vec::new(),
    };
    let mut textures = Vec::new();
    match source {
        Source::Texture(image) => textures.push((id, image.clone())),
        Source::Stored(_, stored) => textures.push((id, stored.read()?)),
        Source::Material { value, images } => {
            let mut value = value.clone();
            let mut ids = [
                value.base_color_texture,
                value.normal_texture,
                value.metallic_roughness_texture,
                value.emissive_texture,
            ];
            for (slot, image) in images.iter().enumerate() {
                if let Some(image) = image
                    && image.asset.is_none()
                {
                    let texture = image.local_key(options);
                    ids[slot] = Some(texture);
                    textures.push((texture, image.pixels.clone()));
                }
            }
            value.base_color_texture = ids[0];
            value.normal_texture = ids[1];
            value.metallic_roughness_texture = ids[2];
            value.emissive_texture = ids[3];
            prepared.material = Some(value);
        }
        Source::Mesh(draft) => {
            use aurora_assets::import_mesh::{encode, process};
            use sha2::{Digest, Sha256};
            let models = draft
                .prepared
                .as_ref()
                .map_or_else(|| super::mesh::prepare(draft).map(Arc::new), |p| Ok(p.clone()))
                .map_err(|e| e.to_string())?;
            for (index, lods) in models.lods.iter().enumerate() {
                let data = encode::asset(
                    lods,
                    None,
                    &process::Physics::default(),
                    encode::Options {
                        skin: draft.options.skin,
                        joints: draft.options.joints,
                        lock_scale: draft.options.lock_scale,
                        pelvis_offset: draft.options.pelvis,
                        ..Default::default()
                    },
                )
                .map_err(|e| e.to_string())?;
                let header = aurora_assets::parse_mesh_header(&data).map_err(|e| e.to_string())?;
                let skin = header
                    .skin
                    .and_then(|range| aurora_assets::mesh::section_bytes(&data, range))
                    .map(aurora_assets::decode_skin)
                    .transpose()
                    .map_err(|e| e.to_string())?
                    .map(Arc::new);
                let mut hash = Sha256::new();
                hash.update(id.as_bytes());
                hash.update(generation.to_le_bytes());
                hash.update(index.to_le_bytes());
                let digest = hash.finalize();
                let mut bytes = [0u8; 16];
                bytes.copy_from_slice(&digest[..16]);
                prepared.meshes.push(Mesh {
                    id: Uuid::from_bytes(bytes),
                    data: Arc::new(data),
                    header,
                    skin,
                });
            }
            // the faces' looks (human request, 2026-12-04: the preview showed
            // the prim's plywood, and asked for a switch between the two):
            // what `mesh::upload_body` sends, LLModel's diffuse colour and its
            // diffuse texture with "Include textures"
            // (LLModelPreview::mFMP->childGetValue("upload_textures")); and
            // the file's whole material, as once its materials are uploaded
            // and applied too. A plain white face last, for a face whose
            // material is missing ("diffuse_color" [1, 1, 1, 1] without
            // "image")
            let used = draft.scene.used_materials();
            let plain = aurora_assets::import_mesh::Material {
                name: String::new(),
                value: PbrMaterial::default(),
                images: [None; 4],
            };
            for (index, material) in draft.scene.materials.iter().chain(std::iter::once(&plain)).enumerate() {
                if index < draft.scene.materials.len() && !used.contains(&index) {
                    prepared.mesh_materials.push(None);
                    continue;
                }
                // a file's own image needs the GPU staging pool: without it
                // (no graphics yet) the face keeps its colour alone
                let mut image = |slot: usize| {
                    let image = material.images[slot]
                        .and_then(|i| draft.images.get(&i))
                        .filter(|image| image.asset.is_some() || pool.is_some())?;
                    let texture = image.local_key(options);
                    if image.asset.is_none() {
                        textures.push((texture, image.pixels.clone()));
                    }
                    Some(image.asset.unwrap_or(texture))
                };
                let upload = PbrMaterial {
                    base_color_factor: material.value.base_color_factor,
                    base_color_texture: if draft.options.textures { image(0) } else { None },
                    // an uploaded face is a plain diffuse one: not the glTF
                    // default's full metal
                    metallic_factor: 0.0,
                    ..PbrMaterial::default()
                };
                // the parsers' "Default" for a face without a material (and
                // our plain face) is glTF's full metal: a plain face instead
                let metallic_factor = if material.value == PbrMaterial::default() {
                    0.0
                } else {
                    material.value.metallic_factor
                };
                let full = PbrMaterial {
                    metallic_factor,
                    base_color_texture: image(0).or(material.value.base_color_texture),
                    normal_texture: image(1).or(material.value.normal_texture),
                    metallic_roughness_texture: image(2).or(material.value.metallic_roughness_texture),
                    emissive_texture: image(3).or(material.value.emissive_texture),
                    ..material.value.clone()
                };
                let look = |kind: &[u8], value: PbrMaterial| {
                    let mut hash = Sha256::new();
                    hash.update(id.as_bytes());
                    hash.update(generation.to_le_bytes());
                    hash.update(kind);
                    hash.update(index.to_le_bytes());
                    let digest = hash.finalize();
                    let mut bytes = [0u8; 16];
                    bytes.copy_from_slice(&digest[..16]);
                    (Uuid::from_bytes(bytes), value)
                };
                prepared
                    .mesh_materials
                    .push(Some([look(b"local-material", upload), look(b"local-material-full", full)]));
            }
            if scene::supported(draft) {
                let (lods, size) = scene::assemble(draft, &models).map_err(|e| e.to_string())?;
                let data = encode::local_asset(&lods).map_err(|e| e.to_string())?;
                let header = aurora_assets::parse_mesh_header(&data).map_err(|e| e.to_string())?;
                // Stable for this entry/revision, separate from every individual model.
                let mut hash = Sha256::new();
                hash.update(id.as_bytes());
                hash.update(generation.to_le_bytes());
                hash.update(b"local-scene");
                let digest = hash.finalize();
                let mut bytes = [0u8; 16];
                bytes.copy_from_slice(&digest[..16]);
                prepared.meshes.push(Mesh {
                    id: Uuid::from_bytes(bytes),
                    data: Arc::new(data),
                    header,
                    skin: None,
                });
                prepared.scene_size = Some(size);
            }
        }
        _ => return Err(aurora_i18n::tr!("import-local-images-only").into()),
    }
    let (mut seen, mut held) = (HashSet::new(), 0);
    for (id, pixels) in textures {
        if !seen.insert(id) {
            continue;
        }
        let pixels = import_texture::prepare(&pixels, options).map_err(|e| e.to_string())?;
        let rgba = crate::scene::jobs::to_rgba(pixels.components, &pixels.data, pixels.width as usize * pixels.height as usize);
        let alpha = crate::scene::jobs::classify_alpha(&rgba);
        let has_alpha = pixels.components == 4;
        prepared.images.insert(
            id,
            Arc::new(aurora_render::preview::Image {
                size: [pixels.width, pixels.height],
                rgba: rgba.clone().into(),
            }),
        );
        let mips = aurora_render::build_mips(pixels.width, pixels.height, rgba, 12);
        prepared.textures.push(Texture {
            id,
            texels: texels(pool, mips, &mut held),
            alpha,
            has_alpha,
        });
    }
    Ok(prepared)
}
/// How long a click placing the preview where an earlier prim could still
/// come waits for the click that confirms it (`Imports::send_anchor`).
pub const ANCHOR_CONFIRM: std::time::Duration = std::time::Duration::from_secs(10);

/// The faces' looks of a local mesh (`Prepared::mesh_materials`): what its
/// upload gives them, and the file's whole material.
pub const UPLOAD_LOOK: usize = 0;
pub const FULL_LOOK: usize = 1;

impl Entry {
    /// A new revision's face looks (`Prepared::mesh_materials`) in place of
    /// the last one's.
    pub fn install_mesh_materials(
        &mut self,
        looks: Vec<Option<[(Uuid, PbrMaterial); 2]>>,
        materials: &mut crate::scene::meshes::MaterialStreamer,
    ) {
        for id in self.local_mesh_materials.drain(..).flatten().flatten() {
            materials.remove_local(&id);
        }
        for look in looks {
            self.local_mesh_materials.push(look.map(|pair| {
                pair.map(|(id, value)| {
                    materials.insert(id, value);
                    id
                })
            }));
        }
    }
}

/// Each face's look on a prim that shows a local mesh, the one the row
/// chose (`Entry::full_look`) of `Entry::local_mesh_materials`: the faces of
/// one model, or of every instance in turn for a scene assembly
/// (`scene::assemble`'s order).
pub fn face_looks(entry: &Entry, model: Option<usize>) -> Option<Arc<[Option<Uuid>]>> {
    let Some(Source::Mesh(draft)) = &entry.source else { return None };
    if entry.local_mesh_materials.is_empty() {
        return None;
    }
    let instances: Vec<_> = match model {
        Some(model) => draft.scene.instances.iter().find(|i| i.model == model).into_iter().collect(),
        None => draft.scene.instances.iter().collect(),
    };
    let looks: Arc<[Option<Uuid>]> = instances
        .into_iter()
        .filter_map(|instance| Some((instance, draft.scene.models.get(instance.model)?)))
        .flat_map(|(instance, model)| {
            model.faces.iter().enumerate().map(|(slot, face)| {
                let index = *instance.materials.get(slot).unwrap_or(&face.material);
                // past the scene's materials: the plain face, last
                let look = if entry.full_look { FULL_LOOK } else { UPLOAD_LOOK };
                entry
                    .local_mesh_materials
                    .get(index)
                    .copied()
                    .flatten()
                    .or_else(|| entry.local_mesh_materials.last().copied().flatten())
                    .map(|pair| pair[look])
            })
        })
        .collect();
    (!looks.is_empty()).then_some(looks)
}
impl Imports {
    pub fn target_local(&mut self, entry_id: Uuid, object: Uuid, faces: &[u8], use_scale: bool) {
        use crate::world::objects::LocalAppearance;
        let Some(entry) = self.entries.iter().find(|entry| entry.id == entry_id) else {
            return;
        };
        let appearance = match &entry.source {
            Some(Source::Mesh(draft)) => {
                self.local_targets.insert(
                    object,
                    Target {
                        entry: entry_id,
                        model: instance_model(entry),
                        use_scale,
                        scene: entry.local_scene && scene::supported(draft),
                    },
                );
                return;
            }
            Some(Source::Texture(_) | Source::Stored(..)) => LocalAppearance::Texture(entry_id),
            Some(Source::Material { .. }) => LocalAppearance::Material(entry_id),
            _ => return,
        };
        let slot = if matches!(appearance, LocalAppearance::Material(_)) {
            crate::world::objects::LocalTextureSlot::Material
        } else {
            crate::world::objects::LocalTextureSlot::Diffuse
        };
        if faces.is_empty() {
            let faces: Vec<_> = self
                .local_appearance_targets
                .iter()
                .filter(|((id, face), _)| *id == object && face.is_some())
                .map(|((_, face), value)| (*face, *value))
                .collect();
            for (face, current) in faces {
                self.set_local_appearance_target(object, face, LocalAppearance::with_texture(Some(current), slot, Some(entry_id)));
            }
            let current = self.local_appearance_targets.get(&(object, None)).copied();
            self.set_local_appearance_target(object, None, LocalAppearance::with_texture(current, slot, Some(entry_id)));
        } else {
            for face in faces {
                let current = self
                    .local_appearance_targets
                    .get(&(object, Some(*face)))
                    .or_else(|| self.local_appearance_targets.get(&(object, None)))
                    .copied();
                self.set_local_appearance_target(object, Some(*face), LocalAppearance::with_texture(current, slot, Some(entry_id)));
            }
        }
    }
    pub fn apply_appearance_targets(&self, objects: &mut crate::world::objects::ObjectStore) {
        for ((id, face), appearance) in &self.local_appearance_targets {
            let Some(appearance) = appearance.retain(|id| self.entries.iter().any(|entry| entry.id == id && entry.local_published)) else {
                continue;
            };
            let Some(index) = objects.index_of_uuid(id) else { continue };
            if objects.get(index).is_some_and(|object| {
                object.render.local_appearance.get(face) == Some(&appearance)
                    && (face.is_some()
                        || object
                            .render
                            .local_appearance
                            .keys()
                            .all(|face| face.is_none() || self.local_appearance_targets.contains_key(&(*id, *face))))
            }) {
                continue;
            }
            if let Some(object) = objects.get_mut(index) {
                if face.is_none() {
                    object
                        .render
                        .local_appearance
                        .retain(|face, _| face.is_none() || self.local_appearance_targets.contains_key(&(*id, *face)));
                }
                object.render.local_appearance.insert(*face, appearance);
                object.material_dirty = true;
                object.render.needs_records = true;
            }
        }
    }

    pub fn sync_local_duplicate_bindings(&mut self, objects: &mut crate::world::objects::ObjectStore) {
        let mut changes = objects.take_local_duplicate_changes();
        for (id, face, appearance) in &mut changes {
            let retained =
                appearance.and_then(|value| value.retain(|id| self.entries.iter().any(|entry| entry.id == id && entry.local_published)));
            // A local file may have been removed while the copy was in flight.
            if retained != *appearance
                && let Some(index) = objects.index_of_uuid(id)
                && let Some(object) = objects.get_mut(index)
            {
                if let Some(value) = retained {
                    object.render.local_appearance.insert(*face, value);
                } else {
                    object.render.local_appearance.remove(face);
                }
                object.material_dirty = true;
                object.render.needs_records = true;
            }
            *appearance = retained;
        }
        self.sync_local_appearance_changes(changes);
    }
    pub fn clear_appearance_targets(&mut self, objects: &mut crate::world::objects::ObjectStore, ids: &[Uuid], entry: Option<Uuid>) {
        self.local_appearance_targets.retain(|(id, _), appearance| {
            if !ids.contains(id) {
                return true;
            }
            let Some(remaining) = appearance.retain(|id| entry.is_some_and(|entry| id != entry)) else {
                return false;
            };
            *appearance = remaining;
            true
        });
        for id in ids {
            let Some(index) = objects.index_of_uuid(id) else { continue };
            if let Some(object) = objects.get_mut(index) {
                let mut changed = false;
                object.render.local_appearance.retain(|_, appearance| {
                    let remaining = appearance.retain(|id| entry.is_some_and(|entry| id != entry));
                    changed |= remaining != Some(*appearance);
                    if let Some(remaining) = remaining {
                        *appearance = remaining;
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    object.material_dirty = true;
                    object.render.needs_records = true;
                }
            }
        }
    }
    pub fn publish_local(&mut self, id: Uuid, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context, pool: Option<Arc<StagingPool>>) {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id && e.local && !e.local_pending) else {
            return;
        };
        entry.sync_image_size(self.load_preferences.limit_texture_size);
        let Some(mut source) = entry.source.clone() else {
            return;
        };
        entry.local_pending = true;
        entry.local_again = false;
        entry.local_failed_generation = None;
        let generation = entry.preview_generation;
        entry.local_job_generation = generation;
        let options = entry.options;
        let tx = self.tx.clone();
        let wake = ctx.clone();
        jobs.execute(move || {
            // a twin of a row that let go of its pixels (`try_on`)
            let read = source.load_pixels();
            let unreadable = read.as_ref().err().cloned();
            let result = read
                .map_err(String::from)
                .and_then(|()| prepare(id, generation, &source, options, pool.as_deref()));
            let _ = tx.send(Worker::Local(id, generation, result));
            if let Some(error) = unreadable {
                let _ = tx.send(Worker::Unreadable(id, generation, error));
            }
            wake.request_repaint();
        });
    }
    /// Mesh assets are CPU data, so installing them must not depend on the
    /// graphics handle temporarily owned by App::frame during UI callbacks.
    pub fn install_local_meshes(
        &mut self,
        meshes: &mut crate::scene::meshes::MeshStreamer,
        materials: &mut crate::scene::meshes::MaterialStreamer,
        jobs: &crate::scene::jobs::Jobs,
    ) -> bool {
        if self.local_uploads.is_empty() {
            return false;
        }
        let mut remaining = Vec::new();
        let mut changed = false;
        for prepared in self.local_uploads.drain(..) {
            if prepared.meshes.is_empty() || !prepared.textures.is_empty() || prepared.material.is_some() {
                remaining.push(prepared);
                continue;
            }
            let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == prepared.entry) else {
                jobs.discard(prepared);
                continue;
            };
            if entry.preview_generation != prepared.generation {
                entry.local_outdated(prepared.generation);
                jobs.discard(prepared);
                continue;
            }
            for id in entry.local_mesh_ids.drain(..) {
                meshes.remove_local(&id);
            }
            entry.local_scene_size = prepared.scene_size;
            entry.install_mesh_materials(prepared.mesh_materials, materials);
            for mesh in prepared.meshes {
                entry.local_mesh_ids.push(mesh.id);
                meshes.insert_local(mesh.id, mesh.data, mesh.header, mesh.skin);
            }
            entry.local_published = true;
            entry.local_generation = prepared.generation;
            entry.local_pending = false;
            changed = true;
        }
        self.local_uploads = remaining;
        changed
    }
    pub fn watch_local(&mut self, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context) {
        let now = Instant::now();
        for entry in &mut self.entries {
            if !entry.local_live {
                continue;
            }
            let Some(watch) = &mut entry.watch else {
                continue;
            };
            if watch.pending || watch.next > now {
                continue;
            }
            watch.pending = true;
            watch.next = now
                + Duration::from_secs_f32(
                    self.load_preferences
                        .local_reload_seconds
                        .clamp(if entry.source.is_none() { 5.0 } else { 0.1 }, 3600.0),
                );
            let paths = watch.paths.clone();
            let id = entry.id;
            let tx = self.tx.clone();
            let wake = ctx.clone();
            jobs.execute(move || {
                let _ = tx.send(Worker::Watch(id, stamp(&paths)));
                wake.request_repaint();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sizes of a full RGBA mip chain (`build_mips`), without texels:
    /// `staged_bytes` reads the sizes only.
    fn chain(width: u32, height: u32) -> Vec<(u32, u32, Vec<u8>)> {
        let (mut w, mut h) = (width, height);
        let mut levels = vec![(w, h, Vec::new())];
        while w > 1 || h > 1 {
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
            levels.push((w, h, Vec::new()));
        }
        levels
    }

    #[test]
    fn a_2048_chain_is_kept_for_the_main_thread_where_a_chunk_is_16_mb() {
        // #5131: the small pool's chunk (integrated GPU, or under 4 GB)
        // takes 1500² but not 2048², which the reporters saw as a file
        // that loads once resized.
        let stageable = |region, mips: &[_]| share(staged_bytes(mips), 0, (region, 4 * region));
        let small = 16 << 20;
        assert!(!stageable(small, &chain(2048, 2048)));
        assert!(stageable(small, &chain(1500, 1500)));
        assert!(stageable(small, &chain(2048, 1024)));
        // the large and window pools' 32 MB chunks take every local size
        assert!(stageable(32 << 20, &chain(2048, 2048)));
    }

    #[test]
    fn an_import_leaves_most_of_the_staging_memory_to_the_world() {
        // the smallest pool, and the largest chain that one of its regions takes
        let pool = (32 << 20, 64 << 20);
        let chain = staged_bytes(&chain(2048, 2048));
        assert!(share(chain, 0, pool) && !share(chain, chain, pool));
        // small ones, up to a quarter
        let taken = (0..100).fold(0, |held, _| if share(1 << 20, held, pool) { held + (1 << 20) } else { held });
        assert_eq!(taken, 16 << 20);
    }

    #[test]
    fn the_main_thread_writes_one_2048_chain_a_frame() {
        let full = 2048 * 2048 * 4 * 4 / 3;
        // the first one goes, however large; a second waits for the next frame
        assert!(writes_this_frame(0, full));
        assert!(!writes_this_frame(full, full));
        // smaller chains share a frame, staged ones never wait
        let quarter = 1024 * 1024 * 4 * 4 / 3;
        assert!(writes_this_frame(quarter, quarter));
        assert!(writes_this_frame(full, 0));
    }

    #[test]
    fn a_local_texture_without_a_staging_pool_is_kept_for_the_main_thread() {
        // It was refused with "GPU preparation is busy" before #5131.
        let id = Uuid::from_u128(5131);
        let source = Source::Texture(crate::imports::tests::image(300, 200));
        let prepared = prepare(id, 1, &source, Default::default(), None).expect("no pool is no refusal");
        let [texture] = prepared.textures.as_slice() else {
            panic!("one texture")
        };
        assert_eq!(texture.id, id);
        let Texels::Mips(mips) = &texture.texels else {
            panic!("kept for the main thread")
        };
        let (width, height, data) = &mips[0];
        assert_eq!(data.len(), *width as usize * *height as usize * 4);
        assert!(texture.texels.ready());
        assert!(prepared.images.contains_key(&id));
    }

    /// One file's map in two rows: prepared alike, they share one texture;
    /// limited otherwise, each has its own, so a second row never draws
    /// over the first one's preview.
    #[test]
    fn a_map_limited_otherwise_has_its_own_local_texture() {
        let map = LocalImage {
            path: None,
            key: Uuid::new_v4(),
            name: "diffuse".into(),
            pixels: crate::imports::tests::image(64, 64),
            asset: None,
            empty_alpha: false,
            from_group: false,
            stored: None,
        };
        let material = |max: u32| {
            let source = Source::Material {
                value: PbrMaterial::default(),
                images: Box::new([Some(map.clone()), None, None, None]),
            };
            let options = import_texture::Options {
                max_width: max,
                max_height: max,
                ..Default::default()
            };
            let prepared = prepare(Uuid::new_v4(), 1, &source, options, None).expect("prepared");
            let id = prepared.material.and_then(|m| m.base_color_texture).expect("the map");
            assert_eq!(prepared.textures.iter().map(|t| t.id).collect::<Vec<_>>(), vec![id]);
            id
        };
        assert_ne!(material(32), material(64), "32 px and 64 px are two textures");
        assert_eq!(material(64), material(128), "both keep 64 px: one texture");
    }

    #[test]
    fn a_local_mesh_carries_the_colours_and_textures_its_upload_gives_its_faces() {
        let mut draft = super::super::tests::mesh_fixture();
        let scene = Arc::make_mut(&mut draft.scene);
        let used = scene.used_materials();
        let first = *used.first().expect("a used material");
        scene.materials[first].value.base_color_factor = [0.8, 0.2, 0.1, 1.0];
        let asset = Uuid::new_v4();
        scene.materials[first].images[0] = Some(7);
        draft.images.insert(
            7,
            LocalImage {
                path: None,
                key: Uuid::new_v4(),
                name: "diffuse".into(),
                pixels: super::super::tests::image(4, 4),
                // an inventory texture: nothing to stage, so no pool needed
                asset: Some(asset),
                empty_alpha: false,
                from_group: false,
                stored: None,
            },
        );
        let id = Uuid::new_v4();
        let look = |draft: &super::super::mesh::Draft| {
            let prepared = prepare(id, 1, &Source::Mesh(Box::new(draft.clone())), Default::default(), None).expect("prepared");
            prepared.mesh_materials[first].clone().expect("a used material has a look")[UPLOAD_LOOK]
                .1
                .clone()
        };
        draft.options.textures = true;
        let material = look(&draft);
        assert_eq!(material.base_color_factor, [0.8, 0.2, 0.1, 1.0], "the diffuse colour");
        assert_eq!(
            material.base_color_texture,
            Some(asset),
            "the diffuse texture with Include textures"
        );
        draft.options.textures = false;
        let material = look(&draft);
        assert_eq!(
            material.base_color_texture, None,
            "no texture without Include textures, as the upload"
        );
        assert_eq!(material.base_color_factor, [0.8, 0.2, 0.1, 1.0]);
        // the file's own image, with no staging pool (no graphics): the
        // colour alone, and the mesh is still shown
        draft.options.textures = true;
        if let Some(image) = draft.images.get_mut(&7) {
            image.asset = None;
        }
        let material = look(&draft);
        assert_eq!(material.base_color_texture, None);
        assert_eq!(material.base_color_factor, [0.8, 0.2, 0.1, 1.0]);
    }

    #[test]
    fn the_full_look_carries_every_map_of_the_file_whatever_include_textures_says() {
        let mut draft = super::super::tests::mesh_fixture();
        let scene = Arc::make_mut(&mut draft.scene);
        let first = *scene.used_materials().first().expect("a used material");
        let material = &mut scene.materials[first];
        material.value.metallic_factor = 0.3;
        material.value.roughness_factor = 0.6;
        material.value.emissive_factor = [0.1, 0.2, 0.3];
        material.value.double_sided = true;
        let assets: Vec<Uuid> = (0..4).map(|_| Uuid::new_v4()).collect();
        for (slot, asset) in assets.iter().enumerate() {
            material.images[slot] = Some(10 + slot);
            draft.images.insert(
                10 + slot,
                LocalImage {
                    path: None,
                    key: Uuid::new_v4(),
                    name: format!("map {slot}"),
                    pixels: super::super::tests::image(4, 4),
                    asset: Some(*asset),
                    empty_alpha: false,
                    from_group: false,
                    stored: None,
                },
            );
        }
        draft.options.textures = false;
        let prepared = prepare(Uuid::new_v4(), 1, &Source::Mesh(Box::new(draft)), Default::default(), None).expect("prepared");
        let [(upload_id, upload), (full_id, full)] = prepared.mesh_materials[first].clone().expect("both looks");
        assert_ne!(upload_id, full_id);
        assert_eq!(upload.base_color_texture, None, "the upload's look follows Include textures");
        assert_eq!(upload.normal_texture, None, "and keeps the diffuse alone");
        assert_eq!(
            [
                full.base_color_texture,
                full.normal_texture,
                full.metallic_roughness_texture,
                full.emissive_texture
            ],
            [Some(assets[0]), Some(assets[1]), Some(assets[2]), Some(assets[3])]
        );
        assert_eq!((full.metallic_factor, full.roughness_factor), (0.3, 0.6));
        assert_eq!(full.emissive_factor, [0.1, 0.2, 0.3]);
        assert!(full.double_sided);
    }

    #[test]
    fn a_face_takes_its_instance_material_on_one_model_and_on_a_scene() {
        let draft = super::super::tests::mesh_fixture();
        let faces: usize = draft.scene.instances.iter().map(|i| draft.scene.models[i.model].faces.len()).sum();
        let looks: Vec<_> = (0..draft.scene.materials.len())
            .map(|_| Some([Uuid::new_v4(), Uuid::new_v4()]))
            .collect();
        let instance = &draft.scene.instances[0];
        let first = draft.scene.models[instance.model].faces[0].material;
        let pair = looks[*instance.materials.first().unwrap_or(&first)].expect("a look");
        let expected = Some(pair[FULL_LOOK]);
        let mut entry = Entry::new(
            PathBuf::from("box.dae"),
            Ok(Source::Mesh(Box::new(draft.clone()))),
            Default::default(),
        );
        assert_eq!(
            face_looks(&entry, Some(instance.model)),
            None,
            "not published yet: the prim's own look"
        );
        entry.local_mesh_materials = looks;
        let one = face_looks(&entry, Some(instance.model)).expect("one model");
        assert_eq!(one.len(), draft.scene.models[instance.model].faces.len());
        assert_eq!(one[0], expected);
        let scene = face_looks(&entry, None).expect("a scene");
        assert_eq!(scene.len(), faces, "every instance's faces, in turn");
        assert_eq!(scene[0], expected);
        entry.full_look = false;
        let upload = face_looks(&entry, None).expect("a scene");
        assert_eq!(upload[0], Some(pair[UPLOAD_LOOK]), "the switch picks the upload's look");
        // a file without materials: every face is the plain one
        let mut bare = draft.clone();
        let scene = Arc::make_mut(&mut bare.scene);
        scene.materials.clear();
        for instance in &mut scene.instances {
            instance.materials.clear();
        }
        let id = Uuid::new_v4();
        let prepared = prepare(id, 1, &Source::Mesh(Box::new(bare.clone())), Default::default(), None).expect("prepared");
        let plain = prepared.mesh_materials.last().cloned().flatten().expect("the plain face");
        assert_eq!(prepared.mesh_materials.len(), 1);
        for (_, value) in &plain {
            assert_eq!(
                (value.base_color_factor, value.base_color_texture, value.metallic_factor),
                ([1.0; 4], None, 0.0),
                "white, untextured, not metal, in both looks"
            );
        }
        let mut entry = Entry::new(PathBuf::from("bare.dae"), Ok(Source::Mesh(Box::new(bare))), Default::default());
        let full = plain[FULL_LOOK].0;
        entry.local_mesh_materials = vec![Some(plain.map(|(id, _)| id))];
        let looks = face_looks(&entry, None).expect("a scene");
        assert!(looks.iter().all(|look| *look == Some(full)), "not the prim's plywood");
    }

    #[test]
    fn a_local_mesh_face_shows_its_own_look_under_what_is_dropped_on_the_prim() {
        let cube = &crate::build::shapes::shapes()[0];
        let update = crate::demo::build_rez(&aurora_net::build::NewPrim {
            handle: 1,
            group_id: Uuid::nil(),
            pcode: aurora_prim::params::LL_PCODE_VOLUME,
            material: 3,
            add_flags: 0,
            shape: cube.raw(),
            ray_start: glam::Vec3::ZERO,
            ray_end: glam::Vec3::X,
            ray_target: Uuid::nil(),
            ray_end_is_intersection: false,
            bypass_raycast: true,
            scale: glam::Vec3::splat(0.5),
            rotation: cube.rotation(),
            state: 0,
        });
        let mut object = crate::world::objects::Object::from_update(1, update);
        let look = Uuid::new_v4();
        object.render.local_mesh_materials = Some(vec![Some(look), None].into());
        assert_eq!(object.visual_material(0), None, "no local mesh shown: the prim's own");
        object.render.local_volume = Some(Box::new(object.volume));
        assert_eq!(object.visual_material(0), Some(look));
        assert_eq!(object.visual_material(1), None, "a face without a look keeps the prim's");
        let dropped = Uuid::new_v4();
        object
            .render
            .local_appearance
            .insert(Some(0), crate::world::objects::LocalAppearance::Material(dropped));
        assert_eq!(object.visual_material(0), Some(dropped), "a material dropped on the face wins");
    }

    #[test]
    fn deleting_scene_objects_reduces_live_appearances_and_preserves_restoration() {
        use crate::world::objects::{ObjKey, ObjectStore};
        for count in [1, 3] {
            for material in [false, true] {
                let source = if material {
                    Source::Material {
                        value: PbrMaterial::default(),
                        images: Box::new(std::array::from_fn(|_| None)),
                    }
                } else {
                    Source::Texture(Arc::new(DecodedImage {
                        width: 1,
                        height: 1,
                        components: 3,
                        data: vec![255; 3],
                        discard: 0,
                    }))
                };
                let mut entry = Entry::new("local-demo".into(), Ok(source), Default::default());
                entry.local = true;
                entry.local_published = true;
                let id = entry.id;
                let mut imports = Imports {
                    entries: vec![entry],
                    ..Default::default()
                };
                let mut objects = ObjectStore::default();
                let mut updates = Vec::new();
                for n in 0..count {
                    let mut update = crate::demo::action_avatar(false);
                    update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
                    update.parent_id = 0;
                    update.local_id = 970 + n as u32;
                    update.full_id = Uuid::new_v4();
                    objects.upsert(1, update.clone());
                    imports.target_local(id, update.full_id, &[], false);
                    updates.push(update);
                }
                imports.apply_appearance_targets(&mut objects);
                assert_eq!(imports.appearance_status(&objects).faces.len(), count);
                for (n, update) in updates.iter().enumerate() {
                    objects.remove(&ObjKey {
                        region: 1,
                        local_id: update.local_id,
                    });
                    let status = imports.appearance_status(&objects);
                    assert_eq!(status.faces.len(), count - n - 1);
                    assert_eq!(status.textures + status.materials, usize::from(n + 1 < count));
                    assert_eq!(status.remembered_objects, count, "absent objects keep their stored applications");
                }
                objects.upsert(1, updates[0].clone());
                imports.apply_appearance_targets(&mut objects);
                let status = imports.appearance_status(&objects);
                assert_eq!(status.faces.len(), 1);
                assert_eq!((status.textures, status.materials), if material { (0, 1) } else { (1, 0) });
                assert_eq!(imports.entries.len(), 1);
            }
        }
    }

    #[test]
    fn local_duplicates_join_the_registry_and_share_file_removal_without_resurrection() {
        use crate::world::objects::{LocalAppearance, ObjectStore};
        for removal in 0..3 {
            let removed_in_flight = removal != 0;
            let mut update = crate::demo::action_avatar(false);
            update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
            update.parent_id = 0;
            let original_id = update.full_id;
            let mut objects = ObjectStore::default();
            objects.upsert(0, update.clone());
            let mut entry = Entry::new(
                "local.gltf".into(),
                Ok(Source::Material {
                    value: PbrMaterial::default(),
                    images: Box::new(std::array::from_fn(|_| None)),
                }),
                Default::default(),
            );
            entry.local = true;
            entry.local_published = true;
            let material = entry.id;
            let mut imports = Imports {
                entries: vec![entry],
                ..Default::default()
            };
            imports.set_local_appearance_target(original_id, Some(1), Some(LocalAppearance::Material(material)));
            imports.apply_appearance_targets(&mut objects);
            objects.expect_local_duplicates(0, &[update.local_id], glam::Vec3::X, false, None);
            if removal == 1 {
                imports.entries.clear();
            } else if removal == 2 {
                imports.clear_all_appearance_targets(&mut objects);
            }
            update.local_id += 100;
            update.full_id = Uuid::new_v4();
            update.position += glam::Vec3::X;
            let copy_id = update.full_id;
            let copy = objects.upsert(0, update);
            imports.sync_local_duplicate_bindings(&mut objects);
            if removed_in_flight {
                assert!(objects.get(copy).unwrap().render.local_appearance.is_empty());
                assert!(!imports.local_appearance_targets.contains_key(&(copy_id, Some(1))));
                continue;
            }
            assert_eq!(
                imports.local_appearance_targets[&(copy_id, Some(1))],
                LocalAppearance::Material(material)
            );
            assert_eq!(imports.appearance_status(&objects).remembered_objects, 2);
            imports.clear_appearance_targets(&mut objects, &[original_id], None);
            assert_eq!(
                objects.get(copy).unwrap().local_appearance(1),
                Some(LocalAppearance::Material(material))
            );
            imports.clear_appearance_targets(&mut objects, &[copy_id], Some(material));
            imports.apply_appearance_targets(&mut objects);
            assert!(objects.get(copy).unwrap().render.local_appearance.is_empty());
        }
    }

    #[test]
    fn removing_a_local_map_preserves_other_channels_and_does_not_reapply_it() {
        use crate::world::objects::{LocalAppearance, LocalTextureSlot, ObjectStore};
        let mut update = crate::demo::action_avatar(false);
        update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        let id = update.full_id;
        let mut objects = ObjectStore::default();
        let index = objects.upsert(0, update);
        let mut imports = Imports::default();
        let mut appearance = None;
        for (n, slot) in [LocalTextureSlot::Diffuse, LocalTextureSlot::Normal, LocalTextureSlot::Specular]
            .into_iter()
            .enumerate()
        {
            let mut entry = Entry::new(
                format!("channel-{n}.png").into(),
                Ok(Source::Texture(Arc::new(DecodedImage {
                    width: 1,
                    height: 1,
                    components: 3,
                    data: vec![128, 128, 255],
                    discard: 0,
                }))),
                Default::default(),
            );
            entry.local = true;
            entry.local_published = true;
            appearance = LocalAppearance::with_texture(appearance, slot, Some(entry.id));
            imports.entries.push(entry);
        }
        let diffuse = imports.entries[0].id;
        let normal = imports.entries[1].id;
        let specular = imports.entries[2].id;
        imports.set_local_appearance_target(id, Some(0), appearance);
        imports.apply_appearance_targets(&mut objects);
        assert_eq!(imports.appearance_status(&objects).textures, 3);
        imports.clear_appearance_targets(&mut objects, &[id], Some(normal));
        imports.apply_appearance_targets(&mut objects);
        let object = objects.get(index).unwrap();
        assert_eq!(object.local_texture(0, LocalTextureSlot::Diffuse), Some(diffuse));
        assert_eq!(object.local_texture(0, LocalTextureSlot::Normal), None);
        assert_eq!(object.local_texture(0, LocalTextureSlot::Specular), Some(specular));
        assert_eq!(imports.appearance_status(&objects).textures, 2);
        // Applying a surface from the library preserves the map bindings too.
        imports.target_local(normal, id, &[], false);
        imports.apply_appearance_targets(&mut objects);
        assert_eq!(
            objects.get(index).unwrap().local_texture(0, LocalTextureSlot::Diffuse),
            Some(normal)
        );
        assert_eq!(
            objects.get(index).unwrap().local_texture(0, LocalTextureSlot::Specular),
            Some(specular)
        );
        imports.clear_all_appearance_targets(&mut objects);
        assert!(objects.get(index).unwrap().render.local_appearance.is_empty());
    }

    #[test]
    fn local_appearance_applies_selected_faces_and_restores_latest_server_state() {
        use crate::world::objects::{LocalAppearance, ObjectStore};
        let mut update = crate::demo::action_avatar(false);
        update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        let id = update.full_id;
        let server_material = Uuid::new_v4();
        update.extra.render_materials = vec![(0, server_material)];
        let mut objects = ObjectStore::default();
        let index = objects.upsert(0, update.clone());
        let mut texture = Entry::new(
            "image.png".into(),
            Ok(Source::Texture(Arc::new(DecodedImage {
                width: 1,
                height: 1,
                components: 3,
                data: vec![255; 3],
                discard: 0,
            }))),
            Default::default(),
        );
        let texture_id = texture.id;
        let mut material = Entry::new(
            "material.gltf".into(),
            Ok(Source::Material {
                value: PbrMaterial::default(),
                images: Box::new(std::array::from_fn(|_| None)),
            }),
            Default::default(),
        );
        material.local_published = true;
        let material_id = material.id;
        texture.local = true;
        let mut imports = Imports {
            entries: vec![texture, material],
            ..Default::default()
        };
        imports.target_local(texture_id, id, &[], false);
        imports.apply_appearance_targets(&mut objects);
        assert!(
            objects.get(index).expect("object").render.local_appearance.is_empty(),
            "wait until the local asset is installed"
        );
        imports.entries[0].local_published = true;
        imports.apply_appearance_targets(&mut objects);
        let object = objects.get(index).expect("object");
        assert_eq!(object.visual_texture_face(0).texture, texture_id);
        assert_eq!(
            object.visual_material(0),
            None,
            "a texture preview replaces the visible PBR material"
        );
        assert_eq!(object.extra.render_materials, update.extra.render_materials);
        assert_ne!(object.te.as_ref().expect("server TE").face(0).texture, texture_id);
        imports.target_local(material_id, id, &[1], false);
        imports.apply_appearance_targets(&mut objects);
        assert_eq!(
            objects.get(index).expect("object").local_appearance(0),
            Some(LocalAppearance::Texture(texture_id))
        );
        assert_eq!(objects.get(index).expect("object").visual_material(1), Some(material_id));
        // Only effective local appearances are reported, once per source,
        // even when the all-face binding is overridden on a particular face.
        let status = imports.appearance_status(&objects);
        assert_eq!((status.textures, status.materials, status.remembered_objects), (1, 1, 1));
        assert_eq!(status.faces.len(), 1);
        assert_eq!(status.faces[&index] & 3, 3);
        // Simulator updates remain authoritative underneath both local previews.
        update.extra.render_materials = vec![(0, Uuid::new_v4()), (1, server_material)];
        objects.upsert(0, update.clone());
        assert_eq!(objects.get(index).expect("object").visual_material(1), Some(material_id));
        imports.clear_appearance_targets(&mut objects, &[id], Some(material_id));
        assert_eq!(
            objects.get(index).expect("object").visual_material(1),
            None,
            "the underlying local texture remains"
        );
        imports.clear_appearance_targets(&mut objects, &[id], None);
        let object = objects.get(index).expect("object");
        assert_eq!(object.visual_material(0), Some(update.extra.render_materials[0].1));
        assert_eq!(object.visual_material(1), Some(server_material));
        assert_eq!(object.visual_texture_face(0), *update.texture_entry.as_ref().expect("TE").face(0));
        assert!(object.material_dirty && object.render.needs_records);
        assert!(imports.local_appearance_targets.is_empty());
        assert!(imports.appearance_status(&objects).faces.is_empty());
    }

    #[test]
    fn local_mesh_jobs_encode_and_install_without_a_graphics_handle_and_replace_only_current_results() {
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let mut entry = Entry::new(
            "mesh.dae".into(),
            Ok(Source::Mesh(Box::new(crate::imports::tests::mesh_fixture()))),
            Default::default(),
        );
        entry.local = true;
        let id = entry.id;
        let mut imports = Imports {
            entries: vec![entry],
            ..Default::default()
        };
        let mut streamer =
            crate::scene::meshes::MeshStreamer::new(std::env::temp_dir().join(format!("aurora-local-mesh-{}", Uuid::new_v4())));
        let mut looks =
            crate::scene::meshes::MaterialStreamer::new(std::env::temp_dir().join(format!("aurora-local-look-{}", Uuid::new_v4())));
        let receive = |imports: &mut Imports| {
            let Worker::Local(received, generation, result) =
                imports.rx.recv_timeout(Duration::from_secs(10)).expect("local worker finishes")
            else {
                panic!("local mesh result")
            };
            assert_eq!(received, id);
            let prepared = result.expect("mesh preparation needs no GPU staging");
            assert_eq!(prepared.generation, generation);
            assert!(prepared.textures.is_empty() && prepared.material.is_none());
            let mesh = &prepared.meshes[0];
            let section = aurora_assets::mesh::section_bytes(&mesh.data, mesh.header.lods[3].expect("high LOD")).expect("high section");
            let faces = aurora_assets::decode_mesh_lod(section).expect("runtime decoder accepts the local mesh");
            assert_eq!(faces.iter().map(|face| face.indices.len() / 3).sum::<usize>(), 12);
            imports.local_uploads.push(prepared);
        };
        imports.publish_local(id, &jobs, &ctx, None);
        assert!(imports.entries[0].local_pending);
        // a first one dropped on the way (the preview's wearer or level
        // changed) is asked for again, once
        receive(&mut imports);
        assert!(!imports.entries[0].wants_local(), "on its way");
        imports.entries[0].invalidate_preview();
        assert!(!imports.install_local_meshes(&mut streamer, &mut looks, &jobs));
        assert!(!imports.entries[0].local_published && imports.entries[0].wants_local());
        imports.publish_local(id, &jobs, &ctx, None);
        // (an older one coming back late leaves the new one its place)
        let older = imports.entries[0].preview_generation - 1;
        imports.entries[0].local_outdated(older);
        assert!(imports.entries[0].local_pending && !imports.entries[0].local_again);
        receive(&mut imports);
        assert!(imports.install_local_meshes(&mut streamer, &mut looks, &jobs));
        let original = imports.entries[0].local_mesh_ids[0];
        let original_ids = imports.entries[0].local_mesh_ids.clone();
        // the faces' looks come with the mesh (a plain white face at least)
        let original_looks: Vec<_> = imports.entries[0]
            .local_mesh_materials
            .iter()
            .flatten()
            .flatten()
            .copied()
            .collect();
        assert!(!original_looks.is_empty() && original_looks.iter().all(|id| looks.peek(id).is_some()));
        assert!(streamer.meta(&original).is_some());
        assert!(imports.entries[0].local_published);
        assert!(!imports.entries[0].local_pending && !imports.entries[0].wants_local());

        imports.publish_local(id, &jobs, &ctx, None);
        receive(&mut imports);
        imports.entries[0].invalidate_preview();
        assert!(
            !imports.install_local_meshes(&mut streamer, &mut looks, &jobs),
            "an obsolete result cannot replace the active mesh"
        );
        assert_eq!(imports.entries[0].local_mesh_ids, original_ids);
        assert!(
            !imports.entries[0].local_pending,
            "an obsolete result must not prevent a new request"
        );

        imports.publish_local(id, &jobs, &ctx, None);
        receive(&mut imports);
        assert!(imports.install_local_meshes(&mut streamer, &mut looks, &jobs));
        let replacement = imports.entries[0].local_mesh_ids[0];
        assert_ne!(replacement, original);
        assert!(streamer.meta(&replacement).is_some());
        assert!(streamer.meta(&original).is_none(), "reloading retires the former local mesh");
        assert!(
            original_ids.iter().all(|id| streamer.meta(id).is_none()),
            "retire the complete old assembly too"
        );
        assert!(original_looks.iter().all(|id| looks.peek(id).is_none()), "and its looks");
        assert!(
            imports.entries[0]
                .local_mesh_materials
                .iter()
                .flatten()
                .flatten()
                .all(|id| looks.peek(id).is_some())
        );
        assert_eq!(imports.entries[0].local_generation, imports.entries[0].preview_generation);
        assert!(imports.local_uploads.is_empty());
    }
}
