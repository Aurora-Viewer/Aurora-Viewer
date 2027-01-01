// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llmeshrepository.cpp, newview/llmeshrepository.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Skin bindings sent to the GPU: one range of `SkinBind` per skinned mesh
//! (inverse bind matrix + palette joint of each mesh joint), referenced by
//! `DrawRecord::flags[2]`. The default skeleton comes first (system avatar),
//! then the rigged meshes by asset id.
//!
//! A mesh's range is given back when its last geometry is freed and taken
//! again by the next meshes, as LLMeshRepository::notifyLoadedMeshes erases
//! the skin info nothing refers to any more (indra/newview/llmeshrepository.cpp):
//! the list used to grow with every rigged mesh met until the viewer closed.

use super::anim::Rig;
use aurora_render::SkinBind;
use aurora_render::arena::RangeAllocator;
use glam::{Mat4, Vec4};
use std::collections::HashMap;
use std::ops::Range;
use uuid::Uuid;

// A dense mesh prepares every joint through the last weighted one. An
// unused bind in the middle must be safe too, even when a later vertex
// multiplies its product by zero. Check both operands before GPU upload.
// Four products of values up to 2^60 sum to at most 2^122 in f32.
// Test each lane directly: a floating-point maximum can hide a NaN.
#[inline]
fn usable_skin_matrix(m: Mat4) -> bool {
    let limit = Vec4::splat((1u64 << 60) as f32);
    (m.x_axis.abs().cmple(limit) & m.y_axis.abs().cmple(limit) & m.z_axis.abs().cmple(limit) & m.w_axis.abs().cmple(limit)).all()
}

pub(super) fn safe_matrix(m: Mat4) -> Mat4 {
    if usable_skin_matrix(m) { m } else { Mat4::IDENTITY }
}

pub(super) fn safe_columns(m: Mat4) -> [[f32; 4]; 4] {
    safe_matrix(m).to_cols_array_2d()
}

/// Repair the source as well, so motion history receives the same pose.
#[inline]
pub(super) fn checked_pose(columns: &mut [[f32; 4]; 4]) -> Mat4 {
    let pose = Mat4::from_cols_array_2d(columns);
    if usable_skin_matrix(pose) {
        return pose;
    }
    *columns = Mat4::IDENTITY.to_cols_array_2d();
    Mat4::IDENTITY
}

#[derive(Default)]
pub(super) struct SkinBinds {
    /// As on the GPU; the entries of a freed range keep their old values
    /// until a mesh takes them (no record refers to them).
    list: Vec<SkinBind>,
    /// (first binding, count) of each rigged mesh.
    ranges: HashMap<Uuid, (u32, u32)>,
    // A mesh can also be rezzed independently of the wearer. Keep the
    // animation-only view separate from its normal skin bindings.
    pelvic: HashMap<Uuid, (u32, u32)>,
    /// Free ranges of `list` (its capacity is the list's length).
    free: Option<RangeAllocator>,
    /// Ranges of `list` not sent to the GPU yet.
    dirty: Vec<Range<usize>>,
}

// Pelvic accessories can reuse Bento ear and tail joints for their own animations.
// Preserve those authored transforms, including the fitted collision volumes,
// before secondary physics edits the shared palette. Never overlap real joints.
const PELVIC_JOINTS: [&str; aurora_render::AVATAR_PELVIC_MATRICES as usize] = [
    "mTail1",
    "mTail2",
    "mTail3",
    "mTail4",
    "mTail5",
    "mTail6",
    "BELLY",
    "BUTT",
    "PELVIS",
    "mFaceEar1Left",
    "mFaceEar2Left",
    "mFaceEar1Right",
    "mFaceEar2Right",
    "LEFT_PEC",
    "RIGHT_PEC",
];
const PELVIC_BASE: usize = super::anim::AVATAR_PELVIC_POSE;

/// Palette slot for the joint's animated pose before secondary motion.
pub(super) fn saved_pelvic_joint(rig: &Rig, joint: usize) -> Option<usize> {
    PELVIC_JOINTS
        .iter()
        .position(|name| rig.names.get(*name) == Some(&joint))
        .map(|slot| PELVIC_BASE + slot)
}

pub(super) fn save_pelvic_pose(rig: &Rig, palette: &mut [[[f32; 4]; 4]]) {
    if palette.len() >= PELVIC_BASE + PELVIC_JOINTS.len() {
        for (i, name) in PELVIC_JOINTS.iter().enumerate() {
            if let Some(&j) = rig.names.get(*name) {
                palette[PELVIC_BASE + i] = palette[j];
            }
        }
    }
}

// Only weighted ear bones matter. Some full-body skin tables list the
// whole skeleton even when no vertex uses an ear.
pub(super) fn uses_ear_bones(rig: &Rig, skin: &aurora_assets::SkinInfo, bounds: &[super::animesh::JointBounds]) -> bool {
    bounds.iter().any(|b| {
        skin.joint_names
            .get(b.joint as usize)
            .and_then(|name| rig.names.get(name))
            .is_some_and(|&j| rig.canonical_names[j].starts_with("mFaceEar"))
    })
}

/// Geometry filter for measuring appendages.
/// It cannot identify a standalone accessory for skinning or soft deformation.
/// Test only weighted joints and bounds, in the neutral pelvis frame.
/// Attachment point and gender alone cannot distinguish an accessory from
/// a full body, trousers, a skirt or an actual tail.
pub(super) fn pelvic_accessory(rig: &Rig, skin: &aurora_assets::SkinInfo, bounds: &[super::animesh::JointBounds]) -> bool {
    if bounds.is_empty() || rig.len() == 0 {
        return false;
    }
    use glam::Vec3;
    // A linked attachment can mix the groin, fitted volumes, tail and
    // other Bento helper bones. Test *where the mesh is* rather than
    // rejecting a whole object for one secondary weight.
    let pelvis = rig.default_world_inv[rig.pelvis];
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = -lo;
    let mut bind_lo = lo;
    let mut bind_hi = hi;
    let mut pelvic = false;
    let mut groin = false;
    let mut tail = false;
    let mut ear = false;
    for b in bounds {
        let k = b.joint as usize;
        let (Some(name), Some(&inv)) = (skin.joint_names.get(k), skin.inverse_bind.get(k)) else {
            return false;
        };
        let (j, ib) = rig.skin_bind(name, inv);
        let canonical = rig.canonical_names[j].as_str();
        groin |= matches!(canonical, "mGroin" | "Groin");
        ear |= canonical.starts_with("mFaceEar");
        tail |= canonical.starts_with("mTail") || matches!(canonical, "Tail Base" | "Tail Tip");
        pelvic |= matches!(canonical, "mPelvis" | "Pelvis" | "mHipLeft" | "mHipRight")
            || canonical.starts_with("mHindLimb")
            || PELVIC_JOINTS.contains(&canonical);
        // JointBounds already include the mesh bind shape.
        let m = pelvis * rig.default_world_inv[j].inverse() * ib;
        if !m.is_finite() || !b.min.is_finite() || !b.max.is_finite() || !b.min.cmple(b.max).all() {
            return false;
        }
        let center = m.transform_point3((b.min + b.max) * 0.5);
        let ext = glam::Mat3::from_mat4(m).abs() * ((b.max - b.min) * 0.5);
        lo = lo.min(center - ext);
        hi = hi.max(center + ext);
        bind_lo = bind_lo.min(b.min);
        bind_hi = bind_hi.max(b.max);
    }
    if !pelvic && !groin && !tail {
        return false;
    }
    let front = |lo: Vec3, hi: Vec3| {
        // Small meshes using ear joints at pelvis height can be separate
        // links behind the front piece. Never infer this from a skin table
        // alone or a shared avatar attachment point.
        if ear
            && hi.z < 0.22
            && lo.z < 0.0
            && lo.z > -0.78
            && lo.x > -0.17
            && hi.x < 0.80
            && lo.y > -0.19
            && hi.y < 0.19
            && hi.y - lo.y < 0.27
        {
            return true;
        }
        // Keep wraparound clothing, actual rear tails, legs and torsos
        // on the normal palette. A small suspended piece can sit almost
        // directly below the pelvis instead of projecting forward.
        let below = lo.z < -0.06 && hi.z < -0.015 && hi.y - lo.y < 0.16;
        let forward = hi.x > 0.035 && lo.x + hi.x > 0.025;
        let centered = below && (groin || !tail) && hi.x > 0.005 && lo.x + hi.x > -0.025;
        (forward || centered)
            && lo.x > -0.095
            && hi.x < 0.75
            && lo.y > -0.155
            && hi.y < 0.155
            && hi.y - lo.y < 0.235
            && lo.z > -0.66
            && hi.z < 0.155
            && lo.z < -0.005
    };
    if front(lo, hi) {
        return true;
    }
    // A custom tail/hind joint can be moved from behind the spine
    // to the front by the mesh's joint offsets. Putting every joint
    // back at its default before measuring then makes one small piece
    // look as large as an entire tail. Check the intact bind shape in
    // a single frame too, without changing any actual skin weights.
    let frame = skin
        .joint_names
        .iter()
        .zip(&skin.inverse_bind)
        .find_map(|(name, inv)| (rig.names.get(name) == Some(&rig.pelvis)).then_some(*inv))
        .unwrap_or(pelvis);
    let center = frame.transform_point3((bind_lo + bind_hi) * 0.5);
    let ext = glam::Mat3::from_mat4(frame).abs() * ((bind_hi - bind_lo) * 0.5);
    frame.is_finite() && front(center - ext, center + ext)
}

impl SkinBinds {
    pub(super) fn list(&self) -> &[SkinBind] {
        &self.list
    }

    /// First binding of a rigged mesh that has its range.
    pub(super) fn base_of(&self, mesh: &Uuid) -> Option<u32> {
        self.ranges.get(mesh).map(|r| r.0)
    }

    /// Bindings in use and in the list (diagnostics).
    pub(super) fn counts(&self) -> (usize, usize) {
        (self.free.as_ref().map_or(0, |a| a.used() as usize), self.list.len())
    }

    /// A range of `len` bindings: a freed one when one fits, else new
    /// entries at the end of the list.
    fn alloc(&mut self, len: u32) -> u32 {
        let free = self.free.get_or_insert_with(|| RangeAllocator::new(0));
        let base = match free.alloc(len) {
            Some(base) => base,
            None => {
                free.grow(free.capacity() + len);
                // (the new room, with what was free before it: always fits)
                free.alloc(len).unwrap_or(free.capacity() - len)
            }
        };
        let unset = SkinBind {
            inverse_bind: [[0.0; 4]; 4],
            joint: [0; 4],
        };
        self.list.resize(free.capacity() as usize, unset);
        base
    }

    fn mark(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        // (a crowd loading appends mesh after mesh: one range to send)
        match self.dirty.last_mut() {
            Some(last) if last.end == range.start => last.end = range.end,
            _ => self.dirty.push(range),
        }
    }

    /// Skin bindings of the system avatar mesh: index = rig joint (plus the
    /// identity slot), inverse bind = inverse default joint matrix. Always
    /// the first range, never freed.
    pub(super) fn system(&mut self, rig: &Rig) -> u32 {
        if self.list.is_empty() {
            let n = rig.len();
            let base = self.alloc(n as u32 + 1) as usize;
            for j in 0..n {
                self.list[base + j] = SkinBind {
                    inverse_bind: safe_columns(rig.default_world_inv[j]),
                    joint: [j as u32, 0, 0, 0],
                };
            }
            self.list[base + n] = SkinBind {
                inverse_bind: Mat4::IDENTITY.to_cols_array_2d(),
                joint: [n as u32, 0, 0, 0],
            };
            self.mark(base..base + n + 1);
        }
        0
    }

    /// Skin bindings of a rigged mesh: its inverse bind matrices and the rig
    /// joints its joint names refer to ([`Rig::skin_bind`]: attachment
    /// points through their joint, other unknown names the pelvis).
    pub(super) fn mesh(&mut self, mesh: Uuid, skin: &aurora_assets::SkinInfo, rig: &Rig) -> u32 {
        self.system(rig);
        if let Some(&(base, _)) = self.ranges.get(&mesh) {
            return base;
        }
        let len = skin.joint_names.len().min(skin.inverse_bind.len());
        let base = self.alloc(len as u32);
        for (i, (name, ib)) in skin.joint_names.iter().zip(&skin.inverse_bind).enumerate() {
            let (joint, ib) = rig.skin_bind(name, *ib);
            self.list[base as usize + i] = SkinBind {
                inverse_bind: safe_columns(ib),
                joint: [joint as u32, 0, 0, 0],
            };
        }
        self.ranges.insert(mesh, (base, len as u32));
        self.mark(base as usize..base as usize + len);
        base
    }

    /// Fitted pieces and separate lower-body panels can occupy the same space
    /// as a standalone accessory. Only a confirmed root name may opt a draw
    /// out of body motion, even if the mesh also weights ear or tail joints.
    pub(super) fn draw_mesh(&mut self, mesh: Uuid, skin: &aurora_assets::SkinInfo, rig: &Rig, named_pelvic: bool) -> u32 {
        if !named_pelvic {
            return self.mesh(mesh, skin, rig);
        }
        self.pelvic_mesh(mesh, skin, rig)
    }

    fn pelvic_mesh(&mut self, mesh: Uuid, skin: &aurora_assets::SkinInfo, rig: &Rig) -> u32 {
        if let Some(&(base, _)) = self.pelvic.get(&mesh) {
            return base;
        }
        let original = self.mesh(mesh, skin, rig);
        let count = self.ranges[&mesh].1;
        let base = self.alloc(count);
        for i in 0..count {
            let mut binding = self.list[(original + i) as usize];
            let joint = binding.joint[0] as usize;
            if let Some(saved) = saved_pelvic_joint(rig, joint) {
                binding.joint[1] = binding.joint[0];
                binding.joint[0] = saved as u32;
            }
            self.list[(base + i) as usize] = binding;
        }
        self.pelvic.insert(mesh, (base, count));
        self.mark(base as usize..(base + count) as usize);
        base
    }

    /// Give back the range of a mesh no draw record refers to any more.
    pub(super) fn release(&mut self, mesh: &Uuid) {
        if let Some((base, len)) = self.pelvic.remove(mesh)
            && let Some(free) = self.free.as_mut()
        {
            free.free(base, len);
        }
        if let Some((base, len)) = self.ranges.remove(mesh)
            && let Some(free) = &mut self.free
        {
            free.free(base, len);
        }
    }

    /// Ranges of the list to send to the GPU.
    pub(super) fn take_dirty(&mut self) -> Vec<Range<usize>> {
        std::mem::take(&mut self.dirty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rig(joints: usize) -> Rig {
        Rig {
            parent: vec![None; joints],
            local_pos: vec![glam::Vec3::ZERO; joints],
            local_rot: vec![glam::Quat::IDENTITY; joints],
            parent_scale: vec![glam::Vec3::ONE; joints],
            scale: vec![glam::Vec3::ONE; joints],
            default_world_inv: vec![Mat4::IDENTITY; joints],
            order: (0..joints).collect(),
            world_order: Default::default(),
            names: (0..joints).map(|j| (format!("j{j}"), j)).collect(),
            canonical_names: (0..joints).map(|j| format!("j{j}")).collect(),
            pelvis: 0,
            tag_chain: Vec::new(),
            pose_joints: Default::default(),
            skin_points: Default::default(),
        }
    }

    fn skin(joints: &[&str]) -> aurora_assets::SkinInfo {
        aurora_assets::SkinInfo {
            joint_names: joints.iter().map(|j| j.to_string()).collect(),
            inverse_bind: (0..joints.len())
                .map(|i| Mat4::from_translation(glam::Vec3::splat(i as f32 + 1.0)))
                .collect(),
            ..Default::default()
        }
    }

    /// (first, end) of the ranges to send.
    fn sent(b: &mut SkinBinds) -> Vec<(usize, usize)> {
        b.take_dirty().into_iter().map(|r| (r.start, r.end)).collect()
    }

    fn joints(b: &SkinBinds, base: u32, len: usize) -> Vec<u32> {
        b.list()[base as usize..base as usize + len].iter().map(|s| s.joint[0]).collect()
    }

    #[test]
    fn pelvic_accessories_keep_animation_without_altering_the_wearers_tail_or_body() {
        use crate::scene::animesh::JointBounds;
        use crate::scene::avatar::AvatarLibrary;
        use glam::Vec3;
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let names = ["mPelvis", "mTail1", "BELLY", "BUTT", "mGroin", "PELVIS"];
        let mut asset = skin(&names);
        let pelvis = rig.default_world_inv[rig.pelvis].inverse();
        asset.inverse_bind = names.map(|name| rig.default_world_inv[rig.names[name]] * pelvis).to_vec();
        let probe = |min, max| {
            (0..names.len() as u8)
                .map(|joint| JointBounds { joint, min, max })
                .collect::<Vec<_>>()
        };
        let front = probe(Vec3::new(0.015, -0.055, -0.22), Vec3::new(0.20, 0.055, -0.04));
        assert!(pelvic_accessory(rig, &asset, &front));
        assert!(pelvic_accessory(rig, &asset, &front[4..5]));
        let tail = probe(Vec3::new(-0.41, -0.06, -0.18), Vec3::new(-0.015, 0.06, 0.02));
        assert!(!pelvic_accessory(rig, &asset, &tail));
        let hips = probe(Vec3::new(-0.16, -0.19, -0.20), Vec3::new(0.14, 0.19, 0.10));
        assert!(!pelvic_accessory(rig, &asset, &hips));
        let mut skin = SkinBinds::default();
        let id = Uuid::new_v4();
        let normal = skin.mesh(id, &asset, rig);
        let protected = skin.pelvic_mesh(id, &asset, rig);
        let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); super::super::anim::PALETTE_JOINTS];
        let authored = Mat4::from_rotation_z(0.26).to_cols_array_2d();
        palette[rig.names["mTail1"]] = authored;
        save_pelvic_pose(rig, &mut palette);
        for name in ["mTail1", "BELLY", "BUTT", "PELVIS"] {
            palette[rig.names[name]] = Mat4::from_rotation_y(0.50).to_cols_array_2d();
        }
        let at = |base: u32, i: u32| palette[skin.list()[(base + i) as usize].joint[0] as usize];
        assert_eq!(at(protected, 0), at(normal, 0));
        assert_eq!(at(protected, 1), authored);
        assert_eq!(at(protected, 4), at(normal, 4));
        for i in [1, 2, 3, 5] {
            assert_ne!(at(protected, i), at(normal, i));
            assert_eq!(
                skin.list()[(protected + i) as usize].joint[1],
                skin.list()[(normal + i) as usize].joint[0]
            );
        }
        assert_eq!(skin.pelvic_mesh(id, &asset, rig), protected);
        skin.release(&id);
        assert!(skin.pelvic.is_empty() && skin.ranges.is_empty());
    }

    #[test]
    fn fitted_lower_belly_seams_keep_body_motion_on_shared_meshes() {
        use crate::scene::animesh::JointBounds;
        use crate::scene::avatar::AvatarLibrary;
        use glam::Vec3;
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let names = [
            "mPelvis",
            "PELVIS",
            "BELLY",
            "BUTT",
            "mHipLeft",
            "mGroin",
            "mTail1",
            "mFaceEar1Right",
        ];
        let mut asset = skin(&names);
        let pelvis = rig.default_world_inv[rig.pelvis].inverse();
        asset.inverse_bind = names.map(|name| rig.default_world_inv[rig.names[name]] * pelvis).to_vec();
        let bounds: Vec<_> = (0..names.len() as u8)
            .map(|joint| JointBounds {
                joint,
                min: Vec3::new(-0.028, -0.075, -0.15),
                max: Vec3::new(0.14, 0.075, 0.09),
            })
            .collect();
        let mut binds = SkinBinds::default();
        let body = binds.mesh(Uuid::new_v4(), &asset, rig);
        let used = binds.counts().0;
        let id = Uuid::new_v4();
        let regular = binds.mesh(id, &asset, rig);
        // Both a body panel and an insert with Bento helper weights fit the
        // old geometry heuristic. Neither may lose its body motion.
        assert!(pelvic_accessory(rig, &asset, &bounds[..6]));
        assert!(pelvic_accessory(rig, &asset, &bounds));
        let draw = |binds: &mut SkinBinds, name| binds.draw_mesh(id, &asset, rig, crate::world::objects::is_pelvic_attachment_name(name));
        let isolated = draw(&mut binds, "ZAF_Obsidian Dragon Bits");
        let fitted = draw(&mut binds, "(Enfer Sombre*) Venus Delicatta {Reborn}");
        assert_ne!(isolated, regular);
        for name in ["", "Reborn", "Lower abdomen", "Obsidian Dragon Ears"] {
            assert_eq!(draw(&mut binds, name), regular);
        }
        assert_eq!(fitted, regular);
        assert_eq!(draw(&mut binds, "ZAF_Obsidian Dragon Bits"), isolated);
        let entry = |base: u32, i: usize| binds.list()[(base as usize) + i];
        for i in 0..names.len() {
            assert_eq!(entry(fitted, i).joint, entry(body, i).joint);
            assert_eq!(entry(fitted, i).inverse_bind, entry(body, i).inverse_bind);
        }
        for pressure in [0.0, 0.4, 1.0, 0.3, 0.0] {
            let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); super::super::anim::PALETTE_JOINTS];
            for &name in &names {
                let j = rig.names[name];
                palette[j] = rig.default_world_inv[j].inverse().to_cols_array_2d();
            }
            save_pelvic_pose(rig, &mut palette);
            for (name, shift) in [
                ("PELVIS", -0.008),
                ("BELLY", -0.035),
                ("BUTT", 0.012),
                ("mFaceEar1Right", 0.02),
                ("mTail1", -0.03),
            ] {
                palette[rig.names[name]][3][0] += shift * pressure;
            }
            let seam = |base| {
                [0.1, 0.35, 0.5, 0.05]
                    .into_iter()
                    .enumerate()
                    .map(|(i, weight)| {
                        let b = entry(base, i);
                        let world = Mat4::from_cols_array_2d(&palette[b.joint[0] as usize]);
                        let bind = Mat4::from_cols_array_2d(&b.inverse_bind);
                        (world * bind).transform_point3(Vec3::new(0.11, 0.04, 0.035)) * weight
                    })
                    .sum::<Vec3>()
            };
            assert_eq!(seam(fitted), seam(body));
            if pressure == 1.0 {
                assert!(seam(isolated).distance(seam(body)) > 0.015);
            }
        }
        binds.release(&id);
        assert!(binds.pelvic.is_empty());
        assert_eq!(binds.counts().0, used);
    }

    #[test]
    fn pelvic_ear_weights_ignore_secondary_motion_but_the_real_ears_keep_it() {
        use crate::scene::animesh::JointBounds;
        use crate::scene::avatar::AvatarLibrary;
        use glam::Vec3;
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let names = ["mFaceEar1Left", "mFaceEar2Left", "mFaceEar1Right", "mFaceEar2Right", "mPelvis"];
        let mut asset = skin(&names);
        let pelvis = rig.default_world_inv[rig.pelvis].inverse();
        asset.inverse_bind = names.map(|name| rig.default_world_inv[rig.names[name]] * pelvis).to_vec();
        let probe = |z| {
            (0..4)
                .map(|joint| JointBounds {
                    joint,
                    min: Vec3::new(-0.07, -0.06, z),
                    max: Vec3::new(0.04, 0.06, z + 0.10),
                })
                .collect::<Vec<_>>()
        };
        let low = probe(-0.20);
        assert!(uses_ear_bones(rig, &asset, &low));
        assert!(pelvic_accessory(rig, &asset, &low));
        assert!(!pelvic_accessory(rig, &asset, &probe(0.56)));
        assert!(!uses_ear_bones(rig, &asset, &[JointBounds { joint: 4, ..low[0] }]));
        let mut skin = SkinBinds::default();
        let id = Uuid::new_v4();
        let normal = skin.mesh(id, &asset, rig);
        let protected = skin.pelvic_mesh(id, &asset, rig);
        let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); super::super::anim::PALETTE_JOINTS];
        for angle in [0.25, -0.33] {
            let authored = Mat4::from_rotation_z(angle).to_cols_array_2d();
            let swayed = Mat4::from_rotation_x(angle + 0.5).to_cols_array_2d();
            for name in &names[..4] {
                palette[rig.names[*name]] = authored;
            }
            save_pelvic_pose(rig, &mut palette);
            for i in 0..4 {
                let joint = rig.names[names[i as usize]];
                palette[joint] = swayed;
                let at = |base: u32| palette[skin.list()[(base + i) as usize].joint[0] as usize];
                assert_eq!(at(protected), authored);
                assert_eq!(at(normal), swayed);
            }
        }
    }

    #[test]
    fn pelvic_mixed_bento_and_offset_joints_keep_the_authored_pose() {
        use crate::scene::animesh::JointBounds;
        use crate::scene::avatar::AvatarLibrary;
        use glam::Vec3;
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let names = ["mPelvis", "mGroin", "mTail2", "mHindLimb1Left", "BELLY", "BUTT", "mSpine3"];
        let mut asset = skin(&names);
        let pelvis = rig.default_world_inv[rig.pelvis].inverse();
        asset.inverse_bind = names.map(|name| rig.default_world_inv[rig.names[name]] * pelvis).to_vec();
        let probe = |min, max| {
            (0..names.len() as u8)
                .map(|joint| JointBounds { joint, min, max })
                .collect::<Vec<_>>()
        };
        let front = probe(Vec3::new(-0.065, -0.075, -0.25), Vec3::new(0.27, 0.075, 0.01));
        assert!(pelvic_accessory(rig, &asset, &front));
        let low = probe(Vec3::new(-0.028, -0.04, -0.15), Vec3::new(0.029, 0.04, -0.09));
        assert!(pelvic_accessory(rig, &asset, &low));
        let helper = probe(Vec3::new(0.06, -0.04, -0.15), Vec3::new(0.16, 0.04, -0.09));
        assert!(pelvic_accessory(rig, &asset, &helper[3..4]));

        asset.inverse_bind[2] *= Mat4::from_translation(Vec3::new(-0.65, 0.0, 0.0));
        assert!(pelvic_accessory(rig, &asset, &front));
        assert!(pelvic_accessory(rig, &asset, &front[2..3]));
        for bounds in [
            probe(Vec3::new(-0.80, -0.05, -0.23), Vec3::new(-0.02, 0.05, 0.08)), // tail
            probe(Vec3::new(-0.16, -0.21, -0.28), Vec3::new(0.17, 0.21, 0.09)),  // shorts
            probe(Vec3::new(-0.16, -0.21, -0.86), Vec3::new(0.20, 0.21, 0.62)),  // body
            probe(Vec3::new(0.09, -0.05, 0.16), Vec3::new(0.17, 0.05, 0.22)),    // belly
        ] {
            assert!(!pelvic_accessory(rig, &asset, &bounds));
        }
    }

    #[test]
    fn invalid_binds_do_not_reach_the_gpu_or_shift_the_next_joint() {
        let rig = rig(3);
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, -f32::MAX] {
            for lane in 0..16 {
                let mut s = skin(&["j0", "j1", "j2"]);
                let mut columns = s.inverse_bind[1].to_cols_array();
                columns[lane] = invalid;
                s.inverse_bind[1] = Mat4::from_cols_array(&columns);
                let mut b = SkinBinds::default();
                let base = b.mesh(Uuid::from_u128(1), &s, &rig) as usize;
                let entries = &b.list()[base..base + 3];
                assert_eq!(entries[0].inverse_bind, s.inverse_bind[0].to_cols_array_2d());
                assert_eq!(entries[1].inverse_bind, Mat4::IDENTITY.to_cols_array_2d());
                assert_eq!(entries[2].inverse_bind, s.inverse_bind[2].to_cols_array_2d());
                assert_eq!(entries[2].joint[0], 2);
            }
        }
        let largest = Mat4::from_cols_array(&[(1u64 << 60) as f32; 16]);
        assert!(usable_skin_matrix(largest));
        assert!((largest * largest).is_finite());
    }

    #[test]
    fn pose_history_keeps_valid_bits_and_replaces_bad_joints() {
        let mut valid = Mat4::from_translation(glam::Vec3::new(-0.0, -0.5, 0.125)).to_cols_array_2d();
        let bits = valid.map(|col| col.map(f32::to_bits));
        assert_eq!(checked_pose(&mut valid).to_cols_array_2d().map(|col| col.map(f32::to_bits)), bits);
        assert_eq!(valid.map(|col| col.map(f32::to_bits)), bits);
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, -f32::MAX] {
            let mut bad = valid;
            bad[3][2] = invalid;
            assert_eq!(checked_pose(&mut bad), Mat4::IDENTITY);
            assert_eq!(bad, Mat4::IDENTITY.to_cols_array_2d());
        }
    }

    #[test]
    fn system_binds_come_first_and_meshes_follow() {
        let rig = rig(4);
        let mut b = SkinBinds::default();
        assert_eq!(b.system(&rig), 0);
        assert_eq!(joints(&b, 0, 5), [0, 1, 2, 3, 4]);
        let a = Uuid::from_u128(1);
        // An unknown joint follows the pelvis, retaining its inverse bind.
        let base = b.mesh(a, &skin(&["j2", "nope", "j0"]), &rig);
        assert_eq!(base, 5);
        assert_eq!(joints(&b, base, 3), [2, 0, 0]);
        assert_eq!(b.base_of(&a), Some(5));
        // asked again: the same range, nothing new to send
        assert_eq!(sent(&mut b), [(0, 8)]);
        assert_eq!(b.mesh(a, &skin(&["j2", "nope", "j0"]), &rig), 5);
        assert!(sent(&mut b).is_empty());
        assert_eq!(b.counts(), (8, 8));
    }

    #[test]
    fn rigged_skin_parity_unknown_joint_follows_the_posed_pelvis() {
        use glam::{Quat, Vec3};
        let mut rig = rig(3);
        // The fallback is the pelvis, independently of its Aurora index.
        rig.pelvis = 2;
        let mut binds = SkinBinds::default();
        let skin = skin(&["j1", "obsolete_joint"]);
        let base = binds.mesh(Uuid::from_u128(1), &skin, &rig) as usize;
        let pelvis = Mat4::from_rotation_translation(Quat::from_rotation_y(0.3), Vec3::new(0.2, -0.4, 1.1));
        let palette = [Mat4::IDENTITY, Mat4::IDENTITY, pelvis, Mat4::IDENTITY];
        let point = Vec3::new(0.1, 0.2, 1.8);
        let binding = &binds.list()[base + 1];
        let actual = (palette[binding.joint[0] as usize] * Mat4::from_cols_array_2d(&binding.inverse_bind)).transform_point3(point);
        let expected = (pelvis * skin.inverse_bind[1]).transform_point3(point);
        assert!(
            actual.distance(expected) < 1e-6,
            "unknown joint left the pelvis: {actual:?} != {expected:?}"
        );
        assert_eq!(binds.list()[base].joint[0], 1, "known joint is unchanged");
        assert_eq!(binding.inverse_bind, skin.inverse_bind[1].to_cols_array_2d());
        assert_eq!(
            binds.list()[rig.len()].joint[0],
            rig.len() as u32,
            "system identity slot is unchanged"
        );
    }

    #[test]
    fn a_released_range_is_taken_again() {
        let rig = rig(4);
        let mut b = SkinBinds::default();
        let (m1, m2, m3, m4) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3), Uuid::from_u128(4));
        assert_eq!(b.mesh(m1, &skin(&["j0", "j1", "j2"]), &rig), 5);
        assert_eq!(b.mesh(m2, &skin(&["j3", "j3"]), &rig), 8);
        b.take_dirty();
        b.release(&m1);
        assert_eq!(b.base_of(&m1), None);
        assert_eq!(b.counts(), (7, 10));
        // the other mesh keeps its bindings where its records expect them
        assert_eq!(b.base_of(&m2), Some(8));
        assert_eq!(joints(&b, 8, 2), [3, 3]);
        // fits in the hole: the list does not grow, only the hole is sent
        assert_eq!(b.mesh(m3, &skin(&["j1", "j1"]), &rig), 5);
        assert_eq!(joints(&b, 5, 2), [1, 1]);
        assert_eq!(sent(&mut b), [(5, 7)]);
        assert_eq!(b.counts(), (9, 10));
        // too long for what is left of the hole: at the end
        assert_eq!(b.mesh(m4, &skin(&["j0", "j1", "j2", "j3"]), &rig), 10);
        assert_eq!(sent(&mut b), [(10, 14)]);
        assert_eq!(b.counts(), (13, 14));
        // the system bindings never moved
        assert_eq!(b.system(&rig), 0);
        assert_eq!(joints(&b, 0, 5), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn meshes_coming_and_going_do_not_grow_the_list() {
        let rig = rig(4);
        let mut b = SkinBinds::default();
        let names = ["j0", "j1", "j2", "j3", "j0", "j1", "j2"];
        let mut peak = 0;
        for round in 0..200u128 {
            // eight meshes of 1 to 7 joints at a time, never the same ones
            let ids: Vec<Uuid> = (0..8).map(|i| Uuid::from_u128(round * 8 + i + 1)).collect();
            for (i, id) in ids.iter().enumerate() {
                let n = 1 + (round as usize + i) % 7;
                let base = b.mesh(*id, &skin(&names[..n]), &rig);
                assert_eq!(joints(&b, base, n), (0..n as u32).map(|k| k % 4).collect::<Vec<_>>());
            }
            if round == 20 {
                peak = b.counts().1;
            }
            for id in &ids {
                b.release(id);
            }
            assert_eq!(b.counts().0, 5);
        }
        assert!(peak > 0 && b.counts().1 == peak, "list grew from {peak} to {}", b.counts().1);
    }

    #[test]
    fn dirty_ranges_merge_when_they_follow_each_other() {
        let rig = rig(2);
        let mut b = SkinBinds::default();
        b.mesh(Uuid::from_u128(1), &skin(&["j0", "j1"]), &rig);
        b.mesh(Uuid::from_u128(2), &skin(&["j0"]), &rig);
        assert_eq!(sent(&mut b), [(0, 6)]);
        b.release(&Uuid::from_u128(1));
        b.mesh(Uuid::from_u128(3), &skin(&["j1"]), &rig);
        b.mesh(Uuid::from_u128(4), &skin(&["j0", "j1", "j0"]), &rig);
        assert_eq!(sent(&mut b), [(3, 4), (6, 9)]);
        // a mesh without joints takes nothing and sends nothing
        b.mesh(Uuid::from_u128(5), &skin(&[]), &rig);
        assert!(sent(&mut b).is_empty());
        b.release(&Uuid::from_u128(5));
        assert_eq!(b.counts(), (8, 9));
    }
}
