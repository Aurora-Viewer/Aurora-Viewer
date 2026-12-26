// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llcharacter/llpose.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! The spine a sit bent, straightened once the avatar is off the seat
//! (#6796). A deliberate difference from the Second Life viewer, Firestorm
//! and Alchemy: LLJointStateBlender::blendJointStates
//! (indra/llcharacter/llpose.cpp) leaves a joint no motion drives where the
//! last one put it. Most stands do not key the Bento spine, so the bend of a
//! sit that does stays on the standing avatar until its skeleton is reset.
//!
//! Only `mSpine1` to `mSpine4` are touched, only when a motion turned them on
//! a seat, and only while another loaded motion plays: a stand that is still
//! downloading leaves the held pose alone, like every other joint.

use super::{Controller, Motion, Quat, Rig, cubic_step, nlerp};
use std::time::{Duration, Instant};
use uuid::Uuid;

const SPINE: [&str; 4] = ["mSpine1", "mSpine2", "mSpine3", "mSpine4"];
/// How long a joint takes back to its rest rotation, in seconds.
const EASE: f32 = 0.5;

/// What the last seat left on the spine.
#[derive(Default)]
pub(super) struct SeatSpine {
    /// The motions that turned the spine on the seat: they may still play or
    /// ease out for a while after it.
    motions: Vec<Uuid>,
    /// The joints they turned and, once one eases back, the rotation it held
    /// then and since when.
    joints: Vec<(usize, Option<(Quat, Instant)>)>,
}

impl SeatSpine {
    /// An ease under way resumes where a pause stopped it.
    pub(super) fn resume(&mut self, d: Duration) {
        for (_, start) in self.joints.iter_mut().filter_map(|(_, from)| from.as_mut()) {
            *start += d;
        }
    }
}

impl Motion {
    /// It gives this joint a rotation now.
    fn turns(&self, joint: usize) -> bool {
        let mut tracks = self.anim.anim.joints.iter().zip(&self.anim.joints);
        self.weight > 0.0 && tracks.any(|(track, j)| *j == Some(joint) && !track.rot_keys.is_empty())
    }
}

impl Controller {
    /// Before the blend: remember what a seat bends, then ease it back.
    pub(super) fn straighten_seat_spine(&mut self, rig: &Rig, now: Instant) {
        if self.sitting {
            for joint in SPINE.iter().filter_map(|name| rig.names.get(*name).copied()) {
                for m in self.motions.iter().filter(|m| m.turns(joint)) {
                    if !self.seat_spine.motions.contains(&m.id) {
                        self.seat_spine.motions.push(m.id);
                    }
                    if !self.seat_spine.joints.iter().any(|(j, _)| *j == joint) {
                        self.seat_spine.joints.push((joint, None));
                    }
                }
            }
            // back on a seat: an ease under way stops there
            for (_, from) in &mut self.seat_spine.joints {
                *from = None;
            }
            return;
        }
        if self.seat_spine.joints.is_empty() {
            return;
        }
        let (motions, rot) = (&self.motions, &mut self.rot);
        let seat = &self.seat_spine.motions;
        // (an expression another motion started poses the face alone)
        let another = motions
            .iter()
            .any(|m| m.stop.is_none() && !m.internal && m.weight > 0.0 && !seat.contains(&m.id));
        self.seat_spine.joints.retain_mut(|(joint, from)| {
            let (Some(shown), Some(&rest)) = (rot.get_mut(*joint), rig.local_rot.get(*joint)) else {
                return false;
            };
            let mut turning = motions.iter().filter(|m| m.turns(*joint)).peekable();
            if turning.peek().is_some() {
                *from = None;
                // a motion that was not on the seat takes the joint over
                return turning.all(|m| seat.contains(&m.id));
            }
            if from.is_none() && !another {
                return true;
            }
            let (held, start) = *from.get_or_insert((*shown, now));
            let t = now.saturating_duration_since(start).as_secs_f32() / EASE;
            *shown = nlerp(cubic_step(t), held, rest);
            t < 1.0
        });
        if self.seat_spine.joints.is_empty() {
            self.seat_spine.motions.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use aurora_assets::Animation;
    use aurora_assets::anim::RotKey;

    const SIT: Uuid = Uuid::from_u128(1);
    const STAND: Uuid = Uuid::from_u128(2);

    fn rig() -> Rig {
        let xml = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/character/avatar_skeleton.xml")).expect("skeleton");
        Rig::new(&Skeleton::parse(&xml).expect("parse"))
    }

    /// A loop that holds these joints turned by `angle`.
    fn pose(rig: &Rig, joints: &[&str], angle: f32) -> Arc<BoundAnim> {
        let joints = joints
            .iter()
            .map(|name| aurora_assets::JointMotion {
                joint_name: (*name).into(),
                priority: 3,
                rot_keys: vec![RotKey {
                    time: 0.0,
                    rotation: Quat::from_rotation_y(angle),
                }],
                pos_keys: Vec::new(),
            })
            .collect();
        let anim = Animation {
            base_priority: 3,
            duration: 1.0,
            emote_name: String::new(),
            loop_in: 0.0,
            loop_out: 1.0,
            looping: true,
            ends_after: None,
            ease_in: 0.0,
            ease_out: 0.0,
            hand_pose: 0,
            joints,
        };
        Arc::new(BoundAnim::bind(anim, rig))
    }

    struct Avatar {
        rig: Rig,
        c: Controller,
        epoch: Instant,
        /// The animations downloaded so far.
        loaded: Vec<(Uuid, Arc<BoundAnim>)>,
    }

    impl Avatar {
        /// On a seat whose sit bends `mSpine2` and `mShoulderLeft`.
        fn seated() -> Self {
            let rig = rig();
            let sit = pose(&rig, &["mSpine2", "mShoulderLeft"], 0.6);
            let mut avatar = Avatar {
                rig,
                c: Controller {
                    synchronized: true,
                    sitting: true,
                    ..Default::default()
                },
                epoch: Instant::now(),
                loaded: vec![(SIT, sit)],
            };
            avatar.frame(0.0, &[SIT]);
            avatar.frame(0.2, &[SIT]);
            assert!(avatar.bend("mSpine2") > 0.5, "the sit bends the spine");
            avatar
        }

        /// One frame at `t` seconds with these animations signalled.
        fn frame(&mut self, t: f32, playing: &[Uuid]) {
            let now = self.epoch + Duration::from_secs_f32(t);
            let list: Vec<_> = playing
                .iter()
                .map(|&id| PlayingAnimation {
                    id,
                    sequence: 1,
                    sequence_start: self.epoch,
                    continuous_start: self.epoch,
                })
                .collect();
            let loaded = &self.loaded;
            self.c.sync(&list, now, |id| {
                loaded.iter().find(|(known, _)| known == id).map(|(_, anim)| anim.clone())
            });
            let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
            self.c.evaluate(&self.rig, now, None, &mut palette);
        }

        /// How far a joint is from its rest rotation.
        fn bend(&self, joint: &str) -> f32 {
            let j = self.rig.names[joint];
            self.c.rot[j].angle_between(self.rig.local_rot[j])
        }
    }

    #[test]
    fn the_spine_straightens_only_once_the_stand_has_loaded() {
        let mut avatar = Avatar::seated();
        avatar.c.sitting = false;
        // the stand is signalled, its asset still downloading
        for t in [0.3, 0.6, 1.0, 5.0] {
            avatar.frame(t, &[STAND]);
            assert!(avatar.bend("mSpine2") > 0.5, "held while nothing plays, at {t} s");
        }
        let stand = pose(&avatar.rig, &["mHipLeft"], 0.1);
        avatar.loaded.push((STAND, stand));
        avatar.frame(5.1, &[STAND]);
        avatar.frame(5.35, &[STAND]);
        let half = avatar.bend("mSpine2");
        assert!(half > 0.1 && half < 0.5, "on its way back: {half}");
        avatar.frame(6.0, &[STAND]);
        assert!(avatar.bend("mSpine2") < 1e-3, "straight: {}", avatar.bend("mSpine2"));
        assert!(avatar.bend("mShoulderLeft") > 0.5, "every other joint stays held");
        assert!(avatar.c.seat_spine.joints.is_empty() && avatar.c.seat_spine.motions.is_empty());
    }

    #[test]
    fn a_bend_that_no_seat_gave_stays_held() {
        let mut avatar = Avatar::seated();
        avatar.c = Controller {
            synchronized: true,
            ..Default::default()
        };
        let stand = pose(&avatar.rig, &["mHipLeft"], 0.1);
        avatar.loaded.push((STAND, stand));
        // the same pose standing (an AO stand), then the next stand
        avatar.frame(0.0, &[SIT]);
        avatar.frame(0.2, &[SIT]);
        for t in [0.3, 1.0, 3.0] {
            avatar.frame(t, &[STAND]);
        }
        assert!(avatar.bend("mSpine2") > 0.5, "held, as in the reference viewers");
    }

    #[test]
    fn a_stand_that_turns_the_spine_takes_it_over_for_good() {
        let mut avatar = Avatar::seated();
        avatar.c.sitting = false;
        let (leaning, plain) = (Uuid::from_u128(3), STAND);
        let lean = pose(&avatar.rig, &["mSpine2"], 0.3);
        let stand = pose(&avatar.rig, &["mHipLeft"], 0.1);
        avatar.loaded.extend([(leaning, lean), (plain, stand)]);
        avatar.frame(0.3, &[leaning]);
        avatar.frame(0.6, &[leaning]);
        for t in [0.7, 1.5, 3.0] {
            avatar.frame(t, &[plain]);
        }
        assert!(
            (avatar.bend("mSpine2") - 0.3).abs() < 1e-2,
            "its lean stays: {}",
            avatar.bend("mSpine2")
        );
    }

    #[test]
    fn the_sit_that_outlasts_the_seat_keeps_its_pose() {
        let mut avatar = Avatar::seated();
        avatar.c.sitting = false;
        let stand = pose(&avatar.rig, &["mHipLeft"], 0.1);
        avatar.loaded.push((STAND, stand));
        // off the seat, its sit not stopped by the simulator yet
        avatar.frame(0.3, &[SIT, STAND]);
        avatar.frame(1.5, &[SIT, STAND]);
        assert!(avatar.bend("mSpine2") > 0.5, "still played");
        avatar.frame(1.6, &[STAND]);
        avatar.frame(1.7, &[STAND]);
        avatar.frame(2.5, &[STAND]);
        assert!(avatar.bend("mSpine2") < 1e-3, "straight once it stopped");
    }
}
