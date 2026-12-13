//! Aurora Weather: a soft, muffled hush while snow falls (Ambient channel).
//! A stereo loop around the listener (not
//! placed), as loud as the snow falls and as the falling snow is in sight
//! (the sky the rain's sound measures, `Sky::exposure`): under cover a third
//! of it is left. It fades in and out over 2 s as snow starts and stops; the
//! sound or the weather off stops it at once. Under the water, half of it.
//! The loop decodes once, on a thread, the first time snow falls.
//!
//! Snow makes no rain sound (`WeatherSettings::rain`): the rain's loops stop
//! when it turns to snow, and the hush fades in alone.

use super::sound_reverb::Sky;
use aurora_audio::{AudioEngine, Channel, SoundClip};
use std::sync::{Once, OnceLock};

const HUSH: &[u8] = include_bytes!("../../../../assets/rain/snow-hush.ogg");
/// Voice id, apart from the rain's, the thunder's, the steps' and the world
/// sounds'.
const VOICE: u64 = 0x6875_7368_0000_0000;
/// The fade in and out (s).
const FADE_SECS: f32 = 2.0;
/// The sky's measure glides to the last one in about this long (s), as the
/// rain's does.
const GLIDE_SECS: f32 = 0.5;

/// The hush's gain: 0.25 x snow x (0.35 + 0.65 open).
pub(crate) fn hush_gain(snow: f32, open: f32) -> f32 {
    0.25 * snow.clamp(0.0, 1.0) * (0.35 + 0.65 * open.clamp(0.0, 1.0))
}

fn clip() -> Option<&'static SoundClip> {
    static CLIP: OnceLock<Option<SoundClip>> = OnceLock::new();
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| {
            let _ = CLIP.set(SoundClip::decode(HUSH).map_err(|e| log::warn!("snow hush: {e}")).ok());
        });
    });
    CLIP.get().and_then(Option::as_ref)
}

/// What the hush depends on, this frame.
#[derive(Debug, Clone, Copy)]
pub struct SnowHushInput {
    /// How hard snow falls (0..1; 0 in rain or clear weather).
    pub snow: f32,
    /// The sky around the listener, when measured.
    pub sky: Option<Sky>,
    /// The listener is under the water.
    pub underwater: bool,
    /// In the world, the weather on, not a silent demo, the Ambient channel
    /// heard.
    pub audible: bool,
}

#[derive(Default)]
pub struct SnowHush {
    playing: bool,
    /// The fade, 0 to 1.
    level: f32,
    /// The snow it last played for (kept for the fade out).
    snow: f32,
    open: f32,
}

impl SnowHush {
    pub fn update(&mut self, engine: Option<&AudioEngine>, input: &SnowHushInput, dt: f32) {
        let Some(engine) = engine else {
            return;
        };
        if !input.audible {
            if self.playing {
                engine.stop_world(VOICE);
                *self = SnowHush::default();
                log::info!("snow hush stopped: sound or weather off");
            }
            return;
        }
        let wanted = input.snow > 0.0;
        if !self.playing {
            let Some(clip) = clip().filter(|_| wanted) else {
                return;
            };
            engine.play_world(VOICE, Channel::Ambient, clip, true, (0.0, 0.0));
            self.playing = true;
            self.level = 0.0;
            self.open = input.sky.map_or(1.0, |s| s.exposure);
            log::info!("snow hush started");
        }
        if wanted {
            self.snow = (3.0 * input.snow).clamp(0.0, 1.0);
        }
        let step = dt.max(0.0) / FADE_SECS;
        self.level += ((if wanted { 1.0 } else { 0.0 }) - self.level).clamp(-step, step);
        if !wanted && self.level <= 0.0 {
            engine.stop_world(VOICE);
            *self = SnowHush::default();
            log::info!("snow hush stopped: no snow falling");
            return;
        }
        let open = input.sky.unwrap_or(Sky::OPEN).exposure;
        self.open += (open - self.open) * (1.0 - (-dt.max(0.0) / GLIDE_SECS).exp());
        let gain = hush_gain(self.snow, self.open) * self.level * if input.underwater { 0.5 } else { 1.0 };
        engine.world_gain(VOICE, (gain, gain));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hush_is_as_loud_as_the_snow_and_the_open_sky() {
        assert!((hush_gain(1.0, 1.0) - 0.25).abs() < 1e-6);
        assert!((hush_gain(1.0, 0.0) - 0.0875).abs() < 1e-6);
        assert_eq!(hush_gain(0.0, 1.0), 0.0);
        assert!((hush_gain(2.0, 3.0) - 0.25).abs() < 1e-6, "clamped");
    }

    #[test]
    fn the_hush_decodes() {
        assert!(SoundClip::decode(HUSH).is_ok_and(|c| c.duration().as_secs_f32() > 40.0));
    }
}
