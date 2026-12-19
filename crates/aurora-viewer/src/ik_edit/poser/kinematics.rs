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
/// A face joint (under mFaceRoot, ears and the face root included) or an
/// eye. Their chains are a few centimetres long and end at the head: solved
/// as a chain, a Position drag on an ear turns the whole head (#3972).
pub(super) fn face(rig: &Rig, bone: usize) -> bool {
    if matches!(rig.canonical_names[bone].as_str(), "mEyeLeft" | "mEyeRight") {
        return true;
    }
    let mut joint = Some(bone);
    while let Some(j) = joint {
        if rig.canonical_names[j] == "mFaceRoot" {
            return true;
        }
        joint = rig.parent[j];
    }
    false
}
/// Stop a poser chain before it can recruit the torso. The neck is not
/// spine here: a head position drag bends the neck, as a shoulder bends its
/// collar, and the neck itself still moves directly. Runtime IK keeps its
/// independent `default_root` policy in scene::ik.
fn poser_root(rig: &Rig, bone: usize) -> usize {
    let parent = rig.parent[bone].unwrap_or(bone);
    if spine(&rig.canonical_names[parent]) {
        return bone;
    }
    let root = ik::default_root(rig, bone);
    if spine(&rig.canonical_names[root]) { parent } else { root }
}
/// The joints a position move of `bone` turns (`SubjectPose::move_joint`
/// without "Move this joint only"): its chain, from the root the move bends
/// down to the joint itself. Empty for a joint that moves directly.
pub(super) fn bent_by_move(rig: &Rig, bone: usize) -> Vec<usize> {
    let root = poser_root(rig, bone);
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
    pub(super) fn move_joint(&mut self, rig: &Rig, bone: usize, position: Vec3, only: bool) -> bool {
        let mut pose = LocalPose {
            rotations: self.rotations.clone(),
            positions: self.positions.clone(),
        };
        let (root, mode) = if only || face(rig, bone) {
            // Firestorm's FSPoserAnimator::setJointPosition
            // (indra/newview/fsposeranimator.cpp) uses its NONE style to set
            // this joint directly, without solving an IK chain. A face joint
            // always moves so, as every joint does there: the chain bend is
            // kept for the limbs, the neck and the head.
            (bone, Mode::Direct)
        } else {
            let root = poser_root(rig, bone);
            let mode = if rig.parent[bone].is_none() || root == bone {
                Mode::Direct
            } else {
                Mode::Ik
            };
            (root, mode)
        };
        if !solve(rig, &mut pose, &self.scales, bone, position, None, root, mode) {
            return false;
        }
        if mode == Mode::Direct {
            // a direct move only translates: the solver rebuilds the local
            // rotation from world matrices, which rounds, and Mirror would
            // take that rounding for a turn of this joint
            pose.rotations[bone] = self.rotations[bone];
        }
        self.rotations = pose.rotations;
        self.positions = pose.positions;
        true
    }
    fn move_joint_for_import(&mut self, rig: &Rig, bone: usize, position: Vec3) -> bool {
        let mut pose = LocalPose {
            rotations: self.rotations.clone(),
            positions: self.positions.clone(),
        };
        let mode = if rig.parent[bone].is_none() { Mode::Direct } else { Mode::Ik };
        if !solve(
            rig,
            &mut pose,
            &self.scales,
            bone,
            position,
            None,
            ik::default_root(rig, bone),
            mode,
        ) {
            return false;
        }
        self.rotations = pose.rotations;
        self.positions = pose.positions;
        true
    }
    /// Retarget imported translations without changing the subject's shaped
    /// parent offsets. Only an unparented root may translate freely, and the
    /// face joints and eyes keep theirs: their Position moves them alone
    /// (`move_joint`), so a saved face edit is a translation of its own, and
    /// retargeted as a chain it would turn the head again on Load (#3972).
    pub(super) fn keep_offsets(&mut self, rig: &Rig, reference: &Self) {
        let requested = rig.world_with(&self.rotations, Vec3::ZERO, &self.positions, &self.scales);
        let translated: Vec<_> = rig
            .order
            .iter()
            .copied()
            .filter(|b| rig.parent[*b].is_some() && !face(rig, *b) && self.positions[*b] != reference.positions[*b])
            .collect();
        for &bone in &translated {
            self.positions[bone] = reference.positions[bone];
        }
        for bone in translated {
            self.move_joint_for_import(rig, bone, requested[bone].w_axis.truncate());
        }
    }
}
