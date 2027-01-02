// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterposer.cpp, newview/fsfloaterposer.h
//     Copyright (c) 2024 Angeldark Raymaker @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Several joints edited as one in the animation editor, like the pose
//! editor's (`poser/together.rs`): Shift or Ctrl + click on a joint (its
//! handle, its bone, its dot in the picker or its row in Tracks) adds it to
//! the selected joint, or takes it out. The joints added get the selected
//! one's change on top of their own pose (the same turn in their own frame,
//! the same offset for a move) and are keyed with it.
//!
//! Port of the multi-selection of FSFloaterPoser's joint lists
//! (FSFloaterPoser::getUiSelectedPoserJoints, setSelectedJointsRotation and
//! setSelectedJointsPosition, indra/newview/fsfloaterposer.cpp, originally
//! LGPL 2.1), which the pose editor already follows; the Legacy Viewer has
//! no animation editor.
use super::*;

impl Editor {
    /// The joints that follow the selected one in the animation editor,
    /// without the selected one.
    pub(in crate::ik_edit) fn clip_followers(&self) -> Vec<usize> {
        self.clip.together.iter().copied().filter(|b| Some(*b) != self.selected).collect()
    }
    /// Whether `bone` follows the selected joint in the animation editor.
    pub(in crate::ik_edit) fn clip_follows(&self, bone: usize) -> bool {
        self.clip.active && Some(bone) != self.selected && self.clip.together.contains(&bone)
    }
    /// A click on a joint in the animation editor: alone it selects that
    /// joint only; with Shift or Ctrl it adds the joint to the selection, or
    /// takes it out (the selected joint taken out: the first follower leads).
    pub(in crate::ik_edit) fn clip_click_bone(&mut self, bone: usize, rig: &Rig, frame: &Frame, add: bool) {
        match self.selected {
            Some(lead) if add && lead != bone => {
                if let Some(i) = self.clip.together.iter().position(|b| *b == bone) {
                    self.clip.together.remove(i);
                } else {
                    self.clip.together.push(bone);
                }
            }
            Some(_) if add => {
                if let Some(next) = self.clip_followers().first().copied() {
                    self.clip.together.retain(|b| *b != next);
                    self.select_joint(next, rig, frame);
                }
            }
            _ => {
                self.clip.together.clear();
                self.select(bone, rig, frame);
            }
        }
    }
    /// A drag begun on a joint: on a joint of the selection it leads the
    /// others, elsewhere it selects that joint only.
    pub(in crate::ik_edit) fn clip_grab_bone(&mut self, bone: usize, rig: &Rig, frame: &Frame) {
        if self.selected != Some(bone) {
            self.clip_lead_bone(bone, rig, frame);
        }
    }
    /// Select `bone` as the timeline does (its row, or one of its keys): a
    /// joint of the selection leads the others, any other joint is selected
    /// alone, so that joints picked earlier never follow a joint they were
    /// not picked with.
    pub(in crate::ik_edit) fn clip_lead_bone(&mut self, bone: usize, rig: &Rig, frame: &Frame) {
        self.select(bone, rig, frame);
    }
    /// The joints picked together once `bone` is selected (see
    /// `clip_lead_bone`); `select` applies it on every path.
    pub(in crate::ik_edit) fn clip_retarget_followers(&mut self, bone: usize) {
        if self.selected == Some(bone) {
            return;
        }
        if self.clip.together.contains(&bone) {
            let lead = self.selected;
            self.clip.together.retain(|b| *b != bone);
            self.clip.together.extend(lead);
        } else {
            self.clip.together.clear();
        }
    }
    /// Give the followers the change `lead` went through from `start` to
    /// `pose`, record it as their own edit and keep a goal for each, so that
    /// the clip shows and keys them like the selected joint. `skip`: the
    /// mirrored joint, which symmetry already moved.
    pub(in crate::ik_edit) fn follow_clip_lead(
        &mut self,
        rig: &Rig,
        lead: usize,
        skip: Option<usize>,
        start: &ik::LocalPose,
        pose: &mut ik::LocalPose,
        scale: &[Vec3],
        rotate: bool,
    ) {
        let followers: Vec<_> = self
            .clip_followers()
            .into_iter()
            .filter(|f| *f < rig.len() && Some(*f) != skip && !self.pose_constrained(*f))
            .collect();
        if followers.is_empty() || lead >= rig.len() {
            return;
        }
        let was = rig.world_with(&start.rotations, Vec3::ZERO, &start.positions, scale);
        let now = rig.world_with(&pose.rotations, Vec3::ZERO, &pose.positions, scale);
        let turn = (start.rotations[lead].inverse() * pose.rotations[lead]).normalize();
        let offset = now[lead].w_axis.truncate() - was[lead].w_axis.truncate();
        let direct = self.goals.iter().any(|g| g.bone == lead && g.mode == Mode::Direct);
        // a joint the selected one's own change already carried (its chain,
        // or a child for a move) keeps that and nothing more; read before any
        // follower moves, since a follower's own chain would otherwise carry
        // the next one (an elbow's solve swinging a wrist picked with it)
        let carried: Vec<bool> = followers
            .iter()
            .map(|&bone| {
                pose.rotations[bone].dot(start.rotations[bone]).abs() < 0.9999999
                    || (!rotate && now[bone].w_axis.truncate().distance_squared(was[bone].w_axis.truncate()) > 1e-12)
            })
            .collect();
        for (bone, carried) in followers.into_iter().zip(carried) {
            if carried {
                continue;
            }
            let before = pose.clone();
            let mode = if direct || rig.parent[bone].is_none() {
                Mode::Direct
            } else {
                Mode::Ik
            };
            if rotate {
                pose.rotations[bone] = (start.rotations[bone] * turn).normalize();
            } else {
                if !offset.is_finite() || offset.length_squared() < 1e-12 {
                    continue;
                }
                let goal = Goal {
                    weight: 1.0,
                    bone,
                    root: ik::default_root(rig, bone),
                    position: was[bone].w_axis.truncate() + offset,
                    rotation: None,
                    contact: Vec3::ZERO,
                    pole: None,
                    mode,
                };
                if !ik::apply_goal(rig, pose, Vec3::ZERO, scale, &goal) {
                    *pose = before;
                    continue;
                }
            }
            if self.disabled.contains(&bone) {
                self.authoring.remove(bone);
            }
            self.authoring.record(bone, &before, pose);
            let world = rig.world_with(&pose.rotations, Vec3::ZERO, &pose.positions, scale);
            let (_, rotation, position) = world[bone].to_scale_rotation_translation();
            let old = self.goals.iter().find(|g| g.bone == bone).cloned();
            let goal = Goal {
                weight: 1.0,
                bone,
                root: if rotate {
                    bone
                } else {
                    old.as_ref().map_or(ik::default_root(rig, bone), |g| g.root)
                },
                position,
                rotation: (rotate || old.as_ref().is_some_and(|g| g.rotation.is_some())).then_some(rotation),
                contact: Vec3::ZERO,
                pole: None,
                mode,
            };
            // the follower takes the leader's mode: its remembered FK choice
            // says the same, so that picked again after a key it shows the
            // mode its keyed pose was made in (#5358). Not with Location
            // keying: the leader's FK is forced there (`free_joint`), not
            // chosen, and the follower keeps its own choice.
            if rig.parent[bone].is_some() && !self.clip.frees_joints() {
                if mode == Mode::Direct {
                    self.chosen_fk.insert(bone);
                } else {
                    self.chosen_fk.remove(&bone);
                }
            }
            self.disabled.retain(|b| *b != bone);
            self.clip.mark(&goal);
            if let Some(old) = self.goals.iter_mut().find(|g| g.bone == bone) {
                *old = goal;
            } else {
                self.goals.push(goal);
            }
        }
    }
}
