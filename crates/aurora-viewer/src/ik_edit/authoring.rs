// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llappearance/llpolyskeletaldistortion.cpp,
//   llappearance/llpolyskeletaldistortion.h, llmath/xform.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Manual posing writes local joint channels, not persistent world-space pins.
//! Explicit limb/target constraints remain a separate solver layer.
use super::*;
use std::collections::HashSet;

#[derive(Clone, Default)]
pub(super) struct State {
    owners: HashSet<usize>,
    edits: Vec<(usize, ik::JointEdit)>,
}
impl State {
    /// Carry each rotation edit from the old base to the new one, as a change
    /// on the joint's own base: the edit keeps what the user did, never what
    /// the old base held. Translations are already offsets from the base.
    fn rebase(&mut self, old: &ik::LocalPose, new: &ik::LocalPose) {
        for (_, edit) in &mut self.edits {
            let (Some(rotation), Some(from), Some(to)) = (edit.rotation, old.rotations.get(edit.bone), new.rotations.get(edit.bone)) else {
                continue;
            };
            edit.rotation = Some((*to * from.inverse() * rotation).normalize());
        }
    }
    pub fn owns(&self, bone: usize) -> bool {
        self.owners.contains(&bone)
    }
    pub fn remove(&mut self, owner: usize) {
        self.owners.remove(&owner);
        self.edits.retain(|(bone, _)| *bone != owner);
    }
    pub fn bones(&self, owner: usize) -> Vec<usize> {
        self.edits
            .iter()
            .filter(|(b, _)| *b == owner)
            .map(|(_, e)| e.bone)
            .chain(std::iter::once(owner))
            .collect()
    }
    pub fn baked(&mut self, bones: &[usize]) -> Vec<usize> {
        self.edits.retain(|(_, e)| !bones.contains(&e.bone));
        let complete: Vec<_> = self
            .owners
            .iter()
            .copied()
            .filter(|owner| bones.contains(owner) || !self.edits.iter().any(|(o, _)| o == owner))
            .collect();
        for owner in &complete {
            self.remove(*owner);
        }
        complete
    }
    pub fn request(&self, goals: &[Goal], disabled: &[usize]) -> Vec<ik::JointEdit> {
        self.edits
            .iter()
            .filter_map(|(owner, value)| {
                let goal = goals.iter().find(|g| g.bone == *owner && !disabled.contains(owner))?;
                Some(ik::JointEdit {
                    weight: goal.weight,
                    ..value.clone()
                })
            })
            .collect()
    }
    pub(super) fn record(&mut self, owner: usize, before: &ik::LocalPose, after: &ik::LocalPose) {
        self.owners.insert(owner);
        for bone in 0..before.rotations.len() {
            let rotation = (before.rotations[bone].dot(after.rotations[bone]).abs() < 0.9999999).then_some(after.rotations[bone]);
            let previous = self
                .edits
                .iter()
                .filter(|(_, e)| e.bone == bone)
                .filter_map(|(_, e)| e.translation)
                .sum::<Vec3>();
            let translation = (before.positions[bone].distance_squared(after.positions[bone]) > 1e-12)
                .then_some(previous + after.positions[bone] - before.positions[bone]);
            if rotation.is_none() && translation.is_none() {
                continue;
            }
            // Each channel has one owner; later edits replace only that channel.
            for (_, old) in self.edits.iter_mut().filter(|(_, e)| e.bone == bone) {
                if rotation.is_some() {
                    old.rotation = None;
                }
                if translation.is_some() {
                    old.translation = None;
                }
            }
            self.edits.retain(|(_, old)| old.rotation.is_some() || old.translation.is_some());
            self.edits.push((
                owner,
                ik::JointEdit {
                    bone,
                    rotation,
                    translation,
                    weight: 1.0,
                },
            ));
        }
    }
}

/// Inverse of Rig::world_with: parent scale affects offsets, never inherited
/// rotations or child scale (LLXformMatrix). The avatar model is removed first.
pub(super) fn local_pose(rig: &Rig, frame: &Frame) -> Option<(ik::LocalPose, Vec<Vec3>)> {
    let inverse = frame.model.inverse();
    let mut matrices: Vec<_> = frame
        .joints
        .iter()
        .map(|m| (inverse * *m).to_scale_rotation_translation())
        .collect();
    if matrices.len() != rig.len()
        || matrices
            .iter()
            .any(|(s, q, p)| !s.is_finite() || s.abs().min_element() < 1e-5 || !q.is_finite() || !p.is_finite())
    {
        return None;
    }
    // Shape sliders give some face and pectoral joints a negative scale on
    // one axis (LLPolySkeletalDistortion adds scale deltas without a floor).
    // A mirrored matrix does not tell which axis: glam puts the sign on X
    // and turns the rotation half a turn. Keep the reading whose local
    // rotation is nearest the rig's rest one, so that rotations set from a
    // preset, a file or the T-pose do not turn that joint over. Parents first.
    for &bone in &rig.order {
        let (scale, rotation, _) = matrices[bone];
        if scale.x >= 0.0 {
            continue;
        }
        let parent = rig.parent[bone].map_or(Quat::IDENTITY, |p| matrices[p].1);
        let rest = rig.local_rot[bone];
        let (flip, signs) = [
            (Quat::IDENTITY, Vec3::ONE),
            (Quat::from_rotation_z(std::f32::consts::PI), Vec3::new(-1.0, -1.0, 1.0)),
            (Quat::from_rotation_y(std::f32::consts::PI), Vec3::new(-1.0, 1.0, -1.0)),
            (Quat::from_rotation_x(std::f32::consts::PI), Vec3::new(1.0, -1.0, -1.0)),
        ]
        .into_iter()
        .max_by(|a, b| {
            let near = |flip: Quat| (parent.inverse() * rotation * flip).normalize().dot(rest).abs();
            near(a.0).total_cmp(&near(b.0))
        })
        .unwrap_or((Quat::IDENTITY, Vec3::ONE));
        matrices[bone].0 = scale * signs;
        matrices[bone].1 = (rotation * flip).normalize();
    }
    let mut pose = ik::LocalPose {
        rotations: vec![Quat::IDENTITY; rig.len()],
        positions: vec![Vec3::ZERO; rig.len()],
    };
    for bone in 0..rig.len() {
        let (parent_scale, parent_q, parent_p) =
            rig.parent[bone].map_or((rig.parent_scale[bone], Quat::IDENTITY, Vec3::ZERO), |parent| matrices[parent]);
        if parent_scale.abs().min_element() < 1e-5 {
            return None;
        }
        pose.rotations[bone] = (parent_q.inverse() * matrices[bone].1).normalize();
        pose.positions[bone] = (parent_q.inverse() * (matrices[bone].2 - parent_p)) / parent_scale;
    }
    Some((pose, matrices.iter().map(|m| m.0).collect()))
}

impl Editor {
    pub(super) fn pose_constrained(&self, bone: usize) -> bool {
        self.control == Control::Pole || self.limb_enabled(bone)
    }
    pub(super) fn commit_manipulation(&mut self, rig: &Rig, frame: &Frame, rotate: bool) {
        if self.poser.active {
            self.commit_poser_manipulation(rig, frame, rotate);
            return;
        }
        let Some(bone) = self.selected else { return };
        if self.pose_constrained(bone) || self.clip.waiting_source() {
            self.commit();
            return;
        }
        let mirror = self.symmetry.then(|| self.mirrors.counterpart(bone)).flatten();
        let pinned_mirror = mirror.filter(|other| self.pose_constrained(*other));
        let Some((mut pose, scale)) = local_pose(rig, frame) else { return };
        if self.disabled.contains(&bone) {
            self.authoring.remove(bone);
        }
        self.commit();
        let start = pose.clone();
        let bones = [Some(bone), mirror];
        let mut applied = Vec::new();
        for bone in bones.into_iter().flatten() {
            if Some(bone) == pinned_mirror {
                continue;
            }
            let Some(mut goal) = self.goals.iter().find(|g| g.bone == bone).cloned() else {
                continue;
            };
            if rotate && goal.mode == Mode::Ik {
                // FK rotation keeps the joint pivot and every ancestor fixed.
                goal.root = bone;
                goal.pole = None;
            }
            goal.weight = 1.0;
            let before = pose.clone();
            if ik::apply_goal(rig, &mut pose, Vec3::ZERO, &scale, &goal) {
                self.authoring.record(bone, &before, &pose);
                applied.push(goal);
            }
        }
        if self.clip.active {
            let followers = self.clip_followers();
            self.follow_clip_lead(rig, bone, mirror, &start, &mut pose, &scale, rotate);
            // A turned follower above the selected joint (an elbow picked
            // with its wrist) carries it: the joint is solved again under its
            // turned parent so that it holds the handle's rotation. Left
            // carried, the next drag frame read the joint off the handle and
            // turned it back, and the follower with it, so the hand shook.
            let above = |joint: usize| {
                let mut at = rig.parent[joint];
                while let Some(parent) = at {
                    if followers.contains(&parent) {
                        return true;
                    }
                    at = rig.parent[parent];
                }
                false
            };
            if rotate {
                for goal in applied.iter().filter(|goal| above(goal.bone)) {
                    let before = pose.clone();
                    if ik::apply_goal(rig, &mut pose, Vec3::ZERO, &scale, goal) {
                        self.authoring.record(goal.bone, &before, &pose);
                    }
                }
            }
        }
        self.refresh_clip_marks();
    }
    pub(super) fn sync_authored_selection(&mut self, frame: &Frame) {
        let Some(bone) = self.selected.filter(|bone| self.authoring.owns(*bone)) else {
            return;
        };
        if self.drag.is_some() || self.gizmo.dragging() || self.weight != 1.0 {
            return;
        }
        // In the animation editor the fields are read again only when the
        // joint, the playhead, the clip or its preview changes, or an edit
        // ends: read every frame, the shown pose's last digits made them
        // flicker while nothing was being done.
        if self.clip.active {
            // a few reads after a change: the shown pose may follow an edit
            // a frame late
            let key = self.clip.authored_sync_key(bone);
            let reads = match self.clip.authored_sync {
                Some((last, reads)) if last == key => reads,
                _ => 0,
            };
            if reads >= 3 {
                return;
            }
            self.clip.authored_sync = Some((key, reads + 1));
        }
        let local = frame.model.inverse() * frame.joints[bone];
        self.position = local.transform_point3(self.contact);
        let (z, y, x) = local.to_scale_rotation_translation().1.to_euler(EulerRot::ZYX);
        self.degrees = Vec3::new(x, y, z) * (180.0 / std::f32::consts::PI);
    }
    /// The edits and contacts follow the session's base when it changes (an
    /// animation layer added, removed, moved or scrubbed): they stay the
    /// user's change on whatever is under them, and a base taken away never
    /// leaves its pose behind in them (`clip::authored_frame` records that
    /// change only). Not inside the clip: there the base is the clip itself,
    /// and the edits saved on entering it come back with the base they had.
    pub(super) fn follow_edit_base(&mut self, world: &World) {
        if self.clip.active {
            return;
        }
        let Some(new) = world.ik_edit_base.clone() else { return };
        let Some(old) = self.edit_base.replace(new.clone()) else { return };
        let rig = &world.avatar_lib.rig;
        if std::sync::Arc::ptr_eq(&old, &new)
            || old.pose.rotations.len() != rig.len()
            || new.pose.rotations.len() != rig.len()
            || old.pose.positions.len() != rig.len()
            || new.pose.positions.len() != rig.len()
        {
            return;
        }
        self.authoring.rebase(&old.pose, &new.pose);
        let before = rig.world_with(&old.pose.rotations, Vec3::ZERO, &old.pose.positions, &rig.scale);
        let after = rig.world_with(&new.pose.rotations, Vec3::ZERO, &new.pose.positions, &rig.scale);
        for goal in self.goals.iter_mut() {
            let (Some(from), Some(to)) = (before.get(goal.bone), after.get(goal.bone)) else {
                continue;
            };
            let moved = *to * from.inverse();
            let (_, turn, _) = moved.to_scale_rotation_translation();
            goal.position = moved.transform_point3(goal.position);
            goal.rotation = goal.rotation.map(|q| (turn * q).normalize());
            goal.pole = goal.pole.map(|p| moved.transform_point3(p));
        }
        self.refresh = true;
    }
}

#[cfg(test)]
mod tests;
