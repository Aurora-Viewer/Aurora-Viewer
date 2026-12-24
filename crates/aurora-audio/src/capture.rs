// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llvoiceclient.cpp, newview/llvoiceclient.h,
//   newview/llvoicewebrtc.cpp, llwebrtc/llwebrtc.cpp
//     Copyright (C) 2010-2023, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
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
use std::time::Duration;

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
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

/// Requests to the capture thread.
enum MicCmd {
    SetDevice(Option<String>),
    /// [`MicShared::paused`] changed: close or reopen the device.
    Pause,
}

struct MicInner {
    shared: Arc<MicShared>,
    cons: Mutex<rtrb::Consumer<f32>>,
    /// `None` for a virtual input.
    ctl: Mutex<Option<Sender<MicCmd>>>,
    thread: Mutex<Option<thread::JoinHandle<()>>>,
}

impl Drop for MicInner {
    /// Closing the control channel stops the capture thread within a few
    /// milliseconds, but its last step, dropping the cpal stream, waits for
    /// the audio driver, which can hang (#2635). The last clone is dropped
    /// on the main thread (voice turned off, `voice.rs`), so it never waits:
    /// the thread is joined by a short-lived closer instead. A new
    /// microphone may open meanwhile: it gets its own thread, stream and
    /// ring.
    fn drop(&mut self) {
        drop(self.ctl.lock().take());
        if let Some(h) = self.thread.lock().take() {
            close_in_background(h, CLOSE_WARN_AFTER);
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
        let start = std::time::Instant::now();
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
    fn with_ring() -> (MicWriter, Self) {
        let shared = Arc::new(MicShared::new());
        let (prod, cons) = rtrb::RingBuffer::<f32>::new(RING_SAMPLES);
        let writer = MicWriter::new(prod, shared.clone());
        let mic = Self {
            inner: Arc::new(MicInner {
                shared,
                cons: Mutex::new(cons),
                ctl: Mutex::new(None),
                thread: Mutex::new(None),
            }),
        };
        (writer, mic)
    }

    /// Opens the input device called `device` (`None` = system default; a
    /// missing device falls back to the default, which is logged) and starts
    /// capturing on a dedicated thread.
    ///
    /// Fails with [`AudioError::NoDevice`] when there is no input device at
    /// all. Once open, a lost device is reopened in the background.
    pub fn open(device: Option<String>) -> Result<Self, AudioError> {
        Self::open_with(device, false)
    }

    /// [`MicCapture::open`], already paused when `paused` is set: the
    /// capture thread starts but the device stays closed (no OS microphone
    /// indicator) until [`MicCapture::set_paused`]`(false)`. Still fails with
    /// [`AudioError::NoDevice`] when there is no input device at all.
    pub fn open_with(device: Option<String>, paused: bool) -> Result<Self, AudioError> {
        let (writer, mic) = Self::with_ring();
        mic.inner.shared.paused.store(paused, Ordering::Relaxed);
        let writer = Arc::new(Mutex::new(writer));
        let (ready_tx, ready_rx) = bounded::<Result<(), AudioError>>(1);
        let (ctl_tx, ctl_rx) = unbounded::<MicCmd>();
        let shared = mic.inner.shared.clone();
        let handle = thread::Builder::new()
            .name("aurora-audio-in".into())
            .spawn(move || capture_main(writer, shared, device, ready_tx, ctl_rx))
            .map_err(|e| AudioError::Device(e.to_string()))?;
        *mic.inner.ctl.lock() = Some(ctl_tx);
        match ready_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => {
                *mic.inner.thread.lock() = Some(handle);
                Ok(mic)
            }
            Ok(Err(e)) => {
                close_in_background(handle, CLOSE_WARN_AFTER);
                Err(e)
            }
            // Do not block on a wedged driver: the thread is detached.
            Err(_) => Err(AudioError::Device("audio input did not start".into())),
        }
    }

    /// A microphone without a device, fed by the returned [`MicFeed`] (tests,
    /// or injecting a sound file into voice). Gain and metering apply.
    pub fn virtual_input() -> (MicFeed, Self) {
        let (writer, mic) = Self::with_ring();
        *mic.inner.shared.device.lock() = "virtual".to_string();
        (
            MicFeed {
                writer,
                processor: None,
                input: [0.0; BLOCK],
                fill: 0,
            },
            mic,
        )
    }

    /// Switches to another input device (`None` = system default), keeping
    /// the gain. No effect on a virtual input.
    pub fn set_device(&self, name: Option<String>) {
        if let Some(tx) = self.inner.ctl.lock().as_ref() {
            let _ = tx.send(MicCmd::SetDevice(name));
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
            && let Some(tx) = self.inner.ctl.lock().as_ref()
        {
            let _ = tx.send(MicCmd::Pause);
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

fn capture_main(
    writer: Arc<Mutex<MicWriter>>,
    shared: Arc<MicShared>,
    mut wanted: Option<String>,
    ready_tx: Sender<Result<(), AudioError>>,
    ctl: Receiver<MicCmd>,
) {
    let mut ready = Some(ready_tx);
    let mut warned = false;
    let mut processor: Option<Processor> = None;
    let mut input = [0.0; BLOCK];
    let mut output = [0.0; BLOCK];
    let mut fill = 0;
    loop {
        if shared.paused.load(Ordering::Relaxed) {
            // Held closed: tell `open_with` whether a device exists at all,
            // then wait for a resume, a device change or the close.
            if let Some(tx) = ready.take() {
                let found = devices::pick(Direction::Input, wanted.as_deref()).is_some();
                let _ = tx.send(if found { Ok(()) } else { Err(AudioError::NoDevice) });
                if !found {
                    return;
                }
                log::info!("audio input: paused");
            }
            match ctl.recv() {
                Ok(MicCmd::SetDevice(name)) => wanted = name,
                Ok(MicCmd::Pause) => {}
                Err(_) => return,
            }
            continue;
        }
        let mut reopen_now = false;
        let (raw_prod, mut raw_cons) = rtrb::RingBuffer::new(RING_SAMPLES);
        let raw_prod = Arc::new(Mutex::new(raw_prod));
        match open_input(&raw_prod, wanted.as_deref(), &shared) {
            Ok((stream, name, fallback, failed, device)) => {
                log::info!("audio input: {name}");
                warned = false;
                *shared.device.lock() = name;
                shared.fallback.store(fallback, Ordering::Relaxed);
                if let Some(tx) = ready.take() {
                    let _ = tx.send(Ok(()));
                }
                let mut last = shared.captured.load(Ordering::Relaxed);
                let mut last_check = std::time::Instant::now();
                let watch = if wanted.is_none() {
                    devices::DefaultWatch::new(Direction::Input, &device)
                } else {
                    None
                };
                let mut last_watch = std::time::Instant::now();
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
                            writer.lock().write(&output);
                            fill = 0;
                        }
                    }
                    match ctl.recv_timeout(Duration::from_millis(5)) {
                        Ok(MicCmd::SetDevice(name)) => {
                            if name != wanted {
                                wanted = name;
                                reopen_now = true;
                                break;
                            }
                        }
                        Ok(MicCmd::Pause) => {
                            if shared.paused.load(Ordering::Relaxed) {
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
                                last_check = std::time::Instant::now();
                            }
                            if let Some(watch) = &watch
                                && last_watch.elapsed() >= devices::DefaultWatch::EVERY
                            {
                                last_watch = std::time::Instant::now();
                                if watch.changed() {
                                    log::info!("audio input: the default device changed; reopening");
                                    reopen_now = true;
                                    break;
                                }
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                drop(stream);
                shared.device.lock().clear();
                writer.lock().reset_meter();
                processor = None;
                fill = 0;
            }
            Err(e) => {
                if let Some(tx) = ready.take() {
                    let _ = tx.send(Err(e));
                    return;
                }
                if warned {
                    log::debug!("audio input reopen failed: {e}");
                } else {
                    log::warn!("audio input reopen failed: {e}");
                    warned = true;
                }
            }
        }
        if reopen_now {
            continue;
        }
        match ctl.recv_timeout(Duration::from_secs(1)) {
            Ok(MicCmd::SetDevice(name)) => wanted = name,
            Ok(MicCmd::Pause) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

type Opened = (cpal::Stream, String, bool, Arc<AtomicBool>, cpal::Device);

/// Opens `name` (or the default input). A named device that is missing or
/// fails to open falls back to the default one.
fn open_input(writer: &Arc<Mutex<rtrb::Producer<f32>>>, name: Option<&str>, shared: &Arc<MicShared>) -> Result<Opened, AudioError> {
    let picked = devices::pick(Direction::Input, name).ok_or(AudioError::NoDevice)?;
    match open_input_device(writer, &picked.device, shared) {
        Ok((stream, failed)) => Ok((stream, devices::device_name(&picked.device), picked.fallback, failed, picked.device)),
        Err(e) if name.is_some() && !picked.fallback => {
            log::warn!("audio input device {name:?} cannot be opened ({e}); using the default");
            let picked = devices::pick(Direction::Input, None).ok_or(AudioError::NoDevice)?;
            let (stream, failed) = open_input_device(writer, &picked.device, shared)?;
            Ok((stream, devices::device_name(&picked.device), true, failed, picked.device))
        }
        Err(e) => Err(e),
    }
}

fn open_input_device(
    writer: &Arc<Mutex<rtrb::Producer<f32>>>,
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
    writer: &Arc<Mutex<rtrb::Producer<f32>>>,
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
        let (_writer, mic) = MicCapture::with_ring();
        let (tx, rx) = unbounded();
        *mic.inner.ctl.lock() = Some(tx);
        assert!(!mic.is_paused());
        // called every frame: the thread is told once per change
        for _ in 0..3 {
            mic.set_paused(true);
        }
        assert!(mic.is_paused());
        assert!(matches!(rx.try_recv(), Ok(MicCmd::Pause)));
        assert!(rx.try_recv().is_err());
        mic.set_paused(false);
        mic.set_paused(false);
        assert!(!mic.is_paused());
        assert!(matches!(rx.try_recv(), Ok(MicCmd::Pause)));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn closing_never_waits_for_a_stuck_device() {
        let (_writer, mic) = MicCapture::with_ring();
        let (release_tx, release_rx) = bounded::<()>(0);
        let (done_tx, done_rx) = bounded::<()>(1);
        // Stands in for a capture thread whose driver never releases the
        // device: it ignores the closed control channel and waits.
        let stuck = thread::spawn(move || {
            let _ = release_rx.recv();
            let _ = done_tx.send(());
        });
        *mic.inner.thread.lock() = Some(stuck);
        let start = std::time::Instant::now();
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
        let start = std::time::Instant::now();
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
