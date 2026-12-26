// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llappearance/llavatarappearance.cpp, llappearance/llavatarappearance.h,
//   llappearance/llavatarjoint.cpp, llcharacter/llcharacter.cpp,
//   llcharacter/llcharacter.h, llcharacter/lleditingmotion.cpp,
//   llcharacter/lleditingmotion.h, llcharacter/llheadrotmotion.cpp,
//   llcharacter/llheadrotmotion.h, llcharacter/llkeyframemotion.cpp,
//   llcharacter/llkeyframemotion.h, llcharacter/llmotion.cpp,
//   llcharacter/llmotion.h, llcharacter/llmotioncontroller.cpp,
//   llcharacter/llmotioncontroller.h, llcharacter/llpose.cpp,
//   llcharacter/llpose.h, llcommon/llcriticaldamp.cpp, llmath/llmath.h,
//   llmath/llquaternion.cpp, llmath/xform.h, newview/llcontrolavatar.cpp,
//   newview/llcontrolavatar.h, newview/llemote.cpp, newview/llemote.h,
//   newview/llgesturemgr.cpp, newview/llgesturemgr.h,
//   newview/llskinningutil.cpp, newview/llskinningutil.h,
//   newview/llviewerjointattachment.cpp, newview/llviewerjointattachment.h,
//   newview/llviewermenu.cpp, newview/llvoavatar.cpp, newview/llvoavatar.h,
//   newview/llagentcamera.cpp
//     Copyright (C) 2010-2017, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llmath/xform.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/character/avatar_lad.xml, newview/character/avatar_skeleton.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Skeletal animation: rig built from `avatar_skeleton.xml` (base + Bento
//! bones), animation asset streaming and per-avatar pose evaluation into
//! joint palettes (joint world matrices; meshes apply their inverse binds).

mod ground_sit;
pub(crate) use ground_sit::lowest_contact;
pub(super) mod grounding;
mod legacy_grounding;
mod pointing;

use super::default_motions;
use super::fetch_priority::urgent;
use super::jobs::Jobs;
use crate::world::PlayingAnimation;
use aurora_assets::{Skeleton, StoredAnimation};
use aurora_net::{FetchRequest, FetchResult, Fetcher, Lane};
use glam::{Mat3, Mat4, Quat, Vec3, Vec3A};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const FETCH_KIND_ANIM: u64 = 4 << 60;

/// Palette entries reserved per skeleton instance: its joints, the anchors
/// of the objects it wears (anchors.rs), the weights of its live morphs
/// (live_morphs.rs), the snow on it (avatar_snow.rs), then enhanced water
/// on it (avatar_wet.rs).
pub const PALETTE_JOINTS: usize = AVATAR_WATER + 1;

/// The first palette entry of the snow on the avatar (a block of
/// `avatar_snow::ENTRIES` matrices): after the live morphs' weights.
pub const AVATAR_SNOW: usize = super::live_morphs::WEIGHTS + super::live_morphs::WEIGHT_MATRICES;

// the shaders find them as these (common.wgsl)
/// The palette entry of enhanced water on the avatar (its water line and
/// its block of wet memory, avatar_wet.rs `palette_entry`): after the snow.
pub const AVATAR_WATER: usize = AVATAR_SNOW + super::avatar_snow::ENTRIES;

const _: () = assert!(AVATAR_SNOW == aurora_render::AVATAR_SNOW as usize);
const _: () = assert!(AVATAR_WATER == aurora_render::AVATAR_WATER as usize);
const _: () = assert!(PALETTE_JOINTS == aurora_render::PALETTE_STRIDE as usize);

/// First anchor matrix of a palette; the joints are below it.
pub const ANCHOR_BASE: usize = aurora_render::SKELETON_ANCHOR as usize;

/// Anchor matrices per palette: the wearer's root, then one per attachment
/// point of the body (47 in avatar_lad.xml).
pub const ANCHORS: usize = super::live_morphs::WEIGHTS - ANCHOR_BASE;

pub struct Rig {
    pub parent: Vec<Option<usize>>,
    pub local_pos: Vec<Vec3>,
    pub local_rot: Vec<Quat>,
    pub parent_scale: Vec<Vec3>,
    /// Joint's own scale (collision volumes): part of its world matrix,
    /// never inherited (LLXformMatrix).
    pub scale: Vec<Vec3>,
    pub default_world_inv: Vec<Mat4>,
    /// Depth-first order (parents before children).
    pub order: Vec<usize>,
    pub(super) world_order: WorldOrder,
    pub names: HashMap<String, usize>,
    /// One original skeleton name per index; `names` also accepts aliases.
    pub canonical_names: Vec<String>,
    pub pelvis: usize,
    /// Upright root-to-skull chain, including the Bento spine joints.
    pub(super) tag_chain: Vec<(usize, f32)>,
    pub(super) pose_joints: PoseJoints,
    /// Body attachment points by name ("Nose", "Left Ear"…): the joint
    /// they hang from and their fixed transform below it (avatar_lad.xml).
    /// Filled by the avatar library, which reads the points.
    pub(crate) skin_points: HashMap<String, (usize, Mat4)>,
}

/// Breadth-first parent and child indices. Independent siblings can
/// advance while an earlier rotation is being normalized. The first
/// entries are roots, which keep their local rotation unchanged.
#[derive(Default)]
pub(super) struct WorldOrder {
    links: Vec<(u8, u8)>,
    roots: usize,
}

const _: () = assert!(ANCHOR_BASE <= 256);

/// Preserve the depth-first walk for editors and partial readers.
fn traversal_orders(parent: &[Option<usize>]) -> (Vec<usize>, WorldOrder) {
    let n = parent.len();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut roots = Vec::new();
    for (i, p) in parent.iter().enumerate() {
        match *p {
            Some(p) if p < n => children[p].push(i),
            _ => roots.push(i),
        }
    }
    let mut links = Vec::with_capacity(n);
    links.extend(roots.iter().map(|&j| (j as u8, j as u8)));
    let mut i = 0;
    while i < links.len() {
        let (_, p) = links[i];
        links.extend(children[p as usize].iter().map(|&j| (p, j as u8)));
        i += 1;
    }
    let world = WorldOrder { links, roots: roots.len() };
    let mut order = Vec::with_capacity(n);
    let mut stack: Vec<usize> = roots.into_iter().rev().collect();
    while let Some(j) = stack.pop() {
        order.push(j);
        for c in children[j].iter().rev() {
            stack.push(*c);
        }
    }
    (order, world)
}

thread_local! {
    // Keep unscaled transforms together, since a child reads both fields
    // of its parent. Taking the buffer also permits nested evaluations.
    // Vec3A fills the padding next to Quat on SIMD targets. Keep the
    // original Vec3 arithmetic and only align the temporary storage.
    static WORLD_JOINTS: std::cell::Cell<Vec<(Vec3A, Quat)>> = const { std::cell::Cell::new(Vec::new()) };
}

impl Rig {
    pub fn new(sk: &Skeleton) -> Rig {
        let n = sk.joints.len().min(ANCHOR_BASE);
        let mut names = HashMap::new();
        let mut parent = Vec::with_capacity(n);
        let mut local_pos = Vec::with_capacity(n);
        let mut local_rot = Vec::with_capacity(n);
        let mut parent_scale = Vec::with_capacity(n);
        let mut scale = Vec::with_capacity(n);
        for (i, j) in sk.joints.iter().take(n).enumerate() {
            names.insert(j.name.clone(), i);
            for a in &j.aliases {
                names.entry(a.clone()).or_insert(i);
            }
            parent.push(j.parent.filter(|p| *p < n));
            local_pos.push(j.pos);
            local_rot.push(aurora_assets::skeleton::maya_q_xyz(j.rot_euler_deg));
            parent_scale.push(j.parent.and_then(|p| sk.joints.get(p)).map(|p| p.scale).unwrap_or(Vec3::ONE));
            scale.push(j.scale);
        }
        let (order, world_order) = traversal_orders(&parent);
        let pelvis = names.get("mPelvis").copied().unwrap_or(0);
        let skull = names.get("mSkull").copied();
        let mut joint = skull.or_else(|| names.get("mHead").copied());
        let mut tag_chain = Vec::new();
        while let Some(j) = joint {
            // computeBodySize's skull extent, with the complete Bento chain.
            tag_chain.push((j, if Some(j) == skull { std::f32::consts::SQRT_2 } else { 1.0 }));
            joint = parent[j];
        }
        let mut rig = Rig {
            parent,
            local_pos,
            local_rot,
            parent_scale,
            scale,
            default_world_inv: vec![Mat4::IDENTITY; n],
            order,
            world_order,
            names,
            canonical_names: sk.joints.iter().take(n).map(|joint| joint.name.clone()).collect(),
            pelvis,
            tag_chain,
            pose_joints: PoseJoints::default(),
            skin_points: HashMap::new(),
        };
        rig.pose_joints = PoseJoints::of(&rig);
        let rot = rig.local_rot.clone();
        let world = rig.world(&rot, Vec3::ZERO);
        rig.default_world_inv = world.iter().map(|m| m.inverse()).collect();
        rig
    }

    pub fn len(&self) -> usize {
        self.parent.len()
    }

    /// Origin of a native translation key in the rig's local coordinates.
    /// mPelvis and Avatar Center hang from the omitted mRoot, whose rest
    /// translation is folded into their joints. Every other key is
    /// already relative to its joint's parent.
    pub(crate) fn key_origin(&self, bone: usize) -> Vec3 {
        if bone == self.pelvis || self.parent[bone].is_none() && self.names.get("Avatar Center") == Some(&bone) {
            self.local_pos[self.pelvis]
        } else {
            Vec3::ZERO
        }
    }

    /// LLVOAvatar::initAttachmentPoints (indra/newview/llvoavatar.cpp,
    /// originally LGPL 2.1): every body attachment point is an
    /// LLViewerJointAttachment, a joint below its bone that
    /// LLVOAvatar::getJoint finds by name, so meshes are skinned to it and
    /// animations key it ("attachment can potentially be animated, needs a
    /// number"); worn animesh rely on it (#1492). `points`: name, bone, the
    /// point's position and rotation under it (avatar_lad.xml); unit scale.
    /// A point on mRoot ("Avatar Center"), which this skeleton has not, is a
    /// root of its own where mRoot rests (the pelvis's rest position: the
    /// pelvis is zero under mRoot, LLAvatarAppearance::buildCharacter), so
    /// it stays put while motions move the pelvis. Added while the palette
    /// has room below its anchors for them and the identity slot; a name
    /// the skeleton already has keeps its joint.
    pub(crate) fn add_attachment_points(&mut self, points: &[(String, Option<usize>, Vec3, Quat)]) {
        for (name, parent, pos, rot) in points {
            if self.len() + 1 >= ANCHOR_BASE {
                break;
            }
            if self.names.contains_key(name) || parent.is_some_and(|p| p >= self.len()) {
                continue;
            }
            let j = self.len();
            self.parent.push(*parent);
            match parent {
                Some(_) => self.local_pos.push(*pos),
                None => self.local_pos.push(self.local_pos[self.pelvis] + *pos),
            }
            self.local_rot.push(*rot);
            self.parent_scale.push(parent.map_or(Vec3::ONE, |p| self.scale[p]));
            self.scale.push(Vec3::ONE);
            self.names.insert(name.clone(), j);
            self.canonical_names.push(name.clone());
        }
        (self.order, self.world_order) = traversal_orders(&self.parent);
        self.pose_joints = PoseJoints::of(self);
        let rot = self.local_rot.clone();
        let world = self.world(&rot, Vec3::ZERO);
        self.default_world_inv = world.iter().map(|m| m.inverse()).collect();
    }

    /// The rig joint a mesh skin joint follows, and the inverse bind to
    /// pose it with (LLSkinningUtil::initJointNums,
    /// indra/newview/llskinningutil.cpp). LLVOAvatar::getJoint finds any
    /// joint of the avatar's tree, attachment points included: some meshes
    /// are rigged to "Nose" or "Left Ear". Such a point is not in the
    /// palette, so it is its joint, with the point's fixed transform folded
    /// into the inverse bind (the joint's own scale then also applies to the
    /// point, a shape-dependent few millimetres where the Legacy Viewer has
    /// unit scale). Any other unknown name resolves to the pelvis, keeping
    /// its inverse bind, rather than an unposed identity matrix.
    pub(crate) fn skin_bind(&self, name: &str, inverse_bind: Mat4) -> (usize, Mat4) {
        if let Some(&joint) = self.names.get(name) {
            return (joint, inverse_bind);
        }
        match self.skin_points.get(name) {
            Some(&(joint, local)) => (joint, local * inverse_bind),
            None => (self.pelvis, inverse_bind),
        }
    }

    fn name_tag_height(&self, pos: &[Vec3], scale: &[Vec3], delta: &[f32], pelvis_offset: f32) -> Option<f32> {
        if self.tag_chain.is_empty() {
            return None;
        }
        let mut height = pelvis_offset - self.local_pos[self.pelvis].z;
        for &(j, extent) in &self.tag_chain {
            let parent_scale = self.parent[j].and_then(|p| scale.get(p)).map_or(self.parent_scale[j].z, |s| s.z);
            height += (pos.get(j).unwrap_or(&self.local_pos[j]).z + delta[j]) * parent_scale * extent;
        }
        (height.is_finite() && height > 0.0).then_some(height)
    }

    /// World transforms (rotation + translation) for given local rotations.
    fn world(&self, rot: &[Quat], pelvis_offset: Vec3) -> Vec<Mat4> {
        self.world_with(rot, pelvis_offset, &self.local_pos, &self.scale)
    }

    /// Same with per-avatar joint positions and scales (shape, attachment
    /// overrides). A joint's position is scaled by its parent's scale; its
    /// own scale is part of its matrix only (LLXformMatrix).
    pub(crate) fn world_with(&self, rot: &[Quat], pelvis_offset: Vec3, local_pos: &[Vec3], scale: &[Vec3]) -> Vec<Mat4> {
        let mut world = Vec::with_capacity(self.len());
        self.for_each_world_matrix(rot, pelvis_offset, local_pos, scale, |_, matrix| world.push(matrix));
        world
    }

    /// A skeleton can become drawable during sync, after the pose workers
    /// ran. Keep the rig and its attachments together until their first pose.
    pub(super) fn write_rest(&self, palette: &mut [[[f32; 4]; 4]]) {
        self.for_each_world_matrix(&self.local_rot, Vec3::ZERO, &self.local_pos, &self.scale, |j, matrix| {
            palette[j] = super::skin_binds::safe_columns(matrix);
        });
    }

    // Parent scale and transform order follow LLXformMatrix::update
    // in the Second Life viewer (indra/llmath/xform.cpp).
    #[inline]
    fn propagate_full(&self, joints: &mut [(Vec3A, Quat)], rot: &[Quat], pelvis_offset: Vec3, local_pos: &[Vec3], scale: &[Vec3]) {
        let (roots, links) = self.world_order.links.split_at(self.world_order.roots);
        for &(_, j) in roots {
            let j = j as usize;
            let mut lp = local_pos[j] * self.parent_scale[j];
            if j == self.pelvis {
                lp += pelvis_offset;
            }
            joints[j] = (lp.into(), rot[j]);
        }
        for &(p, j) in links {
            let (p, j) = (p as usize, j as usize);
            let lp = local_pos[j] * scale[p];
            let (position, rotation) = joints[p];
            let position = Vec3::from(position) + rotation * lp;
            joints[j] = (position.into(), (rotation * rot[j]).normalize());
        }
    }

    // Rotate four joints on independent SIMD lanes, then scatter the basis
    // columns back in palette order. Keep glam's exact products and grouping,
    // including the scale on each column's fourth component (signed zero).
    #[inline]
    fn emit_world_matrices(joints: &[(Vec3A, Quat)], scale: &[Vec3], mut emit: impl FnMut(usize, Mat4)) {
        use glam::Vec4;

        let groups = joints.as_chunks::<4>().0;
        let scales = scale.as_chunks::<4>().0;
        let mut done = 0;
        for (group, (poses, sizes)) in groups.iter().zip(scales).enumerate() {
            let q = Mat4::from_cols(poses[0].1.into(), poses[1].1.into(), poses[2].1.into(), poses[3].1.into()).transpose();
            let (x, y, z, w) = (q.x_axis, q.y_axis, q.z_axis, q.w_axis);
            // A unit quaternion has no component outside [-1, 1]. Keep
            // the original scalar path on exceptional inputs or NaNs.
            let one = Vec4::ONE;
            if !(x.abs().cmple(one) & y.abs().cmple(one) & z.abs().cmple(one) & w.abs().cmple(one)).all() {
                break;
            }

            let (x2, y2, z2) = (x + x, y + y, z + z);
            let (xx, xy, xz) = (x * x2, x * y2, x * z2);
            let (yy, yz, zz) = (y * y2, y * z2, z * z2);
            let (wx, wy, wz) = (w * x2, w * y2, w * z2);
            let a = Mat4::from_cols(Vec4::ONE - (yy + zz), xy + wz, xz - wy, Vec4::ZERO).transpose();
            let b = Mat4::from_cols(xy - wz, Vec4::ONE - (xx + zz), yz + wx, Vec4::ZERO).transpose();
            let c = Mat4::from_cols(xz + wy, yz - wx, Vec4::ONE - (xx + yy), Vec4::ZERO).transpose();
            for (i, (&(position, _), &s)) in poses.iter().zip(sizes).enumerate() {
                let t = Vec3::from(position).extend(1.0);
                emit(group * 4 + i, Mat4::from_cols(a.col(i) * s.x, b.col(i) * s.y, c.col(i) * s.z, t));
            }
            done = (group + 1) * 4;
        }
        for (j, (&(position, rotation), &scale)) in joints.iter().zip(scale).enumerate().skip(done) {
            emit(j, Mat4::from_scale_rotation_translation(scale, rotation, position.into()));
        }
    }

    /// Propagate in hierarchy order, then write in palette order. The frame
    /// can go straight to its destination without an intermediate Mat4 vec.
    fn for_each_world_matrix(
        &self,
        rot: &[Quat],
        pelvis_offset: Vec3,
        local_pos: &[Vec3],
        scale: &[Vec3],
        mut emit: impl FnMut(usize, Mat4),
    ) {
        let n = self.len();
        // The fast path applies the pelvis offset at the roots only. Keep the
        // general path for a parented pelvis, short inputs or partial hierarchies.
        let root_pelvis = self.parent.get(self.pelvis).is_none_or(Option::is_none);
        if root_pelvis && self.world_order.links.len() == n && local_pos.len() >= n && scale.len() >= n && rot.len() >= n {
            let mut joints = WORLD_JOINTS.take();
            joints.resize(n, (Vec3A::ZERO, Quat::IDENTITY));
            let scale = &scale[..n];
            self.propagate_full(&mut joints[..n], &rot[..n], pelvis_offset, &local_pos[..n], scale);
            Self::emit_world_matrices(&joints, scale, emit);
            WORLD_JOINTS.set(joints);
            return;
        }
        self.with_world_joints(&self.order, rot, pelvis_offset, local_pos, scale, |joints| {
            for (j, &transform) in joints.iter().enumerate() {
                emit(j, self.world_matrix(j, transform, scale));
            }
        });
    }

    #[inline]
    fn world_matrix(&self, j: usize, (position, rotation): (Vec3A, Quat), scale: &[Vec3]) -> Mat4 {
        let scale = scale.get(j).copied().unwrap_or(self.scale[j]);
        Mat4::from_scale_rotation_translation(scale, rotation, position.into())
    }

    /// Propagate a parent-first order containing every ancestor of the
    /// requested joints. A partial reader may only use those joints.
    #[inline]
    fn with_world_joints<T>(
        &self,
        order: &[usize],
        rot: &[Quat],
        pelvis_offset: Vec3,
        local_pos: &[Vec3],
        scale: &[Vec3],
        read: impl FnOnce(&[(Vec3A, Quat)]) -> T,
    ) -> T {
        let n = self.len();
        let mut joints = WORLD_JOINTS.take();
        joints.resize(n, (Vec3A::ZERO, Quat::IDENTITY));
        // Every parent precedes its children. Only a malformed hierarchy
        // can leave joints unvisited, in which case retain the old defaults.
        if self.order.len() != n {
            joints.fill((Vec3A::ZERO, Quat::IDENTITY));
        }
        for &j in order {
            let parent_scale = match self.parent[j] {
                Some(p) => scale.get(p).copied().unwrap_or(self.parent_scale[j]),
                None => self.parent_scale[j],
            };
            let mut lp = local_pos.get(j).copied().unwrap_or(self.local_pos[j]) * parent_scale;
            if j == self.pelvis {
                lp += pelvis_offset;
            }
            joints[j] = match self.parent[j] {
                Some(p) => {
                    let (position, rotation) = joints[p];
                    let position = Vec3::from(position) + rotation * lp;
                    (position.into(), (rotation * rot[j]).normalize())
                }
                None => (lp.into(), rot[j]),
            };
        }
        let result = read(&joints);
        WORLD_JOINTS.set(joints);
        result
    }
}

/// Rest skeleton of one avatar: joint positions and scales after its shape
/// and the joint offsets of the meshes it wears.
#[derive(Debug, Clone, PartialEq)]
pub struct SkeletonBase {
    pub local_pos: Vec<Vec3>,
    pub scale: Vec<Vec3>,
}

/// An animation with joint names resolved against the rig.
pub struct BoundAnim {
    pub anim: StoredAnimation,
    pub joints: Vec<Option<usize>>,
    /// Upper translation over the entire track, computed once when loading.
    /// Name tags use this envelope, never the current animation sample.
    position_top: Vec<Option<f32>>,
    /// The highest priority of its joints and itself (mMaxPriority): the
    /// strongest animation gives the hand pose.
    max_priority: i32,
    /// LLMotion::addJointState's mJointSignature: per joint driven, its
    /// position and rotation bits, `0xff >> (7 - priority)` when keyed.
    signature: Vec<(usize, [u8; 2])>,
    constraints: Vec<PelvisConstraint>,
}

/// How far a pelvis constraint may carry the body. The Legacy Viewer's sum has
/// no such limit and reaches 1e38 m; past any draw distance the result looks
/// the same, and this keeps the skin matrices usable.
const PELVIS_CONSTRAINT_REACH: f32 = 1.0e6;

/// The simple positional constraint of LLKeyframeMotion::applyConstraint: no
/// chain, on a pelvis with position keys. Its step each frame is resolved
/// when loading; both volumes hang from the pelvis, so it never changes.
#[derive(Clone, Copy)]
struct PelvisConstraint {
    step: Vec3,
    ease_in: (f32, f32),
    ease_out: (f32, f32),
}

/// `clamp_rescale` (indra/llmath/llmath.h).
fn clamp_rescale(t: f32, from: (f32, f32), to: (f32, f32)) -> f32 {
    if t <= from.0 {
        to.0
    } else if t >= from.1 {
        to.1
    } else {
        to.0 + (t - from.0) / (from.1 - from.0) * (to.1 - to.0)
    }
}

impl PelvisConstraint {
    /// Only what the pelvis-only branch of LLKeyframeMotion::applyConstraint
    /// handles with both volumes on the pelvis. Later: IK chains, plane and
    /// ground constraints.
    fn resolve(c: &aurora_assets::anim::Constraint, anim: &StoredAnimation, rig: &Rig) -> Option<Self> {
        let keyed = anim.joints.iter().any(|j| j.joint_name == "mPelvis" && !j.pos_keys.is_empty());
        if c.chain_length != 0 || c.constraint_type != 0 || !keyed {
            return None;
        }
        // LLAvatarJointCollisionVolume::getVolumePos below the pelvis.
        let point = |volume: &str, offset: Vec3| {
            let j = *rig.names.get(volume)?;
            (rig.parent[j] == Some(rig.pelvis)).then(|| rig.local_pos[j] + rig.local_rot[j] * (offset * rig.scale[j]))
        };
        let step = point(&c.target_volume, c.target_offset)? - point(&c.source_volume, c.source_offset)?;
        step.is_finite().then_some(Self {
            step,
            ease_in: (c.ease_in_start, c.ease_in_stop),
            ease_out: (c.ease_out_start, c.ease_out_stop),
        })
    }

    /// The constraint's own weight at a motion time, None outside its span.
    fn weight(&self, t: f32) -> Option<f32> {
        if t < self.ease_in.0 || t > self.ease_out.1 {
            return None;
        }
        Some(if self.ease_out.1 == 0.0 {
            1.0
        } else {
            clamp_rescale(t, self.ease_in, (0.0, 1.0)).min(clamp_rescale(t, self.ease_out, (1.0, 0.0)))
        })
    }
}

impl BoundAnim {
    /// With the constraints read from the file (`parse_animation_with_constraints`).
    pub fn with_constraints(mut self, constraints: &[aurora_assets::anim::Constraint], rig: &Rig) -> Self {
        self.constraints = constraints
            .iter()
            .filter_map(|c| PelvisConstraint::resolve(c, &self.anim, rig))
            .collect();
        self
    }

    pub fn bind(anim: impl Into<StoredAnimation>, rig: &Rig) -> BoundAnim {
        let anim = anim.into();
        let joints: Vec<Option<usize>> = anim.joints.iter().map(|j| rig.names.get(&j.joint_name).copied()).collect();
        let max_priority = anim.joints.iter().map(|j| j.priority).fold(anim.base_priority, i32::max);
        let signature = anim
            .joints
            .iter()
            .zip(&joints)
            .filter_map(|(jm, j)| {
                let priority = if jm.priority >= 0 { jm.priority } else { anim.base_priority };
                let bits = if priority < 0 { 0 } else { 0xffu8 >> (7 - priority.min(7)) };
                let keyed = |keys: bool| if keys { bits } else { 0 };
                j.map(|j| (j, [keyed(!jm.pos_keys.is_empty()), keyed(!jm.rot_keys.is_empty())]))
            })
            .collect();
        let position_top = anim
            .joints
            .iter()
            .map(|j| {
                j.pos_keys
                    .iter()
                    .filter(|k| k.position.is_finite())
                    .map(|k| k.position.z)
                    .reduce(f32::max)
            })
            .collect();
        BoundAnim {
            anim,
            joints,
            position_top,
            max_priority,
            signature,
            constraints: Vec::new(),
        }
    }
}

// ------------------------------------------------------------- motion control
//
// Port of LLMotionController / LLPoseBlender (indra/llcharacter, Linden
// Research, originally LGPL 2.1): motions ease in and out (cubic), a motion still
// loading starts on arrival (or catches up to its first known signal when opted
// in), a stopped motion keeps playing while it eases out, and a joint no motion
// drives keeps its last pose (never back to
// the T-pose: LLJointStateBlender::blendJointStates).

/// Most joint states blended per joint (JSB_NUM_JOINT_STATES).
const JOINT_STATES: usize = 6;

// Priority, weight, rotation, position and its upper bound, additive,
// older than the editing arm, rotation from native foot placement.
type JointState = (i32, f32, Option<Quat>, Option<(Vec3, f32)>, bool, bool, Option<Quat>);

/// Who gives the rotation of a joint state (`Controller::rot_owner`): a
/// motion, by its serial, or None for a default motion (head, eyes,
/// breathing).
type RotGiver = Option<u64>;

thread_local! {
    // Keep the joint lists' capacity across poses on each worker. Taking
    // the buffer leaves an empty one for a nested evaluation.
    static BLEND_STATES: std::cell::Cell<Vec<Vec<JointState>>> = const { std::cell::Cell::new(Vec::new()) };
    // Beside each state, who gives its rotation, kept in step with its
    // evictions.
    static BLEND_OWNERS: std::cell::Cell<Vec<Vec<Option<RotGiver>>>> = const { std::cell::Cell::new(Vec::new()) };
}

/// How long a joint a stopped motion left takes to go back to rest.
const RELEASE_EASE: f32 = 0.5;

fn cubic_step(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// LL nlerp: normalized linear blend on the shortest arc.
fn nlerp(t: f32, a: Quat, b: Quat) -> Quat {
    let b = if a.dot(b) < 0.0 { -b } else { b };
    (a * (1.0 - t) + b * t).normalize()
}

/// The rig joints whose blended rotation `m` gave in the last evaluation
/// (`Controller::rot_owner`).
fn owned_joints<'a>(owner: &'a [Option<u64>], m: &Motion) -> impl Iterator<Item = usize> + 'a {
    let serial = m.serial;
    owner.iter().enumerate().filter_map(move |(j, o)| (*o == Some(serial)).then_some(j))
}

struct Motion {
    id: Uuid,
    /// This playback's own number, unchanged for its life (a resume or a
    /// speed change re-anchors its activations): `Controller::rot_owner`.
    serial: u64,
    anim: Arc<BoundAnim>,
    /// Previous curve intervals belong to this playback, even when
    /// multiple avatars or motions share a single animation.
    joint_cursors: Vec<aurora_assets::anim::JointCursor>,
    /// Keyframe clock times, re-anchored when animation speed changes.
    activation: Instant,
    /// Loop phase and ease-in use this clock, independent of new sequences.
    continuous_activation: Instant,
    /// Real-time activations remain available to pointing and sync semantics.
    activation_real: Instant,
    continuous_activation_real: Instant,
    signal: PlayingAnimation,
    stop: Option<Instant>,
    /// Weight when the ease out began (mResidualWeight).
    residual: f32,
    weight: f32,
    /// Started by another motion (the expression an animation names), not
    /// by the simulator: it ends on its own.
    internal: bool,
    /// Stopped by the simulator (no longer in our list), not ended by
    /// itself: once eased out, the joints it leaves undriven go back to rest
    /// (`Controller::release`).
    released: bool,
    recovery: Option<legacy_grounding::Recovery>,
}

/// Maps wall time to a continuous animation timeline. Re-anchoring keeps the
/// current phase unchanged when a user changes playback speed.
#[derive(Clone, Copy)]
struct AnimationClock {
    real_anchor: Option<Instant>,
    animation_anchor: Option<Instant>,
    factor: f32,
}

impl Default for AnimationClock {
    fn default() -> Self {
        Self {
            real_anchor: None,
            animation_anchor: None,
            factor: 1.0,
        }
    }
}

impl AnimationClock {
    fn map(&self, real: Instant) -> Instant {
        let (Some(real_anchor), Some(animation_anchor)) = (self.real_anchor, self.animation_anchor) else {
            return real;
        };
        if real >= real_anchor {
            let elapsed = real.duration_since(real_anchor).as_secs_f64() * f64::from(self.factor);
            animation_anchor
                .checked_add(Duration::from_secs_f64(elapsed.min(1.0e12)))
                .unwrap_or(animation_anchor)
        } else {
            let elapsed = real_anchor.duration_since(real).as_secs_f64() * f64::from(self.factor);
            animation_anchor
                .checked_sub(Duration::from_secs_f64(elapsed.min(1.0e12)))
                .unwrap_or(animation_anchor)
        }
    }

    fn set_factor(&mut self, factor: f32, now: Instant) {
        let factor = factor.clamp(0.1, 2.0);
        if self.real_anchor.is_none() {
            self.real_anchor = Some(now);
            self.animation_anchor = Some(now);
        } else if (self.factor - factor).abs() > f32::EPSILON {
            let animation_now = self.map(now);
            self.real_anchor = Some(now);
            self.animation_anchor = Some(animation_now);
        }
        self.factor = factor;
    }
}

/// Advanced › Animation Speed steps (LLAdvancedAnimTenFaster / Slower):
/// 0.1..=2.0, rounded to one decimal so repeated steps never drift.
pub fn adjusted_animation_speed(speed: f32, change: f32) -> f32 {
    (((speed + change) * 10.0).round() / 10.0).clamp(0.1, 2.0)
}

/// The factor one skeleton plays at: Slow Motion Animations sets our avatar
/// to 0.2 (handleSlowMotionAnimation), every other one follows the global
/// speed. Unlike the Legacy Viewer, a later global step does not silently
/// undo a ticked Slow Motion, and unticking it returns our avatar to the
/// global speed where handleSlowMotionAnimation sets 1.0.
pub fn effective_animation_speed(speed: f32, slow_motion: bool, is_ours: bool) -> f32 {
    if slow_motion && is_ours { 0.2 } else { speed.clamp(0.1, 2.0) }
}

impl Motion {
    fn ease_in_weight(&self, now: Instant) -> f32 {
        let a = &self.anim.anim;
        let start = if a.looping { self.continuous_activation } else { self.activation };
        let elapsed = now.saturating_duration_since(start).as_secs_f64();
        let ease_in = legacy_grounding::ease_in(self.recovery, a.ease_in);
        if ease_in > 0.0 {
            aurora_assets::anim::cubic_step(elapsed / f64::from(ease_in))
        } else {
            1.0
        }
    }

    /// When it ends by itself, if it does: a one-shot at its authored end
    /// (as `Controller::advance_motions` stops it), a 0 s one-shot at once,
    /// a "loop" whose loop points run past its duration after one play.
    fn authored_end(&self) -> Option<Instant> {
        let a = &self.anim.anim;
        if !a.looping && a.duration > 0.0 {
            let duration = f64::from(a.duration);
            let ease_out_start = (duration - f64::from(a.ease_out)).max(0.0);
            let finish = if ease_out_start < f64::from(a.ease_in) {
                duration
            } else {
                ease_out_start
            };
            return Some(self.activation + Duration::from_secs_f64(finish));
        }
        if !a.looping {
            return Some(self.activation);
        }
        a.ends_after
            .map(|after| self.continuous_activation + Duration::from_secs_f64(f64::from(after)))
    }

    fn stop_at(&mut self, now: Instant) {
        if self.stop.is_none() {
            self.stop = Some(now);
            self.residual = self.ease_in_weight(self.fade_start(now));
        }
    }

    /// LLKeyframeMotion::setStopTime: preserve an authored post-loop tail,
    /// including a single held pose (loop_in == loop_out == 0).
    fn fade_start(&self, stop: Instant) -> Instant {
        let a = &self.anim.anim;
        if !a.looping || a.loop_out == a.duration {
            return stop;
        }
        let elapsed = stop.saturating_duration_since(self.continuous_activation).as_secs_f64();
        let span = f64::from(a.loop_out - a.loop_in);
        // fmod, as setStopTime: reversed loop points give a negative span
        let fraction = if span == 0.0 {
            0.0
        } else {
            (elapsed - f64::from(a.loop_in)) % span
        };
        let delay = (f64::from(a.duration - a.loop_in - a.ease_out) - fraction).max(0.0);
        stop.checked_add(Duration::from_secs_f64(delay)).unwrap_or(stop)
    }

    /// LLKeyframeMotion::onUpdate: a stopped loop advances from its current
    /// phase into the outro, without wrapping again.
    fn local_time(&self, now: Instant) -> f64 {
        let a = &self.anim.anim;
        let start = if a.looping { self.continuous_activation } else { self.activation };
        if let Some(stop) = self.stop.filter(|stop| a.looping && now >= *stop) {
            let phase = a.local_time(stop.saturating_duration_since(start).as_secs_f64());
            (phase + now.duration_since(stop).as_secs_f64()).min(f64::from(a.duration))
        } else {
            a.local_time(now.saturating_duration_since(start).as_secs_f64())
        }
    }
}

/// LiveMesh's elbow and knee bend (Avatar tab): our avatar's elbows and
/// knees turned on top of what it plays, or of its rest pose when `hold`,
/// to check how a rigged mesh in progress deforms. Drawn here only: nothing
/// is sent, animations and uploads are unchanged. The axes are those of the
/// mesh importer's test bend (`imports/mesh/preview.rs`). Aurora's own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PreviewBend {
    /// Degrees, 0..=150.
    pub elbows: f32,
    /// Degrees, 0..=150.
    pub knees: f32,
    /// The rest pose instead of the animations.
    pub hold: bool,
}

impl PreviewBend {
    /// The largest bend the sliders give, degrees.
    pub const MAX: f32 = 150.0;

    pub fn active(&self) -> bool {
        self.hold || self.elbows > 0.0 || self.knees > 0.0
    }

    /// The local rotations bent, or `None` when there is nothing to bend.
    pub fn apply(&self, rig: &Rig, rotations: &[Quat]) -> Option<Vec<Quat>> {
        if !self.active() {
            return None;
        }
        let mut out = if self.hold && rig.local_rot.len() == rotations.len() {
            rig.local_rot.clone()
        } else {
            rotations.to_vec()
        };
        let elbows = self.elbows.clamp(0.0, Self::MAX).to_radians();
        let knees = self.knees.clamp(0.0, Self::MAX).to_radians();
        for (name, turn) in [
            ("mElbowLeft", Quat::from_rotation_z(-elbows)),
            ("mElbowRight", Quat::from_rotation_z(elbows)),
            ("mKneeLeft", Quat::from_rotation_y(knees)),
            ("mKneeRight", Quat::from_rotation_y(knees)),
        ] {
            if let Some(rotation) = rig.names.get(name).and_then(|&joint| out.get_mut(joint)) {
                *rotation *= turn;
            }
        }
        Some(out)
    }
}

/// The change of a standing root's height when the joints of `base` move
/// by `delta` (animated positions, as `Controller::pos_delta` holds them):
/// the root sits half the body height minus the pelvis-to-foot length
/// below the agent's centre (LLVOAvatar::updateCharacter,
/// LLAvatarAppearance::computeBodySize). Zero for an empty `delta`.
fn animated_body_dz(rig: &Rig, base: &SkeletonBase, delta: &[Vec3]) -> f32 {
    if delta.len() != base.local_pos.len() || delta.iter().all(|d| *d == Vec3::ZERO) {
        return 0.0;
    }
    let below_centre = |local_pos: &[Vec3]| {
        let (pelvis_to_foot, height) = super::shape::body_size(rig, local_pos, &base.scale);
        0.5 * height - pelvis_to_foot
    };
    let animated: Vec<Vec3> = base.local_pos.iter().zip(delta).map(|(rest, d)| *rest + *d).collect();
    let dz = below_centre(&base.local_pos) - below_centre(&animated);
    if dz.is_finite() { dz } else { 0.0 }
}

/// Motions and held pose of one avatar (or animesh).
#[derive(Default)]
pub struct Controller {
    pub(super) poser: Option<(Arc<crate::ik_edit::poser::SubjectPose>, Mat4)>,
    pub(super) ik: super::ik::Pose,
    /// LLControlAvatar disables default head / eye motions.
    pub control: bool,
    pub(super) ground: Option<grounding::Frame>,
    pub(super) legacy_ground: Option<grounding::Frame>,
    /// Ownership is the saved option, never the availability of a support hit.
    pub(super) aurora_feet: bool,
    placement: grounding::Placement,
    /// Ground-sit height limit when its correction is on (ground_sit.rs):
    /// Dynamic ground sit, or our automatic ground hover.
    pub(super) sit_height: Option<f32>,
    /// Dynamic ground sit: the limbs fit the ground, and without
    /// `sit_server` the body height is drawn here too.
    pub(super) sit_limbs: bool,
    /// Our automatic ground hover: the height goes to the simulator.
    pub(super) sit_server: bool,
    /// Dynamic ground sit's experimental fits: hands, a raised knee, a
    /// lying back.
    pub(super) sit_experimental: bool,
    /// A ground sit's support frame when Aurora feet are off (`ground` is
    /// then None): for our automatic ground hover, and for Dynamic ground
    /// sit, which does not need foot placement.
    pub(super) sit_frame: Option<grounding::Frame>,
    sit: ground_sit::SitHeight,
    legacy_rot: Vec<Quat>,
    legacy_held: bool,
    ground_handoff: legacy_grounding::Handoff,
    ground_origin: Option<Vec3>,
    /// Opt-in receipt clock; the default keeps Legacy Viewer activation / pauses.
    synchronized: bool,
    /// Newest first (mActiveMotions, push_front).
    motions: Vec<Motion>,
    /// Signals already activated, including completed non-looping motions.
    /// A still-signaled one-shot must not restart automatically every frame.
    signals: HashMap<Uuid, PlayingAnimation>,
    preview_start: Option<(Option<Uuid>, Instant)>,
    /// Joint rotations of the last frame (None before the first one).
    rot: Vec<Quat>,
    /// Animated joint positions as offsets from the rest skeleton, held
    /// like the rotations (a shape change still moves them).
    pos_delta: Vec<Vec3>,
    /// The joints (and the pelvis) a playing motion set the position of in
    /// the last evaluation: the others hold what stopped motions left.
    pos_driven: Vec<bool>,
    pelvis_driven: bool,
    pelvis_offset: Option<Vec3>,
    /// The same held translations, using whole-track upper bounds for a
    /// stable upright height. Rotations and sampled bobbing never enter it.
    tag_pos_delta: Vec<f32>,
    tag_pelvis_offset: f32,
    /// What pelvis constraints added up to, under the root. Only the skin
    /// matrices receive it: the head, the eyes and the camera stay where the
    /// avatar stands, and the held pose comes back with the last constraint.
    constraint_pelvis: Vec3,
    /// How far the last evaluation moved the pelvis rest from the shaped
    /// base: `-pelvis_rest` while an animation keys the pelvis position
    /// (that key replaces a mesh pelvis override), zero otherwise. The
    /// body-part camera's still reference follows the same rule.
    pelvis_reference: Vec3,
    /// The animation list, by id, sequence and continuous start, as of the
    /// last body measurement (LLVOAvatar::mPlayingAnimations). The start
    /// tells a stop and a restart seen between two passes from an unchanged
    /// list: the Second Life viewer measures at both.
    size_signals: Vec<(Uuid, i32, Instant)>,
    /// `pos_delta` when that list last changed: the joint positions
    /// LLAvatarAppearance::computeBodySize reads at each animation start or
    /// stop (LLVOAvatar::processSingleAnimationStateChange), before the new
    /// list has posed a frame. Empty: the rest skeleton's.
    size_pos_delta: Vec<Vec3>,
    /// `body_size_dz` for the skeleton base it was measured on.
    size_dz: Option<(Arc<SkeletonBase>, f32)>,
    pub name_tag_height: Option<f32>,
    /// Look-at point (LookAtPoint): from the head to the target, in the
    /// avatar's root frame; None = look forward.
    pub look: Option<Vec3>,
    /// PointAtPoint in skeleton space, including the feet-origin offset.
    pub point: Option<Vec3>,
    pointing: pointing::Pointing,
    /// The look-at target was cleared: HEAD_ROT stops (eyes keep `look`).
    pub look_cleared: bool,
    /// The head, neck and eyes take the look-at over every animation
    /// (`LOOK_OVER_ANIMATIONS`): our avatar under the photo window's "Look
    /// at camera", so that an AO stand that keys the head does not hold it.
    /// Aurora's own; the torso keeps the animations' pose.
    pub look_over_animations: bool,
    /// Under `look_over_animations`, how much of the turn is left to the
    /// eyes: 0 the head faces the target (as far as it reaches), 1 the head
    /// keeps the animation's and only the eyes look, a side glance; ½ a
    /// three-quarter turn. The photo window's "Look intensity" (1 − it).
    pub look_glance: f32,
    /// LiveMesh's elbow and knee bend, on our avatar only.
    pub preview_bend: PreviewBend,
    /// `look_over_animations` as last logged, with the head's strongest
    /// animation priority.
    look_over_logged: bool,
    procedural: Procedural,
    /// Joints used by the procedural motions, as posed last frame
    /// (skeleton space).
    posed: LookJoints<(Quat, Vec3)>,
    last_eval: Option<Instant>,
    animation_clock: AnimationClock,
    /// Pose frozen since then (LLCharacter::requestPause).
    paused_at: Option<Instant>,
    paused_real_at: Option<Instant>,
    /// Default motion joint states of the last frame, held during a pause
    /// (LLMotionController::updateIdleActiveMotions does not run them).
    held_procedural: Vec<ProceduralState>,
    /// Joints a motion the simulator stopped left undriven, easing back to
    /// their rest rotation: the rotation they held when the ease began and
    /// when it began (`RELEASE_EASE`). Aurora's own, see `release_joints`.
    release: Vec<(usize, Option<(Quat, Instant)>)>,
    /// Per rig joint, the motion that gave the rotation the joint shows or
    /// holds, by `Motion::serial`: the one whose rotation came first in the
    /// last blend that had one (highest priority, newer first among equals,
    /// among the states the blend kept). Only that motion's removal
    /// releases the joint, so a one-shot that ended by itself on top keeps
    /// its held frame and a motion under it takes nothing away. None when
    /// that rotation is a default motion's (head, eyes, breathing). Kept
    /// through a pause, and while the blend has no rotation for the joint.
    rot_owner: Vec<Option<u64>>,
    /// The last `Motion::serial` given.
    motion_serial: u64,
    /// Sitting on an object: no body noise (LLVOAvatar::sitOnObject).
    pub sitting: bool,
    /// An aiming animation is signalled: no body noise either.
    aiming: bool,
    hands: default_motions::HandMotion,
    /// The live morph weights of the last frame (live_morphs.rs):
    /// expressions and hand poses.
    live_morphs: Vec<(i32, f32)>,
    /// The joint signature of the motions already updated this frame
    /// (LLMotionController::mJointSignature), position and rotation bits.
    joint_signature: Vec<[u8; 2]>,
}

/// A joint state of a default motion: (joint, priority, weight, local
/// rotation, additive).
type ProceduralState = (usize, i32, f32, Quat, bool);

/// Joints of LLHeadRotMotion and LLEyeMotion.
#[derive(Default, Clone, Copy)]
struct LookJoints<T> {
    pelvis: Option<T>,
    torso: Option<T>,
    neck: Option<T>,
    chest: Option<T>,
    head: Option<T>,
    eye_l: Option<T>,
    eye_r: Option<T>,
    alt_l: Option<T>,
    alt_r: Option<T>,
}

impl LookJoints<usize> {
    fn of(rig: &Rig) -> Self {
        let j = |n: &str| rig.names.get(n).copied();
        let neck = j("mNeck");
        LookJoints {
            pelvis: Some(rig.pelvis),
            torso: j("mTorso"),
            neck,
            chest: neck.and_then(|n| rig.parent[n]),
            head: j("mHead"),
            eye_l: j("mEyeLeft"),
            eye_r: j("mEyeRight"),
            alt_l: j("mFaceEyeAltLeft"),
            alt_r: j("mFaceEyeAltRight"),
        }
    }

    fn posed(self, palette: &[[[f32; 4]; 4]]) -> LookJoints<(Quat, Vec3)> {
        let pose = |j: Option<usize>| {
            let m = Mat4::from_cols_array_2d(palette.get(j?)?);
            let (_, r, t) = m.to_scale_rotation_translation();
            Some((r.normalize(), t))
        };
        LookJoints {
            pelvis: pose(self.pelvis),
            torso: pose(self.torso),
            neck: pose(self.neck),
            chest: pose(self.chest),
            head: pose(self.head),
            eye_l: pose(self.eye_l),
            eye_r: pose(self.eye_r),
            alt_l: pose(self.alt_l),
            alt_r: pose(self.alt_r),
        }
    }
}

/// Joint names used by every avatar's procedural motions and foot checks.
/// Resolve alongside the rig hierarchy; weights and priorities stay per pose.
#[derive(Default)]
pub(super) struct PoseJoints {
    look: LookJoints<usize>,
    pelvis: Option<usize>,
    legs: [[Option<usize>; 3]; 2],
    /// In shape::body_size order. This needs the named chest and pelvis,
    /// even if the look motion uses a different parent or fallback.
    pub(super) body: [Option<usize>; 10],
}

impl PoseJoints {
    fn of(rig: &Rig) -> Self {
        let joint = |name: &str| rig.names.get(name).copied();
        Self {
            look: LookJoints::of(rig),
            // Preserve a missing name even if rig.pelvis fell back to zero.
            pelvis: joint("mPelvis"),
            legs: [
                ["mHipLeft", "mKneeLeft", "mAnkleLeft"].map(joint),
                ["mHipRight", "mKneeRight", "mAnkleRight"].map(joint),
            ],
            body: [
                "mHipLeft",
                "mKneeLeft",
                "mAnkleLeft",
                "mFootLeft",
                "mSkull",
                "mHead",
                "mNeck",
                "mChest",
                "mTorso",
                "mPelvis",
            ]
            .map(joint),
        }
    }
}

/// Ease in / out of a procedural motion (LLMotionController weights).
#[derive(Default)]
struct Fade {
    on: bool,
    change: Option<Instant>,
    residual: f32,
    weight: f32,
}

impl Fade {
    fn update(&mut self, on: bool, now: Instant, ease: f32) -> f32 {
        if on != self.on || self.change.is_none() {
            self.on = on;
            self.change = Some(now);
            self.residual = self.weight;
        }
        let t = if ease > 0.0 {
            self.change.map(|c| now.duration_since(c).as_secs_f32()).unwrap_or(0.0) / ease
        } else {
            1.0
        };
        self.weight = if on {
            self.residual + (1.0 - self.residual) * cubic_step(t)
        } else {
            self.residual * cubic_step(1.0 - t)
        };
        self.weight
    }
}

/// State of the head and eye motions (LLHeadRotMotion, LLEyeMotion).
struct Procedural {
    head: Fade,
    eyes: Fade,
    torso: Quat,
    last_head: Quat,
    /// `natural_reach`, eased (REACH_BACK / REACH_AWAY_HALF_LIFE).
    reach: f32,
    jitter_at: Option<Instant>,
    jitter_time: f32,
    jitter_yaw: f32,
    jitter_pitch: f32,
    look_away_time: f32,
    look_away_yaw: f32,
    look_away_pitch: f32,
    rng: u32,
    /// Start of LLBreatheMotionRot (the avatar's first frame).
    breathe_start: Option<Instant>,
    /// Start of LLBodyNoiseMotion, None while it is stopped.
    noise_start: Option<Instant>,
}

impl Default for Procedural {
    fn default() -> Self {
        let b = Uuid::new_v4();
        let seed = u32::from_le_bytes([b.as_bytes()[0], b.as_bytes()[1], b.as_bytes()[2], b.as_bytes()[3]]);
        Procedural {
            head: Fade::default(),
            eyes: Fade::default(),
            torso: Quat::IDENTITY,
            last_head: Quat::IDENTITY,
            reach: 1.0,
            jitter_at: None,
            jitter_time: 0.0,
            jitter_yaw: 0.0,
            jitter_pitch: 0.0,
            look_away_time: 0.0,
            look_away_yaw: 0.0,
            look_away_pitch: 0.0,
            rng: seed | 1,
            breathe_start: None,
            noise_start: None,
        }
    }
}

impl Procedural {
    /// ll_frand(x): uniform in [0, x).
    fn frand(&mut self, x: f32) -> f32 {
        // xorshift32
        let mut r = self.rng;
        r ^= r << 13;
        r ^= r >> 17;
        r ^= r << 5;
        self.rng = r;
        (r >> 8) as f32 / (1u32 << 24) as f32 * x
    }

    /// Eye jitter and looking away (LLEyeMotion::onUpdate).
    fn jitter(&mut self, now: Instant) {
        let elapsed = self.jitter_at.map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(f32::MAX);
        if elapsed > self.jitter_time {
            self.jitter_time = EYE_JITTER_MIN_TIME + self.frand(EYE_JITTER_MAX_TIME - EYE_JITTER_MIN_TIME);
            self.jitter_yaw = (self.frand(2.0) - 1.0) * EYE_JITTER_MAX_YAW;
            self.jitter_pitch = (self.frand(2.0) - 1.0) * EYE_JITTER_MAX_PITCH;
            if elapsed < f32::MAX {
                self.look_away_time -= elapsed.max(0.0);
            }
            self.jitter_at = Some(now);
        } else if elapsed > self.look_away_time {
            if self.look_away_yaw == 0.0 && self.look_away_pitch == 0.0 {
                self.look_away_yaw = (self.frand(2.0) - 1.0) * EYE_LOOK_AWAY_MAX_YAW;
                self.look_away_pitch = (self.frand(2.0) - 1.0) * EYE_LOOK_AWAY_MAX_PITCH;
                self.look_away_time = EYE_LOOK_BACK_MIN_TIME + self.frand(EYE_LOOK_BACK_MAX_TIME - EYE_LOOK_BACK_MIN_TIME);
            } else {
                self.look_away_yaw = 0.0;
                self.look_away_pitch = 0.0;
                self.look_away_time = EYE_LOOK_AWAY_MIN_TIME + self.frand(EYE_LOOK_AWAY_MAX_TIME - EYE_LOOK_AWAY_MIN_TIME);
            }
            self.jitter_at = Some(now);
        }
    }
}

// LLHeadRotMotion / LLEyeMotion constants (llheadrotmotion.cpp)
const TORSO_LAG: f32 = 0.35;
const NECK_LAG: f32 = 0.5;
const HEAD_LOOKAT_LAG_HALF_LIFE: f32 = 0.15;
const TORSO_LOOKAT_LAG_HALF_LIFE: f32 = 0.27;
const HEAD_ROTATION_CONSTRAINT: f32 = 0.8 * std::f32::consts::FRAC_PI_2;
const MIN_HEAD_LOOKAT_DISTANCE: f32 = 0.3;
const EYE_JITTER_MIN_TIME: f32 = 0.3;
const EYE_JITTER_MAX_TIME: f32 = 2.5;
const EYE_JITTER_MAX_YAW: f32 = 0.08;
const EYE_JITTER_MAX_PITCH: f32 = 0.015;
const EYE_LOOK_AWAY_MIN_TIME: f32 = 5.0;
const EYE_LOOK_AWAY_MAX_TIME: f32 = 15.0;
const EYE_LOOK_BACK_MIN_TIME: f32 = 1.0;
const EYE_LOOK_BACK_MAX_TIME: f32 = 5.0;
const EYE_LOOK_AWAY_MAX_YAW: f32 = 0.15;
const EYE_LOOK_AWAY_MAX_PITCH: f32 = 0.12;
const EYE_ROT_LIMIT_ANGLE: f32 = 0.3 * std::f32::consts::FRAC_PI_2;
/// HEAD_ROT and EYE ease in / out (s), both MEDIUM_PRIORITY.
const HEAD_ROT_EASE: f32 = 1.0;
const EYE_EASE: f32 = 0.5;
const MEDIUM_PRIORITY: i32 = 1;
/// LLBodyNoiseMotion's priority.
const HIGH_PRIORITY: i32 = 2;
/// Above any animation's priority: the head and eyes under
/// `look_over_animations`. LLKeyframeMotion::deserialize brings a base
/// priority back under ADDITIVE_PRIORITY but takes a joint's own priority
/// as the file has it, so a joint may key 7 or more (an AO stand did).
const LOOK_OVER_ANIMATIONS: i32 = i32::MAX;

/// LLSmoothInterpolation::getInterpolant.
fn interpolant(dt: f32, half_life: f32) -> f32 {
    (1.0 - 2f32.powf(-dt / half_life)).clamp(0.0, 1.0)
}

/// How far a look-at target, as a rotation from the chest (`rel`), is
/// within a natural turn of the neck: 1 up to `NATURAL_REACH.0` off the
/// chest's front, 0 from `NATURAL_REACH.1` on, smooth between. Aurora's own,
/// for `look_over_animations`: past it the head goes back to the
/// animation's instead of staring behind the body.
fn natural_reach(rel: Quat) -> f32 {
    let f = rel * Vec3::X;
    let angle = f.x.clamp(-1.0, 1.0).acos();
    let (from, to) = (NATURAL_REACH.0.to_radians(), NATURAL_REACH.1.to_radians());
    let t = ((angle - from) / (to - from)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// Degrees off the chest's front where the look over the animations starts
/// to give up, and where it has (`natural_reach`).
const NATURAL_REACH: (f32, f32) = (70.0, 110.0);
/// Over the animations, how fast the head takes the target back as it
/// comes into reach and gives it up as it leaves (half-lives, s): a body
/// that turns quickly would otherwise snap the head round with it.
const REACH_BACK_HALF_LIFE: f32 = 0.35;
const REACH_AWAY_HALF_LIFE: f32 = 0.15;
/// Over the animations, the head's lag behind its target (half-life, s):
/// a deliberate look at the lens, gentler than HEAD_LOOKAT_LAG_HALF_LIFE.
const OVER_HEAD_LAG_HALF_LIFE: f32 = 0.3;

/// LLQuaternion::constrain: limit a rotation to `angle`.
fn constrain(q: Quat, angle: f32) -> Quat {
    let q = if q.w < 0.0 { -q } else { q };
    let c = (angle * 0.5).cos();
    if q.w >= c {
        return q;
    }
    let v = Vec3::new(q.x, q.y, q.z).normalize_or_zero() * (angle * 0.5).sin();
    Quat::from_xyzw(v.x, v.y, v.z, c)
}

/// Between the eyes of mHead in the default skeleton (mEyeLeft / mEyeRight
/// at x 0.098, z 0.079, avatar_skeleton.xml).
const EYES_FROM_HEAD: Vec3 = Vec3::new(0.098, 0.0, 0.079);

/// The point between the eyes: the system eyes (mEyeLeft / mEyeRight), or
/// the Bento ones (mFaceEyeAlt*) when a mesh head has moved them away from
/// the system eyes (both pairs stand at the same place in the default
/// skeleton, and LLHeadRotMotion turns both); without eyes, mHead with
/// the default offset.
fn eyes_between(eyes: Option<(Vec3, Vec3)>, alt: Option<(Vec3, Vec3)>, head: Option<(Quat, Vec3)>) -> Option<Vec3> {
    eye_pair(eyes, alt)
        .map(|(l, r)| (l + r) * 0.5)
        .or_else(|| head.map(|(r, p)| p + r * EYES_FROM_HEAD))
}

/// The pair of eyes `eyes_between` goes by, left then right: the Bento
/// ones when a mesh head has moved them away from the system eyes.
fn eye_pair(eyes: Option<(Vec3, Vec3)>, alt: Option<(Vec3, Vec3)>) -> Option<(Vec3, Vec3)> {
    let mid = |(l, r): (Vec3, Vec3)| (l + r) * 0.5;
    match (eyes, alt) {
        (Some(e), Some(a)) if mid(a).distance(mid(e)) > 0.005 => Some(a),
        (Some(e), _) => Some(e),
        (None, a) => a,
    }
}

/// The mouselook camera's eye point: the left system eye (mEyeLeft),
/// whatever the right one and the Bento ones do; without it, mHead with the
/// default offset. Port of LLVOAvatar::updateHeadOffset
/// (indra/newview/llvoavatar.cpp), which reads mEyeLeftp alone ("just grab
/// one of the eyes"), and LLAgentCamera::calcCameraPositionTargetGlobal
/// (llagentcamera.cpp), which puts the mouselook camera at that
/// mHeadOffset. A vehicle's sit animation that moves only the system eye
/// (to a periscope, a conning tower) takes the camera with it, while the
/// head and its Bento eyes stay in the hull (#4606).
fn camera_eye(left: Option<Vec3>, head: Option<(Quat, Vec3)>) -> Option<Vec3> {
    left.or_else(|| head.map(|(r, p)| p + r * EYES_FROM_HEAD))
}

/// Rotation facing `dir` with Z up (LLQuaternion(at, left, up)).
fn facing(dir: Vec3) -> Option<Quat> {
    let left = Vec3::Z.cross(dir).normalize_or_zero();
    if left == Vec3::ZERO {
        return None;
    }
    let up = dir.cross(left);
    Some(Quat::from_mat3(&Mat3::from_cols(dir, left, up)).normalize())
}

impl Controller {
    /// The frame the scene's ground query casts in for this avatar: foot
    /// placement's, or its ground sit's when foot placement has none (the
    /// automatic ground hover, Dynamic ground sit without Aurora feet).
    pub(super) fn support_frame(&self) -> Option<grounding::Frame> {
        self.ground.or(self.sit_frame)
    }

    /// The last completed ground-sit solve: its count and the height change
    /// it asks, for the automatic ground hover.
    pub(crate) fn ground_sit_solution(&self) -> Option<(u64, f32)> {
        self.sit.solution()
    }

    /// Dev Toolbox J9: the motions playing, newest first, with their local
    /// time (s) and blend weight.
    pub(crate) fn playing(&self, now: Instant) -> Vec<(Uuid, Arc<BoundAnim>, f64, f32)> {
        let now = self.paused_at.unwrap_or_else(|| self.animation_clock.map(now));
        self.motions
            .iter()
            .map(|m| (m.id, m.anim.clone(), m.local_time(now), m.weight))
            .collect()
    }

    /// Dev Toolbox J9: the last frame's local rotations, animated position
    /// offsets from the rest skeleton (empty before the first), and the
    /// pelvis's animated position under the root (kept apart).
    pub(crate) fn held_pose(&self) -> (&[Quat], &[Vec3], Option<Vec3>) {
        (&self.rot, &self.pos_delta, self.pelvis_offset)
    }

    /// Apply Preferences › Aurora › Animations without restarting live loops.
    /// Enabling catches up to the known phase; disabling keeps the current phase
    /// and uses the Legacy Viewer clock for subsequent starts and pauses.
    pub fn set_synchronized(&mut self, synchronized: bool) {
        if synchronized && !self.synchronized {
            for m in &mut self.motions {
                if m.stop.is_none() && !m.internal && !self.preview_start.is_some_and(|(target, _)| target.is_none_or(|id| id == m.id)) {
                    m.activation = self.animation_clock.map(m.signal.sequence_start);
                    m.continuous_activation = self.animation_clock.map(m.signal.continuous_start);
                    m.activation_real = m.signal.sequence_start;
                    m.continuous_activation_real = m.signal.continuous_start;
                }
            }
        }
        self.synchronized = synchronized;
    }

    /// Set the keyframe clock rate without changing the current animation phase.
    /// An import preview follows its own timeline, so it plays at 1.0.
    pub fn set_time_factor(&mut self, factor: f32, now: Instant) {
        let factor = if self.preview_start.is_some() { 1.0 } else { factor };
        self.animation_clock.set_factor(factor, now);
    }

    /// Motions playing (`avatar summary`, AURORA_PROFILE).
    pub fn motion_count(&self) -> usize {
        self.motions.len()
    }

    /// Freeze the last local pose for appearance hints; shape deltas are still
    /// applied independently when each hint is built.
    pub fn preview_pose(&self) -> (Vec<Quat>, Vec<Vec3>) {
        (self.rot.clone(), self.pos_delta.clone())
    }
    pub fn for_control_avatar() -> Self {
        Self {
            control: true,
            ..Default::default()
        }
    }
    /// FSToolsResyncAnimations (indra/newview/llviewermenu.cpp): stop and
    /// reactivate playing motions locally at one shared instant. Keep the
    /// receipt signals so the next sync does not undo the explicit restart.
    /// Stopped motions and completed one-shots must not be resurrected.
    pub fn resync_animations(&mut self, now: Instant) {
        let now_anim = if self.synchronized {
            self.animation_clock.map(now)
        } else {
            self.paused_at.unwrap_or(self.animation_clock.map(now))
        };
        let preview = self.preview_start;
        for motion in self
            .motions
            .iter_mut()
            .filter(|m| !m.internal && m.stop.is_none() && !preview.is_some_and(|(target, _)| target.is_none_or(|id| id == m.id)))
        {
            motion.activation = now_anim;
            motion.continuous_activation = now_anim;
            motion.activation_real = now;
            motion.continuous_activation_real = now;
            motion.weight = 0.0;
            motion.residual = 0.0;
            motion.recovery = None;
        }
        self.last_eval = None;
    }

    /// The joint positions held from motions that stopped (a deformer keeps
    /// the avatar deformed), as offsets from the rest skeleton, and the
    /// pelvis's: None where a playing motion sets the position now (a sit,
    /// a walk's bob), which is that motion's and not a held one.
    pub(crate) fn held_positions(&self) -> (Vec<Option<Vec3>>, Option<Vec3>) {
        let positions = self
            .pos_delta
            .iter()
            .enumerate()
            .map(|(j, p)| (!self.pos_driven.get(j).copied().unwrap_or(false)).then_some(*p))
            .collect();
        (positions, self.pelvis_offset.filter(|_| !self.pelvis_driven))
    }

    /// Take another avatar's held joint positions (the AO window's preview
    /// copy takes ours: our deformers shape it too); the joints `positions`
    /// leaves None keep their own. A joint one of this controller's motions
    /// drives gets its own position at the next frame. Nothing is taken
    /// until both have posed the same skeleton (the poses are indexed by
    /// joint).
    pub(crate) fn hold_positions(&mut self, (positions, pelvis): (&[Option<Vec3>], Option<Vec3>)) {
        if positions.len() != self.pos_delta.len() {
            return;
        }
        for (held, taken) in self.pos_delta.iter_mut().zip(positions) {
            if let Some(taken) = taken {
                *held = *taken;
            }
        }
        if pelvis.is_some() {
            self.pelvis_offset = pelvis;
        }
    }

    /// Forget the held pose (LLVOAvatar::resetSkeleton): a joint no motion
    /// drives keeps the rotation and position the last motion gave it, which
    /// is how an avatar stays deformed after a pose or a mesh animation
    /// stopped. The next frame starts again from the rest skeleton.
    /// `animations`: also LLMotionController::flushAllMotions, which restarts
    /// the active motions at the time they had reached; motions easing out
    /// are dropped instead (restarted, they would never be stopped again).
    pub fn reset_pose(&mut self, animations: bool) {
        self.rot.clear();
        self.release.clear();
        self.rot_owner.clear();
        self.pos_delta.clear();
        self.tag_pos_delta.clear();
        self.pos_driven.clear();
        self.pelvis_driven = false;
        self.pelvis_offset = None;
        self.tag_pelvis_offset = 0.0;
        self.constraint_pelvis = Vec3::ZERO;
        // resetSkeleton measures the body again on the rebuilt rest skeleton
        // (updateVisualParams, updateAttachmentOverrides -> computeBodySize)
        self.size_pos_delta.clear();
        self.size_dz = None;
        self.last_eval = None;
        self.placement = grounding::Placement::default();
        self.sit = ground_sit::SitHeight::default();
        self.legacy_rot.clear();
        self.legacy_held = false;
        self.ground_handoff = legacy_grounding::Handoff::default();
        self.ground_origin = None;
        if animations {
            self.motions.retain(|m| m.stop.is_none());
        }
    }

    /// #6796, a deliberate difference from the Second Life viewer, Firestorm
    /// and Alchemy: LLJointStateBlender::blendJointStates
    /// (indra/llcharacter/llpose.cpp) leaves a joint no motion drives where
    /// the last one put it, so a sit's bent spine (the Bento mSpine joints,
    /// which a stand rarely keys) stays bent once the sit stops, and the
    /// avatar stands hunched until a skeleton reset. Here the joints of a
    /// motion the simulator stopped that nothing drives any more ease back
    /// to their rest rotation over `RELEASE_EASE`. A one-shot that ended by
    /// itself is not released: its last frame stays held, as hand and face
    /// pose HUDs expect. A motion that drives the joint again takes it over.
    fn release_joints(&mut self, rig: &Rig, states: &[Vec<JointState>], now: Instant) {
        if self.release.is_empty() {
            return;
        }
        let (rot, legacy, rest) = (&mut self.rot, &mut self.legacy_rot, &rig.local_rot);
        self.release.retain_mut(|(j, from)| {
            let j = *j;
            let (Some(r), Some(&target)) = (rot.get_mut(j), rest.get(j)) else {
                return false;
            };
            // a motion that turns it takes it over; a position-only or
            // additive one leaves the held rotation to the release
            if states.get(j).is_some_and(|s| s.iter().any(|state| state.2.is_some() && !state.4)) {
                return false;
            }
            let (start_rot, start) = *from.get_or_insert((*r, now));
            let t = cubic_step(now.saturating_duration_since(start).as_secs_f32() / RELEASE_EASE);
            *r = nlerp(t, start_rot, target);
            // (a joint no state drives mirrors the held one there too)
            if let Some(l) = legacy.get_mut(j) {
                *l = *r;
            }
            t < 1.0
        });
    }

    /// Freeze the displayed pose for editing (LLCharacter::requestPause).
    /// The synchronized mode catches up on release; Legacy suspends playback
    /// like LLMotionController::pauseAllMotions.
    /// An import preview drives its own clock and is never paused.
    pub fn set_paused(&mut self, paused: bool, now: Instant) {
        let paused = paused && self.preview_start.is_none();
        let animation_now = self.animation_clock.map(now);
        match (self.paused_at, paused) {
            (None, true) => {
                self.paused_at = Some(animation_now);
                self.paused_real_at = Some(now);
            }
            (Some(at), false) => {
                self.paused_at = None;
                let real_at = self.paused_real_at.take().unwrap_or(now);
                let duration = animation_now.saturating_duration_since(at);
                let real_duration = now.saturating_duration_since(real_at);
                if !self.synchronized {
                    for m in &mut self.motions {
                        m.activation += duration;
                        m.continuous_activation += duration;
                        m.stop = m.stop.map(|stop| stop + duration);
                        m.activation_real += real_duration;
                        m.continuous_activation_real += real_duration;
                    }
                    // a release under way resumes where it paused
                    for (_, from) in &mut self.release {
                        if let Some((_, start)) = from {
                            *start += duration;
                        }
                    }
                }
                self.resume_procedural(real_duration);
            }
            _ => {}
        }
    }

    /// Head/eye interpolation resumes smoothly in either playback mode.
    fn resume_procedural(&mut self, d: Duration) {
        let pr = &mut self.procedural;
        for fade in [&mut pr.head, &mut pr.eyes] {
            fade.change = fade.change.map(|c| c + d);
        }
        pr.jitter_at = pr.jitter_at.map(|t| t + d);
        pr.breathe_start = pr.breathe_start.map(|t| t + d);
        pr.noise_start = pr.noise_start.map(|t| t + d);
        self.last_eval = self.last_eval.map(|t| t + d);
        self.placement.resume(d);
        self.sit.resume(d);
        self.ground_handoff.resume(d);
        self.pointing.resume(d);
    }

    /// Where `joint` stands with no animation, by the rule the last
    /// evaluation placed the pelvis: `neutral` is the shaped base skeleton
    /// with no animation (`Rig::world_with` at rest, as joint positions). An
    /// animation that keys the pelvis position sets it absolutely, dropping a
    /// mesh pelvis override (LLJointStateBlender::blendJointStates), so the
    /// pelvis and everything under it moves by `pelvis_reference`.
    pub fn still_joint(&self, rig: &Rig, neutral: &[Vec3], joint: usize) -> Option<Vec3> {
        let mut under_pelvis = false;
        let mut j = Some(joint);
        while let Some(at) = j {
            if at == rig.pelvis {
                under_pelvis = true;
                break;
            }
            j = rig.parent.get(at).copied().flatten();
        }
        let still = *neutral.get(joint)?;
        Some(if under_pelvis { still + self.pelvis_reference } else { still })
    }

    /// Skeleton-space position of the head as posed last frame.
    pub fn head_pos(&self) -> Option<Vec3> {
        self.posed.head.map(|h| h.1)
    }

    /// Skeleton-space rotation of the head as posed last frame.
    pub fn head_rot(&self) -> Option<Quat> {
        self.posed.head.map(|h| h.0)
    }

    /// Skeleton-space places of the two eyes as posed last frame, left
    /// then right (`eye_pair`): the joints the eyeballs turn about.
    pub fn eyes_each(&self) -> Option<(Vec3, Vec3)> {
        let p = &self.posed;
        let pair = |l: Option<(Quat, Vec3)>, r: Option<(Quat, Vec3)>| Some((l?.1, r?.1));
        eye_pair(pair(p.eye_l, p.eye_r), pair(p.alt_l, p.alt_r))
    }

    /// Skeleton-space point between the eyes as posed last frame
    /// (`eyes_between`), for the look-at line.
    pub fn eyes_pos(&self) -> Option<Vec3> {
        let p = &self.posed;
        let pair = |l: Option<(Quat, Vec3)>, r: Option<(Quat, Vec3)>| Some((l?.1, r?.1));
        eyes_between(pair(p.eye_l, p.eye_r), pair(p.alt_l, p.alt_r), p.head)
    }

    /// Skeleton-space eye point of the mouselook camera as posed last
    /// frame: the left system eye (`camera_eye`).
    pub fn camera_eye_pos(&self) -> Option<Vec3> {
        camera_eye(self.posed.eye_l.map(|e| e.1), self.posed.head)
    }

    /// The live morph weights of the last frame: the expressions and hand
    /// poses, as differences from the weights baked into the shape.
    pub fn live_morphs(&self) -> &[(i32, f32)] {
        &self.live_morphs
    }

    /// Joint states of the default motions for this frame: head and eyes,
    /// breathing and body noise.
    fn procedural(&mut self, rig: &Rig, base: Option<&SkeletonBase>, j: &LookJoints<usize>, now: Instant) {
        let dt = self.last_eval.map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(0.0).min(1.0);
        self.last_eval = Some(now);
        let out = &mut self.held_procedural;
        out.clear();
        let p = &self.posed;
        let pr = &mut self.procedural;
        let look_priority = if self.look_over_animations {
            LOOK_OVER_ANIMATIONS
        } else {
            MEDIUM_PRIORITY
        };
        let head_w = pr.head.update(!self.look_cleared, now, HEAD_ROT_EASE);
        let eye_w = pr.eyes.update(true, now, EYE_EASE);
        // how far the target is within a natural reach (1) or out of it (0),
        // over the animations only (`natural_reach`)
        let mut reach = 1.0;
        // LLHeadRotMotion::onUpdate (in the root frame)
        if head_w > 0.0 {
            let target = match self.look {
                Some(look) => {
                    let dist = look.length();
                    if dist < MIN_HEAD_LOOKAT_DISTANCE {
                        p.pelvis.map(|x| x.0).unwrap_or(Quat::IDENTITY)
                    } else {
                        let mut dir = look / dist;
                        if Vec3::Z.cross(dir).length_squared() < 0.15 {
                            // near vertical: lean toward the front
                            dir = dir.lerp(Vec3::X, 0.4).normalize_or(Vec3::X);
                        }
                        facing(dir).unwrap_or(Quat::IDENTITY)
                    }
                }
                None => Quat::IDENTITY,
            };
            // over the animations, the reach is the body's as the
            // animation poses it (the chest), not the root's: a stand that
            // turns the body would otherwise leave the head twisted round
            let chest_rot = p.chest.map(|c| c.0).filter(|_| self.look_over_animations);
            let head_local = match chest_rot {
                Some(chest) => {
                    let rel = chest.inverse() * target;
                    let wanted = natural_reach(rel);
                    let half_life = if wanted > pr.reach {
                        REACH_BACK_HALF_LIFE
                    } else {
                        REACH_AWAY_HALF_LIFE
                    };
                    pr.reach += (wanted - pr.reach) * interpolant(dt, half_life);
                    reach = pr.reach;
                    chest * constrain(rel, HEAD_ROTATION_CONSTRAINT)
                }
                None => {
                    pr.reach = 1.0;
                    constrain(target, HEAD_ROTATION_CONSTRAINT)
                }
            };
            let torso_target = nlerp(TORSO_LAG, Quat::IDENTITY, head_local);
            pr.torso = nlerp(interpolant(dt, TORSO_LOOKAT_LAG_HALF_LIFE), pr.torso, torso_target);
            let lag = if chest_rot.is_some() {
                OVER_HEAD_LAG_HALF_LIFE
            } else {
                HEAD_LOOKAT_LAG_HALF_LIFE
            };
            pr.last_head = nlerp(interpolant(dt, lag), pr.last_head, head_local);
            if let Some(t) = j.torso {
                out.push((t, MEDIUM_PRIORITY, head_w, pr.torso, false));
            }
            if let (Some(neck), Some(head), Some(chest)) = (j.neck, j.head, p.chest) {
                // what is left after the chest, half to the neck, half to the head
                let mut h = chest.0.inverse() * pr.last_head;
                if chest_rot.is_some() {
                    // the lag must not carry it past the reach while the
                    // body turns; out of reach, back to the animation's head
                    let turn = reach * (1.0 - self.look_glance.clamp(0.0, 1.0));
                    h = nlerp(turn, Quat::IDENTITY, constrain(h, HEAD_ROTATION_CONSTRAINT));
                }
                let half = nlerp(NECK_LAG, Quat::IDENTITY, h);
                out.push((neck, look_priority, head_w * reach, half, false));
                out.push((head, look_priority, head_w * reach, half, false));
            }
        }
        // LLEyeMotion::onUpdate
        if eye_w > 0.0 {
            pr.jitter(now);
            let head_rot = p.head.map(|h| h.0).unwrap_or(Quat::IDENTITY);
            for (l, r, pl, pp) in [(j.eye_l, j.eye_r, p.eye_l, p.eye_r), (j.alt_l, j.alt_r, p.alt_l, p.alt_r)] {
                let (Some(l), Some(r)) = (l, r) else {
                    continue;
                };
                let mut rot = Quat::IDENTITY;
                let mut vergence = 0.0;
                let target = self.look.and_then(|look| {
                    let dist = look.length();
                    Some((facing(look / dist.max(1e-4))?, dist))
                });
                if let Some((tq, dist)) = target {
                    // eye rotation in the head frame, without roll, limited
                    let local = head_rot.inverse() * tq;
                    let f = local * Vec3::X;
                    let yaw = f.y.atan2(f.x);
                    let pitch = (-f.z).atan2((f.x * f.x + f.y * f.y).sqrt());
                    rot = constrain(Quat::from_rotation_z(yaw) * Quat::from_rotation_y(pitch), EYE_ROT_LIMIT_ANGLE);
                    let iod = match (pl, pp) {
                        (Some(a), Some(b)) => a.1.distance(b.1),
                        _ => 0.064,
                    };
                    vergence = (-(iod * 0.5).atan2(dist)).clamp(-std::f32::consts::FRAC_PI_2, 0.0);
                }
                // foveal offset
                vergence += 4f32.to_radians();
                let jitter = if vergence > -0.05 {
                    Quat::from_rotation_z(pr.jitter_yaw + pr.look_away_yaw) * Quat::from_rotation_y(pr.jitter_pitch + pr.look_away_pitch)
                } else {
                    Quat::IDENTITY
                };
                let vq = if target.is_some() {
                    Quat::from_rotation_z(vergence)
                } else {
                    Quat::IDENTITY
                };
                if self.look_over_animations {
                    // out of reach, the eyes come back ahead with the head
                    rot = nlerp(reach, Quat::IDENTITY, rot);
                }
                out.push((l, look_priority, eye_w, rot * jitter * vq, false));
                out.push((r, look_priority, eye_w, rot * jitter * vq.inverse(), false));
            }
        }
        // LLBreatheMotionRot (MEDIUM_PRIORITY, normal blend), from the
        // avatar's first frame. Deliberate difference: it never stops for a
        // small avatar on screen (MIN_REQUIRED_PIXEL_AREA_BREATHE), a cost
        // the GPU skinning does not have.
        let breathe = now.saturating_duration_since(*pr.breathe_start.get_or_insert(now)).as_secs_f32();
        if let Some(chest) = j.chest {
            out.push((chest, MEDIUM_PRIORITY, 1.0, default_motions::breathe(breathe), false));
        }
        // LLBodyNoiseMotion (HIGH_PRIORITY, additive), stopped while
        // sitting on an object or aiming (LLVOAvatar::sitOnObject,
        // processAnimationStateChanges); it starts again from its beginning
        if self.sitting || self.aiming {
            pr.noise_start = None;
        } else if let Some(torso) = j.torso {
            let t = now.saturating_duration_since(*pr.noise_start.get_or_insert(now)).as_secs_f32();
            out.push((torso, HIGH_PRIORITY, 1.0, default_motions::body_noise(t), true));
        }
        out.extend(self.pointing.states(
            rig,
            pointing::Frame {
                rotations: &self.rot,
                position_delta: &self.pos_delta,
                pelvis: self.pelvis_offset.unwrap_or(Vec3::ZERO),
                base,
                point: self.point,
                look: self.look,
                aiming: self.aiming,
            },
            now,
            dt,
        ));
    }

    /// Import preview clocks override the first known signal. Seeking restarts
    /// only the preview, without touching server state.
    pub fn set_preview_clock(&mut self, clock: Option<(Option<Uuid>, Instant)>) {
        if self.preview_start == clock {
            return;
        }
        if let Some((target, _)) = clock {
            self.motions.retain(|m| target.is_some_and(|id| m.id != id));
            self.signals.retain(|id, _| target.is_some_and(|target| *id != target));
        }
        self.preview_start = clock;
    }

    /// Avatar playback follows LLVOAvatar::remapMotionID while retaining the
    /// original signal identities for AO state, stops and diagnostics.
    pub(super) fn sync_avatar(
        &mut self,
        playing: &[PlayingAnimation],
        male: bool,
        now: Instant,
        mut get: impl FnMut(&Uuid) -> Option<Arc<BoundAnim>>,
    ) -> Vec<Uuid> {
        // A shape's sex may change while its gait stays signalled. Swap the
        // loaded asset without restarting its clock or easing; while the new
        // variant downloads, retain the previous modern variant.
        for motion in &mut self.motions {
            let asset = default_motions::walk_run_asset(motion.id, male);
            if asset != motion.id
                && let Some(anim) = get(&asset)
            {
                motion.anim = anim;
            }
        }
        self.sync(playing, now, |id| get(&default_motions::walk_run_asset(*id, male)))
    }

    /// LLVOAvatar::processSingleAnimationStateChange calls
    /// LLAvatarAppearance::computeBodySize at each animation start or stop
    /// (the Second Life viewer, Firestorm and Alchemy alike), on the joint
    /// positions of the last frame drawn: an animation that moves the leg
    /// joints changes the height of the standing body from then on. Taken
    /// when the list changes, not when an animation finishes loading, as
    /// the Second Life viewer does.
    fn measure_body_on_change(&mut self, playing: &[PlayingAnimation]) {
        let key = |p: &PlayingAnimation| (p.id, p.sequence, p.continuous_start);
        let same = playing.len() == self.size_signals.len() && playing.iter().all(|p| self.size_signals.contains(&key(p)));
        if same {
            return;
        }
        self.size_signals.clear();
        self.size_signals.extend(playing.iter().map(key));
        if self.size_pos_delta != self.pos_delta {
            self.size_pos_delta.clone_from(&self.pos_delta);
            self.size_dz = None;
        }
    }

    /// How far the body measured at the last animation change moves a
    /// standing root from where the rest skeleton `base` puts it
    /// (LLVOAvatar::updateCharacter: the root goes down by half the body
    /// height minus the pelvis-to-foot length). Zero until an animation
    /// moves one of the measured joints.
    pub(super) fn body_size_dz(&mut self, rig: &Rig, base: &Arc<SkeletonBase>) -> f32 {
        if let Some((measured, dz)) = &self.size_dz
            && Arc::ptr_eq(measured, base)
        {
            return *dz;
        }
        let dz = animated_body_dz(rig, base, &self.size_pos_delta);
        self.size_dz = Some((base.clone(), dz));
        dz
    }

    /// Follow the server's animation list (LLVOAvatar::processAnimationStateChanges).
    /// `get` gives an animation once it has loaded.
    /// Return timed stops once, like LLMotionController::updateMotionsByType
    /// -> requestStopMotion: at ease-out, or the authored end when the
    /// scheduled ease-out overlaps ease-in.
    pub fn sync(&mut self, playing: &[PlayingAnimation], now: Instant, mut get: impl FnMut(&Uuid) -> Option<Arc<BoundAnim>>) -> Vec<Uuid> {
        let frozen = self.paused_at;
        let clock = self.animation_clock;
        let real_now = self.paused_real_at.unwrap_or(now);
        let now = frozen.unwrap_or_else(|| clock.map(now));
        let preview = self.preview_start;
        let synchronized = self.synchronized;
        let activation = |id, start: Instant| {
            if let Some((_, preview_start)) = preview.filter(|(target, _)| target.is_none_or(|target| target == id)) {
                (clock.map(preview_start), preview_start)
            } else if synchronized {
                (clock.map(start), start)
            } else {
                (now, real_now)
            }
        };
        self.aiming = playing.iter().any(|p| default_motions::GUN_AIM_ANIMS.contains(&p.id));
        self.measure_body_on_change(playing);
        // Most frames replay the same signals. New motions are pushed
        // to the front, so the common order is the reverse of the list.
        // Every active external motion has its receipt in signals. Match
        // the whole list, including both clocks. A pending asset, internal
        // emote, fade, completed signal or reorder takes the normal path.
        if self.signals.len() == playing.len()
            && self.motions.len() == playing.len()
            && self
                .motions
                .iter()
                .rev()
                .zip(playing)
                .all(|(m, p)| !m.internal && m.stop.is_none() && m.signal == *p)
        {
            return self.advance_motions(now);
        }
        // stop the motions the server no longer plays
        for m in self.motions.iter_mut().filter(|m| !m.internal) {
            if !playing
                .iter()
                .any(|p| p.id == m.id && p.continuous_start == m.signal.continuous_start)
            {
                // a one-shot that ended by itself keeps its last frame held,
                // also when its end passed unseen (an avatar out of drawing
                // range skips sync) before the simulator dropped it
                m.released |= m.stop.is_none() && !m.authored_end().is_some_and(|end| now >= end);
                m.stop_at(now);
            }
        }
        if frozen.is_some() {
            // a motion stopped during a pause goes at once
            // (LLMotionController::stopMotionLocally: stop_immediate || mPaused)
            let released: Vec<usize> = self
                .motions
                .iter()
                .filter(|m| m.released && m.stop == Some(now))
                .flat_map(|m| owned_joints(&self.rot_owner, m))
                .collect();
            self.queue_release(released);
            self.motions.retain(|m| m.stop != Some(now));
        }
        self.signals.retain(|id, _| playing.iter().any(|p| p.id == *id));
        // Synchronized playback joins the receipt phase. Legacy activates on
        // loading, as LLMotionController::updateLoadingMotions does.
        // A motion easing out is left to finish while a new instance starts.
        for signal in playing {
            if self.signals.get(&signal.id) == Some(signal) {
                continue;
            }
            if let Some(m) = self.motions.iter_mut().find(|m| m.id == signal.id && m.stop.is_none()) {
                if m.anim.anim.looping && m.signal.continuous_start == signal.continuous_start {
                    // LLVOAvatar signals sequence changes, but startMotion
                    // keeps an already active loop running continuously.
                    (m.activation, m.activation_real) = activation(signal.id, signal.sequence_start);
                    m.signal = *signal;
                    self.signals.insert(signal.id, *signal);
                    continue;
                }
                m.stop_at(now);
            }
            if let Some(anim) = get(&signal.id) {
                let emote = default_motions::emote_named(&anim.anim.emote_name);
                let (start, start_real) = activation(signal.id, signal.sequence_start);
                let (continuous_start, continuous_start_real) = activation(signal.id, signal.continuous_start);
                self.motion_serial += 1;
                self.motions.insert(
                    0,
                    Motion {
                        id: signal.id,
                        serial: self.motion_serial,
                        anim,
                        joint_cursors: Vec::new(),
                        activation: start,
                        continuous_activation: continuous_start,
                        activation_real: start_real,
                        continuous_activation_real: continuous_start_real,
                        signal: *signal,
                        stop: None,
                        residual: 0.0,
                        weight: 0.0,
                        internal: false,
                        released: false,
                        recovery: None,
                    },
                );
                self.signals.insert(signal.id, *signal);
                // LLKeyframeMotion::onActivate: the expression the animation
                // names starts with it, unless it is already playing
                if let Some(emote) = emote
                    && !self.motions.iter().any(|m| m.id == emote)
                    && let Some(anim) = get(&emote)
                {
                    self.motion_serial += 1;
                    self.motions.insert(
                        0,
                        Motion {
                            id: emote,
                            serial: self.motion_serial,
                            anim,
                            joint_cursors: Vec::new(),
                            activation: start,
                            continuous_activation: start,
                            activation_real: start_real,
                            continuous_activation_real: start_real,
                            signal: *signal,
                            stop: None,
                            residual: 0.0,
                            weight: 0.0,
                            internal: true,
                            released: false,
                            recovery: None,
                        },
                    );
                }
            }
        }
        // An import preview's clip wins where it and a base motion (the AO's)
        // move a joint at one authored priority, whichever started first: it
        // leads the list, since the first state of a priority takes the
        // channel. Priorities stay as authored; joints it does not key keep
        // the base motions'.
        if let Some((Some(target), _)) = self.preview_start
            && let Some(at) = self.motions.iter().position(|m| m.id == target && m.stop.is_none())
            && at > 0
        {
            let motion = self.motions.remove(at);
            self.motions.insert(0, motion);
        }
        self.advance_motions(now)
    }

    /// Timed stops and easing still run on frames with unchanged signals.
    fn advance_motions(&mut self, now: Instant) -> Vec<Uuid> {
        let mut completed = Vec::new();
        let mut released = Vec::new();
        let preview = self.preview_start;
        // weights (LLMotionController::updateMotionsByType)
        self.motions.retain_mut(|m| {
            let a = &m.anim.anim;
            // LLMotionController::updateMotionsByType does not request a
            // timed stop during ease-in. If mSendStopTimestamp falls there,
            // LLKeyframeMotion::onUpdate runs to the authored end instead.
            // In particular, the stock pre-jump must last 0.333333 s, not
            // duration - ease_out = 0.133333 s (#1637).
            if m.stop.is_none() && !a.looping && a.duration > 0.0 {
                let duration = f64::from(a.duration);
                let ease_out_start = (duration - f64::from(a.ease_out)).max(0.0);
                let finish = if ease_out_start < f64::from(a.ease_in) {
                    duration
                } else {
                    ease_out_start
                };
                let end = m.activation + Duration::from_secs_f64(finish);
                if now >= end {
                    m.stop_at(end);
                    if !m.internal && !preview.is_some_and(|(target, _)| target.is_none_or(|id| id == m.id)) {
                        completed.push(m.id);
                    }
                }
            }
            // A 0 s one-shot has no timed stop (activateMotionInstance:
            // getDuration() != 0), but LLKeyframeMotion::onUpdate returns
            // false once its time passes 0, so updateMotionsByType stops it
            // on the next frame and requests the simulator stop. Held, a
            // single-frame face pose froze a mesh head's expressions and
            // eyes on its wearer's screen (#3227).
            if m.stop.is_none() && !m.anim.anim.looping && m.anim.anim.duration <= 0.0 && now > m.activation {
                m.stop_at(now);
                if !m.internal && !preview.is_some_and(|(target, _)| target.is_none_or(|id| id == m.id)) {
                    completed.push(m.id);
                }
            }
            // A "loop" whose raw loop points run past its duration plays
            // once: LLKeyframeMotion::onUpdate returns false, and
            // updateMotionsByType stops it and requests the simulator stop
            // (#2869, scripted clothing jiggling forever).
            if m.stop.is_none()
                && m.anim.anim.looping
                && let Some(after) = m.anim.anim.ends_after
            {
                let end = m.continuous_activation + Duration::from_secs_f64(f64::from(after));
                if now > end {
                    m.stop_at(end);
                    if !m.internal && !preview.is_some_and(|(target, _)| target.is_none_or(|id| id == m.id)) {
                        completed.push(m.id);
                    }
                }
            }
            match m.stop {
                Some(stop) if now >= stop => {
                    let a = &m.anim.anim;
                    let fade = m.fade_start(stop);
                    if now < fade {
                        m.weight = m.ease_in_weight(now);
                        return true;
                    }
                    let out = now.duration_since(fade).as_secs_f64();
                    if out >= f64::from(a.ease_out) {
                        if m.released {
                            released.extend(owned_joints(&self.rot_owner, m));
                        }
                        return false;
                    }
                    m.weight = m.residual * aurora_assets::anim::cubic_step(1.0 - out / f64::from(a.ease_out));
                }
                _ => {
                    m.weight = m.ease_in_weight(now);
                    m.residual = m.weight;
                }
            }
            true
        });
        self.queue_release(released);
        completed
    }

    /// Joints to ease back to rest once nothing drives them
    /// ([`Self::release_joints`]): those whose held rotation came from a
    /// motion the simulator stopped (`rot_owner`).
    fn queue_release(&mut self, joints: Vec<usize>) {
        for j in joints {
            if !self.release.iter().any(|(r, _)| *r == j) {
                self.release.push((j, None));
            }
        }
    }

    /// Evaluate the pose and write the joint world matrices (skeleton
    /// space, feet at z = 0); meshes multiply them by their inverse binds.
    /// `base`: the avatar's rest skeleton (None = default).
    pub fn evaluate(&mut self, rig: &Rig, now: Instant, base: Option<&SkeletonBase>, out: &mut [[[f32; 4]; 4]]) {
        self.evaluate_on_ground(rig, now, base, out, |_| None);
    }

    pub(super) fn evaluate_on_ground(
        &mut self,
        rig: &Rig,
        now: Instant,
        base: Option<&SkeletonBase>,
        out: &mut [[[f32; 4]; 4]],
        ground: impl Fn(Vec3) -> Option<grounding::Surface>,
    ) {
        self.evaluate_with_support(rig, now, base, out, ground, |_| None);
    }

    pub(super) fn evaluate_with_support(
        &mut self,
        rig: &Rig,
        now: Instant,
        base: Option<&SkeletonBase>,
        out: &mut [[[f32; 4]; 4]],
        ground: impl Fn(Vec3) -> Option<grounding::Surface>,
        legacy_ground: impl Fn(Vec3) -> Option<grounding::Surface>,
    ) {
        let animation_now = self.paused_at.unwrap_or_else(|| self.animation_clock.map(now));
        let now = self.paused_real_at.unwrap_or(now);
        let n = rig.len().min(out.len());
        // Keep the displayed pose even if signals stop/change or a file arrives
        // during editing. The first evaluation still initializes an unseen rig.
        let hold_pose = self.paused_at.is_some() && self.rot.len() == rig.len();
        if self.rot.len() != rig.len() {
            self.rot = rig.local_rot.clone();
            self.pos_delta = vec![Vec3::ZERO; rig.len()];
            self.tag_pos_delta = vec![0.0; rig.len()];
            self.rot_owner.clear();
        }
        if !hold_pose {
            self.rot_owner.resize(rig.len(), None);
            self.pos_driven.clear();
            self.pos_driven.resize(rig.len(), false);
            self.pelvis_driven = false;
        }
        let rest_pos: &[Vec3] = match base {
            Some(b) => &b.local_pos,
            None => &rig.local_pos,
        };
        // Highest priority first, newer motions first among equals
        // (LLJointStateBlender::addJointState)
        let mut states = BLEND_STATES.take();
        states.resize_with(n, Vec::new);
        let mut owners = BLEND_OWNERS.take();
        owners.resize_with(n, Vec::new);
        let editing = self.control || self.preview_start.is_some() || self.ik.edit.active || self.poser.is_some();
        if let Some(frame) = self.legacy_ground.or(self.ground) {
            let origin = frame.to_world.w_axis.truncate();
            if self
                .ground_origin
                .replace(origin)
                .is_some_and(|previous| previous.distance_squared(origin) > 4.0)
            {
                self.ground_handoff = legacy_grounding::Handoff::default();
            }
        }
        let native_frame = self.legacy_ground.filter(|frame| {
            !self.aurora_feet
                && !editing
                && !self
                    .motions
                    .iter()
                    .any(|motion| motion.stop.is_none() && grounding::unplanted(motion.id, frame.standing_anchor))
        });
        let blend_native = native_frame.is_some()
            && if hold_pose {
                self.legacy_held
            } else {
                self.motions.iter().any(|motion| legacy_grounding::supported(motion.id))
            };
        self.legacy_held = blend_native;
        if blend_native && self.legacy_rot.len() != rig.len() {
            self.legacy_rot.clone_from(&self.rot);
        }
        let mut pelvis_steps: Vec<(i32, Vec3)> = Vec::new();
        for m in self.motions.iter_mut().filter(|_| !hold_pose) {
            if m.weight <= 0.0 {
                continue;
            }
            let native = native_frame.map_or_else(Vec::new, |frame| {
                legacy_grounding::sample(m, rig, base, frame, &legacy_ground, animation_now)
            });
            // Recovery's ease-in becomes known at its first evaluated support.
            // Subsequent syncs use the same activation snapshot.
            if m.recovery.is_some() && m.stop.is_none() {
                m.weight = m.ease_in_weight(animation_now);
                m.residual = m.weight;
            }
            let a = &m.anim.anim;
            let t = m.local_time(animation_now) as f32;
            let range = a.loop_range();
            if !m.anim.constraints.is_empty()
                && let Some(jm) = a.joints.iter().find(|j| j.joint_name == "mPelvis")
            {
                let prio = if jm.priority >= 0 { jm.priority } else { a.base_priority };
                // The pelvis takes its keyframe rotation for the measure, or
                // the identity without one (applyConstraint: "nominal kinematic").
                let rotation = jm.rotation_at_loop(t, range).unwrap_or(Quat::IDENTITY);
                for c in &m.anim.constraints {
                    if let Some(weight) = c.weight(t) {
                        pelvis_steps.push((prio, rotation * (c.step * weight)));
                    }
                }
            }
            let activation = if a.looping {
                m.continuous_activation_real
            } else {
                m.activation_real
            };
            let older = self.pointing.animation_is_older(activation);
            let serial = m.serial;
            // A gait change can swap the animation without changing the
            // motion. Each cursor validates itself against its current keys.
            m.joint_cursors.resize(a.joints.len(), Default::default());
            for (((jm, j), top), cursor) in a
                .joints
                .iter()
                .zip(&m.anim.joints)
                .zip(&m.anim.position_top)
                .zip(&mut m.joint_cursors)
            {
                let Some(j) = *j else {
                    continue;
                };
                let Some(s) = states.get_mut(j) else {
                    continue;
                };
                // A track outside the six slots cannot affect either
                // channel. Only evict a state once we have a valid key.
                let prio = if jm.priority >= 0 { jm.priority } else { a.base_priority };
                let at = s.iter().position(|o| prio > o.0).unwrap_or(s.len());
                if at >= JOINT_STATES {
                    continue;
                }
                let rot = if jm.rot_keys.is_empty() {
                    None
                } else {
                    jm.rotation_at_loop_with_cursor(t, range, cursor)
                };
                let pos = if jm.pos_keys.is_empty() {
                    None
                } else {
                    jm.position_at_loop_with_cursor(t, range, cursor)
                        .filter(|p| p.is_finite())
                        .map(|p| (p, top.unwrap_or(p.z)))
                };
                if rot.is_none() && pos.is_none() {
                    continue;
                }
                let native = native.iter().find_map(|&(joint, rotation)| (joint == j).then_some(rotation));
                s.truncate(JOINT_STATES - 1);
                s.insert(at, (prio, m.weight, rot, pos, false, older, native));
                if let Some(o) = owners.get_mut(j) {
                    o.truncate(JOINT_STATES - 1);
                    o.insert(at.min(o.len()), rot.map(|_| Some(serial)));
                }
            }
        }
        if self.look_over_animations != self.look_over_logged {
            self.look_over_logged = self.look_over_animations;
            if self.look_over_animations {
                let top = |name: &str| rig.names.get(name).and_then(|&j| states.get(j)?.first().map(|state| state.0));
                log::info!(
                    "look over animations: on; strongest animation priority on mHead {:?}, mNeck {:?}",
                    top("mHead"),
                    top("mNeck")
                );
            }
        }
        // head, eye, breathing and body noise motions, started with the
        // avatar (startDefaultMotions)
        let lj = &rig.pose_joints.look;
        let procedural = if self.control || hold_pose {
            &[][..]
        } else {
            if self.paused_at.is_none() {
                self.procedural(rig, base, lj, now);
            }
            self.held_procedural.as_slice()
        };
        for &(j, prio, w, r, additive) in procedural {
            if let Some(s) = states.get_mut(j) {
                let editing_arm = !additive && prio == HIGH_PRIORITY && self.pointing.arm_joint(j);
                // the additive motions are blended first
                // (LLMotionController::updateMotions), so they come before
                // the regular states of their priority
                let at = s
                    .iter()
                    .position(|o| {
                        if additive {
                            prio >= o.0
                        } else {
                            prio > o.0 || editing_arm && prio == o.0 && o.5
                        }
                    })
                    .unwrap_or(s.len());
                if at < JOINT_STATES {
                    s.truncate(JOINT_STATES - 1);
                    s.insert(at, (prio, w, Some(r), None, additive, false, None));
                    if let Some(o) = owners.get_mut(j) {
                        // (an additive one leaves the held rotation as it is)
                        o.truncate(JOINT_STATES - 1);
                        o.insert(at.min(o.len()), (!additive && w > 0.0).then_some(None));
                    }
                }
            }
        }
        // the owner is the first rotation among the states kept, once every
        // insertion and eviction is done, the default motions' included: a
        // later one can evict an earlier one. Without a rotation the joint
        // holds its own, and the owner that gave it stays
        if !hold_pose {
            for (owner, o) in self.rot_owner.iter_mut().zip(&mut owners) {
                *owner = o.iter().find_map(|&giver| giver).unwrap_or(*owner);
                o.clear();
            }
        }
        BLEND_OWNERS.set(owners);
        // LLKeyframeMotion::applyConstraint adds its step to the joint's position
        // of the last frame, every frame. A stronger position at full weight
        // leaves it no share of the blend (LLJointStateBlender::blendJointStates).
        if !hold_pose {
            if pelvis_steps.is_empty() {
                self.constraint_pelvis = Vec3::ZERO;
            }
            for (prio, step) in pelvis_steps {
                let stronger: f32 = states
                    .get(rig.pelvis)
                    .into_iter()
                    .flatten()
                    .filter(|state| state.0 > prio && state.3.is_some())
                    .map(|state| state.1)
                    .sum();
                let sum = self.constraint_pelvis + step;
                if stronger < 1.0 && sum.is_finite() {
                    // By its largest component: the squared length of such a
                    // step overflows, and clamp_length_max then gives zero.
                    let largest = sum.abs().max_element();
                    self.constraint_pelvis = if largest > PELVIS_CONSTRAINT_REACH {
                        sum / largest * PELVIS_CONSTRAINT_REACH
                    } else {
                        sum
                    };
                }
            }
        }
        // joints turned by an additive motion: the held pose stays without it
        let mut added_rot: Vec<(usize, Quat)> = Vec::new();
        let mut native_added_rot: Vec<(usize, Quat)> = Vec::new();
        // A native correction may have ended since the previous frame.
        // Empty joints resume the held, uncorrected rotation unless paused.
        if blend_native && !hold_pose {
            self.legacy_rot[..states.len()].copy_from_slice(&self.rot[..states.len()]);
        }
        // before the blend, which composes additive motions on the eased value
        if !hold_pose {
            self.release_joints(rig, &states, animation_now);
        }
        for (j, s) in states.iter().enumerate() {
            if s.is_empty() {
                continue;
            }
            let mut rot_sum = 0.0f32;
            let mut rot = self.rot[j];
            let mut native_rot = if blend_native && hold_pose {
                self.legacy_rot[j]
            } else {
                self.rot[j]
            };
            let mut pos_sum = 0.0f32;
            let mut pos = Vec3::ZERO;
            let mut top = 0.0f32;
            let mut added: Option<Quat> = None;
            for &(_, w, r, p, additive, _, native) in s {
                if additive {
                    // LLJointStateBlender::blendJointStates: what the
                    // stronger regular states leave of its weight
                    if let Some(r) = r.filter(|_| w > 0.0) {
                        let a = added.unwrap_or(Quat::IDENTITY);
                        let sum = (rot_sum + w).min(1.0);
                        added = Some((nlerp(sum - rot_sum, a, r) * a).normalize());
                    }
                    continue;
                }
                if let Some(r) = r {
                    if rot_sum > 0.0 {
                        let sum = (rot_sum + w).min(1.0);
                        rot = nlerp(rot_sum / sum, r, rot);
                        if blend_native {
                            native_rot = nlerp(rot_sum / sum, native.unwrap_or(r), native_rot);
                        }
                        rot_sum = sum;
                    } else {
                        rot = r;
                        native_rot = native.unwrap_or(r);
                        rot_sum = w;
                    }
                }
                if let Some((p, z)) = p {
                    if pos_sum > 0.0 {
                        let sum = (pos_sum + w).min(1.0);
                        pos = p.lerp(pos, pos_sum / sum);
                        top = z + (top - z) * (pos_sum / sum);
                        pos_sum = sum;
                    } else {
                        pos = p;
                        top = z;
                        pos_sum = w;
                    }
                }
            }
            self.rot[j] = rot;
            if blend_native {
                self.legacy_rot[j] = native_rot;
            }
            if let Some(a) = added {
                added_rot.push((j, (a * rot).normalize()));
                if blend_native {
                    native_added_rot.push((j, (a * native_rot).normalize()));
                }
            }
            if pos_sum > 0.0 {
                if j == rig.pelvis {
                    // the pelvis is animated relative to the avatar root
                    self.pelvis_offset = Some(pos);
                    self.tag_pelvis_offset = top;
                    self.pelvis_driven = true;
                } else if let Some(rest) = rest_pos.get(j) {
                    if let Some(driven) = self.pos_driven.get_mut(j) {
                        *driven = true;
                    }
                    let origin = rig.key_origin(j);
                    self.pos_delta[j] = origin + pos - *rest;
                    self.tag_pos_delta[j] = origin.z + top - rest.z;
                }
            }
        }
        // Restore held translations even when a joint receives no new keys.
        // A short palette only updates its prefix. The pelvis offset is separate.
        let count = rest_pos.len().min(states.len());
        let mut local_pos = Vec::with_capacity(rest_pos.len());
        local_pos.extend(rest_pos[..count].iter().zip(&self.pos_delta).map(|(&p, &d)| p + d));
        local_pos.extend_from_slice(&rest_pos[count..]);
        if rig.pelvis < count {
            local_pos[rig.pelvis] = rest_pos[rig.pelvis];
        }
        let scale = match base {
            Some(b) => b.scale.as_slice(),
            None => rig.scale.as_slice(),
        };
        // LLJointStateBlender::blendJointStates sets an absolute local
        // position, even on a mesh-overridden pelvis. The feet-origin
        // conversion must not add the rest pelvis translation a second time.
        let pelvis_rest =
            rest_pos.get(rig.pelvis).copied().unwrap_or(Vec3::ZERO) - rig.local_pos.get(rig.pelvis).copied().unwrap_or(Vec3::ZERO);
        let pelvis_offset = self.pelvis_offset.map_or(Vec3::ZERO, |position| position - pelvis_rest);
        self.pelvis_reference = self.pelvis_offset.map_or(Vec3::ZERO, |_| -pelvis_rest);
        let source_rotations = if added_rot.is_empty() {
            None
        } else {
            let mut rot = self.rot.clone();
            for (j, r) in added_rot {
                rot[j] = r;
            }
            Some(rot)
        };
        let source_rotations = source_rotations.as_deref().unwrap_or(&self.rot);
        // Include additive source motions in placement, while keeping both
        // additive and placement deltas out of self.rot's held blend state.
        let protected = |joint: Option<usize>| {
            joint.and_then(|j| states.get(j)).is_some_and(|states| {
                states
                    .iter()
                    .any(|&(priority, weight, _, _, _, _, _)| priority >= 5 && weight > 0.01)
            })
        };
        let pelvis_free = !protected(rig.pose_joints.pelvis);
        let allowed = rig.pose_joints.legs.map(|leg| pelvis_free && !leg.into_iter().any(protected));
        for joint in &mut states {
            joint.clear();
        }
        BLEND_STATES.set(states);
        if editing || !self.aurora_feet {
            self.placement = grounding::Placement::default();
        }
        let fallback;
        let skeleton = match base {
            Some(base) => base,
            None => {
                fallback = SkeletonBase {
                    local_pos: rig.local_pos.clone(),
                    scale: rig.scale.clone(),
                };
                &fallback
            }
        };
        // A ground sit, not the stand drawn over an owned anchor sit.
        let ground_sit = self.ground.or(self.sit_frame).zip(self.sit_height).filter(|(frame, _)| {
            !frame.standing_anchor
                && self
                    .motions
                    .iter()
                    .any(|motion| motion.stop.is_none() && motion.id == crate::ao::State::GroundSit.motion())
        });
        let sit = if editing {
            self.sit = ground_sit::SitHeight::default();
            None
        } else {
            let source = ground_sit.map(|_| rig.world_with(source_rotations, pelvis_offset, &local_pos, &skeleton.scale));
            let input = ground_sit.zip(source.as_deref()).map(|((frame, max_height), world)| {
                // Only motions that can move a contact: mesh heads and hands
                // play short face/hand one-shots all the time, and each would
                // otherwise restart the solve before it completes.
                let arms: &[&str] = if self.sit_limbs && self.sit_experimental {
                    &ground_sit::ARM_JOINTS
                } else {
                    &[]
                };
                let contact: Vec<usize> = ground_sit::CONTACT_JOINTS
                    .iter()
                    .chain(arms)
                    .filter_map(|name| rig.names.get(*name).copied())
                    .collect();
                let mut signature = std::hash::DefaultHasher::new();
                let mut settled = true;
                for motion in &self.motions {
                    if !motion.anim.signature.iter().any(|(joint, _)| contact.contains(joint)) {
                        continue;
                    }
                    if motion.stop.is_none() {
                        std::hash::Hash::hash(&motion.id, &mut signature);
                        settled &= motion.weight >= 0.999;
                    } else {
                        settled &= motion.weight <= 0.001;
                    }
                }
                ground_sit::Input {
                    world,
                    frame,
                    signature: std::hash::Hasher::finish(&signature),
                    settled,
                    feet_available: self.aurora_feet && allowed.iter().all(|allowed| *allowed),
                    legs_available: allowed,
                    limbs: self.sit_limbs,
                    server: self.sit_server,
                    experimental: self.sit_limbs && self.sit_experimental,
                    reference_offset: self.pelvis_offset.map_or(Vec3::ZERO, |_| -pelvis_rest),
                    max_height,
                }
            });
            self.sit.update(rig, skeleton, input, now, &ground)
        };
        // A sit standing on its soles (a squat) is foot placement's, like a
        // stand: its sole offset joins the source pose before placement.
        let planted_sit = ground_sit.is_some() && sit.is_some_and(|sit| sit.planted);
        // A rigid sit's floating legs and resting hands, brought to their own
        // ground (a slope's downhill knee or foot, a hand on the slope), on
        // top of the animated pose.
        let fitted_legs;
        let source_rotations = match sit {
            Some(sit) if sit.fitted().next().is_some() => {
                let mut rotations = source_rotations.to_vec();
                for (joint, swing) in sit.fitted() {
                    if let Some(rotation) = rotations.get_mut(joint) {
                        *rotation = (swing * *rotation).normalize();
                    }
                }
                fitted_legs = rotations;
                fitted_legs.as_slice()
            }
            _ => source_rotations,
        };
        let (pelvis_offset, sit_pelvis) = match sit {
            Some(sit) if planted_sit => (pelvis_offset + sit.pelvis, Vec3::ZERO),
            sit => (pelvis_offset, sit.map_or(Vec3::ZERO, |sit| sit.pelvis)),
        };
        let frame = self.ground.filter(|frame| {
            let standing = frame.standing_anchor || planted_sit;
            self.aurora_feet
                && !self.control
                && !self.ik.edit.active
                && self.poser.is_none()
                && self.preview_start.is_none()
                && (standing || frame.velocity_z.abs() < 0.5)
                && !self
                    .motions
                    .iter()
                    .any(|motion| motion.stop.is_none() && grounding::unplanted(motion.id, standing))
        });
        let corrected = self
            .aurora_feet
            .then(|| {
                self.placement.apply(
                    rig,
                    skeleton,
                    grounding::Pose {
                        rotations: source_rotations,
                        positions: &local_pos,
                        pelvis: pelvis_offset,
                        reference_offset: self.pelvis_offset.map_or(Vec3::ZERO, |_| -pelvis_rest),
                        allowed,
                    },
                    frame,
                    now,
                    &ground,
                )
            })
            .flatten();
        let mut native_rotations;
        let selected = if self.aurora_feet || editing || !blend_native {
            corrected.as_ref().map_or(source_rotations, |pose| pose.rotations.as_slice())
        } else {
            native_rotations = self.legacy_rot.clone();
            for (joint, rotation) in native_added_rot {
                native_rotations[joint] = rotation;
            }
            &native_rotations
        };
        let mut transitioned = None;
        if editing {
            self.ground_handoff = legacy_grounding::Handoff::default();
        } else if self.legacy_ground.is_some() || self.ground.is_some() {
            transitioned = self.ground_handoff.apply(
                rig,
                source_rotations,
                selected,
                corrected.as_ref().map_or(Vec3::ZERO, |pose| pose.pelvis),
                self.aurora_feet,
                allowed,
                now,
            );
        } else {
            self.ground_handoff = legacy_grounding::Handoff::default();
        }
        let selected_pelvis = pelvis_offset + corrected.as_ref().map_or(Vec3::ZERO, |pose| pose.pelvis);
        let (rotations, pelvis) = transitioned.as_ref().map_or((selected, selected_pelvis), |pose| {
            (pose.rotations.as_slice(), pelvis_offset + pose.pelvis)
        });
        let pelvis = pelvis + sit_pelvis;
        // Explicit contacts and authored poses take precedence over automatic
        // foot placement; keep all corrections out of the animation blend state.
        if self.ik.edit.active {
            self.ik.set_rest_positions(rest_pos);
        }
        let edited = self.ik.apply(rig, rotations, &local_pos, pelvis, scale, now, hold_pose);
        let (rotations, positions) = edited.as_ref().map_or((rotations, local_pos.as_slice()), |p| {
            (p.rotations.as_slice(), p.positions.as_slice())
        });
        let bent = self.preview_bend.apply(rig, rotations);
        let rotations = bent.as_deref().unwrap_or(rotations);
        // Procedural motion needs the full skeleton even when the caller
        // requests only a prefix. A normal frame already has room for it.
        let mut full = Vec::new();
        let palette = if n < rig.len() {
            full.resize(rig.len(), [[0.0; 4]; 4]);
            &mut full[..]
        } else {
            &mut out[..n]
        };
        if let Some((pose, model)) = &self.poser {
            for (slot, matrix) in palette.iter_mut().zip(pose.matrices(rig, *model)) {
                *slot = matrix.to_cols_array_2d();
            }
        } else {
            rig.for_each_world_matrix(rotations, pelvis, positions, scale, |j, matrix| {
                palette[j] = matrix.to_cols_array_2d()
            });
        }
        // The procedural reference is the pose before the pelvis constraint.
        self.posed = lj.posed(palette);
        if n < rig.len() {
            out[..n].copy_from_slice(&full[..n]);
        }
        if !hold_pose {
            self.update_live_morphs(now);
        }
        // Deliberate difference from LLVOAvatar::idleCalcNameTagPosition:
        // the human requested a stable tag, not one following the posed head.
        // Keep shape / mesh offsets and translation deformers, but measure
        // the upright skeleton with the whole animation's translation bounds.
        // Only the cached root-to-skull chain is summed; no extra matrices.
        let tag_pelvis_offset = if self.pelvis_offset.is_some() {
            self.tag_pelvis_offset - pelvis_rest.z
        } else {
            0.0
        };
        self.name_tag_height = rig.name_tag_height(rest_pos, scale, &self.tag_pos_delta, tag_pelvis_offset);
        if self.constraint_pelvis != Vec3::ZERO {
            // `order` has parents first: the pelvis and all that hangs from it.
            let mut moved = vec![false; rig.len()];
            for &j in &rig.order {
                moved[j] = j == rig.pelvis || rig.parent[j].is_some_and(|p| moved[p]);
                if moved[j] && j < n {
                    let t = &mut out[j][3];
                    t[0] += self.constraint_pelvis.x;
                    t[1] += self.constraint_pelvis.y;
                    t[2] += self.constraint_pelvis.z;
                }
            }
        }
    }

    /// The expression and hand pose morph weights of this frame
    /// (default_motions.rs).
    fn update_live_morphs(&mut self, now: Instant) {
        self.live_morphs.clear();
        // LLEmote::onUpdate: the expression's morph follows the motion's
        // weight, Express_Closed_Mouth (1 by default) the opposite way.
        // With several at once the strongest closes the mouth least (the
        // Legacy Viewer keeps whichever updated last).
        let mut strongest = 0.0f32;
        for m in &self.motions {
            if let Some(param) = default_motions::emote_param(&m.id) {
                let w = m.weight.clamp(0.0, 1.0);
                strongest = strongest.max(w);
                match self.live_morphs.iter_mut().find(|l| l.0 == param) {
                    Some(l) => l.1 = l.1.max(w),
                    None => self.live_morphs.push((param, w)),
                }
            }
        }
        if strongest > 0.0 {
            self.live_morphs.push((default_motions::CLOSED_MOUTH, -strongest));
        }
        // LLKeyframeMotion::applyKeyframes's "Hand Pose": that of the
        // animation of highest priority; among equals the last one updated,
        // the oldest
        if self.control {
            return;
        }
        let mut request: Option<(i32, u32)> = None;
        self.joint_signature.clear();
        for m in self.motions.iter().filter(|m| default_motions::emote_param(&m.id).is_none()) {
            // LLMotionController::updateMotionsByType: a motion at full
            // weight that adds no joint (or no higher priority on one) to
            // those of the newer motions is not updated, so it asks for no
            // pose. An older stand under a newer animation of its priority
            // leaves the hands to it; one without joints only asks while it
            // eases in or out.
            if m.weight >= 1.0 {
                let mut adds = false;
                for &(j, bits) in &m.anim.signature {
                    if self.joint_signature.len() <= j {
                        self.joint_signature.resize(j + 1, [0; 2]);
                    }
                    let held = &mut self.joint_signature[j];
                    for (held, bits) in held.iter_mut().zip(bits) {
                        adds |= bits & !*held != 0;
                        *held |= bits;
                    }
                }
                if !adds {
                    continue;
                }
            }
            if request.is_none_or(|(p, _)| m.anim.max_priority >= p) {
                request = Some((m.anim.max_priority, m.anim.anim.hand_pose));
            }
        }
        // LLEditingMotion requests HAND_POSE_RELAXED_R at priority 3.
        if self.pointing.editing() && request.is_none_or(|(priority, _)| priority < 3) {
            request = Some((3, 7));
        }
        self.hands.update(request.map(|r| r.1), now);
        self.live_morphs.extend(self.hands.weights());
    }
}

// ------------------------------------------------------------------ streaming

struct Entry {
    anim: Option<Arc<BoundAnim>>,
    state: u8, // 0 new, 1 cache, 2 fetching, 3 ready, 4 failed
    retry_at: Option<Instant>,
    failures: u32,
    gesture: bool,
}

pub struct AnimStreamer {
    entries: HashMap<Uuid, Entry>,
    by_key: HashMap<u64, Uuid>,
    next_key: u64,
    cache_dir: PathBuf,
    rx: crossbeam_channel::Receiver<(Uuid, Option<Arc<BoundAnim>>, bool)>,
    tx: crossbeam_channel::Sender<(Uuid, Option<Arc<BoundAnim>>, bool)>,
}

impl AnimStreamer {
    pub fn new(cache_dir: PathBuf) -> AnimStreamer {
        let _ = std::fs::create_dir_all(cache_dir.join("anim"));
        let (tx, rx) = crossbeam_channel::unbounded();
        AnimStreamer {
            entries: HashMap::new(),
            by_key: HashMap::new(),
            next_key: 1,
            cache_dir,
            rx,
            tx,
        }
    }

    pub fn get(&mut self, id: &Uuid) -> Option<Arc<BoundAnim>> {
        let e = self.entries.entry(*id).or_insert(Entry {
            anim: None,
            state: 0,
            retry_at: None,
            failures: 0,
            gesture: false,
        });
        e.anim.clone()
    }

    /// LLGestureMgr::playGesture's priority preload, including an animation
    /// already waiting for a download slot on behalf of another avatar.
    pub fn preload_gesture(&mut self, id: &Uuid, fetcher: &Fetcher) {
        self.get(id);
        let entry = self.entries.get_mut(id).expect("get registered the animation");
        if !entry.gesture {
            entry.gesture = true;
            for (&key, asset) in &self.by_key {
                if asset == id {
                    fetcher.reprioritise(key, urgent::GESTURE);
                }
            }
        }
    }

    /// An animation already loaded, without asking for it (the Animation
    /// explorer's priority column).
    pub fn peek(&self, id: &Uuid) -> Option<Arc<BoundAnim>> {
        self.entries.get(id).and_then(|e| e.anim.clone())
    }

    /// Gestures wait for a decoded asset or a real load failure. A cache
    /// miss (state 4, no failures) still needs its first HTTP request.
    pub fn asset_settled(&self, id: &Uuid) -> bool {
        self.entries
            .get(id)
            .is_some_and(|entry| entry.state == 3 || (entry.state == 4 && entry.failures > 0))
    }

    /// Register an already-built animation (demo / built-in motions).
    pub fn insert(&mut self, id: Uuid, anim: Arc<BoundAnim>) {
        self.entries.insert(
            id,
            Entry {
                anim: Some(anim),
                state: 3,
                retry_at: None,
                failures: 0,
                gesture: false,
            },
        );
    }

    pub fn remove_local(&mut self, id: &Uuid) -> Option<Arc<BoundAnim>> {
        self.entries.remove(id).and_then(|entry| entry.anim)
    }

    pub fn update(&mut self, jobs: &Jobs, fetcher: &Fetcher, viewer_asset: Option<&str>, rig: &Arc<Rig>) {
        while let Ok((id, anim, from_cache)) = self.rx.try_recv() {
            if let Some(e) = self.entries.get_mut(&id) {
                match anim {
                    Some(a) => {
                        e.anim = Some(a);
                        e.state = 3;
                    }
                    None if from_cache => e.state = 4,
                    None => {
                        e.state = 4;
                        e.failures += 1;
                        e.retry_at = Some(Instant::now() + Duration::from_secs(30));
                    }
                }
            }
        }
        let now = Instant::now();
        for (id, e) in self.entries.iter_mut() {
            if e.retry_at.is_some_and(|t| now < t) {
                continue;
            }
            if e.state == 0 {
                e.state = 1;
                let path = crate::cache::path(&self.cache_dir, "anim", id, "anim");
                let tx = self.tx.clone();
                let rig = rig.clone();
                let id = *id;
                jobs.spawn(move || {
                    // (a failed parse is a cache miss: the animation is downloaded)
                    let a = super::jobs::caught(|| {
                        crate::cache::read_touch(&path)
                            .ok()
                            .and_then(|d| aurora_assets::anim::parse_animation_with_constraints(&d).ok())
                            .map(|(a, constraints)| Arc::new(BoundAnim::bind(a, &rig).with_constraints(&constraints, &rig)))
                    })
                    .flatten();
                    let _ = tx.send((id, a, true));
                    super::jobs::JobResult::Done
                });
            } else if e.state == 4 && e.failures <= 3 {
                let Some(base) = viewer_asset else {
                    continue;
                };
                let key = FETCH_KIND_ANIM | self.next_key;
                self.next_key += 1;
                self.by_key.insert(key, *id);
                e.state = 2;
                fetcher.request(FetchRequest {
                    key,
                    url: super::textures::asset_url(base, "animatn_id", id),
                    range: None,
                    // (an avatar stands still until it arrives)
                    priority: if e.gesture { urgent::GESTURE } else { urgent::ANIMATION },
                    lane: Lane::Urgent,
                    accept: "*/*",
                });
            }
        }
    }

    pub fn on_fetch(&mut self, r: FetchResult, jobs: &Jobs, rig: &Arc<Rig>) {
        let Some(id) = self.by_key.remove(&r.key) else {
            return;
        };
        match r.data {
            Ok(d) => {
                let path = crate::cache::path(&self.cache_dir, "anim", &id, "anim");
                let (tx, disk) = (self.tx.clone(), jobs.raw_writer());
                let rig = rig.clone();
                jobs.kept().spawn(move || {
                    // (a failed parse counts as a failure: retried later)
                    let a = super::jobs::caught(|| {
                        let a = aurora_assets::anim::parse_animation_with_constraints(&d).ok();
                        if a.is_none() {
                            log::debug!("animation {id} failed to parse");
                        }
                        a.map(|(a, constraints)| Arc::new(BoundAnim::bind(a, &rig).with_constraints(&constraints, &rig)))
                    })
                    .flatten();
                    let good = a.is_some();
                    let _ = tx.send((id, a, false));
                    if good {
                        disk.keep(path, d);
                    }
                    super::jobs::JobResult::Done
                });
            }
            Err(_) => {
                if let Some(e) = self.entries.get_mut(&id) {
                    e.state = 4;
                    e.failures += 1;
                    // missing (404, or the asset CDN's 403, #1859): asked
                    // again in ten minutes, not every ten seconds
                    let missing = aurora_net::fetch::asset_missing(r.status);
                    e.retry_at = Some(Instant::now() + Duration::from_secs(if missing { 600 } else { 10 }));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_assets::Animation;

    #[test]
    fn gesture_animation_preload_waits_past_a_cache_miss() {
        let mut streamer = AnimStreamer::new(std::env::temp_dir().join("aurora-gesture-preload-tests"));
        let id = Uuid::from_u128(2931);
        streamer.get(&id);
        assert!(!streamer.asset_settled(&id));
        let entry = streamer.entries.get_mut(&id).expect("requested");
        entry.state = 4;
        assert!(!streamer.asset_settled(&id), "a cache miss still needs its HTTP request");
        streamer.entries.get_mut(&id).expect("requested").failures = 1;
        assert!(streamer.asset_settled(&id), "an actual failure must let the gesture continue");
    }

    /// No Stop Animation step is needed for an authored one-shot. The
    /// controller notifies the simulator once, its echo completes the gesture,
    /// and a repeated press plays it again, in both playback modes (#2931).
    #[test]
    fn gesture_one_shot_completes_without_an_explicit_stop_step() {
        use crate::gestures::{Effect, Manager};
        use aurora_assets::gesture::{Gesture, Step, WAIT_ANIMATIONS};
        use std::collections::BTreeSet;

        let rig = rig();
        let id = Uuid::from_u128(2931);
        let item = Uuid::from_u128(2932);
        let mut animation = bend(&rig, 0.7, 0.2).anim.clone();
        animation.looping = false;
        let animation = Arc::new(BoundAnim::bind(animation, &rig));
        let definition = Gesture {
            steps: vec![
                Step::Animation {
                    name: String::new(),
                    asset: id,
                    flags: 0,
                },
                Step::Wait {
                    seconds: 0.0,
                    flags: WAIT_ANIMATIONS,
                },
                Step::Chat {
                    text: "done".into(),
                    flags: 0,
                },
            ],
            ..Default::default()
        };
        for synchronized in [false, true] {
            let mut controller = Controller::default();
            controller.set_synchronized(synchronized);
            let mut manager = Manager::default();
            let epoch = Instant::now();
            for repeat in 0..2 {
                let now = epoch + Duration::from_secs(repeat * 5);
                manager.play(item, definition.clone(), None);
                assert_eq!(manager.tick(now, &BTreeSet::new()), [Effect::Animation(id, true)]);
                let signals = [signal(id, repeat as i32 + 1, now)];
                assert!(controller.sync(&signals, now, |_| Some(animation.clone())).is_empty());
                assert!(manager.tick(now, &BTreeSet::from([id])).is_empty());
                let end = now + Duration::from_secs(2);
                assert_eq!(controller.sync(&signals, end, |_| Some(animation.clone())), [id]);
                assert!(
                    controller
                        .sync(&signals, end + Duration::from_secs(1), |_| Some(animation.clone()))
                        .is_empty()
                );
                assert!(controller.motions.is_empty(), "a still-signaled one-shot must not restart");
                controller.sync(&[], end + Duration::from_secs(1), |_| Some(animation.clone()));
                assert_eq!(manager.tick(end, &BTreeSet::new()), [Effect::Chat("done".into())]);
                assert!(!manager.is_playing(item));
            }
        }
    }

    #[test]
    fn avatar_center_keys_use_the_root_even_with_a_pelvis_override() {
        let mut rig = rig();
        rig.add_attachment_points(&[("Avatar Center".to_owned(), None, Vec3::ZERO, Quat::IDENTITY)]);
        let center = rig.names["Avatar Center"];
        let mut base = SkeletonBase {
            local_pos: rig.local_pos.clone(),
            scale: rig.scale.clone(),
        };
        base.local_pos[rig.pelvis].z += 0.35;
        let offset = Vec3::new(0.5, -0.1, 0.22);
        let mut animation: Animation = swing(&rig).anim.clone().into();
        animation.joints = vec![aurora_assets::JointMotion {
            joint_name: "Avatar Center".into(),
            priority: 4,
            rot_keys: Vec::new(),
            pos_keys: vec![aurora_assets::anim::PosKey {
                time: 0.0,
                position: offset,
            }],
        }];
        let motion = Arc::new(BoundAnim::bind(animation, &rig));
        let start = Instant::now();
        let mut controller = Controller::default();
        controller.sync(&[signal(Uuid::from_u128(42), 1, start)], start, |_| Some(motion.clone()));
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        controller.evaluate(&rig, start + Duration::from_millis(500), Some(&base), &mut out);
        let center_world = Mat4::from_cols_array_2d(&out[center]).w_axis.truncate();
        assert!(center_world.abs_diff_eq(rig.local_pos[rig.pelvis] + offset, 1e-5));
    }

    #[test]
    fn attachment_parity_animation_translations_replace_mesh_joint_positions_including_pelvis() {
        let rig = rig();
        let hip = rig.names["mHipLeft"];
        let mut base = SkeletonBase {
            local_pos: rig.local_pos.clone(),
            scale: rig.scale.clone(),
        };
        base.local_pos[rig.pelvis] += Vec3::new(0.3, -0.2, 0.25);
        base.local_pos[hip] += Vec3::new(-0.2, 0.1, -0.07);
        let pelvis_position = Vec3::new(0.08, -0.03, -0.12);
        let hip_position = rig.local_pos[hip] + Vec3::new(0.03, 0.04, 0.05);
        let mut animation: Animation = swing(&rig).anim.clone().into();
        animation.joints = [("mPelvis", pelvis_position), ("mHipLeft", hip_position)]
            .into_iter()
            .map(|(name, position)| aurora_assets::JointMotion {
                joint_name: name.into(),
                priority: 4,
                rot_keys: Vec::new(),
                pos_keys: vec![aurora_assets::anim::PosKey { time: 0.0, position }],
            })
            .collect();
        let animation = Arc::new(BoundAnim::bind(animation, &rig));
        let now = Instant::now();
        let mut controller = Controller::for_control_avatar();
        let id = Uuid::from_u128(42);
        controller.sync(&[signal(id, 1, now)], now, |_| Some(animation.clone()));
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        controller.evaluate(&rig, now, Some(&base), &mut out);
        let pelvis = Mat4::from_cols_array_2d(&out[rig.pelvis]).w_axis.truncate();
        assert!(pelvis.abs_diff_eq(rig.local_pos[rig.pelvis] + pelvis_position, 1e-6));
        let hip = Mat4::from_cols_array_2d(&out[hip]).w_axis.truncate();
        assert!(hip.abs_diff_eq(pelvis + hip_position, 1e-6));
        controller.reset_pose(false);
        controller.sync(&[], now + Duration::from_secs(3), |_| None);
        controller.evaluate(&rig, now + Duration::from_secs(4), Some(&base), &mut out);
        let pelvis = Mat4::from_cols_array_2d(&out[rig.pelvis]).w_axis.truncate();
        assert!(pelvis.abs_diff_eq(base.local_pos[rig.pelvis], 1e-6));
    }

    #[test]
    fn a_keyed_pelvis_on_a_mesh_pelvis_override_leaves_a_still_joint_where_it_is_posed() {
        // A mesh that moves the pelvis 10.7 m and a stand that keys the
        // pelvis at rest: the key replaces the override, so the body-part
        // camera's still reference must drop it too (grid report on #2307).
        let rig = rig();
        let mut base = SkeletonBase {
            local_pos: rig.local_pos.clone(),
            scale: rig.scale.clone(),
        };
        base.local_pos[rig.pelvis] += Vec3::new(0.0, 0.0, 10.7);
        let neutral: Vec<Vec3> = rig
            .world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale)
            .iter()
            .map(|m| m.w_axis.truncate())
            .collect();
        let mut animation: Animation = swing(&rig).anim.clone().into();
        animation.looping = true;
        animation.joints = vec![aurora_assets::JointMotion {
            joint_name: "mPelvis".into(),
            priority: 4,
            rot_keys: Vec::new(),
            pos_keys: vec![aurora_assets::anim::PosKey {
                time: 0.0,
                position: Vec3::ZERO,
            }],
        }];
        let animation = Arc::new(BoundAnim::bind(animation, &rig));
        let now = Instant::now();
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let check = |controller: &Controller, out: &[[[f32; 4]; 4]], label: &str| {
            for name in ["mHead", "mPelvis", "mFootLeft"] {
                let joint = rig.names[name];
                let posed = Mat4::from_cols_array_2d(&out[joint]).w_axis.truncate();
                let still = controller.still_joint(&rig, &neutral, joint).expect("joint");
                assert!(posed.abs_diff_eq(still, 1e-4), "{label} {name}: posed {posed}, still {still}");
            }
        };
        let mut controller = Controller::for_control_avatar();
        controller.evaluate(&rig, now, Some(&base), &mut out);
        check(&controller, &out, "no animation keeps the override");
        controller.sync(&[signal(Uuid::from_u128(43), 1, now)], now, |_| Some(animation.clone()));
        controller.evaluate(&rig, now + Duration::from_millis(500), Some(&base), &mut out);
        check(&controller, &out, "a keyed pelvis drops it");
    }

    fn synchronized_controller() -> Controller {
        Controller {
            synchronized: true,
            ..Default::default()
        }
    }

    #[test]
    fn resync_aligns_playing_animations_and_survives_unchanged_signals_and_sequences() {
        let rig = rig();
        let animation = swing(&rig);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        for (synchronized, control) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut controllers = Vec::new();
            for start in [0.0, 0.65] {
                let mut c = Controller {
                    synchronized,
                    control,
                    ..Default::default()
                };
                let playing = [signal(Uuid::from_u128(77), 1, at(start))];
                c.sync(&playing, at(start), |_| Some(animation.clone()));
                assert!((c.motions[0].local_time(at(1.0)) - (1.0 - start)).abs() < 1e-6);
                c.resync_animations(at(1.25));
                assert!(c.sync(&playing, at(1.5), |_| Some(animation.clone())).is_empty());
                assert_eq!(c.motions.len(), 1);
                assert!((c.motions[0].local_time(at(1.5)) - 0.25).abs() < 1e-6);
                assert_eq!(c.signals[&playing[0].id], playing[0], "receipt clocks are untouched");
                let next = PlayingAnimation {
                    sequence: 2,
                    sequence_start: at(1.6),
                    ..playing[0]
                };
                c.sync(&[next], at(1.75), |_| Some(animation.clone()));
                assert!((c.motions[0].local_time(at(1.75)) - 0.5).abs() < 1e-6);
                c.resync_animations(at(1.9));
                c.sync(&[next], at(2.0), |_| Some(animation.clone()));
                assert!((c.motions[0].local_time(at(2.0)) - 0.1).abs() < 1e-6);
                controllers.push(c);
            }
            let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
            let mut elbows = Vec::new();
            for c in &mut controllers {
                c.evaluate(&rig, at(2.0), None, &mut pose);
                elbows.push(c.rot[rig.names["mElbowLeft"]]);
            }
            assert!(elbows[0].abs_diff_eq(elbows[1], 1e-6), "avatars now draw the same dance phase");
        }
    }

    #[test]
    fn resync_restarts_a_one_shot_but_leaves_stopped_and_finished_motions_alone() {
        let rig = rig();
        let mut bound = BoundAnim::bind(swing(&rig).anim.clone(), &rig);
        bound.anim.looping = false;
        bound.anim.duration = 2.0;
        bound.anim.ease_in = 0.0;
        bound.anim.ease_out = 0.5;
        let animation = Arc::new(bound);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        let playing = [signal(Uuid::from_u128(78), 1, t0)];
        for synchronized in [false, true] {
            let mut c = Controller {
                synchronized,
                ..Default::default()
            };
            c.sync(&playing, t0, |_| Some(animation.clone()));
            c.resync_animations(at(1.0));
            assert!(c.sync(&playing, at(2.0), |_| Some(animation.clone())).is_empty());
            assert_eq!(c.sync(&playing, at(2.5), |_| Some(animation.clone())), vec![playing[0].id]);
            c.resync_animations(at(2.6));
            assert!(c.sync(&playing, at(3.0), |_| Some(animation.clone())).is_empty());
            assert!(c.motions.is_empty());
            c.resync_animations(at(3.25));
            c.sync(&playing, at(3.5), |_| Some(animation.clone()));
            assert!(c.motions.is_empty(), "completed signaled motions stay completed");
        }
    }

    #[test]
    fn resync_during_a_pause_resumes_from_the_expected_clock() {
        let rig = rig();
        let animation = swing(&rig);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        let playing = [signal(Uuid::from_u128(79), 1, t0)];
        for synchronized in [false, true] {
            let mut c = Controller {
                synchronized,
                ..Default::default()
            };
            c.sync(&playing, t0, |_| Some(animation.clone()));
            c.set_paused(true, at(0.25));
            c.resync_animations(at(1.0));
            c.sync(&playing, at(1.5), |_| Some(animation.clone()));
            c.set_paused(false, at(1.75));
            c.sync(&playing, at(2.0), |_| Some(animation.clone()));
            let expected = if synchronized { 1.0 } else { 0.25 };
            assert!((c.motions[0].local_time(at(2.0)) - expected).abs() < 1e-6);
        }
    }

    #[test]
    fn resync_keeps_an_explicit_preview_clock() {
        let rig = rig();
        let animation = swing(&rig);
        let t0 = Instant::now();
        let id = Uuid::from_u128(80);
        let playing = [signal(id, 1, t0)];
        let mut c = Controller::default();
        c.set_preview_clock(Some((Some(id), t0)));
        c.sync(&playing, t0, |_| Some(animation.clone()));
        c.resync_animations(t0 + Duration::from_secs(1));
        c.sync(&playing, t0 + Duration::from_millis(1250), |_| Some(animation.clone()));
        assert!((c.motions[0].local_time(t0 + Duration::from_millis(1250)) - 1.25).abs() < 1e-6);
    }

    #[test]
    fn resync_scene_restarts_all_residents_and_control_avatars_at_one_instant() {
        let library = Arc::new(super::super::avatar::AvatarLibrary::load());
        let animation = swing(&library.rig);
        let mut scene = super::super::Scene::new(std::path::PathBuf::new(), library);
        let t0 = Instant::now();
        for i in 0..3 {
            let start = t0 + Duration::from_millis(i * 200);
            let mut controller = Controller {
                control: i == 2,
                ..Default::default()
            };
            controller.sync(&[signal(Uuid::from_u128(81), 1, start)], start, |_| Some(animation.clone()));
            scene.motions.insert(Uuid::from_u128(u128::from(i) + 1), Box::new(controller));
        }
        let restart = t0 + Duration::from_secs(1);
        scene.resync_animations(restart);
        assert_eq!(scene.motions.len(), 3);
        for controller in scene.motions.values() {
            assert!((controller.motions[0].local_time(restart + Duration::from_millis(250)) - 0.25).abs() < 1e-6);
        }
    }

    /// Both skeleton kinds use Legacy timing until the preference opts in.
    /// A live switch joins receipt time; switching back preserves the current
    /// phase and suspends again at the next edit, without restarting the loop.
    #[test]
    fn animation_clock_mode_switches_live_for_avatars_and_animesh() {
        let rig = rig();
        let anim = swing(&rig);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        let playing = [signal(Uuid::from_u128(77), 1, t0)];
        let elbow = rig.names["mElbowLeft"];
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let mut sample = |c: &mut Controller, now| {
            c.sync(&playing, now, |_| Some(anim.clone()));
            c.evaluate(&rig, now, None, &mut out);
            c.rot[elbow]
        };
        for control in [false, true] {
            let mut c = if control {
                Controller::for_control_avatar()
            } else {
                Controller::default()
            };
            let mut reference = Controller {
                control,
                ..synchronized_controller()
            };
            assert!(!c.synchronized);
            c.sync(&playing, at(0.0), |_| None);
            assert!(
                sample(&mut c, at(0.75)).abs_diff_eq(sample(&mut reference, at(0.0)), 1e-6),
                "Legacy starts at loading"
            );
            let held = sample(&mut c, at(1.0));
            c.set_paused(true, at(1.0));
            assert!(sample(&mut c, at(4.0)).abs_diff_eq(held, 1e-6));
            c.set_paused(false, at(4.5));
            assert!(sample(&mut c, at(4.5)).abs_diff_eq(held, 1e-6), "Legacy resumes the held pose");
            c.set_synchronized(true);
            assert!(
                sample(&mut c, at(4.5)).abs_diff_eq(sample(&mut reference, at(4.5)), 1e-6),
                "opt-in catches up immediately"
            );
            sample(&mut c, at(5.0));
            c.set_paused(true, at(5.0));
            c.set_paused(false, at(6.25));
            let phase = sample(&mut c, at(6.25));
            assert!(
                phase.abs_diff_eq(sample(&mut reference, at(6.25)), 1e-6),
                "synchronized edits keep receipt time"
            );
            c.set_synchronized(false);
            assert!(
                sample(&mut c, at(6.25)).abs_diff_eq(phase, 1e-6),
                "opting out keeps the current phase"
            );
            let held = sample(&mut c, at(7.0));
            c.set_paused(true, at(7.0));
            c.set_paused(false, at(9.0));
            assert!(sample(&mut c, at(9.0)).abs_diff_eq(held, 1e-6), "Legacy suspends again");
            assert_eq!(c.motions.len(), 1, "switching does not restart a loop");
            c.set_paused(true, at(10.0));
            c.set_synchronized(true);
            c.set_paused(false, at(12.25));
            assert!(
                sample(&mut c, at(12.25)).abs_diff_eq(sample(&mut reference, at(12.25)), 1e-6),
                "enabling during an edit rejoins on release"
            );
        }
    }

    #[test]
    fn the_look_at_line_leaves_from_between_the_eyes() {
        let close = |a: Option<Vec3>, b: Vec3| a.is_some_and(|a| a.distance(b) < 1e-5);
        let eyes = (Vec3::new(0.1, 0.036, 1.7), Vec3::new(0.1, -0.036, 1.7));
        let between = Vec3::new(0.1, 0.0, 1.7);
        // the Bento eyes where the system ones are: the system eyes
        assert!(close(eyes_between(Some(eyes), Some(eyes), None), between));
        // a mesh head moved its Bento eyes: those
        let moved = (Vec3::new(0.12, 0.03, 1.72), Vec3::new(0.12, -0.03, 1.72));
        assert!(close(eyes_between(Some(eyes), Some(moved), None), Vec3::new(0.12, 0.0, 1.72)));
        // no eyes: in front of the head joint, turned with it
        let head = (Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), Vec3::new(0.0, 0.0, 1.6));
        assert!(close(eyes_between(None, None, Some(head)), Vec3::new(0.0, 0.098, 1.679)));
        assert_eq!(eyes_between(None, None, None), None);
    }

    #[test]
    fn the_mouselook_camera_follows_the_left_system_eye_not_the_bento_ones() {
        let close = |a: Option<Vec3>, b: Vec3| a.is_some_and(|a| a.distance(b) < 1e-5);
        let left = Vec3::new(0.1, 0.036, 1.7);
        let bento = (left, Vec3::new(0.1, -0.036, 1.7));
        // a vehicle's sit animation raised the left system eye 1.5 m to its
        // periscope; the right one and the Bento eyes stayed in the head
        // (#4606): the camera goes up the whole 1.5 m, the look-at line
        // keeps the Bento eyes
        let raised = left + Vec3::Z * 1.5;
        let system = (raised, Vec3::new(0.1, -0.036, 1.7));
        assert!(close(camera_eye(Some(system.0), None), Vec3::new(0.1, 0.036, 3.2)));
        assert!(close(eyes_between(Some(system), Some(bento), None), Vec3::new(0.1, 0.0, 1.7)));
        // a mesh head that moved only its Bento eyes leaves the camera at the
        // left system eye, as the Legacy Viewer's mEyeLeftp does
        let moved = (Vec3::new(0.12, 0.03, 1.72), Vec3::new(0.12, -0.03, 1.72));
        assert!(close(camera_eye(Some(left), None), left));
        assert!(close(eyes_between(Some(bento), Some(moved), None), Vec3::new(0.12, 0.0, 1.72)));
        // no eye: in front of the head joint
        let head = (Quat::IDENTITY, Vec3::new(0.0, 0.0, 1.6));
        assert!(close(camera_eye(None, Some(head)), Vec3::new(0.098, 0.0, 1.679)));
        assert_eq!(camera_eye(None, None), None);
    }

    fn signal(id: Uuid, sequence: i32, start: Instant) -> PlayingAnimation {
        PlayingAnimation {
            id,
            sequence,
            sequence_start: start,
            continuous_start: start,
        }
    }

    #[test]
    fn unchanged_signals_keep_fading_in_and_retry_pending_assets() {
        let clip = bend(&rig(), 0.7, 1.0);
        let mut c = Controller::default();
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        let a = signal(Uuid::from_u128(42), 1, now);
        let b = signal(Uuid::from_u128(43), 1, now);
        let both = [a, b];
        c.sync(&both, now, |id| (*id == a.id).then(|| clip.clone()));
        assert_eq!(c.motion_count(), 1);
        c.sync(&both, at(125), |id| {
            assert_eq!(*id, b.id);
            Some(clip.clone())
        });
        assert_eq!(c.motion_count(), 2);
        let weight = c.motions[1].weight;
        c.sync(&both, at(500), |_| panic!("already loaded"));
        assert!(c.motions[1].weight > weight && c.motions[0].weight > 0.0);
        assert!(c.motions.iter().all(|m| m.stop.is_none()));
        // Same length and same first signal, but the second UUID has gone.
        c.sync(&[a, a], at(750), |_| panic!("already loaded"));
        assert_eq!(c.motions[0].stop, Some(at(750)));
        assert_eq!(c.motions[1].stop, None);
        assert!(!c.signals.contains_key(&b.id));
    }

    #[test]
    fn animation_speed_reanchors_phase_and_freezes_while_paused() {
        let rig = rig();
        let animation = Arc::new(BoundAnim::bind(
            Animation {
                base_priority: 1,
                duration: 8.0,
                emote_name: String::new(),
                loop_in: 0.0,
                loop_out: 8.0,
                looping: true,
                ends_after: None,
                ease_in: 0.0,
                ease_out: 0.0,
                hand_pose: 0,
                joints: Vec::<aurora_assets::JointMotion>::new(),
            },
            &rig,
        ));
        let start = Instant::now();
        let at = |seconds: f64| start + Duration::from_secs_f64(seconds);
        let id = Uuid::from_u128(0xA11CE);
        let mut controller = Controller::default();
        controller.set_time_factor(0.5, start);
        controller.sync(&[signal(id, 1, start)], start, |_| Some(animation.clone()));
        assert!((controller.playing(at(2.0))[0].2 - 1.0).abs() < 1e-6);

        controller.set_time_factor(2.0, at(2.0));
        assert!(
            (controller.playing(at(2.0))[0].2 - 1.0).abs() < 1e-6,
            "speed change keeps the phase"
        );
        assert!((controller.playing(at(3.0))[0].2 - 3.0).abs() < 1e-6);

        controller.set_paused(true, at(3.0));
        controller.set_paused(false, at(5.0));
        assert!(
            (controller.playing(at(5.0))[0].2 - 3.0).abs() < 1e-6,
            "pause does not advance the phase"
        );
        assert!((controller.playing(at(5.5))[0].2 - 4.0).abs() < 1e-6);
    }

    #[test]
    fn animation_speed_controls_clamp_and_slow_motion_only_scales_our_avatar() {
        assert_eq!(adjusted_animation_speed(1.9, 0.1), 2.0);
        assert_eq!(adjusted_animation_speed(2.0, 0.1), 2.0);
        assert_eq!(adjusted_animation_speed(0.2, -0.1), 0.1);
        assert_eq!(adjusted_animation_speed(0.1, -0.1), 0.1);
        // ten steps down then ten up land exactly back on 1.0 (no f32 drift)
        let mut speed = 1.0;
        for _ in 0..10 {
            speed = adjusted_animation_speed(speed, -0.1);
        }
        assert_eq!(speed, 0.1);
        for _ in 0..9 {
            speed = adjusted_animation_speed(speed, 0.1);
        }
        assert_eq!(speed, 1.0);
        assert_eq!(effective_animation_speed(1.5, true, true), 0.2);
        assert_eq!(effective_animation_speed(1.5, true, false), 1.5);
        assert_eq!(effective_animation_speed(1.5, false, true), 1.5);
    }

    /// The import preview's timeline drives its own clock: the session speed
    /// must not scale the sampled pose against the preview's seek bar.
    #[test]
    fn animation_speed_leaves_the_import_preview_timeline_alone() {
        let rig = rig();
        let animation = Arc::new(BoundAnim::bind(
            Animation {
                base_priority: 1,
                duration: 8.0,
                emote_name: String::new(),
                loop_in: 0.0,
                loop_out: 8.0,
                looping: true,
                ends_after: None,
                ease_in: 0.0,
                ease_out: 0.0,
                hand_pose: 0,
                joints: Vec::<aurora_assets::JointMotion>::new(),
            },
            &rig,
        ));
        let start = Instant::now();
        let id = Uuid::from_u128(0xB0B);
        let mut controller = Controller::default();
        controller.set_preview_clock(Some((Some(id), start)));
        controller.set_time_factor(0.2, start);
        let sample = start + Duration::from_secs(3);
        controller.sync(&[signal(id, 1, start)], sample, |_| Some(animation.clone()));
        assert!((controller.playing(sample)[0].2 - 3.0).abs() < 1e-6);
    }

    /// The import preview's clip leads the motions whichever started first,
    /// so it wins an equal-priority tie with an AO motion started after it.
    #[test]
    fn the_previewed_clip_leads_a_motion_started_after_it() {
        let xml = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/character/avatar_skeleton.xml")).expect("skeleton");
        let rig = Rig::new(&Skeleton::parse(&xml).expect("parse"));
        let (clip, ao) = (bend(&rig, 0.5, 0.0), bend(&rig, -0.5, 0.0));
        let (imported, base) = (Uuid::from_u128(0x1), Uuid::from_u128(0x2));
        let start = Instant::now();
        let mut controller = Controller::default();
        controller.set_preview_clock(Some((Some(imported), start)));
        let get = |id: &Uuid| Some(if *id == imported { clip.clone() } else { ao.clone() });
        controller.sync(&[signal(imported, 1, start)], start, get);
        let later = start + Duration::from_secs(1);
        controller.sync(&[signal(base, 2, later), signal(imported, 1, start)], later, get);
        assert_eq!(controller.motions[0].id, imported, "the AO motion started later does not lead");
        assert_eq!(controller.motions.len(), 2);
    }

    /// The rig at rest must give the SL joint world matrices (own scale
    /// included): rigged meshes' inverse bind matrices are built for them.
    #[test]
    fn rest_pose_matches_sl_joint_matrices() {
        let xml = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/character/avatar_skeleton.xml")).expect("skeleton");
        let sk = Skeleton::parse(&xml).expect("parse");
        let rig = Rig::new(&sk);
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        synchronized_controller().evaluate(&rig, Instant::now(), None, &mut out);
        for (j, joint) in sk.joints.iter().enumerate().take(rig.len()) {
            let m = Mat4::from_cols_array_2d(&out[j]);
            let d = (m - joint.world).to_cols_array().iter().fold(0.0f32, |a, v| a.max(v.abs()));
            assert!(d < 1e-4, "{}: {d}", joint.name);
        }
        // a collision volume keeps its own scale
        let cv = rig.names["CHEST"];
        let (s, _, _) = Mat4::from_cols_array_2d(&out[cv]).to_scale_rotation_translation();
        assert!((s - sk.joints[cv].scale).length() < 1e-4);
    }

    fn bend(rig: &Rig, angle: f32, ease: f32) -> Arc<BoundAnim> {
        let anim = Animation {
            base_priority: 2,
            duration: 1.0,
            emote_name: String::new(),
            loop_in: 0.0,
            loop_out: 1.0,
            looping: true,
            ends_after: None,
            ease_in: ease,
            ease_out: ease,
            hand_pose: 0,
            joints: vec![aurora_assets::JointMotion {
                joint_name: "mElbowLeft".into(),
                priority: -1,
                rot_keys: vec![aurora_assets::anim::RotKey {
                    time: 0.0,
                    rotation: Quat::from_rotation_z(angle),
                }],
                pos_keys: Vec::new(),
            }],
        };
        Arc::new(BoundAnim::bind(anim, rig))
    }

    /// Stand stops while walk is still loading: the elbow eases out, then
    /// keeps its last pose instead of going back to the T-pose; walk blends in
    /// once it arrives (LLMotionController, LLJointStateBlender).
    #[test]
    fn motions_ease_and_hold_the_pose() {
        let xml = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/character/avatar_skeleton.xml")).expect("skeleton");
        let rig = Rig::new(&Skeleton::parse(&xml).expect("parse"));
        let elbow = rig.names["mElbowLeft"];
        let (stand, walk) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let (a_stand, a_walk) = (bend(&rig, 0.5, 0.5), bend(&rig, -0.5, 0.5));
        let mut c = synchronized_controller();
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let t0 = Instant::now();
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        let mut angle = |c: &mut Controller, t: Instant| {
            c.evaluate(&rig, t, None, &mut out);
            c.rot[elbow].to_axis_angle().1 * c.rot[elbow].to_axis_angle().0.z.signum()
        };
        c.sync(&[signal(stand, 1, t0)], at(0.0), |_| Some(a_stand.clone()));
        c.sync(&[signal(stand, 1, t0)], at(1.0), |_| Some(a_stand.clone()));
        assert!((angle(&mut c, at(1.0)) - 0.5).abs() < 1e-3);
        // stand stopped, walk not loaded yet: still easing out at full pose
        c.sync(&[signal(walk, 2, at(2.0))], at(2.0), |id| (*id == stand).then(|| a_stand.clone()));
        c.sync(&[signal(walk, 2, at(2.0))], at(2.25), |id| (*id == stand).then(|| a_stand.clone()));
        assert!((angle(&mut c, at(2.25)) - 0.5).abs() < 1e-3);
        // ease out over: no motion left, the last pose is held
        c.sync(&[signal(walk, 2, at(2.0))], at(3.0), |_| None);
        assert!(c.motions.is_empty());
        assert!((angle(&mut c, at(3.0)) - 0.5).abs() < 1e-3);
        // walk arrives and is applied (alone on the joint: full rotation)
        c.sync(&[signal(walk, 2, at(2.0))], at(3.1), |_| Some(a_walk.clone()));
        c.sync(&[signal(walk, 2, at(2.0))], at(3.2), |_| Some(a_walk.clone()));
        assert!((angle(&mut c, at(3.2)) + 0.5).abs() < 1e-3);
        // a new stand eases in over walk (same priority, newer first)
        c.sync(&[signal(walk, 2, at(2.0)), signal(stand, 3, at(4.0))], at(4.0), |id| {
            Some(if *id == stand { a_stand.clone() } else { a_walk.clone() })
        });
        c.sync(&[signal(walk, 2, at(2.0)), signal(stand, 3, at(4.0))], at(4.25), |id| {
            Some(if *id == stand { a_stand.clone() } else { a_walk.clone() })
        });
        let mid = angle(&mut c, at(4.25));
        assert!(mid > -0.4 && mid < 0.4, "{mid}");
    }

    fn rig() -> Rig {
        let xml = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/character/avatar_skeleton.xml")).expect("skeleton");
        Rig::new(&Skeleton::parse(&xml).expect("parse"))
    }

    #[test]
    fn pose_joints_follow_the_final_rig_names() {
        let mut rig = rig();
        assert_eq!(rig.pose_joints.look.eye_l, rig.names.get("mEyeLeft").copied());
        assert_eq!(rig.pose_joints.legs[1][1], rig.names.get("mKneeRight").copied());
        assert_eq!(rig.pose_joints.body[7], rig.names.get("mChest").copied());
        rig.names.remove("mEyeLeft");
        rig.names.remove("mPelvis");
        let index = rig.len();
        rig.add_attachment_points(&[("mEyeLeft".into(), Some(rig.pelvis), Vec3::ZERO, Quat::IDENTITY)]);
        assert_eq!(rig.pose_joints.look.eye_l, Some(index));
        assert_eq!(rig.pose_joints.pelvis, None);
        assert_eq!(rig.pose_joints.body[9], None);
        assert_eq!(rig.pose_joints.look.pelvis, Some(rig.pelvis));
    }

    #[test]
    fn packed_world_columns_match_glam_in_palette_order_including_tails() {
        let q = Quat::from_rotation_x(0.61) * Quat::from_rotation_z(-0.74);
        let mut joints = [
            (Vec3A::X, Quat::IDENTITY),
            (Vec3A::Y, q),
            (Vec3A::Z, -q),
            (Vec3A::ZERO, Quat::from_rotation_y(1.0)),
            (Vec3A::ONE, q.conjugate()),
            (Vec3A::new(-0.0, 0.0, -0.0), q),
            (-Vec3A::X, Quat::from_rotation_z(1.0)),
            (-Vec3A::Y, Quat::IDENTITY),
            (-Vec3A::Z, q),
        ];
        let mut scale = [Vec3::new(1.25, -0.5, 0.91); 9];
        scale[0] = Vec3::new(-0.0, 0.0, f32::from_bits(1));
        scale[3] = Vec3::new(-1.0, f32::MIN_POSITIVE, f32::MAX);
        for rotation in [q, Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0)] {
            joints[5].1 = rotation;
            for n in 0..=joints.len() {
                let mut emitted = 0;
                Rig::emit_world_matrices(&joints[..n], &scale[..n], |j, matrix| {
                    assert_eq!(j, emitted);
                    let (p, q) = joints[j];
                    let expected = Mat4::from_scale_rotation_translation(scale[j], q, p.into());
                    assert_eq!(matrix.to_cols_array().map(f32::to_bits), expected.to_cols_array().map(f32::to_bits));
                    emitted += 1;
                });
                assert_eq!(emitted, n);
            }
        }
    }

    #[test]
    fn full_palette_matches_depth_first_with_a_late_parent_and_a_disconnected_cycle() {
        let mut rig = rig();
        let root = rig.len();
        rig.add_attachment_points(&[("Later root".into(), None, Vec3::X, Quat::from_rotation_y(0.7))]);
        rig.parent[rig.pelvis] = Some(root);
        let mut scale = rig.scale.clone();
        scale[root] = Vec3::new(1.1, -0.75, 0.94);
        let wrist = rig.names["mWristRight"];
        let offset = Vec3::new(0.03, -0.15, 0.2);
        for parent in [rig.parent[wrist], Some(wrist)] {
            rig.parent[wrist] = parent;
            (rig.order, rig.world_order) = traversal_orders(&rig.parent);
            assert_eq!(rig.world_order.links.len() == rig.len(), parent != Some(wrist));
            let world = rig.world_with(&rig.local_rot, offset, &rig.local_pos, &scale);
            let bits = |m: Mat4| m.to_cols_array().map(f32::to_bits);
            rig.with_world_joints(&rig.order, &rig.local_rot, offset, &rig.local_pos, &scale, |joints| {
                for (j, &transform) in joints.iter().enumerate() {
                    assert_eq!(bits(world[j]), bits(rig.world_matrix(j, transform, &scale)), "joint {j}");
                }
            });
        }
    }

    #[test]
    fn world_palette_matches_separate_position_and_rotation_buffers_bit_for_bit() {
        let mut rig = rig();
        rig.add_attachment_points(&[
            ("Root point".to_owned(), None, Vec3::X, Quat::from_rotation_y(0.7)),
            (
                "Hand point".to_owned(),
                Some(rig.names["mWristLeft"]),
                Vec3::Y,
                Quat::from_rotation_x(0.3),
            ),
        ]);
        let mut rotations = rig.local_rot.clone();
        let mut positions = rig.local_pos.clone();
        let mut scales = rig.scale.clone();
        for i in 0..rig.len() {
            rotations[i] *= Quat::from_rotation_z(i as f32 * 0.023);
            positions[i].y += (i % 5) as f32 * 0.001;
            scales[i] *= Vec3::new(if i % 17 == 0 { -0.75 } else { 1.1 }, 0.95, 1.03);
        }
        let pelvis = Vec3::new(-0.2, 0.08, 0.33);
        for len in [rig.len(), rig.len() / 2, 0] {
            let mut world_pos = vec![Vec3::ZERO; rig.len()];
            let mut world_rot = vec![Quat::IDENTITY; rig.len()];
            for &j in &rig.order {
                let parent = rig.parent[j];
                let scale = parent.and_then(|p| scales[..len].get(p)).unwrap_or(&rig.parent_scale[j]);
                let mut local = positions[..len].get(j).copied().unwrap_or(rig.local_pos[j]) * *scale;
                if j == rig.pelvis {
                    local += pelvis;
                }
                if let Some(p) = parent {
                    world_pos[j] = world_pos[p] + world_rot[p] * local;
                    world_rot[j] = (world_rot[p] * rotations[j]).normalize();
                } else {
                    world_pos[j] = local;
                    world_rot[j] = rotations[j];
                }
            }
            let bits = |m: Mat4| m.to_cols_array().map(f32::to_bits);
            let mut next = 0;
            rig.for_each_world_matrix(&rotations, pelvis, &positions[..len], &scales[..len], |j, matrix| {
                assert_eq!(j, next);
                next += 1;
                let scale = scales[..len].get(j).copied().unwrap_or(rig.scale[j]);
                let expected = Mat4::from_scale_rotation_translation(scale, world_rot[j], world_pos[j]);
                assert_eq!(bits(matrix), bits(expected), "joint {j}");
            });
            assert_eq!(next, rig.len());
        }
    }

    #[test]
    fn partial_palette_still_records_the_unconstrained_eyes_and_leaves_other_slots_intact() {
        let rig = rig();
        let rest = rig.world(&rig.local_rot, Vec3::ZERO);
        let mut c = Controller::for_control_avatar();
        let now = Instant::now();
        let sentinel = [[-9.0; 4]; 4];
        let mut out = vec![sentinel; PALETTE_JOINTS];
        c.evaluate(&rig, now, None, &mut out);
        c.paused_at = Some(now);
        c.constraint_pelvis = Vec3::new(0.2, 0.15, 0.1);
        let eye = rig.names["mEyeLeft"];
        c.pos_delta[eye] = Vec3::new(0.05, 0.03, -0.02);
        c.pos_delta[rig.pelvis] = Vec3::Z;
        let mut translated = rig.local_pos.clone();
        translated[eye] += c.pos_delta[eye];
        let held = rig.world_with(&rig.local_rot, Vec3::ZERO, &translated, &rig.scale);
        for len in [0, eye, rig.len(), PALETTE_JOINTS] {
            out.fill(sentinel);
            c.evaluate(&rig, now, None, &mut out[..len]);
            let expected = if len > eye { held[eye] } else { rest[eye] }.w_axis.truncate();
            assert_eq!(c.posed.eye_l.expect("left eye").1, expected);
            assert!(out[len.min(rig.len())..].iter().all(|slot| *slot == sentinel));
            if len > eye {
                assert_eq!(
                    Mat4::from_cols_array_2d(&out[eye]).w_axis.truncate(),
                    expected + c.constraint_pelvis
                );
            }
        }
    }

    #[test]
    fn unkeyed_native_rotation_stays_only_while_paused() {
        let rig = rig();
        let knee = rig.names["mKneeLeft"];
        let mut c = Controller {
            legacy_ground: Some(grounding::Frame {
                to_world: Mat4::IDENTITY,
                contact: None,
                velocity_z: 0.0,
                sole_height: None,
                max_height: 0.4,
                standing_anchor: false,
            }),
            ..Default::default()
        };
        let now = Instant::now();
        let stand = crate::ao::State::Standing.motion();
        // Stand with no knee track, after a previous correction of that knee.
        c.sync(&[signal(stand, 1, now)], now, |_| Some(bend(&rig, 0.4, 0.0)));
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); rig.len()];
        c.evaluate(&rig, now, None, &mut out);
        assert!(c.legacy_held);
        let correction = Quat::from_rotation_y(0.5);
        c.legacy_rot[knee] = correction;
        c.set_paused(true, now);
        c.evaluate(&rig, now, None, &mut out);
        assert_eq!(c.legacy_rot[knee], correction);
        let next = now + Duration::from_millis(100);
        c.set_paused(false, next);
        c.evaluate(&rig, next, None, &mut out);
        assert_eq!(c.legacy_rot[knee], c.rot[knee]);
    }

    fn gait_clip(rig: &Rig, priority: i32, angle: f32) -> Arc<BoundAnim> {
        let mut animation = bend(rig, angle, 0.0).anim.clone();
        animation.base_priority = 0;
        animation.joints[0].joint_name = "mKneeLeft".into();
        animation.joints[0].priority = priority;
        Arc::new(BoundAnim::bind(animation, rig))
    }

    #[test]
    fn native_gaits_do_not_cover_low_priority_hud_animations_on_start_or_restart() {
        use crate::own_motion::{ANIM_RUN, ANIM_WALK};
        let rig = rig();
        let knee = rig.names["mKneeLeft"];
        let old = gait_clip(&rig, 3, -0.7);
        let modern = gait_clip(&rig, 0, -0.7);
        let epoch = Instant::now();
        let at = |seconds| epoch + Duration::from_secs(seconds);
        let hud_id = Uuid::from_u128(99001);
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        for (stock, male, asset) in [
            (ANIM_WALK, false, uuid::uuid!("d60c41d2-7c24-7074-d3fa-6101cea22a51")),
            (ANIM_WALK, true, uuid::uuid!("33339176-7ddc-9397-94a4-bf3403cbc8f5")),
            (ANIM_RUN, false, uuid::uuid!("85995026-eade-5d78-d364-94a64512cb66")),
            (ANIM_RUN, true, uuid::uuid!("1ab1b236-cd08-21e6-0cbc-0d923fc6eca2")),
        ] {
            for priority in [1, 2, 3] {
                let hud = gait_clip(&rig, priority, 0.4);
                let get = |id: &Uuid| {
                    Some(if *id == stock {
                        old.clone()
                    } else if *id == asset {
                        modern.clone()
                    } else {
                        assert_eq!(*id, hud_id);
                        hud.clone()
                    })
                };
                let hud_signal = signal(hud_id, 1, epoch);
                // The old priority-three gait reproduces the loss of the HUD
                // pose, including an equal-priority HUD when stock starts last.
                let mut baseline = synchronized_controller();
                baseline.sync(&[hud_signal], epoch, get);
                baseline.sync(&[hud_signal, signal(stock, 2, at(1))], at(1), get);
                baseline.evaluate(&rig, at(1), None, &mut out);
                assert!(baseline.rot[knee].angle_between(Quat::from_rotation_z(-0.7)) < 1e-5);

                let mut controller = synchronized_controller();
                controller.sync_avatar(&[hud_signal], male, epoch, get);
                for sequence in 2..=4 {
                    let now = at(sequence as u64);
                    let native = signal(stock, sequence, now);
                    assert!(controller.sync_avatar(&[hud_signal, native], male, now, get).is_empty());
                    controller.evaluate(&rig, now, None, &mut out);
                    assert!(controller.rot[knee].angle_between(Quat::from_rotation_z(0.4)) < 1e-5);
                    assert_eq!(controller.signals[&stock], native, "keep the protocol UUID and clocks");
                    assert!(
                        controller
                            .motions
                            .iter()
                            .any(|motion| motion.id == stock && Arc::ptr_eq(&motion.anim, &modern))
                    );
                    controller.sync_avatar(&[hud_signal], male, now + Duration::from_millis(100), get);
                }
                // Cycling the HUD does not allow the native gait to return.
                let next_hud = signal(Uuid::from_u128(99002), 5, at(5));
                controller.sync_avatar(&[signal(stock, 6, at(5)), next_hud], male, at(5), |id| {
                    assert_ne!(*id, stock, "never fetch the old priority-three asset");
                    Some(if *id == asset { modern.clone() } else { hud.clone() })
                });
                controller.evaluate(&rig, at(5), None, &mut out);
                assert!(controller.rot[knee].angle_between(Quat::from_rotation_z(0.4)) < 1e-5);
            }
        }
    }

    #[test]
    fn bundled_native_gaits_are_ready_offline_and_leave_hud_legs_in_charge() {
        use crate::own_motion::{ANIM_RUN, ANIM_WALK};
        let rig = rig();
        let knee = rig.names["mKneeLeft"];
        let mut streamer = AnimStreamer::new(PathBuf::new());
        default_motions::register(&mut streamer, &rig);
        let hud_id = Uuid::from_u128(99003);
        streamer.insert(hud_id, gait_clip(&rig, 1, 0.4));
        let epoch = Instant::now();
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        for stock in [ANIM_WALK, ANIM_RUN] {
            for male in [false, true] {
                let asset = default_motions::walk_run_asset(stock, male);
                assert!(streamer.asset_settled(&asset), "native motion ready before any fetch");
                let clip = streamer.peek(&asset).expect("bundled gait");
                assert!(clip.anim.looping);
                assert_eq!(clip.anim.base_priority, 0);
                for joint in [
                    "mPelvis",
                    "mHipLeft",
                    "mKneeLeft",
                    "mAnkleLeft",
                    "mHipRight",
                    "mKneeRight",
                    "mAnkleRight",
                ] {
                    let track = clip.anim.joints.iter().find(|track| track.joint_name == joint).expect("leg track");
                    assert_eq!(track.priority, 0, "{asset}: {joint}");
                    assert!(!track.rot_keys.is_empty());
                }
                let mut controller = synchronized_controller();
                let signals = [signal(hud_id, 1, epoch), signal(stock, 2, epoch)];
                controller.sync_avatar(&signals, male, epoch, |id| streamer.get(id));
                let now = epoch + Duration::from_secs(1);
                controller.sync_avatar(&signals, male, now, |id| streamer.get(id));
                controller.evaluate(&rig, now, None, &mut out);
                assert!(controller.rot[knee].angle_between(Quat::from_rotation_z(0.4)) < 1e-5);
            }
        }
    }

    #[test]
    fn native_gaits_wait_for_modern_assets_and_change_sex_without_restarting() {
        use crate::own_motion::ANIM_RUN;
        let rig = rig();
        let female = default_motions::walk_run_asset(ANIM_RUN, false);
        let male = default_motions::walk_run_asset(ANIM_RUN, true);
        let female_clip = gait_clip(&rig, 0, 0.3);
        let male_clip = gait_clip(&rig, 0, -0.3);
        let epoch = Instant::now();
        let at = |seconds| epoch + Duration::from_secs(seconds);
        let playing = [signal(ANIM_RUN, 7, epoch)];
        let mut controller = synchronized_controller();
        controller.sync_avatar(&playing, false, epoch, |id| {
            assert_eq!(*id, female, "no old-asset fallback while loading");
            None
        });
        assert!(controller.motions.is_empty());
        controller.sync_avatar(&playing, false, at(1), |_| Some(female_clip.clone()));
        let activation = controller.motions[0].continuous_activation;
        controller.sync_avatar(&playing, true, at(2), |id| {
            assert_eq!(*id, male);
            None
        });
        assert!(Arc::ptr_eq(&controller.motions[0].anim, &female_clip));
        controller.sync_avatar(&playing, true, at(3), |id| {
            assert_eq!(*id, male);
            Some(male_clip.clone())
        });
        assert_eq!(controller.motions.len(), 1);
        assert!(Arc::ptr_eq(&controller.motions[0].anim, &male_clip));
        assert_eq!(controller.motions[0].continuous_activation, activation);
        assert_eq!(controller.motions[0].weight, 1.0);
        assert_eq!(controller.signals[&ANIM_RUN], playing[0]);
        // Control avatars keep the exact animation requested, even when it is
        // a stock UUID. Their caller uses sync, not avatar remapping.
        let mut control = Controller::for_control_avatar();
        control.sync(&playing, at(3), |id| {
            assert_eq!(*id, ANIM_RUN);
            Some(female_clip.clone())
        });
        assert_eq!(control.motions[0].id, ANIM_RUN);
    }

    /// The elbow swings from 0 to 1 rad and back over 2 s, in a loop.
    fn swing(rig: &Rig) -> Arc<BoundAnim> {
        let key = |time: f32, angle: f32| aurora_assets::anim::RotKey {
            time,
            rotation: Quat::from_rotation_z(angle),
        };
        let anim = Animation {
            base_priority: 2,
            duration: 2.0,
            emote_name: String::new(),
            loop_in: 0.0,
            loop_out: 2.0,
            looping: true,
            ends_after: None,
            ease_in: 0.0,
            ease_out: 0.0,
            hand_pose: 0,
            joints: vec![aurora_assets::JointMotion {
                joint_name: "mElbowLeft".into(),
                priority: -1,
                rot_keys: vec![key(0.0, 0.0), key(1.0, 1.0), key(2.0, 0.0)],
                pos_keys: Vec::new(),
            }],
        };
        Arc::new(BoundAnim::bind(anim, rig))
    }

    /// Editing freezes the pose, then both kinds of skeleton rejoin the
    /// uninterrupted reference, including after a long second edit.
    #[test]
    fn edited_avatars_and_animesh_rejoin_the_reference_phase_on_release() {
        let rig = rig();
        let elbow = rig.names["mElbowLeft"];
        let a = swing(&rig);
        let id = Uuid::from_u128(7);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        for control in [false, true] {
            let mut c = Controller {
                control,
                synchronized: true,
                ..Default::default()
            };
            let mut reference = Controller {
                control,
                synchronized: true,
                ..Default::default()
            };
            let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
            let mut angle = |c: &mut Controller, t: Instant| {
                c.sync(&[signal(id, 1, t0)], t, |_| Some(a.clone()));
                c.evaluate(&rig, t, None, &mut out);
                let (axis, angle) = c.rot[elbow].to_axis_angle();
                angle * axis.z.signum()
            };
            assert!(angle(&mut c, at(0.0)).abs() < 1e-3);
            assert!((angle(&mut c, at(0.5)) - 0.5).abs() < 1e-3);
            c.set_paused(true, at(0.5));
            for s in [0.75, 1.0, 2.5] {
                let held = angle(&mut c, at(s));
                assert!((held - 0.5).abs() < 1e-3, "{control}, {s}: {held}");
            }
            c.set_paused(false, at(3.0));
            for s in [3.0, 3.25] {
                assert!((angle(&mut c, at(s)) - angle(&mut reference, at(s))).abs() < 1e-6);
            }
            c.set_paused(true, at(3.25));
            assert!((angle(&mut c, at(607.0)) - 0.75).abs() < 1e-3);
            c.set_paused(false, at(607.9));
            assert!((angle(&mut c, at(607.9)) - angle(&mut reference, at(607.9))).abs() < 1e-6);
            assert_eq!(c.motions[0].continuous_activation, t0);
        }
    }

    /// Changed signals and a newly loaded asset cannot move the edited pose.
    /// Their playback origins still belong to when they were first known.
    #[test]
    fn signals_changed_during_edit_keep_the_pose_frozen_and_rejoin_on_release() {
        let rig = rig();
        let a = swing(&rig);
        let (old, new) = (Uuid::from_u128(8), Uuid::from_u128(9));
        let t0 = Instant::now();
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        let mut c = synchronized_controller();
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        c.sync(&[signal(old, 1, t0)], at(0.0), |_| Some(a.clone()));
        c.sync(&[signal(old, 1, t0)], at(0.5), |_| Some(a.clone()));
        c.evaluate(&rig, at(0.5), None, &mut out);
        let held = out.clone();
        c.set_paused(true, at(0.5));
        c.sync(&[signal(new, 2, at(1.0))], at(1.0), |_| None);
        c.evaluate(&rig, at(1.0), None, &mut out);
        assert_eq!(out, held);
        c.sync(&[signal(new, 2, at(1.0))], at(2.0), |_| Some(a.clone()));
        c.evaluate(&rig, at(2.0), None, &mut out);
        assert_eq!(out, held);
        assert_eq!(c.motions.iter().map(|m| m.id).collect::<Vec<_>>(), [new]);
        c.set_paused(false, at(4.0));
        let m = &c.motions[0];
        assert_eq!(m.activation, at(1.0));
        assert!((m.local_time(at(4.5)) - 1.5).abs() < 1e-6);
    }

    /// A file built like the hiding animations: a pelvis barely keyed, and a
    /// constraint on PELVIS whose source offset is the largest finite value,
    /// eased in over a time the loop never reaches.
    fn pelvis_constraint_file() -> Vec<u8> {
        let mut file = Vec::new();
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&0u16.to_le_bytes());
        file.extend_from_slice(&6i32.to_le_bytes());
        file.extend_from_slice(&0.25f32.to_le_bytes());
        file.push(0);
        file.extend_from_slice(&0.0f32.to_le_bytes());
        file.extend_from_slice(&0.1f32.to_le_bytes());
        file.extend_from_slice(&1i32.to_le_bytes());
        file.extend_from_slice(&0.1f32.to_le_bytes());
        file.extend_from_slice(&0.1f32.to_le_bytes());
        file.extend_from_slice(&1u32.to_le_bytes());
        file.extend_from_slice(&1u32.to_le_bytes());
        file.extend_from_slice(b"mPelvis\0");
        file.extend_from_slice(&4i32.to_le_bytes());
        file.extend_from_slice(&0i32.to_le_bytes());
        file.extend_from_slice(&1i32.to_le_bytes());
        for value in [0u16, 32800, 32767, 32800] {
            file.extend_from_slice(&value.to_le_bytes());
        }
        file.extend_from_slice(&1i32.to_le_bytes());
        file.extend_from_slice(&[0, 0]);
        let volume = *b"PELVIS\0\0\0\0\0\0\0\0\0\0";
        file.extend_from_slice(&volume);
        for value in [0.0, 0.0, f32::MAX] {
            file.extend_from_slice(&value.to_le_bytes());
        }
        file.extend_from_slice(&volume);
        for value in [0.0f32; 6] {
            file.extend_from_slice(&value.to_le_bytes());
        }
        for value in [0.0, 163_840.0, 163_840.0, 163_840.0] {
            file.extend_from_slice(&f32::to_le_bytes(value));
        }
        file
    }

    /// LLKeyframeMotion::applyConstraint's pelvis-only branch: the body goes
    /// out of sight while the head, the eyes and the root stay, and it comes
    /// back with the stop.
    #[test]
    fn pelvis_constraint_carries_the_body_away_until_it_stops() {
        let rig = rig();
        let (animation, constraints) = aurora_assets::anim::parse_animation_with_constraints(&pelvis_constraint_file()).expect("parse");
        assert_eq!(constraints.len(), 1);
        assert_eq!(constraints[0].source_offset.z, f32::MAX);
        let hide = Arc::new(BoundAnim::bind(animation, &rig).with_constraints(&constraints, &rig));
        assert_eq!(hide.constraints.len(), 1);
        let epoch = Instant::now();
        let playing = [signal(Uuid::from_u128(1), 1, epoch)];
        let mut controller = synchronized_controller();
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let translation = |pose: &[[[f32; 4]; 4]], j: usize| Mat4::from_cols_array_2d(&pose[j]).w_axis.truncate();
        controller.evaluate(&rig, epoch, None, &mut pose);
        let rest = translation(&pose, rig.pelvis);
        let head = controller.head_pos().expect("head");
        controller.sync(&playing, epoch, |_| Some(hide.clone()));
        // Mid-loop: at the loop's start the constraint's weight is 0.
        let at = epoch + Duration::from_millis(550);
        controller.sync(&playing, at, |_| Some(hide.clone()));
        controller.evaluate(&rig, at, None, &mut pose);
        let hidden = translation(&pose, rig.pelvis);
        assert!(hidden.is_finite() && hidden.distance(rest) > 1.0e5, "the pelvis left: {hidden}");
        assert!(
            translation(&pose, rig.names["mElbowLeft"]).distance(rest) > 1.0e5,
            "and what hangs from it"
        );
        assert!(
            controller.head_pos().expect("head").distance(head) < 1.0,
            "the head of the camera stays"
        );
        let stopped = at + Duration::from_secs(1);
        controller.sync(&[], stopped, |_| Some(hide.clone()));
        let done = stopped + Duration::from_secs(1);
        controller.sync(&[], done, |_| Some(hide.clone()));
        controller.evaluate(&rig, done, None, &mut pose);
        assert!(translation(&pose, rig.pelvis).distance(rest) < 1.0, "it comes back");
    }

    /// A stronger position at full weight takes the whole blend.
    #[test]
    fn pelvis_constraint_yields_to_a_stronger_full_position() {
        let rig = rig();
        let (animation, constraints) = aurora_assets::anim::parse_animation_with_constraints(&pelvis_constraint_file()).expect("parse");
        let hide = Arc::new(BoundAnim::bind(animation, &rig).with_constraints(&constraints, &rig));
        let strong = Arc::new(BoundAnim::bind(
            Animation {
                base_priority: 5,
                duration: 1.0,
                emote_name: String::new(),
                loop_in: 0.0,
                loop_out: 1.0,
                looping: true,
                ends_after: None,
                ease_in: 0.0,
                ease_out: 0.0,
                hand_pose: 0,
                joints: vec![aurora_assets::JointMotion {
                    joint_name: "mPelvis".into(),
                    priority: -1,
                    rot_keys: Vec::new(),
                    pos_keys: vec![aurora_assets::anim::PosKey {
                        time: 0.0,
                        position: Vec3::ZERO,
                    }],
                }],
            },
            &rig,
        ));
        let epoch = Instant::now();
        let (hide_id, strong_id) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let playing = [signal(hide_id, 1, epoch), signal(strong_id, 1, epoch)];
        let mut controller = synchronized_controller();
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let get = |id: &Uuid| Some(if *id == hide_id { hide.clone() } else { strong.clone() });
        let at = epoch + Duration::from_millis(550);
        let mut alone = synchronized_controller();
        alone.sync(&playing[..1], epoch, get);
        alone.sync(&playing[..1], at, get);
        alone.evaluate(&rig, at, None, &mut pose);
        let pelvis = Mat4::from_cols_array_2d(&pose[rig.pelvis]).w_axis.truncate();
        assert!(pelvis.length() > 1.0e5, "alone, it does carry the pelvis away: {pelvis}");
        controller.sync(&playing, epoch, get);
        controller.sync(&playing, at, get);
        controller.evaluate(&rig, at, None, &mut pose);
        let pelvis = Mat4::from_cols_array_2d(&pose[rig.pelvis]).w_axis.truncate();
        assert!(pelvis.length() < 10.0, "the stronger animation keeps the pelvis: {pelvis}");
    }

    #[test]
    fn name_tag_height_clears_a_deformer_without_following_animated_head_or_bob() {
        let rig = rig();
        let animation = Arc::new(BoundAnim::bind(crate::demo::tags::height_animation(&rig), &rig));
        let epoch = Instant::now();
        let playing = [signal(Uuid::from_u128(261), 1, epoch)];
        let mut controller = synchronized_controller();
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        controller.evaluate(&rig, epoch, None, &mut pose);
        let normal = controller.name_tag_height.expect("rest height");
        controller.sync(&playing, epoch, |_| Some(animation.clone()));
        let mut heads = Vec::new();
        let mut heights = Vec::new();
        for millis in [500, 1500, 2500, 3500, 4500] {
            let now = epoch + Duration::from_millis(millis);
            controller.sync(&playing, now, |_| Some(animation.clone()));
            controller.evaluate(&rig, now, None, &mut pose);
            heads.push(controller.head_pos().expect("head"));
            heights.push(controller.name_tag_height.expect("height"));
        }
        assert!(heights[0] > normal + 0.7, "deformer raises the tag: {normal} -> {heights:?}");
        assert!(heads.windows(2).any(|h| h[0].distance(h[1]) > 0.05), "the head really moves");
        assert!(
            heights.iter().all(|h| (h - heights[0]).abs() < 1e-5),
            "tag height must stay still: {heights:?}"
        );
        for head in heads {
            assert!(
                head.z - rig.local_pos[rig.pelvis].z < heights[0],
                "head stays below the upright envelope"
            );
        }
    }

    /// The eyes' yaw in the head's frame (radians, left positive).
    fn eye_yaw(rig: &Rig, pose: &[[[f32; 4]; 4]]) -> f32 {
        let rot = |name: &str| Mat4::from_cols_array_2d(&pose[rig.names[name]]).to_scale_rotation_translation().1;
        let f = (rot("mHead").inverse() * rot("mEyeLeft")) * Vec3::X;
        f.y.atan2(f.x)
    }

    /// A cleared look-at ("none") stops the head and leaves the eyes on
    /// their last point, as the Legacy Viewer does for any avatar; looking
    /// ahead (no target even for us) brings the eyes straight again at
    /// once, at the same instant, so with the same random eye movement.
    #[test]
    fn eyes_keep_a_cleared_target_and_come_back_ahead() {
        let rig = rig();
        let t0 = Instant::now();
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        let mut controller = synchronized_controller();
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        // looking back over the left shoulder, beyond what the head turns:
        // the eyes at their limit (EYE_ROT_LIMIT_ANGLE), eased in
        controller.look = Some(Vec3::new(-1.0, 1.5, 0.0));
        controller.evaluate(&rig, t0, None, &mut pose);
        controller.evaluate(&rig, at(1.0), None, &mut pose);
        // the random look-away may switch on the frame after a jitter: let
        // it, so the next frames keep the same random offset
        controller.evaluate(&rig, at(1.005), None, &mut pose);
        let left = eye_yaw(&rig, &pose);
        // cleared: the eyes stay where they were
        controller.look_cleared = true;
        controller.evaluate(&rig, at(1.01), None, &mut pose);
        assert!((eye_yaw(&rig, &pose) - left).abs() < 0.02, "the eyes keep their point");
        // ahead: the eyes turn back by the whole look (EYE_ROT_LIMIT_ANGLE)
        controller.look_cleared = false;
        controller.look = None;
        controller.evaluate(&rig, at(1.02), None, &mut pose);
        let ahead = eye_yaw(&rig, &pose);
        assert!(left - ahead > 0.4, "eyes back ahead: {left} -> {ahead}");
    }

    /// An AO stand that keys the head and neck at priority 7 holds them
    /// against the look-at (MEDIUM_PRIORITY, as in the Legacy Viewer); with
    /// `look_over_animations` (the photo window's "Look at camera") the
    /// head turns to the target anyway, and the torso keeps the stand.
    #[test]
    fn the_look_over_animations_turns_a_head_an_ao_stand_holds() {
        let rig = rig();
        let mut animation: Animation = swing(&rig).anim.clone().into();
        animation.looping = true;
        animation.joints = ["mHead", "mNeck", "mTorso"]
            .into_iter()
            .map(|name| aurora_assets::JointMotion {
                joint_name: name.into(),
                // a joint's own priority may pass 6 (the file's, unclamped)
                priority: if name == "mTorso" { 4 } else { 7 },
                rot_keys: vec![aurora_assets::anim::RotKey {
                    time: 0.0,
                    rotation: Quat::IDENTITY,
                }],
                pos_keys: Vec::new(),
            })
            .collect();
        let animation = Arc::new(BoundAnim::bind(animation, &rig));
        let rot = |pose: &[[[f32; 4]; 4]], name: &str| Mat4::from_cols_array_2d(&pose[rig.names[name]]).to_scale_rotation_translation().1;
        let yaw = |q: Quat| {
            let f = q * Vec3::X;
            f.y.atan2(f.x)
        };
        let run = |over: bool| {
            let t0 = Instant::now();
            let mut controller = synchronized_controller();
            controller.sync(&[signal(Uuid::from_u128(7), 1, t0)], t0, |_| Some(animation.clone()));
            controller.look_over_animations = over;
            // to the left, within the head's reach
            controller.look = Some(Vec3::new(1.0, 1.0, 0.0));
            let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
            for i in 0..=60 {
                controller.evaluate(&rig, t0 + Duration::from_secs_f32(i as f32 * 0.05), None, &mut pose);
            }
            (yaw(rot(&pose, "mHead")), yaw(rot(&pose, "mTorso")))
        };
        let (held, torso_held) = run(false);
        let (turned, torso) = run(true);
        assert!(held.abs() < 0.02, "the stand holds the head: {held}");
        assert!(turned > 0.4, "the head turns to the target over the stand: {turned}");
        assert!(
            torso.abs() < 0.02 && torso_held.abs() < 0.02,
            "the torso keeps the stand: {torso_held} {torso}"
        );
    }

    /// A pose that keys the neck and head at LOW_PRIORITY (0) bends them
    /// under HEAD_ROT (MEDIUM_PRIORITY, holding the head toward the
    /// look-at target ahead), which reads as a stiff neck (#2390: the
    /// same pose bends in Firestorm, where a cleared look-at stops
    /// HEAD_ROT). With the head motion stopped (cleared, eyes ahead),
    /// the bend shows again; at MEDIUM_PRIORITY and above the bend holds
    /// against HEAD_ROT either way.
    #[test]
    fn a_low_priority_neck_bend_shows_again_when_the_head_motion_stops() {
        let rig = rig();
        let run = |priority: i32, look: Option<Vec3>, cleared: bool| {
            let mut animation: Animation = swing(&rig).anim.clone().into();
            animation.looping = true;
            animation.base_priority = priority;
            animation.joints = [("mTorso", 0.30f32), ("mNeck", 0.30), ("mHead", 0.20)]
                .into_iter()
                .map(|(name, pitch)| aurora_assets::JointMotion {
                    joint_name: name.into(),
                    priority,
                    rot_keys: vec![aurora_assets::anim::RotKey {
                        time: 0.0,
                        rotation: Quat::from_rotation_y(pitch),
                    }],
                    pos_keys: Vec::new(),
                })
                .collect();
            let animation = Arc::new(BoundAnim::bind(animation, &rig));
            let t0 = Instant::now();
            let mut controller = synchronized_controller();
            controller.sync(&[signal(Uuid::from_u128(7), 1, t0)], t0, |_| Some(animation.clone()));
            controller.look = look;
            controller.look_cleared = cleared;
            let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
            for i in 0..=60 {
                controller.evaluate(&rig, t0 + Duration::from_secs_f32(i as f32 * 0.05), None, &mut pose);
            }
            let rot = |name: &str| Mat4::from_cols_array_2d(&pose[rig.names[name]]).to_scale_rotation_translation().1;
            let f = (rot("mChest").inverse() * rot("mHead")) * Vec3::X;
            (-f.z).atan2((f.x * f.x + f.y * f.y).sqrt())
        };
        let ahead = Some(Vec3::new(2.0, 0.0, 0.0));
        let flattened = run(0, ahead, false);
        assert!(flattened.abs() < 0.05, "HEAD_ROT flattens a LOW_PRIORITY neck bend: {flattened}");
        let shown = run(0, None, true);
        assert!(shown > 0.35, "the bend shows again with the head motion stopped: {shown}");
        for priority in [1, 4] {
            let held = run(priority, ahead, false);
            assert!(held > 0.35, "priority {priority} holds its bend against HEAD_ROT: {held}");
        }
    }

    /// An animation that turns the body round (a walk in circles) with
    /// the camera behind it: over the animations, the head keeps a natural
    /// reach from the chest instead of staring backwards, and gives the
    /// head back to the animation; within reach, it still turns.
    #[test]
    fn the_look_over_animations_keeps_a_natural_reach_from_the_chest() {
        let rig = rig();
        let turned = |yaw: f32| {
            let mut animation: Animation = swing(&rig).anim.clone().into();
            animation.looping = true;
            animation.joints = [("mTorso", yaw, 4), ("mNeck", 0.0, 7), ("mHead", 0.0, 7)]
                .into_iter()
                .map(|(name, yaw, priority)| aurora_assets::JointMotion {
                    joint_name: name.into(),
                    priority,
                    rot_keys: vec![aurora_assets::anim::RotKey {
                        time: 0.0,
                        rotation: Quat::from_rotation_z(yaw),
                    }],
                    pos_keys: Vec::new(),
                })
                .collect();
            Arc::new(BoundAnim::bind(animation, &rig))
        };
        let rot = |pose: &[[[f32; 4]; 4]], name: &str| Mat4::from_cols_array_2d(&pose[rig.names[name]]).to_scale_rotation_translation().1;
        let yaw = |q: Quat| {
            let f = q * Vec3::X;
            f.y.atan2(f.x)
        };
        // the head's yaw from the chest, the camera ahead of the root
        let run = |body: f32| {
            let animation = turned(body);
            let t0 = Instant::now();
            let mut controller = synchronized_controller();
            controller.sync(&[signal(Uuid::from_u128(7), 1, t0)], t0, |_| Some(animation.clone()));
            controller.look_over_animations = true;
            controller.look = Some(Vec3::new(2.0, 0.0, 0.0));
            let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
            for i in 0..=60 {
                controller.evaluate(&rig, t0 + Duration::from_secs_f32(i as f32 * 0.05), None, &mut pose);
            }
            yaw(rot(&pose, "mChest").inverse() * rot(&pose, "mHead"))
        };
        // the body turned 40° away: the head turns back to the camera
        let near = run(40f32.to_radians());
        assert!(near < -0.4, "within reach the head turns to the camera: {near}");
        // the body turned round: the head stays with the animation's
        let behind = run(170f32.to_radians());
        assert!(behind.abs() < 0.05, "out of reach the head is the animation's: {behind}");
        // never past the head's constraint from the chest
        for body in [60f32, 90.0, 120.0] {
            let h = run(body.to_radians());
            assert!(h.abs() <= HEAD_ROTATION_CONSTRAINT + 0.02, "{body}°: {h}");
        }
        assert_eq!(natural_reach(Quat::IDENTITY), 1.0);
        assert_eq!(natural_reach(Quat::from_rotation_z(std::f32::consts::PI)), 0.0);
    }

    /// "Look intensity": the share of the turn the head takes, the eyes
    /// doing the rest; a glance leaves the head straight on the neck while
    /// the eyes still turn to the target.
    /// LiveMesh's bend turns the elbows and knees about the importer's test
    /// bend axes, over the pose played or the rest pose, and nothing else.
    #[test]
    fn the_preview_bend_turns_only_the_elbows_and_knees() {
        let rig = rig();
        let played: Vec<Quat> = (0..rig.len()).map(|i| Quat::from_rotation_x(i as f32 * 0.01)).collect();
        assert!(PreviewBend::default().apply(&rig, &played).is_none(), "nothing to bend");
        let bend = PreviewBend {
            elbows: 90.0,
            knees: 40.0,
            hold: false,
        };
        let bent = bend.apply(&rig, &played).expect("bent");
        let joint = |name: &str| rig.names[name];
        for (name, turn) in [
            ("mElbowLeft", Quat::from_rotation_z(-90f32.to_radians())),
            ("mElbowRight", Quat::from_rotation_z(90f32.to_radians())),
            ("mKneeLeft", Quat::from_rotation_y(40f32.to_radians())),
            ("mKneeRight", Quat::from_rotation_y(40f32.to_radians())),
        ] {
            assert!(bent[joint(name)].angle_between(played[joint(name)] * turn) < 1e-3, "{name}");
        }
        let untouched = ["mElbowLeft", "mElbowRight", "mKneeLeft", "mKneeRight"].map(joint);
        for (index, (a, b)) in bent.iter().zip(&played).enumerate() {
            if !untouched.contains(&index) {
                assert_eq!(a, b, "joint {index} keeps the pose played");
            }
        }
        // held: the rest pose, bent
        let held = PreviewBend { hold: true, ..bend }.apply(&rig, &played).expect("held");
        assert_eq!(held[joint("mTorso")], rig.local_rot[joint("mTorso")]);
        let knee = joint("mKneeLeft");
        assert!(held[knee].angle_between(rig.local_rot[knee] * Quat::from_rotation_y(40f32.to_radians())) < 1e-3);
        // the sliders' range
        let far = PreviewBend {
            elbows: 400.0,
            ..Default::default()
        }
        .apply(&rig, &played)
        .expect("bent");
        let elbow = joint("mElbowRight");
        assert!(far[elbow].angle_between(played[elbow] * Quat::from_rotation_z(PreviewBend::MAX.to_radians())) < 1e-3);
    }

    #[test]
    fn the_look_glance_leaves_the_turn_to_the_eyes() {
        let rig = rig();
        let rot = |pose: &[[[f32; 4]; 4]], name: &str| Mat4::from_cols_array_2d(&pose[rig.names[name]]).to_scale_rotation_translation().1;
        let yaw = |q: Quat| {
            let f = q * Vec3::X;
            f.y.atan2(f.x)
        };
        let run = |glance: f32| {
            let t0 = Instant::now();
            let mut controller = synchronized_controller();
            controller.look_over_animations = true;
            controller.look_glance = glance;
            // 50° to the left
            controller.look = Some(Vec3::new(50f32.to_radians().cos(), 50f32.to_radians().sin(), 0.0) * 2.0);
            let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
            for i in 0..=60 {
                controller.evaluate(&rig, t0 + Duration::from_secs_f32(i as f32 * 0.05), None, &mut pose);
            }
            let chest = rot(&pose, "mChest");
            (
                yaw(chest.inverse() * rot(&pose, "mHead")),
                yaw(rot(&pose, "mHead").inverse() * rot(&pose, "mEyeLeft")),
            )
        };
        let (full, _) = run(0.0);
        let (three_quarter, _) = run(0.5);
        let (glance, eyes) = run(1.0);
        assert!(full > 0.4, "full: the head turns {full}");
        assert!(
            three_quarter > 0.3 * full && three_quarter < 0.7 * full,
            "half: about half the turn {three_quarter} of {full}"
        );
        assert!(glance.abs() < 0.02, "glance: the head stays {glance}");
        assert!(eyes > 0.3, "glance: the eyes turn to the target {eyes}");
    }

    #[test]
    fn name_tag_height_updates_with_shape_and_mesh_offsets_but_not_look_at() {
        let rig = rig();
        let epoch = Instant::now();
        let mut controller = synchronized_controller();
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        controller.evaluate(&rig, epoch, None, &mut pose);
        let normal = controller.name_tag_height.expect("height");
        let mut base = SkeletonBase {
            local_pos: rig.local_pos.clone(),
            scale: rig.scale.clone(),
        };
        base.local_pos[rig.names["mTorso"]].z += 0.8;
        base.scale[rig.names["mHead"]] *= 1.5;
        controller.evaluate(&rig, epoch, Some(&base), &mut pose);
        let tall = controller.name_tag_height.expect("height");
        assert!(tall > normal + 0.8);
        for look in [Vec3::X, Vec3::Y, -Vec3::Z] {
            controller.look = Some(look);
            controller.evaluate(&rig, epoch + Duration::from_secs(2), Some(&base), &mut pose);
            assert_eq!(controller.name_tag_height, Some(tall));
        }
        base.local_pos[rig.names["mSpine3"]].z += 0.6;
        controller.evaluate(&rig, epoch + Duration::from_secs(3), Some(&base), &mut pose);
        assert!((controller.name_tag_height.expect("Bento height") - tall - 0.6).abs() < 1e-5);
        controller.evaluate(&rig, epoch + Duration::from_secs(3), None, &mut pose);
        assert_eq!(
            controller.name_tag_height,
            Some(normal),
            "removing the structural deformation restores height"
        );
    }

    /// The AO preview's copy takes the joint positions our avatar holds:
    /// a deformer that stopped long ago shapes the copy too, and a motion of
    /// the copy's own still sets the joints it drives.
    #[test]
    fn held_positions_carry_a_stopped_deformer_to_another_controller() {
        let rig = rig();
        let mut deformer = crate::demo::tags::height_animation(&rig);
        deformer.ease_in = 0.0;
        deformer.ease_out = 0.0;
        let deformer = Arc::new(BoundAnim::bind(deformer, &rig));
        let torso = rig.names["mTorso"];
        let epoch = Instant::now();
        let at = |s: f32| epoch + Duration::from_secs_f32(s);
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let torso_z = |c: &mut Controller, t: Instant, pose: &mut Vec<[[f32; 4]; 4]>| {
            c.evaluate(&rig, t, None, pose);
            Mat4::from_cols_array_2d(&pose[torso]).w_axis.z
        };
        // ours: the deformer played, then stopped
        let mut ours = synchronized_controller();
        let id = Uuid::from_u128(0xDEF0);
        ours.sync(&[signal(id, 1, epoch)], at(0.0), |_| Some(deformer.clone()));
        torso_z(&mut ours, at(0.5), &mut pose);
        ours.sync(&[], at(1.0), |_| None);
        ours.sync(&[], at(2.0), |_| None);
        let deformed = torso_z(&mut ours, at(2.0), &mut pose);
        // the copy, playing nothing of its own: the rest skeleton
        let mut copy = synchronized_controller();
        let rest = torso_z(&mut copy, at(2.0), &mut pose);
        assert!(deformed > rest + 0.7, "our avatar stays deformed");
        // a pose of another size (not posed yet) is not taken
        let mut fresh = synchronized_controller();
        let (held, pelvis) = ours.held_positions();
        fresh.hold_positions((&held, pelvis));
        assert!(fresh.held_positions().0.is_empty());
        copy.hold_positions((&held, pelvis));
        let shared = torso_z(&mut copy, at(2.1), &mut pose);
        assert!(
            (shared - deformed).abs() < 1e-3,
            "the copy takes the deformation: {shared} vs {deformed}"
        );
    }

    /// The import preview's still poses put the hip back in its place: the
    /// copy keeps one a stopped motion left on us for a moment, long after
    /// our next motion set ours right.
    #[test]
    fn a_still_pose_puts_a_held_hip_back() {
        let rig = rig();
        let epoch = Instant::now();
        let at = |s: f32| epoch + Duration::from_secs_f32(s);
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let still = Arc::new(BoundAnim::bind(crate::imports::mesh::preview::still_pose(&rig, 45.0), &rig));
        let mut copy = synchronized_controller();
        let mut hip = |copy: &mut Controller, t: f32| {
            // (as each frame does: the pose eases in on it)
            copy.sync(&[signal(Uuid::from_u128(0xA9), 1, epoch)], at(t), |_| Some(still.clone()));
            copy.evaluate(&rig, at(t), None, &mut pose);
            Mat4::from_cols_array_2d(&pose[rig.pelvis]).w_axis.truncate()
        };
        hip(&mut copy, 0.0);
        let rest = hip(&mut copy, 1.0);
        assert!(copy.motions[0].weight > 0.99, "the pose is fully on");
        // ours held it for a moment, then its next motion set it (None)
        let held = vec![None; copy.held_positions().0.len()];
        copy.hold_positions((&held, Some(Vec3::new(0.0, 0.0, -3.0))));
        copy.hold_positions((&held, None));
        let after = hip(&mut copy, 1.1);
        assert!(after.distance(rest) < 1e-3, "the hip in its place: {after} vs {rest}");
    }

    /// What a motion still playing on our avatar sets (a sit's lowered hip,
    /// a walk's bob) is that motion's, not a held pose: the copy keeps its
    /// own there.
    #[test]
    fn held_positions_leave_out_what_a_playing_motion_sets() {
        let rig = rig();
        let mut lift = crate::demo::tags::height_animation(&rig);
        lift.ease_in = 0.0;
        lift.ease_out = 0.0;
        lift.looping = true;
        let lift = Arc::new(BoundAnim::bind(lift, &rig));
        let torso = rig.names["mTorso"];
        let epoch = Instant::now();
        let at = |s: f32| epoch + Duration::from_secs_f32(s);
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let torso_z = |c: &mut Controller, t: Instant, pose: &mut Vec<[[f32; 4]; 4]>| {
            c.evaluate(&rig, t, None, pose);
            Mat4::from_cols_array_2d(&pose[torso]).w_axis.z
        };
        let mut ours = synchronized_controller();
        ours.sync(&[signal(Uuid::from_u128(0x1F7), 1, epoch)], at(0.0), |_| Some(lift.clone()));
        let lifted = torso_z(&mut ours, at(0.5), &mut pose);
        let mut copy = synchronized_controller();
        let rest = torso_z(&mut copy, at(0.5), &mut pose);
        assert!(lifted > rest + 0.7, "ours plays it");
        let (held, pelvis) = ours.held_positions();
        copy.hold_positions((&held, pelvis));
        let shown = torso_z(&mut copy, at(0.6), &mut pose);
        assert!((shown - rest).abs() < 1e-3, "the copy keeps its own: {shown} vs {rest}");
    }

    /// #6796: a bend the simulator stopped (a sit's spine) goes back to rest
    /// once it eased out, where LLJointStateBlender would hold it; a one-shot
    /// that ended by itself keeps its last frame held.
    #[test]
    fn a_bend_the_simulator_stopped_goes_back_to_rest() {
        let rig = rig();
        let bend = |looping: bool| {
            let mut anim: Animation = swing(&rig).anim.clone().into();
            anim.looping = looping;
            anim.duration = 0.5;
            anim.loop_out = 0.5;
            anim.ease_in = 0.0;
            anim.ease_out = 0.2;
            anim.joints = vec![aurora_assets::JointMotion {
                joint_name: "mSpine2".into(),
                priority: 3,
                rot_keys: vec![aurora_assets::anim::RotKey {
                    time: 0.0,
                    rotation: Quat::from_rotation_y(0.6),
                }],
                pos_keys: Vec::new(),
            }];
            Arc::new(BoundAnim::bind(anim, &rig))
        };
        let spine = rig.names["mSpine2"];
        let epoch = Instant::now();
        let at = |s: f32| epoch + Duration::from_secs_f32(s);
        let rot = |c: &mut Controller, t: Instant| {
            let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
            c.evaluate(&rig, t, None, &mut pose);
            c.rot[spine]
        };
        let rest = rig.local_rot[spine];
        let run = |looping: bool, stop_signal: bool| {
            let anim = bend(looping);
            let id = Uuid::from_u128(274);
            let mut c = synchronized_controller();
            c.sync(&[signal(id, 1, epoch)], at(0.0), |_| Some(anim.clone()));
            rot(&mut c, at(0.2));
            let bent = rot(&mut c, at(0.3));
            if stop_signal {
                c.sync(&[], at(0.4), |_| None);
            } else {
                c.sync(&[signal(id, 1, epoch)], at(1.0), |_| Some(anim.clone()));
            }
            c.sync(&[], at(1.1), |_| None);
            let start = rot(&mut c, at(1.1));
            let mid = rot(&mut c, at(1.35));
            let end = rot(&mut c, at(2.0));
            (bent, start, mid, end)
        };
        let (bent, start, mid, end) = run(true, true);
        assert!(bent.angle_between(rest) > 0.5, "the sit bends the spine");
        let angles = [bent, start, mid, end].map(|q| q.angle_between(rest));
        assert!(start.angle_between(bent) < 1e-3, "eased from where it was held: {angles:?}");
        let mid_angle = mid.angle_between(rest);
        assert!(mid_angle > 0.05 && mid_angle < 0.55, "on its way back: {angles:?}");
        assert!(end.angle_between(rest) < 1e-3, "back to rest: {angles:?}");
        // a one-shot ended by itself: its last frame stays
        let (bent, _, _, end) = run(false, false);
        assert!(end.angle_between(bent) < 1e-3, "held as the Second Life viewer holds it");
        // a position-only loop on the same joint, stopped: the one-shot's
        // held rotation stays (it never turned the joint)
        let mut shift: Animation = bend(true).anim.clone().into();
        shift.joints[0].rot_keys.clear();
        shift.joints[0].pos_keys = vec![aurora_assets::anim::PosKey {
            time: 0.0,
            position: Vec3::new(0.0, 0.0, 0.01),
        }];
        let shift = Arc::new(BoundAnim::bind(shift, &rig));
        let once = bend(false);
        let (one, two) = (Uuid::from_u128(275), Uuid::from_u128(276));
        let mut c = synchronized_controller();
        c.sync(&[signal(one, 1, epoch)], at(0.0), |_| Some(once.clone()));
        rot(&mut c, at(0.3));
        c.sync(&[signal(one, 1, epoch)], at(1.0), |_| Some(once.clone()));
        let held = rot(&mut c, at(1.0));
        assert!(held.angle_between(rest) > 0.5, "the one-shot's pose is held");
        c.sync(&[signal(one, 1, epoch), signal(two, 1, at(1.0))], at(1.0), |_| Some(shift.clone()));
        rot(&mut c, at(1.2));
        c.sync(&[signal(one, 1, epoch)], at(1.3), |_| None);
        c.sync(&[signal(one, 1, epoch)], at(2.0), |_| None);
        rot(&mut c, at(2.0));
        let after = rot(&mut c, at(3.0));
        assert!(after.angle_between(held) < 1e-3, "a position-only track releases no rotation");
        // a stopped loop and a stronger one-shot that ends by itself leave
        // in the same pass: the one-shot's last frame stays
        let mut top: Animation = bend(false).anim.clone().into();
        top.duration = 1.0;
        top.loop_out = 1.0;
        top.ease_out = 0.0;
        top.joints[0].priority = 4;
        top.joints[0].rot_keys[0].rotation = Quat::from_rotation_x(0.7);
        let top = Arc::new(BoundAnim::bind(top, &rig));
        let under = bend(true);
        let mut c = synchronized_controller();
        let both = [signal(one, 1, epoch), signal(two, 1, epoch)];
        c.sync(&both, at(0.0), |id| Some(if *id == one { top.clone() } else { under.clone() }));
        let shown = rot(&mut c, at(0.5));
        c.sync(&[signal(one, 1, epoch)], at(0.8), |_| None);
        rot(&mut c, at(0.9));
        assert_eq!(c.motions.len(), 2, "the loop still eases out");
        c.sync(&[signal(one, 1, epoch)], at(1.05), |_| None);
        assert!(c.motions.is_empty(), "both left in the same pass");
        rot(&mut c, at(1.05));
        let after = rot(&mut c, at(2.0));
        assert!(after.angle_between(shown) < 1e-3, "the one-shot's frame stays held");
        // the same with a weaker one-shot under the loop: the loop gave the
        // held rotation, which goes back to rest
        let mut weak = top.anim.clone();
        weak.joints[0].priority = 2;
        let weak = Arc::new(BoundAnim::bind(weak, &rig));
        let mut c = synchronized_controller();
        c.sync(&both, at(0.0), |id| Some(if *id == one { weak.clone() } else { under.clone() }));
        rot(&mut c, at(0.5));
        c.sync(&[signal(one, 1, epoch)], at(0.8), |_| None);
        rot(&mut c, at(0.9));
        c.sync(&[signal(one, 1, epoch)], at(1.05), |_| None);
        assert!(c.motions.is_empty(), "both left in the same pass");
        rot(&mut c, at(1.05));
        let after = rot(&mut c, at(2.0));
        assert!(after.angle_between(rest) < 1e-3, "released: {}", after.angle_between(rest));
        // an older one-shot and a newer loop at the same priority leave in
        // the same pass: the newer loop gave the held rotation, which goes
        // back to rest
        let mut same = top.anim.clone();
        same.joints[0].priority = 3;
        let same = Arc::new(BoundAnim::bind(same, &rig));
        let mut newer = under.anim.clone();
        newer.ease_out = 0.0;
        let newer = Arc::new(BoundAnim::bind(newer, &rig));
        let mut c = synchronized_controller();
        let pick = |id: &Uuid| Some(if *id == one { same.clone() } else { newer.clone() });
        c.sync(&[signal(one, 1, epoch)], at(0.0), pick);
        rot(&mut c, at(0.05));
        c.sync(&[signal(one, 1, epoch), signal(two, 1, at(0.1))], at(0.1), pick);
        let shown = rot(&mut c, at(0.5));
        assert!(shown.angle_between(rest) > 0.5, "the newer loop bends the spine");
        c.sync(&[signal(one, 1, epoch)], at(1.05), |_| None);
        assert!(c.motions.is_empty(), "both left in the same pass");
        rot(&mut c, at(1.05));
        let after = rot(&mut c, at(2.0));
        assert!(after.angle_between(rest) < 1e-3, "released: {}", after.angle_between(rest));
        // Legacy playback: a resume re-anchors the activations, and a loop
        // stopped on the first pass after it still goes back to rest
        let mut c = Controller::default();
        c.sync(&[signal(two, 1, epoch)], at(0.0), |_| Some(newer.clone()));
        let bent = rot(&mut c, at(0.3));
        assert!(bent.angle_between(rest) > 0.5, "the loop bends the spine");
        c.set_paused(true, at(0.5));
        rot(&mut c, at(0.7));
        c.set_paused(false, at(1.0));
        c.sync(&[], at(1.0), |_| None);
        assert!(c.motions.is_empty(), "stopped on the first pass after the resume");
        rot(&mut c, at(1.0));
        let after = rot(&mut c, at(2.0));
        assert!(after.angle_between(rest) < 1e-3, "released: {}", after.angle_between(rest));
        // a loop whose rotation state six stronger position-only tracks
        // evicted gave nothing: stopping it leaves the held one-shot frame
        let mut strong = shift.anim.clone();
        strong.joints[0].priority = 5;
        let strong = Arc::new(BoundAnim::bind(strong, &rig));
        let shifts: Vec<Uuid> = (280..286).map(Uuid::from_u128).collect();
        let mut c = synchronized_controller();
        c.sync(&[signal(one, 1, epoch)], at(0.0), |_| Some(top.clone()));
        rot(&mut c, at(0.5));
        c.sync(&[signal(one, 1, epoch)], at(1.05), |_| None);
        assert!(c.motions.is_empty(), "the one-shot ended");
        let shown = rot(&mut c, at(1.05));
        // the loop listed last is iterated first, then evicted
        let mut list: Vec<_> = shifts.iter().map(|&id| signal(id, 1, at(1.1))).collect();
        list.push(signal(two, 1, at(1.1)));
        c.sync(&list, at(1.1), |id| Some(if *id == two { newer.clone() } else { strong.clone() }));
        let during = rot(&mut c, at(1.2));
        assert!(during.angle_between(shown) < 1e-3, "the loop's rotation is evicted");
        list.pop();
        c.sync(&list, at(1.3), |_| None);
        rot(&mut c, at(1.3));
        let after = rot(&mut c, at(2.5));
        assert!(after.angle_between(shown) < 1e-3, "held: {}", after.angle_between(shown));
        // a loop that bent the joint before the six tracks evicted it still
        // gave the rotation held: stopping it brings the joint back to rest
        let mut c = synchronized_controller();
        c.sync(&[signal(two, 1, epoch)], at(0.0), |_| Some(newer.clone()));
        let bent = rot(&mut c, at(0.5));
        assert!(bent.angle_between(rest) > 0.5, "the loop bends the spine");
        let mut both = list.clone();
        both.push(signal(two, 1, epoch));
        c.sync(&both, at(1.1), |id| Some(if *id == two { newer.clone() } else { strong.clone() }));
        let during = rot(&mut c, at(1.2));
        assert!(during.angle_between(bent) < 1e-3, "evicted, its rotation stays held");
        c.sync(&list, at(1.3), |_| None);
        rot(&mut c, at(1.3));
        let after = rot(&mut c, at(2.5));
        assert!(after.angle_between(rest) < 1e-3, "released: {}", after.angle_between(rest));
        // a one-shot whose end passed unseen (no sync while out of drawing
        // range), then dropped by the simulator: it ended by itself
        let mut c = synchronized_controller();
        c.sync(&[signal(one, 1, epoch)], at(0.0), |_| Some(top.clone()));
        let shown = rot(&mut c, at(0.5));
        c.sync(&[], at(1.5), |_| None);
        rot(&mut c, at(1.5));
        let after = rot(&mut c, at(2.5));
        assert!(after.angle_between(shown) < 1e-3, "held: {}", after.angle_between(shown));
    }

    /// The look turned the head after a loop whose own rotation was evicted:
    /// the head holds the look's rotation, which stopping the loop leaves.
    #[test]
    fn stopping_a_loop_keeps_the_rotation_the_look_gave_the_head() {
        let rig = rig();
        let head = rig.names["mHead"];
        let rest = rig.local_rot[head];
        let epoch = Instant::now();
        let at = |s: f32| epoch + Duration::from_secs_f32(s);
        // (under the look's priority)
        let mut turned: Animation = carrier(&rig, "", 0, 0, Some("mHead")).anim.clone().into();
        turned.joints[0].rot_keys[0].rotation = Quat::from_rotation_x(0.7);
        let mut shift = turned.clone();
        shift.joints[0].rot_keys.clear();
        shift.joints[0].pos_keys = vec![aurora_assets::anim::PosKey {
            time: 0.0,
            position: rig.local_pos[head],
        }];
        let turned = Arc::new(BoundAnim::bind(turned, &rig));
        let shift = Arc::new(BoundAnim::bind(shift, &rig));
        let turning = Uuid::from_u128(290);
        let mut c = synchronized_controller();
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        // evaluated every tenth of a second from one time to the other
        let mut run = |c: &mut Controller, from: u16, to: u16| {
            for step in from..=to {
                c.evaluate(&rig, at(f32::from(step) * 0.1), None, &mut pose);
            }
            c.rot[head]
        };
        c.look_cleared = true;
        c.sync(&[signal(turning, 1, epoch)], at(0.0), |_| Some(turned.clone()));
        let looped = run(&mut c, 0, 20);
        assert!(looped.angle_between(rest) > 0.5, "the loop turns the head");
        let mut list: Vec<_> = (291..297).map(|id| signal(Uuid::from_u128(id), 1, at(2.0))).collect();
        list.push(signal(turning, 1, epoch));
        c.sync(&list, at(2.0), |_| Some(shift.clone()));
        let held = run(&mut c, 20, 21);
        assert!(held.angle_between(looped) < 1e-3, "evicted, its rotation stays held");
        c.look = Some(Vec3::new(5.0, 5.0, 0.0));
        c.look_cleared = false;
        run(&mut c, 22, 50);
        c.look_cleared = true;
        let looked = run(&mut c, 51, 80);
        assert!(looked.angle_between(rest) > 0.1, "the look turned the head");
        assert!(looked.angle_between(looped) > 0.1, "and not as the loop did");
        list.pop();
        c.sync(&list, at(8.1), |_| None);
        let after = run(&mut c, 81, 100);
        assert!(after.angle_between(looked) < 1e-3, "held: {}", after.angle_between(looked));
    }

    /// Five position tracks leave the torso one more state: the look takes
    /// it from a loop's rotation, then the body noise, which adds to the
    /// pose, takes it from the look. The torso still holds the loop's
    /// rotation, so stopping the loop releases it.
    #[test]
    fn the_look_evicted_by_the_body_noise_does_not_own_the_torso() {
        let rig = rig();
        let torso = rig.names["mTorso"];
        let rest = rig.local_rot[torso];
        let epoch = Instant::now();
        let at = |s: f32| epoch + Duration::from_secs_f32(s);
        // (under the look's priority)
        let mut turned: Animation = carrier(&rig, "", 0, 0, Some("mTorso")).anim.clone().into();
        turned.joints[0].rot_keys[0].rotation = Quat::from_rotation_x(0.7);
        // (over the body noise's)
        let mut shift: Animation = carrier(&rig, "", 0, 3, Some("mTorso")).anim.clone().into();
        shift.joints[0].rot_keys.clear();
        shift.joints[0].pos_keys = vec![aurora_assets::anim::PosKey {
            time: 0.0,
            position: rig.local_pos[torso],
        }];
        let turned = Arc::new(BoundAnim::bind(turned, &rig));
        let shift = Arc::new(BoundAnim::bind(shift, &rig));
        let mut c = synchronized_controller();
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        // evaluated every tenth of a second from one time to the other
        let mut run = |c: &mut Controller, from: u16, to: u16| {
            for step in from..=to {
                c.evaluate(&rig, at(f32::from(step) * 0.1), None, &mut pose);
            }
            c.rot[torso]
        };
        let turning = signal(Uuid::from_u128(300), 1, epoch);
        c.look_cleared = true;
        c.sync(&[turning], at(0.0), |_| Some(turned.clone()));
        let looped = run(&mut c, 0, 20);
        assert!(looped.angle_between(rest) > 0.5, "the loop turns the torso");
        let mut list: Vec<_> = (301..306).map(|id| signal(Uuid::from_u128(id), 1, at(2.0))).collect();
        list.push(turning);
        c.sync(&list, at(2.0), |_| Some(shift.clone()));
        c.look = Some(Vec3::new(5.0, 5.0, 0.0));
        c.look_cleared = false;
        let held = run(&mut c, 20, 50);
        assert!(held.angle_between(looped) < 1e-3, "neither the look nor the noise turned it");
        list.pop();
        c.sync(&list, at(5.1), |_| None);
        let after = run(&mut c, 51, 70);
        assert!(after.angle_between(rest) < 1e-3, "released: {}", after.angle_between(rest));
    }

    /// A stopped animation leaves its joint positions held (the deformed
    /// avatar of #272); "Reset skeleton" brings the rest skeleton back,
    /// "and animations" also drops the motions still easing out.
    #[test]
    fn reset_skeleton_drops_the_pose_a_stopped_animation_left() {
        let rig = rig();
        let mut deformer = crate::demo::tags::height_animation(&rig);
        deformer.ease_in = 0.0;
        deformer.ease_out = 0.5;
        let deformer = Arc::new(BoundAnim::bind(deformer, &rig));
        let torso = rig.names["mTorso"];
        let epoch = Instant::now();
        let at = |s: f32| epoch + Duration::from_secs_f32(s);
        let id = Uuid::from_u128(272);
        let mut c = synchronized_controller();
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let torso_z = |c: &mut Controller, t: Instant, pose: &mut Vec<[[f32; 4]; 4]>| {
            c.evaluate(&rig, t, None, pose);
            Mat4::from_cols_array_2d(&pose[torso]).w_axis.z
        };
        let rest = torso_z(&mut c, at(0.0), &mut pose);
        c.sync(&[signal(id, 1, epoch)], at(0.0), |_| Some(deformer.clone()));
        c.sync(&[signal(id, 1, epoch)], at(1.0), |_| Some(deformer.clone()));
        assert!(torso_z(&mut c, at(1.0), &mut pose) > rest + 0.7);
        // stopped, eased out: the stretched torso stays
        c.sync(&[], at(1.0), |_| None);
        c.sync(&[], at(2.0), |_| None);
        assert!(c.motions.is_empty());
        assert!(torso_z(&mut c, at(2.0), &mut pose) > rest + 0.7, "the pose is held");
        c.reset_pose(false);
        assert!((torso_z(&mut c, at(2.1), &mut pose) - rest).abs() < 1e-4);
        // with the animations: a motion easing out goes, the playing one stays
        let other = Uuid::from_u128(273);
        c.sync(&[signal(id, 2, at(3.0)), signal(other, 1, at(3.0))], at(3.0), |_| {
            Some(deformer.clone())
        });
        c.sync(&[signal(other, 1, at(3.0))], at(3.1), |_| Some(deformer.clone()));
        assert_eq!(c.motions.len(), 2);
        c.reset_pose(true);
        assert_eq!(c.motions.iter().map(|m| m.id).collect::<Vec<_>>(), vec![other]);
    }

    #[test]
    fn name_tag_height_respects_position_priority_and_a_reset_animation() {
        let rig = rig();
        let mut deformer = crate::demo::tags::height_animation(&rig);
        deformer.ease_in = 0.0;
        deformer.joints.retain(|j| j.joint_name == "mTorso");
        let low = Arc::new(BoundAnim::bind(deformer.clone(), &rig));
        deformer.joints[0].priority = 6;
        deformer.joints[0]
            .pos_keys
            .iter_mut()
            .for_each(|k| k.position = rig.local_pos[rig.names["mTorso"]]);
        let high = Arc::new(BoundAnim::bind(deformer, &rig));
        let epoch = Instant::now();
        let (lo, hi) = (Uuid::from_u128(261), Uuid::from_u128(262));
        let mut controller = synchronized_controller();
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        controller.evaluate(&rig, epoch, None, &mut pose);
        let normal = controller.name_tag_height;
        controller.sync(&[signal(lo, 1, epoch)], epoch, |_| Some(low.clone()));
        controller.evaluate(&rig, epoch, None, &mut pose);
        assert!(controller.name_tag_height > normal);
        controller.sync(&[signal(lo, 1, epoch), signal(hi, 1, epoch)], epoch, |id| {
            Some(if *id == hi { high.clone() } else { low.clone() })
        });
        controller.evaluate(&rig, epoch, None, &mut pose);
        assert_eq!(
            controller.name_tag_height, normal,
            "a winning reset must suppress the lower deformer envelope"
        );
    }

    #[test]
    fn preview_seek_samples_immediately_and_never_sends_a_simulator_stop() {
        let rig = rig();
        let id = Uuid::from_u128(501);
        let mut animation: Animation = bend(&rig, 0.0, 0.0).anim.clone().into();
        animation.looping = false;
        animation.joints[0].rot_keys = vec![
            aurora_assets::anim::RotKey {
                time: 0.0,
                rotation: Quat::IDENTITY,
            },
            aurora_assets::anim::RotKey {
                time: 1.0,
                rotation: Quat::from_rotation_z(1.6),
            },
        ];
        let bound = Arc::new(BoundAnim::bind(animation, &rig));
        let epoch = Instant::now();
        let playing = [signal(id, 0, epoch)];
        let mut controller = Controller::for_control_avatar();
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let check = |pose: &[[[f32; 4]; 4]], angle: f32| {
            let mut rotations = rig.local_rot.clone();
            let joint = rig.names["mElbowLeft"];
            rotations[joint] = Quat::from_rotation_z(angle);
            let expected = rig.world(&rotations, Vec3::ZERO)[joint];
            let got = Mat4::from_cols_array_2d(&pose[joint]);
            assert!((got - expected).to_cols_array().iter().all(|v| v.abs() < 0.001));
        };
        controller.set_preview_clock(Some((Some(id), epoch)));
        let sample = epoch + Duration::from_millis(500);
        assert!(controller.sync(&playing, sample, |_| Some(bound.clone())).is_empty());
        controller.evaluate(&rig, sample, None, &mut pose);
        check(&pose, 0.8);
        let held = pose.clone();
        controller.sync(&playing, sample, |_| Some(bound.clone()));
        controller.evaluate(&rig, sample, None, &mut pose);
        assert_eq!(held, pose);
        let new_epoch = epoch + Duration::from_secs(3);
        controller.set_preview_clock(Some((Some(id), new_epoch)));
        let sample = new_epoch + Duration::from_millis(250);
        controller.sync(&playing, sample, |_| Some(bound.clone()));
        controller.evaluate(&rig, sample, None, &mut pose);
        check(&pose, 0.4);
        assert!(
            controller
                .sync(&playing, new_epoch + Duration::from_secs(2), |_| Some(bound.clone()))
                .is_empty()
        );
    }

    #[test]
    fn new_sequence_preserves_loop_pose_clock_and_ease_in() {
        let rig = rig();
        let id = Uuid::from_u128(17);
        let anim = bend(&rig, 0.7, 2.0);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        let mut c = synchronized_controller();
        let first = signal(id, 1, t0);
        c.sync(&[first], t0, |_| Some(anim.clone()));
        let second = PlayingAnimation {
            sequence: 2,
            sequence_start: at(1.25),
            ..first
        };
        c.sync(&[second], at(1.25), |_| Some(anim.clone()));
        assert_eq!(c.motions.len(), 1);
        assert_eq!(c.motions[0].activation, at(1.25));
        assert_eq!(c.motions[0].continuous_activation, t0);
        assert!((c.motions[0].local_time(at(1.25)) - 0.25).abs() < 1e-12);
        assert!((c.motions[0].weight - 0.68359375).abs() < 1e-6);
        for s in [2.0, 3.01, 20.0] {
            c.sync(&[second], at(s), |_| Some(anim.clone()));
            assert_eq!(c.motions[0].weight, 1.0);
        }
    }

    #[test]
    fn observed_stop_restart_resets_loop_even_between_rendered_frames() {
        let rig = rig();
        let id = Uuid::from_u128(18);
        let anim = bend(&rig, 0.7, 0.5);
        let t0 = Instant::now();
        let later = t0 + Duration::from_secs(3);
        let mut c = synchronized_controller();
        c.sync(&[signal(id, 1, t0)], t0, |_| Some(anim.clone()));
        // The world observed an empty list then the same UUID and sequence.
        c.sync(&[signal(id, 1, later)], later, |_| None);
        let loaded = later + Duration::from_millis(250);
        c.sync(&[signal(id, 1, later)], loaded, |_| Some(anim.clone()));
        let active = c.motions.iter().find(|m| m.stop.is_none()).expect("restart");
        assert_eq!(active.continuous_activation, later);
        assert_eq!(active.local_time(loaded), 0.25);
        assert_eq!(active.weight, 0.5);
        assert!(c.motions.iter().any(|m| m.stop == Some(later)));
    }

    #[test]
    fn one_shot_completes_once_and_new_sequence_explicitly_restarts_it() {
        let rig = rig();
        let id = Uuid::from_u128(19);
        let mut bound = BoundAnim::bind(bend(&rig, 0.7, 0.2).anim.clone(), &rig);
        bound.anim.looping = false;
        let anim = Arc::new(bound);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        let first = signal(id, 1, t0);
        let mut c = synchronized_controller();
        assert!(c.sync(&[first], t0, |_| Some(anim.clone())).is_empty());
        assert_eq!(c.sync(&[first], at(2.0), |_| Some(anim.clone())), vec![id]);
        assert!(c.motions.is_empty());
        assert!(c.sync(&[first], at(3.0), |_| Some(anim.clone())).is_empty());
        assert!(c.motions.is_empty());
        let second = PlayingAnimation {
            sequence: 2,
            sequence_start: at(3.0),
            ..first
        };
        c.sync(&[second], at(3.0), |_| Some(anim.clone()));
        assert_eq!(c.motions.len(), 1);
        assert_eq!(c.motions[0].activation, at(3.0));
        c.sync(
            &[PlayingAnimation {
                sequence: 3,
                sequence_start: at(3.1),
                ..first
            }],
            at(3.1),
            |_| Some(anim.clone()),
        );
        assert_eq!(c.motions.len(), 2);
        assert_eq!(c.motions[0].activation, at(3.1));
        assert_eq!(c.motions[1].stop, Some(at(3.1)));
        assert_eq!(c.sync(&[c.signals[&id]], at(4.0), |_| Some(anim.clone())), vec![id]);
    }

    /// A loop whose raw loop-out runs past its duration plays once, then
    /// stops and asks the simulator to stop it, once (#2869).
    #[test]
    fn a_loop_that_ends_itself_stops_once_and_notifies_the_simulator() {
        let rig = rig();
        let id = Uuid::from_u128(21);
        let mut bound = BoundAnim::bind(bend(&rig, 0.7, 0.2).anim.clone(), &rig);
        // the reported asset's 1.56 s: its f32 end rounds past loop-out
        bound.anim.duration = 1.56;
        bound.anim.loop_out = 1.56;
        bound.anim.ends_after = Some(1.56);
        let end = Duration::from_secs_f64(f64::from(1.56f32));
        let anim = Arc::new(bound);
        for synchronized in [false, true] {
            let t0 = Instant::now();
            let at = |s| t0 + Duration::from_secs_f64(s);
            let mut c = if synchronized {
                synchronized_controller()
            } else {
                Controller::default()
            };
            let playing = [signal(id, 1, t0)];
            assert!(c.sync(&playing, t0, |_| Some(anim.clone())).is_empty());
            assert!(c.sync(&playing, at(1.5), |_| Some(anim.clone())).is_empty(), "not before the end");
            // a new sequence of the still-playing loop does not restart it
            let resent = [PlayingAnimation {
                sequence: 2,
                sequence_start: at(0.5),
                ..playing[0]
            }];
            assert_eq!(c.sync(&resent, at(1.6), |_| Some(anim.clone())), vec![id]);
            assert_eq!(c.motions[0].stop, Some(t0 + end));
            // the ease-out holds the last frame instead of wrapping to the start
            for s in [1.6, 1.7, 1.75] {
                assert!((c.motions[0].local_time(at(s)) - 1.56).abs() < 1e-6, "frame at {s} s");
            }
            assert!(c.sync(&resent, at(1.7), |_| Some(anim.clone())).is_empty());
            assert!(c.sync(&resent, at(3.0), |_| Some(anim.clone())).is_empty());
            assert!(c.motions.is_empty(), "eased out, not replayed (synchronized {synchronized})");
        }
    }

    /// A non-looping 0 s animation (a mesh head HUD's single-frame face
    /// pose) applies for one frame, then stops, eases out and asks the
    /// simulator to stop it, once, as LLKeyframeMotion::onUpdate returning
    /// false makes the Legacy Viewer do (#3227).
    #[test]
    fn a_zero_length_one_shot_stops_after_its_first_frame() {
        let rig = rig();
        let id = Uuid::from_u128(22);
        let mut bound = BoundAnim::bind(bend(&rig, 0.7, 0.0).anim.clone(), &rig);
        bound.anim.looping = false;
        bound.anim.duration = 0.0;
        bound.anim.loop_in = 0.0;
        bound.anim.loop_out = 0.0;
        bound.anim.ease_in = 0.0;
        bound.anim.ease_out = 0.5;
        let anim = Arc::new(bound);
        for synchronized in [false, true] {
            let t0 = Instant::now();
            let at = |s| t0 + Duration::from_secs_f64(s);
            let mut c = if synchronized {
                synchronized_controller()
            } else {
                Controller::default()
            };
            let playing = [signal(id, 1, t0)];
            assert!(
                c.sync(&playing, t0, |_| Some(anim.clone())).is_empty(),
                "applied on its first frame"
            );
            assert!(c.motions[0].weight > 0.99);
            assert_eq!(c.sync(&playing, at(0.02), |_| Some(anim.clone())), vec![id]);
            assert_eq!(c.motions[0].stop, Some(at(0.02)));
            // still listed by the simulator until it handles the stop: not replayed
            assert!(c.sync(&playing, at(0.3), |_| Some(anim.clone())).is_empty());
            assert!(c.motions[0].weight < 1.0, "easing out");
            assert!(c.sync(&playing, at(1.0), |_| Some(anim.clone())).is_empty());
            assert!(c.motions.is_empty(), "eased out (synchronized {synchronized})");
        }
    }

    #[test]
    fn pre_jump_plays_through_overlapping_eases_before_notifying_the_simulator() {
        let rig = rig();
        let id = uuid::uuid!("7a4e87fe-de39-6fcb-6223-024b00893244");
        let mut animation = bend(&rig, 0.7, 0.0).anim.clone();
        // The stock pre-jump asset: its scheduled ease-out (0.133333 s)
        // falls inside ease-in. LLKeyframeMotion::onUpdate finishes it at
        // its authored duration instead (indra/llcharacter).
        animation.looping = false;
        animation.duration = 0.333333;
        animation.ease_in = 0.3;
        animation.ease_out = 0.2;
        let anim = Arc::new(BoundAnim::bind(animation, &rig));
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        for synchronized in [false, true] {
            let mut controller = Controller::default();
            controller.set_synchronized(synchronized);
            let playing = [signal(id, 1, t0)];
            let mut agent = crate::agent::AgentState::default();
            agent.record_jump_input(t0);
            for time in [0.0, 0.14, 0.25, 0.31, 0.333] {
                assert!(
                    controller.sync(&playing, at(time), |_| Some(anim.clone())).is_empty(),
                    "early stop at {time}"
                );
                assert!(controller.motions[0].stop.is_none());
                if time > 0.0 {
                    assert!(controller.motions[0].weight > 0.0, "the crouch must remain visible");
                }
            }
            assert_eq!(controller.motions[0].weight, 1.0);
            assert_eq!(controller.sync(&playing, at(0.334), |_| Some(anim.clone())), vec![id]);
            // Both a released tap and a held jump stop the stock animation
            // once; only the released tap additionally needs FINISH_ANIM.
            assert_eq!(agent.animation_stop_flags(id, false, at(0.334)), aurora_net::control::FINISH_ANIM);
            assert_eq!(agent.animation_stop_flags(id, true, at(0.334)), 0);
            assert!(controller.motions[0].weight > 0.9, "ease-out starts from the completed crouch");
            assert!(controller.sync(&playing, at(0.4), |_| Some(anim.clone())).is_empty());
            assert!(controller.motions[0].weight > 0.0);
            assert!(controller.sync(&playing, at(0.54), |_| Some(anim.clone())).is_empty());
            assert!(controller.motions.is_empty());
            assert!(controller.sync(&playing, at(1.0), |_| Some(anim.clone())).is_empty());
        }
    }

    #[test]
    fn one_shot_without_overlapping_eases_notifies_at_the_start_of_ease_out() {
        let rig = rig();
        let id = Uuid::from_u128(502);
        let mut animation = bend(&rig, 0.7, 0.2).anim.clone();
        animation.looping = false;
        let anim = Arc::new(BoundAnim::bind(animation, &rig));
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        for synchronized in [false, true] {
            let mut controller = Controller::default();
            controller.set_synchronized(synchronized);
            let playing = [signal(id, 1, t0)];
            assert!(controller.sync(&playing, t0, |_| Some(anim.clone())).is_empty());
            assert!(controller.sync(&playing, at(0.79), |_| Some(anim.clone())).is_empty());
            assert_eq!(controller.sync(&playing, at(0.81), |_| Some(anim.clone())), vec![id]);
            assert!(controller.motions[0].weight > 0.9);
            assert!(controller.sync(&playing, at(0.9), |_| Some(anim.clone())).is_empty());
            assert!(controller.sync(&playing, at(1.01), |_| Some(anim.clone())).is_empty());
            assert!(controller.motions.is_empty());
        }
    }

    #[test]
    fn pre_jump_catches_up_after_asset_load_and_notifies_simulator_once() {
        let rig = rig();
        let id = uuid::uuid!("7a4e87fe-de39-6fcb-6223-024b00893244");
        let mut bound = BoundAnim::bind(bend(&rig, 0.7, 0.25).anim.clone(), &rig);
        bound.anim.looping = false;
        bound.anim.duration = 0.333333;
        bound.anim.ease_in = 0.3;
        bound.anim.ease_out = 0.2;
        let anim = Arc::new(bound);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        let playing = [signal(id, 1, t0)];
        let mut c = synchronized_controller();
        let mut agent = crate::agent::AgentState::default();
        agent.record_jump_input(t0);
        // A late asset catches up, but its completion still reaches the
        // simulator exactly once so a delayed pre-jump cannot strand us.
        assert!(c.sync(&playing, t0, |_| None).is_empty());
        let stopped = c.sync(&playing, at(2.0), |_| Some(anim.clone()));
        assert_eq!(stopped, vec![id]);
        assert_eq!(
            agent.animation_stop_flags(stopped[0], false, at(2.0)),
            aurora_net::control::FINISH_ANIM
        );
        assert!(c.motions.is_empty(), "the expired pose must not flash on screen");
        assert!(c.sync(&playing, at(2.1), |_| Some(anim.clone())).is_empty());
        assert!(c.sync(&playing, at(3.0), |_| Some(anim.clone())).is_empty());
        assert!(c.motions.is_empty());
    }

    #[test]
    fn server_stop_and_loop_do_not_request_timed_stops() {
        let rig = rig();
        let (once, looped) = (Uuid::from_u128(20), Uuid::from_u128(21));
        let mut bound = BoundAnim::bind(bend(&rig, 0.7, 0.25).anim.clone(), &rig);
        bound.anim.looping = false;
        let once_anim = Arc::new(bound);
        let loop_anim = bend(&rig, -0.7, 0.25);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        let loop_signal = signal(looped, 1, t0);
        let mut c = synchronized_controller();
        let get = |id: &Uuid| Some(if *id == once { once_anim.clone() } else { loop_anim.clone() });
        assert!(c.sync(&[signal(once, 1, t0), loop_signal], t0, get).is_empty());
        assert!(c.sync(&[loop_signal], at(0.5), get).is_empty());
        assert!(c.sync(&[loop_signal], at(20.0), get).is_empty());
        assert_eq!(c.motions.len(), 1);
        assert_eq!(c.motions[0].id, looped);
    }

    #[test]
    fn stop_leaves_current_loop_phase_and_preserves_partial_ease_in_weight() {
        let rig = rig();
        let id = Uuid::from_u128(20);
        let mut bound = BoundAnim::bind(bend(&rig, 0.7, 4.0).anim.clone(), &rig);
        bound.anim.duration = 3.0;
        bound.anim.loop_in = 0.5;
        bound.anim.loop_out = 1.5;
        bound.anim.ease_out = 2.0;
        let anim = Arc::new(bound);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        let mut c = synchronized_controller();
        c.sync(&[signal(id, 1, t0)], t0, |_| Some(anim.clone()));
        c.sync(&[], at(2.25), |_| Some(anim.clone()));
        let residual = aurora_assets::anim::cubic_step(2.25 / 4.0);
        assert!((c.motions[0].weight - residual).abs() < 1e-6);
        assert_eq!(c.motions[0].local_time(at(2.25)), 1.25);
        c.sync(&[], at(2.75), |_| Some(anim.clone()));
        assert_eq!(c.motions[0].local_time(at(2.75)), 1.75);
        assert!((c.motions[0].weight - residual * 0.84375).abs() < 1e-6);
        assert_eq!(c.motions[0].local_time(at(4.0)), 3.0);
    }

    #[test]
    fn a_stopped_single_pose_loop_plays_its_authored_recovery_before_easing_out() {
        let rig = rig();
        let id = Uuid::from_u128(22);
        let mut bound = BoundAnim::bind(bend(&rig, 0.7, 0.1).anim.clone(), &rig);
        bound.anim.duration = 2.4;
        bound.anim.loop_in = 0.0;
        bound.anim.loop_out = 0.0;
        bound.anim.ease_out = 0.25;
        let anim = Arc::new(bound);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        let mut c = Controller::default();
        c.sync(&[signal(id, 1, t0)], t0, |_| Some(anim.clone()));
        c.sync(&[signal(id, 1, t0)], at(3.0), |_| Some(anim.clone()));
        assert_eq!(c.motions[0].local_time(at(3.0)), 0.0);
        c.sync(&[], at(3.0), |_| Some(anim.clone()));
        c.sync(&[], at(4.5), |_| Some(anim.clone()));
        assert_eq!(c.motions[0].local_time(at(4.5)), 1.5);
        assert_eq!(
            c.motions[0].weight, 1.0,
            "the two-second recovery must not disappear after a quarter second"
        );
        c.sync(&[], at(5.3), |_| Some(anim.clone()));
        assert!(c.motions[0].weight > 0.0 && c.motions[0].weight < 1.0);
        c.sync(&[], at(5.401), |_| Some(anim.clone()));
        assert!(c.motions.is_empty());
    }

    #[test]
    fn evaluated_joint_palettes_are_continuous_across_repeated_loop_seams() {
        let rig = rig();
        let id = Uuid::from_u128(21);
        let elbow = rig.names["mElbowLeft"];
        let mut bound = BoundAnim::bind(bend(&rig, 0.0, 0.0).anim.clone(), &rig);
        let j = &mut bound.anim.joints[0];
        j.rot_keys = vec![
            aurora_assets::anim::RotKey {
                time: 1.0 / 15.0,
                rotation: Quat::from_rotation_z(0.7),
            },
            aurora_assets::anim::RotKey {
                time: 1.0,
                rotation: Quat::from_rotation_z(-0.7),
            },
        ]
        .into();
        j.pos_keys = vec![
            aurora_assets::anim::PosKey {
                time: 1.0 / 15.0,
                position: rig.local_pos[elbow] + Vec3::X * 0.1,
            },
            aurora_assets::anim::PosKey {
                time: 1.0,
                position: rig.local_pos[elbow] - Vec3::X * 0.1,
            },
        ]
        .into();
        let anim = Arc::new(bound);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        let mut c = synchronized_controller();
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let first = signal(id, 1, t0);
        c.sync(&[first], t0, |_| Some(anim.clone()));
        for cycle in 1..=100 {
            let before = at(f64::from(cycle) - 1e-6);
            c.sync(&[first], before, |_| Some(anim.clone()));
            c.evaluate(&rig, before, None, &mut out);
            let pose = out[elbow];
            let after = at(f64::from(cycle) + 1e-6);
            let next = PlayingAnimation {
                sequence: cycle + 1,
                sequence_start: after,
                ..first
            };
            c.sync(&[next], after, |_| Some(anim.clone()));
            c.evaluate(&rig, after, None, &mut out);
            let error = Mat4::from_cols_array_2d(&pose) - Mat4::from_cols_array_2d(&out[elbow]);
            assert!(error.to_cols_array().iter().all(|v| v.abs() < 5e-5), "cycle {cycle}: {error:?}");
        }
    }

    #[test]
    fn delayed_loading_and_first_visibility_join_the_same_loop_after_ten_minutes() {
        let rig = rig();
        let id = Uuid::from_u128(22);
        let mut bound = BoundAnim::bind(swing(&rig).anim.clone(), &rig);
        bound.anim.loop_in = 0.5;
        bound.anim.loop_out = 1.5;
        let anim = Arc::new(bound);
        let t0 = Instant::now();
        let loaded = t0 + Duration::from_millis(2250);
        let frame = t0 + Duration::from_millis(607250);
        let first = signal(id, 1, t0);
        let changed = PlayingAnimation {
            sequence: 2,
            sequence_start: t0 + Duration::from_secs(1),
            ..first
        };
        let mut a = synchronized_controller();
        let mut b = synchronized_controller();
        let mut unseen = synchronized_controller();
        let mut out_a = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let mut out_b = out_a.clone();
        let mut out_unseen = out_a.clone();
        a.sync(&[first], t0, |_| Some(anim.clone()));
        b.sync(&[first], t0, |_| None);
        b.sync(&[changed], loaded, |_| Some(anim.clone()));
        for c in [&mut a, &mut b, &mut unseen] {
            c.sync(&[changed], frame, |_| Some(anim.clone()));
            assert_eq!(c.motions[0].continuous_activation, t0);
            assert!((c.motions[0].local_time(frame) - 1.25).abs() < 1e-12);
        }
        a.evaluate(&rig, frame, None, &mut out_a);
        b.evaluate(&rig, frame, None, &mut out_b);
        unseen.evaluate(&rig, frame, None, &mut out_unseen);
        assert_eq!(out_a, out_b);
        assert_eq!(out_a, out_unseen);
    }

    #[test]
    fn loading_during_an_edit_preserves_receipt_origins_on_release() {
        let rig = rig();
        let anim = swing(&rig);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        let old = signal(Uuid::from_u128(23), 1, t0);
        let new = signal(Uuid::from_u128(24), 1, at(1.0));
        let mut c = synchronized_controller();
        c.sync(&[old], t0, |_| None);
        c.set_paused(true, at(0.5));
        c.sync(&[old, new], at(1.0), |_| None);
        c.set_paused(false, at(4.0));
        c.sync(&[old, new], at(4.25), |_| Some(anim.clone()));
        let old = c.motions.iter().find(|m| m.id == old.id).expect("old motion");
        let new = c.motions.iter().find(|m| m.id == new.id).expect("new motion");
        assert_eq!(old.continuous_activation, t0);
        assert_eq!(new.continuous_activation, at(1.0));
        assert!((old.local_time(at(4.25)) - 0.25).abs() < 1e-12);
        assert!((new.local_time(at(4.25)) - 1.25).abs() < 1e-12);
    }

    #[test]
    fn an_expired_one_shot_completes_once_when_editing_is_released() {
        let rig = rig();
        let id = Uuid::from_u128(25);
        let mut bound = BoundAnim::bind(swing(&rig).anim.clone(), &rig);
        bound.anim.looping = false;
        let anim = Arc::new(bound);
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        let playing = [signal(id, 1, t0)];
        let mut c = synchronized_controller();
        c.sync(&playing, t0, |_| Some(anim.clone()));
        c.set_paused(true, at(0.5));
        assert!(c.sync(&playing, at(5.0), |_| Some(anim.clone())).is_empty());
        c.set_paused(false, at(5.25));
        assert_eq!(c.sync(&playing, at(5.25), |_| Some(anim.clone())), [id]);
        assert!(c.motions.is_empty());
        assert!(c.sync(&playing, at(6.0), |_| Some(anim.clone())).is_empty());
    }

    #[test]
    fn joint_priorities_use_separate_rotation_and_position_weight_budgets() {
        let rig = rig();
        let elbow = rig.names["mElbowLeft"];
        let mut high = BoundAnim::bind(bend(&rig, 0.7, 0.5).anim.clone(), &rig);
        high.anim.base_priority = 0;
        high.anim.joints[0].priority = 6;
        let high = Arc::new(high);
        let mut low = BoundAnim::bind(bend(&rig, -0.7, 0.0).anim.clone(), &rig);
        low.anim.base_priority = 6;
        low.anim.joints[0].priority = 0;
        let target = rig.local_pos[elbow] + Vec3::X;
        low.anim.joints[0].pos_keys = vec![aurora_assets::anim::PosKey {
            time: 0.0,
            position: target,
        }]
        .into();
        let low = Arc::new(low);
        let t0 = Instant::now();
        let frame = t0 + Duration::from_millis(250);
        let (lo, hi) = (Uuid::from_u128(23), Uuid::from_u128(24));
        let mut c = synchronized_controller();
        let playing = [signal(hi, 1, t0), signal(lo, 1, t0)];
        c.sync(&playing, t0, |id| Some(if *id == hi { high.clone() } else { low.clone() }));
        c.sync(&playing, frame, |_| None);
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        c.evaluate(&rig, frame, None, &mut out);
        // High rotation consumes 0.5, lower rotation fills the other half.
        assert!((c.rot[elbow] * Vec3::X - Vec3::X).length() < 1e-5);
        // Rotation consumed none of the independent position budget.
        assert!((c.pos_delta[elbow] - Vec3::X).length() < 1e-5);
    }

    #[test]
    fn only_six_newest_joint_contributions_are_kept_at_equal_priority() {
        let rig = rig();
        let elbow = rig.names["mElbowLeft"];
        let mut oldest = BoundAnim::bind(bend(&rig, 0.7, 0.0).anim.clone(), &rig);
        oldest.anim.joints[0].pos_keys = vec![aurora_assets::anim::PosKey {
            time: 0.0,
            position: rig.local_pos[elbow] + Vec3::X,
        }]
        .into();
        let oldest = Arc::new(oldest);
        let newer = bend(&rig, -0.7, 0.0);
        let t0 = Instant::now();
        let playing: Vec<_> = (1..=7).map(|id| signal(Uuid::from_u128(id), 1, t0)).collect();
        let mut c = synchronized_controller();
        c.sync(&playing, t0, |id| {
            Some(if id.as_u128() == 1 { oldest.clone() } else { newer.clone() })
        });
        c.sync(&playing, t0 + Duration::from_secs(1), |_| None);
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        c.evaluate(&rig, t0 + Duration::from_secs(1), None, &mut out);
        assert_eq!(c.pos_delta[elbow], Vec3::ZERO);
        assert!((c.rot[elbow] * Vec3::X - Quat::from_rotation_z(-0.7) * Vec3::X).length() < 1e-5);
    }

    #[test]
    fn a_worker_keeps_no_joint_contributions_from_the_previous_avatar() {
        let rig = rig();
        let elbow = rig.names["mElbowLeft"];
        let now = Instant::now();
        let mut moving = Controller::for_control_avatar();
        moving.sync(&[signal(Uuid::from_u128(1), 1, now)], now, |_| Some(bend(&rig, 0.7, 0.0)));
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); rig.len()];
        let rest = rig.world(&rig.local_rot, Vec3::ZERO);
        for n in [rig.len(), elbow + 1, rig.len()] {
            moving.evaluate(&rig, now, None, &mut out);
            assert_ne!(out[elbow], rest[elbow].to_cols_array_2d());
            Controller::for_control_avatar().evaluate(&rig, now, None, &mut out[..n]);
            assert_eq!(out[elbow], rest[elbow].to_cols_array_2d());
        }
    }

    #[test]
    fn an_empty_high_priority_track_cannot_evict_the_sixth_joint_state() {
        let rig = rig();
        let elbow = rig.names["mElbowLeft"];
        let now = Instant::now();
        let playing: Vec<_> = (1..=7).map(|id| signal(Uuid::from_u128(id), 1, now)).collect();
        let mut c = Controller::for_control_avatar();
        c.sync(&playing, now, |id| {
            // Newest first. The sixth supplies the only translation.
            let mut clip: Animation = bend(&rig, 0.7, 0.0).anim.clone().into();
            let track = &mut clip.joints[0];
            match id.as_u128() {
                1 => {
                    track.priority = 6;
                    track.rot_keys.clear();
                }
                2 => track.pos_keys.push(aurora_assets::anim::PosKey {
                    time: 0.0,
                    position: rig.local_pos[elbow] + Vec3::X,
                }),
                _ => {}
            }
            Some(Arc::new(BoundAnim::bind(clip, &rig)))
        });
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        c.evaluate(&rig, now, None, &mut out);
        assert!((c.pos_delta[elbow] - Vec3::X).length() < 1e-5);
    }

    /// A looping animation that names an expression and a hand pose, and
    /// turns `joint` (none: an animation without joints).
    fn carrier(rig: &Rig, emote: &str, hand_pose: u32, priority: i32, joint: Option<&str>) -> Arc<BoundAnim> {
        let joints = joint
            .map(|name| aurora_assets::JointMotion {
                joint_name: name.into(),
                priority: -1,
                rot_keys: vec![aurora_assets::anim::RotKey {
                    time: 0.0,
                    rotation: Quat::IDENTITY,
                }],
                pos_keys: Vec::new(),
            })
            .into_iter()
            .collect();
        let anim = Animation {
            base_priority: priority,
            duration: 1.0,
            emote_name: emote.into(),
            loop_in: 0.0,
            loop_out: 1.0,
            looping: true,
            ends_after: None,
            ease_in: 0.0,
            ease_out: 0.0,
            hand_pose,
            joints,
        };
        Arc::new(BoundAnim::bind(anim, rig))
    }

    fn morph(c: &Controller, param: i32) -> f32 {
        c.live_morphs().iter().find(|l| l.0 == param).map_or(0.0, |l| l.1)
    }

    /// LLKeyframeMotion::onActivate starts the expression an animation
    /// names: its morph eases in for 0.3 s, holds, then eases out by 2.8 s,
    /// the closed mouth going the other way; the animation keeps looping
    /// without starting it again. Its hand pose blends in.
    #[test]
    fn an_animation_header_plays_its_expression_once_and_its_hand_pose() {
        let rig = rig();
        let mut streamer = AnimStreamer::new(PathBuf::new());
        default_motions::register(&mut streamer, &rig);
        let id = Uuid::from_u128(9);
        let anim = carrier(&rig, "Express_Smile", 3, 4, Some("mWristLeft"));
        let mut get = |m: &Uuid| if *m == id { Some(anim.clone()) } else { streamer.get(m) };
        let mut c = Controller::default();
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let t0 = Instant::now();
        let mut step = |c: &mut Controller, s: f32| {
            let now = t0 + Duration::from_secs_f32(s);
            let stopped = c.sync(&[signal(id, 1, t0)], now, &mut get);
            assert!(stopped.is_empty(), "the expression never reaches the simulator");
            c.evaluate(&rig, now, None, &mut out);
        };
        step(&mut c, 0.0);
        step(&mut c, 0.15);
        let w = morph(&c, 318);
        assert!(w > 0.2 && w < 0.8, "{w}");
        assert_eq!(morph(&c, default_motions::CLOSED_MOUTH), -w);
        step(&mut c, 1.0);
        assert_eq!(morph(&c, 318), 1.0);
        // the fist (Hands_Fist, 103) is there; relaxed (101, baked) has gone
        assert_eq!(morph(&c, 103), 1.0);
        assert_eq!(morph(&c, 101), -1.0);
        step(&mut c, 2.1);
        let w = morph(&c, 318);
        assert!(w > 0.2 && w < 0.8, "{w}");
        step(&mut c, 3.0);
        step(&mut c, 4.5);
        assert_eq!(morph(&c, 318), 0.0);
        assert_eq!(morph(&c, default_motions::CLOSED_MOUTH), 0.0);
        assert_eq!(morph(&c, 103), 1.0);
    }

    /// A gesture's expression: the simulator signals its built-in UUID,
    /// played without any asset; a stop eases it out.
    #[test]
    fn a_signalled_expression_plays_without_an_asset() {
        let rig = rig();
        let mut streamer = AnimStreamer::new(PathBuf::new());
        default_motions::register(&mut streamer, &rig);
        let wink = default_motions::emote_named("express_wink_emote").expect("wink");
        assert!(streamer.asset_settled(&wink));
        let mut c = Controller::default();
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let t0 = Instant::now();
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        c.sync(&[signal(wink, 1, t0)], at(0.0), |m| streamer.get(m));
        c.sync(&[signal(wink, 1, t0)], at(0.5), |m| streamer.get(m));
        c.evaluate(&rig, at(0.5), None, &mut out);
        assert_eq!(morph(&c, 303), 1.0);
        // without animations the hands stay relaxed, as baked
        assert_eq!(morph(&c, 101), 0.0);
        assert_eq!(c.live_morphs().len(), 2);
        c.sync(&[], at(0.6), |m| streamer.get(m));
        c.sync(&[], at(1.3), |m| streamer.get(m));
        c.evaluate(&rig, at(1.3), None, &mut out);
        let w = morph(&c, 303);
        assert!(w > 0.2 && w < 0.8, "{w}");
    }

    /// The hand pose of the strongest animation wins; among equals the
    /// oldest one (the last updated in mActiveMotions), unless a newer one
    /// drives all its joints: then the older one is not updated (#661, an
    /// animation played over an AO stand of the same priority).
    #[test]
    fn the_strongest_animation_gives_the_hand_pose() {
        let rig = rig();
        let wrist = Some("mWristLeft");
        let clips = [
            carrier(&rig, "", 3, 2, wrist),
            carrier(&rig, "", 2, 4, wrist),
            carrier(&rig, "", 12, 4, wrist),
            carrier(&rig, "", 5, 4, Some("mHead")),
            carrier(&rig, "", 8, 6, None),
        ];
        let get = |m: &Uuid| (m.as_u128() as usize).checked_sub(1).and_then(|i| clips.get(i)).cloned();
        let id = |n: u128| Uuid::from_u128(n);
        let mut c = Controller::default();
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let t0 = Instant::now();
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        let mut play = |c: &mut Controller, playing: &[PlayingAnimation], from: f32| {
            for s in [from, from + 0.5] {
                c.sync(playing, at(s), get);
                c.evaluate(&rig, at(s), None, &mut out);
            }
        };
        let (fist, point) = (signal(id(1), 1, t0), signal(id(2), 2, t0));
        play(&mut c, &[fist, point], 0.0);
        assert_eq!((morph(&c, 102), morph(&c, 103)), (1.0, 0.0));
        // a newer animation of the same priority on the same joints takes it
        let peace = signal(id(3), 3, at(1.0));
        play(&mut c, &[fist, point, peace], 1.0);
        assert_eq!((morph(&c, 102), morph(&c, 791)), (0.0, 1.0));
        // one on another joint does not: both are updated, the older wins
        let other = signal(id(4), 4, at(2.0));
        play(&mut c, &[fist, point, peace, other], 2.0);
        assert_eq!((morph(&c, 791), morph(&c, 667)), (1.0, 0.0));
        // nor does one without joints once eased in, however strong
        let jointless = signal(id(5), 5, at(3.0));
        play(&mut c, &[fist, point, peace, other, jointless], 3.0);
        assert_eq!((morph(&c, 791), morph(&c, 670)), (1.0, 0.0));
    }

    /// LLBreatheMotionRot turns the chest when no stronger animation does;
    /// LLBodyNoiseMotion adds its sway to the torso, except when sitting.
    #[test]
    fn the_chest_breathes_and_the_torso_sways_unless_sitting() {
        let rig = rig();
        let chest = LookJoints::of(&rig).chest.expect("chest");
        let torso = rig.names["mTorso"];
        let mut c = Controller::default();
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let t0 = Instant::now();
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        c.evaluate(&rig, at(0.0), None, &mut out);
        let t = std::f32::consts::FRAC_PI_2;
        c.evaluate(&rig, at(t), None, &mut out);
        assert!((c.rot[chest].angle_between(Quat::IDENTITY) - 0.05).abs() < 1e-3);
        let sway = |c: &Controller| c.held_procedural.iter().find(|s| s.0 == torso && s.4).map(|s| (s.1, s.3));
        let (prio, q) = sway(&c).expect("body noise");
        assert_eq!(prio, HIGH_PRIORITY);
        assert!(q.angle_between(default_motions::body_noise(t)) < 1e-4);
        c.sitting = true;
        c.evaluate(&rig, at(t + 0.1), None, &mut out);
        assert!(sway(&c).is_none());
        // a chest animation of higher priority hides the breath
        let lean = Animation {
            base_priority: 3,
            duration: 1.0,
            emote_name: String::new(),
            loop_in: 0.0,
            loop_out: 1.0,
            looping: true,
            ends_after: None,
            ease_in: 0.0,
            ease_out: 0.0,
            hand_pose: 1,
            joints: vec![aurora_assets::JointMotion {
                joint_name: "mChest".into(),
                priority: -1,
                rot_keys: vec![aurora_assets::anim::RotKey {
                    time: 0.0,
                    rotation: Quat::from_rotation_x(0.3),
                }],
                pos_keys: Vec::new(),
            }],
        };
        let lean = Arc::new(BoundAnim::bind(lean, &rig));
        c.sync(&[signal(Uuid::from_u128(5), 1, t0)], at(3.0), |_| Some(lean.clone()));
        c.evaluate(&rig, at(3.0), None, &mut out);
        assert!(c.rot[chest].angle_between(Quat::from_rotation_x(0.3)) < 1e-4);
    }

    /// #6044: a feral AO that moves the leg joints. Like
    /// LLVOAvatar::processSingleAnimationStateChange -> computeBodySize,
    /// the body is measured when the animation list changes, on the joint
    /// positions of the last frame drawn, and positions held after a stop
    /// still count.
    #[test]
    fn standing_body_follows_animated_leg_joints_from_the_next_animation_change() {
        let rig = rig();
        let knee = rig.names["mKneeLeft"];
        let base = Arc::new(SkeletonBase {
            local_pos: rig.local_pos.clone(),
            scale: rig.scale.clone(),
        });
        let mut legs: Animation = bend(&rig, 0.0, 0.0).anim.clone().into();
        legs.joints[0].joint_name = "mKneeLeft".into();
        legs.joints[0].pos_keys.push(aurora_assets::anim::PosKey {
            time: 0.0,
            position: rig.local_pos[knee] - Vec3::Z * 0.1,
        });
        let legs = Arc::new(BoundAnim::bind(legs, &rig));
        let (stand, other) = (Uuid::from_u128(60), Uuid::from_u128(61));
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs_f64(s);
        let get = |id: &Uuid| (*id == stand).then(|| legs.clone());
        let mut c = synchronized_controller();
        let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        c.sync(&[signal(stand, 1, t0)], t0, get);
        c.evaluate(&rig, at(0.1), Some(&base), &mut out);
        assert!((c.pos_delta[knee] + Vec3::Z * 0.1).length() < 1e-5);
        // measured when the stand started, on the rest skeleton
        assert_eq!(c.body_size_dz(&rig, &base), 0.0);
        c.sync(&[signal(stand, 1, t0)], at(0.2), get);
        assert_eq!(c.body_size_dz(&rig, &base), 0.0, "no change, no measurement");

        let mut animated = rig.local_pos.clone();
        animated[knee] -= Vec3::Z * 0.1;
        let below_centre = |local_pos: &[Vec3]| {
            let (pelvis_to_foot, height) = super::super::shape::body_size(&rig, local_pos, &rig.scale);
            0.5 * height - pelvis_to_foot
        };
        let expected = below_centre(&rig.local_pos) - below_centre(&animated);
        // longer legs: the body stands higher, by half the length added
        assert!((expected - 0.05 * rig.scale[rig.names["mHipLeft"]].z).abs() < 1e-4, "{expected}");
        // a stop then a restart seen between two passes is still a change
        // (same id and sequence, a new continuous start)
        c.sync(&[signal(stand, 1, at(0.25))], at(0.25), get);
        assert!((c.body_size_dz(&rig, &base) - expected).abs() < 1e-5);
        c.reset_pose(false);
        c.sync(&[signal(stand, 1, at(0.25))], at(0.26), get);
        c.evaluate(&rig, at(0.27), Some(&base), &mut out);
        assert_eq!(c.body_size_dz(&rig, &base), 0.0, "reset and unchanged: not measured");
        c.sync(&[signal(stand, 1, at(0.25)), signal(other, 1, at(0.3))], at(0.3), get);
        assert!((c.body_size_dz(&rig, &base) - expected).abs() < 1e-5);
        // the knee keeps the stopped stand's position
        c.sync(&[signal(other, 1, at(0.3))], at(0.4), get);
        c.evaluate(&rig, at(0.5), Some(&base), &mut out);
        c.sync(&[], at(0.6), get);
        assert!((c.body_size_dz(&rig, &base) - expected).abs() < 1e-5);
        c.reset_pose(false);
        assert_eq!(c.body_size_dz(&rig, &base), 0.0);
    }
}
