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
                        // a pin that already holds is left alone: solving
                        // it again drifts, and a pose kept as shown
                        // (`Session::set_starting_point`) must stay put
                        if self.pin_holds(rig, &pose, bone, q, p) {
                            continue;
                        }

                        let root = ik::default_root(rig, bone);
                        let mode = if rig.parent[bone].is_none() { Mode::Direct } else { Mode::Ik };
                        solve(rig, &mut pose, &self.scales, bone, p, Some(q), root, mode);
                    }
                }
            }
        }
        pose
    }
    /// Whether `bone` is where its pin wants it under `pose`, turn and
    /// place, within what a solve cannot improve.
    fn pin_holds(&self, rig: &Rig, pose: &LocalPose, bone: usize, turn: Quat, place: Vec3) -> bool {
        const PLACE: f32 = 1e-5;
        const TURN: f32 = 1.0 - 1e-6;

        let joints = rig.world_with(&pose.rotations, Vec3::ZERO, &pose.positions, &self.scales);
        let (_, q, p) = joints[bone].to_scale_rotation_translation();
        p.distance(place) < PLACE && q.dot(turn).abs() > TURN
    }

    pub(super) fn move_joint(&mut self, rig: &Rig, bone: usize, position: Vec3, only: bool) -> bool {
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
    /// Fit the positions a loaded file gives whole (`whole`: an animation's,
    /// an old pose file's) to this shape: they are another body's offsets, or
    /// a zero, so the joint keeps its own and the ones above it turn to reach
    /// the place. Only an unparented root may translate freely. A pose saved
    /// as changes from the joint's own place brings no other body's lengths:
    /// its offsets stay as saved, as Firestorm's loadJointPosition
    /// (indra/newview/fsposeranimator.cpp) sets them. Solved too, a torso
    /// moved by a millimetre turned the upper body over (the spine folds back
    /// on itself: mSpine1 stands where mTorso does).
    pub(super) fn keep_offsets(&mut self, rig: &Rig, reference: &Self, whole: &[bool]) {
        let requested = rig.world_with(&self.rotations, Vec3::ZERO, &self.positions, &self.scales);
        let translated: Vec<_> = rig
            .order
            .iter()
            .copied()
            .filter(|b| whole[*b] && rig.parent[*b].is_some() && self.positions[*b] != reference.positions[*b])
            .collect();
        for &bone in &translated {
            self.positions[bone] = reference.positions[bone];
        }
        for bone in translated {
            self.move_joint_for_import(rig, bone, requested[bone].w_axis.truncate());
        }
    }
}
