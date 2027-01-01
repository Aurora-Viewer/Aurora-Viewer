// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llvieweraudio.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llaudio/llaudioengine.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora Viewer audio output engine.
//!
//! * A mixer with Second Life's volume channels, as in Firestorm's audio
//!   volume floater: [`Channel::Master`] scales [`Channel::Ui`],
//!   [`Channel::Ambient`], [`Channel::Sfx`], [`Channel::Music`],
//!   [`Channel::Media`] and [`Channel::Voice`]. Each channel has a volume,
//!   a mute flag and an "enabled" flag; gain changes are smoothed (no clicks).
//! * Parcel music: Shoutcast/Icecast streams over HTTP(S) (MP3, AAC/ADTS,
//!   Ogg Vorbis) with ICY `StreamTitle` metadata and automatic reconnection.
//!   Radio URLs may also name PLS/M3U playlists or AzuraCast public players;
//!   discovered links stay on the player's HTTP(S) origin.
//! * PCM sinks ([`VoiceSink`]) used by the voice client (and later media)
//!   to push 48 kHz audio with jitter buffering.
//! * One-shot sounds ([`SoundClip`]) for UI / sound effects.
//! * The ambient wind noise ([`AudioEngine::set_wind`]), synthesised on the
//!   Ambient channel.
//! * The reverb of the surroundings ([`AudioEngine::set_reverb`]): one
//!   shared bus the world sounds feed.
//! * Device selection ([`output_devices`], [`input_devices`], listed off the
//!   UI thread by [`DeviceLister`], [`AudioEngine::set_output_device`]) and
//!   microphone capture
//!   ([`MicCapture`]: 48 kHz mono, input gain, level meter) for voice.
//!
//! The device (cpal; WASAPI on Windows) is driven from a dedicated thread,
//! as is the microphone's: only those threads wait for the audio system,
//! which can take minutes to answer, never the caller. [`AudioEngine::start`]
//! returns at once, and its [`EngineStart`] gives the engine once the device
//! plays, or the reason there is none (no output device): the viewer then
//! simply runs without sound.
//!
//! Volume semantics derived from the Second Life / Firestorm viewer source
//! (`indra/newview/llvieweraudio.cpp`), Copyright (C) Linden Research, Inc.
//! and The Phoenix Firestorm Project, originally LGPL 2.1.

mod capture;
mod decode;
mod device_thread;
mod devices;
mod hrtf;
mod http;
mod icy;
mod mixer;
mod output;
mod playlist;
mod processing;
mod record;
mod resample;
mod reverb;
mod stream;
mod tls;
mod trouble;
mod voice_route;
mod wind;

use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded, unbounded};
use parking_lot::Mutex;

pub use capture::{CAPTURE_SAMPLE_RATE, MAX_INPUT_GAIN, MicCapture, MicFeed, OVERDRIVEN_POWER_LEVEL};
pub use decode::{SoundClip, decode_mp3_for_upload};
pub use device_thread::on_device_thread;
pub use devices::{DeviceLister, DeviceLists, input_devices, output_devices};
pub use mixer::{Channel, ChannelSettings, ENGINE_SAMPLE_RATE, MAX_RATE, MIN_RATE};
pub use output::OutputInfo;
pub use processing::{EchoReference, MicProcessing};
pub use record::{Block as RecordBlock, RECORD_BLOCK, RecordTap};
pub use reverb::ReverbParams;
pub use stream::{StreamError, StreamStatus};
pub use tls::CertificateIssue;
pub use trouble::{AudioTrouble, simulate_trouble};
pub use voice_route::{VoiceStream, voice_stream_for};
pub use wind::WindTarget;

use mixer::{ClipVoice, Command, Mixer, PcmSource, SharedParams, WorldVoice};
use stream::StreamController;

/// Errors reported by the audio engine.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AudioError {
    /// No output device, or no microphone, is available.
    #[error("no audio device")]
    NoDevice,
    /// The device exists but could not be opened / started.
    #[error("audio device error: {0}")]
    Device(String),
    /// Audio data could not be decoded.
    #[error("audio decode error: {0}")]
    Decode(String),
}

struct Inner {
    params: Arc<SharedParams>,
    cmd_tx: Sender<Command>,
    /// World plays the mixer dropped at its voice cap, by id.
    dropped_rx: Receiver<u64>,
    stream: Mutex<StreamController>,
    info: Arc<Mutex<OutputInfo>>,
    echo_reference: EchoReference,
    // Dropped last: stops the device thread.
    output: output::OutputThread,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.stream.lock().stop();
    }
}

/// Handle to the audio engine. Cheap to clone; the engine (device thread,
/// music stream) shuts down when the last clone is dropped.
#[derive(Clone)]
pub struct AudioEngine {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for AudioEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioEngine").field("output", &*self.inner.info.lock()).finish()
    }
}

/// An engine whose output device is being opened ([`AudioEngine::start`]).
/// Dropping it gives the engine up without waiting for the device.
pub struct EngineStart {
    inner: Option<Inner>,
    ready: Receiver<Result<(), AudioError>>,
    /// When the device was asked for, until its silence was logged.
    asked: Option<Instant>,
}

impl EngineStart {
    /// The engine once its device plays, or why there is none: given once,
    /// `None` before and after. Never waits: for the frame loop, every
    /// frame.
    pub fn poll(&mut self) -> Option<Result<AudioEngine, AudioError>> {
        let answer = match self.ready.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Disconnected) => Err(AudioError::Device("the output thread ended".into())),
            Err(TryRecvError::Empty) => {
                if self.asked.take_if(|asked| asked.elapsed() >= UNANSWERED).is_some() {
                    log::warn!(
                        "audio output: no answer from the audio system for {} s; the viewer goes on without sound until it comes",
                        UNANSWERED.as_secs()
                    );
                }
                return None;
            }
        };
        let mut inner = self.inner.take()?;
        Some(match answer {
            Ok(()) => Ok(AudioEngine { inner: Arc::new(inner) }),
            Err(e) => {
                inner.output.leave();
                Err(e)
            }
        })
    }
}

impl Drop for EngineStart {
    fn drop(&mut self) {
        if let Some(inner) = &mut self.inner {
            inner.output.leave();
        }
    }
}

/// How long the audio system may leave a request unanswered before the log
/// says so.
const UNANSWERED: Duration = Duration::from_secs(10);

/// Capacity of the command queue towards the audio callback.
const COMMAND_QUEUE: usize = 256;

/// World voices the mixer holds at most (its own cap, `mixer.rs`): a play
/// past it is dropped there and reported by
/// [`AudioEngine::take_dropped_world`]. The sound manager keeps its playing
/// world sounds and its previews under it between them; the other producers
/// sharing the mixer (rain, thunder) can still fill it, which the report
/// covers.
pub const MAX_WORLD_VOICES: usize = 48;

impl AudioEngine {
    /// Starts the mixer and opens the output device called `device` (see
    /// [`output_devices`]); `None`, or a device that is missing or cannot be
    /// opened, uses the system default (logged, and reported by
    /// [`OutputInfo::fallback`]).
    ///
    /// Returns at once: [`EngineStart::poll`] gives the engine once the
    /// device plays, or [`AudioError::NoDevice`] (or `Device`) when there is
    /// no usable output; callers should continue without sound.
    pub fn start(device: Option<String>) -> EngineStart {
        let params = Arc::new(SharedParams::new());
        let (cmd_tx, cmd_rx) = bounded(COMMAND_QUEUE);
        // unbounded: a lost report would leave a phantom voice believed
        // playing, and reports only happen on the rare cap-drop path
        let (dropped_tx, dropped_rx) = unbounded();
        let mixer = Arc::new(Mutex::new(Mixer::new(params.clone(), cmd_rx, dropped_tx)));
        let info = Arc::new(Mutex::new(OutputInfo::default()));
        let echo_reference = EchoReference::default();
        let (output, ready) = output::spawn(mixer, device, info.clone(), echo_reference.clone());
        EngineStart {
            inner: Some(Inner {
                params,
                stream: Mutex::new(StreamController::new(cmd_tx.clone())),
                cmd_tx,
                dropped_rx,
                info,
                echo_reference,
                output,
            }),
            ready,
            asked: Some(Instant::now()),
        }
    }

    /// The output device in use (updated after a device change or when the
    /// device is lost and reopened).
    pub fn output_info(&self) -> OutputInfo {
        self.inner.info.lock().clone()
    }

    /// Final playback reference for software microphone echo cancellation.
    pub fn echo_reference(&self) -> EchoReference {
        self.inner.echo_reference.clone()
    }

    /// Switches the output to the device called `name` (`None` = system
    /// default) without interrupting the mixer: volumes, sinks, the music
    /// stream and playing sounds carry over. Returns at once; the switch
    /// happens on the device thread (a few milliseconds of silence) and is
    /// visible in [`AudioEngine::output_info`] afterwards. A missing device
    /// falls back to the default (logged).
    pub fn set_output_device(&self, name: Option<String>) {
        self.inner.output.set_device(name);
    }

    /// Routes voice to `name` when it differs from the active main output.
    /// `None`, an empty name, or the main output's current device keeps voice
    /// on the main stream. The voice sink remains connected while the route
    /// changes. If the requested device is unavailable, voice falls back to
    /// the main stream and the request is retried when output devices change,
    /// and on a timer with a backoff (2 s doubling to 30 s) while the device
    /// stays listed.
    pub fn set_voice_output_device(&self, name: Option<String>) {
        self.inner.output.set_voice_device(name.filter(|name| !name.is_empty()));
    }

    /// Sets a channel volume (linear, clamped to 0..=1).
    pub fn set_volume(&self, ch: Channel, v: f32) {
        self.inner.params.set_volume(ch, v);
    }

    /// Mutes / unmutes a channel.
    pub fn set_muted(&self, ch: Channel, m: bool) {
        self.inner.params.set_muted(ch, m);
    }

    /// Enables / disables a channel. Disabling [`Channel::Music`] also stops
    /// the network stream; re-enabling resumes the last requested URL.
    pub fn set_enabled(&self, ch: Channel, e: bool) {
        self.inner.params.set_enabled(ch, e);
        if ch == Channel::Music {
            self.inner.stream.lock().set_enabled(e);
        }
    }

    /// Current settings of a channel.
    pub fn settings(&self, ch: Channel) -> ChannelSettings {
        self.inner.params.get(ch)
    }

    /// Plays a parcel music stream on the Music channel, replacing the current
    /// one. An empty URL stops the music. Re-requesting the URL that is
    /// already playing is a no-op.
    pub fn play_stream(&self, url: &str) {
        self.inner.stream.lock().play(url);
    }

    /// Stops the parcel music stream.
    pub fn stop_stream(&self) {
        self.inner.stream.lock().stop();
    }

    /// Status of the parcel music stream.
    pub fn stream_status(&self) -> StreamStatus {
        self.inner.stream.lock().status()
    }

    /// URL of the requested parcel music stream ("" if none).
    pub fn stream_url(&self) -> String {
        self.inner.stream.lock().url().to_string()
    }

    /// Creates a sink feeding the Voice channel (see [`PcmSink`]).
    pub fn voice_sink(&self) -> VoiceSink {
        self.pcm_sink(Channel::Voice)
    }

    /// Creates a sink feeding `ch` with 48 kHz PCM. Each sink is an
    /// independent jitter-buffered source; they are summed by the mixer.
    pub fn pcm_sink(&self, ch: Channel) -> PcmSink {
        let (prebuffer, max_latency) = match ch {
            // 60 ms jitter buffer, never more than 250 ms behind.
            Channel::Voice => (2_880, 12_000),
            // 100 ms / 500 ms for media-like sources.
            _ => (4_800, 24_000),
        };
        let (prod, cons) = rtrb::RingBuffer::<f32>::new(SINK_RING_FRAMES * 2);
        let source = PcmSource::new(ch, cons, prebuffer, Some(max_latency), None);
        match self.inner.cmd_tx.try_send(Command::AddPcm(Box::new(source))) {
            Ok(()) => PcmSink {
                prod: Some(prod),
                scratch: Vec::new(),
            },
            Err(_) => PcmSink::null(),
        }
    }

    /// Plays a sound placed in the world under `id` (replacing a sound with
    /// the same id): mono, looped or not, with (left, right) gains updated
    /// by [`AudioEngine::world_gain`] as the listener or the source moves.
    /// False when the command queue is full and the voice never starts: the
    /// caller must not believe it is playing (it retries, e.g. next frame).
    pub fn play_world(&self, id: u64, ch: Channel, clip: &SoundClip, looped: bool, gain: (f32, f32)) -> bool {
        self.replace_world(None, id, ch, clip, looped, gain)
    }

    /// Like [`AudioEngine::play_world`], in the place of the world sound
    /// `old` if there is one: the mixer fades it out from the buffer the new
    /// one starts in, and gives the new one its room under the voice cap.
    /// When the command is dropped (false), `old` plays on.
    pub fn replace_world(&self, old: Option<u64>, id: u64, ch: Channel, clip: &SoundClip, looped: bool, gain: (f32, f32)) -> bool {
        let voice = WorldVoice::new(id, ch, clip.samples.clone(), looped, gain).starting_at(clip.start);
        self.inner.cmd_tx.try_send(Command::PlayWorld(voice.replacing(old))).is_ok()
    }

    /// Like [`AudioEngine::play_world`], rendered binaurally (3D sound for
    /// headphones): `gain` is the distance gain, `direction` the source's
    /// direction in the listener's frame (x to the right, y ahead, z up),
    /// updated by [`AudioEngine::world_binaural`].
    pub fn play_world_binaural(&self, id: u64, ch: Channel, clip: &SoundClip, looped: bool, gain: f32, direction: [f32; 3]) -> bool {
        self.replace_world_binaural(None, id, ch, clip, looped, gain, direction)
    }

    /// [`AudioEngine::replace_world`], rendered binaurally.
    #[allow(clippy::too_many_arguments)]
    pub fn replace_world_binaural(
        &self,
        old: Option<u64>,
        id: u64,
        ch: Channel,
        clip: &SoundClip,
        looped: bool,
        gain: f32,
        direction: [f32; 3],
    ) -> bool {
        let voice = WorldVoice::new_binaural(id, ch, clip.samples.clone(), looped, gain, direction).starting_at(clip.start);
        self.inner.cmd_tx.try_send(Command::PlayWorld(voice.replacing(old))).is_ok()
    }

    /// New (left, right) gains of a world sound (ramped over one buffer); a
    /// sound rendered binaurally crossfades back to the panning.
    /// False when the command was dropped (the queue is full): the previous
    /// gain still stands in the mixer, so the caller resends later.
    pub fn world_gain(&self, id: u64, gain: (f32, f32)) -> bool {
        self.inner.cmd_tx.try_send(Command::WorldGain(id, gain)).is_ok()
    }

    /// New distance gain and direction of a world sound, rendered
    /// binaurally through the head-related filters of that direction (3D
    /// sound for headphones): the filters crossfade and the delays glide to
    /// it; a panned sound crossfades to the binaural rendering.
    pub fn world_binaural(&self, id: u64, gain: f32, direction: [f32; 3]) -> bool {
        self.inner.cmd_tx.try_send(Command::WorldBinaural(id, gain, direction)).is_ok()
    }

    /// How much a world sound is muffled by what stands between it and the
    /// listener: 0 clear, 0.5 behind one wall, 1 behind two or more. The
    /// low-pass and the gain cut glide to the new value; a sound that has
    /// not played yet takes it at once.
    pub fn world_occlusion(&self, id: u64, amount: f32) -> bool {
        self.inner.cmd_tx.try_send(Command::WorldOcclusion(id, amount)).is_ok()
    }

    /// How much more of a world sound goes to the reverb of the surroundings
    /// than its distance gain (a farther sound sends relatively more; 0, the
    /// value of a new sound, keeps it dry). Glides over a buffer; a sound
    /// that has not played yet takes it at once.
    pub fn world_reverb_send(&self, id: u64, factor: f32) -> bool {
        self.inner.cmd_tx.try_send(Command::WorldReverbSend(id, factor)).is_ok()
    }

    /// Playback rate of a world sound, its Doppler shift: above 1 higher
    /// (coming closer), below 1 lower (going away), within
    /// [`MIN_RATE`]..[`MAX_RATE`]. Glides over a buffer; a sound that has
    /// not played yet takes it at once.
    pub fn world_rate(&self, id: u64, rate: f32) -> bool {
        self.inner.cmd_tx.try_send(Command::WorldRate(id, rate)).is_ok()
    }

    /// The reverb of the surroundings on with these parameters (they glide
    /// there), or off (`None`: its output fades out, then the mix is the dry
    /// one, bit for bit).
    pub fn set_reverb(&self, params: Option<ReverbParams>) {
        let _ = self.inner.cmd_tx.try_send(Command::Reverb(params));
    }

    /// The Director's film takes the viewer's own mix of `channels` from
    /// now on (record.rs): what the user hears of them, at their volumes and
    /// mutes. A second call replaces the first; `stop_recording` ends it.
    pub fn start_recording(&self, channels: &[Channel]) -> RecordTap {
        let (sink, tap) = record::pair(channels);
        if self.inner.cmd_tx.try_send(Command::Record(Some(Box::new(sink)))).is_err() {
            log::warn!("audio: the film's sound could not be started (command queue full)");
        }
        tap
    }

    /// The film no longer takes the mix.
    pub fn stop_recording(&self) {
        let _ = self.inner.cmd_tx.try_send(Command::Record(None));
    }

    /// Fades a world sound out and removes it. False when the command was
    /// dropped (the queue is full) and the voice is still sounding: the
    /// caller retries the stop.
    pub fn stop_world(&self, id: u64) -> bool {
        self.inner.cmd_tx.try_send(Command::StopWorld(id)).is_ok()
    }

    /// Fades out every looped world sound of `ch` whose id is not in `keep`:
    /// a producer that owns a channel's world voices names those it still
    /// plays, so a loop it lost track of (a voice of an earlier session, or
    /// a stop lost on a path the stop retries do not cover) cannot sound on
    /// for good. A safety net: the stops the full queue drops are already
    /// retried. One-shots are left to end by themselves. The Second Life
    /// viewer's channels hold their source (LLAudioChannel::mCurrentSourcep,
    /// cleaned up by LLAudioEngine::idle when the source is gone, in
    /// indra/llaudio/llaudioengine.cpp), so a voice never outlives its
    /// source there. False when the command was dropped (queue full): try
    /// again.
    pub fn retain_world(&self, ch: Channel, keep: &[u64]) -> bool {
        let mut keep: Box<[u64]> = keep.into();
        keep.sort_unstable();
        self.inner.cmd_tx.try_send(Command::RetainWorld(ch, keep)).is_ok()
    }

    /// World voices the mixer dropped at its voice cap since the last call,
    /// by id: a `play_world` the command queue accepted but the mixer had
    /// no room for. None of them sounds, so a caller that recorded one as
    /// playing must start it again (the sound manager does, each frame it
    /// polls this).
    pub fn take_dropped_world(&self) -> Vec<u64> {
        let mut dropped = Vec::new();
        while let Ok(id) = self.inner.dropped_rx.try_recv() {
            dropped.push(id);
        }
        dropped
    }

    /// Where the ambient wind noise (Ambient channel) moves to; the
    /// generator glides there over a few tens of milliseconds.
    pub fn set_wind(&self, target: WindTarget) {
        self.inner.params.wind.set(target);
    }

    /// Plays a one-shot sound on `ch` with an extra per-sound `gain` (0..=1).
    pub fn play_clip(&self, ch: Channel, clip: &SoundClip, gain: f32) {
        let _ = self.inner.cmd_tx.try_send(Command::PlayClip(
            ClipVoice::new(ch, clip.samples.clone(), gain).starting_at(clip.start),
        ));
    }
}

/// One second of buffering per sink.
const SINK_RING_FRAMES: usize = ENGINE_SAMPLE_RATE as usize;

/// Producer side of a jitter-buffered PCM source at [`ENGINE_SAMPLE_RATE`].
///
/// Push interleaved f32 frames (mono or stereo; extra channels are ignored).
/// Playback starts once a small jitter buffer has filled, pauses on underrun
/// and drops old audio when too much accumulates. Dropping the sink removes
/// the source from the mixer once its queue has played out.
pub struct PcmSink {
    prod: Option<rtrb::Producer<f32>>,
    scratch: Vec<f32>,
}

/// The sink type used by the voice client.
pub type VoiceSink = PcmSink;

impl std::fmt::Debug for PcmSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PcmSink").field("connected", &self.is_connected()).finish()
    }
}

impl PcmSink {
    /// A sink that discards everything (e.g. when there is no audio device).
    pub fn null() -> Self {
        Self {
            prod: None,
            scratch: Vec::new(),
        }
    }

    /// A sink connected to a [`PcmTap`] instead of the mixer (tests, recording
    /// or custom consumers). `frames` is the buffer capacity.
    pub fn loopback(frames: usize) -> (PcmSink, PcmTap) {
        let (prod, cons) = rtrb::RingBuffer::<f32>::new(frames.max(1) * 2);
        (
            PcmSink {
                prod: Some(prod),
                scratch: Vec::new(),
            },
            PcmTap { cons },
        )
    }

    /// `true` while the engine is alive and consuming this sink.
    pub fn is_connected(&self) -> bool {
        self.prod.as_ref().is_some_and(|p| !p.is_abandoned())
    }

    /// Queues interleaved 48 kHz samples with `channels` channels. Returns the
    /// number of frames accepted (excess is dropped when the buffer is full).
    pub fn push(&mut self, samples: &[f32], channels: u16) -> usize {
        let Some(prod) = self.prod.as_mut() else {
            return 0;
        };
        if channels == 0 {
            return 0;
        }
        let stereo: &[f32] = if channels == 2 {
            &samples[..samples.len() & !1]
        } else {
            self.scratch.clear();
            resample::to_stereo(samples, usize::from(channels), &mut self.scratch);
            &self.scratch
        };
        let (pushed, _) = prod.push_partial_slice(stereo);
        pushed.len() / 2
    }

    /// Frames queued and not yet taken by the mixer (0 for a null sink): the
    /// sound waiting between the producer and the output. One atomic load.
    pub fn queued_frames(&self) -> usize {
        self.prod
            .as_ref()
            .map_or(0, |p| p.buffer().capacity().saturating_sub(p.slots()) / 2)
    }
}

/// Consumer end of [`PcmSink::loopback`]: interleaved stereo 48 kHz samples.
pub struct PcmTap {
    cons: rtrb::Consumer<f32>,
}

impl std::fmt::Debug for PcmTap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PcmTap").field("queued", &self.cons.slots()).finish()
    }
}

impl PcmTap {
    /// Copies queued samples into `out`; returns how many were written.
    pub fn read(&mut self, out: &mut [f32]) -> usize {
        let (got, _) = self.cons.pop_partial_slice(out);
        got.len()
    }

    /// Number of samples waiting.
    pub fn available(&self) -> usize {
        self.cons.slots()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_sink_delivers_stereo() {
        let (mut sink, mut tap) = PcmSink::loopback(16);
        assert_eq!(sink.push(&[0.5, -0.5], 2), 1);
        assert_eq!(tap.available(), 2);
        assert_eq!(sink.queued_frames(), 1);
        let mut out = [0.0; 4];
        assert_eq!(tap.read(&mut out), 2);
        assert_eq!(&out[..2], &[0.5, -0.5]);
        assert_eq!(sink.queued_frames(), 0);
        assert_eq!(PcmSink::null().queued_frames(), 0);
    }

    #[test]
    fn null_sink_discards() {
        let mut s = PcmSink::null();
        assert!(!s.is_connected());
        assert_eq!(s.push(&[0.0; 10], 1), 0);
    }

    #[test]
    fn sink_converts_mono_and_drops_overflow() {
        let (prod, mut cons) = rtrb::RingBuffer::<f32>::new(8);
        let mut s = PcmSink {
            prod: Some(prod),
            scratch: Vec::new(),
        };
        assert!(s.is_connected());
        assert_eq!(s.push(&[0.1, 0.2], 1), 2);
        assert_eq!(cons.pop(), Ok(0.1));
        assert_eq!(cons.pop(), Ok(0.1));
        assert_eq!(cons.pop(), Ok(0.2));
        assert_eq!(cons.pop(), Ok(0.2));
        // 8 slots: only 4 stereo frames fit.
        assert_eq!(s.push(&[0.0; 12], 2), 4);
        drop(cons);
        assert!(!s.is_connected());
    }
}

#[cfg(test)]
mod device_tests {
    use super::*;

    /// Waits for the engine's device, as the frame loop never does.
    fn started(device: Option<&str>) -> Result<AudioEngine, AudioError> {
        let mut start = AudioEngine::start(device.map(str::to_owned));
        loop {
            if let Some(answer) = start.poll() {
                return answer;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Opens the real default output device (plays silence briefly).
    /// Not run by default: needs audio hardware.
    #[test]
    #[ignore]
    fn opens_default_device() {
        match started(None) {
            Ok(engine) => {
                let info = engine.output_info();
                assert!(info.sample_rate > 0 && info.channels > 0, "{info:?}");
                engine.set_volume(Channel::Master, 0.0);
                engine.play_clip(Channel::Ui, &SoundClip::from_pcm(&[0.0; 4800], 1, 48_000), 1.0);
                std::thread::sleep(std::time::Duration::from_millis(300));
                assert_eq!(engine.stream_status(), StreamStatus::Idle);
            }
            Err(AudioError::NoDevice) => {}
            Err(e) => panic!("{e}"),
        }
    }

    /// Lists devices and switches the output live (needs audio hardware).
    #[test]
    #[ignore]
    fn switches_output_device() {
        let outputs = output_devices();
        println!("outputs: {outputs:?}\ninputs: {:?}", input_devices());
        let Ok(engine) = started(Some("no such device")) else {
            return;
        };
        engine.set_volume(Channel::Master, 0.0);
        assert!(engine.output_info().fallback);
        let wait = || std::thread::sleep(std::time::Duration::from_millis(500));
        if let Some(last) = outputs.last() {
            engine.set_output_device(Some(last.clone()));
            wait();
            let info = engine.output_info();
            assert_eq!(&info.device_name, last, "{info:?}");
            assert!(!info.fallback);
        }
        engine.set_output_device(Some("still missing".into()));
        wait();
        assert!(engine.output_info().fallback);
        engine.set_output_device(None);
        wait();
        assert!(!engine.output_info().fallback);
        assert_eq!(engine.settings(Channel::Master).volume, 0.0);
    }

    /// Opens the default microphone for a second (needs audio hardware).
    #[test]
    #[ignore]
    fn captures_default_microphone() {
        let mic = MicCapture::open(None);
        if input_devices().is_empty() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
        println!("input: {:?}", mic.device_name());
        assert!(mic.samples_captured() > 24_000, "{}", mic.samples_captured());
        assert!(mic.available() > 24_000);
        println!("level: {}", mic.level());
        mic.set_device(Some("no such microphone".into()));
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(mic.is_fallback());
    }
}

#[cfg(test)]
mod start_tests {
    use super::*;

    /// An engine whose device answers on the returned channel.
    fn starting() -> (Sender<Result<(), AudioError>>, EngineStart) {
        let params = Arc::new(SharedParams::new());
        let (cmd_tx, _) = bounded(1);
        let (answer, ready) = bounded(1);
        let start = EngineStart {
            inner: Some(Inner {
                stream: Mutex::new(StreamController::new(cmd_tx.clone())),
                cmd_tx,
                dropped_rx: bounded(0).1,
                params,
                info: Arc::new(Mutex::new(OutputInfo::default())),
                echo_reference: EchoReference::default(),
                output: output::OutputThread::detached(),
            }),
            ready,
            asked: None,
        };
        (answer, start)
    }

    #[test]
    fn the_engine_comes_once_its_device_plays() {
        let (answer, mut start) = starting();
        assert!(start.poll().is_none());
        answer.send(Ok(())).unwrap();
        assert!(matches!(start.poll(), Some(Ok(_))));
        drop(answer);
        assert!(start.poll().is_none(), "given once");

        let (answer, mut start) = starting();
        answer.send(Err(AudioError::NoDevice)).unwrap();
        assert_eq!(start.poll().map(Result::err), Some(Some(AudioError::NoDevice)));
        assert!(start.poll().is_none(), "said once");

        // the output thread died without a word
        let (answer, mut start) = starting();
        drop(answer);
        assert!(matches!(start.poll(), Some(Err(AudioError::Device(_)))));
    }

    /// On the real output thread, the audio system played not answering,
    /// then without an output: no device is opened.
    #[test]
    fn an_output_that_does_not_answer_never_holds_the_caller() {
        const LONG: Duration = Duration::from_secs(120);
        simulate_trouble(AudioTrouble::NoAnswer, LONG);
        let begin = Instant::now();
        let mut start = AudioEngine::start(None);
        for _ in 0..200 {
            assert!(start.poll().is_none());
        }
        // left without waiting for it, as at exit
        drop(AudioEngine::start(None));
        assert!(begin.elapsed() < Duration::from_secs(2), "waited {:?}", begin.elapsed());

        simulate_trouble(AudioTrouble::NoOutput, LONG);
        let begin = Instant::now();
        let answer = loop {
            if let Some(answer) = start.poll() {
                break answer;
            }
            assert!(begin.elapsed() < Duration::from_secs(20), "no answer");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(answer.err(), Some(AudioError::NoDevice));
        simulate_trouble(AudioTrouble::NoOutput, Duration::ZERO);
    }
}

#[cfg(test)]
mod command_tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    /// A world command the full queue drops is reported, not believed: a
    /// play that never starts and a stop that never lands must not leave
    /// the caller with a phantom voice (issue #3023).
    #[test]
    fn a_full_command_queue_reports_dropped_world_commands() {
        let params = Arc::new(SharedParams::new());
        let (cmd_tx, cmd_rx) = bounded(2);
        let (dropped_tx, dropped_rx) = bounded(2);
        let mixer = Arc::new(StdMutex::new(Mixer::new(params.clone(), cmd_rx, dropped_tx)));
        let engine = AudioEngine {
            inner: Arc::new(Inner {
                stream: Mutex::new(StreamController::new(cmd_tx.clone())),
                cmd_tx,
                dropped_rx,
                params,
                info: Arc::new(Mutex::new(OutputInfo::default())),
                echo_reference: EchoReference::default(),
                output: output::OutputThread::detached(),
            }),
        };
        let clip = SoundClip::from_pcm(&[0.0; 4800], 1, 48_000);
        assert!(engine.play_world(1, Channel::Sfx, &clip, true, (1.0, 1.0)));
        assert!(engine.play_world(2, Channel::Sfx, &clip, true, (1.0, 1.0)));
        assert!(
            !engine.play_world(3, Channel::Sfx, &clip, true, (1.0, 1.0)),
            "a dropped play is reported"
        );
        assert!(!engine.stop_world(1), "a dropped stop is reported");
        assert!(!engine.world_gain(1, (0.5, 0.5)), "a dropped gain is reported");
        // the mixer drains the queue: the same commands go through now
        let mut out = vec![0.0f32; 960];
        let mut voice = vec![0.0f32; 960];
        mixer.lock().unwrap().render_split(&mut out, &mut voice, false);
        assert!(engine.stop_world(1));
    }
}
