// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/fsfloaterposer.cpp, newview/fsjointpose.cpp,
//   newview/fsjointpose.h, newview/fsposeranimator.cpp,
//   newview/fsposeranimator.h, newview/fsposingmotion.cpp
//     Copyright (c) 2024 Angeldark Raymaker @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsmaniprotatejoint.cpp
//     Copyright (c) 2025 Beq Janus @ Second Life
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
    /// True for posed joints; false leaves rotation and position to live animation.
    pub enabled: Vec<bool>,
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
            enabled: vec![true; rig.len()],
        })
    }
    pub fn valid(&self, rig: &Rig) -> bool {
        self.rotations.len() == rig.len()
            && self.positions.len() == rig.len()
            && self.scales.len() == rig.len()
            && self.origin.len() == rig.len()
            && self.enabled.len() == rig.len()
            && self.hold_rotation.len() == rig.len()
            && self
                .rotations
                .iter()
                .chain(&self.origin)
                .all(|q| q.is_finite() && (0.99..=1.01).contains(&q.length_squared()))
            && self.positions.iter().all(|p| position_valid(*p))
            && self.scales.iter().all(|s| scale_valid(*s))
            && self.locks.iter().all(|(b, m)| *b < rig.len() && m.is_finite())
    }
    /// The joints switched off as `before` keeps them: a change of the whole
    /// pose leaves them, as an edit of one joint does. Firestorm's T-pose and
    /// hand presets write them too (FSPosingMotion::
    /// setAllRotationsToZeroAndClearUndo, FSPoserAnimator::loadJointRotation),
    /// unseen until the joint is switched on again and its pose is gone.
    pub fn leave_switched_off(&mut self, before: &Self) {
        for b in (0..before.enabled.len()).filter(|b| !before.enabled[*b]) {
            self.enabled[b] = false;
            self.rotations[b] = before.rotations[b];
            self.positions[b] = before.positions[b];
            self.scales[b] = before.scales[b];
            self.origin[b] = before.origin[b];
            self.hold_rotation[b] = before.hold_rotation[b];
            self.locks.remove(&b);
        }
    }
    /// Bake the displayed world locks into skeleton-local channels before I/O.
    /// Export must never mistake another subject's world coordinates for a pose.
    /// A joint switched off keeps its stored channels: a lock's solve can bend
    /// one above it, which follows the animation on screen.
    pub fn snapshot(&self, rig: &Rig, model: Mat4) -> Option<Self> {
        let resolved = self.resolved(rig, model);
        let joints = rig.world_with(&resolved.rotations, Vec3::ZERO, &resolved.positions, &self.scales);
        let mut pose = Self {
            rotations: resolved.rotations,
            positions: resolved.positions,
            scales: self.scales.clone(),
            locks: HashMap::new(),
            origin: self.origin.clone(),
            enabled: self.enabled.clone(),
            hold_rotation: self.hold_rotation.clone(),
        };
        pose.keep_switched_off(self);
        for bone in self.locks.keys() {
            pose.locks.insert(*bone, joints[*bone]);
        }
        pose.valid(rig).then_some(pose)
    }
    pub(super) fn authored_rotation(&self, rig: &Rig, bone: usize) -> Quat {
        (rig.local_rot[bone] * self.origin[bone].inverse() * self.rotations[bone]).normalize()
    }
    /// Whether an export writes `bone`'s rotation in full: the joint counts
    /// from the rest rotation (after T-pose, a hand preset, a loaded file,
    /// or once shown as exported), and no longer from the captured one.
    pub(super) fn exports_in_full(&self, rig: &Rig, bone: usize) -> bool {
        !apart(self.origin[bone], rig.local_rot[bone])
    }
    /// Whether `bone` carries a change of the user on a rotation it took
    /// from the capture: what `release_changed` releases. The measure is the
    /// export's own (`storage::native` writes a track from the same distance).
    /// Not a joint switched off: an export writes nothing of it, and its
    /// stored pose stays as it is until it is switched on again.
    fn holds_captured(&self, rig: &Rig, bone: usize) -> bool {
        self.enabled[bone] && !self.exports_in_full(rig, bone) && apart(self.rotations[bone], self.origin[bone])
    }
    /// A lock on a chain that still counts from the capture is part of it:
    /// its solve bends that chain on screen, and the export would write the
    /// bend on the rest skeleton (`locks_on_captured`).
    pub(super) fn shows_more_than_export(&self, rig: &Rig) -> bool {
        (0..rig.len()).any(|bone| self.holds_captured(rig, bone)) || self.locks_on_captured(rig)
    }
    /// The joints the lock of `bone` bends: `kinematics`'s `resolved` solves
    /// them from `ik::default_root`.
    fn lock_chain(rig: &Rig, bone: usize) -> impl Iterator<Item = usize> + '_ {
        let root = ik::default_root(rig, bone);
        std::iter::successors(Some(bone), move |&b| if b == root { None } else { rig.parent[b] }).take(12)
    }
    /// The joints the lock of `bone` bends that still count from the
    /// capture or are switched off, root first: what keeps that lock from holding while the
    /// pose shows what an export writes (`keep_exported_locks`). A move of
    /// the joint does not always reach them (its chain stops before the
    /// torso, and some joints move directly), so the window names them.
    pub(super) fn lock_holders(&self, rig: &Rig, bone: usize) -> Vec<usize> {
        let mut held: Vec<usize> = Self::lock_chain(rig, bone).filter(|&b| !self.exports_solved(rig, b)).collect();
        held.reverse();
        held
    }
    /// Whether a lock bends a joint that still counts from its captured
    /// rotation, or one switched off.
    fn locks_on_captured(&self, rig: &Rig) -> bool {
        self.locks
            .keys()
            .any(|&bone| Self::lock_chain(rig, bone).any(|b| !self.exports_solved(rig, b)))
    }
    /// Whether an export holds what a lock's solve does to `bone`: written in
    /// full, and not switched off, since an export writes nothing of a joint
    /// left to the animation.
    fn exports_solved(&self, rig: &Rig, bone: usize) -> bool {
        self.enabled[bone] && self.exports_in_full(rig, bone)
    }
    /// While the pose shows what an export writes, a lock holds only a chain
    /// that exports in full: the others go. Port of the rule of
    /// FSPoserAnimator::pullPinnedJointToPin (indra/newview/
    /// fsposeranimator.cpp, originally LGPL 2.1): with "Also save BVH"
    /// ticked, a pin whose joint, parent or grandparent still has a base
    /// rotation is cleared at its first solve, so that no captured rotation
    /// is rewritten by a pin. Nor one with a joint switched off, whose share
    /// of the solve the export leaves out. True when a lock went.
    fn keep_exported_locks(&mut self, rig: &Rig) -> bool {
        let before = self.locks.len();
        let (origin, enabled) = (&self.origin, &self.enabled);
        // (`exports_solved`)
        self.locks
            .retain(|&bone, _| Self::lock_chain(rig, bone).all(|b| enabled[b] && !apart(origin[b], rig.local_rot[b])));
        self.locks.len() != before
    }
    /// `forget_locks` for whatever made a joint count from the rest rotation
    /// since `before` (a counterpart given the origin of a joint that
    /// exports in full, by Mirror or a mirrored edit): the lock of a chain
    /// was read on the pose shown before, which that joint no longer holds.
    pub(super) fn forget_locks_since(&mut self, rig: &Rig, before: &Self) {
        if self.locks.is_empty() {
            return;
        }
        let released: Vec<bool> = (0..rig.len())
            .map(|bone| self.exports_in_full(rig, bone) && !before.exports_in_full(rig, bone))
            .collect();
        self.forget_locks(rig, &released);
    }
    /// `bone` as an export writes it: the change it holds, on the rest
    /// skeleton. False when it already was.
    fn release(&mut self, rig: &Rig, bone: usize) -> bool {
        if self.exports_in_full(rig, bone) {
            return false;
        }
        self.rotations[bone] = self.authored_rotation(rig, bone);
        self.origin[bone] = rig.local_rot[bone];
        true
    }
    /// A world lock holds its joint on the place it had when it was locked,
    /// by bending the joint's chain. That place was read on the pose shown
    /// then: once a joint of the chain counts from the rest rotation
    /// (`released`), the lock goes, so that the chain is not bent back to
    /// it. Firestorm releases a pin the same way when the limb it would
    /// solve still holds captured rotations while "Also save BVH" is
    /// ticked (FSPoserAnimator::pullPinnedJointToPin,
    /// indra/newview/fsposeranimator.cpp, originally LGPL 2.1); T-pose
    /// already clears every lock.
    pub(super) fn forget_locks(&mut self, rig: &Rig, released: &[bool]) {
        self.locks.retain(|&bone, _| !Self::lock_chain(rig, bone).any(|b| released[b]));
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
        let released: Vec<bool> = (0..rig.len())
            .map(|bone| self.holds_captured(rig, bone) && self.release(rig, bone))
            .collect();
        self.forget_locks(rig, &released);
        let unlocked = self.keep_exported_locks(rig);
        released.contains(&true) || unlocked
    }
    /// Show `joints` as an export writes them, changed or not: a joint left
    /// as captured goes to its rest rotation. A move does it to the chain it
    /// is about to bend, before it bends it, so that the move starts from
    /// the exported pose. Port of FSPoserAnimator::saveDragStartPose
    /// (indra/newview/fsposeranimator.cpp, originally LGPL 2.1), which
    /// zeroes the base rotation of the moved joint, its parent and its
    /// grandparent before it saves the pose the drag starts from. True when
    /// a joint changed. A joint may be named twice (the chains of two
    /// joints moved together share their upper joints): it is released at
    /// its first mention and stays counted.
    pub(super) fn release_joints(&mut self, rig: &Rig, joints: &[usize]) -> bool {
        let mut released = vec![false; rig.len()];
        for &bone in joints {
            released[bone] |= self.release(rig, bone);
        }
        self.forget_locks(rig, &released);
        released.contains(&true)
    }
    pub fn matrices(&self, rig: &Rig, model: Mat4) -> Vec<Mat4> {
        if self.locks.is_empty() {
            return rig.world_with(&self.rotations, Vec3::ZERO, &self.positions, &self.scales);
        }
        let pose = self.resolved(rig, model);
        rig.world_with(&pose.rotations, Vec3::ZERO, &pose.positions, &self.scales)
    }
    /// Compose switched-off joints from the live animation before applying
    /// this pose, following FSPosingMotion::removeJointFromState
    /// (indra/newview/fsposingmotion.cpp, originally LGPL 2.1).
    pub fn matrices_with_animation(
        &self,
        rig: &Rig,
        model: Mat4,
        rotations: &[Quat],
        positions: &[Vec3],
        pelvis_offset: Vec3,
    ) -> Vec<Mat4> {
        // Live channels take priority over pins. A pinned child can drift below
        // an animated ancestor: solving again could pose that off ancestor or
        // detach the shaped parent offsets. See docs/POSER.md.
        let mut pose = self.resolved(rig, model);
        for bone in 0..rig.len() {
            if !self.enabled[bone] && bone < rotations.len() && bone < positions.len() {
                pose.rotations[bone] = rotations[bone];
                pose.positions[bone] = positions[bone];
            }
        }
        let pelvis_offset = if self.enabled[rig.pelvis] { Vec3::ZERO } else { pelvis_offset };
        rig.world_with(&pose.rotations, pelvis_offset, &pose.positions, &self.scales)
    }
}

/// Two rotations that differ, whichever sign their quaternions carry.
fn apart(a: Quat, b: Quat) -> bool {
    (a - b).length_squared().min((a + b).length_squared()) > 1e-10
}
/// The pose the values of Rotation and Position count from: every joint on
/// the rotation its changes are authored from (`Pose::origin`: the captured
/// one while the joint still follows the animation, the rest rotation once
/// its export is written in full), on the captured places and sizes. A value
/// is thus the change the export writes for that joint, and zero the pose
/// with nothing to export. Firestorm's sliders and fields show the same: the
/// joint's own rotation and offset, never the base the animation gave it
/// (FSPoserAnimator::getJointRotation and getJointPosition read
/// FSJointPose::getPublicRotation and getPublicPosition,
/// indra/newview/fsposeranimator.cpp and fsjointpose.h, originally LGPL
/// 2.1). Aurora had a "Total" reading of the whole angle and place, the
/// animation's included, which Firestorm never shows: it is gone for these
/// two transforms.
pub(super) fn reference(base: &Pose, pose: &Pose) -> Pose {
    let mut reference = base.clone();
    reference.rotations.clone_from(&pose.origin);
    reference
}

/// The places of `reference`, drawn as the avatar is: a joint switched off
/// stands where the animation puts it (`Pose::drawn`), for the values of the
/// joints under it to count their own change only.
pub(super) fn reference_drawn(base: &Pose, pose: &Pose, rig: &Rig, frame: &Frame) -> Vec<Mat4> {
    let mut reference = reference(base, pose);
    if pose.enabled.contains(&false) {
        let drawn = pose.drawn(rig, frame);
        for bone in (0..rig.len()).filter(|b| !pose.enabled[*b]) {
            reference.rotations[bone] = drawn.rotations[bone];
            reference.positions[bone] = drawn.positions[bone];
        }
    }
    reference.matrices(rig, frame.model)
}

/// A joint place the poser keeps.
pub(super) fn position_valid(position: Vec3) -> bool {
    position.is_finite() && position.abs().max_element() <= 100.0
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

/// A drag in progress (a handle, a marker, a field): the pose it began on
/// (`start`) and the pose its last step left in the session (`shown`).
///
/// What a drag aims at was read on the pose it began on: the rotation its
/// handle turns, the place its pointer holds. So a drag only goes on while
/// the session still shows what it left there (`continues`): once another
/// pose took its place (an undo, a loaded file), the drag's next step would
/// carry what it read on the earlier pose onto that one.
///
/// With Also .bvh on, a turn is counted from `start` at every step
/// (`Editor::commit_poser_edit`): the joint first shows what an export
/// writes, and the turn is given to that. Firestorm does the same in the
/// order of its calls: FSJointPose::setPublicRotation zeroes the base
/// rotation, then keeps the turn, which FSManipRotateJoint::drag hands over
/// in the joint's own frame (indra/newview/fsjointpose.cpp,
/// fsmaniprotatejoint.cpp, originally LGPL 2.1).
///
/// A drag that changes from a move to a turn, or back (Ctrl held or let go
/// on a marker), begins again on the pose its last step left (`turn`): a
/// turn counted from the first pose would take the move away.
pub(super) struct Gesture {
    subject: Uuid,
    shown: Arc<Pose>,
    start: Arc<Pose>,
    turn: bool,
}
/// Whether `gesture` is the drag that left the session's pose.
fn current(gesture: &Gesture, subject: Uuid, session: &Session) -> bool {
    gesture.subject == subject && (Arc::ptr_eq(&gesture.shown, &session.pose) || *gesture.shown == *session.pose)
}
/// Whether the drag in progress may take another step: the session still
/// shows the pose its last step left.
pub(super) fn continues(gesture: &Option<Gesture>, subject: Uuid, session: &Session) -> bool {
    gesture.as_ref().is_some_and(|gesture| current(gesture, subject, session))
}
/// The pose the drag in progress began on, for its next step (`turn`: a
/// turn, else a move); the session's when no drag is in progress, or when
/// the drag changes from one to the other.
pub(super) fn drag_start(gesture: &Option<Gesture>, subject: Uuid, session: &Session, turn: bool) -> Arc<Pose> {
    match gesture {
        Some(gesture) if gesture.turn == turn && current(gesture, subject, session) => gesture.start.clone(),
        _ => session.pose.clone(),
    }
}
/// Store an edit of the session's pose. `drag` says that it is a step of a
/// drag, which the next step continues (`Gesture`), and whether that step
/// is a turn.
pub(super) fn store(gesture: &mut Option<Gesture>, subject: Uuid, session: &mut Session, rig: &Rig, mut edited: Pose, drag: Option<bool>) {
    edited.forget_locks_since(rig, &session.pose);
    let start = drag.map(|turn| drag_start(gesture, subject, session, turn));
    session.pose = Arc::new(edited);
    *gesture = drag.zip(start).map(|(turn, start)| Gesture {
        subject,
        shown: session.pose.clone(),
        start,
        turn,
    });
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
    /// Switch these joints on or off in one undo step; their pins go. The
    /// values they keep come back when they are switched on again
    /// (FSPosingMotion::removeJointFromState keeps the joint's state).
    pub fn set_joints_enabled(&mut self, joints: impl IntoIterator<Item = usize>, on: bool) {
        let joints: Vec<usize> = joints.into_iter().filter(|b| *b < self.pose.enabled.len()).collect();
        if joints.is_empty() {
            return;
        }
        self.checkpoint();
        let pose = Arc::make_mut(&mut self.pose);
        for bone in joints {
            pose.enabled[bone] = on;
            pose.locks.remove(&bone);
        }
    }
    /// One step back, or forward again. False when there was none.
    pub fn history(&mut self, redo: bool) -> bool {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(pose) = from.pop() else { return false };
        to.push(std::mem::replace(&mut self.pose, pose));
        true
    }
    pub fn edited(&self, bone: usize) -> bool {
        self.pose.enabled[bone] != self.base.enabled[bone]
            || self.pose.rotations[bone].dot(self.base.rotations[bone]).abs() < 0.9999999
            || self.pose.positions[bone].distance_squared(self.base.positions[bone]) > 1e-10
            || self.pose.scales[bone].distance_squared(self.base.scales[bone]) > 1e-10
    }
    /// The joints a load leaves as the user posed them: in a selective one,
    /// those edited and still posed.
    pub fn held_by(&self, selective: bool) -> Vec<bool> {
        (0..self.pose.enabled.len())
            .map(|b| selective && self.pose.enabled[b] && self.edited(b))
            .collect()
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
            enabled: self.pose.enabled.clone(),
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
