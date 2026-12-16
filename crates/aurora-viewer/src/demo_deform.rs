//! A deformed avatar to reset (AURORA_DEMO_DEFORM, docs/TESTING.md, #272):
//! a short pose that moves joints plays once on the avatar in front of the
//! start position, then stops. As in Second Life, the joints keep the
//! positions it gave them: the neck stays stretched and the shoulders wide
//! until "Reset skeleton". `reset` / `reset-anim` choose that entry of the
//! avatar's menu at frame 700; `self` deforms our own avatar instead (and
//! `self-reset` resets it the same way, ViewerEffect included). `legs`
//! shortens that avatar's thighs instead, as a feral AO's stand moves leg
//! joints, and changes its animation list at frame 480: the body is
//! measured again there and drops by half what the legs lost (#6044).

use super::{DEMO_AGENT, DEMO_LOUP, IDLE_ANIM};
use aurora_assets::Animation;
use aurora_assets::anim::{JointMotion, PosKey};
use aurora_net::NetEvent;
use glam::Vec3;
use uuid::Uuid;

/// The pose that deforms.
pub const DEFORM_ANIM: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0272);
/// Frame the pose starts at, once the avatars are there.
const DEFORM_FRAME: u64 = 240;
/// Frame the menu entry is chosen at.
const RESET_FRAME: u64 = 700;
/// `legs`: the frame the animation list changes again, so that the body
/// is measured on the shortened legs.
pub const REMEASURE_FRAME: u64 = 480;
/// `legs`: how far the pose raises each knee towards its hip.
pub const LEGS_SHORTER: f32 = 0.2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    /// Our avatar instead of the other one.
    pub own: bool,
    /// The reset at RESET_FRAME: None, or with the animations or not.
    pub reset: Option<bool>,
    /// The thighs shortened instead of the neck and shoulders moved.
    pub legs: bool,
}

pub fn mode() -> Option<Mode> {
    static MODE: std::sync::OnceLock<Option<Mode>> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var("AURORA_DEMO_DEFORM").ok()?;
        let (own, reset, legs) = match value.trim() {
            "reset" => (false, Some(false), false),
            "reset-anim" => (false, Some(true), false),
            "self" => (true, None, false),
            "self-reset" => (true, Some(false), false),
            "legs" => (false, None, true),
            _ => (false, None, false),
        };
        Some(Mode { own, reset, legs })
    })
}

impl Mode {
    pub fn avatar(self) -> Uuid {
        if self.own { DEMO_AGENT } else { DEMO_LOUP }
    }
}

/// A one-second pose, not looping, that moves the neck up and the
/// shoulders out (positions in the parent joint's frame, like any
/// animation's position keys).
pub fn animation(rig: &crate::scene::anim::Rig) -> Animation {
    pose(
        rig,
        &[
            ("mNeck", Vec3::Z * 0.3),
            ("mShoulderLeft", Vec3::Y * 0.15),
            ("mShoulderRight", -Vec3::Y * 0.15),
        ],
    )
}

/// `legs`: the same pose, raising both knees by `LEGS_SHORTER`.
pub fn legs_animation(rig: &crate::scene::anim::Rig) -> Animation {
    pose(
        rig,
        &[("mKneeLeft", Vec3::Z * LEGS_SHORTER), ("mKneeRight", Vec3::Z * LEGS_SHORTER)],
    )
}

/// A one-second pose moving `joints` from their rest positions by the
/// offsets given.
fn pose(rig: &crate::scene::anim::Rig, joints: &[(&str, Vec3)]) -> Animation {
    let moved = |joint: &str, by: Vec3| JointMotion {
        joint_name: joint.into(),
        priority: 4,
        rot_keys: Vec::new(),
        pos_keys: vec![PosKey {
            time: 0.0,
            position: rig.local_pos[rig.names[joint]] + by,
        }],
    };
    Animation {
        base_priority: 4,
        duration: 1.0,
        emote_name: String::new(),
        loop_in: 0.0,
        loop_out: 1.0,
        looping: false,
        ends_after: None,
        ease_in: 0.2,
        ease_out: 0.2,
        hand_pose: 0,
        joints: joints.iter().map(|&(joint, by)| moved(joint, by)).collect(),
    }
}

/// The animation list of the deformed avatar at `frame`: the pose starts
/// with the idle one, and stays listed (a one-shot motion stops by itself).
pub fn events(frame: u64, mode: Mode) -> Vec<NetEvent> {
    if mode.legs && frame == REMEASURE_FRAME {
        // the finished pose leaves the list: a change, as when an AO
        // swaps its stand
        log::info!("demo deform: list changed on {}", mode.avatar());
        return vec![NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar: mode.avatar(),
            anims: vec![(IDLE_ANIM, 1)],
        }];
    }
    if frame != DEFORM_FRAME {
        return Vec::new();
    }
    log::info!("demo deform: pose on {}", mode.avatar());
    vec![NetEvent::AvatarAnimations {
        sources: Vec::new(),
        avatar: mode.avatar(),
        anims: vec![(IDLE_ANIM, 1), (DEFORM_ANIM, 1)],
    }]
}

/// The menu entry chosen at `frame`: (avatar, with the animations).
pub fn reset_at(frame: u64, mode: Mode) -> Option<(Uuid, bool)> {
    (frame == RESET_FRAME).then_some(())?;
    mode.reset.map(|animations| (mode.avatar(), animations))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pose_starts_once_and_the_reset_comes_later() {
        let other = Mode {
            own: false,
            reset: Some(true),
            legs: false,
        };
        assert!(events(DEFORM_FRAME - 1, other).is_empty());
        assert_eq!(events(DEFORM_FRAME, other).len(), 1);
        assert_eq!(reset_at(RESET_FRAME, other), Some((DEMO_LOUP, true)));
        assert_eq!(reset_at(RESET_FRAME + 1, other), None);
        let own = Mode {
            own: true,
            reset: None,
            legs: false,
        };
        assert_eq!(reset_at(RESET_FRAME, own), None);
        assert_eq!(own.avatar(), DEMO_AGENT);
        assert!(events(REMEASURE_FRAME, own).is_empty());
        let legs = Mode { legs: true, ..other };
        assert_eq!(events(DEFORM_FRAME, legs).len(), 1);
        assert_eq!(events(REMEASURE_FRAME, legs).len(), 1);
    }
}
