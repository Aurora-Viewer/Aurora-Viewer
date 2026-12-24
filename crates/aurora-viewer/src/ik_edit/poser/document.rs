// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llappearance/llavatarappearance.cpp, llappearance/llavatarappearance.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/fsfloaterposer.cpp, newview/fsfloaterposer.h,
//   newview/fsjointpose.h, newview/fsposeranimator.cpp,
//   newview/fsposeranimator.h
//     Copyright (c) 2024 Angeldark Raymaker @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Named local pose format. No subject identity, names, region or world coordinates.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LoadMode {
    #[default]
    All,
    Rotations,
    Selective,
    SelectiveRotations,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Joint {
    pub name: String,
    rotation: [f32; 4],
    translation: [f32; 3],
    scale: [f32; 3],
    locked: bool,
    /// `rotation` is a change to apply on the destination's own origin, like
    /// the Legacy Viewer's diff. Both false and absent remain absolute
    /// for older readers. An explicit false also keeps a neutral key for
    /// a deliberate T-pose; absence keeps older files sparse on upload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    change: Option<bool>,
    /// Absent in existing pose files; all joints used to be enabled. A joint
    /// without it loads posed, so a load with "All" switches it on with the
    /// file's values (Firestorm leaves a joint as it was when its file has no
    /// `enabled`; showing what the file holds is deliberate).
    #[serde(default = "enabled_by_default", skip_serializing_if = "is_enabled")]
    enabled: bool,
}
fn enabled_by_default() -> bool {
    true
}
fn is_enabled(enabled: &bool) -> bool {
    *enabled
}
impl Joint {
    pub fn new(name: String, rotation: Quat, translation: Vec3, scale: Vec3, locked: bool, change: bool) -> Self {
        Self {
            name,
            rotation: rotation.to_array(),
            translation: translation.to_array(),
            scale: scale.to_array(),
            locked,
            change: change.then_some(true),
            enabled: true,
        }
    }
    /// The joint left out of the posing, or in it: a Firestorm file's `enabled`.
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
}
#[cfg(test)]
impl Joint {
    pub fn rotation(&self) -> Quat {
        Quat::from_array(self.rotation)
    }
    pub fn translation(&self) -> Vec3 {
        Vec3::from_array(self.translation)
    }
    pub fn locked(&self) -> bool {
        self.locked
    }
    pub fn change(&self) -> bool {
        self.change.unwrap_or(false)
    }
}
/// What a document's translations and scales are measured from. Aurora's
/// own: a translation added to and a scale multiplied by the destination's
/// starting pose. The Legacy Viewer's pose files (`legacy_pose`) add their
/// scale instead (FSJointState::getTargetScale, `mScale + mBaseScale`), and
/// before their version 4 give the joint's whole position and scale
/// (FSPoserAnimator::loadJointPosition and loadJointScale without
/// `loadPositionAsDelta`, indra/newview/fsposeranimator.cpp), the pelvis's
/// excepted: its whole position is measured from the Legacy Viewer's rest at
/// zero (LLAvatarAppearance::buildCharacter), so it is added like a change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Channels {
    #[default]
    Aurora,
    LegacyDelta,
    LegacyAbsolute,
}
impl Channels {
    fn is_aurora(&self) -> bool {
        *self == Self::Aurora
    }
    /// Whether a joint's translation and scale are within the poser's bounds.
    pub fn accept(self, translation: Vec3, scale: Vec3) -> bool {
        translation.is_finite()
            && translation.abs().max_element() <= 100.0
            && match self {
                // an added scale is zero where nothing changed
                Self::LegacyDelta => scale.is_finite() && scale.abs().max_element() <= 100.0,
                Self::Aurora | Self::LegacyAbsolute => data::scale_valid(scale),
            }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Document {
    version: u8,
    pub name: String,
    pub priority: i32,
    pub joints: Vec<Joint>,
    /// Absent in Aurora's own files.
    #[serde(default, skip_serializing_if = "Channels::is_aurora")]
    pub channels: Channels,
}
impl Document {
    pub fn new(name: String, priority: i32, joints: Vec<Joint>, channels: Channels) -> Self {
        Self {
            version: 1,
            name,
            priority,
            joints,
            channels,
        }
    }
    pub fn capture(rig: &Rig, session: &data::Session, name: String, priority: i32) -> Self {
        Self {
            version: 1,
            name,
            priority,
            joints: rig
                .canonical_names
                .iter()
                .enumerate()
                .map(|(bone, name)| {
                    // FSFloaterPoser::savePoseToXml: only what was authored
                    let origin = session.pose.origin[bone];
                    let rotation = session.pose.rotations[bone];
                    let complete = origin.dot(rig.local_rot[bone]).abs() > 0.9999999;
                    Joint {
                        name: name.clone(),
                        rotation: if session.pose.hold_rotation[bone] {
                            session.pose.authored_rotation(rig, bone)
                        } else if complete {
                            rotation
                        } else {
                            (origin.inverse() * rotation).normalize()
                        }
                        .to_array(),
                        translation: (session.pose.positions[bone] - session.base.positions[bone]).to_array(),
                        scale: (session.pose.scales[bone] / session.base.scales[bone]).to_array(),
                        locked: session.pose.locks.contains_key(&bone),
                        change: if session.pose.hold_rotation[bone] {
                            Some(false)
                        } else {
                            (!complete).then_some(true)
                        },
                        enabled: session.pose.enabled[bone],
                    }
                })
                .collect(),
            channels: Channels::Aurora,
        }
    }
    pub fn valid(&self, rig: &Rig) -> bool {
        let mut seen = HashSet::new();
        self.version == 1
            && !self.name.trim().is_empty()
            && self.name.len() <= 400
            && !self.name.chars().any(char::is_control)
            && (0..=6).contains(&self.priority)
            && !self.joints.is_empty()
            && self.joints.len() <= rig.len()
            && self.joints.iter().all(|j| {
                let q = Quat::from_array(j.rotation);
                rig.names.contains_key(&j.name)
                    && seen.insert(&j.name)
                    && q.is_finite()
                    && (0.99..=1.01).contains(&q.length_squared())
                    && self.channels.accept(Vec3::from_array(j.translation), Vec3::from_array(j.scale))
            })
    }
    pub fn apply(&self, rig: &Rig, session: &mut data::Session, mode: LoadMode, model: Mat4) -> bool {
        if !self.valid(rig) {
            return false;
        }
        let selective = matches!(mode, LoadMode::Selective | LoadMode::SelectiveRotations);
        let rotations_only = matches!(mode, LoadMode::Rotations | LoadMode::SelectiveRotations);
        let mut pose = (*session.pose).clone();
        let mut lock = Vec::new();
        let mut released = vec![false; rig.len()];
        let mut foreign = Vec::new();
        for joint in &self.joints {
            let Some(&bone) = rig.names.get(&joint.name) else { continue };
            if selective && session.edited(bone) && session.pose.enabled[bone] {
                continue;
            }
            let rotation = Quat::from_array(joint.rotation).normalize();
            if joint.change == Some(true) {
                pose.rotations[bone] = (pose.origin[bone] * rotation).normalize();
            } else {
                pose.rotations[bone] = rotation;
                released[bone] = !pose.exports_in_full(rig, bone);
                pose.origin[bone] = rig.local_rot[bone];
                pose.hold_rotation[bone] = joint.change == Some(false);
            }
            if !rotations_only {
                let (translation, scale) = (Vec3::from_array(joint.translation), Vec3::from_array(joint.scale));
                let base = (session.base.positions[bone], session.base.scales[bone]);
                let (position, scale) = match self.channels {
                    Channels::Aurora => (base.0 + translation, base.1 * scale),
                    Channels::LegacyDelta => (base.0 + translation, base.1 + scale),
                    Channels::LegacyAbsolute if bone == rig.pelvis => (base.0 + translation, scale),
                    Channels::LegacyAbsolute => (translation, scale),
                };
                // the bound the file met can be passed once added to this
                // body's place: a joint left out of the posing then keeps the
                // body's, rather than refusing the pose of the others
                pose.positions[bone] = if joint.enabled || data::position_valid(position) {
                    position
                } else {
                    base.0
                };
                // the offset of another body's bone, not a place of this one's
                if matches!(self.channels, Channels::LegacyAbsolute) && bone != rig.pelvis {
                    foreign.push(bone);
                }
                // a scale the poser cannot keep leaves the joint's own, not
                // the whole pose refused
                pose.scales[bone] = if data::scale_valid(scale) { scale } else { base.1 };
            }
            pose.locks.remove(&bone);
            // Firestorm's selective load re-enables each loaded joint.
            pose.enabled[bone] = if selective { true } else { joint.enabled };
            if !rotations_only {
                // (a foreign place is replaced by the body's own below)
                pose.unfitted[bone] = !pose.enabled[bone]
                    && rig.parent[bone].is_some()
                    && !foreign.contains(&bone)
                    && pose.positions[bone] != session.base.positions[bone];
            }
            // a joint left to the animation holds no place, as when it is
            // switched off in the window (`Session::set_joints_enabled`)
            if joint.locked && pose.enabled[bone] {
                lock.push(bone);
            }
        }
        if !pose.valid(rig) {
            return false;
        }
        // a joint kept in a selective load keeps its lock, unless the file
        // now drives its chain (`Pose::forget_locks`)
        pose.forget_locks(rig, &released);
        pose.retarget(rig, &session.base, &foreign);
        let world = pose.matrices(rig, model);
        for bone in lock {
            pose.locks.insert(bone, model * world[bone]);
        }
        session.checkpoint();
        session.pose = Arc::new(pose);
        true
    }
}
