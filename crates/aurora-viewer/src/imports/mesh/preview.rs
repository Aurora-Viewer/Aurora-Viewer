// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llmodelpreview.cpp, newview/llmodelpreview.h
//     Copyright (C) 2020, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLModelPreview::createPreviewAvatar (indra/newview/llmodelpreview.cpp,
//! LGPL 2.1): an independent avatar plays ANIM_AGENT_STAND. Only its joint
//! palette changes each frame; preview geometry stays on the GPU.

use super::Draft;
use crate::scene::anim::{AnimStreamer, Controller, Rig, SkeletonBase};
use glam::{Mat4, Quat, Vec3};
use std::time::Instant;

pub struct Player {
    controller: Controller,
    started: Instant,
    pub pose: Option<aurora_render::preview::Pose>,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            controller: Controller::default(),
            started: Instant::now(),
            pose: None,
        }
    }
}

impl Player {
    pub fn tick(&mut self, draft: &Draft, rig: &Rig, streamer: &mut AnimStreamer, now: Instant) -> bool {
        if !draft.preview_weights || draft.preview_physics || !draft.scene.models.iter().any(|model| model.skin.is_some()) {
            self.pose = None;
            return false;
        }
        let playing: Vec<_> = draft
            .preview_motion
            .iter()
            .map(|id| crate::world::PlayingAnimation::from_signal(*id, 0, self.started, None))
            .collect();
        self.controller.sync(&playing, now, |id| streamer.get(id));
        // a still pose keeps no joint where the move before it left it: its
        // own keys only turn the joints (and place the pelvis)
        if let [T_POSE | A_POSE] = draft.preview_motion[..] {
            let joints = self.controller.held_positions().0.len();
            self.controller.hold_positions((&vec![Some(Vec3::ZERO); joints], None));
        }
        let base = draft.show_overrides.then(|| imported_base(draft, rig));
        let mut pose = vec![Mat4::IDENTITY.to_cols_array_2d(); rig.len()];
        self.controller.evaluate(rig, now, base.as_ref(), &mut pose);
        finish_pose(rig, &mut pose, draft.options.pelvis, draft.preview_bend);
        self.pose = Some(pose.into());
        true
    }
}

/// The still poses of the Weights view's pose menu, made by this viewer and
/// kept in the animation store under these ids (no asset of the grid).
pub const T_POSE: uuid::Uuid = uuid::uuid!("a0e0a5e1-7f05-4e00-9a11-000000000001");
pub const A_POSE: uuid::Uuid = uuid::uuid!("a0e0a5e1-7f05-4e00-9a11-000000000002");
/// How far the A-pose lowers the arms from the T-pose, in degrees.
const A_POSE_ARMS: f32 = 45.0;

/// A still pose held over everything: every bone of the skeleton at rest
/// (the T-pose the skeleton is made in), the upper arms lowered by `arms`
/// degrees for the A-pose. The pelvis's place is held too: our copy takes
/// the one a stopped animation left on us (`Controller::hold_positions`),
/// and with nothing to set it the body would stay away from its place.
pub fn still_pose(rig: &Rig, arms: f32) -> aurora_assets::anim::Animation {
    use aurora_assets::anim::{Animation, JointMotion, PosKey, RotKey};
    let lowered = arms.to_radians();
    let mut names: Vec<&String> = rig.names.keys().filter(|name| name.starts_with('m')).collect();
    names.sort();
    let joints = names
        .into_iter()
        .map(|name| {
            // the left arm out along +Y, the right one along -Y: down is a
            // turn about the forward axis
            let rotation = match name.as_str() {
                "mShoulderLeft" => Quat::from_rotation_x(-lowered),
                "mShoulderRight" => Quat::from_rotation_x(lowered),
                _ => Quat::IDENTITY,
            };
            let place = (name == "mPelvis").then_some(PosKey {
                time: 0.0,
                position: Vec3::ZERO,
            });
            JointMotion {
                joint_name: name.clone(),
                priority: 4,
                rot_keys: vec![RotKey { time: 0.0, rotation }],
                pos_keys: place.into_iter().collect(),
            }
        })
        .collect();
    Animation {
        base_priority: 4,
        duration: 1.0,
        emote_name: String::new(),
        loop_in: 0.0,
        loop_out: 1.0,
        looping: true,
        ends_after: None,
        ease_in: 0.3,
        ease_out: 0.3,
        hand_pose: 1,
        joints,
    }
}

/// The still poses in the animation store, once.
pub fn keep_still_poses(streamer: &mut AnimStreamer, rig: &Rig) {
    for (id, arms) in [(T_POSE, 0.0), (A_POSE, A_POSE_ARMS)] {
        if streamer.peek(&id).is_none() {
            let bound = crate::scene::anim::BoundAnim::bind(still_pose(rig, arms), rig);
            streamer.insert(id, std::sync::Arc::new(bound));
        }
    }
}

pub(crate) fn imported_base(draft: &Draft, rig: &Rig) -> SkeletonBase {
    let mut base = SkeletonBase {
        local_pos: rig.local_pos.clone(),
        scale: rig.scale.clone(),
    };
    for skin in draft.scene.models.iter().filter_map(|model| model.skin.as_ref()) {
        for (name, bind) in skin.names.iter().zip(&skin.alternate_bind) {
            if let Some(&joint) = rig.names.get(name) {
                base.local_pos[joint] = bind.w_axis.truncate();
            }
        }
    }
    base
}

fn finish_pose(rig: &Rig, pose: &mut [[[f32; 4]; 4]], pelvis: f32, bend: f32) {
    let bend = bend.clamp(0.0, 90.0).to_radians();
    if bend > 0.0 {
        for (name, turn) in [
            ("mElbowLeft", Quat::from_rotation_z(-bend)),
            ("mElbowRight", Quat::from_rotation_z(bend)),
            ("mKneeLeft", Quat::from_rotation_y(bend)),
            ("mKneeRight", Quat::from_rotation_y(bend)),
        ] {
            let Some(&joint) = rig.names.get(name) else { continue };
            let frame = Mat4::from_cols_array_2d(&pose[joint]);
            let change = frame * Mat4::from_quat(turn) * frame.inverse();
            for (index, matrix) in pose.iter_mut().enumerate() {
                let mut ancestor = Some(index);
                while let Some(parent) = ancestor {
                    if parent == joint {
                        *matrix = (change * Mat4::from_cols_array_2d(matrix)).to_cols_array_2d();
                        break;
                    }
                    ancestor = rig.parent[parent];
                }
            }
        }
    }
    for matrix in pose {
        matrix[3][2] += pelvis;
    }
}

#[cfg(test)]
mod tests;
