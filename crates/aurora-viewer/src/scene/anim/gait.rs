// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llcharacter/llkeyframewalkmotion.cpp,
//   llcharacter/llkeyframewalkmotion.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Walk speed matching: a walk cycle plays faster or slower so that its
//! planted foot keeps pace with the ground, instead of sliding.
//!
//! Follows LLWalkAdjustMotion and LLKeyframeWalkMotion (Second Life viewer,
//! indra/llcharacter/llkeyframewalkmotion.cpp, originally LGPL 2.1): the
//! playback rate is the avatar's ground speed over the foot's, clamped,
//! eased towards (`SPEED_ADJUST_TIME_CONSTANT`), its change per second
//! limited (`SPEED_ADJUST_MAX_SEC`), and multiplied by the forward share of
//! the motion so that a backward walk plays backward. The Second Life viewer
//! measures the foot's drift every frame and only for its own walk, run and
//! crouch-walk (`AGENT_WALK_ANIMS`); an animation override's walk, which
//! arrives under its own UUID, plays at its authored pace and its feet slide.
//!
//! Aurora measures the foot's pace once per animation, when it loads
//! (`natural_speed`): the planted foot's backward speed over the loop at the
//! rest skeleton. Any looping animation that walks (both feet take turns on
//! the ground, upright) then follows the ground speed, an override's
//! included. That part is Aurora's own and has its option
//! (Preferences › Aurora › Animations).

use super::Rig;
use aurora_assets::anim::StoredAnimation;
use glam::{Quat, Vec3};
use std::time::{Duration, Instant};

/// LLKeyframeWalkMotion: below this ground speed (m/s), the walk eases back
/// to its authored pace (`MIN_WALK_SPEED`).
const MIN_WALK_SPEED: f32 = 0.1;
/// Highest ground speed used (`MAX_WALK_PLAYBACK_SPEED`, m/s).
const MAX_WALK_PLAYBACK_SPEED: f32 = 8.0;
/// The Second Life viewer's upper limit on its own walk's rate
/// (`ANIM_SPEED_MAX`).
pub(super) const BUILT_IN_RATE_MAX: f32 = 1.5;
/// Aurora's limit for an override's walk. Most are authored near a real
/// walking pace (about 1.4 m/s) and the simulator walks at about 3.2 m/s:
/// matching it fully would double the cadence, past which a walk reads as a
/// scurry. The rest of the gap still slides.
pub(super) const OVERRIDE_RATE_MAX: f32 = 2.0;
/// An override's walk plays backward when the avatar moves backward by
/// more than this share of its speed (sideways is 0, straight back 1).
const BACKWARD_SHARE: f32 = 0.5;
/// Rate change per second at most (`SPEED_ADJUST_MAX_SEC`).
const SPEED_ADJUST_MAX_SEC: f32 = 2.0;
/// Half-life of the ease towards the wanted rate
/// (`SPEED_ADJUST_TIME_CONSTANT`, through LLSmoothInterpolation).
const SPEED_ADJUST_TIME_CONSTANT: f32 = 0.1;
/// Half-life of the ease back to the authored pace when standing.
const STANDING_TIME_CONSTANT: f32 = 0.2;

/// Samples taken over one loop when measuring.
const SAMPLES: usize = 64;
/// A loop shorter or longer than this (s) is no walk cycle.
const LOOP_RANGE: (f32, f32) = (0.25, 4.0);
/// Each foot is the planted one for at least this share of the loop's
/// sweeping samples: both feet take turns, which a kick or a dance step
/// on one leg does not.
const MIN_SHARE: f32 = 0.2;
/// Upright: the planted ankle stays at least this share of the leg's length
/// below the hips (a swim stroke or a crawl does not).
const UPRIGHT: f32 = 0.6;
/// A measured pace outside this (m/s) is not a walk or a run.
const PACE_RANGE: (f32, f32) = (0.25, 10.0);

/// The ground speed (m/s) at which `anim`, played at its authored pace,
/// keeps its planted foot still: the mean backward speed of the lower
/// ankle while it sweeps back, over one loop, on the rest skeleton.
/// None when the animation does not walk.
pub(super) fn natural_speed(anim: &StoredAnimation, joints: &[Option<usize>], rig: &Rig) -> Option<f32> {
    let (loop_in, loop_out) = anim.loop_range()?;
    let span = loop_out - loop_in;
    if !(LOOP_RANGE.0..=LOOP_RANGE.1).contains(&span) {
        return None;
    }
    let joint = |name: &str| rig.names.get(name).copied();
    let (hip_l, hip_r) = (joint("mHipLeft")?, joint("mHipRight")?);
    let (ankle_l, ankle_r) = (joint("mAnkleLeft")?, joint("mAnkleRight")?);
    // the legs must be animated, both of them
    let keyed = |j: usize| {
        anim.joints
            .iter()
            .zip(joints)
            .any(|(jm, bound)| *bound == Some(j) && !jm.rot_keys.is_empty())
    };
    if !keyed(hip_l) || !keyed(hip_r) {
        return None;
    }
    let rest = rig.world(&rig.local_rot, Vec3::ZERO);
    let leg = rest[hip_l].w_axis.truncate().distance(rest[ankle_l].w_axis.truncate());
    if leg <= 0.0 {
        return None;
    }
    let range = Some((loop_in, loop_out));
    let mut rot: Vec<Quat> = rig.local_rot.clone();
    // per sample: (left ankle, right ankle, hips' mean), skeleton space
    let mut feet: Vec<(Vec3, Vec3, Vec3)> = Vec::with_capacity(SAMPLES);
    for i in 0..SAMPLES {
        let t = loop_in + span * i as f32 / SAMPLES as f32;
        let mut pelvis = Vec3::ZERO;
        for (jm, bound) in anim.joints.iter().zip(joints) {
            let Some(j) = *bound else { continue };
            if j >= rot.len() {
                continue;
            }
            if let Some(q) = jm.rotation_at_loop(t, range).filter(|q| q.is_finite()) {
                rot[j] = q;
            }
            if j == rig.pelvis
                && let Some(p) = jm.position_at_loop(t, range).filter(|p| p.is_finite())
            {
                pelvis = p;
            }
        }
        let world = rig.world(&rot, pelvis);
        let at = |j: usize| world[j].w_axis.truncate();
        feet.push((at(ankle_l), at(ankle_r), (at(hip_l) + at(hip_r)) * 0.5));
    }
    let dt = span / SAMPLES as f32;
    // The lower foot is the planted one. Its height alone does not say when
    // it touches the ground: a walk's bob carries the whole leg up and down
    // in skeleton space, and a fixed band around the loop's lowest point
    // kept only the moments the body is lowest, a foot just landing and
    // still slowing (an override's walk measured 0.5 m/s, a third of its
    // pace). Every moment the lower foot sweeps back counts instead, the
    // mean of its speed: a swing foot is the higher one, and a run's
    // landing foot still reaching forward does not sweep back.
    let mut sum = 0.0f32;
    let mut count = 0usize;
    let mut left_planted = 0usize;
    for i in 0..SAMPLES {
        let (l, r, hips) = feet[i];
        let left = l.z <= r.z;
        let planted = if left { l } else { r };
        if hips.z - planted.z < UPRIGHT * leg {
            return None;
        }
        // central difference, the loop wrapping round
        let pick = |s: (Vec3, Vec3, Vec3)| if left { s.0 } else { s.1 };
        let ahead = pick(feet[(i + 1) % SAMPLES]);
        let behind = pick(feet[(i + SAMPLES - 1) % SAMPLES]);
        // the avatar faces +X: a planted foot slides back as the body walks on
        let back = -(ahead.x - behind.x) / (2.0 * dt);
        if back <= 0.0 {
            continue;
        }
        sum += back;
        count += 1;
        left_planted += usize::from(left);
    }
    let share = |n: usize| n as f32 / count.max(1) as f32;
    if count < SAMPLES / 4 || share(left_planted) < MIN_SHARE || share(count - left_planted) < MIN_SHARE {
        return None;
    }
    let pace = sum / count as f32;
    (PACE_RANGE.0..=PACE_RANGE.1).contains(&pace).then_some(pace)
}

/// Half-life (s) of the ground velocity's smoothing: the drawn position
/// steps with each update and interpolation, the rate must not.
const TRACK_HALF_LIFE: f32 = 0.15;
/// A step faster than this (m/s) is a teleport, a region crossing or a sit
/// target, not a walk: the track starts again.
const TRACK_JUMP: f32 = 30.0;
/// A gap longer than this (an avatar out of view) starts the track again.
const TRACK_GAP: Duration = Duration::from_millis(500);

/// An avatar's horizontal ground velocity, from where it is drawn frame to
/// frame. The simulator's reported velocity does not follow every move:
/// held Stop moving (Space) brakes a walk to a crawl in steps, and our own
/// avatar is drawn ahead of it when Aurora predicts its movement. The feet
/// must keep pace with the body as it is seen, so its drawn motion counts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GroundTrack {
    pos: Vec3,
    at: Instant,
    velocity: Vec3,
}

impl GroundTrack {
    pub(crate) fn new(pos: Vec3, at: Instant) -> Self {
        Self {
            pos,
            at,
            velocity: Vec3::ZERO,
        }
    }

    /// When it was last fed, to forget avatars no longer drawn.
    pub(crate) fn at(&self) -> Instant {
        self.at
    }

    /// Feed the drawn root position at `now`; returns the smoothed
    /// horizontal velocity (region frame, m/s).
    pub(crate) fn update(&mut self, pos: Vec3, now: Instant) -> Vec3 {
        let Some(dt) = now.checked_duration_since(self.at) else {
            return self.velocity;
        };
        if dt > TRACK_GAP || !pos.is_finite() {
            *self = Self::new(pos, now);
            return self.velocity;
        }
        let secs = dt.as_secs_f32();
        if secs < 1.0e-3 {
            return self.velocity;
        }
        let step = (pos - self.pos).with_z(0.0) / secs;
        self.pos = pos;
        self.at = now;
        // a teleport, a sit target or our own region crossing (which moves
        // every drawn position by a region's width): keep the last velocity
        // rather than reading a stop, which would make walks stumble
        if step.length() > TRACK_JUMP {
            return self.velocity;
        }
        self.velocity += (step - self.velocity) * super::interpolant(secs, TRACK_HALF_LIFE);
        self.velocity
    }
}

/// The smoothed rate magnitude after `dt` seconds, easing towards what the
/// ground speed asks (LLWalkAdjustMotion::onUpdate). `ground`: the avatar's
/// horizontal velocity in its own frame (+X ahead), None when it does not
/// walk (sitting, unknown). Returns the new magnitude and the rate to play
/// at, its sign the direction (negative plays the walk backward).
pub(super) fn step(current: f32, ground: Option<Vec3>, natural: f32, max: f32, reference_direction: bool, dt: f32) -> (f32, f32) {
    let ground = ground.map(|v| Vec3::new(v.x, v.y, 0.0)).filter(|v| v.is_finite());
    let speed = ground.map_or(0.0, |v| v.length().min(MAX_WALK_PLAYBACK_SPEED));
    if speed <= MIN_WALK_SPEED || natural <= 0.0 {
        // standing or turning: back to the authored pace
        let eased = current + (1.0 - current) * super::interpolant(dt, STANDING_TIME_CONSTANT);
        return (eased, eased);
    }
    let v = ground.unwrap_or(Vec3::X);
    // min_speed_multiplier: clamp_rescale(speed, 0..1 → 0..0.1)
    let min = (speed.min(1.0)) * 0.1;
    let wanted = (speed / natural).clamp(min, max.max(min));
    let eased = current + (wanted - current) * super::interpolant(dt, SPEED_ADJUST_TIME_CONSTANT);
    let limit = SPEED_ADJUST_MAX_SEC * dt;
    let magnitude = current + (eased - current).clamp(-limit, limit);
    // directional_factor: the forward share of the motion, applied last so
    // that a turn of direction is followed at once. It stops a walk that
    // moves sideways; an override, which plays at its authored pace in the
    // reference viewers, keeps its pace sideways and only plays backward
    // when the avatar moves mostly backward.
    let forward = v.x / v.length();
    let directional = if reference_direction {
        forward
    } else if forward < -BACKWARD_SHARE {
        -1.0
    } else {
        1.0
    };
    (magnitude, magnitude * directional)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_assets::anim::{JointMotion, RotKey};
    use aurora_assets::{Animation, Skeleton};

    fn rig() -> Rig {
        let xml = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/character/avatar_skeleton.xml")).expect("skeleton");
        Rig::new(&Skeleton::parse(&xml).expect("parse"))
    }

    /// A walk cycle on the rest skeleton over `period`: each hip swings its
    /// foot ±`swing` rad ahead and back (+X ahead), the legs half a cycle
    /// apart, and the knee lifts the foot while it swings forward.
    fn walk(swing: f32, period: f32) -> Animation {
        const KEYS: usize = 32;
        let keys = |phase: f32, f: &dyn Fn(f32) -> Quat| -> Vec<RotKey> {
            (0..=KEYS)
                .map(|i| {
                    let u = i as f32 / KEYS as f32;
                    RotKey {
                        time: period * u,
                        rotation: f(std::f32::consts::TAU * u + phase),
                    }
                })
                .collect()
        };
        // a positive turn about +Y carries a hanging foot back and up
        let hip = move |a: f32| Quat::from_rotation_y(-swing * a.sin());
        let knee = move |a: f32| Quat::from_rotation_y(1.2 * swing * a.cos().max(0.0));
        let joint = |name: &str, rot_keys: Vec<RotKey>| JointMotion {
            joint_name: name.into(),
            priority: 3,
            rot_keys,
            pos_keys: Vec::new(),
        };
        let half = std::f32::consts::PI;
        Animation {
            base_priority: 3,
            duration: period,
            emote_name: String::new(),
            loop_in: 0.0,
            loop_out: period,
            looping: true,
            ends_after: None,
            ease_in: 0.3,
            ease_out: 0.3,
            hand_pose: 0,
            joints: vec![
                joint("mHipLeft", keys(0.0, &hip)),
                joint("mHipRight", keys(half, &hip)),
                joint("mKneeLeft", keys(0.0, &knee)),
                joint("mKneeRight", keys(half, &knee)),
            ],
        }
    }

    /// `natural_speed` of an animation built here, bound to `rig` and stored
    /// as a downloaded one is.
    fn pace(anim: &Animation, rig: &Rig) -> Option<f32> {
        let joints: Vec<Option<usize>> = anim.joints.iter().map(|j| rig.names.get(&j.joint_name).copied()).collect();
        natural_speed(&StoredAnimation::from(anim.clone()), &joints, rig)
    }

    #[test]
    fn a_walk_cycle_measures_its_stride_pace() {
        let rig = rig();
        let slow = walk(0.35, 1.2);
        let fast = walk(0.35, 0.6);
        let slow_pace = pace(&slow, &rig).expect("a walk");
        let fast_pace = pace(&fast, &rig).expect("a walk");
        assert!(slow_pace > PACE_RANGE.0 && slow_pace < 3.0, "{slow_pace}");
        // the same stride twice as often covers ground twice as fast
        assert!((fast_pace / slow_pace - 2.0).abs() < 0.05, "{slow_pace} {fast_pace}");
    }

    #[test]
    fn one_leg_or_no_loop_is_no_walk() {
        let rig = rig();
        let mut one_leg = walk(0.35, 1.0);
        one_leg.joints.retain(|j| j.joint_name.ends_with("Left"));
        assert_eq!(pace(&one_leg, &rig), None);
        let mut once = walk(0.35, 1.0);
        once.looping = false;
        assert_eq!(pace(&once, &rig), None);
        let still = walk(0.0, 1.0);
        assert_eq!(pace(&still, &rig), None);
    }

    #[test]
    fn the_built_in_walks_measure_a_walking_pace() {
        let rig = rig();
        for (id, data) in crate::scene::default_motions::gait_assets() {
            let anim = aurora_assets::anim::parse_animation(data).expect("built-in gait");
            let pace = pace(&anim, &rig);
            assert!(pace.is_some_and(|p| (0.5..8.0).contains(&p)), "{id}: {pace:?}");
        }
    }

    #[test]
    fn the_rate_follows_the_ground_speed_within_its_limits() {
        let ahead = |s: f32| Some(Vec3::new(s, 0.0, 0.0));
        let settle = |ground, max| {
            let mut m = 1.0;
            let mut rate = 1.0;
            for _ in 0..600 {
                (m, rate) = step(m, ground, 1.4, max, true, 1.0 / 60.0);
            }
            rate
        };
        assert!((settle(ahead(2.1), 2.0) - 1.5).abs() < 1e-3);
        assert!((settle(ahead(3.2), OVERRIDE_RATE_MAX) - OVERRIDE_RATE_MAX).abs() < 1e-3);
        assert!((settle(ahead(3.2), BUILT_IN_RATE_MAX) - BUILT_IN_RATE_MAX).abs() < 1e-3);
        // walking backward plays the walk backward
        assert!((settle(ahead(-1.4), 2.0) + 1.0).abs() < 1e-3);
        // standing still returns to the authored pace
        assert!((settle(None, 2.0) - 1.0).abs() < 1e-3);
        assert!((settle(ahead(0.05), 2.0) - 1.0).abs() < 1e-3);
        // up to own pace (limit 1): slows and reverses, never speeds up
        assert!((settle(ahead(0.7), 1.0) - 0.5).abs() < 1e-3);
        assert!((settle(ahead(3.2), 1.0) - 1.0).abs() < 1e-3);
        assert!((settle(ahead(-3.2), 1.0) + 1.0).abs() < 1e-3);
    }

    #[test]
    fn the_ground_track_follows_drawn_motion_and_skips_jumps() {
        let t0 = Instant::now();
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        let mut track = GroundTrack::new(Vec3::ZERO, t0);
        let mut v = Vec3::ZERO;
        // a braked crawl at 0.6 m/s, 60 frames a second, with a little bob
        for i in 1..=120 {
            let s = i as f32 / 60.0;
            v = track.update(Vec3::new(0.6 * s, 0.0, 0.05 * (s * 9.0).sin()), at(s));
        }
        assert!((v.x - 0.6).abs() < 0.01 && v.z == 0.0, "{v}");
        // a teleport or a region crossing reads neither as a sprint nor as
        // a stop
        v = track.update(Vec3::new(200.0, 0.0, 0.0), at(2.0 + 1.0 / 60.0));
        assert!((v.x - 0.6).abs() < 0.01, "{v}");
        v = track.update(Vec3::new(200.01, 0.0, 0.0), at(2.0 + 2.0 / 60.0));
        assert!((v.x - 0.6).abs() < 0.05, "{v}");
        // nor does coming back into view after a while
        v = track.update(Vec3::new(260.0, 0.0, 0.0), at(5.0));
        assert_eq!(v, Vec3::ZERO);
    }

    #[test]
    fn an_override_keeps_its_pace_sideways_and_reverses_backward() {
        let settle = |ground: Vec3, reference| {
            let (mut m, mut rate) = (1.0, 1.0);
            for _ in 0..600 {
                (m, rate) = step(m, Some(ground), 1.4, 1.0, reference, 1.0 / 60.0);
            }
            rate
        };
        // the reference stops a walk moving sideways, an override keeps going
        assert!(settle(Vec3::new(0.0, 3.2, 0.0), true).abs() < 1e-3);
        assert!((settle(Vec3::new(0.0, 3.2, 0.0), false) - 1.0).abs() < 1e-3);
        assert!((settle(Vec3::new(-0.3, 3.2, 0.0), false) - 1.0).abs() < 1e-3);
        assert!((settle(Vec3::new(-3.2, 0.5, 0.0), false) + 1.0).abs() < 1e-3);
    }

    #[test]
    fn the_rate_changes_at_most_two_per_second() {
        let (m, _) = step(1.0, Some(Vec3::new(8.0, 0.0, 0.0)), 0.5, 10.0, true, 0.1);
        assert!((m - 1.2).abs() < 1e-5, "{m}");
    }
}
