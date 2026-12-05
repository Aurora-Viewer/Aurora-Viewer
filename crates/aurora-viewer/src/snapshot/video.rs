//! Video recording settings integrated into the Photo window (`Ctrl+Shift+S`).
//!
//! Decoupled from the Director: inherits the Photo window's active aspect ratio
//! (including portrait 9:16, square 1:1, 16:9, etc.), looks/filters, lighting,
//! depth of field, isolation/cutout, and HUD visibility, while adding
//! video-specific controls (target resolution cap, FPS, format, quality,
//! countdown timer, and audio capture).

use super::Aspect;
use crate::recorder::{self, Format, Quality};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Countdown presets (seconds) before recording starts; `0` means immediate.
pub const COUNTDOWNS: [u8; 3] = [0, 3, 5];

/// Maximum output resolution for live video recording.
///
/// When the viewport is larger (for example 4K or 8K), the GPU downscales the
/// cropped picture to fit inside this bound before CPU readback, preventing
/// frame drops and stalls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum VideoResolution {
    /// Record at the window's native size (cropped to the chosen aspect).
    Window,
    /// Fit the long side within 1920 px (1080p for 16:9, 1080x1920 for 9:16).
    #[default]
    Hd,
    /// Fit the long side within 2560 px (1440p).
    Qhd,
    /// Fit the long side within 3840 px (4K).
    Uhd,
}

impl VideoResolution {
    pub const ALL: [VideoResolution; 4] = [
        VideoResolution::Window,
        VideoResolution::Hd,
        VideoResolution::Qhd,
        VideoResolution::Uhd,
    ];

    /// Maximum long side in pixels; `None` keeps the window's native size.
    pub fn max_long(self) -> Option<u32> {
        match self {
            VideoResolution::Window => None,
            VideoResolution::Hd => Some(1920),
            VideoResolution::Qhd => Some(2560),
            VideoResolution::Uhd => Some(3840),
        }
    }

    /// Short label for non-window presets (`None` uses the translated window label).
    pub fn short(self) -> Option<&'static str> {
        match self {
            VideoResolution::Window => None,
            VideoResolution::Hd => Some("1080p"),
            VideoResolution::Qhd => Some("1440p"),
            VideoResolution::Uhd => Some("4K"),
        }
    }
}

/// Persisted video recording settings stored inside `snapshot::Settings`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoSettings {
    pub resolution: VideoResolution,
    pub fps: u32,
    pub format: Format,
    pub quality: Quality,
    /// Countdown seconds before starting (`0`, `3`, or `5`).
    pub countdown: u8,
    /// Record world, SFX, music, and media audio.
    pub sound: bool,
    /// Include UI sounds when `sound` is enabled.
    pub ui_sounds: bool,
    /// Include voice chat when `sound` is enabled.
    pub voice: bool,
    /// User-chosen ffmpeg binary; `None` searches `PATH`.
    pub ffmpeg: Option<PathBuf>,
}

impl Default for VideoSettings {
    fn default() -> Self {
        VideoSettings {
            resolution: VideoResolution::Hd,
            fps: 30,
            format: Format::Mp4,
            quality: Quality::Good,
            countdown: 0,
            sound: true,
            ui_sounds: false,
            voice: false,
            ffmpeg: None,
        }
    }
}

impl VideoSettings {
    /// Clamped frame rate supported by the recorder.
    pub fn rate(&self) -> u32 {
        if recorder::RATES.contains(&self.fps) { self.fps } else { 30 }
    }

    /// Validated countdown seconds.
    pub fn countdown_secs(&self) -> u8 {
        if COUNTDOWNS.contains(&self.countdown) { self.countdown } else { 0 }
    }

    /// Audio mixer channels to record (empty when silent).
    pub fn sound_channels(&self) -> Vec<aurora_audio::Channel> {
        use aurora_audio::Channel;
        if !self.sound {
            return Vec::new();
        }
        let mut channels = vec![Channel::Ambient, Channel::Sfx, Channel::Music, Channel::Media];
        if self.ui_sounds {
            channels.push(Channel::Ui);
        }
        if self.voice {
            channels.push(Channel::Voice);
        }
        channels
    }

    /// Compute the GPU crop rectangle (`[x, y, w, h]`) and output dimensions
    /// `(width, height)` for the current `window` and Photo `aspect`.
    pub fn target_for(&self, window: (u32, u32), aspect: Aspect) -> ([u32; 4], (u32, u32)) {
        let ratio = (aspect != Aspect::Window).then(|| aspect.ratio(window));
        recorder::live_target(window, ratio, self.resolution.max_long(), self.format)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portrait_and_4k_downscale_targets_stay_even_and_bounded() {
        let mut s = VideoSettings::default();
        // 4K viewport downscaled to 1080p HD in 16:9
        let (crop, out) = s.target_for((3840, 2160), Aspect::R16x9);
        assert_eq!(crop, [0, 0, 3840, 2160]);
        assert_eq!(out, (1920, 1080));

        // 4K viewport cropped to 9:16 portrait (2160 * 9/16 = 1215 -> even 1214) and capped to 1080p long side
        let (crop, out) = s.target_for((3840, 2160), Aspect::R9x16);
        assert_eq!(crop[2], 1214);
        assert_eq!(crop[3], 2160);
        assert_eq!(out.1, 1920);
        assert_eq!(out.0 % 2, 0);
        assert_eq!(out.1 % 2, 0);

        // Native window keeps viewport size
        s.resolution = VideoResolution::Window;
        let (_, out) = s.target_for((2560, 1440), Aspect::Window);
        assert_eq!(out, (2560, 1440));
    }

    #[test]
    fn sound_channels_follow_toggles() {
        let mut s = VideoSettings::default();
        assert_eq!(s.sound_channels().len(), 4);
        s.ui_sounds = true;
        s.voice = true;
        assert_eq!(s.sound_channels().len(), 6);
        s.sound = false;
        assert!(s.sound_channels().is_empty());
    }

    #[test]
    fn legacy_snapshot_settings_without_video_deserialize_with_defaults() {
        let parsed: crate::snapshot::Settings = serde_json::from_str("{}").expect("empty JSON deserializes");
        assert_eq!(parsed.video, VideoSettings::default());
        assert_eq!(parsed.video.resolution, VideoResolution::Hd);
        assert_eq!(parsed.video.rate(), 30);
        assert_eq!(parsed.video.countdown_secs(), 0);
    }
}
