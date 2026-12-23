// Ported from MCD Next (MCDSLCore/src/appearance.cpp: editorPoseId, editorStandPose;
// MCDUnreal/Source/MCDNext/MCDAppearance.cpp: UpdateLocalPose),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under GPL-3.0-or-later.

//! The Shape Studio's pose: what our avatar does while its shape is edited.
//! AO (the default) leaves our avatar to its AO and the grid's animations,
//! without the customise animation's stiff pose. Standard is MCD Next's
//! living stand (arms down, a slow breath, a hair of
//! weight shift, the head drifting a little); A and T hold the arms at 45°
//! or level, with the same breath, to see the shoulders and the arms. The
//! eyes and the eyelids are left to the head: Firestorm's eye motion
//! (LLEyeMotion) turns the eyes only, a Bento head's lids follow its own
//! animations, so holding the lids or aiming the eyes here left mesh heads
//! looking half asleep.
//!
//! The pose is drawn on this viewer only, as MCD Next's: nothing is sent.
//! The Studio does not ask the simulator for the customise animation either
//! (`App::update_avatar_health`): the other residents keep seeing our AO.
//! A switch of pose, and the way back to our own animations when the Studio
//! closes, blend through the poses' ease in and out (0.5 s).

use aurora_assets::anim::RotKey;
use aurora_assets::{Animation, JointMotion};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

/// The Studio's pose buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pose {
    /// Our avatar as it is: its AO and whatever the grid plays (the
    /// default), without the customise animation.
    #[default]
    Ao,
    /// MCD Next's calm stand with a breath.
    Standard,
    /// Arms down at about 45°.
    A,
    /// Arms level, the skeleton's own rest pose.
    T,
}

impl Pose {
    pub const ALL: [Pose; 4] = [Pose::Ao, Pose::Standard, Pose::A, Pose::T];

    /// The local animation drawn for this pose, `None` for AO.
    pub fn local(self) -> Option<Local> {
        match self {
            Pose::Standard => Some(Local::Standard),
            Pose::A => Some(Local::A),
            Pose::T => Some(Local::T),
            Pose::Ao => None,
        }
    }
}

/// A pose drawn on this viewer only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Local {
    Standard,
    A,
    T,
}

impl Local {
    /// A made-up animation id of this viewer, one per pose and body
    /// (MCD Next's `editorPoseId`). Never sent to the grid.
    pub fn id(self, female: bool) -> uuid::Uuid {
        let pose: u128 = match self {
            Local::Standard => 1,
            Local::A => 2,
            Local::T => 3,
        };
        uuid::Uuid::from_u128(0x0cd0_e0a1_0000_4000_8000_0000_0000_0000 | (pose << 4) | u128::from(female))
    }

    pub fn animation(self, female: bool) -> Animation {
        match self {
            Local::Standard => stand(female),
            Local::A => arms_out(female, 45.0),
            Local::T => arms_out(female, 0.0),
        }
    }
}

/// The loop: 8 s, keyed every 0.25 s.
const LOOP: f32 = 8.0;
const STEP: f32 = 0.25;
/// Above the usual AO stand (priority 4, some 5): the AO stays under the
/// pose while one eases into the other, so neither switch jumps. The pose
/// holds the feet as authored (no foot placement from priority 5 on), as
/// it stands on the studio's flat podium.
const PRIORITY: i32 = 6;

/// A rotation about one axis of the joint's frame (Second Life: x forward,
/// y left, z up), in degrees (MCD Next's `axisRot`).
fn rot(axis: char, deg: f32) -> Quat {
    let axis = match axis {
        'x' => Vec3::X,
        'y' => Vec3::Y,
        _ => Vec3::Z,
    };
    Quat::from_axis_angle(axis, deg.to_radians())
}

/// The phases at time `t`: breath (two per loop), weight shift (one per
/// loop), the head's drift and its nod.
#[derive(Clone, Copy)]
struct Phase {
    breath: f32,
    sway: f32,
    look: f32,
    nod: f32,
}

fn phase(t: f32) -> Phase {
    Phase {
        breath: (2.0 * PI * t / 4.0).sin(),
        sway: (2.0 * PI * t / LOOP).sin(),
        look: (2.0 * PI * t / LOOP + 1.3).sin(),
        nod: (4.0 * PI * t / LOOP + 0.4).sin(),
    }
}

struct Builder {
    joints: Vec<JointMotion>,
}

impl Builder {
    fn track(&mut self, joint: &str, f: impl Fn(Phase) -> Quat) {
        let keys = (0..)
            .map(|k| k as f32 * STEP)
            .take_while(|t| *t <= LOOP + 1e-4)
            .map(|time| RotKey {
                time,
                rotation: f(phase(time)).normalize(),
            })
            .collect();
        self.joints.push(JointMotion {
            joint_name: joint.to_owned(),
            priority: PRIORITY,
            rot_keys: keys,
            pos_keys: Vec::new(),
        });
    }

    /// A joint held at rest, so nothing of the pose below shows through.
    fn rest(&mut self, joint: &str) {
        if !self.joints.iter().any(|j| j.joint_name == joint) {
            self.track(joint, |_| Quat::IDENTITY);
        }
    }

    /// The breath every pose shares: the chest lifts a little, the collars
    /// rise with it.
    fn breath(&mut self, female: bool) {
        self.track("mChest", |p| rot('x', if female { -1.0 } else { 0.0 }) * rot('y', -0.9 * p.breath));
        self.track("mCollarLeft", |p| rot('x', 0.9 * p.breath));
        self.track("mCollarRight", |p| rot('x', -0.9 * p.breath));
    }

    fn finish(mut self) -> Animation {
        for joint in BODY {
            self.rest(joint);
        }
        Animation {
            base_priority: PRIORITY,
            duration: LOOP,
            emote_name: String::new(),
            loop_in: 0.0,
            loop_out: LOOP,
            looping: true,
            ends_after: None,
            ease_in: 0.5,
            ease_out: 0.5,
            // relaxed hands
            hand_pose: 1,
            joints: self.joints,
        }
    }
}

/// The joints every pose holds, so the AO's pose never shows through one
/// the pose leaves out.
const BODY: [&str; 21] = [
    "mPelvis",
    "mTorso",
    "mChest",
    "mNeck",
    "mHead",
    "mCollarLeft",
    "mCollarRight",
    "mShoulderLeft",
    "mShoulderRight",
    "mElbowLeft",
    "mElbowRight",
    "mWristLeft",
    "mWristRight",
    "mHipLeft",
    "mHipRight",
    "mKneeLeft",
    "mKneeRight",
    "mAnkleLeft",
    "mAnkleRight",
    "mFootLeft",
    "mFootRight",
];

/// MCD Next's `editorStandPose`: a living stand, all tiny on top of a calm
/// base pose.
fn stand(female: bool) -> Animation {
    let mut b = Builder { joints: Vec::new() };
    // The rest pose holds the arms out to the sides (+y left, -y right):
    // about x they come down; about z the forearms come slightly forward.
    let (arm, elbow) = if female { (76.0, 14.0) } else { (73.0, 9.0) };
    let shoulder_z = if female { 6.0 } else { 3.0 };
    b.track("mShoulderLeft", |p| rot('x', -arm) * rot('z', -shoulder_z - 0.8 * p.sway));
    b.track("mShoulderRight", |p| rot('x', arm) * rot('z', shoulder_z - 0.8 * p.sway));
    b.track("mElbowLeft", |p| rot('z', -elbow - 0.6 * p.breath));
    b.track("mElbowRight", |p| rot('z', elbow + 0.6 * p.breath));
    let wrist = if female { 8.0 } else { 4.0 };
    b.track("mWristLeft", |_| rot('x', -wrist));
    b.track("mWristRight", |_| rot('x', wrist));
    b.breath(female);
    // the head: a slow drift to the sides and a hint of a nod
    b.track("mNeck", |p| rot('z', 0.8 * p.look));
    b.track("mHead", |p| {
        rot('x', if female { 2.0 } else { 0.0 }) * rot('z', 1.2 * p.look) * rot('y', 0.6 * p.nod)
    });
    if female {
        // weight on the right leg: the left knee softly bent, a little
        // forward and in, hips and shoulders gently counter-tilted
        b.track("mPelvis", |p| rot('x', 2.5 + 0.7 * p.sway));
        b.track("mTorso", |p| rot('x', -2.0 - 0.5 * p.sway));
        b.track("mHipLeft", |p| rot('y', -6.0 - 0.6 * p.sway) * rot('x', -3.0));
        b.track("mKneeLeft", |p| rot('y', 11.0 + 1.2 * p.sway));
        b.track("mAnkleLeft", |p| rot('y', -4.0 - 0.5 * p.sway));
        b.track("mHipRight", |p| rot('x', -1.5 - 0.6 * p.sway));
    } else {
        // feet a little apart, straight and calm; the weight moves a hair
        // from one leg to the other
        b.track("mPelvis", |p| rot('x', 0.6 * p.sway));
        b.track("mTorso", |p| rot('x', -0.4 * p.sway));
        b.track("mHipLeft", |p| rot('x', 2.0 - 0.5 * p.sway));
        b.track("mHipRight", |p| rot('x', -2.0 - 0.5 * p.sway));
        b.track("mKneeLeft", |p| rot('y', 2.0 + 0.8 * (-p.sway).max(0.0)));
        b.track("mKneeRight", |p| rot('y', 2.0 + 0.8 * p.sway.max(0.0)));
    }
    b.finish()
}

/// The A and T poses: straight legs, the arms `down` degrees below level,
/// palms down, the same breath and a still head.
fn arms_out(female: bool, down: f32) -> Animation {
    let mut b = Builder { joints: Vec::new() };
    b.track("mShoulderLeft", |_| rot('x', -down));
    b.track("mShoulderRight", |_| rot('x', down));
    b.breath(female);
    // legs a little apart, so the inner thighs show
    b.track("mHipLeft", |_| rot('x', 3.0));
    b.track("mHipRight", |_| rot('x', -3.0));
    b.track("mAnkleLeft", |_| rot('x', -3.0));
    b.track("mAnkleRight", |_| rot('x', 3.0));
    b.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The angle of a joint's world rotation between two evaluated poses.
    fn angle(a: &[[[f32; 4]; 4]], b: &[[[f32; 4]; 4]], joint: usize) -> f32 {
        let q = |m: &[[f32; 4]; 4]| glam::Mat4::from_cols_array_2d(m).to_scale_rotation_translation().1;
        q(&a[joint]).angle_between(q(&b[joint]))
    }

    /// A switch from one pose to another blends over about half a second,
    /// both ways, and so does the way back to the avatar's own animations
    /// when the Studio closes (nothing in the list: the pose eases out).
    #[test]
    fn switching_poses_blends_instead_of_cutting() {
        use crate::scene::anim::{BoundAnim, Controller};
        use crate::world::PlayingAnimation;
        use std::sync::Arc;
        use std::time::{Duration, Instant};
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let rig = &lib.rig;
        let shoulder = rig.names["mShoulderLeft"];
        let bound = |l: Local| Arc::new(BoundAnim::bind(l.animation(true), rig));
        let (a, t) = (bound(Local::A), bound(Local::T));
        let (ida, idt) = (Local::A.id(true), Local::T.id(true));
        let get = |id: &uuid::Uuid| {
            if *id == ida {
                Some(a.clone())
            } else if *id == idt {
                Some(t.clone())
            } else {
                None
            }
        };
        for synchronized in [false, true] {
            let mut c = Controller::default();
            c.set_synchronized(synchronized);
            let t0 = Instant::now();
            let mut out = vec![[[0.0f32; 4]; 4]; rig.len()];
            let mut eval = |c: &mut Controller, list: &[PlayingAnimation], at: Instant| {
                c.sync(list, at, get);
                c.evaluate(rig, at, None, &mut out);
                out.clone()
            };
            let in_a = [PlayingAnimation::from_signal(ida, 0, t0, None)];
            eval(&mut c, &in_a, t0);
            let pose_a = eval(&mut c, &in_a, t0 + Duration::from_secs(2));
            let t1 = t0 + Duration::from_secs(2);
            let in_t = [PlayingAnimation::from_signal(idt, 0, t1, None)];
            let early = eval(&mut c, &in_t, t1 + Duration::from_millis(1));
            let mid = eval(&mut c, &in_t, t1 + Duration::from_millis(250));
            let pose_t = eval(&mut c, &in_t, t1 + Duration::from_secs(2));
            let whole = angle(&pose_a, &pose_t, shoulder);
            assert!(whole > 0.3, "A and T differ ({whole})");
            assert!(angle(&pose_a, &early, shoulder) < whole * 0.2, "no cut at the switch");
            let part = angle(&pose_a, &mid, shoulder);
            assert!(
                part > whole * 0.1 && part < whole * 0.9,
                "half way after 0.25 s ({part} of {whole})"
            );
            // closing: the pose leaves the list and eases out to the rest
            let t2 = t1 + Duration::from_secs(2);
            let closing = eval(&mut c, &[], t2 + Duration::from_millis(200));
            let gone = eval(&mut c, &[], t2 + Duration::from_secs(2));
            let back = angle(&pose_t, &gone, shoulder);
            let part = angle(&pose_t, &closing, shoulder);
            assert!(part > 0.0 && part < back, "eases out ({part} of {back})");
        }
    }

    #[test]
    fn ids_differ_by_pose_and_body() {
        let mut ids: Vec<_> = [Local::Standard, Local::A, Local::T]
            .into_iter()
            .flat_map(|l| [l.id(true), l.id(false)])
            .collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 6);
    }

    #[test]
    fn only_ao_draws_nothing_of_its_own() {
        assert_eq!(Pose::default(), Pose::Ao);
        assert!(Pose::Ao.local().is_none());
        assert!(Pose::ALL.iter().filter(|p| **p != Pose::Ao).all(|p| p.local().is_some()));
    }

    #[test]
    fn every_pose_loops_and_holds_the_whole_body() {
        for local in [Local::Standard, Local::A, Local::T] {
            for female in [true, false] {
                let a = local.animation(female);
                assert!(a.looping);
                assert_eq!((a.loop_in, a.loop_out, a.duration), (0.0, LOOP, LOOP));
                for joint in BODY {
                    let track = a.joints.iter().find(|j| j.joint_name == joint).expect("joint held");
                    assert_eq!(track.rot_keys.len(), 33, "{joint}");
                    assert!(track.rot_keys.iter().all(|k| k.rotation.is_normalized()));
                }
            }
        }
    }

    #[test]
    fn the_loop_closes_without_a_jump() {
        for local in [Local::Standard, Local::A, Local::T] {
            for j in &local.animation(true).joints {
                let (first, last) = (j.rot_keys[0].rotation, j.rot_keys[j.rot_keys.len() - 1].rotation);
                assert!(first.angle_between(last) < 1e-3, "{}", j.joint_name);
            }
        }
    }

    #[test]
    fn the_t_pose_keeps_the_arms_level_and_the_a_pose_lowers_them() {
        let shoulder = |a: &Animation| {
            a.joints
                .iter()
                .find(|j| j.joint_name == "mShoulderLeft")
                .expect("shoulder")
                .rot_keys[0]
                .rotation
        };
        assert!(shoulder(&Local::T.animation(false)).angle_between(Quat::IDENTITY) < 1e-4);
        let down = shoulder(&Local::A.animation(false)).angle_between(Quat::IDENTITY).to_degrees();
        assert!((down - 45.0).abs() < 0.01);
    }

    #[test]
    fn the_breath_moves_the_chest_a_little() {
        let a = Local::Standard.animation(false);
        let chest = a.joints.iter().find(|j| j.joint_name == "mChest").expect("chest");
        let most = chest
            .rot_keys
            .iter()
            .map(|k| k.rotation.angle_between(Quat::IDENTITY).to_degrees())
            .fold(0.0, f32::max);
        assert!(most > 0.5 && most < 1.5, "{most}");
    }
}
