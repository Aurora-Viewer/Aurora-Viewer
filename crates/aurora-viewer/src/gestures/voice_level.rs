// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llvoavatar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llvoicevisualizer.cpp, newview/llvoicevisualizer.h
//     Copyright (C) 2010, Linden Research, Inc.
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
}

impl Default for VoiceGesticulation {
    /// The constructor sets the level to 0 (the low step), not off: a first
    /// reading on the low step plays nothing, as in the Second Life viewer.
    fn default() -> Self {
        Self { level: Some(0) }
    }
}

impl VoiceGesticulation {
    /// One frame of LLVOAvatar::idleUpdateVoiceVisualizer for our own
    /// avatar, called only while our voice counts (in the nearby voice
    /// channel, or in a call with ShowVoiceVisualizersInCalls): `speaking`
    /// and `level` are our participant's, the amplitude being the level while
    /// speaking and 0 otherwise (setSpeakingAmplitude / setStopSpeaking).
    /// Returns the trigger to play when the step changes to another one than
    /// off; going quiet plays nothing.
    pub fn update(&mut self, speaking: bool, level_now: f32) -> Option<&'static str> {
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

    #[test]
    fn a_trigger_plays_only_when_the_step_changes() {
        let mut g = VoiceGesticulation::default();
        // the first low reading: the constructor's level is already low
        assert_eq!(g.update(true, 0.35), None);
        assert_eq!(g.update(true, 0.5), Some("/voicelevel2"));
        assert_eq!(g.update(true, 0.55), None);
        assert_eq!(g.update(true, 0.62), Some("/voicelevel3"));
        assert_eq!(g.update(true, 0.33), Some("/voicelevel1"));
        // going quiet plays nothing, speaking again plays the step anew
        assert_eq!(g.update(false, 0.0), None);
        assert_eq!(g.update(false, 0.0), None);
        assert_eq!(g.update(true, 0.35), Some("/voicelevel1"));
    }

    #[test]
    fn a_level_while_not_speaking_counts_as_silence() {
        let mut g = VoiceGesticulation::default();
        assert_eq!(g.update(false, 0.9), None);
        assert_eq!(g.update(true, 0.9), Some("/voicelevel3"));
        assert_eq!(g.update(false, 0.9), None);
        assert_eq!(g.update(true, 0.9), Some("/voicelevel3"));
    }
}
