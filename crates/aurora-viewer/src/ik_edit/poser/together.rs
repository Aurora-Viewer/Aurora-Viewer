// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterposer.cpp, newview/fsfloaterposer.h,
//   newview/fsjointpose.h, newview/fsposeranimator.cpp
//     Copyright (c) 2024 Angeldark Raymaker @ Second Life
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/floater_fs_poser.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Several joints edited as one. Shift or Ctrl + click on a joint (its
//! marker, its shaft, its row or its finger cell) adds it to the selected
//! joint, or takes it out;
//! the joints added follow every change of the selected one: both eyes turn
//! together, both shoulders lift together, a few spine joints bend together.
//! This is not Mirror: the followers get the same change, not its reflection.
//!
//! Port of the multi-selection of FSFloaterPoser's joint lists
//! (`multi_select` in floater_fs_poser.xml, FSFloaterPoser::getUiSelectedPoserJoints)
//! and of setSelectedJointsRotation / setSelectedJointsPosition /
//! setSelectedJointsScale (indra/newview/fsfloaterposer.cpp, originally LGPL
//! 2.1), which apply a
//! change to every selected joint. The Legacy Viewer gives each joint the
//! same absolute value in its default mode; here each follower gets the
//! leader's change on top of its own pose, so joints that start apart keep
//! their difference (for two eyes at rest the result is the same).
use super::*;

impl Editor {
    /// The joints that follow the selected one, without the selected one.
    pub(super) fn followers(&self) -> Vec<usize> {
        self.poser.together.iter().copied().filter(|b| Some(*b) != self.selected).collect()
    }
    /// Whether `bone` is the selected joint or one of its followers.
    pub(super) fn in_selection(&self, bone: usize) -> bool {
        self.selected == Some(bone) || self.poser.together.contains(&bone)
    }
    /// A click on a joint: alone it selects that joint only; with Shift it
    /// adds the joint to the selection, or takes it out.
    pub(super) fn click_pose_bone(&mut self, bone: usize, rig: &Rig, frame: &Frame, add: bool) {
        if add && self.selected.is_some_and(|s| s != bone) {
            toggle(&mut self.poser.together, bone);
            return;
        }
        if add && self.selected == Some(bone) {
            // the selected joint taken out: the first follower leads
            if let Some(next) = self.followers().first().copied() {
                self.poser.together.retain(|b| *b != next);
                self.select_pose_bone(next, rig, frame);
            }
            return;
        }
        self.poser.together.clear();
        // an explicit click that selects another joint frames it (when the
        // option is on); a drag start (`grab_pose_bone`) never does
        if self.selected != Some(bone) {
            self.request_poser_framing(bone, crate::camera::PoserFraming::Joint);
        }
        self.select_pose_bone(bone, rig, frame);
    }
    /// A drag begun on a joint: on a joint of the selection it leads the
    /// others, elsewhere it selects that joint only.
    pub(super) fn grab_pose_bone(&mut self, bone: usize, rig: &Rig, frame: &Frame) {
        if self.selected == Some(bone) {
            return;
        }
        if self.poser.together.contains(&bone) {
            let lead = self.selected;
            self.poser.together.retain(|b| *b != bone);
            self.poser.together.extend(lead);
        } else {
            self.poser.together.clear();
        }
        self.select_pose_bone(bone, rig, frame);
    }
    pub(super) fn clear_together(&mut self) {
        self.poser.together.clear();
    }
}

pub(super) use crate::ik_edit::adds_to_selection;

/// Add `bone` to the followers, or take it out.
fn toggle(together: &mut Vec<usize>, bone: usize) {
    if let Some(i) = together.iter().position(|b| *b == bone) {
        together.remove(i);
    } else {
        together.push(bone);
    }
}

/// What the leader went through: the followers get the same kind of change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    Rotate,
    Move,
    Scale,
}

/// Give each follower the change `lead` went through from `before` to
/// `after`: a rotation turned by the same amount in the follower's own
/// frame, a move by the same offset in the avatar's frame, a scale by the
/// same ratio. A follower's world lock goes, as the leader's does.
pub(super) fn follow(
    rig: &Rig,
    before: &SubjectPose,
    after: &mut SubjectPose,
    lead: usize,
    followers: &[usize],
    change: Change,
    only: bool,
) {
    let followers: Vec<_> = followers.iter().copied().filter(|f| *f != lead && *f < rig.len()).collect();
    if followers.is_empty() {
        return;
    }
    match change {
        Change::Rotate => {
            let turn = (before.rotations[lead].inverse() * after.rotations[lead]).normalize();
            for &bone in &followers {
                after.rotations[bone] = (before.rotations[bone] * turn).normalize();
            }
        }
        Change::Scale => {
            let grow = after.scales[lead] / before.scales[lead];
            if !grow.is_finite() {
                return;
            }
            for &bone in &followers {
                after.scales[bone] = data::bounded_scale(before.scales[bone] * grow);
            }
        }
        Change::Move => {
            let was = rig.world_with(&before.rotations, Vec3::ZERO, &before.positions, &before.scales);
            let now = rig.world_with(&after.rotations, Vec3::ZERO, &after.positions, &after.scales);
            let offset = now[lead].w_axis.truncate() - was[lead].w_axis.truncate();
            if !offset.is_finite() {
                return;
            }
            // parents before their children: a target is a world place, and
            // a parent moved later would carry the child off it. `only` is the
            // Position tab's "Move this joint only": every selected joint moves
            // the same way (setSelectedJointsPosition), so the leader takes
            // its place in the same pass, back on the spot it was dragged to
            // after a follower above it carried it along, and before the
            // followers below it, which it carries in turn. The same for a
            // leader that bends nothing, as a joint of the face.
            let direct = only || kinematics::bent_by_move(rig, lead).is_empty();
            let mut order = followers.clone();
            if direct {
                order.push(lead);
            }
            order.sort_by_key(|b| depth(rig, *b));
            for &bone in &order {
                let target = if bone == lead {
                    now[lead].w_axis.truncate()
                } else {
                    was[bone].w_axis.truncate() + offset
                };
                after.move_joint(rig, bone, target, only);
            }
            // bending: one chain, and the dragged joint wins. It goes back on
            // its target after a follower above it carried it along; a
            // follower below it may then be carried off its own.
            if !direct && order.iter().any(|f| is_ancestor(rig, *f, lead)) {
                after.move_joint(rig, lead, now[lead].w_axis.truncate(), only);
            }
        }
    }
    for bone in followers {
        after.locks.remove(&bone);
    }
}

/// How many joints lie above `bone`.
fn depth(rig: &Rig, bone: usize) -> usize {
    std::iter::successors(rig.parent[bone], |b| rig.parent[*b]).count()
}

/// Whether `above` is a parent, grandparent… of `bone`.
fn is_ancestor(rig: &Rig, above: usize, bone: usize) -> bool {
    std::iter::successors(rig.parent[bone], |b| rig.parent[*b]).any(|b| b == above)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rest(rig: &Rig) -> SubjectPose {
        SubjectPose {
            rotations: rig.local_rot.clone(),
            positions: rig.local_pos.clone(),
            scales: rig.scale.clone(),
            locks: Default::default(),
            origin: rig.local_rot.clone(),
            hold_rotation: vec![false; rig.len()],
        }
    }

    #[test]
    fn both_eyes_turn_together_and_not_mirrored() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let rig = &lib.rig;
        let (left, right) = (rig.names["mEyeLeft"], rig.names["mEyeRight"]);
        let before = rest(rig);
        let mut after = before.clone();
        let look = Quat::from_rotation_z(0.4);
        after.rotations[left] = before.rotations[left] * look;
        follow(rig, &before, &mut after, left, &[right], Change::Rotate, false);
        let world = rig.world_with(&after.rotations, Vec3::ZERO, &after.positions, &after.scales);
        let (_, l, _) = world[left].to_scale_rotation_translation();
        let (_, r, _) = world[right].to_scale_rotation_translation();
        // the same gaze: both forward axes point the same way
        assert!((l * Vec3::X).dot(r * Vec3::X) > 0.9999);
        // and they did turn
        assert!(after.rotations[right].angle_between(before.rotations[right]) > 0.39);
    }

    #[test]
    fn followers_keep_their_own_offset_and_drop_their_lock() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let rig = &lib.rig;
        let (lead, other) = (rig.names["mShoulderLeft"], rig.names["mShoulderRight"]);
        let mut before = rest(rig);
        before.rotations[other] *= Quat::from_rotation_x(0.3);
        before.locks.insert(other, Mat4::IDENTITY);
        let mut after = before.clone();
        let turn = Quat::from_rotation_y(-0.5);
        after.rotations[lead] = before.rotations[lead] * turn;
        follow(rig, &before, &mut after, lead, &[other], Change::Rotate, false);
        assert!(after.rotations[other].abs_diff_eq(before.rotations[other] * turn, 1e-5));
        assert!(!after.locks.contains_key(&other));
    }

    #[test]
    fn scale_follows_by_ratio_and_nothing_else() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let rig = &lib.rig;
        let (lead, other) = (rig.names["mEyeLeft"], rig.names["mEyeRight"]);
        let before = rest(rig);
        let mut after = before.clone();
        after.scales[lead] = before.scales[lead] * 1.5;
        follow(rig, &before, &mut after, lead, &[other], Change::Scale, false);
        assert!(after.scales[other].abs_diff_eq(before.scales[other] * 1.5, 1e-5));
        assert_eq!(after.rotations[other], before.rotations[other]);
        assert_eq!(after.positions[other], before.positions[other]);
    }

    #[test]
    fn a_move_carries_the_same_offset() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let rig = &lib.rig;
        let (lead, other) = (rig.names["mWristLeft"], rig.names["mWristRight"]);
        let start = rest(rig);
        let was = rig.world_with(&start.rotations, Vec3::ZERO, &start.positions, &start.scales);
        let offset = Vec3::new(0.08, 0.0, 0.1);
        // a drag: one small step a frame, the follower after the leader
        let mut after = start.clone();
        for step in 1..=20 {
            let before = after.clone();
            let target = was[lead].w_axis.truncate() + offset * (step as f32 / 20.0);
            assert!(after.move_joint(rig, lead, target, false));
            follow(rig, &before, &mut after, lead, &[other], Change::Move, false);
        }
        let mut alone = start.clone();
        for step in 1..=20 {
            alone.move_joint(rig, lead, was[lead].w_axis.truncate() + offset * (step as f32 / 20.0), false);
        }
        let alone = rig.world_with(&alone.rotations, Vec3::ZERO, &alone.positions, &alone.scales);
        let now = rig.world_with(&after.rotations, Vec3::ZERO, &after.positions, &after.scales);
        // the follower does not pull the leader away
        assert!(now[lead].w_axis.distance(alone[lead].w_axis) < 0.002);
        let led = now[lead].w_axis.truncate() - was[lead].w_axis.truncate();
        let moved = now[other].w_axis.truncate() - was[other].w_axis.truncate();
        // the chain solver leaves both hands the same small sideways error
        // (mirrored, one hand on each side): forward and up match exactly
        assert!(
            led.distance(offset) < 0.03 && moved.distance(offset) < 0.03,
            "{led} / {moved} vs {offset}"
        );
        assert!(
            (moved.x - led.x).abs() < 0.005 && (moved.z - led.z).abs() < 0.005,
            "{moved} vs {led}"
        );
        assert!((moved.y + led.y).abs() < 0.005, "{moved} vs {led}");
    }

    /// Position tab, "Move this joint only", with a second shoulder selected:
    /// the follower moves by the same offset and its collar does not bend
    /// (`setSelectedJointsPosition`).
    #[test]
    fn move_this_joint_only_moves_a_follower_without_bending_its_collar() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let rig = &lib.rig;
        let (lead, other) = (rig.names["mShoulderLeft"], rig.names["mShoulderRight"]);
        let collar = rig.parent[other].unwrap();
        let start = rest(rig);
        let was = rig.world_with(&start.rotations, Vec3::ZERO, &start.positions, &start.scales);
        let offset = Vec3::new(0.04, 0.06, -0.03);
        let mut after = start.clone();
        assert!(after.move_joint(rig, lead, was[lead].w_axis.truncate() + offset, true));
        follow(rig, &start, &mut after, lead, &[other], Change::Move, true);
        assert_eq!(after.rotations[collar], start.rotations[collar], "the follower's collar bent");
        assert_eq!(after.rotations[other], start.rotations[other]);
        assert_eq!(after.rotations[lead], start.rotations[lead]);
        let now = rig.world_with(&after.rotations, Vec3::ZERO, &after.positions, &after.scales);
        let led = now[lead].w_axis.truncate() - was[lead].w_axis.truncate();
        let moved = now[other].w_axis.truncate() - was[other].w_axis.truncate();
        assert!(led.distance(offset) < 0.002, "leader {led} vs {offset}");
        assert!(moved.distance(led) < 0.002, "follower {moved} vs leader {led}");
    }

    /// The elbow dragged with its own shoulder selected: the elbow ends where
    /// it was dragged, not carried a second time by its parent, in both
    /// Position modes; with "Move this joint only" the shoulder moves by the
    /// drag's offset.
    #[test]
    fn a_follower_above_the_leader_does_not_carry_it_off_its_target() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let rig = &lib.rig;
        let (lead, above) = (rig.names["mElbowLeft"], rig.names["mShoulderLeft"]);
        assert!(is_ancestor(rig, above, lead) && !is_ancestor(rig, lead, above));
        let offset = Vec3::new(0.0, 0.03, 0.04);
        for only in [true, false] {
            let before = rest(rig);
            let was = rig.world_with(&before.rotations, Vec3::ZERO, &before.positions, &before.scales);
            let target = was[lead].w_axis.truncate() + offset;
            let mut after = before.clone();
            assert!(after.move_joint(rig, lead, target, only));
            let dragged = rig.world_with(&after.rotations, Vec3::ZERO, &after.positions, &after.scales)[lead]
                .w_axis
                .truncate();
            follow(rig, &before, &mut after, lead, &[above], Change::Move, only);
            let now = rig.world_with(&after.rotations, Vec3::ZERO, &after.positions, &after.scales);
            assert!(
                now[lead].w_axis.truncate().distance(dragged) < 1e-3,
                "only={only}: the elbow left its target"
            );
            let moved = now[above].w_axis.truncate() - was[above].w_axis.truncate();
            if only {
                assert!(moved.distance(offset) < 1e-3, "the shoulder moved {moved}, not {offset}");
            } else {
                // one chain: the elbow's bend wins over the shoulder's offset
                assert!(moved.length() > 1e-3, "the shoulder did not follow");
            }
        }
    }

    #[test]
    fn move_this_joint_only_moves_every_joint_of_a_chain_by_the_drag() {
        // shoulder, elbow and wrist selected, the elbow dragged: the shoulder
        // carries the elbow and the wrist, the elbow carries the wrist back
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let rig = &lib.rig;
        let (above, lead, below) = (rig.names["mShoulderLeft"], rig.names["mElbowLeft"], rig.names["mWristLeft"]);
        assert!(is_ancestor(rig, above, lead) && is_ancestor(rig, lead, below));
        let offset = Vec3::new(0.0, 0.03, 0.04);
        let before = rest(rig);
        let was = rig.world_with(&before.rotations, Vec3::ZERO, &before.positions, &before.scales);
        let mut after = before.clone();
        assert!(after.move_joint(rig, lead, was[lead].w_axis.truncate() + offset, true));
        follow(rig, &before, &mut after, lead, &[above, below], Change::Move, true);
        let now = rig.world_with(&after.rotations, Vec3::ZERO, &after.positions, &after.scales);
        for (bone, name) in [(above, "shoulder"), (lead, "elbow"), (below, "wrist")] {
            let moved = now[bone].w_axis.truncate() - was[bone].w_axis.truncate();
            assert!(moved.distance(offset) < 1e-3, "the {name} moved {moved}, not {offset}");
        }
    }

    #[test]
    fn face_joints_selected_together_all_move_by_the_drag() {
        // #7657: the lower teeth, the tongue and its tip, the tongue dragged;
        // none of them bends a chain, with "Move this joint only" off too
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let rig = &lib.rig;
        let [above, lead, below] = ["mFaceTeethLower", "mFaceTongueBase", "mFaceTongueTip"].map(|name| rig.names[name]);
        assert!(is_ancestor(rig, above, lead) && is_ancestor(rig, lead, below));
        let offset = Vec3::new(0.02, 0.0, 0.01);
        let before = rest(rig);
        let was = rig.world_with(&before.rotations, Vec3::ZERO, &before.positions, &before.scales);
        for only in [false, true] {
            let mut after = before.clone();
            assert!(after.move_joint(rig, lead, was[lead].w_axis.truncate() + offset, only));
            follow(rig, &before, &mut after, lead, &[above, below], Change::Move, only);
            let now = rig.world_with(&after.rotations, Vec3::ZERO, &after.positions, &after.scales);
            for (bone, name) in [(above, "teeth"), (lead, "tongue"), (below, "tip")] {
                let moved = now[bone].w_axis.truncate() - was[bone].w_axis.truncate();
                assert!(
                    moved.distance(offset) < 1e-4,
                    "the {name} moved {moved}, not {offset} (only = {only})"
                );
            }
        }
    }

    #[test]
    fn shift_or_ctrl_adds_a_joint_and_a_plain_click_does_not() {
        use egui::Modifiers;
        assert!(adds_to_selection(Modifiers::SHIFT));
        assert!(adds_to_selection(Modifiers::CTRL));
        assert!(adds_to_selection(Modifiers::COMMAND));
        assert!(!adds_to_selection(Modifiers::NONE));
        assert!(!adds_to_selection(Modifiers::ALT));
    }

    #[test]
    fn shift_click_adds_and_removes_and_a_plain_click_resets() {
        let (world, mut editor) = super::super::tests::selected_fixture();
        let rig = &world.avatar_lib.rig;
        let frame = editor.editor_frame(&world).unwrap();
        let (head, left, right) = (rig.names["mHead"], rig.names["mEyeLeft"], rig.names["mEyeRight"]);
        editor.click_pose_bone(left, rig, &frame, false);
        editor.click_pose_bone(right, rig, &frame, true);
        assert_eq!(editor.selected, Some(left));
        assert_eq!(editor.followers(), vec![right]);
        assert!(editor.in_selection(right) && !editor.in_selection(head));
        // Shift on the leader: the follower leads alone
        editor.click_pose_bone(left, rig, &frame, true);
        assert_eq!(editor.selected, Some(right));
        assert!(editor.followers().is_empty());
        editor.click_pose_bone(left, rig, &frame, true);
        editor.click_pose_bone(left, rig, &frame, true);
        assert!(editor.followers().is_empty());
        editor.click_pose_bone(left, rig, &frame, true);
        editor.click_pose_bone(head, rig, &frame, false);
        assert_eq!(editor.selected, Some(head));
        assert!(editor.followers().is_empty());
    }
    #[test]
    fn a_tab_change_drops_the_followers_it_hides() {
        let (world, mut editor) = super::super::tests::selected_fixture();
        let rig = &world.avatar_lib.rig;
        let frame = editor.editor_frame(&world).unwrap();
        let (left, right, chest) = (rig.names["mEyeLeft"], rig.names["mEyeRight"], rig.names["mChest"]);
        editor.click_pose_bone(left, rig, &frame, false);
        editor.click_pose_bone(right, rig, &frame, true);
        editor.select_pose_group(0, rig, &frame);
        assert!(editor.followers().is_empty(), "a hidden eye must not follow the body");
        // a follower the new tab shows stays, and leads when the lead is hidden
        editor.click_pose_bone(left, rig, &frame, false);
        editor.click_pose_bone(chest, rig, &frame, true);
        editor.select_pose_group(0, rig, &frame);
        assert_eq!(editor.selected, Some(chest));
        assert!(editor.followers().is_empty());
    }

    #[test]
    fn the_side_selector_keeps_a_selected_pair() {
        let (world, mut editor) = super::super::tests::selected_fixture();
        let rig = &world.avatar_lib.rig;
        let frame = editor.editor_frame(&world).unwrap();
        let (left, right) = (rig.names["mEyeLeft"], rig.names["mEyeRight"]);
        editor.click_pose_bone(left, rig, &frame, false);
        editor.click_pose_bone(right, rig, &frame, true);
        editor.set_pose_side(Side::Right, rig, &frame);
        assert_eq!(editor.selected, Some(right));
        assert_eq!(editor.followers(), vec![left]);
    }

    #[test]
    fn a_mirrored_move_of_a_selected_pair_goes_where_it_is_dragged() {
        let (world, mut editor) = super::super::tests::selected_fixture();
        let rig = world.avatar_lib.rig.clone();
        let frame = editor.editor_frame(&world).unwrap();
        let (lead, other) = (rig.names["mWristLeft"], rig.names["mWristRight"]);
        editor.poser.transform = 1;
        editor.click_pose_bone(lead, &rig, &frame, false);
        editor.click_pose_bone(other, &rig, &frame, true);
        editor.set_pose_side(Side::Mirror, &rig, &frame);
        assert!(editor.symmetry);
        let start = editor.poser.sessions[&world.agent_id].pose.matrices(&rig, frame.model);
        // inwards for the left hand (the arms are stretched out at rest):
        // the right hand, moved the same way, goes outwards and stops at its
        // reach, so a leader mirrored from it would not go inwards either
        let offset = Vec3::new(0.06, -0.05, 0.08);
        for step in 1..=20 {
            editor.position = start[lead].w_axis.truncate() + offset * (step as f32 / 20.0);
            assert!(editor.commit_poser_manipulation(&rig, &frame, false));
        }
        let now = editor.poser.sessions[&world.agent_id].pose.matrices(&rig, frame.model);
        let led = now[lead].w_axis.truncate() - start[lead].w_axis.truncate();
        let moved = now[other].w_axis.truncate() - start[other].w_axis.truncate();
        // the leader follows the pointer, sideways included (not the
        // reflection of the follower's move), and the follower moves alike
        assert!(led.distance(offset) < 0.03, "{led} vs {offset}");
        assert!(led.y < -0.03, "{led}");
        assert!(
            (moved.x - offset.x).abs() < 0.03 && (moved.z - offset.z).abs() < 0.03,
            "{moved} vs {offset}"
        );
    }

    #[test]
    fn mirror_still_reflects_a_follower_that_is_not_paired() {
        let (world, mut editor) = super::super::tests::selected_fixture();
        let rig = world.avatar_lib.rig.clone();
        let frame = editor.editor_frame(&world).unwrap();
        let (lead, other) = (rig.names["mShoulderLeft"], rig.names["mHipLeft"]);
        let (lead_pair, other_pair) = (rig.names["mShoulderRight"], rig.names["mHipRight"]);
        editor.click_pose_bone(lead, &rig, &frame, false);
        editor.click_pose_bone(other, &rig, &frame, true);
        editor.set_pose_side(Side::Mirror, &rig, &frame);
        let base = editor.poser.sessions[&world.agent_id].pose.clone();
        editor.poser_transform(&rig, &frame, base.positions[lead], Quat::from_rotation_z(0.5), true);
        let pose = &editor.poser.sessions[&world.agent_id].pose;
        // the gizmo gives the same result as the sliders: every joint of the
        // selection, the follower included, is reflected onto its counterpart
        for (bone, pair) in [(lead, lead_pair), (other, other_pair)] {
            assert_ne!(pose.rotations[bone], base.rotations[bone], "{}", rig.canonical_names[bone]);
            assert!(
                pose.rotations[pair].abs_diff_eq(data::mirrored(&rig, pose.rotations[bone], bone, pair), 1e-5),
                "{} mirrors {}",
                rig.canonical_names[pair],
                rig.canonical_names[bone]
            );
        }
    }
}
