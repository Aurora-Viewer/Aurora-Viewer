//! What of the avatar is tracked, part by part, and how smoothly each part
//! moves.

use super::{
    MouthSource, Settings,
    retarget::{Hand, Targets},
};
use serde::{Deserialize, Serialize};

/// A part of the avatar with its own setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Head,
    Eyes,
    /// The eyelids, the brows and the cheeks.
    Expressions,
    Mouth,
    Arms,
    Hands,
    Fingers,
    Shoulders,
    Spine,
}

/// What moves the eyeballs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EyeSource {
    /// The person's own eyes, as the webcam sees them.
    #[default]
    Camera,
    /// They look at the camera that shows the avatar.
    Viewer,
    Off,
}

impl EyeSource {
    pub const ALL: [Self; 3] = [Self::Camera, Self::Viewer, Self::Off];

    pub fn label(self) -> &'static str {
        match self {
            Self::Camera => aurora_i18n::tr!("vtuber-eyes-follow"),
            Self::Viewer => aurora_i18n::tr!("vtuber-eyes-viewer"),
            Self::Off => aurora_i18n::tr!("vtuber-off"),
        }
    }
}

/// The parts that are tracked or not; the eyes and the mouth have more
/// choices of their own (`EyeSource`, `MouthSource`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    pub head: bool,
    pub expressions: bool,
    pub arms: bool,
    pub hands: bool,
    pub fingers: bool,
    pub shoulders: bool,
    pub spine: bool,
}

impl Default for Track {
    fn default() -> Self {
        Self {
            head: true,
            expressions: true,
            arms: true,
            hands: true,
            fingers: true,
            shoulders: true,
            spine: true,
        }
    }
}

/// Each part's smoothness: 0 follows every twitch, 1 glides.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Smoothness {
    pub head: f32,
    pub eyes: f32,
    pub expressions: f32,
    pub mouth: f32,
    pub arms: f32,
    pub hands: f32,
    pub fingers: f32,
    pub shoulders: f32,
    pub spine: f32,
}

impl Default for Smoothness {
    fn default() -> Self {
        Self::all(0.35)
    }
}

impl Smoothness {
    pub fn all(s: f32) -> Self {
        Self {
            head: s,
            eyes: s,
            expressions: s,
            mouth: s,
            arms: s,
            hands: s,
            fingers: s,
            shoulders: s,
            spine: s,
        }
    }

    pub fn of(&self, part: Part) -> f32 {
        match part {
            Part::Head => self.head,
            Part::Eyes => self.eyes,
            Part::Expressions => self.expressions,
            Part::Mouth => self.mouth,
            Part::Arms => self.arms,
            Part::Hands => self.hands,
            Part::Fingers => self.fingers,
            Part::Shoulders => self.shoulders,
            Part::Spine => self.spine,
        }
    }
}

/// The part one of the 52 expressions belongs to.
pub fn of_shape(name: &str) -> Part {
    if name.starts_with("eyeLook") {
        Part::Eyes
    } else if ["jaw", "mouth", "tongue"].iter().any(|m| name.starts_with(m)) {
        Part::Mouth
    } else {
        Part::Expressions
    }
}

/// The part a joint of a VMC app belongs to; the legs have none.
pub fn of_joint(joint: &str) -> Option<Part> {
    Some(match joint {
        "mPelvis" | "mTorso" | "mChest" => Part::Spine,
        "mNeck" | "mHead" => Part::Head,
        _ if joint.starts_with("mEye") => Part::Eyes,
        _ if joint.starts_with("mCollar") => Part::Shoulders,
        _ if joint.starts_with("mShoulder") || joint.starts_with("mElbow") => Part::Arms,
        _ if joint.starts_with("mWrist") => Part::Hands,
        _ if joint.starts_with("mHand") => Part::Fingers,
        _ => return None,
    })
}

impl MouthSource {
    /// The microphone moves the mouth.
    pub fn voice(self) -> bool {
        matches!(self, Self::Voice | Self::Both)
    }

    pub fn camera(self) -> bool {
        matches!(self, Self::Camera | Self::Both)
    }
}

impl Settings {
    /// Whether a part follows the tracking.
    pub fn tracks(&self, part: Part) -> bool {
        match part {
            Part::Head => self.track.head,
            Part::Eyes => self.eyes == EyeSource::Camera,
            Part::Expressions => self.track.expressions,
            Part::Mouth => self.mouth != MouthSource::Off,
            Part::Arms => self.track.arms,
            // (a hand turned to the camera on an arm that is not tracked
            // would break its wrist)
            Part::Hands => self.track.hands && self.track.arms,
            Part::Fingers => self.track.fingers,
            Part::Shoulders => self.track.shoulders,
            Part::Spine => self.track.spine && !self.still_torso,
        }
    }

    /// The trackers these parts need: one that nothing uses does not run.
    pub fn trackers(&self) -> aurora_vtuber::Parts {
        let spine = self.tracks(Part::Spine);
        aurora_vtuber::Parts {
            // (leaning is read from the face's size)
            face: self.tracks(Part::Head) || self.tracks(Part::Eyes) || self.tracks(Part::Expressions) || self.mouth.camera() || spine,
            body: self.tracks(Part::Arms) || self.tracks(Part::Shoulders) || spine,
            hands: self.tracks(Part::Hands) || self.tracks(Part::Fingers),
        }
    }

    /// Takes the parts that are not tracked out of a reading: they glide
    /// back to rest, or to the avatar's animation.
    pub fn leave_out(&self, t: &mut Targets) {
        if !self.tracks(Part::Head) {
            t.head = None;
        }
        t.still.eyes |= !self.tracks(Part::Eyes);
        t.still.expressions |= !self.tracks(Part::Expressions);
        t.still.mouth |= !self.tracks(Part::Mouth);
        if !self.tracks(Part::Arms) {
            t.arms = [None; 2];
        }
        for Hand { turn, fingers } in &mut t.hands {
            if !self.tracks(Part::Hands) {
                *turn = None;
            }
            if !self.tracks(Part::Fingers) {
                *fingers = None;
            }
        }
        if !self.tracks(Part::Shoulders) {
            t.drop = None;
        }
        if !self.tracks(Part::Spine) {
            // the arms aim from where the shoulders stand still
            t.shoulders = None;
            t.lean = None;
        }
        t.turns.retain(|(joint, _)| of_joint(joint).is_none_or(|part| self.tracks(part)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Quat, Vec3};

    fn seen() -> Targets {
        Targets {
            head: Some(Quat::IDENTITY),
            shoulders: Some(Vec3::Y),
            drop: Some([0.1; 2]),
            arms: [Some([Vec3::X; 2]); 2],
            hands: [Hand {
                turn: Some(Quat::IDENTITY),
                fingers: Some([[Vec3::X; 3]; 5]),
            }; 2],
            shapes: Some([0.5; 52]),
            lean: Some(0.1),
            turns: ["mPelvis", "mHead", "mWristLeft", "mHandIndex1Left", "mCollarLeft", "mKneeLeft"]
                .map(|j| (j, Quat::IDENTITY))
                .to_vec(),
            ..Targets::default()
        }
    }

    #[test]
    fn everything_is_tracked_at_first() {
        let settings = Settings::default();
        let mut t = seen();
        settings.leave_out(&mut t);
        assert!(t.head.is_some() && t.shoulders.is_some() && t.drop.is_some() && t.lean.is_some());
        assert_eq!(t.turns.len(), 6);
        assert_eq!(t.still, Default::default());
        let trackers = settings.trackers();
        assert!(trackers.face && trackers.body && trackers.hands);
    }

    #[test]
    fn a_part_left_out_leaves_the_others() {
        let mut settings = Settings::default();
        settings.track.arms = false;
        let mut t = seen();
        settings.leave_out(&mut t);
        // no arms: no turned wrist, but the fingers still move
        assert!(t.arms[0].is_none() && t.hands[0].turn.is_none() && t.hands[0].fingers.is_some());
        assert!(t.head.is_some() && t.shoulders.is_some());
        assert!(!t.turns.iter().any(|(j, _)| *j == "mWristLeft"));
        assert!(t.turns.iter().any(|(j, _)| *j == "mHandIndex1Left"));

        let settings = Settings {
            still_torso: true,
            eyes: EyeSource::Viewer,
            ..Settings::default()
        };
        let mut t = seen();
        settings.leave_out(&mut t);
        assert!(t.shoulders.is_none() && t.lean.is_none() && t.drop.is_some());
        assert!(t.still.eyes && !t.still.expressions && !t.still.mouth);
        // the legs of an app are nobody's: they stay
        assert!(t.turns.iter().any(|(j, _)| *j == "mKneeLeft") && !t.turns.iter().any(|(j, _)| *j == "mPelvis"));
    }

    #[test]
    fn a_tracker_nothing_uses_does_not_run() {
        let mut settings = Settings {
            mouth: MouthSource::Voice,
            eyes: EyeSource::Off,
            track: Track {
                head: false,
                expressions: false,
                arms: false,
                hands: true,
                fingers: false,
                shoulders: false,
                spine: false,
            },
            ..Settings::default()
        };
        let trackers = settings.trackers();
        assert!(!trackers.face && !trackers.body && !trackers.hands);
        settings.mouth = MouthSource::Both;
        assert!(settings.trackers().face);
        settings.track.arms = true;
        assert!(settings.trackers().body && settings.trackers().hands);
    }

    #[test]
    fn settings_saved_before_the_parts_still_load() {
        let old = r#"{"face":false,"hands":true,"body":true,"smoothing":0.8,"mouth":"Voice","arm_depth":0.9}"#;
        let settings: Settings = serde_json::from_str(old).expect("loads");
        assert_eq!(settings.arm_depth, 0.9);
        assert_eq!(settings.mouth, MouthSource::Voice);
        assert_eq!(settings.track, Track::default());
    }
}
