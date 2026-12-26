// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloateravataralign.cpp
//     Copyright (C) 2026, Ayane Lyla
//     Authors: chanayane@firestorm
//     originally LGPL 2.1 only
//   newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Beq Janus (FS:Beq, avatar turn speed), Zi Ree and
//     Ansariel Hiller (FIRE-1385, walking backwards without turning)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Rendered body orientation of avatars, port of
//! `LLVOAvatar::updateOrientation` (indra/newview/llvoavatar.cpp, Linden
//! Research and Firestorm, originally LGPL 2.1).
//!
//! The rotation an avatar sends (its agent frame, the camera direction) is
//! not what is drawn: the body turns toward the direction of travel once it
//! moves, holds its heading when standing until the agent frame is more than
//! ~45° away, and always follows with a lag. Our own avatar's turn sets
//! AGENT_CONTROL_TURN_LEFT / RIGHT so the simulator plays the turn animations.

use glam::{Mat3, Quat, Vec3};
use uuid::Uuid;

/// ANIM_AGENT_SIT_GROUND_CONSTRAINED: played while sitting on the ground.
pub const ANIM_SIT_GROUND_CONSTRAINED: Uuid = Uuid::from_u128(0x1a2bd58e_87ff_0df8_0b4c_53e047b0bb6e);

/// sit_ground, sit_ground_constrained, standup (AGENT_NO_ROTATE_ANIMS).
pub const NO_ROTATE_ANIMS: [Uuid; 3] = [
    Uuid::from_u128(0x1c7600d6_661f_b87b_efe2_d7421eb93c86),
    ANIM_SIT_GROUND_CONSTRAINED,
    Uuid::from_u128(0x3da1d753_028a_5446_24f3_9c9b856d9422),
];

/// A seated avatar turned on purpose (Face nearest avatar, the Compass): the
/// rotation it is drawn with, relative to its seat, until the simulator
/// reports its own. Standing avatars use `Body` instead.
#[derive(Debug, Clone, Copy)]
pub struct SeatSnap {
    /// The seat the snap was made on.
    pub parent_id: u32,
    /// The avatar's reported rotation at the time: a new report differs,
    /// and the simulator's rotation takes over.
    pub reported: Quat,
    /// The drawn rotation relative to the seat.
    pub local: Quat,
}

const PELVIS_LAG_FLYING: f32 = 0.22;
const PELVIS_LAG_WALKING: f32 = 0.4;
const PELVIS_LAG_MOUSELOOK: f32 = 0.15;
/// FSAvatarTurnSpeed: what each percent takes off the walking lag (s), and
/// the shortest lag (F_ALMOST_ZERO).
const TURN_RATE_DELTA: f32 = 0.0019;
const SHORTEST_LAG: f32 = 0.0001;
const MOUSELOOK_PELVIS_FOLLOW_FACTOR: f32 = 0.5;

fn clamp_rescale(x: f32, in0: f32, in1: f32, out0: f32, out1: f32) -> f32 {
    let t = ((x - in0) / (in1 - in0)).clamp(0.0, 1.0);
    out0 + (out1 - out0) * t
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, v.y, 0.0).normalize_or_zero()
}

/// What updateOrientation needs to know about one avatar this frame.
pub struct Input {
    /// Forward axis of the avatar's rotation (our agent frame for us).
    pub prim_dir: Vec3,
    pub velocity: Vec3,
    pub in_air: bool,
    /// Our avatar in mouselook: the camera's look direction.
    pub mouselook_at: Option<Vec3>,
    pub flying: bool,
    /// Walking backwards keeps the facing (Preferences › Controls "Walk
    /// backward without turning around", only while the walk animation is
    /// signalled, as `FSDisableTurningAroundWhenWalkingBackwards`).
    pub step_back: bool,
    /// How much faster the body turns while walking or standing, 0 to 100 %
    /// (FSAvatarTurnSpeed, in Debug Settings); every avatar drawn.
    pub turn_speed: f32,
    /// AvatarRotateThresholdSlow / Fast, in degrees.
    pub rotate_threshold_slow: f32,
    pub rotate_threshold_fast: f32,
}

/// The walking and standing lag of the turn (s): PELVIS_LAG_WALKING,
/// shortened by FSAvatarTurnSpeed (LLVOAvatar::updateOrientation, FIRE-29581).
fn walking_lag(turn_speed: f32) -> f32 {
    let speed = if turn_speed.is_finite() {
        turn_speed.clamp(0.0, 100.0)
    } else {
        0.0
    };
    (PELVIS_LAG_WALKING - speed * TURN_RATE_DELTA).max(SHORTEST_LAG)
}

#[derive(Debug, Clone, Copy)]
pub struct Body {
    pub rotation: Quat,
    turning: bool,
    speed_accum: f32,
}

impl Body {
    pub fn new(prim_dir: Vec3) -> Body {
        let fwd = match flat(prim_dir) {
            v if v == Vec3::ZERO => Vec3::X,
            v => v,
        };
        Body {
            rotation: Quat::from_rotation_z(fwd.y.atan2(fwd.x)),
            turning: false,
            speed_accum: 0.0,
        }
    }

    /// Face `prim_dir` at once, without the lag nor a turn animation
    /// (FSAvatarAlignBase::snapAvatarBody / snapRemoteAvatarBody: mRoot set
    /// to the new heading).
    pub fn snap(&mut self, prim_dir: Vec3) {
        let fwd = flat(prim_dir);
        if fwd != Vec3::ZERO {
            self.rotation = Quat::from_rotation_z(fwd.y.atan2(fwd.x));
            self.turning = false;
        }
    }

    /// Advance one frame. Returns the turn direction while turning
    /// (+1 left, -1 right), for our own control flags.
    pub fn update(&mut self, i: &Input, dt: f32) -> i8 {
        let dt = dt.clamp(0.01, 0.2);
        let speed = Vec3::new(i.velocity.x, i.velocity.y, 0.0).length();
        self.speed_accum = self.speed_accum * 0.95 + speed * 0.05;
        let up = Vec3::Z;
        let prim = match flat(i.prim_dir) {
            v if v == Vec3::ZERO => self.rotation * Vec3::X,
            v => v,
        };
        let mut vel_dir = i.velocity.normalize_or_zero();
        // by default walking backwards turns the avatar around to face where
        // it goes; with the option a walk more than 120° from the facing is
        // drawn as a step back
        if i.step_back && vel_dir.dot(prim) < -0.5 {
            vel_dir = -vel_dir;
        }
        let mut fwd = prim.lerp(vel_dir, clamp_rescale(speed, 0.5, 2.0, 0.0, 1.0));
        if let Some(at) = i.mouselook_at {
            if i.flying {
                fwd = at;
            } else {
                let at = flat(at);
                let dot = fwd.dot(at);
                if dot < 0.0 {
                    fwd = (fwd - 2.0 * at * dot).normalize_or_zero();
                }
            }
        }
        let pelvis = self.rotation * Vec3::X;
        let mut threshold = clamp_rescale(speed, 0.1, 1.0, i.rotate_threshold_slow, i.rotate_threshold_fast);
        if i.mouselook_at.is_some() {
            threshold *= MOUSELOOK_PELVIS_FOLLOW_FACTOR;
        }
        threshold = threshold.to_radians();
        let angle = if fwd.length_squared() > 1e-8 {
            pelvis.angle_between(fwd)
        } else {
            0.0
        };
        if !self.turning && angle > threshold * 0.75 {
            self.turning = true;
        }
        if self.turning {
            // tighter threshold when turning, scaled for frames under 16 ms
            threshold *= 0.4;
            if dt < 0.016 {
                threshold *= dt / 0.016;
            }
        }
        if angle < threshold {
            self.turning = false;
        }
        fwd += (pelvis - fwd) * clamp_rescale(angle, threshold * 0.75, threshold, 1.0, 0.0);
        let left = up.cross(fwd).normalize_or_zero();
        if left == Vec3::ZERO {
            return 0;
        }
        let fwd = left.cross(up);
        let target = Quat::from_mat3(&Mat3::from_cols(fwd, left, up));
        let turn = if self.turning {
            if fwd.cross(pelvis).dot(up) > 0.0 { -1 } else { 1 }
        } else {
            0
        };
        let lag = if i.mouselook_at.is_some() {
            PELVIS_LAG_MOUSELOOK
        } else if i.in_air {
            PELVIS_LAG_FLYING * clamp_rescale(self.speed_accum, 0.0, 15.0, 3.0, 1.0)
        } else {
            walking_lag(i.turn_speed)
        };
        let u = (dt / lag).clamp(0.0, 1.0);
        self.rotation = self.rotation.slerp(target, u).normalize();
        turn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaw(q: Quat) -> f32 {
        let f = q * Vec3::X;
        f.y.atan2(f.x).to_degrees()
    }

    #[test]
    fn standing_holds_then_turns_and_walking_faces_travel() {
        let still = |deg: f32| Input {
            prim_dir: Quat::from_rotation_z(deg.to_radians()) * Vec3::X,
            velocity: Vec3::ZERO,
            in_air: false,
            mouselook_at: None,
            flying: false,
            step_back: false,
            turn_speed: 0.0,
            rotate_threshold_slow: 60.0,
            rotate_threshold_fast: 2.0,
        };
        let mut b = Body::new(Vec3::X);
        // standing: a 30° camera turn does not move the body
        for _ in 0..120 {
            assert_eq!(b.update(&still(30.0), 1.0 / 60.0), 0);
        }
        assert!(yaw(b.rotation).abs() < 0.5);
        // past ~45°: the body turns (to the left) until it is within the
        // turning threshold (60° x 0.4 = 24°), the head does the rest
        let mut turned = false;
        for _ in 0..240 {
            turned |= b.update(&still(80.0), 1.0 / 60.0) == 1;
        }
        assert!(turned);
        let y = yaw(b.rotation);
        assert!(y > 50.0 && y < 62.0, "{y}");
        // walking backwards (3 m/s toward -X while facing +X): turns around
        let mut b = Body::new(Vec3::X);
        let back = Input {
            prim_dir: Vec3::X,
            velocity: Vec3::new(-3.0, 0.0, 0.0),
            in_air: false,
            mouselook_at: None,
            flying: false,
            step_back: false,
            turn_speed: 0.0,
            rotate_threshold_slow: 60.0,
            rotate_threshold_fast: 2.0,
        };
        for _ in 0..240 {
            b.update(&back, 1.0 / 60.0);
        }
        assert!(yaw(b.rotation).abs() > 170.0, "{}", yaw(b.rotation));
        // the same with "walk backward without turning around": the body
        // keeps facing forward, and a walk to the side still turns it
        let mut b = Body::new(Vec3::X);
        let step_back = Input { step_back: true, ..back };
        for _ in 0..240 {
            b.update(&step_back, 1.0 / 60.0);
        }
        assert!(yaw(b.rotation).abs() < 3.0, "{}", yaw(b.rotation));
        let mut b = Body::new(Vec3::X);
        let side_step = Input {
            velocity: Vec3::new(0.0, 3.0, 0.0),
            ..step_back
        };
        for _ in 0..240 {
            b.update(&side_step, 1.0 / 60.0);
        }
        assert!((yaw(b.rotation) - 90.0).abs() < 3.0, "{}", yaw(b.rotation));
        // strafing left: faces left
        let mut b = Body::new(Vec3::X);
        let side = Input {
            velocity: Vec3::new(0.0, 3.0, 0.0),
            ..back
        };
        for _ in 0..240 {
            b.update(&side, 1.0 / 60.0);
        }
        assert!((yaw(b.rotation) - 90.0).abs() < 3.0, "{}", yaw(b.rotation));
    }

    #[test]
    fn configurable_slow_rotation_threshold_preserves_defaults_and_allows_precise_turns() {
        let mut body = Body::new(Vec3::X);
        let mut input = Input {
            prim_dir: Quat::from_rotation_z(30.0_f32.to_radians()) * Vec3::X,
            velocity: Vec3::ZERO,
            in_air: false,
            mouselook_at: None,
            flying: false,
            step_back: false,
            turn_speed: 0.0,
            rotate_threshold_slow: 60.0,
            rotate_threshold_fast: 2.0,
        };

        for _ in 0..120 {
            assert_eq!(body.update(&input, 1.0 / 60.0), 0);
        }
        assert!(yaw(body.rotation).abs() < 0.5);

        input.rotate_threshold_slow = 4.0;
        let mut turned = false;
        for _ in 0..120 {
            turned |= body.update(&input, 1.0 / 60.0) != 0;
        }

        assert!(turned, "the custom threshold should initiate a turn");
        assert!(yaw(body.rotation) > 20.0, "{}", yaw(body.rotation));
    }

    #[test]
    fn configurable_fast_rotation_threshold_changes_moving_avatar_turns() {
        let mut body = Body::new(Vec3::X);
        let mut input = Input {
            prim_dir: Vec3::X,
            velocity: Vec3::Y * 2.0,
            in_air: false,
            mouselook_at: None,
            flying: false,
            step_back: false,
            turn_speed: 0.0,
            rotate_threshold_slow: 60.0,
            rotate_threshold_fast: 150.0,
        };

        for _ in 0..120 {
            assert_eq!(body.update(&input, 1.0 / 60.0), 0);
        }
        assert!(yaw(body.rotation).abs() < 0.5);

        input.rotate_threshold_fast = 20.0;
        let mut turned = false;
        for _ in 0..120 {
            turned |= body.update(&input, 1.0 / 60.0) != 0;
        }

        assert!(turned);
        assert!(yaw(body.rotation) > 70.0, "{}", yaw(body.rotation));
    }

    #[test]
    fn turn_speed_shortens_the_walking_lag_like_the_legacy_viewer() {
        assert_eq!(walking_lag(0.0), PELVIS_LAG_WALKING);
        assert!((walking_lag(100.0) - 0.21).abs() < 1e-6);
        assert!((walking_lag(50.0) - 0.305).abs() < 1e-6);
        // out of range and broken values: the Legacy clamp, the default lag
        assert_eq!(walking_lag(250.0), walking_lag(100.0));
        assert_eq!(walking_lag(-5.0), PELVIS_LAG_WALKING);
        assert_eq!(walking_lag(f32::NAN), PELVIS_LAG_WALKING);
        // a standing avatar asked to face 90° away gets there sooner
        let turned = |speed: f32| {
            let mut b = Body::new(Vec3::X);
            let face = Input {
                prim_dir: Vec3::Y,
                velocity: Vec3::ZERO,
                in_air: false,
                mouselook_at: None,
                flying: false,
                step_back: false,
                turn_speed: speed,
                rotate_threshold_slow: 60.0,
                rotate_threshold_fast: 2.0,
            };
            b.update(&face, 0.05);
            yaw(b.rotation)
        };
        assert!(turned(100.0) > turned(0.0) + 1.0, "{} vs {}", turned(100.0), turned(0.0));
    }
}
