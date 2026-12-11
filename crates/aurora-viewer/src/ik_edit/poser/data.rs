// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterposer.cpp, newview/fsjointpose.cpp,
//   newview/fsjointpose.h, newview/fsposeranimator.cpp,
//   newview/fsposeranimator.h
//     Copyright (c) 2024 Angeldark Raymaker @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Complete local pose channels, including collision volumes and per-joint scale.
use super::*;
use crate::scene::anim::SkeletonBase;
use std::collections::HashMap;

#[derive(Clone, PartialEq)]
pub(crate) struct Pose {
    pub rotations: Vec<Quat>,
    pub positions: Vec<Vec3>,
    pub scales: Vec<Vec3>,
    pub locks: HashMap<usize, Mat4>,
    /// What each joint's rotation is authored from: the captured rotation
    /// until T-pose, a preset or a file replaces it. Lives in the pose so that
    /// undo restores it with the rotations. Port of FSJointState::mBaseRotation
    /// (indra/newview/fsjointpose.h, originally LGPL 2.1).
    pub origin: Vec<Quat>,
    /// The user chose a complete T-pose. Its rotations are authored even
    /// where numerically equal to rest; a joint reset can release one again.
    pub hold_rotation: Vec<bool>,
}
impl Pose {
    pub fn capture(rig: &Rig, frame: &Frame) -> Option<Self> {
        let (pose, scales) = authoring::local_pose(rig, frame)?;
        Some(Self {
            origin: pose.rotations.clone(),
            hold_rotation: vec![false; rig.len()],
            rotations: pose.rotations,
            positions: pose.positions,
            scales,
            locks: HashMap::new(),
        })
    }
    pub fn valid(&self, rig: &Rig) -> bool {
        self.rotations.len() == rig.len()
            && self.positions.len() == rig.len()
            && self.scales.len() == rig.len()
            && self.origin.len() == rig.len()
            && self.hold_rotation.len() == rig.len()
            && self
                .rotations
                .iter()
                .chain(&self.origin)
                .all(|q| q.is_finite() && (0.99..=1.01).contains(&q.length_squared()))
            && self.positions.iter().all(|p| p.is_finite() && p.abs().max_element() <= 100.0)
            && self.scales.iter().all(|s| scale_valid(*s))
            && self.locks.iter().all(|(b, m)| *b < rig.len() && m.is_finite())
    }
    /// Bake the displayed world locks into skeleton-local channels before I/O.
    /// Export must never mistake another subject's world coordinates for a pose.
    pub fn snapshot(&self, rig: &Rig, model: Mat4) -> Option<Self> {
        let resolved = self.resolved(rig, model);
        let joints = rig.world_with(&resolved.rotations, Vec3::ZERO, &resolved.positions, &self.scales);
        let mut pose = Self {
            rotations: resolved.rotations,
            positions: resolved.positions,
            scales: self.scales.clone(),
            locks: HashMap::new(),
            origin: self.origin.clone(),
            hold_rotation: self.hold_rotation.clone(),
        };
        for bone in self.locks.keys() {
            pose.locks.insert(*bone, joints[*bone]);
        }
        pose.valid(rig).then_some(pose)
    }
    pub(super) fn authored_rotation(&self, rig: &Rig, bone: usize) -> Quat {
        (rig.local_rot[bone] * self.origin[bone].inverse() * self.rotations[bone]).normalize()
    }
    /// Whether `bone` carries a change of the user on a rotation it took
    /// from the capture: what `release_changed` releases. The measure is the
    /// export's own (`storage::native` writes a track from the same distance).
    fn holds_captured(&self, rig: &Rig, bone: usize) -> bool {
        let apart = |a: Quat, b: Quat| (a - b).length_squared().min((a + b).length_squared()) > 1e-10;
        apart(self.origin[bone], rig.local_rot[bone]) && apart(self.rotations[bone], self.origin[bone])
    }
    pub(super) fn shows_more_than_export(&self, rig: &Rig) -> bool {
        (0..rig.len()).any(|bone| self.holds_captured(rig, bone))
    }
    /// Put on screen what an export writes: every joint the user changed
    /// drops the rotation the captured animation gave it and keeps the
    /// change, on the rest skeleton (`authored_rotation`). A joint left as
    /// captured, or put back by a reset, keeps following the capture: an
    /// export writes nothing of it. True when a joint changed.
    ///
    /// Firestorm does it joint by joint as each is edited while its "Also
    /// save BVH" is ticked: FSFloaterPoser hands getSavingToBvh() to
    /// FSPoserAnimator::setJointRotation and updateJointRotationFromManip as
    /// resetBaseRotationToZero, and FSJointPose::setPublicRotation then calls
    /// zeroBaseRotation (indra/newview/fsfloaterposer.cpp,
    /// fsposeranimator.cpp, fsjointpose.cpp, originally LGPL 2.1; Alchemy
    /// ships the same poser with the same rule). Aurora
    /// also does it for the joints changed before the option was ticked and
    /// when Upload as animation is asked (#5275): its exports write those
    /// joints' changes, where Firestorm's leave them out, so the screen has
    /// to show them the same way.
    pub(super) fn release_changed(&mut self, rig: &Rig) -> bool {
        let mut released = false;
        for bone in 0..rig.len() {
            if self.holds_captured(rig, bone) {
                self.rotations[bone] = self.authored_rotation(rig, bone);
                self.origin[bone] = rig.local_rot[bone];
                released = true;
            }
        }
        released
    }
    /// `release_changed` while a drag goes on, `start` being the pose it
    /// began on. A joint the drag turns keeps that turn as its handle shows
    /// it, in its parent's frame, on what the joint showed released before
    /// the drag: under the pointer it turns about the ring that is dragged.
    /// A joint whose origin the drag replaced (a mirrored counterpart) is
    /// released as everywhere else.
    fn release_dragged(&mut self, rig: &Rig, start: &Self) {
        for bone in 0..rig.len() {
            if !self.holds_captured(rig, bone) {
                continue;
            }
            self.rotations[bone] = if self.origin[bone] == start.origin[bone] {
                let turn = self.rotations[bone] * start.rotations[bone].inverse();
                (turn * start.authored_rotation(rig, bone)).normalize()
            } else {
                self.authored_rotation(rig, bone)
            };
            self.origin[bone] = rig.local_rot[bone];
        }
    }
    pub fn matrices(&self, rig: &Rig, model: Mat4) -> Vec<Mat4> {
        if self.locks.is_empty() {
            return rig.world_with(&self.rotations, Vec3::ZERO, &self.positions, &self.scales);
        }
        let pose = self.resolved(rig, model);
        rig.world_with(&pose.rotations, Vec3::ZERO, &pose.positions, &self.scales)
    }
}

/// A joint scale the poser keeps. Its sign is the shape's: some sliders
/// mirror a face or pectoral joint on one axis, and refusing those refused
/// the whole pose of such an avatar (#1249). Its floor is the capture's
/// (authoring::local_pose): a slider crossing zero leaves a joint far below
/// what an edit may reach, and that joint must not refuse the pose either.
pub(super) fn scale_valid(scale: Vec3) -> bool {
    scale.is_finite() && scale.abs().min_element() >= 1e-5 && scale.abs().max_element() <= 100.0
}
/// An edited scale held within the poser's bounds, keeping each axis's sign.
pub(super) fn bounded_scale(scale: Vec3) -> Vec3 {
    scale.signum() * scale.abs().clamp(Vec3::splat(0.001), Vec3::splat(10.0))
}

/// A drag (a handle, a marker, a slider) whose joints dropped their captured
/// rotations while it goes on. Its handle and its values were read from the
/// pose as it stood when the drag began, so the drag keeps building that
/// pose (`raw`), and the session shows the same pose released (`shown`,
/// `Pose::release_dragged` from `start`, the pose the drag began on).
/// It ends with the drag, and no longer counts once the session's pose is
/// another one (an undo, an operation, a loaded file).
pub(super) struct Gesture {
    subject: Uuid,
    shown: Arc<Pose>,
    raw: Arc<Pose>,
    start: Arc<Pose>,
}
/// The pose an edit starts from: the session's, or the one the drag in
/// progress is building.
pub(super) fn editing(gesture: &Option<Gesture>, subject: Uuid, session: &Session) -> Arc<Pose> {
    match gesture {
        Some(gesture) if gesture.subject == subject && Arc::ptr_eq(&gesture.shown, &session.pose) => gesture.raw.clone(),
        _ => session.pose.clone(),
    }
}
/// Store an edit made on `editing`'s pose. With `release` (Also .bvh), the
/// session shows it as an export writes it: every joint the edit leaves
/// with a change on a captured rotation drops that rotation
/// (`Pose::release_dragged`).
pub(super) fn store(gesture: &mut Option<Gesture>, subject: Uuid, session: &mut Session, rig: &Rig, edited: Pose, release: bool) {
    let start = match gesture.take() {
        Some(gesture) if gesture.subject == subject && Arc::ptr_eq(&gesture.shown, &session.pose) => gesture.start,
        _ => session.pose.clone(),
    };
    if release && edited.shows_more_than_export(rig) {
        let mut shown = edited.clone();
        shown.release_dragged(rig, &start);
        let shown = Arc::new(shown);
        session.pose = shown.clone();
        *gesture = Some(Gesture {
            subject,
            shown,
            raw: Arc::new(edited),
            start,
        });
    } else {
        session.pose = Arc::new(edited);
    }
}

#[derive(Clone)]
pub(super) struct Session {
    /// Shape and worn-mesh rest from which the local pose channels are based.
    pub rest: Arc<SkeletonBase>,
    /// Editor-only creation paths bind to Scene's authoritative rest on the
    /// next animation tick, before rendering the pose.
    pub rest_initialized: bool,
    pub base: Arc<Pose>,
    pub pose: Arc<Pose>,
    pub enabled: bool,
    pub undo: Vec<Arc<Pose>>,
    pub redo: Vec<Arc<Pose>>,
}
impl Session {
    pub fn new(pose: Pose) -> Self {
        let pose = Arc::new(pose);
        let rest = Arc::new(SkeletonBase {
            local_pos: pose.positions.clone(),
            scale: pose.scales.clone(),
        });
        Self {
            rest,
            rest_initialized: false,
            base: pose.clone(),
            pose,
            enabled: true,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }
    pub fn rebase(&mut self, rest: Arc<SkeletonBase>) {
        if !self.rest_initialized {
            self.rest = rest;
            self.rest_initialized = true;
            return;
        }
        if Arc::ptr_eq(&self.rest, &rest) {
            return;
        }
        if *self.rest == *rest {
            self.rest = rest;
            return;
        }
        let old = &self.rest;
        for pose in [&mut self.base, &mut self.pose]
            .into_iter()
            .chain(self.undo.iter_mut())
            .chain(self.redo.iter_mut())
        {
            rebase_pose(Arc::make_mut(pose), old, &rest);
        }
        self.rest = rest;
    }
    pub fn checkpoint(&mut self) {
        if self.undo.len() == 64 {
            self.undo.remove(0);
        }
        self.undo.push(self.pose.clone());
        self.redo.clear();
    }
    pub fn history(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(pose) = from.pop() {
            to.push(std::mem::replace(&mut self.pose, pose));
        }
    }
    pub fn edited(&self, bone: usize) -> bool {
        self.pose.rotations[bone].dot(self.base.rotations[bone]).abs() < 0.9999999
            || self.pose.positions[bone].distance_squared(self.base.positions[bone]) > 1e-10
            || self.pose.scales[bone].distance_squared(self.base.scales[bone]) > 1e-10
    }
    /// The pose an export writes: the user's changes on the rest skeleton,
    /// without what the captured pose brought (FSPoserAnimator::
    /// getJointExportRotation, indra/newview/fsposeranimator.cpp, writes the
    /// change and not the base too). A change, not a filter on edited joints,
    /// so that touching a joint does not bring its captured rotation along.
    pub fn authored(&self, rig: &Rig, model: Mat4) -> Option<Pose> {
        let resolved = self.pose.snapshot(rig, model)?;
        let pose = Pose {
            rotations: (0..rig.len()).map(|b| resolved.authored_rotation(rig, b)).collect(),
            positions: (0..rig.len())
                .map(|b| rig.local_pos[b] + resolved.positions[b] - self.base.positions[b])
                .collect(),
            scales: rig.scale.clone(),
            locks: HashMap::new(),
            origin: rig.local_rot.clone(),
            hold_rotation: resolved.hold_rotation,
        };
        pose.valid(rig).then_some(pose)
    }
}

fn rebase_pose(pose: &mut Pose, old: &SkeletonBase, new: &SkeletonBase) {
    let count = pose.positions.len().min(old.local_pos.len()).min(new.local_pos.len());
    for bone in 0..count {
        pose.positions[bone] += new.local_pos[bone] - old.local_pos[bone];
    }
    let count = pose.scales.len().min(old.scale.len()).min(new.scale.len());
    for bone in 0..count {
        let raw = new.scale[bone] * (pose.scales[bone] / old.scale[bone]);
        let sign = pose.scales[bone].signum() * old.scale[bone].signum() * new.scale[bone].signum();
        let rebased = sign * raw.abs().clamp(Vec3::splat(1e-5), Vec3::splat(100.0));
        // A shape slider can flatten a rest axis to zero (#1249): the ratio
        // is then meaningless, so that axis takes the new rest scale, held
        // in the same bounds. A rest still flat after a later shape change
        // would otherwise give the pose a zero axis, which `scale_valid`
        // refuses: the whole pose, and every undo step rebased with it,
        // would be dropped.
        let fallback = new.scale[bone].signum() * new.scale[bone].abs().clamp(Vec3::splat(1e-5), Vec3::splat(100.0));
        let usable = old.scale[bone].abs().cmpge(Vec3::splat(1e-5));
        pose.scales[bone] = Vec3::select(usable, rebased, fallback);
    }
}
/// A joint's rotation mirrored on its counterpart, in that joint's own rest
/// frame. Origins go through it too: a mirrored joint keeps the change only.
pub(super) fn mirrored(rig: &Rig, q: Quat, from: usize, to: usize) -> Quat {
    let relative = rig.local_rot[from].inverse() * q;
    (rig.local_rot[to] * Quat::from_xyzw(-relative.x, relative.y, -relative.z, relative.w)).normalize()
}
