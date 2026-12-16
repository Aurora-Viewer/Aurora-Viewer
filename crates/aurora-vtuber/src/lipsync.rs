//! The mouth from the voice: the microphone's sound (`aurora_audio`'s
//! capture, read here only: nothing is recorded, kept or sent) gives how
//! open the mouth is and which mouth shape it makes, so a quiet talker
//! still looks like they talk.
//!
//! Every 10 ms, over the last 1024 samples (21 ms at 48 kHz):
//!
//! - **How open**: the loudness between the room's quiet and the speaker's
//!   own recent talking level, so it suits any microphone. The quiet never
//!   counts below a real room's (-72 dB): a microphone that sends true
//!   digital silence between words (a gate, noise suppression) once made
//!   every word look like a shout.
//! - **Which shape**: the sound's MFCC fingerprint (the mel cepstrum, the
//!   usual measure of speech sounds) compared with the speaker's own five
//!   vowels, recorded once ("Teach it my voice"): the method of uLipSync
//!   (hecomi, MIT), written here afresh. Without that recording, where the
//!   energy sits in the spectrum gives a rougher guess.
//! - **Closed lips**: a hum low in the spectrum ("m", "n") or a voice cut
//!   short ("b", "p") closes them; hiss ("s", "f") keeps the jaw nearly shut.

use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, TAU};

/// The sample rate the analysis expects: the microphone capture's (48 kHz
/// mono, `aurora_audio::CAPTURE_SAMPLE_RATE`).
pub const SAMPLE_RATE: u32 = 48_000;
const CAPTURE_SAMPLE_RATE: u32 = SAMPLE_RATE;

const WINDOW: usize = 1024;
const HOP: usize = (CAPTURE_SAMPLE_RATE as usize) / 100;
/// MFCC coefficients kept (the first, the loudness, left out).
pub const COEFFICIENTS: usize = 12;
const FILTERS: usize = 24;
/// The quietest a room is taken to be, dBFS.
const LOWEST_FLOOR: f32 = -72.0;

/// The five vowels the voice is taught, in order: the classic mouth set.
pub const VOWELS: [&str; 5] = ["a", "i", "u", "e", "o"];

/// The mouth the voice makes, each 0..1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mouth {
    pub jaw: f32,
    /// Lips stretched ("ee", "eh").
    pub wide: f32,
    /// Lips rounded ("oo", "oh").
    pub round: f32,
    /// Lips pressed together ("m", "b", "p").
    pub close: f32,
}

/// Each vowel's mouth, fully voiced.
const VOWEL_MOUTHS: [Mouth; 5] = [
    // a: open
    Mouth {
        jaw: 1.0,
        wide: 0.1,
        round: 0.0,
        close: 0.0,
    },
    // i (ee): nearly closed, stretched
    Mouth {
        jaw: 0.2,
        wide: 1.0,
        round: 0.0,
        close: 0.0,
    },
    // u (oo): small, rounded forward
    Mouth {
        jaw: 0.25,
        wide: 0.0,
        round: 1.0,
        close: 0.0,
    },
    // e (eh): half open, a little stretched
    Mouth {
        jaw: 0.55,
        wide: 0.6,
        round: 0.0,
        close: 0.0,
    },
    // o (oh): open, rounded
    Mouth {
        jaw: 0.7,
        wide: 0.0,
        round: 0.65,
        close: 0.0,
    },
];

/// A speaker's five vowels, as their MFCC fingerprints (saved).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceProfile {
    /// The microphone they were recorded with.
    pub microphone: String,
    pub vowels: Vec<Vec<f32>>,
}

impl VoiceProfile {
    fn usable(&self) -> bool {
        self.vowels.len() == VOWELS.len()
            && self
                .vowels
                .iter()
                .all(|v| v.len() == COEFFICIENTS && v.iter().all(|x| x.is_finite()))
    }
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let (dot, na, nb) = a
        .iter()
        .zip(b)
        .fold((0.0, 0.0, 0.0), |(d, x, y), (p, q)| (d + p * q, x + p * p, y + q * q));
    dot / (na.sqrt() * nb.sqrt()).max(1e-9)
}

/// The mel filters over the FFT's bins: (first, peak, last) bin of each.
fn filters() -> Vec<(usize, usize, usize)> {
    let hz = CAPTURE_SAMPLE_RATE as f32 / WINDOW as f32;
    let mel = |f: f32| 2595.0 * (1.0 + f / 700.0).log10();
    let unmel = |m: f32| 700.0 * (10f32.powf(m / 2595.0) - 1.0);
    let (lo, hi) = (mel(80.0), mel(7600.0));
    let edges: Vec<usize> = (0..FILTERS + 2)
        .map(|i| (unmel(lo + (hi - lo) * i as f32 / (FILTERS + 1) as f32) / hz).round() as usize)
        .collect();
    edges.windows(3).map(|w| (w[0], w[1].max(w[0] + 1), w[2].max(w[1] + 2))).collect()
}

/// The sound's analysis: pure, fed with samples.
pub struct Analysis {
    ring: Vec<f32>,
    at: usize,
    since_hop: usize,
    filters: Vec<(usize, usize, usize)>,
    /// The room's quiet, dB: follows the quiet down at once (never below a
    /// real room's), rises slowly.
    floor: f32,
    /// The speaker's recent talking level, dB: up at once, down slowly.
    peak: f32,
    /// Multiplies how far a sound opens the mouth (the window's slider).
    pub sensitivity: f32,
    pub profile: Option<VoiceProfile>,
    /// The last 10 ms's fingerprint.
    pub mfcc: [f32; COEFFICIENTS],
    /// Fingerprints gathered for a vowel being taught.
    pub recording: Option<Vec<[f32; COEFFICIENTS]>>,
    pub mouth: Mouth,
    /// How loud, 0..1, for the window's meter.
    pub level: f32,
    /// How long a hum has lasted, seconds ("m", "n" are held).
    humming: f32,
}

impl Default for Analysis {
    fn default() -> Self {
        Self {
            ring: vec![0.0; WINDOW],
            at: 0,
            since_hop: 0,
            filters: filters(),
            floor: -60.0,
            peak: -30.0,
            sensitivity: 1.0,
            profile: None,
            mfcc: [0.0; COEFFICIENTS],
            recording: None,
            mouth: Mouth::default(),
            level: 0.0,
            humming: 0.0,
        }
    }
}

impl Analysis {
    /// Samples at the capture's rate (48 kHz mono).
    pub fn push(&mut self, samples: &[f32]) {
        for &s in samples {
            self.ring[self.at] = s;
            self.at = (self.at + 1) % WINDOW;
            self.since_hop += 1;
            if self.since_hop >= HOP {
                self.since_hop = 0;
                self.hop();
            }
        }
    }

    /// The vowel being taught: its mean fingerprint, from the frames loud
    /// enough to be voice.
    pub fn take_recording(&mut self) -> Option<Vec<f32>> {
        let frames = self.recording.take()?;
        if frames.len() < 20 {
            return None;
        }
        let mut mean = vec![0.0; COEFFICIENTS];
        for f in &frames {
            for (m, v) in mean.iter_mut().zip(f) {
                *m += v / frames.len() as f32;
            }
        }
        Some(mean)
    }

    fn hop(&mut self) {
        let dt = HOP as f32 / CAPTURE_SAMPLE_RATE as f32;
        // the window in order, oldest first
        let mut re: Vec<f32> = (0..WINDOW).map(|i| self.ring[(self.at + i) % WINDOW]).collect();
        let rms = (re.iter().map(|s| s * s).sum::<f32>() / WINDOW as f32).sqrt();
        let db = 20.0 * (rms + 1e-9).log10();
        // the quiet: never below a real room's, whatever the microphone sends
        let quiet = db.max(LOWEST_FLOOR);
        if quiet < self.floor {
            self.floor = quiet;
        } else {
            // about 3 dB a second upward: a steady fan becomes the floor,
            // a sentence does not
            self.floor += 3.0 * dt;
        }
        // the talking level: the loudest lately, sinking 2 dB a second, and
        // always well above the quiet
        self.peak = if db > self.peak { db } else { self.peak - 2.0 * dt };
        self.peak = self.peak.max(self.floor + 20.0);
        let span = (self.peak - self.floor - 6.0).max(14.0);
        let level = ((db - self.floor - 6.0) / span * self.sensitivity.clamp(0.2, 4.0)).clamp(0.0, 1.0);
        self.level = level;

        // two spectra under a Hann window: as heard (where the energy sits)
        // and pre-emphasised for the fingerprint (speech's high formants
        // weigh as much as its low ones there)
        let hann = |i: usize| 0.5 - 0.5 * (TAU * i as f32 / WINDOW as f32).cos();
        let mut heard: Vec<f32> = re.iter().enumerate().map(|(i, s)| s * hann(i)).collect();
        let mut last = 0.0;
        for (i, s) in re.iter_mut().enumerate() {
            let x = *s;
            *s = (x - 0.97 * last) * hann(i);
            last = x;
        }
        let spectrum = |re: &mut Vec<f32>| {
            let mut im = vec![0.0; WINDOW];
            fft(re, &mut im);
            (0..=WINDOW / 2).map(|k| re[k] * re[k] + im[k] * im[k]).collect::<Vec<f32>>()
        };
        let power = spectrum(&mut re);
        let heard = spectrum(&mut heard);
        // the mel cepstrum
        let energies: Vec<f32> = self
            .filters
            .iter()
            .map(|&(a, b, c)| {
                let mut e = 0.0;
                for (k, p) in power.iter().enumerate().take(c.min(WINDOW / 2) + 1).skip(a) {
                    let w = if k <= b {
                        (k - a) as f32 / (b - a) as f32
                    } else {
                        (c - k) as f32 / (c - b) as f32
                    };
                    e += p * w.max(0.0);
                }
                (e + 1e-10).ln()
            })
            .collect();
        for (n, c) in self.mfcc.iter_mut().enumerate() {
            let n = n + 1;
            *c = energies
                .iter()
                .enumerate()
                .map(|(m, e)| e * (PI * n as f32 * (m as f32 + 0.5) / FILTERS as f32).cos())
                .sum();
        }
        if level > 0.2
            && let Some(frames) = &mut self.recording
        {
            frames.push(self.mfcc);
        }

        let hz = CAPTURE_SAMPLE_RATE as f32 / WINDOW as f32;
        let band = |lo: f32, hi: f32| -> f32 {
            let (a, b) = ((lo / hz) as usize, ((hi / hz) as usize).min(WINDOW / 2));
            heard[a..b].iter().sum::<f32>()
        };
        let (hum, low, mid, high, hiss) = (
            band(80.0, 300.0),
            band(300.0, 900.0),
            band(900.0, 1500.0),
            band(1500.0, 3200.0),
            band(4000.0, 9000.0),
        );
        let voiced = (low + mid + high).max(1e-12);
        let hiss_share = hiss / (voiced + hiss);
        let hum_share = hum / (hum + voiced);

        // the shape: the speaker's own vowels when taught, else a rough
        // guess from where the energy sits
        let shape = match self.profile.as_ref().filter(|p| p.usable()) {
            Some(profile) => {
                let sims: Vec<f32> = profile.vowels.iter().map(|v| cosine(&self.mfcc, v)).collect();
                let best = sims.iter().copied().fold(f32::MIN, f32::max);
                let weights: Vec<f32> = sims.iter().map(|s| ((s - best) * 14.0).exp()).collect();
                let total: f32 = weights.iter().sum();
                let mut m = Mouth::default();
                for (w, v) in weights.iter().zip(VOWEL_MOUTHS) {
                    let k = w / total;
                    m.jaw += v.jaw * k;
                    m.wide += v.wide * k;
                    m.round += v.round * k;
                }
                m
            }
            None => {
                let (low_share, high_share) = (low / voiced, high / voiced);
                Mouth {
                    jaw: 0.35 + 0.65 * ((low_share - 0.3) / 0.5).clamp(0.0, 1.0),
                    wide: ((high_share - 0.2) * 3.0).clamp(0.0, 1.0),
                    // a low voice keeps little energy high on every vowel:
                    // only a clear "oo"/"oh" rounds the lips, and not fully
                    round: 0.6 * ((0.12 - high_share) * 8.0).clamp(0.0, 1.0) * ((low_share - 0.5) * 3.0).clamp(0.0, 1.0),
                    close: 0.0,
                }
            }
        };
        // closed lips: a hum ("m", "n") is nearly all low pitch with almost
        // nothing above it, softer than a vowel, and held. A low voice puts
        // most of its vowels low too (a man's often three quarters), so only
        // the clearest hum, held a moment, closes them; a pause between
        // syllables does not
        let hum_like = level > 0.08 && level < 0.75 && hum_share > 0.95 && hiss_share < 0.05;
        self.humming = if hum_like { self.humming + dt } else { 0.0 };
        let hum_closed = ((self.humming - 0.04) / 0.05).clamp(0.0, 1.0);
        let target = if level <= 0.03 {
            Mouth::default()
        } else {
            // talking opens the mouth partway; only loud speech opens it far
            let open = 0.75 * level.powf(1.5) * (1.0 - 0.75 * hiss_share) * (1.0 - 0.85 * hum_closed);
            Mouth {
                jaw: shape.jaw * open,
                wide: shape.wide * level,
                round: shape.round * level,
                close: hum_closed,
            }
        };
        // opens fast, closes a little slower: a mouth between syllables
        let ease = |now: f32, to: f32, open: f32, close: f32| {
            let tau = if to > now { open } else { close };
            now + (to - now) * (1.0 - (-dt / tau).exp())
        };
        self.mouth = Mouth {
            jaw: ease(self.mouth.jaw, target.jaw, 0.03, 0.08),
            wide: ease(self.mouth.wide, target.wide, 0.05, 0.1),
            round: ease(self.mouth.round, target.round, 0.05, 0.1),
            close: ease(self.mouth.close, target.close, 0.02, 0.06),
        };
    }
}

/// In-place radix-2 FFT (the length a power of two).
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -TAU / len as f32;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (angle * k as f32).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

/// The microphone and its analysis, while VTuber mode listens.
#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freqs: &[f32], amp: f32, seconds: f32) -> Vec<f32> {
        let n = (CAPTURE_SAMPLE_RATE as f32 * seconds) as usize;
        (0..n)
            .map(|i| {
                let t = i as f32 / CAPTURE_SAMPLE_RATE as f32;
                freqs.iter().map(|f| (TAU * f * t).sin()).sum::<f32>() * amp / freqs.len() as f32
            })
            .collect()
    }

    fn quiet(a: &mut Analysis) {
        // the room's own hush first, for the floor
        let hush: Vec<f32> = (0..CAPTURE_SAMPLE_RATE)
            .map(|i| ((i * 7919 % 1000) as f32 / 1000.0 - 0.5) * 0.002)
            .collect();
        a.push(&hush);
    }

    const AH: [f32; 2] = [700.0, 1100.0];
    const EE: [f32; 3] = [300.0, 2400.0, 2900.0];
    const OO: [f32; 2] = [320.0, 800.0];

    #[test]
    fn silence_keeps_the_mouth_shut() {
        let mut a = Analysis::default();
        quiet(&mut a);
        assert!(a.mouth.jaw < 0.02, "{:?}", a.mouth);
    }

    #[test]
    fn digital_silence_between_words_does_not_make_every_word_a_shout() {
        // a gated microphone: true zeros, then ordinary speech
        let mut a = Analysis::default();
        a.push(&vec![0.0; CAPTURE_SAMPLE_RATE as usize]);
        a.push(&tone(&AH, 0.4, 0.5));
        let loud = a.mouth.jaw;
        // the same speech, quieter: it opens less, not as much
        let mut b = Analysis::default();
        b.push(&vec![0.0; CAPTURE_SAMPLE_RATE as usize]);
        b.push(&tone(&AH, 0.4, 0.5));
        b.push(&tone(&AH, 0.04, 0.5));
        assert!(b.mouth.jaw < loud * 0.6, "loud {loud}, quiet {}", b.mouth.jaw);
        assert!(loud <= 0.75, "talking never opens it all the way: {loud}");
    }

    #[test]
    fn an_open_vowel_opens_the_jaw_and_a_bright_one_stretches_the_lips() {
        let mut ah = Analysis::default();
        quiet(&mut ah);
        ah.push(&tone(&AH, 0.4, 0.4));
        assert!(ah.mouth.jaw > 0.3, "ah: {:?}", ah.mouth);
        let mut ee = Analysis::default();
        quiet(&mut ee);
        ee.push(&tone(&EE, 0.4, 0.4));
        assert!(ee.mouth.wide > ee.mouth.round && ee.mouth.wide > 0.2, "ee: {:?}", ee.mouth);
        assert!(ee.mouth.jaw < ah.mouth.jaw);
    }

    #[test]
    fn a_taught_voice_tells_its_vowels_apart() {
        // teach "a", "i", "u", "e", "o" with distinct sounds, then listen
        let sounds: [&[f32]; 5] = [&AH, &EE, &OO, &[500.0, 1800.0], &[500.0, 900.0]];
        let mut a = Analysis::default();
        quiet(&mut a);
        let mut vowels = Vec::new();
        for s in sounds {
            a.recording = Some(Vec::new());
            a.push(&tone(s, 0.4, 0.8));
            vowels.push(a.take_recording().expect("enough voice"));
            a.push(&vec![0.0; CAPTURE_SAMPLE_RATE as usize / 4]);
        }
        a.profile = Some(VoiceProfile {
            microphone: String::new(),
            vowels,
        });
        a.push(&tone(&EE, 0.4, 0.4));
        let ee = a.mouth;
        a.push(&vec![0.0; CAPTURE_SAMPLE_RATE as usize / 4]);
        a.push(&tone(&OO, 0.4, 0.4));
        let oo = a.mouth;
        assert!(ee.wide > 0.5 && ee.round < 0.2, "ee: {ee:?}");
        assert!(oo.round > 0.5 && oo.wide < 0.2, "oo: {oo:?}");
    }

    #[test]
    fn a_hiss_barely_opens_the_jaw() {
        let mut s = Analysis::default();
        quiet(&mut s);
        s.push(&tone(&[5000.0, 6200.0, 7400.0], 0.4, 0.4));
        let mut ah = Analysis::default();
        quiet(&mut ah);
        ah.push(&tone(&AH, 0.4, 0.4));
        assert!(s.mouth.jaw < ah.mouth.jaw * 0.6, "s {:?} ah {:?}", s.mouth, ah.mouth);
    }

    #[test]
    fn a_held_soft_hum_closes_the_lips() {
        // talking first sets the voice's level; an "mmm" is softer
        let mut m = Analysis::default();
        quiet(&mut m);
        m.push(&tone(&AH, 0.4, 0.5));
        m.push(&tone(&[140.0, 210.0], 0.05, 0.4));
        assert!(m.mouth.close > 0.5 && m.mouth.jaw < 0.15, "m: {:?}", m.mouth);
    }

    #[test]
    fn a_low_voice_s_vowels_do_not_close_the_lips() {
        // a deep "ah": the pitch strong and low, the formants above it
        let mut a = Analysis::default();
        quiet(&mut a);
        a.push(&tone(&[110.0, 220.0, 330.0, 700.0, 1100.0], 0.4, 0.6));
        assert!(a.mouth.close < 0.1 && a.mouth.jaw > 0.2, "{:?}", a.mouth);
    }

    #[test]
    fn the_mouth_closes_when_the_voice_stops() {
        let mut a = Analysis::default();
        quiet(&mut a);
        a.push(&tone(&AH, 0.4, 0.3));
        assert!(a.mouth.jaw > 0.2);
        a.push(&vec![0.0; CAPTURE_SAMPLE_RATE as usize / 2]);
        assert!(a.mouth.jaw < 0.05, "{:?}", a.mouth);
    }

    #[test]
    fn the_fft_finds_a_tone_s_bin() {
        let mut re: Vec<f32> = (0..64).map(|i| (TAU * 8.0 * i as f32 / 64.0).cos()).collect();
        let mut im = vec![0.0; 64];
        fft(&mut re, &mut im);
        let peak = (0..32).max_by(|a, b| (re[*a].abs()).total_cmp(&re[*b].abs())).expect("bin");
        assert_eq!(peak, 8);
    }
}
