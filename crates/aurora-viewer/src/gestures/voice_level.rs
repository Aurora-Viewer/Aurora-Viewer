// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llvoavatar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llvoicevisualizer.cpp, newview/llvoicevisualizer.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llvoicewebrtc.cpp
//     Copyright (C) 2023, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Voice gesticulation: while we speak in voice, our own voice level is cut
//! into three steps, and each time the step changes the matching
//! `/voicelevel1`, `/voicelevel2` or `/voicelevel3` trigger is played as if it
//! had been typed. Mesh heads (and other attachments) ship gestures with
//! these triggers to move their mouth while their wearer talks (#3476).
//!
//! Port of LLVOAvatar::idleUpdateVoiceVisualizer's gesture triggering
//! (Second Life viewer, indra/newview/llvoavatar.cpp, originally LGPL 2.1)
//! and LLVoiceVisualizer::getCurrentGesticulationLevel
//! (indra/newview/llvoicevisualizer.cpp, originally LGPL 2.1). Firestorm and
//! Alchemy keep the Second Life viewer's code as it is.

/// DEFAULT_MINIMUM_GESTICULATION_AMPLITUDE (llvoicevisualizer.cpp).
const MIN_AMPLITUDE: f32 = 0.2;
/// DEFAULT_MAXIMUM_GESTICULATION_AMPLITUDE (llvoicevisualizer.cpp).
const MAX_AMPLITUDE: f32 = 1.0;

/// UPDATE_THROTTLE_SECONDS (llvoicewebrtc.cpp): the Second Life viewer
/// sets our level (LLWebRTCVoiceClient::updateOwnVolume) once per voice loop,
/// every 100 ms. Ours changes with every 20 ms audio frame, so the step is
/// read at that pace: a voice near a threshold changes step, and plays a
/// gesture, at most 10 times a second, as there.
pub const SAMPLE_PERIOD: std::time::Duration = std::time::Duration::from_millis(100);

/// The triggers of VOICE_GESTICULATION_LEVEL_LOW, _MEDIUM and _HIGH.
pub const TRIGGERS: [&str; 3] = ["/voicelevel1", "/voicelevel2", "/voicelevel3"];

/// LLVoiceVisualizer::getCurrentGesticulationLevel: the speaking amplitude
/// (0 while not speaking) cut into three steps over 0.2..1, `None` at or
/// below 0.2 (VOICE_GESTICULATION_LEVEL_OFF).
fn level(amplitude: f32) -> Option<usize> {
    let range = MAX_AMPLITUDE - MIN_AMPLITUDE;
    if amplitude > MIN_AMPLITUDE + range * 0.5 {
        Some(2)
    } else if amplitude > MIN_AMPLITUDE + range * 0.25 {
        Some(1)
    } else if amplitude > MIN_AMPLITUDE {
        Some(0)
    } else {
        None
    }
}

/// Our avatar's gesticulation level (LLVOAvatar::mCurrentGesticulationLevel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceGesticulation {
    level: Option<usize>,
    /// When the level was last read ([`SAMPLE_PERIOD`]).
    sampled: Option<std::time::Instant>,
}

impl Default for VoiceGesticulation {
    /// The constructor sets the level to 0 (the low step), not off: a first
    /// reading on the low step plays nothing, as in the Second Life viewer.
    fn default() -> Self {
        Self {
            level: Some(0),
            sampled: None,
        }
    }
}

impl VoiceGesticulation {
    /// One frame of LLVOAvatar::idleUpdateVoiceVisualizer for our own
    /// avatar, called only while our voice counts (in the nearby voice
    /// channel, or in a call with ShowVoiceVisualizersInCalls): `speaking`
    /// and `level` are our participant's, the amplitude being the level while
    /// speaking and 0 otherwise (setSpeakingAmplitude / setStopSpeaking).
    /// Returns the trigger to play when the step changes to another one than
    /// off; going quiet plays nothing. Read at most every [`SAMPLE_PERIOD`].
    pub fn update(&mut self, now: std::time::Instant, speaking: bool, level_now: f32) -> Option<&'static str> {
        if self.sampled.is_some_and(|t| now.duration_since(t) < SAMPLE_PERIOD) {
            return None;
        }
        self.sampled = Some(now);
        let amplitude = if speaking { level_now } else { 0.0 };
        let next = level(amplitude);
        let changed = next != self.level;
        self.level = next;
        if changed { next.map(|l| TRIGGERS[l]) } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_amplitude_is_cut_in_three_steps_over_the_gesticulation_range() {
        assert_eq!(level(0.0), None);
        assert_eq!(level(0.2), None);
        assert_eq!(level(0.21), Some(0));
        assert_eq!(level(0.4), Some(0));
        assert_eq!(level(0.41), Some(1));
        assert_eq!(level(0.6), Some(1));
        assert_eq!(level(0.61), Some(2));
        assert_eq!(level(1.0), Some(2));
    }

    /// Each call 100 ms after the last one.
    fn stepper() -> impl FnMut(&mut VoiceGesticulation, bool, f32) -> Option<&'static str> {
        let mut now = std::time::Instant::now();
        move |g, speaking, level| {
            now += SAMPLE_PERIOD;
            g.update(now, speaking, level)
        }
    }

    #[test]
    fn a_trigger_plays_only_when_the_step_changes() {
        let mut g = VoiceGesticulation::default();
        let mut up = stepper();
        // the first low reading: the constructor's level is already low
        assert_eq!(up(&mut g, true, 0.35), None);
        assert_eq!(up(&mut g, true, 0.5), Some("/voicelevel2"));
        assert_eq!(up(&mut g, true, 0.55), None);
        assert_eq!(up(&mut g, true, 0.62), Some("/voicelevel3"));
        assert_eq!(up(&mut g, true, 0.33), Some("/voicelevel1"));
        // going quiet plays nothing, speaking again plays the step anew
        assert_eq!(up(&mut g, false, 0.0), None);
        assert_eq!(up(&mut g, false, 0.0), None);
        assert_eq!(up(&mut g, true, 0.35), Some("/voicelevel1"));
    }

    #[test]
    fn a_level_while_not_speaking_counts_as_silence() {
        let mut g = VoiceGesticulation::default();
        let mut up = stepper();
        assert_eq!(up(&mut g, false, 0.9), None);
        assert_eq!(up(&mut g, true, 0.9), Some("/voicelevel3"));
        assert_eq!(up(&mut g, false, 0.9), None);
        assert_eq!(up(&mut g, true, 0.9), Some("/voicelevel3"));
    }

    #[test]
    fn the_level_is_read_every_100_ms_as_the_second_life_viewer_sets_it() {
        let mut g = VoiceGesticulation::default();
        let t0 = std::time::Instant::now();
        assert_eq!(g.update(t0, true, 0.5), Some("/voicelevel2"));
        // a voice near a threshold within the same 100 ms: kept on its step
        let ms = std::time::Duration::from_millis;
        assert_eq!(g.update(t0 + ms(20), true, 0.35), None);
        assert_eq!(g.update(t0 + ms(40), true, 0.5), None);
        assert_eq!(g.update(t0 + ms(60), true, 0.35), None);
        // read again once 100 ms have passed
        assert_eq!(g.update(t0 + ms(100), true, 0.35), Some("/voicelevel1"));
        assert_eq!(g.update(t0 + ms(150), true, 0.9), None);
        assert_eq!(g.update(t0 + ms(200), true, 0.9), Some("/voicelevel3"));
    }
}
