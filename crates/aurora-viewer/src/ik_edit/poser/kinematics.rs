// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterposer.cpp, newview/fsjointpose.h,
//   newview/fsposeranimator.cpp, newview/fsposeranimator.h
//     Copyright (c) 2024 Angeldark Raymaker @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Articulated posing uses only the numerical solver, never binding state.
use super::*;
use crate::scene::ik::LocalPose;

fn solve(
    rig: &Rig,
    pose: &mut LocalPose,
    scales: &[Vec3],
    bone: usize,
    position: Vec3,
    rotation: Option<Quat>,
    root: usize,
    mode: Mode,
) -> bool {
    ik::apply_goal(
        rig,
        pose,
        Vec3::ZERO,
        scales,
        &Goal {
            weight: 1.0,
            bone,
            root,
            position,
            contact: Vec3::ZERO,
            mode,
            pole: None,
            rotation,
        },
    )
}
fn spine(name: &str) -> bool {
    matches!(
        name,
        "mPelvis" | "mTorso" | "mChest" | "mSpine1" | "mSpine2" | "mSpine3" | "mSpine4"
    )
}
/// Stop a poser chain before it can recruit the torso. The neck is not
/// spine here: a head position drag bends the neck, as a shoulder bends its
/// collar, and the neck itself still moves directly. Runtime IK keeps its
/// independent `default_root` policy in scene::ik.
///
/// Nor does a chain reach a joint switched off (`enabled`): that joint
/// follows the animation, and a solve through it would rewrite the pose the
/// user keeps for it, unseen until it is switched back on. The chain starts
/// below it, and the joint right under it moves alone, as Firestorm never
/// changes a joint it is not posing (`currentlyPosingJoint`,
/// indra/newview/fsfloaterposer.cpp).
fn poser_root(rig: &Rig, bone: usize, enabled: &[bool]) -> usize {
    let parent = rig.parent[bone].unwrap_or(bone);
    if spine(&rig.canonical_names[parent]) {
        return bone;
    }
    let root = ik::default_root(rig, bone);
    let root = if spine(&rig.canonical_names[root]) { parent } else { root };
    below_switched_off(rig, bone, root, enabled)
}
/// The highest joint of the chain from `bone` up to `root` that has no joint
/// switched off between itself and `bone`.
fn below_switched_off(rig: &Rig, bone: usize, root: usize, enabled: &[bool]) -> usize {
    let mut start = bone;
    let mut at = rig.parent[bone];
    while start != root
        && let Some(joint) = at
    {
        if !enabled.get(joint).copied().unwrap_or(true) {
            break;
        }
        start = joint;
        at = rig.parent[joint];
    }
    start
}
/// The rotation of a joint matrix whose scale is known, signs included
/// (`Rig::world_with` builds it as translation × rotation × scale). A
/// shape slider can leave a joint a negative scale on one axis, and a
/// matrix alone does not tell which: glam's decomposition puts the sign on
/// X and turns the rotation half a turn when another axis is the mirrored
/// one.
pub(super) fn signed_rotation(m: Mat4, scale: Vec3) -> Option<Quat> {
    if !scale.is_finite() || scale.abs().min_element() < 1e-5 {
        return None;
    }
    let axes = glam::Mat3::from_cols(
        m.x_axis.truncate() / scale.x,
        m.y_axis.truncate() / scale.y,
        m.z_axis.truncate() / scale.z,
    );
    let q = Quat::from_mat3(&axes).normalize();
    q.is_finite().then_some(q)
}
/// The joints a position move of `bone` turns (`SubjectPose::move_joint`
/// without "Move this joint only"): its chain, from the root the move bends
/// down to the joint itself, below a joint switched off (`enabled`). Empty
/// for a joint that moves directly.
pub(super) fn bent_by_move(rig: &Rig, bone: usize, enabled: &[bool]) -> Vec<usize> {
    let root = poser_root(rig, bone, enabled);
    if rig.parent[bone].is_none() || root == bone {
        return Vec::new();
    }
    ik::chain(rig, bone, root).unwrap_or_default()
}
impl SubjectPose {
    pub(super) fn resolved(&self, rig: &Rig, model: Mat4) -> LocalPose {
        let mut pose = LocalPose {
            rotations: self.rotations.clone(),
            positions: self.positions.clone(),
        };
        if !self.locks.is_empty() {
            let inverse = model.inverse();
            // Deterministic, bounded relaxation of multiple pins. An unreachable
            // pin yields at the chain's reach instead of translating a child.
            for _ in 0..3 {
                for &bone in &rig.order {
                    if let Some(target) = self.locks.get(&bone) {
                        let (_, q, p) = (inverse * *target).to_scale_rotation_translation();
                        let root = ik::default_root(rig, bone);
                        let mode = if rig.parent[bone].is_none() { Mode::Direct } else { Mode::Ik };
                        solve(rig, &mut pose, &self.scales, bone, p, Some(q), root, mode);
                    }
                }
            }
        }
        pose
    }
    /// The pose as it is drawn (`Pose::matrices_with_animation`): resolved,
    /// with the joints switched off in the channels the animation gave them,
    /// read back from the drawn skeleton (`live_channels`). An edit of a
    /// joint below one of them starts from this pose, so that it lands where
    /// the joint shows and is drawn there again.
    pub(super) fn drawn(&self, rig: &Rig, frame: &Frame) -> LocalPose {
        let mut pose = self.resolved(rig, frame.model);
        if self.enabled.iter().all(|on| *on) {
            return pose;
        }
        if let Some(live) = self.live_channels(rig, frame) {
            for bone in (0..rig.len()).filter(|b| !self.enabled[*b]) {
                pose.rotations[bone] = live.rotations[bone];
                pose.positions[bone] = live.positions[bone];
            }
        }
        pose
    }
    /// The local channels the drawn skeleton (`frame.joints`) was built
    /// with: the inverse of `Rig::world_with` with this pose's own scales,
    /// whose signs are known. A shape slider can leave a joint a negative
    /// scale, and a matrix alone does not say which axis is mirrored
    /// (`authoring::local_pose` guesses the reading nearest the rest pose,
    /// which an animated joint far from rest can defeat).
    fn live_channels(&self, rig: &Rig, frame: &Frame) -> Option<LocalPose> {
        let n = rig.len();
        if frame.joints.len() != n || self.scales.len() != n {
            return None;
        }
        let inverse = frame.model.inverse();
        let mut world = Vec::with_capacity(n);
        for (joint, scale) in frame.joints.iter().zip(&self.scales) {
            let m = inverse * *joint;
            let q = signed_rotation(m, *scale)?;
            let p = m.w_axis.truncate();
            if !p.is_finite() {
                return None;
            }
            world.push((q, p));
        }
        let mut pose = LocalPose {
            rotations: vec![Quat::IDENTITY; n],
            positions: vec![Vec3::ZERO; n],
        };
        for bone in 0..n {
            let (q, p) = world[bone];
            let (parent_q, parent_p, parent_scale) = match rig.parent[bone] {
                Some(parent) => (world[parent].0, world[parent].1, self.scales[parent]),
                None => (Quat::IDENTITY, Vec3::ZERO, rig.parent_scale[bone]),
            };
            if parent_scale.abs().min_element() < 1e-5 {
                return None;
            }
            pose.rotations[bone] = (parent_q.inverse() * q).normalize();
            pose.positions[bone] = parent_q.inverse() * (p - parent_p) / parent_scale;
        }
        Some(pose)
    }
    /// Where a world pin of `bone` holds it from now on: where it shows, or,
    /// below a joint switched off, its place in the stored pose. The pins are
    /// solved in the stored pose before the animation's channels replace
    /// those joints' (`Pose::matrices_with_animation`), so a pin on the place
    /// shown would bend the chain and move the joint when it is set. A loaded
    /// pin starts the same way (`Document::apply`).
    pub(super) fn pin_target(&self, rig: &Rig, frame: &Frame, bone: usize) -> Mat4 {
        let below_off = std::iter::successors(rig.parent[bone], |b| rig.parent[*b]).any(|b| !self.enabled[b]);
        if below_off {
            frame.model * self.matrices(rig, frame.model)[bone]
        } else {
            frame.joints[bone]
        }
    }
    /// The joints' places as drawn (`drawn`), without the avatar's model.
    pub(super) fn drawn_matrices(&self, rig: &Rig, frame: &Frame) -> Vec<Mat4> {
        let pose = self.drawn(rig, frame);
        rig.world_with(&pose.rotations, Vec3::ZERO, &pose.positions, &self.scales)
    }
    /// Put back the stored channels of the joints switched off, after an
    /// edit worked on the drawn pose (`drawn`): an edit never changes them.
    pub(super) fn keep_switched_off(&mut self, stored: &Self) {
        for bone in (0..self.enabled.len()).filter(|b| !self.enabled[*b]) {
            self.rotations[bone] = stored.rotations[bone];
            self.positions[bone] = stored.positions[bone];
        }
    }
    pub(super) fn move_joint(&mut self, rig: &Rig, bone: usize, position: Vec3, only: bool) -> bool {
        // a joint left to the animation is not moved (see `poser_root`)
        if !self.enabled.get(bone).copied().unwrap_or(true) {
            return false;
        }
        let mut pose = LocalPose {
            rotations: self.rotations.clone(),
            positions: self.positions.clone(),
        };
        let (root, mode) = if only {
            // Legacy Viewer FSPoserAnimator::setJointPosition
            // (indra/newview/fsposeranimator.cpp) uses its NONE style to set
            // this joint directly, without solving an IK chain.
            (bone, Mode::Direct)
        } else {
            let root = poser_root(rig, bone, &self.enabled);
            let mode = if rig.parent[bone].is_none() || root == bone {
                Mode::Direct
            } else {
                Mode::Ik
            };
            (root, mode)
        };
        if mode == Mode::Direct {
            // a direct move only translates, in its parent's frame composed
            // from the local rotations as `Rig::world_with` builds it: the
            // solver reads the frame back from a matrix, which rounds (Mirror
            // would take that for a turn) and turns a parent a shape slider
            // mirrors on Y or Z half a turn (the decomposition puts the sign
            // on X)
            let Some(local) = self.direct_position(rig, bone, position) else {
                return false;
            };
            pose.positions[bone] = local;
        } else if !solve(rig, &mut pose, &self.scales, bone, position, None, root, mode) {
            return false;
        }
        // the chain stops below a switched-off joint; the body assistance of
        // a long limb must not reach one either
        for joint in (0..self.enabled.len()).filter(|b| !self.enabled[*b]) {
            pose.rotations[joint] = self.rotations[joint];
            pose.positions[joint] = self.positions[joint];
        }
        self.rotations = pose.rotations;
        self.positions = pose.positions;
        true
    }
    /// The local position that puts `bone` at `position` (avatar frame)
    /// without changing its parent: the inverse of `Rig::world_with` for
    /// one joint.
    fn direct_position(&self, rig: &Rig, bone: usize, position: Vec3) -> Option<Vec3> {
        let (parent_q, parent_p, parent_scale) = match rig.parent[bone] {
            Some(parent) => {
                let q = std::iter::successors(Some(parent), |j| rig.parent[*j])
                    .fold(Quat::IDENTITY, |below, j| (self.rotations[j] * below).normalize());
                let p = rig.world_with(&self.rotations, Vec3::ZERO, &self.positions, &self.scales)[parent]
                    .w_axis
                    .truncate();
                (q, p, self.scales[parent])
            }
            None => (Quat::IDENTITY, Vec3::ZERO, rig.parent_scale[bone]),
        };
        if parent_scale.abs().min_element() < 1e-5 || !position.is_finite() {
            return None;
        }
        let local = parent_q.inverse() * (position - parent_p) / parent_scale;
        local.is_finite().then_some(local)
    }
    fn move_joint_for_import(&mut self, rig: &Rig, bone: usize, position: Vec3) -> bool {
        // a joint left to the animation is not moved, nor does it bend the
        // joints above it, as in `move_joint`
        if !self.enabled[bone] {
            return false;
        }
        let mut pose = LocalPose {
            rotations: self.rotations.clone(),
            positions: self.positions.clone(),
        };
        let mode = if rig.parent[bone].is_none() { Mode::Direct } else { Mode::Ik };
        // the chain stops below a joint switched off, as in `move_joint`: the
        // file's place is then only approached, and a joint right under one
        // keeps its offset
        let root = below_switched_off(rig, bone, ik::default_root(rig, bone), &self.enabled);
        if mode == Mode::Ik && root == bone {
            return false;
        }
        if !solve(rig, &mut pose, &self.scales, bone, position, None, root, mode) {
            return false;
        }
        for joint in (0..self.enabled.len()).filter(|b| !self.enabled[*b]) {
            pose.rotations[joint] = self.rotations[joint];
            pose.positions[joint] = self.positions[joint];
        }
        self.rotations = pose.rotations;
        self.positions = pose.positions;
        true
    }
    /// `keep_offsets` after a load. A joint switched off does not show, so
    /// its stored pose, the file's or its own, stays as it is for when it is
    /// switched on again: neither retargeted nor a reason to bend the joints
    /// above it. A `foreign` joint's place came with the bone lengths of the
    /// body the file was made on: switched off, it takes this body's.
    pub(super) fn retarget(&mut self, rig: &Rig, reference: &Self, foreign: &[usize]) {
        self.off_joints_at(reference, foreign, |pose| pose.keep_offsets(rig, reference));
        for (unfitted, on) in self.unfitted.iter_mut().zip(&self.enabled) {
            *unfitted &= !on;
        }
    }
    /// Fit with the joints switched off at this body's places, as they show,
    /// so that the places of the joints below are read there. Each then has
    /// its own pose back, but the place of the `foreign` ones.
    fn off_joints_at(&mut self, reference: &Self, foreign: &[usize], fit: impl FnOnce(&mut Self)) {
        let off: Vec<_> = (0..self.enabled.len()).filter(|&b| !self.enabled[b]).collect();
        let kept: Vec<_> = off
            .iter()
            .filter(|b| !foreign.contains(b))
            .map(|&b| (b, self.rotations[b], self.positions[b]))
            .collect();
        // (all of them, before any place below is read)
        for bone in off {
            self.positions[bone] = reference.positions[bone];
        }
        fit(self);
        for (bone, rotation, position) in kept {
            self.rotations[bone] = rotation;
            self.positions[bone] = position;
        }
    }
    /// The retargeting of the joints a file loaded switched off, once they
    /// are switched on: their file's place is reached by bending the joints
    /// above, without moving them from this body's (`keep_offsets`). A place
    /// the user gave a joint is not a file's and comes back as it was.
    pub(super) fn fit_loaded(&mut self, rig: &Rig, reference: &Self) {
        let fitted: Vec<_> = rig.order.iter().copied().filter(|&b| self.unfitted[b] && self.enabled[b]).collect();
        self.off_joints_at(reference, &[], |pose| pose.reach_with_offsets(rig, reference, fitted.clone()));
        for bone in fitted {
            self.unfitted[bone] = false;
        }
    }
    /// Retarget imported translations without changing the subject's shaped
    /// parent offsets. Only an unparented root may translate freely.
    fn keep_offsets(&mut self, rig: &Rig, reference: &Self) {
        let translated = rig
            .order
            .iter()
            .copied()
            .filter(|b| rig.parent[*b].is_some() && self.positions[*b] != reference.positions[*b])
            .collect();
        self.reach_with_offsets(rig, reference, translated);
    }
    /// Give these joints (parents first) the reference's offsets, and bend
    /// the joints above them towards the places they had.
    fn reach_with_offsets(&mut self, rig: &Rig, reference: &Self, translated: Vec<usize>) {
        if translated.is_empty() {
            return;
        }
        let requested = rig.world_with(&self.rotations, Vec3::ZERO, &self.positions, &self.scales);
        for &bone in &translated {
            self.positions[bone] = reference.positions[bone];
        }
        for bone in translated {
            self.move_joint_for_import(rig, bone, requested[bone].w_axis.truncate());
        }
    }
}
