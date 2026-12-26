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
//! sit that does stays on the standing avatar. Better for the user: no hunch
//! to remove with Reset skeleton after each slouched sit.
//!
//! Only `mSpine1` to `mSpine4` are touched, only when a motion of the seat
//! turned them, and only while another loaded motion poses the body: a stand
//! that is still downloading leaves the held pose alone, like every other
//! joint.

use super::{Controller, Motion, Quat, Rig, cubic_step, nlerp};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How long a joint takes back to its rest rotation, in seconds.
const EASE: f32 = 0.5;
/// A sit's animation can arrive this much ahead of the object update that
/// seats the avatar; one that started earlier is not the seat's.
const AHEAD: Duration = Duration::from_secs(1);

/// What the last seat left on the spine.
#[derive(Default)]
pub(super) struct SeatSpine {
    /// The last frame off a seat, on the signals' clock; None for an avatar
    /// first seen on one.
    off_seat: Option<Instant>,
    /// The seat's motions that turn the spine, while they last: they may
    /// still play or ease out for a while after it. By asset and signal: a
    /// stand can play the same asset later.
    motions: Vec<(Uuid, Instant)>,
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
        self.weight > 0.0 && self.anim.signature.iter().any(|&(j, [_, rotation])| j == joint && rotation != 0)
    }

    fn instance(&self) -> (Uuid, Instant) {
        (self.id, self.signal.continuous_start)
    }
}

impl Controller {
    /// Before the blend: remember what a seat bends, then ease it back.
    /// `now`: the animation clock; `real_now`: that of the signals.
    pub(super) fn straighten_seat_spine(&mut self, rig: &Rig, now: Instant, real_now: Instant) {
        let (motions, seat) = (&self.motions, &mut self.seat_spine);
        seat.motions.retain(|known| motions.iter().any(|m| m.instance() == *known));
        if self.sitting {
            for joint in rig.pose_joints.spine.into_iter().flatten() {
                for m in motions.iter().filter(|m| m.turns(joint)) {
                    if !seat.motions.contains(&m.instance()) {
                        // a stand from before the seat, on its way out or not
                        let before = seat.off_seat.is_some_and(|off| m.signal.continuous_start + AHEAD < off);
                        if m.stop.is_some() || before {
                            continue;
                        }
                        seat.motions.push(m.instance());
                    }
                    if !seat.joints.iter().any(|(j, _)| *j == joint) {
                        seat.joints.push((joint, None));
                    }
                }
            }
            // back on a seat: an ease under way stops there
            for (_, from) in &mut seat.joints {
                *from = None;
            }
            return;
        }
        seat.off_seat = Some(real_now);
        if seat.joints.is_empty() {
            return;
        }
        let rot = &mut self.rot;
        let of_seat = |m: &Motion| seat.motions.contains(&m.instance());
        // The next stand has loaded. The loop of a mesh head, of a hand or of
        // a tail is no stand.
        let [left, right] = rig.pose_joints.legs;
        let body = [rig.pose_joints.pelvis, left[0], right[0]];
        let another = motions
            .iter()
            .any(|m| m.stop.is_none() && !of_seat(m) && body.into_iter().flatten().any(|j| m.turns(j)));
        seat.joints.retain_mut(|(joint, from)| {
            let (Some(shown), Some(&rest)) = (rot.get_mut(*joint), rig.local_rot.get(*joint)) else {
                return false;
            };
            let mut turning = motions.iter().filter(|m| m.turns(*joint)).peekable();
            if turning.peek().is_some() {
                *from = None;
                // a motion that was not on the seat takes the joint over
                return turning.all(of_seat);
            }
            if from.is_none() && !another {
                return true;
            }
            let (held, start) = *from.get_or_insert((*shown, now));
            let t = now.saturating_duration_since(start).as_secs_f32() / EASE;
            *shown = nlerp(cubic_step(t), held, rest);
            t < 1.0
        });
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
    const LEAN: Uuid = Uuid::from_u128(3);
    const FACE: Uuid = Uuid::from_u128(4);
    const HAND: Uuid = Uuid::from_u128(5);

    fn rig() -> Rig {
        let xml = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/character/avatar_skeleton.xml")).expect("skeleton");
        Rig::new(&Skeleton::parse(&xml).expect("parse"))
    }

    /// A loop that holds these joints turned by `angle`.
    fn pose(rig: &Rig, joints: &[&str], angle: f32) -> Arc<BoundAnim> {
        fading(rig, joints, angle, 0.0)
    }

    /// The same, easing out over `ease_out` seconds once stopped.
    fn fading(rig: &Rig, joints: &[&str], angle: f32, ease_out: f32) -> Arc<BoundAnim> {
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
            ease_out,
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
        /// What the simulator signals, and since when.
        signals: Vec<(Uuid, Instant)>,
    }

    impl Avatar {
        /// Off any seat, its stand still to download.
        fn standing() -> Self {
            let rig = rig();
            let sit = pose(&rig, &["mSpine2", "mShoulderLeft"], 0.6);
            Avatar {
                rig,
                c: Controller {
                    synchronized: true,
                    ..Default::default()
                },
                epoch: Instant::now(),
                loaded: vec![(SIT, sit)],
                signals: Vec::new(),
            }
        }

        /// First seen on a seat whose sit bends `mSpine2` and
        /// `mShoulderLeft`.
        fn seated() -> Self {
            let mut avatar = Self::standing();
            avatar.c.sitting = true;
            avatar.frame(0.0, &[SIT]);
            avatar.frame(0.2, &[SIT]);
            assert!(avatar.bend("mSpine2") > 0.5, "the sit bends the spine");
            avatar
        }

        /// The download of an animation that turns these joints is over.
        fn load(&mut self, id: Uuid, joints: &[&str], angle: f32) {
            let anim = pose(&self.rig, joints, angle);
            self.loaded.push((id, anim));
        }

        fn at(&self, t: f32) -> Instant {
            self.epoch + Duration::from_secs_f32(t)
        }

        /// One frame at `t` seconds with these animations signalled.
        fn frame(&mut self, t: f32, playing: &[Uuid]) {
            let now = self.at(t);
            self.signals.retain(|(id, _)| playing.contains(id));
            for &id in playing {
                if !self.signals.iter().any(|(known, _)| *known == id) {
                    self.signals.push((id, now));
                }
            }
            let list: Vec<_> = self
                .signals
                .iter()
                .map(|&(id, start)| PlayingAnimation {
                    id,
                    sequence: 1,
                    sequence_start: start,
                    continuous_start: start,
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
        // the stand is signalled, its asset still downloading, while the
        // loops of a mesh head and of a hand HUD play
        let playing = [STAND, FACE, HAND];
        avatar.load(FACE, &["mFaceJaw"], 0.2);
        avatar.load(HAND, &["mHandThumb1Left"], 0.2);
        for t in [0.3, 0.6, 1.0, 5.0] {
            avatar.frame(t, &playing);
            assert!(avatar.bend("mSpine2") > 0.5, "held while no stand plays, at {t} s");
        }
        avatar.load(STAND, &["mHipLeft"], 0.1);
        avatar.frame(5.1, &playing);
        avatar.frame(5.35, &playing);
        let half = avatar.bend("mSpine2");
        assert!(half > 0.1 && half < 0.5, "on its way back: {half}");
        avatar.frame(6.0, &playing);
        assert!(avatar.bend("mSpine2") < 1e-3, "straight: {}", avatar.bend("mSpine2"));
        assert!(avatar.bend("mShoulderLeft") > 0.5, "every other joint stays held");
        assert!(avatar.c.seat_spine.joints.is_empty());
    }

    #[test]
    fn a_bend_that_no_seat_gave_stays_held() {
        let mut avatar = Avatar::standing();
        avatar.load(STAND, &["mHipLeft"], 0.1);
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
        avatar.load(LEAN, &["mSpine2"], 0.3);
        avatar.load(STAND, &["mHipLeft"], 0.1);
        avatar.frame(0.3, &[LEAN]);
        avatar.frame(0.6, &[LEAN]);
        for t in [0.7, 1.5, 3.0] {
            avatar.frame(t, &[STAND]);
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
        avatar.load(STAND, &["mHipLeft"], 0.1);
        // off the seat, its sit not stopped by the simulator yet
        avatar.frame(0.3, &[SIT, STAND]);
        avatar.frame(1.5, &[SIT, STAND]);
        assert!(avatar.bend("mSpine2") > 0.5, "still played");
        avatar.frame(1.6, &[STAND]);
        avatar.frame(1.7, &[STAND]);
        avatar.frame(2.5, &[STAND]);
        assert!(avatar.bend("mSpine2") < 1e-3, "straight once it stopped");
    }

    #[test]
    fn a_leaning_stand_that_ends_on_the_seat_keeps_its_bend() {
        // an AO usually plays another stand after the seat, at times the same
        for same_stand_first in [false, true] {
            let mut avatar = Avatar::standing();
            let lean = fading(&avatar.rig, &["mSpine2"], 0.3, 0.5);
            avatar.loaded.push((LEAN, lean));
            avatar.load(STAND, &["mHipLeft"], 0.1);
            let chair = Uuid::from_u128(6);
            avatar.load(chair, &["mHipLeft"], 1.0);
            for t in [0.0, 5.0, 10.0] {
                avatar.frame(t, &[LEAN]);
            }
            // the sit leaves the spine alone; the stand eases out on the
            // seat, its stop a little late
            avatar.c.sitting = true;
            avatar.frame(10.1, &[LEAN, chair]);
            for t in [10.2, 10.4, 12.0] {
                avatar.frame(t, &[chair]);
            }
            avatar.c.sitting = false;
            if same_stand_first {
                for t in [12.1, 30.0, 47.0] {
                    avatar.frame(t, &[LEAN]);
                }
            }
            // a stand that leaves the spine alone
            for t in [47.1, 48.0, 50.0] {
                avatar.frame(t, &[STAND]);
            }
            let bend = avatar.bend("mSpine2");
            assert!((bend - 0.3).abs() < 1e-2, "held, same stand first {same_stand_first}: {bend}");
        }
    }

    #[test]
    fn a_sit_that_starts_just_before_the_seat_is_its_own() {
        let mut avatar = Avatar::standing();
        avatar.load(STAND, &["mHipLeft"], 0.1);
        avatar.frame(0.0, &[STAND]);
        avatar.frame(10.0, &[STAND]);
        // its animation arrives ahead of the object update that seats it
        avatar.frame(10.1, &[SIT]);
        avatar.frame(10.4, &[SIT]);
        avatar.c.sitting = true;
        avatar.frame(10.5, &[SIT]);
        avatar.frame(20.0, &[SIT]);
        assert!(avatar.bend("mSpine2") > 0.5);
        avatar.c.sitting = false;
        for t in [20.1, 20.2, 21.0] {
            avatar.frame(t, &[STAND]);
        }
        assert!(avatar.bend("mSpine2") < 1e-3, "straight: {}", avatar.bend("mSpine2"));
    }

    #[test]
    fn an_ease_stops_with_a_pause_and_on_the_next_seat() {
        let mut avatar = Avatar::seated();
        avatar.load(STAND, &["mHipLeft"], 0.1);
        avatar.c.sitting = false;
        avatar.frame(0.3, &[STAND]);
        avatar.frame(0.5, &[STAND]);
        let half = avatar.bend("mSpine2");
        assert!(half > 0.1 && half < 0.55, "on its way back: {half}");
        avatar.c.set_paused(true, avatar.at(0.5));
        avatar.frame(9.0, &[STAND]);
        avatar.c.set_paused(false, avatar.at(9.5));
        avatar.frame(9.5, &[STAND]);
        let resumed = avatar.bend("mSpine2");
        assert!((resumed - half).abs() < 1e-2, "from where it was: {half}, {resumed}");
        // a seat that leaves the spine alone holds what is left of the bend
        avatar.c.sitting = true;
        for t in [9.6, 12.0] {
            avatar.frame(t, &[STAND]);
        }
        let seated = avatar.bend("mSpine2");
        assert!((seated - half).abs() < 1e-2, "held on the seat: {half}, {seated}");
        avatar.c.sitting = false;
        avatar.frame(12.1, &[STAND]);
        avatar.frame(12.7, &[STAND]);
        assert!(avatar.bend("mSpine2") < 1e-3, "then straight");
    }
}
