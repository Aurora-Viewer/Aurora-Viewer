// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Firestorm] newview/llvoiceclient.cpp, newview/llvoiceclient.h,
//   newview/llvoicewebrtc.cpp, llwebrtc/llwebrtc.cpp
//     Copyright (C) 2010-2023, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] llwebrtc/alaudiodevicenotifier.cpp
//     Copyright (C) 2026, Rye
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Microphone capture: a cpal input stream converted to 48 kHz mono f32,
//! with a software input gain, a level meter and a lock-free ring read by
//! the voice client.
//!
//! Nothing is opened until [`MicCapture::open`] is called: no thread, no
//! stream and no OS microphone indicator otherwise.
//!
//! Only the capture thread talks to the audio system, which can leave a
//! request unanswered for more than a minute (Windows' service, now and
//! then): the frame loop opens, changes, mutes and closes the microphone
//! without ever waiting for it, as the reference viewers do from their
//! WebRTC worker thread (`LLWebRTCImpl::deployDevices`,
//! `indra/llwebrtc/llwebrtc.cpp`). A microphone that is missing, refuses to
//! open or is lost is looked for again every second, so that one plugged in
//! later is taken by itself. That is Alchemy's behaviour (the system tells
//! it, `ALAudioDeviceNotifier`, `indra/llwebrtc/alaudiodevicenotifier.cpp`);
//! on Windows, the Second Life viewer and Firestorm look again only when the
//! voice settings open or change, or at the next unmute.
//!
//! The level meter follows Firestorm's WebRTC device module and tuning
//! meter (`LLWebRTCAudioTransport::RecordedDataIsAvailable` in
//! `indra/llwebrtc/llwebrtc.cpp`, `LLWebRTCVoiceClient::tuningGetEnergy` in
//! `indra/newview/llvoicewebrtc.cpp`): RMS over 300 ms of 10 ms blocks,
//! mapped as `0.8 - 0.01 * (-20 log10 rms)`.
//! Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project.
//! Originally LGPL 2.1, distributed here under GPL-3.0-or-later (NOTICE.md).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError, unbounded};
use parking_lot::Mutex;

use crate::AudioError;
use crate::devices::{self, Direction};
use crate::mixer::ENGINE_SAMPLE_RATE;
use crate::processing::{BLOCK, EchoReference, MicProcessing, Processor};
use crate::resample::Resampler;

/// Sample rate of the captured audio (mono).
pub const CAPTURE_SAMPLE_RATE: u32 = ENGINE_SAMPLE_RATE;

/// `LLVoiceClient::OVERDRIVEN_POWER_LEVEL`: a VU meter is full at this
/// [`MicCapture::level`] (Firestorm draws `level / OVERDRIVEN_POWER_LEVEL`).
pub const OVERDRIVEN_POWER_LEVEL: f32 = 0.7;

/// Sound a PulseAudio server (PipeWire included) delivers per callback (s).
/// Its default fragment is two seconds, far too late for voice. 40 ms, not
/// 20: cpal's host lets the server hold one fragment and does not raise its
/// callback thread to realtime, so a longer stall than this drops audio.
const PULSE_CAPTURE_SECS: f64 = 0.04;

/// Largest accepted software input gain (Firestorm's slider goes to 2).
pub const MAX_INPUT_GAIN: f32 = 4.0;

/// One second of captured audio is buffered for the reader.
const RING_SAMPLES: usize = CAPTURE_SAMPLE_RATE as usize;
/// Meter block: 10 ms (one WebRTC audio frame).
const METER_BLOCK: usize = 480;
/// `NUM_PACKETS_TO_FILTER`: 30 blocks = 300 ms of smoothing.
const METER_BLOCKS: usize = 30;
/// `TUNING_LEVEL_START_POINT` / `TUNING_LEVEL_SCALE`.
const TUNING_LEVEL_START_POINT: f32 = 0.8;
const TUNING_LEVEL_SCALE: f32 = 0.01;
/// Gain changes are ramped over 10 ms (no clicks).
const GAIN_RAMP_SAMPLES: f32 = 480.0;

/// How long the capture thread waits before it looks again for a microphone
/// that is missing, refused to open or was lost.
const RETRY_AFTER: Duration = Duration::from_secs(1);
/// How long a device just chosen waits for the one in use to close.
const HANDOVER: Duration = Duration::from_secs(1);

/// State shared by the handle, the device thread and the writer.
struct MicShared {
    processing: Mutex<Option<(MicProcessing, Option<EchoReference>)>>,
    capture_delay_ms: AtomicU32,
    /// Requested gain (f32 bits).
    gain: AtomicU32,
    /// Smoothed RMS of the gained signal, 0..1 (f32 bits).
    rms: AtomicU32,
    /// Samples written so far (stall detection).
    captured: AtomicU64,
    /// Name of the device being captured ("" = none).
    device: Mutex<String>,
    fallback: AtomicBool,
    /// The device is held closed ([`MicCapture::set_paused`]).
    paused: AtomicBool,
    /// When the audio system was last asked to open or close the device,
    /// while it has not answered.
    asked: Mutex<Option<Instant>>,
}

impl MicShared {
    fn new() -> Self {
        Self {
            processing: Mutex::new(None),
            capture_delay_ms: AtomicU32::new(0),
            gain: AtomicU32::new(1.0f32.to_bits()),
            rms: AtomicU32::new(0),
            captured: AtomicU64::new(0),
            device: Mutex::new(String::new()),
            fallback: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            asked: Mutex::new(None),
        }
    }

    fn set_rms(&self, v: f32) {
        self.rms.store(v.to_bits(), Ordering::Relaxed);
    }
}

/// Producer side: gain, metering and the ring. Used by the device callback
/// (or by a [`MicFeed`]); never allocates.
struct MicWriter {
    prod: rtrb::Producer<f32>,
    shared: Arc<MicShared>,
    gain: f32,
    block_energy: f32,
    block_fill: usize,
    history: [f32; METER_BLOCKS],
    history_pos: usize,
}

impl MicWriter {
    fn new(prod: rtrb::Producer<f32>, shared: Arc<MicShared>) -> Self {
        Self {
            prod,
            shared,
            gain: 1.0,
            block_energy: 0.0,
            block_fill: 0,
            history: [0.0; METER_BLOCKS],
            history_pos: 0,
        }
    }

    /// Applies the gain, meters and queues 48 kHz mono samples. Returns how
    /// many were queued (the rest is dropped when the reader lags).
    fn write(&mut self, samples: &[f32]) -> usize {
        let target = f32::from_bits(self.shared.gain.load(Ordering::Relaxed));
        let step = 1.0 / GAIN_RAMP_SAMPLES * MAX_INPUT_GAIN;
        let mut buf = [0.0f32; 256];
        let mut queued = 0;
        for chunk in samples.chunks(buf.len()) {
            for (o, &s) in buf.iter_mut().zip(chunk) {
                if self.gain != target {
                    self.gain += (target - self.gain).clamp(-step, step);
                }
                let v = s * self.gain;
                let v = if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
                *o = v;
                self.meter(v);
            }
            let (done, _) = self.prod.push_partial_slice(&buf[..chunk.len()]);
            queued += done.len();
        }
        self.shared.captured.fetch_add(samples.len() as u64, Ordering::Relaxed);
        queued
    }

    fn meter(&mut self, v: f32) {
        self.block_energy += v * v;
        self.block_fill += 1;
        if self.block_fill < METER_BLOCK {
            return;
        }
        self.history[self.history_pos] = self.block_energy;
        self.history_pos = (self.history_pos + 1) % METER_BLOCKS;
        self.block_energy = 0.0;
        self.block_fill = 0;
        let total: f32 = self.history.iter().sum();
        self.shared.set_rms((total / (METER_BLOCK * METER_BLOCKS) as f32).sqrt());
    }

    fn reset_meter(&mut self) {
        self.history = [0.0; METER_BLOCKS];
        self.block_energy = 0.0;
        self.block_fill = 0;
        self.shared.set_rms(0.0);
    }
}

/// Converts device buffers (any format, rate and channel count) into 48 kHz
/// mono for a [`MicWriter`].
pub(crate) struct InputAdapter {
    channels: usize,
    resampler: Option<Resampler>,
    mono: Vec<f32>,
    out: Vec<f32>,
}

impl InputAdapter {
    pub(crate) fn new(device_rate: u32, channels: usize) -> Self {
        let resampler =
            (device_rate != CAPTURE_SAMPLE_RATE && device_rate > 0).then(|| Resampler::new(device_rate, CAPTURE_SAMPLE_RATE, 1));
        Self {
            channels: channels.max(1),
            resampler,
            mono: Vec::with_capacity(8192),
            out: Vec::with_capacity(8192),
        }
    }

    /// Downmixes (average of all channels) and resamples `data`, appending
    /// the result to `self.out`'s cleared buffer; returns it.
    pub(crate) fn convert<T>(&mut self, data: &[T]) -> &[f32]
    where
        T: SizedSample,
        f32: FromSample<T>,
    {
        self.mono.clear();
        let scale = 1.0 / self.channels as f32;
        for frame in data.chunks_exact(self.channels) {
            let sum: f32 = frame.iter().map(|&s| f32::from_sample(s)).sum();
            self.mono.push(sum * scale);
        }
        match self.resampler.as_mut() {
            None => &self.mono,
            Some(rs) => {
                self.out.clear();
                rs.process(&self.mono, &mut self.out);
                &self.out
            }
        }
    }
}

/// The samples of the device, as its callback leaves them to the capture
/// thread (48 kHz mono, before processing).
type RawInput = Arc<Mutex<rtrb::Producer<f32>>>;

/// An open input device.
struct Opened {
    /// Keeps the device open (a stand-in in the tests).
    stream: Box<dyn std::any::Any>,
    name: String,
    /// A named device was asked for but the default is used.
    fallback: bool,
    /// Set by the device's callbacks when it is lost.
    failed: Arc<AtomicBool>,
    /// Asks the audio system whether the default device is another one by
    /// now, where it does not say so by itself.
    watch: Option<Box<dyn Fn() -> bool>>,
}

/// Opens the device of that name (`None` = system default) into a ring, on
/// the capture thread: [`open_input`], or a stand-in in the tests. The last
/// argument says whether the microphone is still wanted, for a request the
/// audio system held for a long time; `Ok(None)` when it is not.
type OpenInput = dyn Fn(&RawInput, Option<&str>, &Arc<MicShared>, &dyn Fn() -> bool) -> Result<Option<Opened>, AudioError> + Send + Sync;

/// What a capture thread needs, kept to start the next device's.
#[derive(Clone)]
struct Source {
    open: Arc<OpenInput>,
    retry_after: Duration,
    writer: Arc<Mutex<MicWriter>>,
}

/// The capture thread of one device.
struct Worker {
    /// Wakes the thread when [`MicShared::paused`] changes; the thread ends
    /// once it is dropped.
    wake: Sender<()>,
    thread: thread::JoinHandle<()>,
}

struct MicInner {
    shared: Arc<MicShared>,
    cons: Mutex<rtrb::Consumer<f32>>,
    /// `None` for a virtual input.
    source: Option<Source>,
    worker: Mutex<Option<Worker>>,
}

impl MicInner {
    /// A ring and the writer that fills it, without a device.
    fn with_ring() -> (MicWriter, Self) {
        let shared = Arc::new(MicShared::new());
        let (prod, cons) = rtrb::RingBuffer::<f32>::new(RING_SAMPLES);
        let writer = MicWriter::new(prod, shared.clone());
        let inner = Self {
            shared,
            cons: Mutex::new(cons),
            source: None,
            worker: Mutex::new(None),
        };
        (writer, inner)
    }
}

impl Drop for MicInner {
    /// Dropping `wake` stops the capture thread within a few milliseconds,
    /// but the audio system can hold it, opening the device or closing it
    /// (dropping the cpal stream waits for the driver, #2635). The last clone
    /// is dropped on the main thread (voice turned off, `voice.rs`), so it
    /// never waits: the thread is joined by a short-lived closer instead. A
    /// new microphone may open meanwhile: it gets its own thread, stream and
    /// ring.
    fn drop(&mut self) {
        if let Some(Worker { wake, thread }) = self.worker.lock().take() {
            drop(wake);
            close_in_background(thread, CLOSE_WARN_AFTER);
        }
    }
}

/// A capture thread still running this long after its microphone was closed
/// is logged as stuck in the audio driver.
const CLOSE_WARN_AFTER: Duration = Duration::from_secs(3);

/// Joins the capture thread `h` on a thread of its own, warning once if it
/// has not ended after `warn_after`. Returns at once; if no thread can be
/// started, `h` is detached rather than joined here.
fn close_in_background(h: thread::JoinHandle<()>, warn_after: Duration) {
    let spawned = thread::Builder::new().name("aurora-mic-close".into()).spawn(move || {
        let start = Instant::now();
        while !h.is_finished() {
            if start.elapsed() >= warn_after {
                log::warn!(
                    "audio input: the device has not closed after {} s; the audio driver is holding it",
                    warn_after.as_secs()
                );
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let _ = h.join();
    });
    if let Err(e) = spawned {
        log::warn!("audio input: closing without waiting for the device ({e})");
    }
}

/// A microphone: 48 kHz mono f32 samples with a software input gain and a
/// level meter.
///
/// Cheap to clone (all clones share the device); the device is closed when
/// the last clone is dropped. Samples are read with [`MicCapture::read`]
/// (one reader at a time: the voice client). Up to one second is buffered;
/// newer samples are dropped while the buffer is full, so a reader should
/// drain it regularly and use [`MicCapture::skip`] to cut latency.
#[derive(Clone)]
pub struct MicCapture {
    inner: Arc<MicInner>,
}

impl std::fmt::Debug for MicCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MicCapture")
            .field("device", &self.device_name())
            .field("gain", &self.gain())
            .field("level", &self.level())
            .finish()
    }
}

impl MicCapture {
    /// Captures the input device called `device` (`None` = system default; a
    /// missing device falls back to the default, which is logged) on a
    /// dedicated thread.
    ///
    /// Returns at once: the thread opens the device, and looks for it again
    /// every second while there is none, while it refuses to open and once it
    /// is lost. Until it is open the handle delivers nothing, as while
    /// paused.
    pub fn open(device: Option<String>) -> Self {
        Self::open_with(device, false)
    }

    /// [`MicCapture::open`], already paused when `paused` is set: the
    /// capture thread starts, but it asks the audio system for nothing and
    /// the device stays closed (no OS microphone indicator) until
    /// [`MicCapture::set_paused`]`(false)`.
    pub fn open_with(device: Option<String>, paused: bool) -> Self {
        Self::open_from(Arc::new(open_input), RETRY_AFTER, device, paused)
    }

    /// [`MicCapture::open_with`] on what `open` opens, tried again after
    /// `retry_after`.
    fn open_from(open: Arc<OpenInput>, retry_after: Duration, device: Option<String>, paused: bool) -> Self {
        let (writer, mut inner) = MicInner::with_ring();
        inner.shared.paused.store(paused, Ordering::Relaxed);
        inner.source = Some(Source {
            open,
            retry_after,
            writer: Arc::new(Mutex::new(writer)),
        });
        let mic = Self { inner: Arc::new(inner) };
        mic.set_device(device);
        mic
    }

    /// A microphone without a device, fed by the returned [`MicFeed`] (tests,
    /// or injecting a sound file into voice). Gain and metering apply.
    pub fn virtual_input() -> (MicFeed, Self) {
        let (writer, inner) = MicInner::with_ring();
        *inner.shared.device.lock() = "virtual".to_string();
        (
            MicFeed {
                writer,
                processor: None,
                input: [0.0; BLOCK],
                fill: 0,
            },
            Self { inner: Arc::new(inner) },
        )
    }

    /// Switches to another input device (`None` = system default), keeping
    /// this handle, its gain and its reader. Returns at once. No effect on a
    /// virtual input.
    ///
    /// Each device gets a capture thread of its own: the audio system may be
    /// holding the thread of the device in use, for good perhaps, and
    /// choosing another one is then the way out.
    pub fn set_device(&self, name: Option<String>) {
        let Some(source) = self.inner.source.clone() else { return };
        let shared = self.inner.shared.clone();
        let mut worker = self.inner.worker.lock();
        // its `wake` dropped, the thread of the device in use ends
        let previous = worker.take().map(|w| w.thread);
        let (wake, woken) = unbounded::<()>();
        let spawned = thread::Builder::new().name("aurora-audio-in".into()).spawn(move || {
            if let Some(previous) = previous {
                hand_over(previous, &woken);
            }
            capture_main(&source, &shared, name.as_deref(), &woken);
        });
        match spawned {
            Ok(thread) => *worker = Some(Worker { wake, thread }),
            Err(e) => log::warn!("audio input: the capture thread did not start ({e})"),
        }
    }

    /// Closes the device while `paused` (the OS microphone indicator goes
    /// off, a Bluetooth headset leaves its hands-free mode) and reopens it
    /// when `paused` is cleared, keeping this handle, its gain and its
    /// reader. Both happen on the capture thread: this returns at once, and
    /// an unchanged value sends nothing, so it can be called every frame.
    /// Nothing is captured while paused (the reader gets no samples, the
    /// level falls to 0). No device effect on a virtual input.
    pub fn set_paused(&self, paused: bool) {
        if self.inner.shared.paused.swap(paused, Ordering::Relaxed) != paused
            && let Some(worker) = self.inner.worker.lock().as_ref()
        {
            let _ = worker.wake.send(());
        }
    }

    /// Whether [`MicCapture::set_paused`] holds the device closed.
    pub fn is_paused(&self) -> bool {
        self.inner.shared.paused.load(Ordering::Relaxed)
    }

    /// Name of the device being captured; `None` while no device is open
    /// (unplugged, reopening, paused).
    pub fn device_name(&self) -> Option<String> {
        let name = self.inner.shared.device.lock();
        (!name.is_empty()).then(|| name.clone())
    }

    /// Logs, once per request, that the audio system has left the opening or
    /// the closing of the device unanswered for [`crate::UNANSWERED`]: the
    /// capture thread it holds cannot. For the frame loop, every frame.
    pub fn report_unanswered(&self) {
        if self.unanswered_for(crate::UNANSWERED) {
            log::warn!(
                "audio input: no answer from the audio system for {} s; the microphone waits for it",
                crate::UNANSWERED.as_secs()
            );
        }
    }

    /// Whether a request has waited for `limit`: true once per request.
    fn unanswered_for(&self, limit: Duration) -> bool {
        self.inner.shared.asked.lock().take_if(|asked| asked.elapsed() >= limit).is_some()
    }

    /// `true` when a named device was requested but the default is used.
    pub fn is_fallback(&self) -> bool {
        self.inner.shared.fallback.load(Ordering::Relaxed)
    }

    /// Sets the software input gain (linear, 0..=[`MAX_INPUT_GAIN`]; 1 =
    /// unchanged), ramped over 10 ms. It applies to the captured samples and
    /// to [`MicCapture::level`].
    pub fn set_gain(&self, gain: f32) {
        let gain = if gain.is_finite() { gain.clamp(0.0, MAX_INPUT_GAIN) } else { 1.0 };
        self.inner.shared.gain.store(gain.to_bits(), Ordering::Relaxed);
    }

    /// Enables WebRTC processing on the capture worker, before manual gain.
    pub fn set_processing(&self, config: MicProcessing, reference: Option<EchoReference>) {
        *self.inner.shared.processing.lock() = Some((config, reference));
    }

    /// The software input gain.
    pub fn gain(&self) -> f32 {
        f32::from_bits(self.inner.shared.gain.load(Ordering::Relaxed))
    }

    /// Input level for a VU meter, 0..1, smoothed over 300 ms (Firestorm's
    /// tuning energy: 0.8 at full scale, 0.4 at -40 dBFS, 0 at -80 dBFS).
    /// Divide by [`OVERDRIVEN_POWER_LEVEL`] to fill a bar as Firestorm does.
    pub fn level(&self) -> f32 {
        let rms = f32::from_bits(self.inner.shared.rms.load(Ordering::Relaxed));
        tuning_level(rms)
    }

    /// Samples waiting to be read.
    pub fn available(&self) -> usize {
        self.inner.cons.lock().slots()
    }

    /// Reads up to `out.len()` samples (48 kHz mono); returns how many.
    pub fn read(&self, out: &mut [f32]) -> usize {
        let (got, _) = self.inner.cons.lock().pop_partial_slice(out);
        got.len()
    }

    /// Discards up to `n` of the oldest samples; returns how many.
    pub fn skip(&self, n: usize) -> usize {
        let mut cons = self.inner.cons.lock();
        let n = n.min(cons.slots());
        match cons.read_chunk(n) {
            Ok(chunk) => {
                chunk.commit_all();
                n
            }
            Err(_) => 0,
        }
    }

    /// Total samples captured since opening (including dropped ones); a
    /// value that stops growing means the device delivers nothing.
    pub fn samples_captured(&self) -> u64 {
        self.inner.shared.captured.load(Ordering::Relaxed)
    }
}

/// `TUNING_LEVEL_START_POINT - TUNING_LEVEL_SCALE * -20 log10(rms)`, clamped.
fn tuning_level(rms: f32) -> f32 {
    if rms <= 0.0 || !rms.is_finite() {
        return 0.0;
    }
    (TUNING_LEVEL_START_POINT + TUNING_LEVEL_SCALE * 20.0 * rms.log10()).clamp(0.0, 1.0)
}

/// Producer end of [`MicCapture::virtual_input`].
pub struct MicFeed {
    writer: MicWriter,
    processor: Option<Processor>,
    input: [f32; BLOCK],
    fill: usize,
}

impl std::fmt::Debug for MicFeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MicFeed").finish_non_exhaustive()
    }
}

impl MicFeed {
    /// Queues 48 kHz mono samples (as if captured). Returns how many were
    /// queued; the rest is dropped when the buffer is full.
    pub fn push(&mut self, samples: &[f32]) -> usize {
        let settings = self.writer.shared.processing.lock().clone();
        let Some((config, reference)) = settings else {
            return self.writer.write(samples);
        };
        if let Some(p) = &mut self.processor {
            p.update(config, reference);
        } else {
            self.processor = Some(Processor::new(config, reference));
        }
        let mut queued = 0;
        let mut output = [0.0; BLOCK];
        for &sample in samples {
            self.input[self.fill] = if sample.is_finite() { sample.clamp(-1.0, 1.0) } else { 0.0 };
            self.fill += 1;
            if self.fill == BLOCK {
                if let Some(p) = &mut self.processor {
                    p.process(&self.input, &mut output);
                }
                queued += self.writer.write(&output);
                self.fill = 0;
            }
        }
        queued
    }

    /// `true` while a [`MicCapture`] clone is alive.
    pub fn is_connected(&self) -> bool {
        !self.writer.prod.is_abandoned()
    }
}

/// Whether the microphone was closed, or given another device, which has a
/// thread of its own. The messages read on the way only said to look at
/// [`MicShared::paused`] again, which the caller does next.
fn is_closed(woken: &Receiver<()>) -> bool {
    loop {
        match woken.try_recv() {
            Ok(()) => {}
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => return true,
        }
    }
}

/// Gives the thread of the device in use the time to close it, for the next
/// one not to find it busy (ALSA opens a device once), but no more than
/// [`HANDOVER`]: the audio system may hold it for good.
fn hand_over(previous: thread::JoinHandle<()>, woken: &Receiver<()>) {
    let start = Instant::now();
    while !previous.is_finished() {
        if start.elapsed() >= HANDOVER || is_closed(woken) {
            close_in_background(previous, CLOSE_WARN_AFTER);
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let _ = previous.join();
}

/// Runs a request to the audio system, which can hold it for minutes. `None`
/// when the microphone was closed or given another device meanwhile: the
/// thread then ends without touching what the next one uses by now.
fn ask<T>(shared: &MicShared, woken: &Receiver<()>, request: impl FnOnce() -> T) -> Option<T> {
    let at = Instant::now();
    *shared.asked.lock() = Some(at);
    let answer = request();
    shared.asked.lock().take_if(|asked| *asked == at);
    (!is_closed(woken)).then_some(answer)
}

/// The capture thread of `device`, until `woken` closes.
fn capture_main(source: &Source, shared: &Arc<MicShared>, device: Option<&str>, woken: &Receiver<()>) {
    let paused = || shared.paused.load(Ordering::Relaxed);
    let mut warned = false;
    let mut processor: Option<Processor> = None;
    let mut input = [0.0; BLOCK];
    let mut output = [0.0; BLOCK];
    let mut fill = 0;
    // The name and the level of the device before, which its thread may have
    // left as they were (below).
    shared.device.lock().clear();
    source.writer.lock().reset_meter();
    if paused() {
        log::info!("audio input: paused");
    }
    loop {
        // Held closed: nothing is asked of the audio system until a resume.
        while paused() {
            if woken.recv().is_err() {
                return;
            }
        }
        if is_closed(woken) {
            return;
        }
        let mut reopen_now = false;
        let (raw_prod, mut raw_cons) = rtrb::RingBuffer::new(RING_SAMPLES);
        let raw_prod = Arc::new(Mutex::new(raw_prod));
        let wanted = || !is_closed(woken) && !paused();
        let Some(opened) = ask(shared, woken, || (source.open)(&raw_prod, device, shared, &wanted)) else {
            return;
        };
        if paused() {
            // muted while the audio system held the request: closed again
            if ask(shared, woken, || drop(opened)).is_none() {
                return;
            }
            continue;
        }
        match opened {
            Ok(None) => continue,
            Ok(Some(Opened {
                stream,
                name,
                fallback,
                failed,
                watch,
            })) => {
                log::info!("audio input: {name}");
                warned = false;
                *shared.device.lock() = name;
                shared.fallback.store(fallback, Ordering::Relaxed);
                let mut last = shared.captured.load(Ordering::Relaxed);
                let mut last_check = Instant::now();
                let mut last_watch = Instant::now();
                loop {
                    if let Some((config, reference)) = shared.processing.lock().clone() {
                        if let Some(p) = &mut processor {
                            p.update(config, reference);
                        } else {
                            processor = Some(Processor::new(config, reference));
                        }
                    }
                    // Bound capture latency if a driver or a settings change stalls processing.
                    if raw_cons.slots() > 5760 {
                        let discard = raw_cons.slots().saturating_sub(1920);
                        if let Ok(chunk) = raw_cons.read_chunk(discard) {
                            chunk.commit_all();
                        }
                        fill = 0;
                    }
                    while let Ok(sample) = raw_cons.pop() {
                        input[fill] = if sample.is_finite() { sample.clamp(-1.0, 1.0) } else { 0.0 };
                        fill += 1;
                        if fill == BLOCK {
                            if let Some(p) = &mut processor {
                                p.capture_delay(shared.capture_delay_ms.load(Ordering::Relaxed) as i32 + (raw_cons.slots() / 48) as i32);
                                p.process(&input, &mut output);
                            } else {
                                output.copy_from_slice(&input);
                            }
                            source.writer.lock().write(&output);
                            fill = 0;
                        }
                    }
                    // Asked before the wait: a thread that the answer held back finds
                    // out there that it was given another device, before it writes
                    // anything more.
                    if let Some(watch) = &watch
                        && last_watch.elapsed() >= devices::DefaultWatch::EVERY
                    {
                        last_watch = Instant::now();
                        if watch() {
                            log::info!("audio input: the default device changed; reopening");
                            reopen_now = true;
                            break;
                        }
                    }
                    match woken.recv_timeout(Duration::from_millis(5)) {
                        Ok(()) => {
                            // sent before the end, which it would hide for a turn
                            if is_closed(woken) {
                                break;
                            }
                            if paused() {
                                log::info!("audio input: paused");
                                reopen_now = true;
                                break;
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            if failed.load(Ordering::Relaxed) {
                                log::warn!("audio input lost; reopening the device");
                                break;
                            }
                            // No data for 250 ms: the meter must not freeze.
                            if last_check.elapsed() >= Duration::from_millis(250) {
                                let now = shared.captured.load(Ordering::Relaxed);
                                if now == last {
                                    shared.set_rms(0.0);
                                }
                                last = now;
                                last_check = Instant::now();
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                // Closed, or given another device. That one is at work by now if
                // this thread was held past its hand-over: the name and the
                // level are then its own.
                if is_closed(woken) {
                    return;
                }
                // Before the device closes: the audio system can hold that too.
                shared.device.lock().clear();
                source.writer.lock().reset_meter();
                processor = None;
                fill = 0;
                if ask(shared, woken, || drop(stream)).is_none() {
                    return;
                }
            }
            // Said once: there may be no microphone for hours.
            Err(e) if warned => log::debug!("audio input still unavailable: {e}"),
            Err(e) => {
                log::warn!(
                    "audio input unavailable: {e}; looked for again every {} s",
                    source.retry_after.as_secs()
                );
                warned = true;
            }
        }
        if !reopen_now && woken.recv_timeout(source.retry_after) == Err(RecvTimeoutError::Disconnected) {
            return;
        }
    }
}

/// Opens `name` (or the default input). A named device that is missing or
/// fails to open falls back to the default one.
fn open_input(
    raw: &RawInput,
    name: Option<&str>,
    shared: &Arc<MicShared>,
    wanted: &dyn Fn() -> bool,
) -> Result<Option<Opened>, AudioError> {
    let picked = devices::pick(Direction::Input, name).ok_or(AudioError::NoDevice)?;
    // Voice left or muted while the audio system held the request: the
    // microphone is not switched on for nobody.
    if !wanted() {
        return Ok(None);
    }
    let (device, stream, failed, fallback) = match open_input_device(raw, &picked.device, shared) {
        Ok((stream, failed)) => {
            if picked.fallback {
                log::warn!("audio input device {name:?} not found; using the system default");
            }
            (picked.device, stream, failed, picked.fallback)
        }
        Err(e) if name.is_some() && !picked.fallback => {
            let default = devices::pick(Direction::Input, None).ok_or(AudioError::NoDevice)?.device;
            let (stream, failed) = open_input_device(raw, &default, shared)?;
            log::warn!("audio input device {name:?} cannot be opened ({e}); using the default");
            (default, stream, failed, true)
        }
        Err(e) => return Err(e),
    };
    let watch = if name.is_none() {
        devices::DefaultWatch::new(Direction::Input, &device).map(|watch| Box::new(move || watch.changed()) as _)
    } else {
        None
    };
    Ok(Some(Opened {
        stream: Box::new(stream),
        name: devices::device_name(&device),
        fallback,
        failed,
        watch,
    }))
}

fn open_input_device(
    writer: &RawInput,
    device: &cpal::Device,
    shared: &Arc<MicShared>,
) -> Result<(cpal::Stream, Arc<AtomicBool>), AudioError> {
    let supported = device.default_input_config().map_err(|e| AudioError::Device(e.to_string()))?;
    let mut config = supported.config();
    if devices::is_pulse(device) {
        let frames = (f64::from(config.sample_rate) * PULSE_CAPTURE_SECS).round() as u32;
        config.buffer_size = cpal::BufferSize::Fixed(frames.max(1));
    }
    let failed = Arc::new(AtomicBool::new(false));
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build_input::<f32>(device, &config, writer, &failed, shared),
        SampleFormat::I16 => build_input::<i16>(device, &config, writer, &failed, shared),
        SampleFormat::U16 => build_input::<u16>(device, &config, writer, &failed, shared),
        SampleFormat::I32 => build_input::<i32>(device, &config, writer, &failed, shared),
        // The PulseAudio host reports 24-bit sources (s24le, s24-32le) as I24.
        SampleFormat::I24 => build_input::<cpal::I24>(device, &config, writer, &failed, shared),
        SampleFormat::F64 => build_input::<f64>(device, &config, writer, &failed, shared),
        SampleFormat::I8 => build_input::<i8>(device, &config, writer, &failed, shared),
        SampleFormat::U8 => build_input::<u8>(device, &config, writer, &failed, shared),
        other => Err(AudioError::Device(format!("unsupported input sample format {other:?}"))),
    }?;
    stream.play().map_err(|e| AudioError::Device(e.to_string()))?;
    Ok((stream, failed))
}

fn build_input<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    writer: &RawInput,
    failed: &Arc<AtomicBool>,
    shared: &Arc<MicShared>,
) -> Result<cpal::Stream, AudioError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut adapter = InputAdapter::new(config.sample_rate, usize::from(config.channels));
    let writer = writer.clone();
    let failed = failed.clone();
    let shared = shared.clone();
    device
        .build_input_stream::<T, _, _>(
            *config,
            move |data: &[T], info| {
                crate::device_thread::enter();
                let timestamp = info.timestamp();
                shared.capture_delay_ms.store(
                    timestamp.callback.duration_since(timestamp.capture).as_millis().min(500) as u32,
                    Ordering::Relaxed,
                );
                // Only one stream exists at a time: never contended.
                if let Some(mut w) = writer.try_lock() {
                    let mono = adapter.convert(data);
                    let _ = w.push_partial_slice(mono);
                }
            },
            move |err| match err.kind() {
                cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated | cpal::ErrorKind::HostUnavailable => {
                    failed.store(true, Ordering::Relaxed);
                }
                _ => log::debug!("audio input stream: {err}"),
            },
            None,
        )
        .map_err(|e| AudioError::Device(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::bounded;

    #[test]
    fn manual_gain_and_meter_follow_processing_and_zero_still_mutes() {
        let (mut feed, mic) = MicCapture::virtual_input();
        mic.set_processing(MicProcessing::default(), None);
        mic.set_gain(0.0);
        feed.push(&sine(1440, 0.1));
        let mut output = [0.0; 1440];
        assert_eq!(mic.read(&mut output), output.len());
        assert!(output[480..].iter().all(|&v| v == 0.0));
        feed.push(&[0.0; 14_400]);
        assert_eq!(mic.level(), 0.0);
    }

    #[test]
    fn pausing_wakes_the_capture_thread_only_on_a_change() {
        let (_writer, inner) = MicInner::with_ring();
        let (wake, woken) = unbounded();
        *inner.worker.lock() = Some(Worker {
            wake,
            thread: thread::spawn(|| ()),
        });
        let mic = MicCapture { inner: Arc::new(inner) };
        assert!(!mic.is_paused());
        // called every frame: the thread is told once per change
        for _ in 0..3 {
            mic.set_paused(true);
        }
        assert!(mic.is_paused());
        assert_eq!(woken.try_recv(), Ok(()));
        assert_eq!(woken.try_recv(), Err(TryRecvError::Empty));
        mic.set_paused(false);
        mic.set_paused(false);
        assert!(!mic.is_paused());
        assert_eq!(woken.try_recv(), Ok(()));
        assert_eq!(woken.try_recv(), Err(TryRecvError::Empty));
    }

    /// Longer than any call that waits for nothing, on a busy PC too, and far
    /// less than the audio system is made to take below.
    const AT_ONCE: Duration = Duration::from_secs(2);
    /// Longer than a test.
    const NEVER: Duration = Duration::from_secs(60);

    fn wait_for(what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(20), "still waiting for: {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// A stand-in for the audio system, with all that happened to it.
    #[derive(Clone, Default)]
    struct System {
        events: Arc<Mutex<Vec<String>>>,
        /// The time it takes to close a device.
        closing: Duration,
    }

    /// Notes when the capture thread closes the device.
    struct Stream(System, String);

    impl Drop for Stream {
        fn drop(&mut self) {
            thread::sleep(self.0.closing);
            self.0.note(&format!("close {}", self.1));
        }
    }

    impl System {
        fn note(&self, event: &str) {
            self.events.lock().push(event.to_owned());
        }

        fn count(&self, event: &str) -> usize {
            self.events.lock().iter().filter(|e| *e == event).count()
        }

        fn events(&self) -> Vec<String> {
            self.events.lock().clone()
        }

        fn wait_for(&self, event: &str) {
            wait_for(event, || self.count(event) > 0);
        }

        /// Opens a device called `name`, lost once `failed` is set.
        fn open(&self, name: &str, failed: &Arc<AtomicBool>) -> Result<Option<Opened>, AudioError> {
            self.note(&format!("open {name}"));
            Ok(Some(Opened {
                stream: Box::new(Stream(self.clone(), name.to_owned())),
                name: name.to_owned(),
                fallback: false,
                failed: failed.clone(),
                watch: None,
            }))
        }
    }

    fn mic_on(
        open: impl Fn(&RawInput, Option<&str>, &Arc<MicShared>, &dyn Fn() -> bool) -> Result<Option<Opened>, AudioError> + Send + Sync + 'static,
        retry_after: Duration,
        device: Option<&str>,
        paused: bool,
    ) -> MicCapture {
        MicCapture::open_from(Arc::new(open), retry_after, device.map(str::to_owned), paused)
    }

    /// What `voice.rs` asks of an unmuted microphone every frame.
    fn frame(mic: &MicCapture) {
        mic.set_paused(false);
        mic.set_gain(1.0);
        mic.report_unanswered();
        let _ = mic.level();
    }

    /// A microphone whose audio system holds each request until told to
    /// answer it.
    fn held_mic(system: &System) -> (Sender<()>, MicCapture) {
        let (answer, held) = unbounded::<()>();
        let system = system.clone();
        let mic = mic_on(
            move |_, _, _, wanted| {
                system.note("asked");
                let _ = held.recv_timeout(NEVER);
                system.note(if wanted() { "wanted" } else { "not wanted" });
                system.open("late", &Arc::default())
            },
            Duration::ZERO,
            None,
            false,
        );
        (answer, mic)
    }

    #[test]
    fn a_device_that_does_not_answer_never_holds_a_frame() {
        let system = System::default();
        let start = Instant::now();
        let (answer, mic) = held_mic(&system);
        assert!(start.elapsed() < AT_ONCE, "opening waited {:?}", start.elapsed());
        system.wait_for("asked");
        let start = Instant::now();
        for _ in 0..200 {
            frame(&mic);
        }
        assert!(start.elapsed() < AT_ONCE, "the frames waited {:?}", start.elapsed());
        assert_eq!(mic.device_name(), None);
        // told once to the log
        assert!(!mic.unanswered_for(NEVER));
        assert!(mic.unanswered_for(Duration::ZERO));
        assert!(!mic.unanswered_for(Duration::ZERO));
        // the answer comes at last, and the microphone with it
        answer.send(()).unwrap();
        wait_for("the late microphone", || mic.device_name().as_deref() == Some("late"));
        assert_eq!(system.events(), ["asked", "wanted", "open late"]);
    }

    #[test]
    fn closing_while_the_device_opens_neither_waits_nor_leaves_it_open() {
        let system = System::default();
        let (answer, mic) = held_mic(&system);
        system.wait_for("asked");
        let start = Instant::now();
        drop(mic);
        assert!(start.elapsed() < AT_ONCE, "closing waited {:?}", start.elapsed());
        answer.send(()).unwrap();
        // what the capture thread shares with this test goes when it ends
        wait_for("the thread's end", || Arc::strong_count(&system.events) == 1);
        // `open_input` stops at "not wanted"; a device open all the same closes
        assert_eq!(system.events(), ["asked", "not wanted", "open late", "close late"]);
    }

    #[test]
    fn muting_while_the_device_opens_leaves_it_closed_until_unmuted() {
        let system = System::default();
        let (answer, mic) = held_mic(&system);
        system.wait_for("asked");
        mic.set_paused(true);
        answer.send(()).unwrap();
        system.wait_for("close late");
        assert_eq!(mic.device_name(), None);
        mic.set_paused(false);
        answer.send(()).unwrap();
        wait_for("the unmuted one", || mic.device_name().is_some());
        assert_eq!(
            system.events(),
            ["asked", "not wanted", "open late", "close late", "asked", "wanted", "open late"]
        );
    }

    #[test]
    fn a_missing_microphone_is_not_asked_for_at_every_frame() {
        let system = System::default();
        let mic = mic_on(
            {
                let system = system.clone();
                move |_, _, _, _| {
                    system.note("asked");
                    Err(AudioError::NoDevice)
                }
            },
            NEVER,
            None,
            true,
        );
        // nor for anything while muted
        thread::sleep(Duration::from_millis(50));
        assert!(system.events().is_empty());
        frame(&mic);
        system.wait_for("asked");
        for _ in 0..100 {
            frame(&mic);
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(system.count("asked"), 1);
        // the next unmute looks for it at once
        mic.set_paused(true);
        frame(&mic);
        wait_for("another look", || system.count("asked") > 1);
    }

    #[test]
    fn a_microphone_plugged_in_later_is_captured() {
        let system = System::default();
        let plugged = Arc::new(AtomicBool::new(false));
        let mic = mic_on(
            {
                let (system, plugged) = (system.clone(), plugged.clone());
                move |raw, _, _, _| {
                    if !plugged.load(Ordering::Relaxed) {
                        system.note("asked");
                        return Err(AudioError::NoDevice);
                    }
                    let _ = raw.lock().push_partial_slice(&[0.25; 4 * BLOCK]);
                    system.open("headset", &Arc::default())
                }
            },
            Duration::from_millis(2),
            None,
            false,
        );
        // the voice session is given its microphone before there is one
        let session = mic.clone();
        wait_for("a few looks", || system.count("asked") >= 3);
        assert_eq!((session.available(), mic.device_name()), (0, None));
        plugged.store(true, Ordering::Relaxed);
        wait_for("its sound", || session.available() == 4 * BLOCK);
        let mut out = [0.0; 4 * BLOCK];
        session.read(&mut out);
        assert!(out.iter().all(|&v| (v - 0.25).abs() < 1e-6));
        assert_eq!(mic.device_name().as_deref(), Some("headset"));
        assert_eq!(system.count("open headset"), 1);
    }

    #[test]
    fn a_lost_microphone_and_a_muted_one_open_again() {
        let system = System::default();
        let failed = Arc::new(AtomicBool::new(false));
        let mic = mic_on(
            {
                let (system, failed) = (system.clone(), failed.clone());
                move |_, _, _, _| {
                    failed.store(false, Ordering::Relaxed);
                    system.open("usb", &failed)
                }
            },
            Duration::from_millis(2),
            None,
            false,
        );
        system.wait_for("open usb");
        failed.store(true, Ordering::Relaxed);
        wait_for("the lost one", || system.count("open usb") == 2);
        mic.set_paused(true);
        wait_for("the muted one", || system.count("close usb") == 2);
        assert_eq!(mic.device_name(), None);
        mic.set_paused(false);
        wait_for("the unmuted one", || mic.device_name().is_some());
        assert_eq!(system.events(), ["open usb", "close usb", "open usb", "close usb", "open usb"]);
    }

    #[test]
    fn the_device_in_use_closes_before_the_next_one_opens() {
        let system = System {
            closing: Duration::from_millis(50),
            ..System::default()
        };
        let mic = mic_on(
            {
                let system = system.clone();
                move |_, name, _, _| system.open(name.unwrap_or("default"), &Arc::default())
            },
            NEVER,
            Some("first"),
            false,
        );
        system.wait_for("open first");
        mic.set_device(None);
        wait_for("the default one", || mic.device_name().as_deref() == Some("default"));
        assert_eq!(system.events(), ["open first", "close first", "open default"]);
    }

    #[test]
    fn another_device_opens_while_the_audio_system_holds_the_first() {
        let system = System::default();
        let (answer, held) = unbounded::<()>();
        let mic = mic_on(
            {
                let system = system.clone();
                move |_, name, _, _| {
                    if name == Some("stuck") {
                        system.note("asked");
                        let _ = held.recv_timeout(NEVER);
                    }
                    system.open(name.unwrap_or("default"), &Arc::default())
                }
            },
            NEVER,
            Some("stuck"),
            false,
        );
        system.wait_for("asked");
        let start = Instant::now();
        mic.set_device(Some("other".into()));
        assert!(start.elapsed() < AT_ONCE, "the choice waited {:?}", start.elapsed());
        wait_for("the other device", || mic.device_name().as_deref() == Some("other"));
        // the first one, open at last, is closed and changes nothing
        answer.send(()).unwrap();
        system.wait_for("close stuck");
        assert_eq!(mic.device_name().as_deref(), Some("other"));
        assert_eq!(system.events(), ["asked", "open other", "open stuck", "close stuck"]);
    }

    /// A thread held past its hand-over (a PulseAudio server slow to answer, a
    /// PC at its limit) finds the next device at work when it goes on.
    #[test]
    fn a_late_thread_leaves_the_next_device_alone() {
        let system = System::default();
        let (opened, rings) = unbounded();
        let mic = mic_on(
            {
                let system = system.clone();
                move |ring, name, shared, _| {
                    assert_eq!(*shared.device.lock(), "", "left by the device before");
                    opened.send(ring.clone()).unwrap();
                    system.open(name.unwrap_or("default"), &Arc::default())
                }
            },
            NEVER,
            Some("first"),
            false,
        );
        wait_for("the first device", || mic.device_name().as_deref() == Some("first"));
        let _ = rings.recv().unwrap().lock().push_partial_slice(&[0.5; BLOCK]);
        wait_for("its sound", || mic.samples_captured() > 0);
        // its `wake` kept here: the first thread sees no other device yet
        let Worker { wake, thread } = mic.inner.worker.lock().take().unwrap();
        mic.set_device(Some("second".into()));
        wait_for("the second device", || mic.device_name().as_deref() == Some("second"));
        assert_eq!(mic.level(), 0.0, "left by the device before");
        drop(wake);
        thread.join().unwrap();
        assert_eq!(mic.device_name().as_deref(), Some("second"));
        assert_eq!(system.events(), ["open first", "open second", "close first"]);
    }

    /// The audio system can hold the thread on its question about the default
    /// device too. One that was given another device meanwhile writes nothing
    /// more, though the microphone was muted and unmuted before that.
    #[test]
    fn a_late_answer_is_not_followed_by_sound() {
        let system = System::default();
        let (opened, rings) = unbounded();
        let (question, questions) = unbounded();
        let (answer, held) = unbounded::<()>();
        let mic = mic_on(
            move |ring, _, _, _| {
                opened.send(ring.clone()).unwrap();
                let (question, held) = (question.clone(), held.clone());
                let device = system.open("default", &Arc::default())?;
                Ok(device.map(|device| Opened {
                    watch: Some(Box::new(move || {
                        let _ = question.send(());
                        let _ = held.recv();
                        false
                    })),
                    ..device
                }))
            },
            NEVER,
            None,
            false,
        );
        questions.recv_timeout(Duration::from_secs(20)).expect("a question");
        mic.set_paused(true);
        mic.set_paused(false);
        let Worker { wake, thread } = mic.inner.worker.lock().take().unwrap();
        drop(wake);
        let _ = rings.recv().unwrap().lock().push_partial_slice(&[0.5; BLOCK]);
        answer.send(()).unwrap();
        thread.join().unwrap();
        assert_eq!(mic.samples_captured(), 0);
    }

    #[test]
    fn closing_never_waits_for_a_stuck_device() {
        let (_writer, inner) = MicInner::with_ring();
        let (release_tx, release_rx) = bounded::<()>(0);
        let (done_tx, done_rx) = bounded::<()>(1);
        // Stands in for a capture thread whose driver never releases the
        // device: it ignores the closed control channel and waits.
        let stuck = thread::spawn(move || {
            let _ = release_rx.recv();
            let _ = done_tx.send(());
        });
        *inner.worker.lock() = Some(Worker {
            wake: unbounded().0,
            thread: stuck,
        });
        let mic = MicCapture { inner: Arc::new(inner) };
        let start = Instant::now();
        drop(mic);
        assert!(start.elapsed() < Duration::from_millis(500), "drop waited {:?}", start.elapsed());

        // A new microphone works while the old one is still closing.
        let (mut feed, mic) = MicCapture::virtual_input();
        assert_eq!(feed.push(&[0.25; 10]), 10);
        assert_eq!(mic.available(), 10);

        // Once the driver lets go, the old thread ends and is joined.
        release_tx.send(()).unwrap();
        done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn a_stuck_close_still_joins_after_the_warning() {
        let (release_tx, release_rx) = bounded::<()>(0);
        let stuck = thread::spawn(move || {
            let _ = release_rx.recv();
        });
        let start = Instant::now();
        close_in_background(stuck, Duration::from_millis(10));
        assert!(start.elapsed() < Duration::from_millis(500));
        thread::sleep(Duration::from_millis(50));
        // The closer is still waiting for the thread after its warning.
        release_tx.send(()).unwrap();
    }

    fn sine(n: usize, amp: f32) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin())
            .collect()
    }

    #[test]
    fn virtual_input_delivers_gained_samples() {
        let (mut feed, mic) = MicCapture::virtual_input();
        assert!(feed.is_connected());
        assert_eq!(mic.device_name().as_deref(), Some("virtual"));
        assert_eq!(feed.push(&[0.25; 100]), 100);
        assert_eq!(mic.available(), 100);
        let mut out = [0.0; 100];
        assert_eq!(mic.read(&mut out), 100);
        assert!(out.iter().all(|&v| (v - 0.25).abs() < 1e-6));

        // Gain is ramped, then applied and clipped.
        mic.set_gain(8.0);
        assert_eq!(mic.gain(), MAX_INPUT_GAIN);
        feed.push(&[0.1; 2000]);
        let mut out = vec![0.0; 2000];
        mic.read(&mut out);
        assert!(out[0] < 0.2, "ramped: {}", out[0]);
        assert!((out[1999] - 0.4).abs() < 1e-6);
        mic.set_gain(f32::NAN);
        assert_eq!(mic.gain(), 1.0);
        mic.set_gain(10.0);
        feed.push(&[0.5; 1000]);
        let mut out = vec![0.0; 1000];
        mic.read(&mut out);
        assert_eq!(out[999], 1.0);
        drop(mic);
        assert!(!feed.is_connected());
    }

    #[test]
    fn level_follows_firestorm_tuning_scale() {
        assert_eq!(tuning_level(0.0), 0.0);
        assert!((tuning_level(1.0) - 0.8).abs() < 1e-6);
        assert!((tuning_level(0.01) - 0.4).abs() < 1e-6);
        assert_eq!(tuning_level(1e-5), 0.0);

        let (mut feed, mic) = MicCapture::virtual_input();
        assert_eq!(mic.level(), 0.0);
        // 300 ms of a 0.5 sine: rms 0.354 -> 0.8 + 0.2 log10(0.354) = 0.71.
        feed.push(&sine(14_400, 0.5));
        assert!((mic.level() - 0.71).abs() < 0.01, "{}", mic.level());
        // Silence brings it back down once the window has passed.
        feed.push(&[0.0; 14_400]);
        assert_eq!(mic.level(), 0.0);
    }

    #[test]
    fn ring_overflow_and_skip() {
        let (mut feed, mic) = MicCapture::virtual_input();
        assert_eq!(feed.push(&vec![0.1; RING_SAMPLES + 500]), RING_SAMPLES);
        assert_eq!(mic.samples_captured(), (RING_SAMPLES + 500) as u64);
        assert_eq!(mic.skip(RING_SAMPLES - 10), RING_SAMPLES - 10);
        assert_eq!(mic.available(), 10);
        assert_eq!(mic.skip(100), 10);
        assert_eq!(mic.available(), 0);
        // Clones share the ring.
        let other = mic.clone();
        feed.push(&[0.3; 4]);
        assert_eq!(other.available(), 4);
        mic.set_device(Some("ignored".into()));
    }

    #[test]
    fn adapter_downmixes_and_resamples() {
        // 44.1 kHz stereo i16, left = right = 0.5 full scale.
        let mut a = InputAdapter::new(44_100, 2);
        let half = i16::from_sample(0.5f32);
        let data = vec![half; 4410 * 2];
        let mut total = 0;
        for _ in 0..10 {
            let out = a.convert(&data);
            total += out.len();
            assert!(out.iter().skip(4).all(|&v| (v - 0.5).abs() < 1e-3));
        }
        assert!((47_990..=48_000).contains(&total), "{total}");

        // 48 kHz 4 channels f32: averaged, no resampling.
        let mut a = InputAdapter::new(48_000, 4);
        assert_eq!(a.convert(&[1.0f32, 0.0, 0.0, 1.0, 0.2, 0.2, 0.2, 0.2]), [0.5, 0.2]);
    }

    #[test]
    fn input_adapter_reads_a_24_bit_source() {
        // 48 kHz stereo I24 (a 24-bit source of the PulseAudio host): averaged.
        let half = cpal::I24::new(1 << 22).expect("in range");
        let mut a = InputAdapter::new(48_000, 2);
        let out = a.convert(&[half, half, half, cpal::I24::EQUILIBRIUM]);
        assert!((out[0] - 0.5).abs() < 1e-6 && (out[1] - 0.25).abs() < 1e-6, "{out:?}");
    }
}
