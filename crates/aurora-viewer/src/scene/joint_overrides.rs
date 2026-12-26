// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llappearance/llavatarappearance.cpp, llappearance/llavatarappearance.h,
//   llcharacter/lljoint.cpp, llcharacter/lljoint.h, llmath/xform.h,
//   newview/llcontrolavatar.cpp, newview/llcontrolavatar.h,
//   newview/llviewerjointattachment.cpp, newview/llviewerjointattachment.h,
//   newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2010-2017, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Mesh joint overrides, following LLVOAvatar::addAttachmentOverridesForObject
//! (indra/newview/llvoavatar.cpp), LLVector3OverrideMap (lljoint.cpp) and
//! LLAvatarAppearance::hasPelvisFixup (llavatarappearance.cpp), originally LGPL 2.1.

use super::anim::Rig;
use aurora_assets::SkinInfo;
use glam::Vec3;
use uuid::Uuid;

pub(crate) struct JointOverrides {
    positions: Vec<Option<(Uuid, Vec3)>>,
    // Scale overrides are independent: a losing position override can still
    // lock the scale. Every such override requests the skeleton's default.
    lock_scale: Vec<bool>,
    pelvis_fixup: Option<(Uuid, f32)>,
}

/// What remains after all mesh priorities have been resolved. A change
/// to the wearer's proportions cannot affect these XML-relative winners.
#[derive(Default)]
pub(super) struct Resolved {
    joints: Vec<Adjustment>,
    pub pelvis_fixup: f32,
}

struct Adjustment {
    joint: u16,
    position: Vec3,
    lock_scale: bool,
}

impl Adjustment {
    fn apply(&self, rig: &Rig, positions: &mut [Vec3], scales: &mut [Vec3]) {
        let joint = usize::from(self.joint);
        positions[joint] = self.position;
        if self.lock_scale {
            scales[joint] = rig.scale[joint];
        }
    }
}

impl Resolved {
    pub fn update(&mut self, rig: &Rig, overrides: &JointOverrides) {
        self.joints.clear();
        self.joints.extend(overrides.adjustments(rig));
        self.pelvis_fixup = overrides.pelvis_fixup();
    }

    pub fn apply(&self, rig: &Rig, positions: &mut [Vec3], scales: &mut [Vec3]) {
        for change in &self.joints {
            change.apply(rig, positions, scales);
        }
    }
}

impl JointOverrides {
    pub fn new(rig: &Rig) -> Self {
        Self {
            positions: vec![None; rig.len()],
            lock_scale: vec![false; rig.len()],
            pelvis_fixup: None,
        }
    }

    pub fn add(&mut self, rig: &Rig, mesh: Uuid, skin: &SkinInfo) {
        if mesh.is_nil() || skin.alt_inverse_bind.is_empty() || skin.alt_inverse_bind.len() != skin.joint_names.len() {
            return;
        }
        for (name, matrix) in skin.joint_names.iter().zip(&skin.alt_inverse_bind) {
            let Some(&joint) = rig.names.get(name) else { continue };
            let position = matrix.w_axis.truncate();
            // LLJoint::aboveJointPosThreshold: strictly more than 0.1 mm
            // from the XML default, including mPelvis (not the shaped rest).
            const THRESHOLD: f32 = 0.0001;
            if !position.is_finite() || (position - rig.local_pos[joint]).length_squared() <= THRESHOLD * THRESHOLD {
                continue;
            }
            let active = &mut self.positions[joint];
            if active.is_none_or(|(id, _)| mesh >= id) {
                *active = Some((mesh, position));
            }
            self.lock_scale[joint] |= skin.lock_scale_if_joint_position;
        }
        if skin.pelvis_offset.is_finite() && skin.pelvis_offset != 0.0 && self.pelvis_fixup.is_none_or(|(id, _)| mesh >= id) {
            self.pelvis_fixup = Some((mesh, skin.pelvis_offset));
        }
    }

    fn adjustments(&self, rig: &Rig) -> impl Iterator<Item = Adjustment> {
        self.positions.iter().enumerate().filter_map(|(joint, active)| {
            // A scale lock always has a position, possibly from another mesh.
            let (_, position) = (*active)?;
            Some(Adjustment {
                joint: u16::try_from(joint).expect("rig fits the joint palette"),
                // Legacy's pelvis is relative to mRoot, initially zero.
                // Our matrices use feet-origin skeleton space instead.
                position: position + if joint == rig.pelvis { rig.local_pos[joint] } else { Vec3::ZERO },
                lock_scale: self.lock_scale[joint],
            })
        })
    }

    pub fn apply(&self, rig: &Rig, positions: &mut [Vec3], scales: &mut [Vec3]) {
        for change in self.adjustments(rig) {
            change.apply(rig, positions, scales);
        }
    }

    pub fn pelvis_fixup(&self) -> f32 {
        self.pelvis_fixup.map_or(0.0, |(_, offset)| offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Scene, anchors, anim, avatar::AvatarLibrary, shape};
    use crate::world::World;
    use aurora_net::NetEvent;
    use glam::{Mat4, Quat};
    use std::{sync::Arc, time::Instant};

    fn skin(joints: &[(&str, Vec3)], lock: bool, pelvis_offset: f32) -> SkinInfo {
        SkinInfo {
            joint_names: joints.iter().map(|(name, _)| (*name).into()).collect(),
            inverse_bind: vec![Mat4::IDENTITY; joints.len()],
            alt_inverse_bind: joints.iter().map(|(_, pos)| Mat4::from_translation(*pos)).collect(),
            lock_scale_if_joint_position: lock,
            pelvis_offset,
            ..Default::default()
        }
    }

    fn fixture() -> (Scene, World, usize) {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        for event in crate::demo::events().into_iter().chain(crate::demo::worn::events()) {
            world.apply(event);
        }
        let wearer = world.objects.index_of_uuid(&crate::demo::DEMO_AGENT).expect("wearer");
        let scene = Scene::new(std::path::PathBuf::new(), lib);
        (scene, world, wearer)
    }

    fn mesh(world: &mut World, local: u32, asset: u128) -> usize {
        let mut object = crate::demo::worn::root();
        object.local_id = local;
        object.full_id = Uuid::from_u128(u128::from(local));
        let sculpt = aurora_prim::params::SculptParams {
            texture: Uuid::from_u128(asset),
            sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
        };
        object.volume.sculpt = Some(sculpt);
        object.extra.sculpt = Some(sculpt);
        let id = object.full_id;
        world.apply(NetEvent::ObjectUpdates {
            handle: world
                .objects
                .get(world.objects.index_of_uuid(&crate::demo::DEMO_AGENT).expect("wearer"))
                .expect("avatar")
                .key
                .region,
            objects: vec![object],
        });
        world.objects.index_of_uuid(&id).expect("mesh object")
    }

    #[test]
    fn attachment_parity_mesh_uuid_priority_and_scale_locks_are_independent() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hip = rig.names["mHipLeft"];
        let low = skin(&[("mHipLeft", Vec3::new(0.1, 0.12, -0.1))], true, 0.25);
        let high = skin(&[("mHipLeft", Vec3::new(-0.2, 0.15, -0.2))], false, -0.125);
        for reverse in [false, true] {
            let mut overrides = JointOverrides::new(rig);
            let mut meshes = [(Uuid::from_u128(1), &low), (Uuid::from_u128(2), &high)];
            if reverse {
                meshes.reverse();
            }
            for (id, skin) in meshes {
                overrides.add(rig, id, skin);
            }
            let mut pos = rig.local_pos.clone();
            let mut scale = vec![Vec3::splat(1.7); rig.len()];
            overrides.apply(rig, &mut pos, &mut scale);
            assert_eq!(pos[hip], Vec3::new(-0.2, 0.15, -0.2));
            assert_eq!(scale[hip], rig.scale[hip], "the losing mesh still locks scale");
            assert_eq!(overrides.pelvis_fixup(), -0.125);
        }
    }

    #[test]
    fn attachment_parity_threshold_invalid_skins_and_zero_fixups_do_not_override() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hip = rig.names["mHipLeft"];
        let mut overrides = JointOverrides::new(rig);
        let valid = skin(&[("mHipLeft", rig.local_pos[hip] + Vec3::X * 0.0002)], false, 0.15);
        overrides.add(rig, Uuid::from_u128(1), &valid);
        let tiny = skin(&[("mHipLeft", rig.local_pos[hip] + Vec3::X * 0.00005)], true, 0.0);
        overrides.add(rig, Uuid::from_u128(4), &tiny);
        let nan = skin(&[("mHipLeft", Vec3::splat(f32::NAN))], true, f32::NAN);
        overrides.add(rig, Uuid::from_u128(5), &nan);
        let mut invalid = valid.clone();
        invalid.joint_names.push("mHipRight".into());
        overrides.add(rig, Uuid::from_u128(6), &invalid);
        overrides.add(rig, Uuid::nil(), &valid);
        let mut positions = rig.local_pos.clone();
        let mut scales = vec![Vec3::splat(1.4); rig.len()];
        overrides.apply(rig, &mut positions, &mut scales);
        assert_eq!(positions[hip], rig.local_pos[hip] + Vec3::X * 0.0002);
        assert_eq!(scales[hip], Vec3::splat(1.4));
        assert_eq!(overrides.pelvis_fixup(), 0.15);
    }

    #[test]
    fn attachment_parity_late_assets_detach_and_animated_objects_rebuild_the_right_skeleton() {
        let (mut scene, mut world, wearer) = fixture();
        let owner = crate::demo::DEMO_AGENT;
        let hip = world.avatar_lib.rig.names["mHipLeft"];
        mesh(&mut world, 9400, 10);
        let b = mesh(&mut world, 9401, 20);
        let now = Instant::now();
        let (initial, _) = scene.skeleton_of(&world, owner, wearer, now);
        let first = Vec3::new(0.1, 0.12, -0.1);
        scene
            .meshes
            .insert_demo_skin(Uuid::from_u128(10), skin(&[("mHipLeft", first)], true, 0.0));
        let (loaded, _) = scene.skeleton_of(&world, owner, wearer, now);
        assert!(!Arc::ptr_eq(&initial, &loaded));
        assert_eq!(loaded.local_pos[hip], first);
        let second = Vec3::new(-0.3, 0.2, 0.05);
        scene
            .meshes
            .insert_demo_skin(Uuid::from_u128(20), skin(&[("mHipLeft", second)], false, 0.0));
        let (conflict, _) = scene.skeleton_of(&world, owner, wearer, now);
        assert_eq!(conflict.local_pos[hip], second);
        world.objects.get_mut(b).expect("mesh").extra.extended_mesh_flags = Some(1);
        let (isolated, _) = scene.skeleton_of(&world, owner, wearer, now);
        assert_eq!(isolated.local_pos[hip], first);
        let (control, _) = scene.skeleton_of(&world, Uuid::from_u128(9401), b, now);
        assert_eq!(control.local_pos[hip], second);
        // A simulator removal drops the root; its source mesh stays cached.
        world.apply(NetEvent::ObjectsKilled {
            handle: world.objects.get(wearer).expect("wearer").key.region,
            local_ids: vec![9400],
        });
        let (removed, _) = scene.skeleton_of(&world, owner, wearer, now);
        assert_eq!(removed.local_pos, initial.local_pos);
    }

    #[test]
    fn shape_edits_reuse_only_current_mesh_adjustments() {
        let (mut scene, mut world, wearer) = fixture();
        let owner = crate::demo::DEMO_AGENT;
        world.agent_id = owner;
        let hip = world.avatar_lib.rig.names["mHipLeft"];
        let first = Vec3::new(0.1, 0.12, -0.1);
        let second = Vec3::new(-0.2, 0.15, -0.2);
        for (i, position, lock) in [(10, first, true), (20, second, false)] {
            mesh(&mut world, 9400 + i as u32, i);
            scene
                .meshes
                .insert_demo_skin(Uuid::from_u128(i), skin(&[("mHipLeft", position)], lock, 0.125));
        }
        let start = Instant::now();
        scene.mark_changed_skeletons(&world);
        let (base, _) = scene.skeleton_of(&world, owner, wearer, start);
        assert_eq!(base.local_pos[hip], second);
        for i in [1, 2, 3, 4] {
            let now = start + std::time::Duration::from_secs(i);
            world.preview_shape(Some(world.avatar_lib.shape_params.values_with(&[(33, 1.0 / i as f32)])));
            let (changed, dz) = scene.skeleton_of(&world, owner, wearer, now);
            assert!(!Arc::ptr_eq(&changed, &base));
            let cached = &scene.skeletons[&owner];
            assert_eq!(changed.local_pos[hip], second);
            assert_eq!(changed.scale[hip], world.avatar_lib.rig.scale[hip]);
            assert_eq!(cached.overrides.pelvis_fixup, 0.125);
            // The verification deadline is independent of every shape edit.
            if i == 1 {
                assert_eq!(cached.at, start);
            } else if i == 4 {
                assert!(cached.at > start);
                scene.reset_skeleton(owner, false);
                let (fresh, fresh_dz) = scene.skeleton_of(&world, owner, wearer, now);
                assert_eq!(fresh.local_pos, changed.local_pos);
                assert_eq!(fresh.scale, changed.scale);
                assert_eq!(fresh_dz.to_bits(), dz.to_bits());
            }
        }
        scene.meshes.remove_local(&Uuid::from_u128(20));
        scene.mark_changed_skeletons(&world);
        let (remaining, _) = scene.skeleton_of(&world, owner, wearer, start + std::time::Duration::from_secs(5));
        assert_eq!(remaining.local_pos[hip], first);
    }

    #[test]
    fn a_replaced_skin_can_reuse_its_address_during_a_pending_check() {
        let (mut scene, mut world, wearer) = fixture();
        let owner = crate::demo::DEMO_AGENT;
        let hip = world.avatar_lib.rig.names["mHipLeft"];
        let id = Uuid::from_u128(10);
        let attachment = mesh(&mut world, 9400, 10);
        let first = Vec3::new(0.1, 0.12, -0.1);
        scene.meshes.insert_demo_skin(id, skin(&[("mHipLeft", first)], true, 0.0));
        scene.mark_changed_skeletons(&world);
        let now = Instant::now();
        let (base, _) = scene.skeleton_of(&world, owner, wearer, now);
        assert_eq!(base.local_pos[hip], first);
        world.objects.take_touched(&mut Vec::new());
        world.objects.touch(attachment);
        scene.mark_changed_skeletons(&world);
        assert!(scene.skeletons[&owner].recheck);
        world.objects.take_touched(&mut Vec::new());
        // Keep this allocation to make address reuse deterministic.
        let mut data = scene.meshes.meta(&id).unwrap().skin.unwrap();
        scene.meshes.remove_local(&id);
        let second = Vec3::new(-0.3, 0.2, 0.05);
        *Arc::get_mut(&mut data).unwrap() = skin(&[("mHipLeft", second)], false, 0.0);
        let header = aurora_assets::MeshHeader {
            header_size: 0,
            lods: [None; 4],
            skin: None,
            physics_convex: None,
            physics_mesh: None,
            version: 1,
            creator: Uuid::nil(),
        };
        scene.meshes.insert_local(id, Arc::default(), header, Some(data));
        scene.mark_changed_skeletons(&world);
        scene.mark_changed_skeletons(&world);
        let (after, _) = scene.skeleton_of(&world, owner, wearer, now);
        assert_eq!(after.local_pos[hip], second);
    }

    #[test]
    fn a_repeated_asset_holds_its_joint_until_the_last_copy_leaves() {
        let (mut scene, mut world, wearer) = fixture();
        let owner = crate::demo::DEMO_AGENT;
        let hip = world.avatar_lib.rig.names["mHipLeft"];
        let (rest, _) = scene.skeleton_of(&world, owner, wearer, Instant::now());
        mesh(&mut world, 9400, 10);
        mesh(&mut world, 9401, 10);
        let offset = Vec3::new(0.1, 0.12, -0.1);
        scene
            .meshes
            .insert_demo_skin(Uuid::from_u128(10), skin(&[("mHipLeft", offset)], true, 0.0));
        let handle = world.objects.get(wearer).unwrap().key.region;
        for local in [9400, 9401] {
            let (base, _) = scene.skeleton_of(&world, owner, wearer, Instant::now());
            assert_eq!(base.local_pos[hip], offset);
            world.apply(NetEvent::ObjectsKilled {
                handle,
                local_ids: vec![local],
            });
        }
        let (removed, _) = scene.skeleton_of(&world, owner, wearer, Instant::now());
        assert_eq!(removed.local_pos, rest.local_pos);
        assert_eq!(removed.scale, rest.scale);
    }

    #[test]
    fn attachment_parity_pelvis_translation_and_fixup_follow_standing_and_seated_roots() {
        let (mut scene, mut world, wearer) = fixture();
        let owner = crate::demo::DEMO_AGENT;
        let rig = world.avatar_lib.rig.clone();
        mesh(&mut world, 9400, 10);
        let offset = Vec3::new(0.23, -0.17, 0.11);
        scene
            .meshes
            .insert_demo_skin(Uuid::from_u128(10), skin(&[("mPelvis", offset)], true, 0.27));
        let now = Instant::now();
        let (base, dz) = scene.skeleton_of(&world, owner, wearer, now);
        assert_eq!(base.local_pos[rig.pelvis], rig.local_pos[rig.pelvis] + offset);
        let (foot, height) = shape::body_size(&rig, &base.local_pos, &base.scale);
        let hover = world.avatar_lib.shape_params.shape(&[], &rig).hover;
        assert!((dz - (hover + 0.27 - 0.5 * height + foot)).abs() < 1e-6);
        world.objects.get_mut(wearer).expect("avatar").parent_id = crate::demo::worn::ROOT;
        let (seated, dz) = scene.skeleton_of(&world, owner, wearer, now);
        assert_eq!(seated.local_pos[rig.pelvis], base.local_pos[rig.pelvis]);
        assert_eq!(dz, 0.0, "a seated root has no standing/fixup height correction");
    }

    /// The pelvis-to-foot `@adjustheight` subtracts keeps a worn mesh's
    /// leg-joint overrides, like the joints `LLAvatarAppearance::computeBodySize`
    /// reads (Firestorm): a foot joint moved 1 cm down the leg lengthens it by
    /// that much (times the ankle scale), where the shape-only value does not
    /// move. Before a skeleton is built there is no measurement (the caller
    /// falls back to the shape value).
    #[test]
    fn pelvis_to_foot_takes_a_worn_mesh_leg_joint_override() {
        let (mut scene, mut world, wearer) = fixture();
        let owner = crate::demo::DEMO_AGENT;
        let rig = world.avatar_lib.rig.clone();
        let foot = rig.names["mFootLeft"];
        let ankle = rig.names["mAnkleLeft"];
        assert!(scene.pelvis_to_foot(&owner).is_none(), "no skeleton, no measurement");
        let values = world.visual_params(&owner).unwrap_or(&[]).to_vec();
        let shape = world.avatar_lib.shape_params.shape(&values, &rig);
        let (shape_only, _) = shape::body_size(&rig, &shape.local_pos, &shape.scale);
        mesh(&mut world, 9400, 10);
        let moved = rig.local_pos[foot] + Vec3::new(0.0, 0.0, -0.01);
        scene
            .meshes
            .insert_demo_skin(Uuid::from_u128(10), skin(&[("mFootLeft", moved)], false, 0.0));
        let now = Instant::now();
        let (base, _) = scene.skeleton_of(&world, owner, wearer, now);
        assert_eq!(base.local_pos[foot], moved);
        let (measured, _) = shape::body_size(&rig, &base.local_pos, &base.scale);
        let got = scene.pelvis_to_foot(&owner).expect("the built skeleton measures");
        assert!((got - measured).abs() < 1e-6, "{got} vs {measured}");
        assert!(
            (got - shape_only - 0.01 * shape.scale[ankle].z).abs() < 1e-6,
            "{got} vs shape-only {shape_only}"
        );
    }

    #[test]
    fn attachment_parity_bone_scale_changes_the_point_offset_without_resizing_geometry() {
        let library = AvatarLibrary::load();
        let mut point = library.attach_points[&22];
        let position = Vec3::new(0.3, -0.1, 0.7);
        let rotation = Quat::from_euler(glam::EulerRot::XYZ, 0.2, -0.3, 0.4);
        let scale = Vec3::new(2.0, 0.4, 1.3);
        point.rest_joint = Mat4::from_scale_rotation_translation(scale, rotation, position);
        point.local_position = Vec3::new(0.11, -0.07, 0.13);
        point.rotation = Quat::from_rotation_y(0.8);
        let (actual_position, actual_rotation) = point.frame(None);
        assert!(actual_position.abs_diff_eq(position + rotation * (scale * point.local_position), 1e-6));
        let actual = Mat4::from_rotation_translation(actual_rotation, actual_position);
        let expected = Mat4::from_rotation_translation(rotation * point.rotation, position + rotation * (scale * point.local_position));
        assert!(actual.abs_diff_eq(expected, 1e-6));
        assert!((actual.x_axis.truncate().length() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn attachment_parity_only_ground_animesh_gets_its_own_world_vertical_pelvis_fixup() {
        let (mut scene, mut world, _) = fixture();
        let index = mesh(&mut world, 9400, 10);
        let rig = world.avatar_lib.rig.clone();
        scene.meshes.insert_demo_skin(
            Uuid::from_u128(10),
            skin(&[("mHipLeft", rig.local_pos[rig.names["mHipLeft"]])], false, 0.3),
        );
        world.objects.get_mut(index).expect("animesh").extra.extended_mesh_flags = Some(1);
        world.avatar_shape_dz.insert(Uuid::from_u128(9400), 0.3);
        let position = Vec3::new(1.0, 2.0, 3.0);
        let rotation = Quat::from_rotation_x(0.6);
        let worn = anchors::skeleton_model(&world, &scene.meshes, index, position, rotation, 1.0);
        let expected = Mat4::from_rotation_translation(rotation, position) * Mat4::from_translation(-world.avatar_lib.pelvis);
        assert!(worn.abs_diff_eq(expected, 1e-6));
        world.objects.get_mut(index).expect("animesh").parent_id = 0;
        let ground = anchors::skeleton_model(&world, &scene.meshes, index, position, rotation, 1.0);
        let expected = Mat4::from_translation(Vec3::Z * 0.3) * expected;
        assert!(ground.abs_diff_eq(expected, 1e-6));
    }

    /// #2329: a ground animesh whose mesh was exported with a quarter turn in
    /// its bind shape turns by the inverse of that turn, as
    /// LLControlAvatar::matchVolumeTransform does (`bind_rot * obj_rot`,
    /// bind_rot from getUnscaledQuaternion); the turn itself left it a half
    /// turn off: upside down, or facing the other way.
    #[test]
    fn a_ground_animesh_turns_by_the_inverse_of_its_bind_rotation() {
        let (mut scene, mut world, _) = fixture();
        let index = mesh(&mut world, 9401, 11);
        world.objects.get_mut(index).expect("animesh").extra.extended_mesh_flags = Some(1);
        world.objects.get_mut(index).expect("animesh").parent_id = 0;
        let position = Vec3::new(1.0, 2.0, 3.0);
        let rotation = Quat::from_rotation_z(0.4);
        let pelvis = Mat4::from_translation(-world.avatar_lib.pelvis);
        for bind_turn in [
            Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
            Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            Quat::from_euler(glam::EulerRot::XYZ, 0.3, -1.1, 0.7),
        ] {
            let mut skin = skin(&[("mHipLeft", Vec3::ZERO)], false, 0.0);
            // a scaled and moved bind shape: only its rotation counts
            skin.bind_shape = Mat4::from_scale_rotation_translation(Vec3::new(2.0, 0.5, 3.0), bind_turn, Vec3::new(0.1, 0.2, 0.3));
            scene.meshes.insert_demo_skin(Uuid::from_u128(11), skin);
            let model = anchors::skeleton_model(&world, &scene.meshes, index, position, rotation, 1.0);
            let expected = Mat4::from_rotation_translation(rotation * bind_turn.inverse(), position) * pelvis;
            assert!(model.abs_diff_eq(expected, 1e-5), "{bind_turn:?}");
        }
        // no bind rotation: the prim's rotation alone, as before
        scene
            .meshes
            .insert_demo_skin(Uuid::from_u128(11), skin(&[("mHipLeft", Vec3::ZERO)], false, 0.0));
        let model = anchors::skeleton_model(&world, &scene.meshes, index, position, rotation, 1.0);
        assert!(model.abs_diff_eq(Mat4::from_rotation_translation(rotation, position) * pelvis, 1e-6));
    }

    // Independent LLXformMatrix oracle: compose positions with the parent's
    // own scale and rotation; never inherit that scale in the child's matrix.
    fn legacy_joints(rig: &Rig, base: &anim::SkeletonBase, rotations: &[Quat]) -> Vec<(Vec3, Quat)> {
        let mut joints = vec![(Vec3::ZERO, Quat::IDENTITY); rig.len()];
        for &joint in &rig.order {
            let position = base.local_pos[joint];
            joints[joint] = match rig.parent[joint] {
                Some(parent) => (
                    joints[parent].0 + joints[parent].1 * (base.scale[parent] * position),
                    (joints[parent].1 * rotations[joint]).normalize(),
                ),
                None => (position, rotations[joint]),
            };
        }
        joints
    }

    #[test]
    fn attachment_parity_all_55_points_keep_linkset_position_rotation_and_size() {
        let (mut scene, mut world, wearer) = fixture();
        let lib = world.avatar_lib.clone();
        let rig = &lib.rig;
        let now = Instant::now();
        let (base, _) = scene.skeleton_of(&world, crate::demo::DEMO_AGENT, wearer, now);
        let mut base = (*base).clone();
        let mut rotations = rig.local_rot.clone();
        base.local_pos[rig.pelvis] += Vec3::new(0.12, -0.08, 0.19);
        for (joint, rotation) in rotations.iter_mut().enumerate() {
            *rotation = (*rotation * Quat::from_euler(glam::EulerRot::XYZ, 0.05, -0.07, joint as f32 * 0.001)).normalize();
            base.scale[joint] *= Vec3::new(1.3, 0.8, 1.15);
        }
        let joints = legacy_joints(rig, &base, &rotations);
        let absolute = rig.world_with(&rotations, Vec3::ZERO, &base.local_pos, &base.scale);
        world.avatar_poses.insert(
            crate::demo::DEMO_AGENT,
            absolute.iter().zip(&rig.default_world_inv).map(|(a, b)| *a * *b).collect(),
        );
        let root = world.objects.index_of_uuid(&crate::demo::worn::item_id()).expect("root");
        let child = world
            .objects
            .iter()
            .find(|(_, o)| o.key.local_id == crate::demo::worn::CHILD)
            .map(|(i, _)| i)
            .expect("child");
        world.objects.get_mut(root).expect("root").scale = Vec3::new(2.0, 0.3, 4.0);
        world.objects.get_mut(child).expect("child").scale = Vec3::new(0.15, 0.7, 0.23);
        let (avatar_pos, avatar_rot, _) = Scene::object_transform(&world, wearer, now, 0).expect("avatar");
        for (&point, ap) in &lib.attach_points {
            world.objects.get_mut(root).expect("root").state = point.rotate_left(4);
            let (point_pos, point_rot) = if ap.hud {
                let mut position = ap.position;
                position.y *= world.hud_aspect;
                (position, ap.rotation)
            } else {
                // The fixture also rotates the attachment joints themselves.
                // LLViewerJointAttachment follows that full frame, including
                // Avatar Center, without scaling the worn geometry (#1694).
                let joint = rig.names[&lib.attach_names[&point]];
                (
                    avatar_pos + avatar_rot * (joints[joint].0 - lib.pelvis),
                    avatar_rot * joints[joint].1,
                )
            };
            let root_object = world.objects.get(root).expect("root");
            let child_object = world.objects.get(child).expect("child");
            let root_pos = point_pos + point_rot * root_object.position;
            let root_rot = point_rot * root_object.rotation;
            for (index, position, rotation) in [
                (root, root_pos, root_rot),
                (child, root_pos + root_rot * child_object.position, root_rot * child_object.rotation),
            ] {
                let object = world.objects.get(index).expect("prim");
                let expected = Mat4::from_scale_rotation_translation(object.scale, rotation, position);
                let (p, r, hud) = Scene::object_transform(&world, index, now, 0).expect("placed");
                let actual = Mat4::from_scale_rotation_translation(object.scale, r, p);
                assert_eq!(hud, ap.hud);
                assert!(
                    actual.abs_diff_eq(expected, 0.0001),
                    "point {point}, prim {index}: {actual:?} != {expected:?}"
                );
                if !hud {
                    let (_, local_pos, local_rot) = anchors::anchored(&world, object, |_, slot| Some(u32::from(slot))).expect("GPU anchor");
                    let f = anchors::attach_frame(&world, world.objects.get(wearer).expect("wearer"), point);
                    let gpu = Mat4::from_rotation_translation(avatar_rot * f.rot, avatar_pos + avatar_rot * f.pos)
                        * Mat4::from_scale_rotation_translation(object.scale, local_rot, local_pos);
                    assert!(gpu.abs_diff_eq(expected, 0.0001), "GPU point {point}, prim {index}");
                }
            }
        }
    }
}
