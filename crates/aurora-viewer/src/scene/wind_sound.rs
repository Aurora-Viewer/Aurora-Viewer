// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llappviewer.cpp, newview/llappviewer.h, newview/llvieweraudio.cpp,
//   newview/llwind.cpp, newview/llwind.h, llaudio/llwindgen.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Ambient wind noise while flying: port of audio_update_wind
//! (indra/newview/llvieweraudio.cpp, originally LGPL 2.1, Copyright (C)
//! Linden Research, Inc.), with the wind sampled at our avatar as
//! LLAppViewer::idle does (gWindVec = mWind.getVelocity). The sound itself
//! is `aurora_audio`'s port of LLWindGen, on the Ambient channel.
//!
//! The Legacy Viewer mutes the wind when not flying and, since FIRE-12819,
//! under water; it fades in and out over two seconds.

use aurora_audio::{AudioEngine, WindTarget};
use glam::{Mat4, Vec3};

/// AudioLevelWind: share of the region's wind heard, so that the world does
/// not feel desolate when hovering still (a debug setting with no
/// preference in the Legacy Viewer).
const AUDIO_LEVEL_WIND: f32 = 0.5;
/// WIND_SOUND_TRANSITION_TIME (s).
const TRANSITION_SECS: f32 = 2.0;

/// AURORA_DEMO_WIND=<x>,<y>[,fly]: a uniform region wind in the demo (m/s,
/// before the ×2 of LLWind::getVelocity), and with `fly` the avatar arrives
/// flying.
pub fn demo_spec() -> Option<(Vec3, bool)> {
    std::env::var("AURORA_DEMO_WIND").ok().map(|spec| parse_demo_spec(&spec))
}

fn parse_demo_spec(spec: &str) -> (Vec3, bool) {
    let parts = || spec.split(',').map(str::trim);
    let mut numbers = parts().filter_map(|v| v.parse::<f32>().ok().filter(|v| v.is_finite()));
    let x = numbers.next().unwrap_or(3.0);
    let y = numbers.next().unwrap_or(2.0);
    (Vec3::new(x, y, 0.0), parts().any(|p| p.eq_ignore_ascii_case("fly")))
}

/// What the wind sound depends on, this frame.
#[derive(Debug, Clone, Copy)]
pub struct WindInput {
    /// The region's wind at our avatar (m/s).
    pub region_wind: Vec3,
    /// Our avatar's velocity (m/s).
    pub velocity: Vec3,
    /// The camera's view: the wind is heard from it, as voice is (the Legacy
    /// Viewer turns the wind with the avatar's body instead, so with the
    /// camera orbited it came from the side the avatar faced).
    pub camera_view: Mat4,
    /// Flying, above the water, in the world (not behind a loading or
    /// teleport screen, where the Legacy Viewer mutes all audio).
    pub audible: bool,
}

/// The wind felt at the avatar, in the camera's frame (+X forward, +Y left,
/// +Z up): the scaled region wind minus the avatar's motion (walking east,
/// the apparent wind blows west).
pub fn relative_wind(input: &WindInput) -> Vec3 {
    let felt = input.region_wind * AUDIO_LEVEL_WIND - input.velocity;
    let rotation = crate::voice::listener_rotation(input.camera_view);
    let local = rotation.inverse() * felt;
    if local.is_finite() { local } else { Vec3::ZERO }
}

/// The fade of the wind sound (mMaxWindGain without the volume channels,
/// which the mixer applies).
#[derive(Debug, Default)]
pub struct WindSound {
    fade: f32,
    audible: bool,
}

impl WindSound {
    /// One frame of `dt` seconds.
    pub fn update(&mut self, engine: Option<&AudioEngine>, input: &WindInput, dt: f32) {
        if input.audible != self.audible {
            self.audible = input.audible;
            log::info!(
                "wind sound: {} (region wind {:.1} m/s)",
                if input.audible { "fading in" } else { "fading out" },
                input.region_wind.length()
            );
        }
        let step = if dt.is_finite() { dt.max(0.0) / TRANSITION_SECS } else { 0.0 };
        self.fade = if input.audible {
            (self.fade + step).min(1.0)
        } else {
            (self.fade - step).max(0.0)
        };
        if let Some(engine) = engine {
            engine.set_wind(self.target(input));
        }
    }

    fn target(&self, input: &WindInput) -> WindTarget {
        WindTarget::from_wind(relative_wind(input).to_array(), self.fade)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera behind the avatar, looking along `dir`.
    fn looking(dir: Vec3) -> Mat4 {
        glam::camera::rh::view::look_to_mat4(Vec3::new(128.0, 128.0, 30.0), dir, Vec3::Z)
    }

    fn input(velocity: Vec3, audible: bool) -> WindInput {
        WindInput {
            region_wind: Vec3::new(4.0, 0.0, 0.0),
            velocity,
            camera_view: looking(Vec3::X),
            audible,
        }
    }

    #[test]
    fn the_wind_felt_is_half_the_region_wind_against_the_motion() {
        // Flying east at 10 m/s, looking east, in a 4 m/s wind blowing east:
        // 8 m/s blowing from the front.
        let w = relative_wind(&input(Vec3::new(10.0, 0.0, 0.0), true));
        assert!((w - Vec3::new(-8.0, 0.0, 0.0)).length() < 1e-4, "{w}");
    }

    #[test]
    fn the_wind_turns_with_the_camera() {
        // Hovering, the camera orbited to look north (+Y) whatever way the
        // avatar faces: the wind blowing east comes from the left.
        let orbited = WindInput {
            camera_view: looking(Vec3::Y),
            ..input(Vec3::ZERO, true)
        };
        let w = relative_wind(&orbited);
        assert!((w - Vec3::new(0.0, -2.0, 0.0)).length() < 1e-4, "{w}");
        let t = WindTarget::from_wind(w.to_array(), 1.0);
        assert!(t.pan_right < 0.01, "left ear: {}", t.pan_right);
        // Looking down at the avatar does not move it between the ears.
        let down = WindInput {
            camera_view: looking(Vec3::new(0.0, 1.0, -2.0).normalize()),
            ..input(Vec3::ZERO, true)
        };
        let t = WindTarget::from_wind(relative_wind(&down).to_array(), 1.0);
        assert!(t.pan_right < 0.01, "left ear looking down: {}", t.pan_right);
    }

    #[test]
    fn fades_over_two_seconds_and_only_while_audible() {
        let mut s = WindSound::default();
        let flying = input(Vec3::new(10.0, 0.0, 0.0), true);
        s.update(None, &flying, 1.0);
        assert!((s.fade - 0.5).abs() < 1e-6);
        let half = s.target(&flying).gain;
        s.update(None, &flying, 1.5);
        assert_eq!(s.fade, 1.0);
        assert!((s.target(&flying).gain - 2.0 * half).abs() < 1e-5);
        let landed = input(Vec3::new(10.0, 0.0, 0.0), false);
        s.update(None, &landed, 0.5);
        assert!((s.fade - 0.75).abs() < 1e-6);
        s.update(None, &landed, 10.0);
        assert_eq!(s.fade, 0.0);
        assert_eq!(s.target(&landed).gain, 0.0);
        s.update(None, &flying, f32::NAN);
        assert_eq!(s.fade, 0.0);
    }

    #[test]
    fn demo_spec_reads_wind_and_flight() {
        assert_eq!(parse_demo_spec("5, -1, fly"), (Vec3::new(5.0, -1.0, 0.0), true));
        assert_eq!(parse_demo_spec("1"), (Vec3::new(1.0, 2.0, 0.0), false));
        assert_eq!(parse_demo_spec("fly"), (Vec3::new(3.0, 2.0, 0.0), true));
    }
}
