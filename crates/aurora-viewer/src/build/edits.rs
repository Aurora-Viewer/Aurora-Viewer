// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcommon/indra_constants.h, newview/llfloatercolorpicker.cpp,
//   newview/llfloatercolorpicker.h, newview/llpanelface.cpp,
//   newview/llpanelface.h, newview/llpanelpermissions.cpp,
//   newview/llpanelpermissions.h, newview/llpanelvolume.cpp,
//   newview/llpanelvolume.h, llprimitive/llprimitive.h,
//   newview/llselectmgr.cpp, newview/llselectmgr.h,
//   newview/llviewerobject.cpp, newview/llviewerobject.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Changes to the selected objects, as LLSelectMgr's selection* functions
//! make them (indra/newview/llselectmgr.cpp, llviewerobject.cpp, originally
//! LGPL 2.1): each change is applied to the local copy at once (the scene
//! shows it before the simulator answers) and sent to the simulator.

use super::{BuildTool, family};
use crate::world::World;
use aurora_net::NetCommand;
use aurora_net::RegionHandle;
use aurora_net::build::{BuildCmd, PhysicsParams, perm_field};
use aurora_prim::extra::{self, FlexibleParams, LightImageParams, LightParams, ReflectionProbeParams};
use aurora_prim::params::SculptParams;
use aurora_prim::te::TextureFace;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

/// update_flags bits (llprimitive.h FLAGS_*).
pub const FLAGS_USE_PHYSICS: u32 = 1 << 0;
pub const FLAGS_PHANTOM: u32 = 1 << 10;
pub const FLAGS_INCLUDE_IN_SEARCH: u32 = 1 << 15;
pub const FLAGS_TEMPORARY_ON_REZ: u32 = 1 << 29;
/// CLICK_ACTION_* (indra_constants.h).
pub const CLICK_ACTION_TOUCH: u8 = 0;
pub const CLICK_ACTION_SIT: u8 = 1;
pub const CLICK_ACTION_BUY: u8 = 2;
/// PHYSICS_SHAPE_NONE (LLViewerObject::PHYSICS_SHAPE_*).
pub const PHYSICS_SHAPE_NONE: u8 = 1;

/// The physics shape a prim takes when `asked` is chosen. The simulator
/// refuses None on the root of a linkset, and so on a lone prim: the root
/// keeps its shape. The Legacy Viewer sends it anyway
/// (LLSelectMgr::selectionSetPhysicsType, indra/newview/llselectmgr.cpp) and
/// the shape snaps back when the simulator answers; Aurora keeps it from
/// being sent, which shows the same final state at once.
pub fn physics_shape_for(is_root: bool, current: u8, asked: u8) -> u8 {
    if is_root && asked == PHYSICS_SHAPE_NONE { current } else { asked }
}

/// What a capability request was for (BuildTool::caps).
#[derive(Debug, Clone)]
pub enum CapPurpose {
    /// GetObjectCost for these objects.
    ObjectCost(Vec<Uuid>),
    /// GetObjectPhysicsData of the pathfinding console's shapes, answered
    /// to the app (app/pathfinding_view.rs), never into the build cache.
    PathfindingPhysics,
    /// GetObjectCost owned by Area Search, with a separate bounded cache.
    AreaSearchCost,
    /// ResourceCostSelected for the current selection.
    SelectionCost,
    /// GetObjectPhysicsData for these objects.
    PhysicsData(Vec<Uuid>),
    /// ObjectMedia GET of an object, and the media version it announced then.
    MediaGet(Uuid, u32),
    /// ObjectMedia UPDATE of an object, and the version we gave the change.
    MediaUpdate(Uuid, u32),
    /// ModifyMaterialParams (GLTF materials and overrides).
    GltfMaterials,
    /// RenderMaterials PUT (normal / specular maps) of these faces.
    LegacyMaterials(Vec<(Uuid, u8)>),
    /// CreateTaskInventoryItem for the contents of this object.
    CreateTaskItem(Uuid),
}

/// One extra parameter block, with its new value (`None`: not in use).
#[derive(Debug, Clone, Copy)]
pub enum Extra {
    Flexible(Option<FlexibleParams>),
    Light(Option<LightParams>),
    LightImage(Option<LightImageParams>),
    Sculpt(Option<SculptParams>),
    /// LLExtendedMeshParams flags (animated mesh).
    ExtendedMesh(Option<u32>),
    Probe(Option<ReflectionProbeParams>),
}

/// LLFlexibleObjectData defaults (llprimitive.h).
pub const FLEX_DEFAULT: FlexibleParams = FlexibleParams {
    softness: 2,
    tension: 1.0,
    air_friction: 2.0,
    gravity: 0.3,
    wind_sensitivity: 0.0,
    user_force: glam::Vec3::ZERO,
};
/// LLLightParams defaults: white, intensity 1, radius 10, falloff 0.75.
pub const LIGHT_DEFAULT: LightParams = LightParams {
    color: [1.0, 1.0, 1.0, 1.0],
    radius: 10.0,
    cutoff: 0.0,
    falloff: 0.75,
};
/// LLLightImageParams defaults: (fov π/2, focus 0, ambiance 0).
pub const LIGHT_IMAGE_DEFAULT: LightImageParams = LightImageParams {
    texture: Uuid::nil(),
    params: glam::Vec3::new(std::f32::consts::FRAC_PI_2, 0.0, 0.0),
};
pub const PROBE_DEFAULT: ReflectionProbeParams = ReflectionProbeParams {
    ambiance: 0.0,
    clip_distance: 0.0,
    flags: 0,
};
/// SCULPT_DEFAULT_TEXTURE, sculpt type sphere.
pub const SCULPT_DEFAULT: SculptParams = SculptParams {
    texture: Uuid::from_u128(0xbe293869_d0d9_0a69_5989_ad27f1946fd4),
    sculpt_type: 1,
};

impl BuildTool {
    /// Keep Firestorm's live color preview (LLFloaterColorPicker::selectCurRgb),
    /// but send only the final value of a drag instead of every pointer move.
    pub fn preview_color_edit(&mut self, edit: impl FnOnce(&mut Self)) {
        let start = self.out.len();
        edit(self);
        let updates = self.out.split_off(start);
        // A repeated value may generate no command; retain its pending commit.
        self.color_preview.retain(|old| {
            let replaced = updates.iter().any(|new| color_update_replaces(new, old));
            if replaced && let NetCommand::Build(BuildCmd::Cap { tag, .. }) = old {
                self.caps.remove(tag);
            }
            !replaced
        });
        self.color_preview.extend(updates);
    }

    /// Flush even if the picker disappeared, the selection changed or focus was lost.
    pub fn commit_color_edit(&mut self) {
        self.out.append(&mut self.color_preview);
    }

    /// Discard superseded preview messages before reverting a color dialog.
    pub fn discard_color_edit(&mut self) {
        for command in self.color_preview.drain(..) {
            if let NetCommand::Build(BuildCmd::Cap { tag, .. }) = command {
                self.caps.remove(&tag);
            }
        }
    }

    /// A tag for a capability request.
    pub fn cap(&mut self, handle: RegionHandle, cap: &str, put: bool, body: aurora_llsd::Llsd, purpose: CapPurpose) -> u64 {
        let tag = self.next_tag;
        self.next_tag += 1;
        self.caps.insert(tag, purpose);
        self.send(BuildCmd::Cap {
            handle,
            cap: cap.into(),
            put,
            body,
            tag,
        });
        tag
    }

    // ---- what is selected

    /// Every selected prim (object index), roots first within each unit.
    pub fn sel_prims(&self, world: &World) -> Vec<usize> {
        self.highlighted(world).into_iter().map(|(i, _)| i).collect()
    }

    /// Keep the current selection's TE counts, including selections larger
    /// than the cache of recently edited objects. A mesh can gain a finer
    /// cached LOD without any change to the object's volume parameters.
    pub fn refresh_selection_face_counts(&mut self, world: &World, mut mesh_count: impl FnMut(&Uuid) -> Option<usize>) {
        let selected = self.sel_prims(world);
        for &idx in &selected {
            let Some(o) = world.objects.get(idx) else { continue };
            let volume = o.visual_volume();
            if let Some(mesh) = volume.sculpt.filter(|s| s.is_mesh()) {
                match (mesh_count(&mesh.texture), self.face_counts.get(&o.full_id)) {
                    (Some(count), Some(&old)) if count == old && self.face_count_shapes.get(&o.full_id) == Some(&volume) => {}
                    (Some(count), _) => self.set_face_count(world, idx, count),
                    (None, Some(_)) => self.forget_face_count(&o.full_id),
                    (None, None) => {}
                }
            } else if !self.face_count_known(world, idx) {
                self.set_face_count(world, idx, self.num_faces(world, idx));
            }
        }
        if self.face_counts.len() > selected.len().max(1024) {
            let keep: HashSet<_> = selected
                .into_iter()
                .filter_map(|idx| world.objects.get(idx).map(|o| o.full_id))
                .collect();
            self.face_counts.retain(|id, _| keep.contains(id));
            self.face_count_shapes.retain(|id, _| keep.contains(id));
        }
    }

    /// Number of faces (texture entries) of a prim: those of the local mesh
    /// during a preview, which replaces its volume (VJLocalMeshObject).
    pub fn num_faces(&self, world: &World, idx: usize) -> usize {
        let Some(o) = world.objects.get(idx) else { return 1 };
        let volume = o.visual_volume();
        if let Some(n) = self.face_counts.get(&o.full_id)
            && self.face_count_shapes.get(&o.full_id).is_none_or(|shape| *shape == volume)
        {
            return (*n).clamp(1, aurora_prim::te::MAX_TES);
        }
        if volume.is_mesh() {
            8
        } else if volume.is_sculpt() {
            1
        } else {
            aurora_prim::volume::num_faces(&volume).clamp(1, aurora_prim::te::MAX_TES)
        }
    }

    /// Whether the face count of `idx` is known for its current shape.
    pub fn face_count_known(&self, world: &World, idx: usize) -> bool {
        world.objects.get(idx).is_some_and(|o| {
            self.face_counts.contains_key(&o.full_id) && self.face_count_shapes.get(&o.full_id) == Some(&o.visual_volume())
        })
    }

    /// Keeps `count` as the face count of `idx` for its current shape.
    pub fn set_face_count(&mut self, world: &World, idx: usize, count: usize) {
        let Some(o) = world.objects.get(idx) else { return };
        self.face_counts.insert(o.full_id, count);
        self.face_count_shapes.insert(o.full_id, o.visual_volume());
    }

    /// Forgets the face count of the prim `id`: counted again when needed.
    pub fn forget_face_count(&mut self, id: &uuid::Uuid) {
        self.face_counts.remove(id);
        self.face_count_shapes.remove(id);
    }

    /// Selected faces of a selected prim (all of them outside face mode).
    /// A prim with no entry has all its faces selected; an empty entry keeps
    /// it selected with none of them (the face buttons 0 to 8 on a prim
    /// without that face, as LLSelectNode keeps a node whose TEs are all
    /// unselected).
    pub fn sel_faces(&self, world: &World, idx: usize) -> Vec<u8> {
        let Some(o) = world.objects.get(idx) else {
            return Vec::new();
        };
        match self.faces.get(&o.key) {
            Some(f) => f.clone(),
            None => (0..self.num_faces(world, idx) as u8).collect(),
        }
    }

    /// (prim index, face) of every selected face.
    pub fn sel_te(&self, world: &World) -> Vec<(usize, u8)> {
        let mut out = Vec::new();
        for idx in self.sel_prims(world) {
            for f in self.sel_faces(world, idx) {
                out.push((idx, f));
            }
        }
        out
    }

    /// "Select faces with this texture": every face of the selected
    /// linksets whose `id_of` is `id`, in face selection. Port of
    /// LLPanelFace::onClickBtnSelectSameTexture (indra/newview/llpanelface.cpp,
    /// originally LGPL 2.1). A prim with no such face leaves the selection,
    /// where the Legacy Viewer keeps it selected with no face: here an empty
    /// face list means all faces. Nothing matches: the selection stays as it
    /// is.
    pub fn select_same_faces(
        &mut self,
        world: &World,
        id: uuid::Uuid,
        mut id_of: impl FnMut(&mut Self, &World, usize, u8) -> Option<uuid::Uuid>,
    ) {
        if self.replacement_active() {
            return;
        }
        let mut roots: Vec<usize> = Vec::new();
        for root in self.sel_prims(world).into_iter().map(|i| super::root_of(world, i)) {
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
        let mut found = Vec::new();
        for idx in roots.into_iter().flat_map(|root| family(world, root)) {
            let Some(unit) = Self::unit_of(world, idx, true) else { continue };
            let n = self.num_faces(world, idx) as u8;
            let faces: Vec<u8> = (0..n).filter(|&f| id_of(self, world, idx, f) == Some(id)).collect();
            if !faces.is_empty() {
                found.push((unit, faces));
            }
        }
        if found.is_empty() {
            return;
        }
        self.deselect_all(world);
        self.faces.clear();
        self.selection_linked = true;
        // `add` puts each unit first: reversed, the first linkset's root stays primary
        for (unit, faces) in found.into_iter().rev() {
            self.add(world, unit);
            self.faces.insert(unit, faces);
        }
    }

    /// LLViewerObject::permModify (indra/newview/llviewerobject.cpp): the
    /// simulator's effective right includes granted and group editing rights.
    /// Children inherit their linkset root's right, independently of OwnerID
    /// and the owner's permission mask in ObjectProperties.
    pub fn can_modify(&self, world: &World, idx: usize) -> bool {
        !super::worn_by_other(world, idx)
            && world
                .objects
                .get(super::root_of(world, idx))
                .is_some_and(|root| root.update_flags & crate::ui::context::flags::OBJECT_MODIFY != 0)
    }

    /// LLPanelVolume::getState (indra/newview/llpanelvolume.cpp): the
    /// Animated Mesh flag lives on the root volume of one selected linkset.
    /// A plain prim can be that root. Other Features operate on the selected prim.
    /// ⬜ Not yet: the Legacy Viewer's triangle limit (canBeAnimatedObject) and
    /// worn animesh count (canAttachMoreAnimatedObjects).
    pub fn animated_mesh_root(&self, world: &World) -> Option<(usize, u32, bool)> {
        let roots = self.roots(world);
        let &[root] = roots.as_slice() else { return None };
        let object = world.objects.get(root)?;
        if object.pcode != aurora_prim::params::LL_PCODE_VOLUME {
            return None;
        }
        // Keep the existing restriction on worn roots until their count is checked.
        let editable = object.parent_id == 0 && self.can_modify(world, root) && !super::linking::permanent(world, root);
        Some((root, object.extra.extended_mesh_flags.unwrap_or_default(), editable))
    }

    fn by_region(world: &World, idxs: &[usize]) -> HashMap<RegionHandle, Vec<u32>> {
        let mut m: HashMap<RegionHandle, Vec<u32>> = HashMap::new();
        for &i in idxs {
            if let Some(o) = world.objects.get(i) {
                m.entry(o.key.region).or_default().push(o.key.local_id);
            }
        }
        m
    }

    // ---- texture entries

    /// Change the selected faces of every modifiable selected prim, then
    /// send each changed prim's whole texture entry (LLSelectMgr::
    /// selection*Set* + LLViewerObject::sendTEUpdate).
    pub fn edit_faces(&mut self, world: &mut World, mut f: impl FnMut(&mut TextureFace, usize, u8)) {
        let tes = self.sel_te(world);
        let mut changed: Vec<usize> = Vec::new();
        for (idx, face) in tes {
            if !self.can_modify(world, idx) {
                continue;
            }
            let Some(o) = world.objects.get_mut(idx) else { continue };
            // never invent the faces of an object whose entry is unknown
            let Some(mut te) = o.te.as_deref().cloned() else { continue };
            let Some(tf) = te.faces.get_mut(face as usize) else { continue };
            let before = *tf;
            f(tf, idx, face);
            if *tf != before {
                o.te = Some(Arc::new(te));
                o.material_dirty = true;
                o.render.needs_records = true;
                if !changed.contains(&idx) {
                    changed.push(idx);
                }
            }
        }
        for idx in changed {
            self.send_te(world, idx);
        }
    }

    /// ObjectImage with the prim's whole texture entry.
    pub fn send_te(&mut self, world: &World, idx: usize) {
        let n = self.num_faces(world, idx);
        let Some(o) = world.objects.get(idx) else { return };
        let Some(te) = o.te.as_deref().cloned() else { return };
        self.send(BuildCmd::SetTextures {
            handle: o.key.region,
            local_id: o.key.local_id,
            media_url: o.media_url.clone(),
            texture_entry: aurora_prim::te::pack_texture_entry(&te, n),
        });
    }

    // ---- extra parameters

    /// Set (or turn off) an extra parameter of one prim: local copy, then
    /// ObjectExtraParams (LLViewerObject::setParameterEntry / parameterChanged).
    pub fn set_extra(&mut self, world: &mut World, idx: usize, e: Extra) {
        let Some(o) = world.objects.get_mut(idx) else { return };
        let (ty, in_use, data) = match e {
            Extra::Flexible(v) => {
                let d = v.or(o.extra.flexible).unwrap_or(FLEX_DEFAULT);
                o.extra.flexible = v;
                (extra::PARAMS_FLEXIBLE, v.is_some(), extra::pack_flexible(&d))
            }
            Extra::Light(v) => {
                let d = v.or(o.extra.light).unwrap_or(LIGHT_DEFAULT);
                o.extra.light = v;
                (extra::PARAMS_LIGHT, v.is_some(), extra::pack_light(&d))
            }
            Extra::LightImage(v) => {
                let d = v.or(o.extra.light_image).unwrap_or(LIGHT_IMAGE_DEFAULT);
                o.extra.light_image = v;
                (extra::PARAMS_LIGHT_IMAGE, v.is_some(), extra::pack_light_image(&d))
            }
            Extra::Sculpt(v) => {
                let d = v.or(o.extra.sculpt).unwrap_or(SCULPT_DEFAULT);
                o.extra.sculpt = v;
                o.volume.sculpt = v;
                o.shape_dirty = true;
                (extra::PARAMS_SCULPT, v.is_some(), extra::pack_sculpt(&d))
            }
            Extra::ExtendedMesh(v) => {
                let d = v.or(o.extra.extended_mesh_flags).unwrap_or(0);
                o.extra.extended_mesh_flags = v;
                (extra::PARAMS_EXTENDED_MESH, v.is_some(), extra::pack_extended_mesh(d))
            }
            Extra::Probe(v) => {
                let d = v.or(o.extra.reflection_probe).unwrap_or(PROBE_DEFAULT);
                o.extra.reflection_probe = v;
                (extra::PARAMS_REFLECTION_PROBE, v.is_some(), extra::pack_reflection_probe(&d))
            }
        };
        o.material_dirty = true;
        o.render.needs_records = true;
        let (handle, local_id) = (o.key.region, o.key.local_id);
        self.send(BuildCmd::SetExtraParam {
            handle,
            local_id,
            param_type: ty,
            in_use,
            data,
        });
    }

    // ---- shape, flags, physics, material

    /// ObjectShape for one prim (LLViewerObject::updateVolume + sendShapeUpdate).
    pub fn set_shape(&mut self, world: &mut World, idx: usize, v: aurora_prim::VolumeParams) {
        let Some(o) = world.objects.get_mut(idx) else { return };
        let mut v = v;
        v.constrain();
        v.sculpt = o.volume.sculpt;
        if o.volume != v {
            o.volume = v;
            o.shape_dirty = true;
        }
        let (handle, local_id) = (o.key.region, o.key.local_id);
        self.send(BuildCmd::SetShape {
            handle,
            local_ids: vec![local_id],
            shape: v.to_raw(),
        });
    }

    /// Physical / temporary / phantom of the selected roots you can modify
    /// (selectionUpdatePhysics / Temporary / Phantom + updateFlags).
    pub fn set_flags(&mut self, world: &mut World, physics: Option<bool>, temporary: Option<bool>, phantom: Option<bool>) {
        let set = |f: u32, bit: u32, on: Option<bool>| match on {
            Some(true) => f | bit,
            Some(false) => f & !bit,
            None => f,
        };
        for r in self.roots(world) {
            if !self.can_modify(world, r) {
                continue;
            }
            let Some(o) = world.objects.get_mut(r) else { continue };
            let f = set(
                set(set(o.update_flags, FLAGS_USE_PHYSICS, physics), FLAGS_TEMPORARY_ON_REZ, temporary),
                FLAGS_PHANTOM,
                phantom,
            );
            o.update_flags = f;
            let (handle, local_id) = (o.key.region, o.key.local_id);
            self.send(BuildCmd::SetFlags {
                handle,
                local_id,
                physics: f & FLAGS_USE_PHYSICS != 0,
                temporary: f & FLAGS_TEMPORARY_ON_REZ != 0,
                phantom: f & FLAGS_PHANTOM != 0,
            });
        }
    }

    /// Physics shape type and material values of every selected prim you
    /// can modify (selectionSetPhysicsType etc.: ObjectFlagUpdate with
    /// ExtraPhysics, the flags unchanged). Physical, temporary and phantom
    /// belong to the whole object, and the simulator applies the message's
    /// flags to the whole linkset: they are read from the root, which
    /// `set_flags` keeps up to date. A child's own copy can be stale (the
    /// Legacy Viewer sets the flag on every selected prim), and sending it
    /// turned Physics off for the linkset.
    pub fn set_physics(&mut self, world: &World, change: impl Fn(&mut PhysicsParams)) {
        for idx in self.sel_prims(world) {
            if !self.can_modify(world, idx) {
                continue;
            }
            let Some(o) = world.objects.get(idx) else { continue };
            let is_root = super::root_of(world, idx) == idx;
            let p = self.physics.entry(o.full_id).or_default();
            let shape = p.shape_type;
            change(p);
            p.shape_type = physics_shape_for(is_root, shape, p.shape_type);
            let params = *p;
            let root = if is_root {
                o
            } else {
                world.objects.get(super::root_of(world, idx)).unwrap_or(o)
            };
            let f = root.update_flags;
            self.send(BuildCmd::SetPhysicsParams {
                handle: o.key.region,
                local_id: o.key.local_id,
                physics: f & FLAGS_USE_PHYSICS != 0,
                temporary: f & FLAGS_TEMPORARY_ON_REZ != 0,
                phantom: f & FLAGS_PHANTOM != 0,
                params,
            });
        }
    }

    /// ObjectMaterial (LL_MCODE_*), keeping the upper bits.
    pub fn set_material(&mut self, world: &mut World, code: u8) {
        for idx in self.sel_prims(world) {
            if !self.can_modify(world, idx) {
                continue;
            }
            let Some(o) = world.objects.get_mut(idx) else { continue };
            let m = code | (o.prim_material & !0x0f);
            o.prim_material = m;
            o.material_dirty = true;
            let (handle, local_id) = (o.key.region, o.key.local_id);
            self.send(BuildCmd::SetMaterial {
                handle,
                local_ids: vec![local_id],
                material: m,
            });
        }
    }

    // ---- properties (General tab)

    /// Roots of the selection, or the prims when only children are selected
    /// (LLPanelPermissions: SEND_ONLY_ROOTS falls back to individuals).
    pub(super) fn prop_targets(&self, world: &World) -> Vec<usize> {
        let roots: Vec<usize> = self
            .sel_prims(world)
            .into_iter()
            .filter(|&i| super::root_of(world, i) == i)
            .collect();
        if roots.is_empty() { self.sel_prims(world) } else { roots }
    }

    /// ObjectPermissions on the roots; the masks are updated locally.
    pub fn set_perm(&mut self, world: &World, field: u8, set: bool, mask: u32) {
        let targets = self.prop_targets(world);
        for idx in &targets {
            let Some(o) = world.objects.get(*idx) else { continue };
            if let Some(p) = self.props.get_mut(&o.full_id) {
                let m = match field {
                    perm_field::OWNER => &mut p.owner_mask,
                    perm_field::GROUP => &mut p.group_mask,
                    perm_field::EVERYONE => &mut p.everyone_mask,
                    perm_field::NEXT_OWNER => &mut p.next_owner_mask,
                    _ => &mut p.base_mask,
                };
                if set {
                    *m |= mask;
                } else {
                    *m &= !mask;
                }
            }
        }
        for (handle, local_ids) in Self::by_region(world, &targets) {
            self.send(BuildCmd::SetPermissions {
                handle,
                local_ids,
                field,
                set,
                mask,
            });
        }
    }

    /// ObjectGroup on the roots.
    pub fn set_group(&mut self, world: &World, group_id: Uuid) {
        let targets = self.prop_targets(world);
        for idx in &targets {
            if let Some(p) = world.objects.get(*idx).and_then(|o| self.props.get_mut(&o.full_id)) {
                p.group_id = group_id;
            }
        }
        for (handle, local_ids) in Self::by_region(world, &targets) {
            self.send(BuildCmd::SetGroup {
                handle,
                local_ids,
                group_id,
            });
        }
    }

    /// Deed to the group (LLSelectMgr::sendOwner(null, group, false)).
    pub fn deed(&mut self, world: &World, group_id: Uuid) {
        let targets = self.prop_targets(world);
        for (handle, local_ids) in Self::by_region(world, &targets) {
            self.send(BuildCmd::SetOwner {
                handle,
                local_ids,
                owner_id: Uuid::nil(),
                group_id,
            });
        }
    }

    /// ObjectSaleInfo on the roots (sale type 0 = not for sale).
    pub fn set_sale(&mut self, world: &World, sale_type: u8, price: i32) {
        let price = price.max(0);
        let targets = self.prop_targets(world);
        for idx in &targets {
            if let Some(p) = world.objects.get(*idx).and_then(|o| self.props.get_mut(&o.full_id)) {
                p.sale_type = sale_type;
                p.sale_price = price;
            }
        }
        for (handle, local_ids) in Self::by_region(world, &targets) {
            self.send(BuildCmd::SetSaleInfo {
                handle,
                local_ids,
                sale_type,
                price,
            });
        }
    }

    /// ObjectClickAction on every selected prim (SEND_INDIVIDUALS).
    pub fn set_click_action(&mut self, world: &mut World, action: u8) {
        let prims: Vec<_> = self
            .sel_prims(world)
            .into_iter()
            .filter(|&idx| self.can_modify(world, idx))
            .collect();
        for &i in &prims {
            if let Some(o) = world.objects.get_mut(i) {
                o.set_click_action(action);
            }
        }
        for (handle, local_ids) in Self::by_region(world, &prims) {
            self.send(BuildCmd::SetClickAction { handle, local_ids, action });
        }
    }

    /// FLAGS_INCLUDE_IN_SEARCH on the roots (setIncludeInSearch:
    /// ObjectFlagUpdate, then ObjectIncludeInSearch).
    pub fn set_include_in_search(&mut self, world: &mut World, include: bool) {
        let roots = self.roots(world);
        for &r in &roots {
            let Some(o) = world.objects.get_mut(r) else { continue };
            if include {
                o.update_flags |= FLAGS_INCLUDE_IN_SEARCH;
            } else {
                o.update_flags &= !FLAGS_INCLUDE_IN_SEARCH;
            }
            let f = o.update_flags;
            let (handle, local_id) = (o.key.region, o.key.local_id);
            self.send(BuildCmd::SetFlags {
                handle,
                local_id,
                physics: f & FLAGS_USE_PHYSICS != 0,
                temporary: f & FLAGS_TEMPORARY_ON_REZ != 0,
                phantom: f & FLAGS_PHANTOM != 0,
            });
        }
        for (handle, local_ids) in Self::by_region(world, &roots) {
            self.send(BuildCmd::SetIncludeInSearch {
                handle,
                local_ids,
                include,
            });
        }
    }

    /// Name / description (ObjectName / ObjectDescription).
    /// Port of `LLSelectMgr::selectionSetObjectName` and `selectionSetObjectDescription`
    /// (`indra/newview/llselectmgr.cpp`, originally LGPL 2.1). With Edit Linked
    /// Parts, every selected prim is renamed. Otherwise the property targets,
    /// the roots, are sent per region. Permissions stay on `prop_targets`.
    /// A worn attachment selected alone also queues the same edit for its
    /// inventory item (`worn_item_edits`, sent by the app).
    pub fn set_name(&mut self, world: &World, name: &str, description: bool) {
        let targets = if self.selection_linked {
            self.sel_prims(world)
        } else {
            self.prop_targets(world)
        };
        let mut name_targets = Vec::new();
        let mut description_targets = Vec::new();
        for idx in targets {
            if !self.can_modify(world, idx) {
                continue;
            }
            let Some(o) = world.objects.get(idx) else { continue };
            let before = self
                .props
                .get(&o.full_id)
                .map_or("", |p| if description { p.description.as_str() } else { p.name.as_str() });
            if let Err(reason) = crate::text_validation::require_edit(crate::text_validation::Policy::PrintableNoPipe, before, name) {
                self.status = reason;
                continue;
            }
            if let Some(p) = self.props.get_mut(&o.full_id) {
                if description {
                    p.description = name.to_owned();
                } else {
                    p.name = name.to_owned();
                }
            }
            if description {
                description_targets.push(idx);
            } else {
                name_targets.push(idx);
            }
        }
        if description {
            let ids_by_region = Self::by_region(world, &description_targets);
            for (handle, local_ids) in ids_by_region {
                self.send(BuildCmd::SetDescription {
                    handle,
                    local_ids,
                    description: name.to_owned(),
                });
            }
        }
        if !description {
            let ids_by_region = Self::by_region(world, &name_targets);
            for (handle, local_ids) in ids_by_region {
                self.send(BuildCmd::SetName {
                    handle,
                    local_ids,
                    name: name.to_owned(),
                });
            }
        }
        // LLPanelPermissions::onCommitName and onCommitDesc
        // (indra/newview/llpanelpermissions.cpp, the same in the Second Life
        // viewer, Firestorm and Alchemy): a worn attachment selected alone
        // (one node) also renames or describes its inventory item, or the
        // item keeps its old text once the attachment is taken off (#6072).
        // An empty name leaves the item as it is. The app applies it only to
        // an item the inventory window may rename (`actions::renameable`):
        // stricter than the three viewers, which leave it to the server.
        let renamed = if description { &description_targets } else { &name_targets };
        if let [idx] = self.sel_prims(world)[..]
            && renamed.contains(&idx)
            && (description || !name.is_empty())
            && let Some(item) = world.objects.get(idx).and_then(|o| o.attachment_item_id())
        {
            self.worn_item_edits.push((item, description, name.to_owned()));
        }
    }

    /// The selection's linksets, whole (for "Copy UUID", link
    /// numbers...): every prim of each selected root.
    pub fn linkset_prims(&self, world: &World) -> Vec<usize> {
        let mut out = Vec::new();
        for r in self.roots(world) {
            out.extend(family(world, r));
        }
        out
    }
}

/// Capability batches carry the entire selection for that region; retain all
/// chunks of the latest batch. Texture / light updates replace only their prim.
fn color_update_replaces(new: &NetCommand, old: &NetCommand) -> bool {
    match (new, old) {
        (
            NetCommand::Build(BuildCmd::SetTextures {
                handle: a, local_id: i, ..
            }),
            NetCommand::Build(BuildCmd::SetTextures {
                handle: b, local_id: j, ..
            }),
        ) => a == b && i == j,
        (
            NetCommand::Build(BuildCmd::SetExtraParam {
                handle: a,
                local_id: i,
                param_type: p,
                ..
            }),
            NetCommand::Build(BuildCmd::SetExtraParam {
                handle: b,
                local_id: j,
                param_type: q,
                ..
            }),
        ) => a == b && i == j && p == q,
        (NetCommand::Build(BuildCmd::Cap { handle: a, cap: c, .. }), NetCommand::Build(BuildCmd::Cap { handle: b, cap: d, .. })) => {
            a == b && c == d
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::materials::GltfUpdate;
    use crate::scene::avatar::AvatarLibrary;
    use aurora_assets::material::PbrOverride;
    use aurora_net::build::perm;

    #[test]
    fn a_root_prim_keeps_its_physics_shape_when_none_is_asked() {
        // root (or lone prim): None refused, the other shapes taken
        assert_eq!(physics_shape_for(true, 0, PHYSICS_SHAPE_NONE), 0);
        assert_eq!(physics_shape_for(true, 2, PHYSICS_SHAPE_NONE), 2);
        assert_eq!(physics_shape_for(true, 0, 2), 2);
        assert_eq!(physics_shape_for(true, 2, 0), 0);
        // child prim: every shape, None included
        assert_eq!(physics_shape_for(false, 0, PHYSICS_SHAPE_NONE), PHYSICS_SHAPE_NONE);
        assert_eq!(physics_shape_for(false, PHYSICS_SHAPE_NONE, 2), 2);
    }

    fn color_world() -> (World, BuildTool, Vec<usize>) {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        for event in crate::demo::events() {
            if matches!(event, aurora_net::NetEvent::ObjectUpdates { .. }) {
                world.apply(event);
            }
        }
        let prims: Vec<_> = world
            .objects
            .iter()
            .filter(|(_, o)| matches!(o.key.local_id, 118 | 119))
            .map(|(idx, _)| idx)
            .collect();
        assert_eq!(prims.len(), 2);
        let mut tool = BuildTool::default();
        for &idx in &prims {
            let o = world.objects.get_mut(idx).unwrap();
            o.owner_id = world.agent_id;
            o.update_flags |= crate::ui::context::flags::OBJECT_MODIFY;
            // Edit one face, preserving alpha and the other faces.
            let mut te = o.te.as_deref().unwrap().clone();
            te.faces[0].color[3] = 0.4;
            o.te = Some(Arc::new(te));
            tool.selection.push(o.key);
            tool.faces.insert(o.key, vec![0]);
        }
        (world, tool, prims)
    }

    #[test]
    fn effective_modify_rights_override_ownership_and_cached_properties() {
        use crate::ui::context::flags::OBJECT_MODIFY;
        let (mut world, mut tool, prims) = color_world();
        let idx = prims[0];
        let object = world.objects.get_mut(idx).unwrap();
        object.owner_id = Uuid::from_u128(911);
        let id = object.full_id;
        assert!(tool.can_modify(&world, idx), "granted right works before properties arrive");
        tool.props.insert(
            id,
            aurora_net::build::ObjectProps {
                owner_id: Uuid::from_u128(911),
                owner_mask: perm::MODIFY,
                ..Default::default()
            },
        );
        assert!(tool.can_modify(&world, idx), "properties must not revoke the granted right");
        tool.out.clear();
        tool.edit_faces(&mut world, |face, _, _| face.glow = 0.25);
        assert_eq!(world.objects.get(idx).unwrap().te.as_ref().unwrap().faces[0].glow, 0.25);
        assert!(!tool.out.is_empty());
        world.objects.get_mut(idx).unwrap().update_flags &= !OBJECT_MODIFY;
        assert!(!tool.can_modify(&world, idx));
        let props = tool.props.get_mut(&id).unwrap();
        props.owner_id = world.agent_id;
        assert!(
            !tool.can_modify(&world, idx),
            "ownership does not override a denied effective right"
        );
        let props = tool.props.get_mut(&id).unwrap();
        props.owner_id = Uuid::from_u128(912);
        props.group_id = props.owner_id;
        assert!(!tool.can_modify(&world, idx), "group ownership alone grants no editing right");
        tool.props.remove(&id);
        world.objects.get_mut(idx).unwrap().owner_id = world.agent_id;
        assert!(!tool.can_modify(&world, idx), "missing properties must not bypass denied rights");
        tool.selection = vec![world.objects.get(idx).unwrap().key];
        tool.out.clear();
        tool.set_name(&world, "Denied edit", false);
        tool.set_click_action(&mut world, CLICK_ACTION_SIT);
        assert!(tool.out.is_empty(), "pending General edits must recheck revoked rights");
        assert!(!tool.can_modify(&world, usize::MAX));
    }

    #[test]
    fn a_child_physics_shape_keeps_the_linkset_physical() {
        let (mut world, mut tool, prims) = color_world();
        let (root, child) = (prims[0], prims[1]);
        let parent = world.objects.get(root).unwrap().key.local_id;
        world.objects.get_mut(child).unwrap().parent_id = parent;
        tool.selection = vec![world.objects.get(root).unwrap().key];
        tool.set_flags(&mut world, Some(true), None, Some(true));
        // the child's own copy has not caught up with the root yet
        let child_flags = world.objects.get(child).unwrap().update_flags;
        assert_eq!(child_flags & (FLAGS_USE_PHYSICS | FLAGS_PHANTOM), 0);
        tool.selection = vec![world.objects.get(child).unwrap().key];
        tool.selection_linked = true;
        tool.out.clear();
        tool.set_physics(&world, |x| x.shape_type = PHYSICS_SHAPE_NONE);
        let sent: Vec<_> = tool
            .out
            .iter()
            .filter_map(|c| match c {
                NetCommand::Build(BuildCmd::SetPhysicsParams {
                    physics, phantom, params, ..
                }) => Some((*physics, *phantom, params.shape_type)),
                _ => None,
            })
            .collect();
        assert_eq!(sent, [(true, true, PHYSICS_SHAPE_NONE)], "the root's flags, the child's shape");
    }

    #[test]
    fn child_surface_edits_inherit_the_root_right_and_stop_on_revocation() {
        use crate::ui::context::flags::OBJECT_MODIFY;
        let (mut world, mut tool, prims) = color_world();
        let root = prims[0];
        let child = prims[1];
        let parent = world.objects.get(root).unwrap().key.local_id;
        let object = world.objects.get_mut(child).unwrap();
        object.parent_id = parent;
        object.owner_id = Uuid::from_u128(911);
        object.update_flags = 0;
        assert!(tool.can_modify(&world, child));
        tool.selection = vec![world.objects.get(child).unwrap().key];
        tool.selection_linked = true;
        tool.out.clear();
        tool.edit_faces(&mut world, |face, _, _| face.glow = 0.5);
        assert!(!tool.out.is_empty());
        let before = world.objects.get(child).unwrap().te.clone();
        world.objects.get_mut(root).unwrap().update_flags &= !OBJECT_MODIFY;
        world.objects.get_mut(child).unwrap().update_flags |= OBJECT_MODIFY;
        assert!(!tool.can_modify(&world, child), "a stale child flag cannot override the root");
        tool.out.clear();
        tool.edit_faces(&mut world, |face, _, _| face.glow = 0.75);
        assert_eq!(world.objects.get(child).unwrap().te, before);
        assert!(tool.out.is_empty());
    }

    #[test]
    fn color_drag_previews_locally_and_sends_only_final_colors_per_prim() {
        let (mut world, mut tool, prims) = color_world();
        let other_face = world.objects.get(prims[0]).unwrap().te.as_ref().unwrap().face(1).color;
        for step in 0..200 {
            let rgb = [step as f32 / 200.0, 0.25, 0.75];
            tool.preview_color_edit(|tool| tool.edit_faces(&mut world, |face, _, _| face.color[..3].copy_from_slice(&rgb)));
            assert!(tool.out.is_empty(), "a drag must not send intermediate colors");
            assert_eq!(tool.color_preview.len(), 2);
            for &idx in &prims {
                assert_eq!(
                    world.objects.get(idx).unwrap().te.as_ref().unwrap().face(0).color,
                    [rgb[0], rgb[1], rgb[2], 0.4]
                );
            }
        }
        // No movement on the release frame must not lose the last color.
        tool.preview_color_edit(|tool| tool.edit_faces(&mut world, |face, _, _| face.color[..3].copy_from_slice(&[0.995, 0.25, 0.75])));
        tool.commit_color_edit();
        assert_eq!(tool.out.len(), 2);
        for command in &tool.out {
            let NetCommand::Build(BuildCmd::SetTextures { texture_entry, .. }) = command else {
                panic!("expected ObjectImage")
            };
            let te = aurora_prim::te::parse_texture_entry(texture_entry).unwrap();
            for (actual, expected) in te.face(0).color.into_iter().zip([0.995, 0.25, 0.75, 0.4]) {
                assert!((actual - expected).abs() <= 1.0 / 255.0);
            }
        }
        assert_eq!(world.objects.get(prims[0]).unwrap().te.as_ref().unwrap().face(1).color, other_face);
        tool.commit_color_edit();
        assert_eq!(tool.out.len(), 2, "a commit must be sent only once");
    }

    #[test]
    fn color_drag_keeps_pending_prims_when_only_one_changes_and_close_flushes() {
        let (mut world, mut tool, prims) = color_world();
        tool.send(BuildCmd::Select {
            handle: 1,
            local_ids: vec![42],
        });
        tool.preview_color_edit(|tool| tool.edit_faces(&mut world, |face, _, _| face.color[0] = 0.3));
        tool.preview_color_edit(|tool| {
            tool.edit_faces(&mut world, |face, idx, _| {
                if idx == prims[0] {
                    face.color[0] = 0.7;
                }
            })
        });
        assert_eq!(tool.out.len(), 1, "unrelated commands remain ready to send");
        assert_eq!(tool.color_preview.len(), 2, "the unchanged prim still needs its final update");
        tool.close(&mut world, &mut super::super::BuildSettings::default());
        assert!(tool.color_preview.is_empty());
        assert_eq!(
            tool.out
                .iter()
                .filter(|c| matches!(c, NetCommand::Build(BuildCmd::SetTextures { .. })))
                .count(),
            2
        );
    }

    #[test]
    fn pbr_color_drag_keeps_latest_batches_and_retires_unsent_capability_tags() {
        let (mut world, mut tool, initial_prims) = color_world();
        let handle = world.objects.get(initial_prims[0]).unwrap().key.region;
        let prototype = crate::demo::events()
            .into_iter()
            .find_map(|event| match event {
                aurora_net::NetEvent::ObjectUpdates { objects, .. } => objects.into_iter().find(|o| o.local_id == 118),
                _ => None,
            })
            .unwrap();
        let prims: Vec<_> = (0..64)
            .map(|n| {
                let mut object = prototype.clone();
                object.local_id = 10000 + n;
                object.full_id = Uuid::from_u128(10000 + n as u128);
                object.extra.render_materials = (0..4).map(|face| (face, Uuid::from_u128(9000))).collect();
                world.objects.upsert(handle, object)
            })
            .collect();
        tool.cap(1, "GetObjectCost", false, aurora_llsd::Llsd::Undef, CapPurpose::ObjectCost(vec![]));
        let real_tag = tool.next_tag - 1;
        for step in 0..100 {
            let over = PbrOverride {
                base_color_factor: Some([step as f32 / 100.0, 0.5, 0.25, 0.4]),
                ..Default::default()
            };
            // More than MAX_TASK_UPDATES: the latest color must keep both chunks.
            let updates = (0..256)
                .map(|n| GltfUpdate {
                    object: prims[n / 4],
                    face: (n % 4) as u8,
                    asset: None,
                    over: Some(over.clone()),
                })
                .collect();
            tool.preview_color_edit(|tool| tool.gltf_update(&mut world, updates));
            assert_eq!(tool.out.len(), 1);
            assert_eq!(tool.color_preview.len(), 2);
            assert_eq!(tool.caps.len(), 3, "superseded unsent requests must not accumulate");
            assert!(tool.caps.contains_key(&real_tag));
            assert_eq!(
                BuildTool::gltf_override(&world, prims[0], 0).base_color_factor,
                over.base_color_factor
            );
        }
        tool.commit_color_edit();
        let sizes: Vec<_> = tool
            .out
            .iter()
            .filter_map(|c| match c {
                NetCommand::Build(BuildCmd::Cap {
                    cap,
                    body: aurora_llsd::Llsd::Array(list),
                    ..
                }) if cap == "ModifyMaterialParams" => Some(list.len()),
                _ => None,
            })
            .collect();
        assert_eq!(sizes, [255, 1]);
    }

    #[test]
    fn light_color_drag_previews_locally_and_sends_final_extra_params_once() {
        let (mut world, mut tool, prims) = color_world();
        for step in 0..100 {
            let light = LightParams {
                color: [step as f32 / 100.0, 0.2, 0.3, 0.4],
                ..LIGHT_DEFAULT
            };
            tool.preview_color_edit(|tool| tool.set_extra(&mut world, prims[0], Extra::Light(Some(light))));
            assert!(tool.out.is_empty());
            assert_eq!(world.objects.get(prims[0]).unwrap().extra.light.unwrap().color, light.color);
        }
        tool.commit_color_edit();
        assert_eq!(tool.out.len(), 1);
        assert!(
            matches!(&tool.out[0], NetCommand::Build(BuildCmd::SetExtraParam { param_type: extra::PARAMS_LIGHT, data, .. }) if data == &extra::pack_light(&world.objects.get(prims[0]).unwrap().extra.light.unwrap()))
        );
    }

    #[test]
    fn defaults_pack() {
        assert_eq!(extra::pack_flexible(&FLEX_DEFAULT).len(), 16);
        assert_eq!(extra::pack_light(&LIGHT_DEFAULT).len(), 16);
        assert_eq!(extra::pack_light_image(&LIGHT_IMAGE_DEFAULT).len(), 28);
        assert_eq!(extra::pack_reflection_probe(&PROBE_DEFAULT).len(), 9);
        assert_eq!(extra::pack_sculpt(&SCULPT_DEFAULT).len(), 17);
    }
}
