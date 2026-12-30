// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llappviewer.cpp, newview/llappviewer.h
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Frame pacing: a frame reads its input only once the GPU is at most one
//! frame behind, so that what it shows is the input of the moment it is
//! drawn and not the input of a frame that waited in a queue (#1484).
//!
//! A frame goes through three stages: the main thread (input, interface,
//! packet), the render thread (encoding, `submit`, `present`) and the GPU
//! behind the swapchain. When the GPU sets the pace, the stages ahead of it
//! fill up: the main thread waits for the render thread after it has read
//! the input, the render thread waits for a swapchain image, the swapchain
//! holds the frames the GPU has not drawn yet. The frame rate is the same,
//! but a mouse move takes three or four frames to reach the screen, about
//! 60 ms at 60 frames per second, where the frame limiter, which leaves the
//! stages empty, shows it in one or two.
//!
//! So once it has handed frame N over, the main thread waits, at the place
//! of the frame limiter and before the events of the next frame are read,
//! until the GPU has finished frame N−1 ([`GpuFrames`]). The news comes from
//! the render thread: a poll at the start of each frame's job when the
//! frame before is already done, else a wait on the device once it has
//! presented frame N (never the main thread's: it would stall the render
//! thread's `submit` and `present`). Frame N+1 then reads its input while the GPU
//! draws frame N, and is ready by the time it is done: the GPU keeps a
//! frame to draw, and nothing else waits in front of it.
//!
//! The wait is only free when the GPU alone sets the pace. With M the main
//! thread's time on a frame, R the render thread's (its swapchain wait
//! left out) and G the GPU's, the paced frame period is
//! `max(M, (M + R + G) / 2)` against `max(M, R, G)` without the wait: the
//! same when `G ≥ M + R`, up to a third slower when the three are close.
//! That is a busy region on a fast card, or two viewers sharing one, where
//! 0.8.4 lost a quarter of its frame rate (#1711). So [`Gate`] keeps the
//! wait on only while the GPU time covers the other two, and the render
//! thread skips its own wait on the device with it ([`GpuFrames::active`]):
//! the frames then overlap as they did before the pacing.
//!
//! The gate's changes stay smooth. On 2026-12-12 at KB, where the GPU and
//! the two threads were within a few percent of each other, the gate kept
//! turning off for a few frames and on again, and each time it turned on,
//! the picture jumped:
//!
//! - **It turns only on a lasting change** ([`Gate::update`]): a heavier
//!   interface frame or a burst of packets turned it off for 3 to 55
//!   frames.
//! - **It drains the queue over several frames.** While it is off, two
//!   frames more wait in front of the GPU. The first wait once it was on
//!   again lasted the three frames ahead (21 to 27 ms on a 7.7 ms GPU
//!   frame), and the next frame read its input that much later. So while
//!   that queue drains, a frame waits, on both threads, at most until its
//!   input is the frames' pace before the gate turned on, and a quarter,
//!   old ([`Gate::period_cap`], [`GpuFrames::bound`]): the queue
//!   shrinks by that quarter each frame and the picture moves a quarter
//!   faster for a few frames instead of jumping. Once a wait ends on the
//!   news, the queue has drained and the waits are bounded no more: that
//!   pace is the GPU's or vsync's, which the GPU's own time would not tell
//!   apart (a 5 ms GPU frame under a 16.7 ms vsync). Nor is it taken for
//!   less than the last few frames lasted, the middle one of five: it is
//!   learnt slowly, and right after the viewer's quick first frames it was
//!   a fraction of a slow card's. (Those frames and not the GPU's time,
//!   which a large window on a small integrated card measured at three
//!   quarters of them.)
//!
//! The Legacy Viewer reads the input, draws and swaps on one thread
//! (`LLAppViewer::mainLoop`, indra/newview/llappviewer.cpp): only the
//! driver's queue lies between its input and the screen. Aurora's render
//! thread adds a stage, which this wait keeps from adding latency.
//!
//! AURORA_FRAME_PACING=0 turns it off (comparison).

use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Submissions kept: the frames the main thread can still wait for.
const KEPT: usize = 4;

/// The GPU submission of each frame, newest last, and the frames the GPU
/// is known to have finished. The thread that submits writes both (the
/// render thread, which waits on the device itself: a wait on the device
/// from the main thread holds the device's locks and stalls the render
/// thread's `submit` and `present`); the main thread only waits for the
/// news, before it reads the input.
pub(crate) struct GpuFrames<T> {
    pub enabled: bool,
    /// The GPU sets the pace now ([`Gate`], set by the main thread): both
    /// threads wait. Off, neither does.
    active: AtomicBool,
    submitted: Mutex<VecDeque<(u64, T)>>,
    /// Every frame up to this one is finished on the GPU.
    finished: Mutex<Option<u64>>,
    news: Condvar,
    /// While a queue drains ([`Gate::period_cap`]): once frame `.0` is
    /// handed over, the waits for the frame before it end by `.1`. Set by
    /// the main thread before it turns the waits on, so that the first
    /// wait of both threads is bounded too.
    bound: Mutex<Option<(u64, Instant)>>,
}

impl<T: Clone> GpuFrames<T> {
    pub fn new(enabled: bool) -> GpuFrames<T> {
        GpuFrames {
            enabled,
            active: AtomicBool::new(false),
            submitted: Mutex::new(VecDeque::with_capacity(KEPT)),
            finished: Mutex::new(None),
            news: Condvar::new(),
            bound: Mutex::new(None),
        }
    }

    /// Pacing on and the GPU the limit: the frames wait for it.
    pub fn active(&self) -> bool {
        // (acquire: the bound set before it is seen with it)
        self.enabled && self.active.load(Ordering::Acquire)
    }

    pub fn set_active(&self, on: bool) {
        self.active.store(on, Ordering::Release);
    }

    /// The bound of the waits once `frame` is handed over (None: no bound,
    /// no queue drains).
    pub fn set_bound(&self, frame: u64, until: Option<Instant>) {
        *self.bound.lock() = until.map(|until| (frame, until));
    }

    /// The bound of the waits once `frame` is handed over: that of `frame`,
    /// or of a later frame when the main thread is already past it (a
    /// later bound, never an earlier one). None when the waits are not
    /// bounded.
    pub fn bound(&self, frame: u64) -> Option<Instant> {
        self.bound.lock().filter(|(f, _)| *f >= frame).map(|(_, until)| until)
    }

    /// Every frame up to `frame` is finished on the GPU (the newest one
    /// submitted, and those that submitted nothing).
    pub fn finished_through(&self, frame: u64) {
        let mut f = self.finished.lock();
        if f.is_none_or(|done| done < frame) {
            *f = Some(frame);
            self.news.notify_all();
        }
    }

    /// Wait until `frame` is finished on the GPU, not past `deadline`:
    /// false when it is not by then.
    pub fn wait_finished(&self, frame: u64, deadline: Instant) -> bool {
        let mut f = self.finished.lock();
        while f.is_none_or(|done| done < frame) {
            if self.news.wait_until(&mut f, deadline).timed_out() {
                return f.is_some_and(|done| done >= frame);
            }
        }
        true
    }

    /// Frame `frame` submitted its work as `index`.
    pub fn submitted(&self, frame: u64, index: T) {
        let mut s = self.submitted.lock();
        if s.len() == KEPT {
            s.pop_front();
        }
        s.push_back((frame, index));
    }

    /// The submission of the newest frame older than `frame`: what has to
    /// be finished before the frame after `frame` reads its input. None
    /// when no such frame was submitted (start, frames not drawn).
    pub fn before(&self, frame: u64) -> Option<T> {
        let s = self.submitted.lock();
        s.iter().rev().find(|(f, _)| *f < frame).map(|(_, index)| index.clone())
    }
}

/// On unless AURORA_FRAME_PACING says `0`, `off`, `false` or `no`.
pub fn wanted(var: Option<&str>) -> bool {
    !matches!(
        var.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "off" | "false" | "no")
    )
}

/// What the main thread could do more, in ms, in frames that last `period`: M,
/// R and G of the module comment, G for frames that wait for the GPU.
pub fn spare(period: f32, main: f32, render: f32, gpu: Option<f32>) -> f32 {
    let paced = gpu.map_or(f32::INFINITY, |gpu| 2.0 * period - main - render - gpu);
    (period - main).min(paced).max(0.0)
}

/// AURORA_FRAME_PACING=always: the wait on every frame, whoever sets the
/// pace (0.8.4, to compare with the [`Gate`]).
pub fn always(var: Option<&str>) -> bool {
    var.is_some_and(|v| v.trim().eq_ignore_ascii_case("always"))
}

/// Whether the GPU sets the pace alone, `G ≥ M + R` (module comment), on
/// times smoothed over about ten frames. The margins keep a scene close to
/// the line from switching every frame: on past 5 % above it, off past 5 %
/// below, and only once the times have called for the change for
/// [`Gate::HOLD`].
#[derive(Default)]
pub(crate) struct Gate {
    /// Smoothed main, render and GPU times (ms); None before the first.
    times: Option<[f32; 3]>,
    on: bool,
    /// Since when the times have called for the other state.
    turning: Option<Instant>,
    /// The time between two frames' inputs while they do not wait for the
    /// GPU (ms, smoothed): the pace of the stage that sets it, the GPU,
    /// vsync or a thread.
    period: Option<f32>,
    /// The last few of those times, as they were (ms).
    recent: [f32; Gate::RECENT],
    /// Frames left in which the queue left from the gate being off drains
    /// ([`Gate::period_cap`]); 0 once it has.
    draining: u32,
    /// AURORA_FRAME_PACING=always: always on.
    always: bool,
}

impl Gate {
    const SMOOTHING: f32 = 0.1;
    const ON: f32 = 1.05;
    const OFF: f32 = 0.95;
    /// How long the times must call for the other state before the gate
    /// turns: longer than the excursions seen at KB (55 frames, 0.43 s). A
    /// lasting change costs at most this long of a slightly lower frame
    /// rate (on while the threads set the pace) or of two frames more of
    /// latency (off while the GPU does).
    const HOLD: Duration = Duration::from_millis(500);
    /// What a frame's period from its input may take past the frames' pace
    /// while a queue drains (module comment): a quarter of it, 2 ms at
    /// least. Two frames queued drain in about eight.
    const DRAIN: f32 = 0.25;
    const DRAIN_MS: f32 = 2.0;
    /// The longest a drain lasts, in frames: past it, a queue that has not
    /// drained (a pace that changed as the gate turned) is waited for at
    /// once, as before.
    const DRAIN_FRAMES: u32 = 30;
    /// The frames whose middle time is the least the pace is taken for as
    /// the gate turns on: a hitch among them does not count, nor do the two
    /// quick frames after it, which come while the queue fills again.
    const RECENT: usize = 5;

    pub fn new(always: bool) -> Gate {
        Gate { always, ..Gate::default() }
    }

    /// One frame's times (ms), at `now`; whether the frames should wait for
    /// the GPU. No GPU time (no timestamp queries): the GPU is not known to
    /// be the limit, the frames overlap as without pacing, at once.
    pub fn update(&mut self, main: f32, render: f32, gpu: Option<f32>, now: Instant) -> bool {
        if self.always {
            return true;
        }
        let Some(gpu) = gpu else {
            self.times = None;
            self.on = false;
            self.turning = None;
            self.draining = 0;
            return false;
        };
        let frame = [main.max(0.0), render.max(0.0), gpu.max(0.0)];
        let t = match self.times {
            Some(mut t) => {
                for (s, n) in t.iter_mut().zip(frame) {
                    *s += (n - *s) * Self::SMOOTHING;
                }
                t
            }
            None => frame,
        };
        self.times = Some(t);
        self.draining = self.draining.saturating_sub(1);
        let cpu = t[0] + t[1];
        let wanted = if self.on { t[2] >= cpu * Self::OFF } else { t[2] > cpu * Self::ON };
        if wanted == self.on {
            self.turning = None;
        } else {
            let since = *self.turning.get_or_insert(now);
            if now.saturating_duration_since(since) >= Self::HOLD {
                self.on = wanted;
                self.turning = None;
                // on: the frames queued meanwhile drain
                self.draining = if wanted { Self::DRAIN_FRAMES } else { 0 };
                if wanted {
                    // (a pace still learnt from quicker frames, the viewer's
                    // first, ended the waits before the queue had drained,
                    // and it was waited for at once after DRAIN_FRAMES)
                    let mut recent = self.recent;
                    recent.sort_by(f32::total_cmp);
                    self.period = self.period.map(|p| p.max(recent[Self::RECENT / 2]));
                }
            }
        }
        self.on
    }

    /// A frame read its input `ms` after the one before, which did not wait
    /// for the GPU: the frames' pace while the gate is off. (A hitch counts
    /// as twice the pace at most.)
    pub fn unpaced_period(&mut self, ms: f32) {
        let ms = ms.max(0.0);
        self.recent.rotate_left(1);
        self.recent[Self::RECENT - 1] = ms;
        self.period = Some(match self.period {
            Some(p) => p + (ms.min(p.max(1.0) * 2.0) - p) * Self::SMOOTHING,
            None => ms,
        });
    }

    /// A wait for the GPU ended on the news, before its bound: the queue
    /// has drained.
    pub fn drained(&mut self) {
        self.draining = 0;
    }

    /// While the queue left from the gate being off drains, how long after
    /// its input a frame waits for the GPU at most, on both threads: the
    /// frames' pace before the gate turned on, and a quarter (module
    /// comment). None otherwise: the waits end on the news alone. None too
    /// before that pace is known, and with AURORA_FRAME_PACING=always
    /// (0.8.4's wait, to compare).
    pub fn period_cap(&self) -> Option<Duration> {
        if self.always || self.draining == 0 {
            return None;
        }
        let p = self.period?;
        let ms = p + (p * Self::DRAIN).max(Self::DRAIN_MS);
        Duration::try_from_secs_f32(ms / 1000.0).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three stages, one frame at a time: the main thread builds for
    /// `build` ms, the render thread holds a frame `render` ms after its
    /// swapchain image, the GPU draws one in `gpu` ms, the swapchain lets
    /// two frames wait for it. Times in ms.
    struct Pipeline {
        build: f32,
        render: f32,
        gpu: f32,
        render_free: f32,
        /// When the GPU finishes each frame, in order.
        done: Vec<f32>,
        now: f32,
    }

    impl Pipeline {
        fn new(build: f32, render: f32, gpu: f32) -> Pipeline {
            Pipeline {
                build,
                render,
                gpu,
                render_free: 0.0,
                done: Vec::new(),
                now: 0.0,
            }
        }

        /// One frame; with `paced`, the wait of this module: on the main
        /// thread after the hand-over, on the render thread once the frame
        /// is presented, both until the GPU is through the frame before,
        /// and at most until this frame's input is `cap` old
        /// ([`Gate::period_cap`]; without it, `GPU_WAIT` after the
        /// hand-over). Returns when it read its input, the time from its
        /// input to the end of its GPU work, and when it was handed over.
        fn frame(&mut self, paced: bool, cap: Option<f32>) -> (f32, f32, f32) {
            let input = self.now;
            self.now += self.build;
            self.now = self.now.max(self.render_free);
            let handed = self.now;
            // the swapchain: an image once fewer than two frames still wait
            // for the GPU
            let n = self.done.len();
            let image = if n >= 2 { self.done[n - 2] } else { 0.0 };
            let present = handed.max(image) + self.render;
            let start = self.done.last().copied().unwrap_or(0.0).max(present);
            self.done.push(start + self.gpu);
            self.render_free = present;
            if paced && n >= 1 {
                let until = cap.map_or(handed + 100.0, |c| input + c);
                let news = self.done[n - 1].min(until);
                self.render_free = present.max(news);
                self.now = self.now.max(news);
            }
            (input, start + self.gpu - input, handed)
        }
    }

    fn at(start: Instant, ms: f32) -> Instant {
        start + Duration::from_secs_f32(ms / 1000.0)
    }

    fn ms(d: Duration) -> f32 {
        d.as_secs_f32() * 1000.0
    }

    /// Mean input-to-GPU-done latency and frame period, once settled.
    fn run(build: f32, render: f32, gpu: f32, paced: bool) -> (f32, f32) {
        run_with(build, render, gpu, |_| (paced, None))
    }

    /// Same, the wait decided and bounded by [`Gate`] each frame, which
    /// learns the frames' pace from those that do not wait.
    fn run_gated(build: f32, render: f32, gpu: f32) -> (f32, f32) {
        let mut gate = Gate::default();
        let start = Instant::now();
        let mut last: Option<(f32, bool)> = None;
        run_with(build, render, gpu, |now| {
            if let Some((input, false)) = last {
                gate.unpaced_period(now - input);
            }
            let on = gate.update(build, render, Some(gpu), at(start, now));
            last = Some((now, on));
            (on, gate.period_cap().map(ms))
        })
    }

    /// `paced` is asked, at each frame's input (ms), whether it waits and
    /// its bound.
    fn run_with(build: f32, render: f32, gpu: f32, mut paced: impl FnMut(f32) -> (bool, Option<f32>)) -> (f32, f32) {
        let mut p = Pipeline::new(build, render, gpu);
        let frames = 400;
        let (mut latency, mut first, mut last) = (0.0, 0.0, 0.0);
        for i in 0..frames {
            let (on, cap) = paced(p.now);
            let (_, l, handed) = p.frame(on, cap);
            if i == frames / 2 {
                first = handed;
            }
            if i >= frames / 2 {
                latency += l;
                last = handed;
            }
        }
        let n = (frames - frames / 2) as f32;
        (latency / n, (last - first) / (n - 1.0))
    }

    #[test]
    fn a_gpu_bound_frame_keeps_its_rate_with_fresher_input() {
        let (late, period_off) = run(4.0, 3.0, 16.0, false);
        let (fresh, period_on) = run(4.0, 3.0, 16.0, true);
        // the GPU sets the pace either way
        assert!((period_off - 16.0).abs() < 0.01, "{period_off}");
        assert!((period_on - 16.0).abs() < 0.01, "{period_on}");
        // three frames and more in front of the GPU, then about two: the
        // frame drawn, and the one that reads its input meanwhile
        assert!(late > 55.0, "without pacing: {late}");
        assert!(fresh < 33.0, "with pacing: {fresh} (without: {late})");
    }

    #[test]
    fn balanced_stages_keep_their_rate_behind_the_gate() {
        // a busy region on a fast card, two viewers on one card: the three
        // stages close to each other (#1711)
        for (build, render, gpu) in [(8.0, 6.0, 7.0), (10.0, 8.0, 8.0), (12.0, 9.0, 11.0), (5.0, 7.0, 8.0)] {
            let bound = f32::max(build, f32::max(render, gpu));
            let (_, free) = run(build, render, gpu, false);
            let (_, always) = run(build, render, gpu, true);
            let (_, gated) = run_gated(build, render, gpu);
            assert!((free - bound).abs() < 0.01, "{free} vs {bound}");
            // the wait on every frame: about (M + R + G) / 2, a fifth slower
            // and more
            assert!(always > bound * 1.18, "{always} vs {bound}");
            assert!((gated - bound).abs() < 0.01, "gated {gated} vs {bound}");
        }
    }

    #[test]
    fn the_gate_keeps_the_fresh_input_when_the_gpu_sets_the_pace() {
        let (late, _) = run(4.0, 3.0, 16.0, false);
        let (fresh, period) = run_gated(4.0, 3.0, 16.0);
        assert!((period - 16.0).abs() < 0.01, "{period}");
        assert!(fresh < 33.0, "gated: {fresh} (without: {late})");
    }

    /// Frames 8 ms apart for the gate.
    struct Clock {
        start: Instant,
        ms: f32,
    }

    impl Clock {
        fn new() -> Clock {
            Clock {
                start: Instant::now(),
                ms: 0.0,
            }
        }

        fn tick(&mut self, g: &mut Gate, main: f32, render: f32, gpu: Option<f32>) -> bool {
            self.ms += 8.0;
            g.update(main, render, gpu, at(self.start, self.ms))
        }
    }

    /// [`Gate::HOLD`] in frames of the [`Clock`], and a few frames for the
    /// smoothed times to cross the line.
    const TURN: std::ops::Range<usize> = 62..80;

    #[test]
    fn the_gate_follows_the_scene_with_a_margin() {
        let mut g = Gate::default();
        let mut c = Clock::new();
        // no GPU time: never on
        assert!(!c.tick(&mut g, 4.0, 3.0, None));
        // the GPU covers the CPU stages: on once that has lasted
        let on = (0..200).position(|_| c.tick(&mut g, 4.0, 3.0, Some(16.0)));
        assert!(on.is_some_and(|f| TURN.contains(&f)), "{on:?}");
        // just under the line: still on (margin)
        for _ in 0..200 {
            assert!(c.tick(&mut g, 4.0, 3.0, Some(6.9)));
        }
        // the scene gets lighter on the GPU: off once that has lasted
        let off = (0..200).position(|_| !c.tick(&mut g, 4.0, 3.0, Some(4.0)));
        assert!(off.is_some_and(|f| TURN.contains(&f)), "{off:?}");
        // just over the line: still off (margin)
        for _ in 0..200 {
            assert!(!c.tick(&mut g, 4.0, 3.0, Some(7.2)));
        }
        assert!((0..200).any(|_| c.tick(&mut g, 4.0, 3.0, Some(12.0))));
        // a frame without GPU time turns it off at once
        assert!(!c.tick(&mut g, 4.0, 3.0, None));
    }

    #[test]
    fn a_short_spike_does_not_turn_the_gate() {
        let mut g = Gate::default();
        let mut c = Clock::new();
        // KB on 2026-12-12: the GPU a little over the two threads
        for _ in 0..100 {
            c.tick(&mut g, 5.0, 2.3, Some(7.7));
        }
        assert!(c.tick(&mut g, 5.0, 2.3, Some(7.7)));
        // a 40 ms frame of the interface, then a quarter of a second of
        // heavier ones: on throughout
        assert!(c.tick(&mut g, 40.0, 2.3, Some(7.7)));
        for _ in 0..30 {
            assert!(c.tick(&mut g, 6.0, 2.3, Some(7.7)));
        }
        for _ in 0..200 {
            assert!(c.tick(&mut g, 5.0, 2.3, Some(7.7)));
        }
        // the main thread heavier for good: off, once that has lasted
        let off = (0..200).position(|_| !c.tick(&mut g, 7.0, 2.3, Some(7.7)));
        assert!(off.is_some_and(|f| TURN.contains(&f)), "{off:?}");
    }

    /// The steps between the inputs of 40 paced frames after 60 frames
    /// without the wait: the gate turning on with two frames more in the
    /// queue.
    fn input_steps(build: f32, render: f32, gpu: f32, cap: Option<f32>) -> Vec<f32> {
        let mut p = Pipeline::new(build, render, gpu);
        for _ in 0..60 {
            p.frame(false, None);
        }
        let inputs: Vec<f32> = (0..40).map(|_| p.frame(true, cap).0).collect();
        inputs.windows(2).map(|w| w[1] - w[0]).collect()
    }

    /// A gate just turned on, the frames' pace `period` ms before.
    fn just_on(period: f32) -> Gate {
        let mut g = Gate::default();
        let mut c = Clock::new();
        for _ in 0..10 {
            g.unpaced_period(period);
        }
        assert!((0..100).any(|_| c.tick(&mut g, 1.0, 1.0, Some(period))));
        g
    }

    #[test]
    fn the_gate_turning_on_drains_the_queue_over_several_frames() {
        // KB on 2026-12-12 (main thread 5 ms, render thread 2.7, GPU 7.7),
        // a GPU-bound scene, a light scene on a slow card
        for (build, render, gpu) in [(5.0, 2.7, 7.7), (4.0, 3.0, 16.0), (1.0, 1.0, 8.0)] {
            let cap = just_on(gpu).period_cap().map(ms).expect("draining");
            assert!((cap - gpu - (gpu / 4.0).max(2.0)).abs() < 0.01, "{cap}");
            let worst = |steps: &[f32]| steps.iter().copied().fold(0.0, f32::max);
            // the whole queue in one wait: the next input comes more than
            // two and a half GPU frames later, a jump in the picture
            let at_once = input_steps(build, render, gpu, None);
            assert!(worst(&at_once) > 2.5 * gpu, "{at_once:?}");
            // a quarter of a GPU frame at a time, then the GPU's pace
            let drained = input_steps(build, render, gpu, Some(cap));
            assert!(worst(&drained) <= cap + 0.01, "{drained:?}");
            assert!(drained.iter().rev().take(10).all(|s| (s - gpu).abs() < 0.01), "{drained:?}");
        }
    }

    /// The steps between the inputs once the gate is on, on a card that takes
    /// `gpu` ms a frame after a few quick frames (the viewer's first, with
    /// next to nothing to draw), its time measured as `measured` of that.
    /// `disturbed`: what the main thread takes more in a frame, and the least
    /// the frame limiter lets it last. The steps of the frames that take more
    /// are left out, those of the limited frames are kept.
    fn steps_after_quick_frames(gpu: f32, measured: f32, disturbed: impl Fn(usize) -> (f32, f32)) -> Vec<f32> {
        let (build, render) = (3.0, 2.0);
        let mut gate = Gate::default();
        let start = Instant::now();
        let mut p = Pipeline::new(build, render, 1.0);
        let mut last: Option<(f32, bool)> = None;
        let mut steps = Vec::new();
        for i in 0..200 {
            p.gpu = if i < 8 { 1.0 } else { gpu };
            match last {
                Some((input, false)) => gate.unpaced_period(p.now - input),
                Some((input, true)) if disturbed(i - 1).0 == 0.0 => steps.push(p.now - input),
                _ => {}
            }
            let (more, limit) = disturbed(i);
            p.build = build + more;
            let on = gate.update(p.build, render, Some(p.gpu * measured), at(start, p.now));
            last = Some((p.now, on));
            let (input, ..) = p.frame(on, gate.period_cap().map(ms));
            p.now = p.now.max(input + limit);
        }
        steps
    }

    #[test]
    fn the_queue_of_a_slow_card_drains_after_quick_first_frames() {
        // a small integrated card, default and high graphics (2026-12-28):
        // the pace learnt from the quick frames was a fraction of the
        // card's, each wait ended before it began, and after DRAIN_FRAMES
        // the whole queue was waited for in one frame. In a large window the
        // time measured on the card was three quarters of its real pace.
        for (gpu, measured) in [(36.5, 1.0), (70.0, 1.0), (43.0, 0.74), (63.0, 0.74)] {
            let steps = steps_after_quick_frames(gpu, measured, |_| (0.0, 0.0));
            let worst = steps.iter().copied().fold(0.0, f32::max);
            assert!(worst < 1.5 * gpu, "{worst} on a {gpu} ms card: {steps:?}");
            // the queue has drained: the card's pace
            assert!(steps.iter().rev().take(10).all(|s| (s - gpu).abs() < 0.01), "{steps:?}");
        }
    }

    #[test]
    fn a_hitch_or_a_frame_limit_as_the_waits_begin_leaves_the_drain_smooth() {
        // whichever frame it falls on. After a hitch the next frames come
        // quickly, as the queue has emptied: they are not the card's pace.
        for (gpu, measured) in [(36.5, 1.0), (43.0, 0.74), (63.0, 0.74), (70.0, 1.0)] {
            let smooth = |what: &str, disturbed: &dyn Fn(usize) -> (f32, f32)| {
                let steps = steps_after_quick_frames(gpu, measured, disturbed);
                let worst = steps.iter().copied().fold(0.0, f32::max);
                assert!(!steps.is_empty(), "{what}: no paced step on a {gpu} ms card");
                // (a limited frame lasts 1.5 times the card's by itself)
                assert!(worst <= 1.5 * gpu + 0.01, "{what}: {worst} on a {gpu} ms card: {steps:?}");
            };
            for frame in 4..60 {
                for hitch in [gpu, 100.0, 300.0] {
                    let more = |i| (if i == frame { hitch } else { 0.0 }, 0.0);
                    smooth(&format!("{hitch} ms more in frame {frame}"), &more);
                }
                let limit = 1.5 * gpu;
                let until = |i| (0.0, if i < frame { limit } else { 0.0 });
                smooth(&format!("limited until frame {frame}"), &until);
                let from = |i| (0.0, if i >= frame { limit } else { 0.0 });
                smooth(&format!("limited from frame {frame}"), &from);
            }
        }
    }

    #[test]
    fn the_waits_are_bounded_only_while_the_queue_drains() {
        // vsync at 60 Hz sets the pace, the GPU draws a frame in 5 ms: the
        // bound follows the pace, not the GPU's time
        let mut g = Gate::default();
        let mut c = Clock::new();
        g.unpaced_period(16.7);
        assert!((0..100).any(|_| c.tick(&mut g, 1.0, 1.0, Some(5.0))));
        let cap = g.period_cap().map(ms);
        assert!(cap.is_some_and(|c| (c - 16.7 * 1.25).abs() < 0.01), "{cap:?}");
        // a wait that ends on the news: drained, no bound any more
        g.drained();
        assert!(g.period_cap().is_none());
        // a queue that does not drain: no bound past DRAIN_FRAMES
        let mut g = just_on(8.0);
        for _ in 0..Gate::DRAIN_FRAMES - 1 {
            assert!(c.tick(&mut g, 1.0, 1.0, Some(8.0)));
            assert!(g.period_cap().is_some());
        }
        c.tick(&mut g, 1.0, 1.0, Some(8.0));
        assert!(g.period_cap().is_none());
        // off: no bound; nor before the pace is known
        let off = (0..100).position(|_| !c.tick(&mut g, 4.0, 4.0, Some(2.0)));
        assert!(off.is_some() && g.period_cap().is_none());
        let mut g = Gate::default();
        assert!((0..100).any(|_| c.tick(&mut g, 1.0, 1.0, Some(8.0))));
        assert!(g.period_cap().is_none());
        // a hitch moves the pace by twice it at most
        let mut g = just_on(8.0);
        g.unpaced_period(500.0);
        let cap = g.period_cap().map(ms);
        assert!(cap.is_some_and(|c| (c - 8.8 * 1.25).abs() < 0.01), "{cap:?}");
    }

    #[test]
    fn the_spare_time_of_the_main_thread_costs_no_frame() {
        // an old card, a new one, a balanced frame, the render thread and the
        // main thread that set the pace
        for (build, render, gpu) in [
            (40.0, 15.0, 85.0),
            (4.0, 3.0, 16.0),
            (8.0, 6.0, 8.5),
            (4.0, 12.0, 8.0),
            (20.0, 3.0, 5.0),
        ] {
            let paced = gpu > build + render;
            let lasts = |build| run(build, render, gpu, paced).1;
            let period = lasts(build);
            let more = spare(period, build, render, paced.then_some(gpu));
            assert!((lasts(build + more) - period).abs() < 0.01, "{build} + {more}: {period}");
            assert!(lasts(build + more + 2.0) > period + 0.9, "{build} + {more}: all of it");
            // and as much as frames of a given length allow (they may last 5 ms
            // less and 5 ms more by turns: over an odd number of them, the
            // mean is a little off)
            let more = spare(period + 5.0, build, render, paced.then_some(gpu));
            assert!((lasts(build + more) - period - 5.0).abs() < 0.03, "{build} + {more}: {period} + 5");
        }
        assert_eq!(spare(8.0, 12.0, 3.0, None), 0.0);
    }

    #[test]
    fn a_main_thread_bound_frame_does_not_wait() {
        let (_, free) = run(20.0, 3.0, 5.0, false);
        let (_, paced) = run(20.0, 3.0, 5.0, true);
        assert!((free - 20.0).abs() < 0.01, "{free}");
        assert!((paced - 20.0).abs() < 0.01, "{paced}");
    }

    #[test]
    fn a_render_thread_bound_frame_keeps_its_rate() {
        let (_, free) = run(4.0, 12.0, 8.0, false);
        let (_, paced) = run(4.0, 12.0, 8.0, true);
        assert!((free - 12.0).abs() < 0.01, "{free}");
        assert!((paced - 12.0).abs() < 0.01, "{paced}");
    }

    #[test]
    fn the_main_thread_waits_for_the_news_of_the_frame_before() {
        let frames = std::sync::Arc::new(GpuFrames::<()>::new(true));
        let soon = || Instant::now() + std::time::Duration::from_millis(20);
        assert!(!frames.wait_finished(0, soon()), "nothing finished yet");
        frames.finished_through(3);
        assert!(frames.wait_finished(2, soon()));
        assert!(frames.wait_finished(3, soon()));
        assert!(!frames.wait_finished(4, soon()));
        // older news does not move it back
        frames.finished_through(1);
        assert!(frames.wait_finished(3, soon()));
        // news from the render thread wakes the main thread
        let f = frames.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            f.finished_through(5);
        });
        assert!(frames.wait_finished(5, Instant::now() + std::time::Duration::from_secs(10)));
        t.join().expect("render thread");
    }

    #[test]
    fn the_frame_before_is_the_one_waited_for() {
        let frames = GpuFrames::new(true);
        assert_eq!(frames.before(0), None);
        frames.submitted(0, 'a');
        assert_eq!(frames.before(0), None);
        assert_eq!(frames.before(1), Some('a'));
        frames.submitted(1, 'b');
        frames.submitted(2, 'c');
        // after handing frame 2 over, the main thread waits for frame 1
        assert_eq!(frames.before(2), Some('b'));
        // a frame not drawn (no swapchain image): the one before it
        frames.submitted(4, 'e');
        assert_eq!(frames.before(4), Some('c'));
        for (f, c) in (5..10).zip('f'..) {
            frames.submitted(f, c);
        }
        assert_eq!(frames.before(2), None, "older than what is kept");
        assert_eq!(frames.before(9), Some('i'));
    }

    #[test]
    fn both_threads_read_the_bound_of_the_frame_handed_over() {
        let frames = GpuFrames::<()>::new(true);
        let until = Instant::now() + Duration::from_millis(10);
        assert_eq!(frames.bound(5), None, "no queue drains");
        frames.set_bound(5, Some(until));
        assert_eq!(frames.bound(5), Some(until));
        // the render thread late on frame 4: the later bound
        assert_eq!(frames.bound(4), Some(until));
        // never an older frame's
        assert_eq!(frames.bound(6), None);
        frames.set_bound(6, None);
        assert_eq!(frames.bound(5), None, "drained");
    }

    #[test]
    fn the_switch_only_turns_pacing_off_explicitly() {
        assert!(wanted(None));
        assert!(wanted(Some("1")));
        assert!(wanted(Some("always")));
        assert!(always(Some(" Always ")));
        assert!(!always(None) && !always(Some("1")));
        assert!(Gate::new(true).update(10.0, 8.0, None, Instant::now()));
        assert!(Gate::new(true).period_cap().is_none());
        assert!(!wanted(Some("0")));
        assert!(!wanted(Some(" Off ")));
        assert!(!wanted(Some("false")));
        assert!(!wanted(Some("no")));
    }
}
