//! Non-destructive sound edits. PCM preparation remains on import workers;
//! the frame thread draws only the cached amplitude envelope.
use super::*;
use rayon::prelude::*;
use std::{ops::Range, time::Instant};

pub const RATE: u32 = 44100;
/// The loudest a sound may go up: as loud as its file, never louder (human
/// decision, 2026-12-03: a boost would make sounds louder than the file
/// their creator made). The volume only turns a sound down.
pub const MAX_GAIN: f32 = 1.0;
pub const SOURCE_LIMIT: u32 = 600;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub gain: f32,
    pub start: f32,
    pub end: Option<f32>,
    pub segment: Option<f32>,
    /// Frozen queue index; the editor and audition use the whole selection.
    pub piece: Option<usize>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            gain: 1.0,
            start: 0.0,
            end: None,
            segment: None,
            piece: None,
        }
    }
}
impl Options {
    fn selection(self, sound: &Sound) -> Result<Range<usize>, String> {
        self.selection_in(sound.mono.len())
    }
    /// The part kept of `len` samples, in samples.
    fn selection_in(self, len: usize) -> Result<Range<usize>, String> {
        let duration = len as f32 / RATE as f32;
        let end = self.end.unwrap_or(duration);
        if !self.gain.is_finite()
            || !(0.0..=MAX_GAIN).contains(&self.gain)
            || !self.start.is_finite()
            || !end.is_finite()
            || self.start < 0.0
            || end <= self.start
            || end > duration + 0.0001
        {
            return Err(aurora_i18n::tr!("import-sound-edit-invalid").into());
        }
        let start = (self.start * RATE as f32).round() as usize;
        let end = ((end * RATE as f32).round() as usize).min(len);
        if start >= end {
            return Err(aurora_i18n::tr!("import-sound-edit-invalid").into());
        }
        Ok(start..end)
    }
    fn chunk(self) -> Result<Option<usize>, String> {
        match self.segment {
            Some(seconds) if seconds.is_finite() && (0.1..=60.0).contains(&seconds) => {
                Ok(Some((f64::from(seconds) * f64::from(RATE)).floor() as usize))
            }
            Some(_) => Err(aurora_i18n::tr!("import-sound-edit-invalid").into()),
            None => Ok(None),
        }
    }
    /// Each piece's samples of a sound of `len` samples, as the upload cuts
    /// them: the part kept, every `segment` seconds, the last shorter.
    pub fn piece_ranges(self, len: usize) -> Result<Vec<Range<usize>>, String> {
        let range = self.selection_in(len)?;
        let Some(chunk) = self.chunk()?.filter(|chunk| *chunk > 0) else {
            return Ok(vec![range]);
        };
        Ok(range
            .clone()
            .step_by(chunk)
            .map(|start| start..(start + chunk).min(range.end))
            .collect())
    }
    /// How many samples the part kept of a sound of `len` samples holds.
    pub fn kept_samples(self, len: usize) -> Option<usize> {
        self.selection_in(len).ok().map(|range| range.len())
    }
    pub fn pieces(self, sound: &Sound) -> Result<usize, String> {
        let range = self.selection(sound)?;
        Ok(self.chunk()?.map_or(1, |chunk| range.len().div_ceil(chunk)))
    }
    pub fn range(self, sound: &Sound) -> Result<Range<usize>, String> {
        let range = self.selection(sound)?;
        let Some(index) = self.piece else { return Ok(range) };
        let chunk = self.chunk()?.unwrap_or(range.len());
        let start = index.checked_mul(chunk).and_then(|offset| range.start.checked_add(offset));
        let Some(start) = start.filter(|start| *start < range.end) else {
            return Err(aurora_i18n::tr!("import-sound-edit-invalid").into());
        };
        Ok(start..start.saturating_add(chunk).min(range.end))
    }
    pub fn importable(self, sound: &Sound, limit: u32) -> bool {
        self.selection(sound).is_ok_and(|range| {
            self.chunk()
                .is_ok_and(|chunk| chunk.map_or(range.len(), |chunk| chunk.min(range.len())) <= limit as usize * RATE as usize)
        })
    }
    pub fn duration(self, sound: &Sound) -> f32 {
        self.range(sound).map_or(0.0, |range| range.len() as f32 / RATE as f32)
    }
    pub fn render(self, sound: &Sound) -> Result<Sound, String> {
        let range = self.range(sound)?;
        Ok(Sound {
            source_channels: sound.source_channels,
            source_bits: sound.source_bits,
            mono: sound.mono[range]
                .iter()
                .map(|sample| (sample * self.gain).clamp(-1.0, 1.0))
                .collect(),
        })
    }
}

#[derive(Default)]
pub struct Editor {
    pub options: Options,
    pub peaks: Arc<[f32]>,
    pub preparing: bool,
    pub seek_drag: Option<f32>,
    audition: Option<Audition>,
    /// Acknowledged pieces of the last confirmed edit, retained across retry.
    pub completed: std::collections::HashSet<usize>,
    pub completed_options: Options,
    /// The piece the preview plays and shows, when cut; None plays the
    /// whole part kept. Only the preview: the upload takes every piece.
    pub preview_piece: Option<usize>,
    /// The preview plays over and over (the preview's loop button).
    pub looping: bool,
    /// Where the next preview starts, in seconds from the start of what it
    /// plays (a click on the wave while it is silent).
    pub start_at: Option<f32>,
    /// The sound's spectrum, `SPECTRUM_FRAMES` columns of `SPECTRUM_BANDS`
    /// levels (0 to 1), low bands first: the preview's Spectrum view.
    pub spectrum: Arc<[f32]>,
}

struct Audition {
    clip: aurora_audio::SoundClip,
    started: Instant,
    offset: f32,
    duration: f32,
}

impl Editor {
    pub fn new(source: Option<&Source>) -> Self {
        let peaks = if let Some(Source::Sound(sound)) = source {
            let chunk = sound.mono.len().div_ceil(1024).max(1);
            sound
                .mono
                .chunks(chunk)
                .map(|samples| samples.iter().map(|value| value.abs()).fold(0.0_f32, f32::max))
                .collect()
        } else {
            Vec::new()
        };
        let spectrum = if let Some(Source::Sound(sound)) = source {
            spectrum(&sound.mono)
        } else {
            Vec::new()
        };
        Self {
            peaks: peaks.into(),
            spectrum: spectrum.into(),
            ..Default::default()
        }
    }
    /// The options the preview plays: the piece shown, or the whole part
    /// kept (a piece past the last one plays the whole).
    pub fn preview_options(&self, sound: &Sound) -> Options {
        let count = self.options.pieces(sound).unwrap_or(1);
        let piece = self
            .preview_piece
            .filter(|piece| self.options.segment.is_some() && *piece < count)
            .or(self.options.piece);
        Options { piece, ..self.options }
    }
    /// Starts the audition of `clip`, `duration` long, from `start_at` when
    /// one was asked for: the clip to hand to the audio engine.
    pub fn start(&mut self, clip: aurora_audio::SoundClip, duration: f32) -> aurora_audio::SoundClip {
        self.preparing = false;
        let offset = self
            .start_at
            .take()
            .filter(|offset| offset.is_finite() && *offset > 0.0 && *offset < duration)
            .unwrap_or(0.0);
        let played = if offset > 0.0 {
            clip.rotated(offset / duration)
        } else {
            clip.clone()
        };
        self.audition = Some(Audition {
            clip,
            started: Instant::now(),
            offset,
            duration,
        });
        played
    }
    pub fn stop(&mut self) {
        self.audition = None;
        self.preparing = false;
        self.seek_drag = None;
    }
    pub fn position(&self) -> Option<f32> {
        let audition = self.audition.as_ref()?;
        let position = audition.offset + audition.started.elapsed().as_secs_f32();
        if self.looping && audition.duration > 0.0 {
            return Some(position % audition.duration);
        }
        (position < audition.duration).then_some(position)
    }
    /// Starts a one-shot voice at a selection-relative time using shared PCM.
    pub fn seek(&mut self, position: f32) -> Option<aurora_audio::SoundClip> {
        let looping = self.looping;
        let audition = self.audition.as_mut()?;
        // repeating, the end is the start again; a one-shot stops there
        let position = if looping && position.is_finite() && audition.duration > 0.0 {
            position.rem_euclid(audition.duration)
        } else {
            position
        };
        if !position.is_finite() || position >= audition.duration {
            self.stop();
            return None;
        }
        audition.offset = position.max(0.0);
        audition.started = Instant::now();
        Some(audition.clip.rotated(audition.offset / audition.duration))
    }
    pub fn pending(&self, sound: &Sound) -> Result<usize, String> {
        let count = self.options.pieces(sound)?;
        Ok(count
            - if self.completed_options == self.options {
                self.completed.len().min(count)
            } else {
                0
            })
    }
}

/// The spectrum's columns over the whole sound, and its bands.
pub const SPECTRUM_FRAMES: usize = 200;
pub const SPECTRUM_BANDS: usize = 48;
/// The window of each column, and the bands' span in Hz.
const SPECTRUM_WINDOW: usize = 1024;
const SPECTRUM_LOW: f32 = 40.0;
const SPECTRUM_HIGH: f32 = 16_000.0;

/// The level of each band, frame after frame (`SPECTRUM_FRAMES` ×
/// `SPECTRUM_BANDS`, low bands first): the loudest bin of a Hann-windowed
/// FFT in log-spaced bands from 40 Hz to 16 kHz, from -50 dB to +20 dB
/// mapped to 0..1. The frames are spread over the sound whatever its
/// length, so the cost is fixed (about 200 FFTs of 1024 points).
pub fn spectrum(mono: &[f32]) -> Vec<f32> {
    const N: usize = SPECTRUM_WINDOW;
    let mut out = Vec::with_capacity(SPECTRUM_FRAMES * SPECTRUM_BANDS);
    if mono.is_empty() {
        return out;
    }
    let window: Vec<f32> = (0..N)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos())
        .collect();
    let band_hz = |band: f32| SPECTRUM_LOW * (SPECTRUM_HIGH / SPECTRUM_LOW).powf(band / (SPECTRUM_BANDS - 1) as f32);
    let bins: Vec<(usize, usize)> = (0..SPECTRUM_BANDS)
        .map(|band| {
            let bin = |hz: f32| (hz / RATE as f32 * N as f32) as usize;
            let low = bin(band_hz(band as f32 - 0.5)).max(1);
            let high = (bin(band_hz(band as f32 + 0.5)) + 1).max(low + 1).min(N / 2);
            (low.min(high - 1), high)
        })
        .collect();
    // a full-scale sine's peak bin: levels in dB under full scale
    let gain = window.iter().sum::<f32>() * 0.5;
    let span = mono.len().saturating_sub(N);
    let start_of = |frame: usize| frame * span / (SPECTRUM_FRAMES - 1).max(1);
    // each column the loudest of the windows over its stretch (the first
    // window at the start, the last one ending at the end), up to
    // `PER_FRAME` of them spread over a long stretch; columns in parallel
    const PER_FRAME: usize = 8;
    let columns: Vec<Vec<f32>> = (0..SPECTRUM_FRAMES)
        .into_par_iter()
        .map(|frame| {
            let at = start_of(frame);
            let stretch = if frame + 1 < SPECTRUM_FRAMES { start_of(frame + 1) - at } else { 0 };
            let step = N.max(stretch.div_ceil(PER_FRAME));
            let mut power = vec![0.0_f32; bins.len()];
            let (mut re, mut im) = (vec![0.0_f32; N], vec![0.0_f32; N]);
            let mut from = at;
            loop {
                for i in 0..N {
                    re[i] = mono.get(from + i).copied().unwrap_or(0.0) * window[i];
                    im[i] = 0.0;
                }
                fft(&mut re, &mut im);
                for (band, &(low, high)) in bins.iter().enumerate() {
                    let peak = (low..high).map(|bin| re[bin] * re[bin] + im[bin] * im[bin]).fold(0.0_f32, f32::max);
                    power[band] = power[band].max(peak);
                }
                from += step;
                if from >= at + stretch.max(1) {
                    break;
                }
            }
            power
                .iter()
                .map(|power| {
                    let db = 20.0 * (power.sqrt() / gain + 1e-7).log10();
                    ((db + 70.0) / 70.0).clamp(0.0, 1.0)
                })
                .collect()
        })
        .collect();
    out.extend(columns.into_iter().flatten());
    out
}

/// An in-place radix-2 FFT; `re.len()` is a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -std::f32::consts::TAU / len as f32;
        let (w_im, w_re) = angle.sin_cos();
        for start in (0..n).step_by(len) {
            let (mut c_re, mut c_im) = (1.0_f32, 0.0_f32);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let v_re = re[b] * c_re - im[b] * c_im;
                let v_im = re[b] * c_im + im[b] * c_re;
                re[b] = re[a] - v_re;
                im[b] = im[a] - v_im;
                re[a] += v_re;
                im[a] += v_im;
                let next = c_re * w_re - c_im * w_im;
                c_im = c_re * w_im + c_im * w_re;
                c_re = next;
            }
        }
        len <<= 1;
    }
}

pub fn piece_name(name: &str, index: usize) -> String {
    let suffix = format!("_{:02}", index + 1);
    let mut end = name.len().min(63 - suffix.len());
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}", &name[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The spectrum's last column reaches the sound's end: a tone in its
    /// last 90 ms shows there.
    #[test]
    fn the_spectrum_reaches_the_end_of_the_sound() {
        let mut mono = vec![0.0_f32; RATE as usize * 20];
        let tail = (RATE as f32 * 0.09) as usize;
        let len = mono.len();
        for (i, sample) in mono[len - tail..].iter_mut().enumerate() {
            *sample = (std::f32::consts::TAU * 1000.0 * i as f32 / RATE as f32).sin() * 0.8;
        }
        let levels = spectrum(&mono);
        let last = &levels[levels.len() - SPECTRUM_BANDS..];
        let first = &levels[..SPECTRUM_BANDS];
        let loudest = |frame: &[f32]| frame.iter().copied().fold(0.0_f32, f32::max);
        assert!(loudest(last) > loudest(first) + 0.3, "{} vs {}", loudest(last), loudest(first));
    }

    /// Repeating, a seek to the very end (Right at the end, the slider's
    /// maximum) goes on from the start; a one-shot stops there.
    #[test]
    fn a_repeating_preview_seeked_to_its_end_plays_on_from_the_start() {
        let clip = aurora_audio::SoundClip::from_pcm(&vec![0.25; 48_000 * 2], 1, 48_000);
        let mut editor = Editor {
            looping: true,
            ..Default::default()
        };
        let _ = editor.start(clip.clone(), 2.0);
        let again = editor.seek(2.0).expect("still playing");
        assert_eq!(again.played_duration().as_secs_f32(), 2.0, "from the start");
        assert!(editor.position().is_some());
        editor.looping = false;
        let _ = editor.start(clip, 2.0);
        assert!(editor.seek(2.0).is_none());
    }

    /// Levels follow loudness: a quiet tone is darker than a loud one, and a
    /// burst between two columns' first windows still lights its column.
    #[test]
    fn the_spectrum_tells_loud_from_quiet_and_misses_nothing_between_windows() {
        let tone = |amplitude: f32, len: usize| -> Vec<f32> {
            (0..len)
                .map(|i| (std::f32::consts::TAU * 1000.0 * i as f32 / RATE as f32).sin() * amplitude)
                .collect()
        };
        let loudest = |levels: &[f32]| levels[..SPECTRUM_BANDS].iter().copied().fold(0.0_f32, f32::max);
        let (quiet, loud) = (
            loudest(&spectrum(&tone(0.05, RATE as usize))),
            loudest(&spectrum(&tone(0.5, RATE as usize))),
        );
        assert!(loud > quiet + 0.2, "{loud} vs {quiet}");
        assert!(loud > 0.85, "a half-scale tone is near the top: {loud}");
        let mut mono = vec![0.0_f32; 200 * 1024 * 3];
        let span = mono.len() - 1024;
        let at = 50 * span / (SPECTRUM_FRAMES - 1);
        let burst = tone(0.5, 1024);
        mono[at + 1500..at + 1500 + 1024].copy_from_slice(&burst);
        let levels = spectrum(&mono);
        let column = &levels[50 * SPECTRUM_BANDS..51 * SPECTRUM_BANDS];
        assert!(column.iter().copied().fold(0.0_f32, f32::max) > 0.5, "the burst is shown");
    }

    #[test]
    fn sound_preview_seek_uses_a_playback_offset_within_the_selection() {
        let clip = aurora_audio::SoundClip::from_pcm(&vec![0.25; 48_000 * 4], 1, 48_000);
        let mut editor = Editor::default();
        let _ = editor.start(clip, 4.0);

        let tail = editor.seek(1.0).expect("offset voice");
        assert_eq!(tail.played_duration().as_secs_f32(), 3.0);
        assert!(editor.position().is_some_and(|position| position >= 1.0));

        let tail = editor.seek(0.5).expect("seek backwards");
        assert_eq!(tail.played_duration().as_secs_f32(), 3.5);
        assert_eq!(editor.options, Options::default());

        assert!(editor.seek(4.0).is_none());
        assert!(editor.position().is_none());
    }

    #[test]
    fn sound_edits_preserve_the_source_and_use_exact_sample_bounds() {
        let sound = Sound {
            source_channels: 2,
            source_bits: Some(16),
            mono: (0..RATE).map(|sample| sample as f32 / RATE as f32).collect(),
        };
        let edit = Options {
            gain: 0.5,
            start: 0.25,
            end: Some(0.75),
            ..Default::default()
        };
        let rendered = edit.render(&sound).expect("valid crop");
        assert_eq!(rendered.mono.len(), 22050);
        assert_eq!(rendered.mono[0], 0.125);
        assert_eq!(edit.duration(&sound), 0.5);
        assert_eq!(sound.mono.len(), RATE as usize);
        assert_eq!(Options::default().render(&sound).expect("original").mono, sound.mono);
        assert!(rendered.encode().expect("edited Vorbis").starts_with(b"OggS"));
        for invalid in [
            Options {
                start: 0.8,
                end: Some(0.2),
                ..edit
            },
            Options { gain: f32::NAN, ..edit },
            Options { end: Some(2.0), ..edit },
        ] {
            assert!(invalid.render(&sound).is_err());
        }
    }
    #[test]
    fn quieter_pieces_are_contiguous_bounded_and_keep_the_short_tail() {
        let source = Sound {
            source_channels: 1,
            source_bits: Some(16),
            mono: vec![0.4; RATE as usize * 8],
        };
        let options = Options {
            gain: 0.5,
            start: 0.25,
            end: Some(7.5),
            segment: Some(2.0),
            ..Default::default()
        };
        assert_eq!(options.pieces(&source).expect("pieces"), 4);
        assert!(options.importable(&source, 30));
        let ranges: Vec<_> = (0..4)
            .map(|index| {
                Options {
                    piece: Some(index),
                    ..options
                }
                .range(&source)
                .expect("piece")
            })
            .collect();
        for pair in ranges.windows(2) {
            assert_eq!(pair[0].end, pair[1].start, "no gaps or duplicated samples");
        }
        assert_eq!(
            ranges.iter().map(Range::len).sum::<usize>(),
            options.range(&source).expect("selection").len()
        );
        assert_eq!(ranges[3].len(), RATE as usize * 5 / 4);
        for index in 0..4 {
            let piece = Options {
                piece: Some(index),
                ..options
            }
            .render(&source)
            .expect("render");
            assert!(piece.duration() <= 2.0);
            assert_eq!(piece.mono[0], 0.2, "the gain is baked in");
            assert!(piece.encode().expect("Vorbis").starts_with(b"OggS"));
            assert_eq!(piece_name("Sound", index), format!("Sound_{:02}", index + 1));
        }
        assert_eq!(source.mono[0], 0.4);
        assert_eq!(
            Options {
                gain: 0.25,
                ..Default::default()
            }
            .render(&source)
            .expect("quieter")
            .mono[0],
            0.1
        );
        assert!(
            Options {
                gain: 1.5,
                ..Default::default()
            }
            .render(&source)
            .is_err(),
            "never louder than the file"
        );
        let long = "é".repeat(32);
        assert!(piece_name(&long, 99).len() <= 63);
        for segment in [f32::NAN, 0.0, 0.01, 61.0] {
            assert!(
                Options {
                    segment: Some(segment),
                    ..options
                }
                .pieces(&source)
                .is_err()
            );
        }
        assert!(Options { piece: Some(4), ..options }.render(&source).is_err());
    }

    #[test]
    fn a_preview_starts_where_it_was_asked_and_loops_when_told() {
        let clip = aurora_audio::SoundClip::from_pcm(&vec![0.25; 48_000 * 4], 1, 48_000);
        let mut editor = Editor {
            start_at: Some(1.0),
            ..Default::default()
        };
        let played = editor.start(clip.clone(), 4.0);
        assert_eq!(played.played_duration().as_secs_f32(), 3.0, "it starts 1 s in");
        assert!(editor.start_at.is_none(), "the start is used once");
        assert!(editor.position().is_some_and(|position| position >= 1.0));
        // a start past the end plays from the beginning
        editor.start_at = Some(9.0);
        assert_eq!(editor.start(clip.clone(), 4.0).played_duration().as_secs_f32(), 4.0);
        // a loop never ends: its position wraps
        editor.looping = true;
        editor.audition.as_mut().expect("playing").offset = 9.0;
        assert!(editor.position().is_some_and(|position| (0.0..4.0).contains(&position)));
        editor.looping = false;
        assert!(editor.position().is_none(), "past the end without the loop");
    }

    #[test]
    fn the_preview_plays_the_piece_shown_and_the_upload_keeps_every_piece() {
        let sound = Sound {
            source_channels: 1,
            source_bits: Some(16),
            mono: vec![0.4; RATE as usize * 5],
        };
        let mut editor = Editor {
            options: Options {
                segment: Some(2.0),
                ..Default::default()
            },
            preview_piece: Some(2),
            ..Default::default()
        };
        assert_eq!(
            editor.preview_options(&sound).duration(&sound),
            1.0,
            "the third piece is the 1 s tail"
        );
        assert_eq!(editor.options.piece, None, "the upload's options are untouched");
        editor.preview_piece = Some(3);
        assert_eq!(
            editor.preview_options(&sound).duration(&sound),
            5.0,
            "past the last piece: the whole"
        );
        editor.preview_piece = Some(1);
        editor.options.segment = None;
        assert_eq!(editor.preview_options(&sound).duration(&sound), 5.0, "not cut: the whole");
    }

    #[test]
    fn the_spectrum_lights_the_band_of_a_tone() {
        let tone: Vec<f32> = (0..RATE as usize)
            .map(|i| (std::f32::consts::TAU * 1000.0 * i as f32 / RATE as f32).sin() * 0.5)
            .collect();
        let levels = spectrum(&tone);
        assert_eq!(levels.len(), SPECTRUM_FRAMES * SPECTRUM_BANDS);
        let frame = &levels[..SPECTRUM_BANDS];
        let loudest = (0..SPECTRUM_BANDS).max_by(|a, b| frame[*a].total_cmp(&frame[*b])).expect("bands");
        let hz = SPECTRUM_LOW * (SPECTRUM_HIGH / SPECTRUM_LOW).powf(loudest as f32 / (SPECTRUM_BANDS - 1) as f32);
        assert!((800.0..1250.0).contains(&hz), "the loudest band is about 1 kHz: {hz}");
        assert!(frame[0] < frame[loudest] * 0.5, "40 Hz stays dark");
        assert!(spectrum(&[]).is_empty());
        assert_eq!(
            spectrum(&[0.1; 10]).len(),
            SPECTRUM_FRAMES * SPECTRUM_BANDS,
            "shorter than a window"
        );
    }
}
