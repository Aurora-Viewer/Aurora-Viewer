// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmath/llvolume.cpp, llmath/llvolume.h, llprimitive/llprimitive.h,
//   newview/llmeshrepository.cpp, newview/llvoavatar.cpp,
//   newview/llvoavatar.h, newview/llvovolume.cpp, newview/llvovolume.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Placement of the objects the scene sync visits: what each one needs
//! this frame (a transform-only update, or the full sync), computed in
//! parallel over a read-only view of the world and the scene.

use super::anchors::{self, AnchorRef};
use super::meshes::MeshStreamer;
use super::sync_sets::{PendingGeom, SyncState, Xf, XfCache};
use super::textures::TextureStreamer;
use super::{GeomEntry, GeomKey, GeomState, GpuGeom, ObjGpu, Scene, anim, animesh};
use crate::fast_hash::FastMap;
use crate::world::World;
use crate::world::objects::Object;
use aurora_render::arena::RecordStore;
use glam::{Mat4, Vec3};
use std::collections::HashMap;
use std::time::Instant;
use uuid::Uuid;

/// Radius of an avatar for the detail level of its rigged meshes and the
/// rank of whatever it wears: the diagonal of its animated extents
/// (LLVOAvatar::getLastAnimExtents), about 2.2 m standing.
pub(super) const AVATAR_LOD_RADIUS: f32 = 2.2;

/// Radius a mesh is ranked by in the download queue, from its LOD radius.
/// Anything worn by an avatar ranks as the whole avatar (calculate_score,
/// llmeshrepository.cpp: rigged or attachment, the avatar's extents),
/// already before its header tells it is rigged: ranked by its own scale (a
/// fraction of a metre for a head or its parts), a nearby avatar's head
/// waited behind the scenery. Cold-cache arrivals at KB on 2026-10-27 (a
/// fast link, 24 requests at once): 43 avatars shown only by the 60 s limit
/// ranked by their own scale, 7 ranked as their avatar; the scenery's
/// textures start later meanwhile (1,100 instead of 3,100 in the first
/// 30 s), which more requests at once make up for. Turned off on 2026-10-18,
/// when a slow link was the limit. `AURORA_WORN_RANK=own` ranks them by
/// their own scale, as before.
fn mesh_rank_radius(lod_radius: f32, worn: bool) -> f32 {
    static AVATAR_SCALE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let avatar_scale = *AVATAR_SCALE.get_or_init(|| std::env::var("AURORA_WORN_RANK").as_deref() != Ok("own"));
    rank_radius(lod_radius, worn && avatar_scale)
}

fn rank_radius(lod_radius: f32, worn: bool) -> f32 {
    if worn { lod_radius.max(AVATAR_LOD_RADIUS) } else { lod_radius }
}

/// Use the same LOD and range for every direction. Only discount the
/// download rank of scenery outside both views. A shared mesh keeps
/// the highest rank of its users in MeshStreamer::need.
pub(super) fn mesh_rank_pixels(view: &super::CullView, pos: Vec3, radius: f32, lod_radius: f32, lod_dist: f32, worn: bool) -> f32 {
    let px = mesh_rank_radius(lod_radius, worn) / lod_dist.max(0.1) * view.screen_height / view.tan_half_fov.max(1e-6);
    if worn || view.sphere_visible(pos, radius.max(lod_radius)) {
        px
    } else {
        px * 0.25
    }
}

/// What the sync does with an object this frame.
pub(super) enum Plan {
    /// Only its placement changed: applied from the parallel planning.
    Move(MoveSync),
    /// Full `sync_object` (geometry, faces, avatars…), with its transform
    /// when known. When the frame has no time left for it, the object
    /// waits in the backlog; `interim` then keeps the faces it already has
    /// in place (a moving object does not freeze while it waits).
    Full { xf: Option<Xf>, interim: Option<MoveSync> },
}

impl Plan {
    pub(super) fn xf(&self) -> Option<Xf> {
        match self {
            Plan::Move(m) => Some(m.xf),
            Plan::Full { xf, .. } => *xf,
        }
    }
}

/// A transform-only update, computed in parallel.
pub(super) struct MoveSync {
    pub(super) xf: Xf,
    pub(super) model: [[f32; 4]; 4],
    pub(super) center: Vec3,
    pub(super) radius: f32,
    /// `Placement::bounded`.
    pub(super) bounded: bool,
    pub(super) owner_avatar: Option<usize>,
    pub(super) mirror: bool,
    /// Placed by the GPU: `model` is relative to this anchor (a rigged
    /// mesh: its skeleton's, and the identity).
    pub(super) anchor: Option<AnchorRef>,
    pub(super) local_center: Vec3,
    pub(super) posed_rest: Option<[f32; 4]>,
    /// Some face record holds another model matrix or another anchor.
    pub(super) changed: bool,
    /// Updated (`needs_records`): the flag is cleared once applied.
    pub(super) clear_flags: bool,
    /// What its detail level was checked with (a HUD attachment: no size,
    /// it never changes level); None when it was not.
    pub(super) lod: Option<LodFrame>,
}

/// Model matrix and culling bounds of an object on its bound geometry.
pub(super) struct Placement {
    /// In the world, or relative to `anchor`.
    pub(super) model: Mat4,
    /// World bounds.
    pub(super) center: Vec3,
    pub(super) radius: f32,
    /// They hold every vertex drawn: not where the shape moves on its own
    /// (flexible prims, plants) nor where the model shears it (a mesh made
    /// for a skeleton, rezzed), and a rigged mesh's are its skeleton's or its
    /// pose's (`posed_rest`).
    pub(super) bounded: bool,
    pub(super) rigged: bool,
    pub(super) skeleton_owner: Option<(Uuid, usize)>,
    /// Placed by the GPU (anchors.rs): a worn object from its attachment
    /// point, a rigged mesh from its skeleton's anchor.
    pub(super) anchor: Option<AnchorRef>,
    /// `center` in the anchor's space.
    pub(super) local_center: Vec3,
    /// Rigged mesh posed by the GPU: the sphere of its skeleton in the
    /// anchor's space, which stands for its bounds without a sane pose.
    pub(super) posed_rest: Option<[f32; 4]>,
}

/// Scene state the frame list consults (sync_sets.rs).
pub(super) struct FrameState<'a> {
    pub(super) gpu: &'a [ObjGpu],
    pub(super) anchors: &'a anchors::Anchors,
    pub(super) geoms: &'a FastMap<GeomKey, GeomEntry>,
    pub(super) textures: &'a TextureStreamer,
    pub(super) mat_gen: u64,
    pub(super) mat_changes: &'a super::mat_changes::MatChanges,
    /// HUD attachments are placed when they change, not with their wearer
    /// at each frame (false with AURORA_SYNC_SLICE).
    pub(super) still_huds: bool,
}

impl SyncState for FrameState<'_> {
    fn rigged(&self, idx: usize) -> bool {
        self.gpu.get(idx).is_some_and(|g| g.moves_with_skeleton(self.anchors.of(idx)))
    }

    fn hud(&self, idx: usize) -> bool {
        self.still_huds && self.gpu.get(idx).is_some_and(|g| g.hud)
    }

    fn anchored(&self, idx: usize) -> bool {
        // (in the seconds of AURORA_MOVING_ANCHORS=alt that leave them to
        // the sync, what hangs from a mover is placed by it again)
        self.anchors
            .of(idx)
            .is_some_and(|a| a.slot != anchors::MOVER || anchors::movers_now())
    }

    fn needs_sync(&self, idx: usize, o: &Object) -> bool {
        o.render.needs_records
            || o.shape_dirty
            || o.material_dirty
            || self
                .gpu
                .get(idx)
                .is_some_and(|g| self.mat_changes.stale(&g.material_ids, g.mat_generation, self.mat_gen))
    }

    fn pending_due(&self, idx: usize) -> PendingGeom {
        let Some(g) = self.gpu.get(idx) else {
            return PendingGeom::Done;
        };
        let Some(key) = g.wanted_geom else {
            return PendingGeom::Done;
        };
        if g.geom == Some(key) {
            return PendingGeom::Done;
        }
        let state = self.geoms.get(&key).map(|e| &e.state);
        // The repaired level can win the race with its temporary stand-in
        // (e.g. a disk hit). Bind it as soon as either result wakes us.
        if let Some(shown) = g.stand_in.filter(|s| g.geom != Some(*s))
            && !matches!(state, Some(GeomState::Ready(_)))
        {
            match self.geoms.get(&shown).map(|e| &e.state) {
                Some(GeomState::Ready(_)) => return PendingGeom::Due,
                Some(GeomState::Pending) => return PendingGeom::Waits(wait_token(&shown)),
                _ => {}
            }
        }
        match state {
            Some(GeomState::Ready(_)) => PendingGeom::Due,
            Some(GeomState::Refused)
                if super::lod_hold::available_level(self.geoms, key, g.geom)
                    .is_some_and(|level| g.geom != Some(level) || !g.stands_in()) =>
            {
                PendingGeom::Due
            }
            // still being built or downloaded; a failed one is asked again
            // once the geometry cache drops it (Scene::geom_changed)
            Some(GeomState::Pending | GeomState::Refused | GeomState::Failed) => PendingGeom::Waits(wait_token(&key)),
            // a sculpt waits for its texture, or its placeholder when the
            // texture is missing; anything else is asked for
            None => match key {
                GeomKey::Sculpt { hash, lod } => {
                    let asked = |k| matches!(self.geoms.get(&k).map(|e| &e.state), Some(GeomState::Pending | GeomState::Failed));
                    let due = g.sculpt_wait.is_some_and(|t| {
                        self.textures.sculpt_map(&t).is_some()
                            || self.textures.sculpt_unavailable(&t)
                                && sculpt_stand_in(self.textures, &t, (hash, lod), g.geom).is_some_and(|k| !asked(k))
                    });
                    if due { PendingGeom::Due } else { PendingGeom::Later }
                }
                _ => PendingGeom::Due,
            },
        }
    }
}

/// What is to stand in for a sculpt (its hash, its level) while its `map` does
/// not come: the shape of what came of it, or the sphere. None while what is
/// `shown` does: it is that one, or was made of a part that is held no more.
pub(super) fn sculpt_stand_in(textures: &TextureStreamer, map: &Uuid, sculpt: (u64, u8), shown: Option<GeomKey>) -> Option<GeomKey> {
    let (hash, lod) = sculpt;
    let part = textures.sculpt_part_number(map);
    match shown {
        Some(GeomKey::SculptPlaceholder { hash: h, lod: l, part: p }) if (h, l) == sculpt && (p == part || part == 0) => None,
        _ => Some(GeomKey::SculptPlaceholder { hash, lod, part }),
    }
}

/// What the objects parked for geometry `key` are woken by (never 0):
/// equal keys give equal tokens, a rare equal token for another key only
/// wakes them for nothing.
pub(super) fn wait_token(key: &GeomKey) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    // Both variants of the same level can unblock the same object. The
    // geometry cache still distinguishes them by their full keys.
    match *key {
        GeomKey::Mesh { id, lod, .. } => GeomKey::Mesh { id, lod, alt: 0 }.hash(&mut h),
        _ => key.hash(&mut h),
    }
    h.finish().max(1)
}

/// The detail level of an object as the debug overlay shows it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LodInfo {
    /// Where the object is drawn (centre and radius of its bounds).
    pub at: Vec3,
    pub bounds: f32,
    /// Level of the geometry it is drawn with (0 lowest, 3 highest).
    pub shown: u8,
    /// Level its distance asks for at this moment.
    pub asked: u8,
    /// Radius and distance the level comes from (`lod_metrics`).
    pub radius: f32,
    pub distance: f32,
    pub rigged: bool,
}

/// LLVolume::mLODScaleBias (LLVolume::generate): what scales an object's
/// size into the radius its detail level is chosen with. Sculpts follow
/// their path like any other volume (a circle, as the build tools make
/// them: 0.6); only meshes always take 0.5.
fn lod_scale_bias(volume: &aurora_prim::params::VolumeParams) -> Vec3 {
    use aurora_prim::params::{LL_PCODE_PATH_CIRCLE, LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE};
    let path = volume.path.curve_type & 0xF0;
    let profile = volume.profile.curve_type & 0x0F;
    if volume.is_mesh() {
        Vec3::splat(0.5)
    } else if path == LL_PCODE_PATH_LINE && profile == LL_PCODE_PROFILE_CIRCLE {
        // cylinders don't care about the Z axis
        Vec3::new(0.6, 0.6, 0.0)
    } else if path == LL_PCODE_PATH_CIRCLE {
        Vec3::splat(0.6)
    } else {
        Vec3::splat(0.5)
    }
}

/// Camera focus promotes the level and the download priority of an
/// entire outfit. Keep the actual eye distance for sizing its rigged
/// meshes within that level, including while orbiting a fixed target.
#[derive(Clone, Copy, Default)]
pub(super) struct LodFrame {
    pub radius: f32,
    pub level_distance: f32,
    pub worn_at: Option<f32>,
    /// The sphere the second camera was asked about, when it did not see
    /// it: the level is chosen again once it does (`LodWatch::enter`).
    pub outside: Option<(Vec3, f32)>,
}

impl LodFrame {
    fn object(radius: f32, distance: f32) -> Self {
        Self {
            radius,
            level_distance: distance,
            worn_at: None,
            outside: None,
        }
    }

    pub(super) fn worn(distance: f32, focused: bool) -> Self {
        Self {
            radius: AVATAR_LOD_RADIUS,
            level_distance: super::geometry_budget::outfit_distance(distance, focused),
            worn_at: Some(distance),
            // (its parts are checked in turn: sync_sets.rs)
            outside: None,
        }
    }

    /// Keep close-ups at the uploaded high level on a modest card,
    /// whether the eye moved or the lens zoomed. As for level changes,
    /// move to a finer version at once and give a coarser one a margin.
    fn band(self, lod_factor: f32, fov_y: f32, near: Option<f32>, pressure: u8, shown: Option<u8>) -> u8 {
        let distance = self.worn_at.unwrap_or(self.level_distance);
        let worn = self.worn_at.is_some();
        if pressure > 0 && worn && super::worn_seen(distance, fov_y) < 4.0 {
            return 0;
        }
        let band = |d| super::high_band(self.radius, d, lod_factor, fov_y, worn, near);
        let raw = band(distance);
        match shown {
            Some(shown) if raw > shown => band(distance / (1.0 + super::lod_fade::MARGIN)).clamp(shown, raw),
            _ => raw,
        }
    }
}

/// Read-only view of the world and the scene for placing objects; shared
/// by the rayon workers of the sync's planning.
pub(super) struct SyncCtx<'a> {
    world: &'a World,
    meshes: &'a MeshStreamer,
    geoms: &'a FastMap<GeomKey, GeomEntry>,
    gpu: &'a [ObjGpu],
    palette_slots: &'a FastMap<Uuid, u32>,
    anchors: &'a super::anchors::Anchors,
    skin_binds: &'a super::skin_binds::SkinBinds,
    palettes: &'a [[[f32; 4]; 4]],
    anim_boxes: &'a FastMap<Uuid, super::anim_box::AnimBox>,
    records: &'a RecordStore,
    xf: &'a XfCache,
    now: Instant,
    eye: Vec3,
    /// The second camera: what it sees closer takes its detail from it
    /// (`scene::detail_distance`).
    second: Option<super::SecondView>,
    lod_factor: f32,
    tree_lod_factor: f32,
    fov_y: f32,
    /// `Scene::lod_repair` and `lod_lighten`: which variant of a mesh
    /// level is drawn.
    lod_repair: bool,
    lod_lighten: bool,
    /// `Scene::worn_near`.
    worn_near: Option<f32>,
    geometry_pressure: u8,
    draw_distance: f32,
    focused_wearer: Option<usize>,
    /// A level is kept within the margin of lod_fade.rs (its setting).
    lod_margin: bool,
    mesh_lod_overrides: &'a HashMap<crate::world::objects::ObjKey, u8>,
    mesh_lod_resets: &'a HashMap<crate::world::objects::ObjKey, super::mesh_inspection::LodReset>,
    surface_hidden: &'a std::collections::HashSet<usize>,
    hidden_types: super::render_types::Hidden,
    mat_gen: u64,
    mat_changes: &'a super::mat_changes::MatChanges,
}

impl SyncCtx<'_> {
    /// An object's transform, from this frame's cache when already placed.
    fn transform(&self, idx: usize) -> Option<Xf> {
        self.xf
            .get(idx)
            .or_else(|| Scene::object_transform_in(self.world, idx, self.now, 0, Some(self.xf)))
    }

    /// (radius, distance) used for an object's LOD (LLVOVolume::calcLOD):
    /// rigged meshes use their skeleton owner's distance and size (an
    /// animated object's animated box, anim_box.rs), other volumes the
    /// LOD-biased scale (LLVolume::mLODScaleBias).
    pub(super) fn lod_metrics(&self, idx: usize, o: &Object, pos: Vec3) -> (f32, f32) {
        let frame = self.lod_frame(idx, o, pos);
        (frame.radius, frame.level_distance)
    }

    /// One transform supplies both the detail level and the size on
    /// screen for the lighter variants of that level.
    pub(super) fn lod_frame(&self, idx: usize, o: &Object, pos: Vec3) -> LodFrame {
        let world = self.world;
        let distance = |c: Vec3, r: f32| super::detail_distance(self.eye, self.second.as_ref(), c, r);
        // (`c`, `r`: the sphere `distance` was asked about)
        let object = |radius: f32, distance: f32, c: Vec3, r: f32| LodFrame {
            outside: self
                .second
                .as_ref()
                .filter(|s| !super::sphere_inside(&s.planes, c, r))
                .map(|_| (c, r)),
            ..LodFrame::object(radius, distance)
        };
        if let Some(radius) = super::plants::tree_lod_radius(o) {
            return object(radius, distance(pos, radius), pos, radius);
        }
        if o.visual_volume().is_mesh() {
            // Resolve the wearer even for a rigid accessory, a mesh whose
            // skin has not arrived yet, or a pet with its own skeleton.
            let focused = o.parent_id != 0
                && self
                    .focused_wearer
                    .is_some_and(|target| Scene::wearer_avatar(world, idx).is_some_and(|(_, wearer)| wearer == target));
            let detail_distance = |d| super::geometry_budget::outfit_distance(d, focused);
            let rigged = o.visual_volume().sculpt.is_some_and(|s| self.meshes.skin(&s.texture).is_some());
            if rigged
                && let Some((owner_id, owner)) = Scene::skeleton_owner(world, idx)
                && let (Some(ow), Some((op, _, _))) = (world.objects.get(owner), self.transform(owner))
            {
                // animesh: half the diagonal of its animated box, from its
                // centre; before its first box, the size of its root
                if !ow.is_avatar()
                    && let Some(b) = self.anim_boxes.get(&owner_id)
                {
                    let (radius, centre) = b.lod_sphere();
                    return object(radius, detail_distance(distance(centre, radius)), centre, radius);
                }
                // avatars: diagonal of the animated extents
                if ow.is_avatar() {
                    let posed = self.gpu.get(owner).and_then(|g| g.posed_sphere);
                    return LodFrame::worn(super::worn_distance(self.eye, self.second.as_ref(), op, posed), focused);
                }
                let radius = (ow.visual_scale_at(self.now).length() * 0.5).max(0.5);
                return object(radius, detail_distance(distance(op, radius)), op, radius);
            }
            let radius = (o.visual_scale_at(self.now) * 0.5).length();
            return object(radius, detail_distance(distance(pos, radius)), pos, radius);
        }
        // (the second camera's view is tested on the prim's enclosing
        // sphere: the biased radius leaves out a cylinder's height, and a
        // tall one whose top the second camera sees kept the main
        // camera's level)
        let scale = o.visual_scale_at(self.now);
        let radius = (lod_scale_bias(&o.visual_volume()) * scale).length();
        let bound = radius.max((scale * 0.5).length());
        object(radius, distance(pos, bound), pos, bound)
    }

    /// The detail level of object `idx` at this size and distance
    /// (`object_lod`): the Second Life viewer's, kept within the margin of
    /// lod_fade.rs while its setting is on (from the level the object asked
    /// for last, `ObjGpu::level`).
    pub(super) fn level_for(&self, idx: usize, o: &Object, radius: f32, distance: f32) -> u8 {
        let shown = if self.lod_margin {
            self.gpu.get(idx).and_then(ObjGpu::level)
        } else {
            None
        };
        let level = super::object_lod(o, radius, distance, self.lod_factor, self.tree_lod_factor, self.fov_y, shown);
        if self.geometry_pressure >= 2
            && level == 3
            && distance > 0.0
            && o.parent_id != 0
            && o.visual_volume().is_mesh()
            && let Some((id, wearer)) = Scene::wearer_avatar(self.world, idx)
            && let Some(g) = self.gpu.get(wearer)
            && g.is_avatar
            && super::geometry_budget::preview_only(
                self.geometry_pressure,
                id == self.world.agent_id,
                g.cull_state,
                distance,
                self.fov_y,
            )
        {
            return 2;
        }
        if self.geometry_pressure > 0
            && level > 1
            && o.visual_volume().is_mesh()
            && distance > super::geometry_budget::far_edge(self.draw_distance, radius)
            && Scene::wearer_avatar(self.world, idx).is_none()
        {
            // Outside the drawing range plus a margin, keep a coarse mesh
            // available. The inspector and HUD overrides are applied later.
            return 1;
        }
        level
    }

    pub(super) fn band_for(&self, idx: usize, frame: LodFrame) -> u8 {
        let shown = self.gpu.get(idx).and_then(ObjGpu::high_variant).filter(|_| self.lod_margin);
        frame.band(self.lod_factor, self.fov_y, self.worn_near, self.geometry_pressure, shown)
    }

    /// What the debug overlay shows of the detail level of object `idx`
    /// (ui/debug_overlay.rs): None for what has no level of its own
    /// (avatars, HUD attachments, objects not drawn yet).
    pub(super) fn lod_info(&self, idx: usize) -> Option<LodInfo> {
        let g = self.gpu.get(idx)?;
        let o = self.world.objects.get(idx)?;
        if g.is_avatar || g.hud || g.faces.is_empty() {
            return None;
        }
        let (pos, _, _) = self.transform(idx)?;
        let (radius, distance) = self.lod_metrics(idx, o, pos);
        let level = |key: Option<GeomKey>| key?.level();
        Some(LodInfo {
            at: g.center,
            bounds: g.radius,
            shown: level(g.geom)?,
            asked: super::mesh_inspection::effective_lod(
                self.mesh_lod_overrides,
                self.mesh_lod_resets,
                o,
                false,
                self.level_for(idx, o, radius, distance),
            ),
            radius,
            distance,
            rigged: g.rigged,
        })
    }

    /// Model matrix and bounds of an object drawn with `geom`.
    pub(super) fn placement(&self, idx: usize, o: &Object, xf: Xf, geom_key: GeomKey, geom: &GpuGeom) -> Placement {
        let world = self.world;
        let (pos, rot, _) = xf;
        let scale = (o.visual_scale_at(self.now) * if xf.2 { world.hud_scale(idx) } else { 1.0 }).max(Vec3::splat(0.001));
        let skinned = matches!(geom_key, GeomKey::Mesh { id, .. } if self.meshes.skin(&id).is_some());
        let skeleton_owner = skinned.then(|| Scene::skeleton_owner(world, idx)).flatten();
        // A skinned mesh is drawn rigged only on a skeleton (worn, or an
        // animated object); rezzed in the world, it is a static mesh
        // (LLVolumeGeometryManager::rebuildGeom, indra/newview/llvovolume.cpp):
        // its geometry's bind shape is undone.
        let rigged = skeleton_owner.is_some();
        let unbind = match geom_key {
            GeomKey::Mesh { id, .. } if skinned && !rigged => self.meshes.unbind(&id),
            _ => None,
        };
        let owner_xf = skeleton_owner.and_then(|(_, owner_idx)| self.transform(owner_idx));
        let on_gpu = !xf.2 && anchors::enabled();
        // Rigged meshes are already in avatar skeleton space (bind pose):
        // placed with the skeleton of the avatar that wears them.
        let skeleton = match (skeleton_owner, owner_xf) {
            (Some((_, owner_idx)), Some((ap, ar, _))) => {
                let hud_scale = if xf.2 { world.hud_scale(idx) } else { 1.0 };
                Some((
                    owner_idx,
                    ap,
                    anchors::skeleton_model(world, self.meshes, owner_idx, ap, ar, hud_scale),
                ))
            }
            _ => None,
        };
        // its records read the skeleton's place in its palette: nothing to
        // write again when the wearer moves
        let skeleton_anchor = skeleton
            .filter(|_| on_gpu)
            .and_then(|(owner_idx, ..)| self.skeleton_anchor(owner_idx));
        // a worn object that only follows its attachment point, or an object
        // that moves by itself and what is linked below it: placed relative
        // to it once, the GPU does the rest
        // (a Linden plant keeps its own placement, worn or not)
        let plant = super::plants::plant_model(geom_key, o, pos, rot);
        let point_anchor = (!rigged && on_gpu && plant.is_none())
            .then(|| {
                anchors::anchored_or_moving(
                    world,
                    idx,
                    o,
                    |wearer, slot| Scene::anchor_matrix(self.palette_slots, self.palettes.len(), wearer, slot),
                    |mover, m| {
                        self.anchors
                            .mover_matrix(mover, m.full_id)
                            .filter(|&matrix| (matrix as usize) < self.palettes.len())
                    },
                )
            })
            .flatten();
        let unbind = unbind.unwrap_or(Mat4::IDENTITY);
        let world_model = match (skeleton, plant) {
            (Some((_, _, model)), _) => model,
            (None, Some(model)) => model,
            (None, None) => Mat4::from_scale_rotation_translation(scale, rot, pos) * unbind,
        };
        let model = match (skeleton_anchor, point_anchor) {
            (Some(_), _) => Mat4::IDENTITY,
            (None, Some((_, local_pos, local_rot))) => Mat4::from_scale_rotation_translation(scale, local_rot, local_pos) * unbind,
            (None, None) => world_model,
        };
        let center_local = (geom.min + geom.max) * 0.5;
        let half = (geom.max - geom.min) * 0.5;
        let mut center = world_model.transform_point3(center_local);
        let col_scale = world_model
            .x_axis
            .truncate()
            .length()
            .max(world_model.y_axis.truncate().length())
            .max(world_model.z_axis.truncate().length());
        let mut radius = (half.length() * col_scale).max(0.05);
        let mut posed_rest = None;
        // the bind-pose bounds can be anywhere (the bones bring the mesh
        // onto the skeleton): cull with the wearer's extent, as LL does
        if let Some((owner_idx, ap, _)) = skeleton
            && let Some(ow) = world.objects.get(owner_idx)
        {
            center = ap;
            radius = anchors::skeleton_extent(ow);
            let pelvis = world.avatar_lib.pelvis;
            posed_rest = skeleton_anchor.map(|_| [pelvis.x, pelvis.y, pelvis.z, radius]);
        }
        let model_for_bounds = world_model;
        if let Some((owner, _)) = skeleton_owner
            && let Some(&slot) = self.palette_slots.get(&owner)
            && let Some(binds) = match geom_key {
                GeomKey::Mesh { id, .. } => self.skin_binds.base_of(&id),
                _ => None,
            }
            && let Some((c, r)) = animesh::posed_bounds(&geom.joint_bounds, |j| {
                let b = self.skin_binds.list().get(binds as usize + j as usize)?;
                let p = self.palettes.get(slot as usize * anim::PALETTE_JOINTS + b.joint[0] as usize)?;
                Some(model_for_bounds * Mat4::from_cols_array_2d(p) * Mat4::from_cols_array_2d(&b.inverse_bind))
            })
        {
            let st_active = self
                .palettes
                .get(slot as usize * anim::PALETTE_JOINTS + anim::AVATAR_SOFT_TISSUE)
                .is_some_and(|m| m[3][3] == aurora_render::AVATAR_SNOW_MARK);
            center = c;
            radius = r + if st_active { aurora_render::SOFT_TISSUE_MARGIN } else { 0.0 };
        }
        let local_center = match (skeleton_anchor, point_anchor) {
            (Some(_), _) => world_model.inverse().transform_point3(center),
            (None, Some(_)) => model.transform_point3(center_local),
            (None, None) => center,
        };
        Placement {
            model,
            center,
            radius,
            bounded: geom_key.keeps_its_shape() && !skinned,
            rigged,
            skeleton_owner,
            anchor: skeleton_anchor.or(point_anchor.map(|a| a.0)),
            local_center,
            posed_rest,
        }
    }

    fn skeleton_anchor(&self, owner_idx: usize) -> Option<AnchorRef> {
        let owner = self.world.objects.get(owner_idx)?;
        let matrix = Scene::anchor_matrix(self.palette_slots, self.palettes.len(), owner, 0)?;
        Some(AnchorRef {
            wearer: owner_idx as u32,
            slot: 0,
            matrix,
        })
    }

    /// The geometry the object's place and the camera ask for at this
    /// moment (what a check of its detail level would want); None when it
    /// cannot be placed.
    pub(super) fn wanted_now(&self, idx: usize, o: &Object) -> Option<Option<GeomKey>> {
        if !self.world.parcel_object_visible(idx) {
            return Some(None);
        }
        let (pos, _, hud) = self.transform(idx)?;
        let metrics = if hud { LodFrame::default() } else { self.lod_frame(idx, o, pos) };
        let lod = super::mesh_inspection::effective_lod(
            self.mesh_lod_overrides,
            self.mesh_lod_resets,
            o,
            hud,
            self.level_for(idx, o, metrics.radius, metrics.level_distance),
        );
        Some(self.variant(idx, o, lod, metrics))
    }

    /// The geometry of the object at level `lod`, of the variant the
    /// settings ask for at this size on screen (`Scene::mesh_variant`).
    fn variant(&self, idx: usize, o: &Object, lod: u8, metrics: LodFrame) -> Option<GeomKey> {
        let lightened =
            super::mesh_inspection::high_lightened(self.mesh_lod_overrides, o, self.lod_lighten, lod, self.band_for(idx, metrics));
        Scene::mesh_variant(self.meshes, self.lod_repair, lightened, Scene::object_geom_key(o, lod))
    }

    /// Whether the full sync takes the drawing of object `idx` away because
    /// objects are not loaded (Advanced › Rendering types).
    fn not_loaded(&self, idx: usize, hud: bool) -> bool {
        !hud && self.hidden_types.unloads_object(self.world, idx)
    }

    /// What this frame's sync does with an object. A transform-only update
    /// is planned here when nothing else changed: same geometry and detail
    /// level, no new faces, materials or skeleton; anything else is left to
    /// the full sync.
    pub(super) fn plan(&self, idx: usize) -> Plan {
        let world = self.world;
        let none = Plan::Full { xf: None, interim: None };
        if !world.parcel_object_visible(idx) {
            return none;
        }
        let Some(o) = world.objects.get(idx) else {
            return none;
        };
        let Some(xf) = self.transform(idx) else {
            return none;
        };
        let Some(g) = self.gpu.get(idx) else {
            return Plan::Full {
                xf: Some(xf),
                interim: None,
            };
        };
        if o.is_avatar() || g.is_avatar {
            // (never put off: no interim placement)
            return Plan::Full {
                xf: Some(xf),
                interim: None,
            };
        }
        let full = || Plan::Full {
            xf: Some(xf),
            interim: self.interim_move(idx, o, g, xf),
        };
        if o.shape_dirty || o.material_dirty || self.surface_hidden.contains(&idx) || self.not_loaded(idx, xf.2) {
            return full();
        }
        if g.sculpt_wait.is_some() || self.mat_changes.stale(&g.material_ids, g.mat_generation, self.mat_gen) {
            return full();
        }
        let (pos, _, hud) = xf;
        let metrics = if hud { LodFrame::default() } else { self.lod_frame(idx, o, pos) };
        let lod = super::mesh_inspection::effective_lod(
            self.mesh_lod_overrides,
            self.mesh_lod_resets,
            o,
            hud,
            self.level_for(idx, o, metrics.radius, metrics.level_distance),
        );
        let Some(key) = self.variant(idx, o, lod, metrics) else {
            return full();
        };
        if g.wanted_geom != Some(key) || g.geom != Some(key) {
            return full();
        }
        // a sculpt keeps its texture held (the full sync acquires it again
        // after its faces were rebuilt)
        if matches!(key, GeomKey::Sculpt { .. }) && o.visual_volume().sculpt.is_some_and(|s| !g.tex_ids.contains(&s.texture)) {
            return full();
        }
        let Some(GeomState::Ready(geom)) = self.geoms.get(&key).map(|e| &e.state) else {
            return full();
        };
        let p = self.placement(idx, o, xf, key, geom);
        if g.rigged != p.rigged
            || g.skeleton_owner != p.skeleton_owner.map(|s| s.0)
            || g.built_faces != geom.faces.iter().filter(|f| f.is_some()).count()
        {
            return full();
        }
        let model = p.model.to_cols_array_2d();
        let changed = g.hud != hud || self.records_differ(g, &model, p.anchor);
        Plan::Move(MoveSync {
            xf,
            model,
            center: p.center,
            radius: p.radius,
            bounded: p.bounded,
            owner_avatar: Scene::wearer_avatar(world, idx).map(|(_, i)| i),
            // reflection probe with the box and mirror flags (LLReflectionProbeParams)
            mirror: o.extra.reflection_probe.is_some_and(|p| p.flags & 0x4 != 0 && p.flags & 0x1 != 0),
            anchor: p.anchor,
            local_center: p.local_center,
            posed_rest: p.posed_rest,
            changed,
            clear_flags: o.render.needs_records,
            lod: Some(metrics),
        })
    }

    /// Some face record of the object holds another model matrix, or is
    /// placed from another anchor.
    fn records_differ(&self, g: &ObjGpu, model: &[[f32; 4]; 4], anchor: Option<AnchorRef>) -> bool {
        let anchor = anchor.map(|a| a.matrix);
        g.faces.iter().any(|f| {
            self.records
                .get(f.record)
                // (a skinned record has its palette there, never an anchor)
                .is_some_and(|r| r.model != *model || r.anchor() != anchor)
        })
    }

    /// Placement of the faces an object already has, for the frames its
    /// full sync waits in the backlog: only when they moved, and when the
    /// geometry they were built on is still placed the same way (a mesh
    /// found rigged since changes space with its new faces only). The
    /// object stays to be synced: no flag is cleared.
    fn interim_move(&self, idx: usize, o: &Object, g: &ObjGpu, xf: Xf) -> Option<MoveSync> {
        if g.faces.is_empty() {
            return None;
        }
        let key = g.geom?;
        let GeomState::Ready(geom) = &self.geoms.get(&key)?.state else {
            return None;
        };
        // Existing rigged faces can only move with the same skeleton.
        // If still anchored, only the identity and the anchor reach the
        // records, even as the pose and its bounds change. If no longer
        // rigged, the placement check below would reject them anyway.
        if g.rigged && !xf.2 && anchors::enabled() {
            let (owner, owner_idx) = Scene::skeleton_owner(self.world, idx)?;
            if g.skeleton_owner != Some(owner) {
                return None;
            }
            if let Some(anchor) = self.skeleton_anchor(owner_idx)
                && self.transform(owner_idx).is_some()
                && !self.records_differ(g, &Mat4::IDENTITY.to_cols_array_2d(), Some(anchor))
            {
                return None;
            }
        }
        let p = self.placement(idx, o, xf, key, geom);
        if g.rigged != p.rigged || g.skeleton_owner != p.skeleton_owner.map(|s| s.0) {
            return None;
        }
        let model = p.model.to_cols_array_2d();
        let changed = self.records_differ(g, &model, p.anchor);
        changed.then(|| MoveSync {
            xf,
            model,
            center: p.center,
            radius: p.radius,
            bounded: p.bounded,
            owner_avatar: Scene::wearer_avatar(self.world, idx).map(|(_, i)| i),
            mirror: g.mirror,
            anchor: p.anchor,
            local_center: p.local_center,
            posed_rest: p.posed_rest,
            changed,
            clear_flags: false,
            lod: None,
        })
    }
}

impl Scene {
    /// The pending request records high slot zero. Use the same margin
    /// as the next sync or it may reject the cache hit as too coarse.
    pub(super) fn first_high_band(&self, frame: LodFrame) -> u8 {
        let pending = self.lod_fade.enabled.then_some(0);
        frame.band(self.lod_factor, self.fov_y, self.worn_near, self.geometry_pressure, pending)
    }

    /// A change of band would otherwise wait its turn in the rotating
    /// checks for GPU-placed attachments. Look up just this skeleton's
    /// rigged parts when the projected size crosses a boundary.
    pub(super) fn check_worn_band(&mut self, owner: usize, distance: f32) {
        let Some(skeleton) = self.skeleton_member_of.get(&owner).and_then(|id| self.skeletons.get_mut(id)) else {
            return;
        };
        if skeleton.members.first() != Some(&owner) {
            return;
        }
        let shown = skeleton.worn_band.filter(|_| self.lod_fade.enabled);
        let band = LodFrame::worn(distance, false).band(self.lod_factor, self.fov_y, self.worn_near, self.geometry_pressure, shown);
        if skeleton.worn_band.replace(band).is_some_and(|last| last != band) {
            for &idx in &skeleton.members {
                // Slots can change hands before the skeleton is refreshed.
                if let Some(part) = self.gpu.get(idx)
                    && part.rigged
                    && !part.hud
                    && part.geom.is_some()
                    && part.owner_avatar == Some(owner)
                {
                    self.sets.outfit_checks.push(idx);
                }
            }
        }
    }

    /// `check_worn_band` of an avatar in view, from the distance that
    /// `lod_frame` picks the levels of its outfit by: its position, not where
    /// an animation draws its body. The second camera counts for what it sees.
    pub(super) fn check_seen_worn_band(&mut self, owner: usize, eye: Vec3, second: Option<&super::SecondView>) {
        let avatar = &self.gpu[owner];
        let distance = super::worn_distance(eye, second, avatar.center, avatar.posed_sphere);
        self.check_worn_band(owner, distance);
    }

    /// Check the camera target before the sync so even the first frame
    /// of a close-up can already use the full mesh. The second camera
    /// counts for what it sees, as in `SyncCtx::lod_frame`.
    pub(super) fn check_focus_band(&mut self, world: &World, eye: Vec3, second: Option<&super::SecondView>, now: Instant) {
        if self.lod_lighten
            && let Some(owner) = self.impostors.focus
            && let Some((pos, _, _)) = Self::object_transform(world, owner, now, 0)
        {
            let posed = self.gpu.get(owner).and_then(|g| g.posed_sphere);
            self.check_worn_band(owner, super::worn_distance(eye, second, pos, posed));
        }
    }

    /// Read-only view of what placing an object needs: shared by the
    /// parallel planning of the frame's objects and the full sync.
    pub(super) fn sync_ctx<'a>(
        &'a self,
        world: &'a World,
        records: &'a RecordStore,
        eye: Vec3,
        second: Option<super::SecondView>,
        now: Instant,
    ) -> SyncCtx<'a> {
        SyncCtx {
            world,
            meshes: &self.meshes,
            geoms: &self.geoms,
            gpu: &self.gpu,
            palette_slots: &self.palette_slots,
            anchors: &self.anchors,
            skin_binds: &self.skin_binds,
            palettes: &self.palettes,
            anim_boxes: &self.anim_boxes,
            records,
            xf: &self.xf_cache,
            now,
            eye,
            second,
            lod_factor: self.lod_factor,
            tree_lod_factor: self.tree_lod_factor,
            fov_y: self.fov_y,
            lod_repair: self.lod_repair,
            lod_lighten: self.lod_lighten,
            worn_near: self.worn_near,
            geometry_pressure: self.geometry_pressure,
            draw_distance: self.draw_distance,
            focused_wearer: self.impostors.focus,
            lod_margin: self.lod_fade.enabled,
            mesh_lod_overrides: &self.mesh_lod_overrides,
            mesh_lod_resets: &self.mesh_lod_resets,
            surface_hidden: &self.surface_hidden,
            hidden_types: self.hidden_types,
            mat_gen: self.materials.generation,
            mat_changes: &self.mat_changes,
        }
    }

    /// The detail levels of the objects within `range` of `eye`, for the
    /// debug overlay.
    pub fn lod_infos(&self, world: &World, records: &RecordStore, eye: Vec3, now: Instant, range: f32) -> Vec<LodInfo> {
        let ctx = self.sync_ctx(world, records, eye, self.last_cull.and_then(|v| v.second), now);
        (0..self.gpu.len())
            .filter(|&idx| self.gpu[idx].center.distance(eye) - self.gpu[idx].radius < range)
            .filter_map(|idx| ctx.lod_info(idx))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::lod_for;
    use aurora_prim::params::{
        LL_PCODE_PATH_CIRCLE, LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, LL_SCULPT_TYPE_MESH,
        LL_SCULPT_TYPE_SPHERE, SculptParams, VolumeParams,
    };

    #[test]
    fn parcel_visibility_crossings_revisit_gpu_placed_attachments_in_both_directions() {
        let (mut world, mut scene, _, _) = crate::scene::picking::tests::scene_with_two_objects();
        let mut settings = crate::settings::Settings::default();
        crate::demo::parcel_visibility::install(&mut world, &mut settings, "always");
        let avatar = world.objects.index_of_uuid(&crate::demo::DEMO_LOUP).unwrap();
        let local_id = world.objects.get(avatar).unwrap().key.local_id;
        for event in crate::demo::own_rigged_events(local_id) {
            world.apply(event);
        }
        let child = world
            .objects
            .children_of(&world.objects.get(avatar).unwrap().key)
            .iter()
            .copied()
            .find(|&idx| world.objects.get(idx).unwrap().key.local_id == crate::demo::OWN_RIGGED)
            .unwrap();
        scene.gpu.resize_with(world.objects.slots.len(), Default::default);
        scene.sets.own_moving.insert(avatar);
        world.update_parcel_visibility(&settings.parcel_visibility, Instant::now());
        for (x, previously_hidden) in [(120.0, false), (140.0, true)] {
            scene.sets.dirty.take();
            world.objects.get_mut_untracked(avatar).unwrap().position = Vec3::new(x, 140.0, 25.0);
            world.objects.get_mut_untracked(child).unwrap().render.needs_records = false;
            scene.gpu[avatar].parcel_hidden = previously_hidden;
            scene.sync_parcel_crossings(&mut world);
            assert!(
                scene.sets.dirty.contains(child),
                "the attachment changes visibility with its wearer"
            );
            assert!(world.objects.get(child).unwrap().render.needs_records);
        }
    }

    /// Advanced › Rendering types › "Load objects" off: an object at rest,
    /// with nothing else changed, is left to the full sync, which takes its
    /// drawing away (it kept a transform-only update, and stayed drawn until
    /// its level of detail changed). What stays with an avatar, the HUDs and
    /// the plants are planned as before, and an object already unloaded comes
    /// back through the full sync.
    #[test]
    fn objects_at_rest_are_synced_in_full_while_objects_are_not_loaded() {
        use crate::scene::render_types::Hidden;
        use aurora_prim::params::{LL_PCODE_LEGACY_GRASS, LL_PCODE_LEGACY_TREE, LL_PCODE_VOLUME};
        use aurora_render::wgpu;

        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = rt.block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, _queue) = rt.block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let records = RecordStore::new(&device);

        let (mut world, mut scene, prim, _) = crate::scene::picking::tests::scene_with_two_objects();
        let region = world.objects.get(prim).unwrap().key.region;
        let wearer = world.objects.index_of_uuid(&crate::demo::DEMO_LOUP).unwrap();
        let wearer = world.objects.get(wearer).unwrap().key.local_id;
        let mut add = |local_id: u32, pcode: u8, point: u8| {
            let mut u = crate::demo::action_avatar(false);
            u.local_id = local_id;
            u.full_id = Uuid::from_u128(local_id as u128);
            u.pcode = pcode;
            u.name_values = String::new();
            u.state = point.rotate_right(4);
            u.parent_id = if point == 0 { 0 } else { wearer };
            world.objects.upsert(region, u)
        };
        // (a body point, then a HUD point)
        let worn = add(9_400, LL_PCODE_VOLUME, 1);
        let hud = add(9_401, LL_PCODE_VOLUME, 31);
        let tree = add(9_402, LL_PCODE_LEGACY_TREE, 0);
        let grass = add(9_403, LL_PCODE_LEGACY_GRASS, 0);
        let all = [prim, worn, hud, tree, grass];

        // everything at rest, its geometry ready and its faces built
        let now = Instant::now();
        let eye = Vec3::new(5.0, 0.0, 50.0);
        let faces = scene.gpu[prim].faces.clone();
        let GeomState::Ready(ready) = &scene.geoms[&scene.gpu[prim].geom.unwrap()].state else {
            panic!("the fixture's geometry is ready");
        };
        let ready = ready.clone();
        scene.gpu.resize_with(world.objects.slots.len(), Default::default);
        for idx in all {
            let o = world.objects.get_mut_untracked(idx).unwrap();
            (o.shape_dirty, o.material_dirty) = (false, false);
            let o = world.objects.get(idx).unwrap();
            let key = scene
                .sync_ctx(&world, &records, eye, None, now)
                .wanted_now(idx, o)
                .unwrap()
                .unwrap();
            let entry = GeomEntry {
                refs: 1,
                zero_since: 0,
                state: GeomState::Ready(ready.clone()),
            };
            scene.geoms.insert(key, entry);
            let g = &mut scene.gpu[idx];
            (g.geom, g.wanted_geom, g.built_faces) = (Some(key), Some(key), 1);
            g.faces = faces.clone();
        }
        let full = |scene: &Scene, idx| matches!(scene.sync_ctx(&world, &records, eye, None, now).plan(idx), Plan::Full { .. });

        assert_eq!(all.map(|idx| full(&scene, idx)), [false; 5], "all at rest");
        scene.hidden_types = Hidden {
            unloaded: true,
            ..Default::default()
        };
        assert_eq!(
            all.map(|idx| full(&scene, idx)),
            [true, false, false, false, false],
            "the object alone: not the worn one, the HUD, the tree nor the grass"
        );
        // (as `stop_drawing` leaves it)
        scene.gpu[prim] = ObjGpu::default();
        scene.hidden_types = Hidden::default();
        assert!(full(&scene, prim), "loaded again");
    }

    fn volume(path: u8, profile: u8, sculpt: Option<u8>) -> VolumeParams {
        let mut v = VolumeParams::default();
        v.path.curve_type = path;
        v.profile.curve_type = profile;
        v.sculpt = sculpt.map(|sculpt_type| SculptParams {
            texture: Uuid::from_u128(7),
            sculpt_type,
        });
        v
    }

    /// LLVolume::generate: 0.5 by default, cylinders without their height,
    /// 0.6 along a circle, and a mesh always 0.5.
    #[test]
    fn the_lod_radius_follows_the_volume_like_firestorm() {
        let bias = |path, profile, sculpt| lod_scale_bias(&volume(path, profile, sculpt));
        assert_eq!(bias(LL_PCODE_PATH_LINE, 0x01, None), Vec3::splat(0.5));
        assert_eq!(bias(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, None), Vec3::new(0.6, 0.6, 0.0));
        assert_eq!(bias(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, None), Vec3::splat(0.6));
        // a sculpt is a sphere under its map: the circle's 0.6, not 0.5
        assert_eq!(
            bias(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, Some(LL_SCULPT_TYPE_SPHERE)),
            Vec3::splat(0.6)
        );
        // a mesh whatever the path it was given
        assert_eq!(
            bias(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, Some(LL_SCULPT_TYPE_MESH)),
            Vec3::splat(0.5)
        );
        assert_eq!(
            bias(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, Some(LL_SCULPT_TYPE_MESH)),
            Vec3::splat(0.5)
        );
        // a 1 m sculpt keeps its finest level to 10 m, as in Firestorm (8.5 m with 0.5)
        let radius = (Vec3::splat(0.6) * Vec3::ONE).length();
        assert_eq!(lod_for(radius, 10.0, 2.0, 60f32.to_radians()), 3);
        assert_eq!(lod_for((Vec3::splat(0.5) * Vec3::ONE).length(), 10.0, 2.0, 60f32.to_radians()), 2);
    }

    #[test]
    fn a_first_cache_read_respects_the_pending_high_levels_margin() {
        let (_, mut scene, _, _) = crate::scene::picking::tests::scene_with_two_objects();
        scene.fov_y = 60_f32.to_radians();
        scene.worn_near = Some(super::super::WORN_NEAR);
        scene.lod_fade.enabled = true;
        assert_eq!(scene.first_high_band(LodFrame::worn(5.1, false)), 1);
        assert_eq!(scene.first_high_band(LodFrame::worn(6.4, true)), 2);
        scene.lod_fade.enabled = false;
        assert_eq!(scene.first_high_band(LodFrame::worn(5.1, false)), 2);
    }

    #[test]
    fn orbiting_a_wearer_keeps_high_detail_and_resumes_lightening_after_zoom() {
        let fov = 60_f32.to_radians();
        for pressure in [1, 2] {
            let at = |distance: f32, focused, fov, near, shown| LodFrame::worn(distance, focused).band(1.125, fov, near, pressure, shown);
            let near = Some(super::super::WORN_NEAR);
            // The same framing before the pick, after the pick and
            // after zooming in and back, without changing the target.
            let initial = at(6.4, false, fov, near, None);
            assert_eq!(initial, 2);
            assert_eq!(at(6.4, true, fov, near, Some(initial)), initial);
            assert_eq!(at(3.8, true, fov, near, Some(initial)), 0);
            assert_eq!(at(6.4, true, fov / 2., near, Some(initial)), 0);
            assert_eq!(at(6.4, true, fov, near, Some(0)), initial);
            assert_eq!(at(6.4, true, fov, Some(8.), Some(initial)), 0);
            assert_eq!(at(5.1, true, fov, near, Some(1)), 1);
            let far = LodFrame::worn(24., true);
            assert_eq!(far.level_distance, 0.);
            assert_eq!(lod_for(far.radius, far.level_distance, 1.125, fov), 3);
            assert_eq!(far.band(1.125, fov, near, pressure, Some(0)), 3);
        }
    }

    #[test]
    fn only_crossing_a_band_rechecks_the_focused_wearers_rigged_parts() {
        let (world, mut scene, a, b) = crate::scene::picking::tests::scene_with_two_objects();
        let now = Instant::now();
        let owner = world.objects.index_of_uuid(&crate::demo::DEMO_LOUP).unwrap();
        let (pos, _, _) = Scene::object_transform(&world, owner, now, 0).unwrap();
        scene.impostors.focus = Some(owner);
        scene.skeleton_of(&world, crate::demo::DEMO_LOUP, owner, now);
        scene.skeletons.get_mut(&crate::demo::DEMO_LOUP).unwrap().members.extend([a, b]);
        scene.lod_lighten = true;
        scene.fov_y = 60_f32.to_radians();
        scene.geometry_pressure = 2;
        for (idx, target) in [(a, owner), (b, owner + 1)] {
            scene.gpu[idx].owner_avatar = Some(target);
            scene.gpu[idx].rigged = true;
            scene.list_index.set(idx, &scene.gpu[idx]);
        }
        let mut check = |distance| {
            scene.check_focus_band(&world, pos + Vec3::X * distance, None, now);
            std::mem::take(&mut scene.sets.outfit_checks)
        };
        assert!(check(6.4).is_empty());
        assert!(check(6.1).is_empty());
        assert_eq!(check(2.0), [a]);
        assert!(check(2.1).is_empty());
        assert_eq!(check(6.4), [a]);
        assert!(check(6.4).is_empty());
    }

    /// #6890: the outfit's band follows the second camera's close-up too,
    /// not the main camera's distance alone.
    #[test]
    fn the_second_camera_counts_for_the_focused_wearers_band() {
        let (world, mut scene, a, _) = crate::scene::picking::tests::scene_with_two_objects();
        let now = Instant::now();
        let owner = world.objects.index_of_uuid(&crate::demo::DEMO_LOUP).unwrap();
        let (pos, _, _) = Scene::object_transform(&world, owner, now, 0).unwrap();
        scene.impostors.focus = Some(owner);
        scene.skeleton_of(&world, crate::demo::DEMO_LOUP, owner, now);
        scene.skeletons.get_mut(&crate::demo::DEMO_LOUP).unwrap().members.push(a);
        scene.lod_lighten = true;
        scene.fov_y = 60_f32.to_radians();
        scene.geometry_pressure = 2;
        scene.gpu[a].owner_avatar = Some(owner);
        scene.gpu[a].rigged = true;
        // the fixture's second camera, moved with its target to the avatar
        let mut second = super::super::tests::far_main_with_close_second().second.unwrap();
        let shift = pos - Vec3::new(0.0, 0.0, 1.6);
        second.eye += shift;
        for p in &mut second.planes {
            p.w -= p.truncate().dot(shift);
        }
        let main = pos + Vec3::X * 40.0;
        scene.check_focus_band(&world, main, None, now);
        assert!(scene.sets.outfit_checks.is_empty());
        // its window opens, then closes: the outfit is checked each time
        scene.check_focus_band(&world, main, Some(&second), now);
        assert_eq!(std::mem::take(&mut scene.sets.outfit_checks), [a]);
        scene.check_focus_band(&world, main, None, now);
        assert_eq!(std::mem::take(&mut scene.sets.outfit_checks), [a]);
    }

    #[test]
    fn an_unfocused_wearer_reuses_its_skeleton_without_revisiting_huds_or_reassigned_slots() {
        let (world, mut scene, a, b) = crate::scene::picking::tests::scene_with_two_objects();
        let id = crate::demo::DEMO_LOUP;
        let owner = world.objects.index_of_uuid(&id).unwrap();
        scene.skeleton_of(&world, id, owner, Instant::now());
        scene.skeletons.get_mut(&id).unwrap().members.extend([a, b, usize::MAX]);
        scene.lod_lighten = true;
        scene.fov_y = 60_f32.to_radians();
        scene.geometry_pressure = 2;
        for i in [a, b] {
            scene.gpu[i].owner_avatar = Some(owner);
            scene.gpu[i].rigged = true;
        }
        scene.gpu[b].hud = true;
        scene.check_worn_band(owner, 6.4);
        // The rest skeleton is refreshed after two to three seconds.
        scene.skeleton_of(&world, id, owner, Instant::now() + std::time::Duration::from_secs(4));
        scene.skeletons.get_mut(&id).unwrap().members.extend([a, b, usize::MAX]);
        assert!(scene.sets.outfit_checks.is_empty());
        scene.check_worn_band(owner, 2.);
        assert_eq!(std::mem::take(&mut scene.sets.outfit_checks), [a]);
        scene.gpu[b].hud = false;
        scene.gpu[b].owner_avatar = Some(owner + 1);
        scene.check_worn_band(owner, 6.4);
        assert_eq!(std::mem::take(&mut scene.sets.outfit_checks), [a]);
        scene.gpu[a].geom = None;
        scene.check_worn_band(owner, 2.);
        assert!(scene.sets.outfit_checks.is_empty());
    }

    #[test]
    fn a_dancers_outfit_is_checked_from_the_distance_that_picks_its_levels() {
        let (world, mut scene, a, _) = crate::scene::picking::tests::scene_with_two_objects();
        let id = crate::demo::DEMO_LOUP;
        let owner = world.objects.index_of_uuid(&id).unwrap();
        scene.skeleton_of(&world, id, owner, Instant::now());
        scene.skeletons.get_mut(&id).unwrap().members.push(a);
        scene.fov_y = 60_f32.to_radians();
        scene.gpu[a].owner_avatar = Some(owner);
        scene.gpu[a].rigged = true;
        // seated 6.4 m from the eye, drawn 2.1 m from it
        scene.gpu[owner].center = Vec3::X * 6.4;
        scene.gpu[owner].posed_sphere = Some((Vec3::X * 2.1, 1.1));
        scene.check_seen_worn_band(owner, Vec3::ZERO, None);
        assert!(scene.sets.outfit_checks.is_empty());
        // (the seat crosses a band, the body stays in the nearest one)
        scene.check_seen_worn_band(owner, Vec3::X * 1.6, None);
        assert_eq!(scene.sets.outfit_checks, [a]);
    }

    #[test]
    fn worn_meshes_rank_as_their_avatar() {
        assert_eq!(rank_radius(0.12, true), AVATAR_LOD_RADIUS);
        assert_eq!(rank_radius(4.0, true), 4.0);
        assert_eq!(rank_radius(0.12, false), 0.12);
    }

    #[test]
    fn only_scenery_outside_both_views_loses_download_rank() {
        let mut view = crate::scene::CullView::new(Mat4::IDENTITY, Vec3::ZERO, 900., std::f32::consts::FRAC_PI_2);
        let outside = Vec3::new(8., 0., 0.);
        let rank = |view: &crate::scene::CullView, pos, r, worn| mesh_rank_pixels(view, pos, r, 3., 12., worn);
        let center = rank(&view, Vec3::ZERO, 1., false);
        assert!(center > 0.);
        assert_eq!(rank(&view, outside, 1., false), center * 0.25);
        assert_eq!(rank(&view, outside, 1., true), center);
        // Keep a mesh at the frustum edge if either bound touches it.
        assert_eq!(rank(&view, Vec3::X * 4., 1., false), center);
        assert_eq!(rank(&view, outside, 7., false), center);
        view = view.with_second(
            Mat4::from_translation(-outside),
            Mat4::IDENTITY,
            outside,
            std::f32::consts::FRAC_PI_2,
            [900, 900],
        );
        assert_eq!(rank(&view, outside, 1., false), center);
    }

    /// LLVOVolume::sculpt: the sphere placeholder only for a missing map,
    /// asked for once, and the sculpt as soon as its map decodes.
    #[test]
    fn a_sculpt_with_a_missing_map_waits_for_its_placeholder() {
        let map = Uuid::from_u128(7);
        let sculpt = GeomKey::Sculpt { hash: 1, lod: 2 };
        let stands_in = |part| GeomKey::SculptPlaceholder { hash: 1, lod: 2, part };
        let placeholder = stands_in(0);
        let mut gpu = vec![ObjGpu {
            wanted_geom: Some(sculpt),
            sculpt_wait: Some(map),
            ..Default::default()
        }];
        let mut geoms = FastMap::default();
        let mut textures = TextureStreamer::new(std::path::PathBuf::new());
        let mat_changes = super::super::mat_changes::MatChanges::default();
        let due = |gpu: &[ObjGpu], geoms: &FastMap<GeomKey, GeomEntry>, textures: &TextureStreamer| {
            let state = FrameState {
                gpu,
                anchors: &Default::default(),
                geoms,
                textures,
                mat_gen: 0,
                mat_changes: &mat_changes,
                still_huds: false,
            };
            state.pending_due(0)
        };
        // still loading: nothing to build, as there (no event for the
        // texture: not parked)
        assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Later);
        // (its rest alone, whatever the card shows of it, or all of it)
        textures.test_used(map, 1, Some(3));
        assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Later);
        assert!(textures.demo_missing(&map));
        assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Due);
        textures.test_missing(map);
        assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Due);
        let entry = |state| GeomEntry {
            state,
            refs: 0,
            zero_since: 0,
        };
        geoms.insert(placeholder, entry(GeomState::Pending));
        assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Later);
        geoms.insert(placeholder, entry(GeomState::Failed));
        assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Later);
        geoms.remove(&placeholder);
        gpu[0].geom = Some(placeholder);
        assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Later);
        // some of it comes once the sphere is shown, then more of it: each time
        // another shape stands in
        for part in 1..=2 {
            textures.test_sculpt_part(map);
            assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Due);
            geoms.insert(stands_in(part), entry(GeomState::Pending));
            assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Later);
            geoms.remove(&stands_in(part));
            gpu[0].geom = Some(stands_in(part));
            assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Later);
        }
        // held no more (its entry left, and another one knows only that the map is
        // missing): the shape made of it stays
        textures.test_missing(map);
        assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Later);
        textures.test_sculpt_part(map);
        assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Due);
        let coarser = sculpt_stand_in(&textures, &map, (1, 1), gpu[0].geom);
        assert_eq!(coarser, Some(GeomKey::SculptPlaceholder { hash: 1, lod: 1, part: 3 }));
        // the map decoded: the sculpt replaces what stands in for it
        textures.test_sculpt_map(map);
        assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Due);
        // being built: parked for it, until it is ready
        geoms.insert(sculpt, entry(GeomState::Pending));
        assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Waits(wait_token(&sculpt)));
        assert_ne!(wait_token(&sculpt), wait_token(&placeholder));
        let built = GpuGeom {
            faces: Vec::new(),
            min: Vec3::ZERO,
            max: Vec3::ZERO,
            joint_bounds: Vec::new(),
            pick_faces: Vec::new(),
        };
        geoms.insert(sculpt, entry(GeomState::Ready(std::sync::Arc::new(built))));
        assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Due);
        gpu[0].geom = Some(sculpt);
        assert_eq!(due(&gpu, &geoms, &textures), PendingGeom::Done);
    }

    /// An object that shows the level as uploaded while its generated one
    /// is made (lod_hold.rs) binds the first as soon as it is built, then
    /// waits for the second.
    #[test]
    fn an_object_waits_for_the_level_as_uploaded_then_for_the_generated_one() {
        let id = Uuid::from_u128(7);
        let (uploaded, generated) = (GeomKey::Mesh { id, lod: 1, alt: 0 }, GeomKey::Mesh { id, lod: 1, alt: 1 });
        let mut gpu = vec![ObjGpu {
            wanted_geom: Some(generated),
            stand_in: Some(uploaded),
            ..Default::default()
        }];
        let mut geoms = FastMap::default();
        let textures = TextureStreamer::new(std::path::PathBuf::new());
        let mat_changes = super::super::mat_changes::MatChanges::default();
        let due = |gpu: &[ObjGpu], geoms: &FastMap<GeomKey, GeomEntry>| {
            let state = FrameState {
                gpu,
                anchors: &Default::default(),
                geoms,
                textures: &textures,
                mat_gen: 0,
                mat_changes: &mat_changes,
                still_huds: false,
            };
            state.pending_due(0)
        };
        let entry = |state| GeomEntry {
            state,
            refs: 0,
            zero_since: 0,
        };
        let built = || {
            GeomState::Ready(std::sync::Arc::new(GpuGeom {
                faces: Vec::new(),
                min: Vec3::ZERO,
                max: Vec3::ZERO,
                joint_bounds: Vec::new(),
                pick_faces: Vec::new(),
            }))
        };
        geoms.insert(generated, entry(GeomState::Pending));
        geoms.insert(uploaded, entry(GeomState::Pending));
        assert_eq!(due(&gpu, &geoms), PendingGeom::Waits(wait_token(&uploaded)));
        assert_eq!(wait_token(&generated), wait_token(&uploaded));
        assert_ne!(wait_token(&generated), wait_token(&GeomKey::Mesh { id, lod: 2, alt: 0 }));
        geoms.insert(generated, entry(built()));
        assert_eq!(due(&gpu, &geoms), PendingGeom::Due);
        geoms.insert(generated, entry(GeomState::Pending));
        geoms.insert(uploaded, entry(built()));
        assert_eq!(due(&gpu, &geoms), PendingGeom::Due);
        gpu[0].geom = Some(uploaded);
        assert_eq!(due(&gpu, &geoms), PendingGeom::Waits(wait_token(&generated)));
        // (a level as uploaded that failed: the generated one is waited for)
        gpu[0].geom = None;
        geoms.insert(uploaded, entry(GeomState::Failed));
        assert_eq!(due(&gpu, &geoms), PendingGeom::Waits(wait_token(&generated)));
        gpu[0].geom = Some(uploaded);
        geoms.insert(generated, entry(built()));
        assert_eq!(due(&gpu, &geoms), PendingGeom::Due);
        gpu[0].geom = Some(generated);
        assert_eq!(due(&gpu, &geoms), PendingGeom::Done);
        gpu[0].geom = None;
        gpu[0].stand_in = None;
        geoms.insert(generated, entry(GeomState::Refused));
        geoms.insert(uploaded, entry(built()));
        assert_eq!(due(&gpu, &geoms), PendingGeom::Due);
        gpu[0].geom = Some(uploaded);
        assert_eq!(due(&gpu, &geoms), PendingGeom::Due);
        gpu[0].stand_in = Some(uploaded);
        assert_eq!(due(&gpu, &geoms), PendingGeom::Waits(wait_token(&generated)));
    }
}
