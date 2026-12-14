//! The sounds of the game. Its sounds are short 8-bit recordings in the game
//! file; the engine starts them on channels with a volume and a side, and
//! moves both as the player turns. They are mixed here into the stereo the
//! viewer's audio output takes.

use crate::wire::SAMPLE_RATE;
use std::collections::HashMap;
use std::sync::Arc;

/// The engine plays eight at most (`snd_channels`).
const CHANNELS: usize = 16;
/// A sound at full volume leaves room for the others.
const HEADROOM: f32 = 0.5;

struct Sound {
    rate: f32,
    /// -1 to 1.
    samples: Vec<f32>,
}

struct Voice {
    sound: Arc<Sound>,
    /// In samples of the sound.
    at: f64,
    left: f32,
    right: f32,
}

#[derive(Default)]
pub struct Mixer {
    sounds: HashMap<i32, Option<Arc<Sound>>>,
    voices: [Option<Voice>; CHANNELS],
}

/// A sound lump: the format 3, the rate, the number of samples, then the
/// samples with 16 of padding at each end that are not played.
fn parse(lump: &[u8]) -> Option<Sound> {
    let (head, body) = lump.split_first_chunk::<8>()?;
    let rate = u16::from_le_bytes([head[2], head[3]]);
    let length = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if head[..2] != [3, 0] || rate == 0 || length <= 32 || length > body.len() {
        return None;
    }
    Some(Sound {
        rate: f32::from(rate),
        samples: body[16..length - 16].iter().map(|s| (f32::from(*s) - 128.0) / 128.0).collect(),
    })
}

/// Volume 0 to 127, side 0 (left) to 254 (right), as the engine gives them.
fn gains(volume: i32, side: i32) -> (f32, f32) {
    let volume = volume.clamp(0, 127) as f32 / 127.0 * HEADROOM;
    let side = side.clamp(0, 254) as f32 / 254.0;
    (volume * (1.0 - side), volume * side)
}

impl Mixer {
    pub fn knows(&self, id: i32) -> bool {
        self.sounds.contains_key(&id)
    }

    /// A lump that is no sound is kept as silence: not asked for again.
    pub fn load(&mut self, id: i32, lump: &[u8]) {
        self.sounds.insert(id, parse(lump).map(Arc::new));
    }

    pub fn start(&mut self, id: i32, channel: i32, volume: i32, side: i32) {
        let Some(voice) = self.voice(channel) else { return };
        *voice = None;
        let Some(Some(sound)) = self.sounds.get(&id) else { return };
        let (left, right) = gains(volume, side);
        let new = Voice {
            sound: sound.clone(),
            at: 0.0,
            left,
            right,
        };
        if let Some(voice) = self.voice(channel) {
            *voice = Some(new);
        }
    }

    pub fn adjust(&mut self, channel: i32, volume: i32, side: i32) {
        if let Some(Some(voice)) = self.voice(channel) {
            (voice.left, voice.right) = gains(volume, side);
        }
    }

    pub fn stop(&mut self, channel: i32) {
        if let Some(voice) = self.voice(channel) {
            *voice = None;
        }
    }

    pub fn playing(&self, channel: i32) -> bool {
        usize::try_from(channel)
            .ok()
            .and_then(|c| self.voices.get(c))
            .is_some_and(Option::is_some)
    }

    fn voice(&mut self, channel: i32) -> Option<&mut Option<Voice>> {
        self.voices.get_mut(usize::try_from(channel).ok()?)
    }

    /// The next `frames` of stereo, interleaved.
    pub fn render(&mut self, frames: usize) -> Vec<i16> {
        let mut mix = vec![0.0f32; frames * 2];
        for slot in &mut self.voices {
            let Some(voice) = slot else { continue };
            let step = f64::from(voice.sound.rate) / f64::from(SAMPLE_RATE);
            for out in mix.as_chunks_mut::<2>().0 {
                let i = voice.at as usize;
                let Some(&a) = voice.sound.samples.get(i) else { break };
                let b = voice.sound.samples.get(i + 1).copied().unwrap_or(0.0);
                let s = a + (b - a) * voice.at.fract() as f32;
                out[0] += s * voice.left;
                out[1] += s * voice.right;
                voice.at += step;
            }
            if voice.at as usize >= voice.sound.samples.len() {
                *slot = None;
            }
        }
        mix.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lump(rate: u16, samples: &[u8]) -> Vec<u8> {
        let mut out = vec![3, 0];
        out.extend(rate.to_le_bytes());
        out.extend((samples.len() as u32 + 32).to_le_bytes());
        out.extend([128; 16]);
        out.extend(samples);
        out.extend([128; 16]);
        out
    }

    #[test]
    fn a_sound_plays_on_its_side_then_frees_its_channel() {
        let mut mixer = Mixer::default();
        mixer.load(5, &lump(SAMPLE_RATE as u16, &[255; 100]));
        assert!(mixer.knows(5));
        mixer.start(5, 2, 127, 0);
        assert!(mixer.playing(2) && !mixer.playing(1));
        let out = mixer.render(50);
        assert!(out[0] > 10_000 && out[1] == 0, "all on the left: {:?}", &out[..2]);
        mixer.adjust(2, 127, 254);
        let out = mixer.render(60);
        assert!(out[0] == 0 && out[1] > 10_000, "then on the right");
        assert_eq!(out[119], 0, "silent past its end");
        assert!(!mixer.playing(2));
    }

    #[test]
    fn what_is_no_sound_stays_silent() {
        let mut mixer = Mixer::default();
        let mut wrong_length = lump(11_025, &[255; 4]);
        wrong_length[4] = 200;
        for (id, bytes) in [vec![], vec![1; 7], vec![0; 64], wrong_length, lump(0, &[255; 4])]
            .iter()
            .enumerate()
        {
            mixer.load(id as i32, bytes);
            mixer.start(id as i32, 0, 127, 127);
            assert!(mixer.knows(id as i32) && !mixer.playing(0), "lump {id}");
        }
        // channels the engine never names, and a sound it never loaded
        mixer.start(99, 0, 127, 127);
        mixer.start(0, -1, 127, 127);
        mixer.stop(400);
        assert!(mixer.render(8).iter().all(|s| *s == 0));
    }
}
