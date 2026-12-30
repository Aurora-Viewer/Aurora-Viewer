//! The GPU device lost for good: a driver reset (TDR), a card removed or
//! taken by another program, its video memory exhausted. wgpu treats a loss
//! found while waiting on the device as fatal: `Device::poll` panics
//! (`handle_error_fatal`, wgpu 30) instead of returning an error. Once the
//! device-lost callback said so, nothing waits on the device any more and no
//! frame is built (main_thread.rs): a photo asked a minute after a driver
//! reset ended the session with a Rust panic (#1237). The viewer then closes
//! properly (app/gpu_stall.rs).
//!
//! A loss can also land during a wait, or between the check and the wait:
//! every wait on the device goes through [`poll_guarded`], which takes that
//! panic as the loss it is (the flag set, the wait given up) instead of
//! ending the render thread. The panic hook asks [`in_guarded_poll`] so the
//! session is not reported as a Rust panic (aurora-viewer logging.rs).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

thread_local! {
    static GUARDED: Cell<bool> = const { Cell::new(false) };
}

/// True while [`poll_guarded`] waits on this thread: a panic now whose
/// message is the loss ([`is_poll_loss_panic`]) is wgpu's answer to a
/// device lost during the wait, caught there.
pub fn in_guarded_poll() -> bool {
    GUARDED.with(Cell::get)
}

/// A panic message of wgpu's for a lost device ("Error in Device::poll:
/// Parent device is lost", wgpu-core's `DeviceError::Lost`); any other
/// panic during a guarded wait is a bug, reported as one.
pub fn is_loss_panic(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("device is lost") || message.contains("device lost")
}

/// wgpu's panic for a wait that found the device lost: the loss itself
/// ([`is_loss_panic`]), or the wait running out of memory, which wgpu-core
/// reports after losing the device (`Device::maintain` takes every error of
/// the fence through `handle_hal_error`, which loses the device on out of
/// memory too) and `Device::poll` then panics on ("Not enough memory
/// left."). Any other panic during a guarded wait is a bug.
pub fn is_poll_loss_panic(message: &str) -> bool {
    is_loss_panic(message) || (message.starts_with("Error in Device::poll:") && message.contains("Not enough memory left."))
}

/// `device.poll`, `None` when wgpu found the device lost during it
/// (`handle_error_fatal`, wgpu 30). The panic comes once wgpu-core has
/// returned its error, with none of its locks held, so the device stays
/// usable for the rest of the teardown; it is never waited on again.
pub fn poll_guarded(device: &wgpu::Device, poll: wgpu::PollType) -> Option<Result<wgpu::PollStatus, wgpu::PollError>> {
    let result = guarded(|| device.poll(poll));
    if result.is_none() {
        log::error!("GPU device lost during a wait on the GPU");
    }
    result
}

/// Runs `wait`, its panic for a lost device taken as the loss (`None`),
/// the flag the panic hook reads set meanwhile; another panic goes on.
fn guarded<T>(wait: impl FnOnce() -> T) -> Option<T> {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            GUARDED.with(|g| g.set(false));
        }
    }
    GUARDED.with(|g| g.set(true));
    let _reset = Reset;
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(wait)) {
        Ok(done) => Some(done),
        Err(payload) => {
            let message = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied());
            if message.is_some_and(is_poll_loss_panic) {
                None
            } else {
                std::panic::resume_unwind(payload)
            }
        }
    }
}

thread_local! {
    static STARTING: Cell<bool> = const { Cell::new(false) };
}

/// True while [`start_guarded`] runs on this thread: the panic hook leaves
/// a panic now to it when [`is_start_loss_panic`] says it is the device's
/// loss (aurora-viewer logging.rs).
pub fn in_guarded_start() -> bool {
    STARTING.with(Cell::get)
}

/// A panic of wgpu's for a device lost while a renderer starts: the loss
/// itself ([`is_loss_panic`]), or the first object made on the lost device,
/// which wgpu 30 returns invalid and then panics on ("Buffer with '' label
/// is invalid", from `create_buffer_init`). Any other panic there is a bug
/// and is reported as one.
pub fn is_start_loss_panic(message: &str) -> bool {
    is_loss_panic(message) || message.contains("label is invalid")
}

/// Makes a renderer right after a device loss, a panic in it for the
/// device's loss ([`is_start_loss_panic`]) returned as its message instead of
/// ending the process; another panic goes on. The card may still be
/// resetting: its new device is then lost while the renderer starts, and
/// wgpu answers the first buffer made on it (egui's, `create_buffer_init`,
/// wgpu 30 `util/device.rs`) with a panic, "Buffer with '' label is
/// invalid", rather than an error (#4508, the second loss "lost while
/// starting"). The caller takes it as a failed start (gpu_recovery.rs).
pub fn start_guarded<T>(start: impl FnOnce() -> T) -> Result<T, String> {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            STARTING.with(|g| g.set(false));
        }
    }
    STARTING.with(|g| g.set(true));
    let _reset = Reset;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(start)).map_err(|payload| {
        let message = payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()));
        match message {
            Some(message) if is_start_loss_panic(&message) => {
                // the run goes on: a VR step this start left is over
                crate::start_progress::vr_step_over();
                message
            }
            _ => std::panic::resume_unwind(payload),
        }
    })
}

thread_local! {
    static DROPPING: Cell<bool> = const { Cell::new(false) };
}

/// True while [`drop_guarded`] drops a lost device's renderer on this
/// thread: the panic hook leaves a panic now to it when
/// [`is_drop_loss_panic`] says it is the lost device's (aurora-viewer
/// logging.rs).
pub fn in_guarded_drop() -> bool {
    DROPPING.with(Cell::get)
}

/// The start of wgpu-core's panic in `Queue::drop` (wgpu 30
/// device/queue.rs) when the queue's last wait for idle fails with another
/// error than `Lost`: an unexpected Vulkan result, out of memory, a DX12
/// fence call.
const QUEUE_IDLE_ON_DROP: &str = "Unexpected error while waiting for queue idle on drop";

/// A panic of wgpu's while a lost device's objects are dropped: the loss
/// itself ([`is_loss_panic`]) or the queue's failed last wait
/// ([`QUEUE_IDLE_ON_DROP`]). Any other panic there is a bug and is reported
/// as one.
pub fn is_drop_loss_panic(message: &str) -> bool {
    is_loss_panic(message) || message.starts_with(QUEUE_IDLE_ON_DROP)
}

/// Runs `drop`, which drops the objects of a GPU device. When the device is
/// `lost`, wgpu's panic for it ([`is_drop_loss_panic`]) is taken instead of
/// ending the process (the panic hook logs it, with where wgpu panicked);
/// any other panic goes on, and so does every panic of a device not lost.
/// wgpu-core's `Queue::drop` panics when its last wait fails with anything
/// but `Lost`, before it retires its submissions: the recovery dropping the
/// lost renderer ended the session there (#3915). The root fix belongs to
/// the wgpu fork (#3693); this keeps the recovery going until it is in. The
/// rest of that queue (its pending writes, its encoders in flight) is
/// unwound without waiting for the GPU. Rust allows one panic at a time: a
/// second one while the rest of the renderer unwinds still aborts the
/// process. A clone of the queue a ray-tracer build still holds when the
/// device is lost (`Backend::follow_ray_tracing`'s worker) drops on that
/// worker, outside this guard.
pub(crate) fn drop_guarded(lost: bool, drop: impl FnOnce()) {
    if !lost {
        drop();
        return;
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            DROPPING.with(|g| g.set(false));
        }
    }
    DROPPING.with(|g| g.set(true));
    let _reset = Reset;
    if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(drop)) {
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied());
        // taken: logged once, by the panic hook (aurora-viewer logging.rs)
        if !message.is_some_and(is_drop_loss_panic) {
            std::panic::resume_unwind(payload);
        }
    }
}

thread_local! {
    /// The loss flag of the device whose interface [`ui_upload_guarded`] is
    /// uploading on this thread, while it does.
    static UI_UPLOAD: std::cell::RefCell<Option<Arc<AtomicBool>>> = const { std::cell::RefCell::new(None) };
}

/// True while [`ui_upload_guarded`] uploads an interface on this thread and
/// its device is lost: the panic hook leaves a panic now to it (aurora-viewer
/// logging.rs). wgpu-core loses the device inside the call that finds the
/// loss (`handle_hal_error` → `Device::lose`, which runs the device-lost
/// callback on that thread, wgpu 30), so the flag is set before egui-wgpu
/// panics on the staging buffer it was refused.
pub fn in_guarded_ui_upload() -> bool {
    UI_UPLOAD.with(|u| u.borrow().as_ref().is_some_and(|lost| lost.load(Ordering::Acquire)))
}

/// egui-wgpu's `update_buffers` for one interface, its panic taken as the
/// loss when the device is lost by then (`None`: nothing uploaded, the
/// frame draws no interface). Its staging writes can be the first calls of
/// a frame to find a loss that came after the frame's own checks: wgpu
/// gives no buffer and egui-wgpu panics ("Failed to create staging
/// buffer…", #3844, #4987, #5063). A panic with the device still working (a
/// buffer refused by a full card) is not the loss and goes on, reported.
pub(crate) fn ui_upload_guarded<T>(lost: &DeviceLost, upload: impl FnOnce() -> T) -> Option<T> {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            UI_UPLOAD.with(|u| *u.borrow_mut() = None);
        }
    }
    UI_UPLOAD.with(|u| *u.borrow_mut() = Some(lost.lost.clone()));
    let _reset = Reset;
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(upload)) {
        Ok(done) => Some(done),
        Err(_) if lost.get() => {
            log::error!("GPU device lost while the interface was uploaded: this frame goes without it");
            None
        }
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// Shared between the device-lost callback, the main thread and the render
/// thread.
#[derive(Clone, Debug, Default)]
pub struct DeviceLost {
    lost: Arc<AtomicBool>,
    work: Arc<Mutex<Work>>,
    /// The renderer it belongs to, in the order they started
    /// ([`DeviceLost::for_new_renderer`]).
    generation: u64,
    /// Reads the driver's fault report at the loss (gpu_diagnostics). Weak:
    /// the device keeps its loss callback, which keeps a clone of this, and
    /// the recorder keeps the device.
    fault_report: Option<std::sync::Weak<crate::gpu_diagnostics::Recorder>>,
    /// That recorder writes the GPU pass markers (gpu_diagnostics).
    markers: bool,
}

/// The GPU work the render thread last gave the device and the last it saw
/// finished: at a loss, [`DeviceLost::work_at_loss`] tells a hang from a
/// fault, which the crash reports could not ([`hang_or_fault`]). Each
/// submission has its own token: the eyes of an XR frame, or the journal's
/// submits and the frame's own, share a frame number.
#[derive(Debug, Default)]
struct Work {
    /// Tokens handed out.
    count: u64,
    /// The newest submission and its time.
    submitted: Option<(Submission, Instant)>,
    /// The newest submission the GPU finished and its time.
    finished: Option<(Submission, Instant)>,
    /// The submissions not seen finished yet, oldest first, each with its
    /// time; at most [`OUTSTANDING_MAX`]. Past it the last entry stands for
    /// every submission since its own: it takes the newest one's token and
    /// keeps its own time, so that no unfinished work goes uncounted. An
    /// entry's time is the end of its `queue.submit` ([`Work::queued`]):
    /// the GPU had the work no earlier, and a thread slow or paused in the
    /// call is not the GPU finishing nothing.
    outstanding: std::collections::VecDeque<(Submission, Instant)>,
    /// The token of the newest entry of [`Work::outstanding`] that is its
    /// own submission's, not one that later submissions folded into.
    pushed: u64,
    /// The newest submission whose `queue.submit` has returned: a poll
    /// begun after it that finds wgpu's queue empty saw it finished
    /// ([`DeviceLost::poll_with`]).
    returned: Option<Submission>,
    /// The start of the last wgpu call that handed over its news of
    /// finished work: a `queue.submit` the device took (which polls the
    /// device and runs the callbacks of the work done, wgpu-core 30
    /// `Queue::submit`; a rejected one returns before) or a poll, a
    /// timed-out wait included, counted from the end of its wait. The call
    /// read the GPU's progress after it began, so a submission still
    /// outstanding after it was really unfinished at that time, not only
    /// waiting for its news; the time it returned would count a call that
    /// blocked, or a thread paused in it, as the GPU's. A call that found
    /// the loss itself hands over nothing: wgpu-core 30 runs the
    /// device-lost callback inside it (`Device::lose`), so the line of the
    /// loss is written before the call returns, and a stall that only
    /// that call's wait carried past [`HANG_AFTER`] reads undecided.
    checked: Option<Instant>,
}

/// The submissions kept in [`Work::outstanding`]: a frame has two or three
/// in flight, so this many unfinished is a GPU that stopped long before.
const OUTSTANDING_MAX: usize = 64;

impl Work {
    fn submitting(&mut self, frame: u64, now: Instant) -> Submission {
        self.count += 1;
        let submission = Submission { token: self.count, frame };
        self.submitted = Some((submission, now));
        if self.outstanding.len() < OUTSTANDING_MAX {
            self.outstanding.push_back((submission, now));
            self.pushed = submission.token;
        } else if let Some(last) = self.outstanding.back_mut() {
            last.0 = submission;
        }
        submission
    }

    /// The `queue.submit` of `submission` returned at `now`: its entry, if
    /// still its own, is timed from there. One folded into keeps the time
    /// of the first submission it stands for.
    fn queued(&mut self, submission: Submission, now: Instant) {
        if self.returned.is_none_or(|r| r.token < submission.token) {
            self.returned = Some(submission);
        }
        if self.pushed != submission.token {
            return;
        }
        if let Some(entry) = self.outstanding.iter_mut().rev().find(|(s, _)| s.token == submission.token) {
            entry.1 = entry.1.max(now);
        }
    }

    /// A queue finishes its work in order: `submission` done, every earlier
    /// one is too, whatever order their news comes in.
    fn finished(&mut self, submission: Submission, now: Instant) {
        if self.finished.is_none_or(|(done, _)| done.token < submission.token) {
            self.finished = Some((submission, now));
        }
        while self.outstanding.front().is_some_and(|(s, _)| s.token <= submission.token) {
            self.outstanding.pop_front();
        }
    }

    /// News of finished work from a call that began at `began`
    /// ([`Work::checked`]); older news never moves it back.
    fn news(&mut self, began: Instant) {
        self.checked = Some(self.checked.map_or(began, |c| c.max(began)));
    }

    fn at_loss(&self, now: Instant) -> String {
        let age = |at: Instant| now.saturating_duration_since(at);
        let done = match (self.submitted, self.finished) {
            (Some((s, _)), Some((f, _))) => f.token >= s.token,
            _ => false,
        };
        // how long the GPU had gone without finishing anything, as of the
        // last news of finished work that still left a submission out: from
        // the oldest unfinished submission, or from the last finish when
        // that came later (a GPU working through a queue of slow frames
        // has not stalled)
        let stalled = match (self.outstanding.front(), self.checked) {
            (Some((_, at)), Some(checked)) => {
                let since = self.finished.map_or(*at, |(_, done)| done.max(*at));
                checked.saturating_duration_since(since)
            }
            _ => Duration::ZERO,
        };
        hang_or_fault(
            self.submitted.map(|(s, at)| (s.frame, age(at))),
            self.finished.map(|(f, at)| (f.frame, age(at))),
            done,
            stalled,
        )
    }
}

/// One `queue.submit`, noted by [`DeviceLost::submitting`]: its order among
/// all the submissions and the frame it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Submission {
    token: u64,
    frame: u64,
}

/// How the loss was first seen, as fixed words for the crash report: the
/// driver's device-lost callback, a wait on the device that panicked, the
/// start, the demo's simulated loss.
const SEEN_BY: [&str; 5] = ["callback", "wait", "start", "demo", "other"];
/// The loss on record, one word: the first sighting (its index in
/// [`SEEN_BY`] plus one, 0 none) in the low byte, the reason wgpu gave (1
/// unknown, 2 other) in the next, what its message is about ([`CAUSES`]) in
/// the third, and the renderer it is of, its generation, from bit 32. Each
/// renderer starts
/// with none ([`DeviceLost::for_new_renderer`]), and a renderer replaced
/// since writes nothing here: its device can outlive it (a render thread
/// left behind, a pipeline worker), and its loss coming late is not the
/// running renderer's. One word, so that a start between the check of the
/// generation and the write cannot let the replaced renderer's write in.
static RECORD: AtomicU64 = AtomicU64::new(0);
/// A device of this process was lost, the renderer it was of replaced
/// since or not: never forgotten.
static EVER_LOST: AtomicBool = AtomicBool::new(false);
const CAUSES: [&str; 4] = ["device-lost", "out-of-memory", "timeout", "other"];
const GENERATION_SHIFT: u32 = 32;

fn generation_of(record: u64) -> u64 {
    record >> GENERATION_SHIFT
}

fn cause_of(message: &str) -> u8 {
    let m = message.to_ascii_lowercase();
    if m.contains("out of memory") || m.contains("out_of_memory") {
        2
    } else if m.contains("timeout") || m.contains("timed out") {
        3
    } else if m.contains("device lost") || m.contains("device_lost") || m.contains("device is lost") {
        1
    } else {
        4
    }
}

/// What is known of the loss: the reason, what the message is about and how
/// it was first seen, all fixed words. None before any loss.
/// Of the running renderer: a loss of a renderer replaced since is not.
pub fn loss_details() -> Option<(&'static str, &'static str, &'static str)> {
    let record = RECORD.load(Ordering::Relaxed);
    let seen = SEEN_BY.get(((record & 0xff) as usize).checked_sub(1)?)?;
    let reason = match (record >> 8) & 0xff {
        1 => "unknown",
        2 => "other",
        _ => "none",
    };
    let cause = CAUSES
        .get((((record >> 16) & 0xff) as usize).wrapping_sub(1))
        .copied()
        .unwrap_or("none");
    Some((reason, cause, seen))
}

/// A device was lost in this process, whichever renderer it was of,
/// [`loss_details`]'s or one replaced since.
pub fn ever_lost() -> bool {
    EVER_LOST.load(Ordering::Relaxed)
}

impl DeviceLost {
    /// The handle of a renderer that starts now: the loss on record was
    /// another renderer's, and is forgotten.
    pub(crate) fn for_new_renderer() -> Self {
        let next = |record: u64| ((generation_of(record) + 1) & 0xffff_ffff) << GENERATION_SHIFT;
        let (Ok(before) | Err(before)) = RECORD.try_update(Ordering::Relaxed, Ordering::Relaxed, |r| Some(next(r)));
        Self {
            generation: generation_of(next(before)),
            ..Self::default()
        }
    }

    /// The fault report of this renderer's device is read at its loss
    /// ([`DeviceLost::set_by`]); set before the handle is cloned.
    pub(crate) fn with_fault_report(mut self, recorder: &std::sync::Arc<crate::gpu_diagnostics::Recorder>) -> Self {
        self.fault_report = Some(std::sync::Arc::downgrade(recorder));
        self.markers = recorder.has_markers();
        self
    }

    /// The recorder of the GPU pass markers, when they are on.
    pub(crate) fn gpu_markers(&self) -> Option<std::sync::Arc<crate::gpu_diagnostics::Recorder>> {
        if !self.markers {
            return None;
        }
        self.fault_report.as_ref().and_then(std::sync::Weak::upgrade)
    }

    /// This handle's renderer is the running one, not one replaced since.
    pub(crate) fn is_current(&self) -> bool {
        generation_of(RECORD.load(Ordering::Relaxed)) == self.generation
    }

    /// The loss, first seen by `by` (a word of [`SEEN_BY`]); the first
    /// sighting stays, and only the running renderer's is recorded.
    pub fn set_by(&self, by: &str) {
        let index = SEEN_BY.iter().position(|w| *w == by).unwrap_or(SEEN_BY.len() - 1) as u64 + 1;
        EVER_LOST.store(true, Ordering::Relaxed);
        let _ = RECORD.try_update(Ordering::Relaxed, Ordering::Relaxed, |r| {
            (generation_of(r) == self.generation && r & 0xff == 0).then_some(r | index)
        });
        self.lost.store(true, Ordering::Release);
        // a simulated loss reads no report: Vulkan has not lost the device
        if let Some(recorder) = self.fault_report.as_ref().and_then(std::sync::Weak::upgrade) {
            recorder.lost(!matches!(by, "demo" | "start"));
        }
    }

    /// The reason wgpu gave and the class of its message, for the running
    /// renderer only. The message itself is not kept: only the fixed word
    /// that its text matches.
    pub(crate) fn note_reason(&self, reason: wgpu::DeviceLostReason, message: &str) {
        let reason: u64 = if matches!(reason, wgpu::DeviceLostReason::Unknown) { 1 } else { 2 };
        let cause = u64::from(cause_of(message));
        let _ = RECORD.try_update(Ordering::Relaxed, Ordering::Relaxed, |r| {
            (generation_of(r) == self.generation).then_some((r & !0xff_ff00) | reason << 8 | cause << 16)
        });
    }

    pub fn get(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// A submission of frame `frame` is about to be made: noted before
    /// `queue.submit`, which can itself find the loss or block across a
    /// reset, and without the lock held across it ([`submit_tracked`]).
    pub fn submitting(&self, frame: u64) -> Submission {
        let Ok(mut w) = self.work.lock() else {
            return Submission { token: u64::MAX, frame };
        };
        w.submitting(frame, Instant::now())
    }

    /// The frame of the latest submission noted (0 before any): work
    /// submitted between frames, outside a frame's own path (DLSS's
    /// feature and its first clear, dlss.rs), is noted under the frame it
    /// follows, so that it shows in the line of a loss too.
    pub fn last_frame(&self) -> u64 {
        self.work.lock().ok().and_then(|w| w.submitted.map(|(s, _)| s.frame)).unwrap_or(0)
    }

    /// The GPU finished `submission` (`on_submitted_work_done`).
    pub fn finished(&self, submission: Submission) {
        if let Ok(mut w) = self.work.lock() {
            w.finished(submission, Instant::now());
        }
    }

    /// The `queue.submit` of `submission` returned at `now`, its news of finished
    /// work handed over if it began at `news` ([`Work::queued`],
    /// [`Work::checked`]).
    fn queued(&self, submission: Submission, news: Option<Instant>, now: Instant) {
        if let Ok(mut w) = self.work.lock() {
            w.queued(submission, now);
            if let Some(began) = news {
                self.news(&mut w, began);
            }
        }
    }

    /// News of finished work from a call that began at `began`, unless the
    /// loss is marked: wgpu rejects a submit on a lost device before it
    /// reads the GPU's progress, and keeps that error from the device's
    /// handler (the device-lost callback has it), so a submit of another
    /// thread while the callback runs would pass for news; a poll still
    /// reads the fence, but of a device already lost, which says nothing of
    /// the work before. Read under the lock the line of the loss is taken
    /// under.
    fn news(&self, w: &mut Work, began: Instant) {
        if !self.get() {
            w.news(began);
        }
    }

    /// What the GPU had in hand at the loss (the device-lost callback logs
    /// it): see [`hang_or_fault`].
    pub fn work_at_loss(&self) -> String {
        match self.work.lock() {
            Ok(w) => w.at_loss(Instant::now()),
            Err(_) => "unknown".to_owned(),
        }
    }
}

/// The device's errors so far, counted by its uncaptured-error handler
/// (main_thread.rs), which wgpu calls within the call that made the error.
static GPU_ERRORS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// The same, of this thread's own calls.
    static THREAD_GPU_ERRORS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// An error of the device: [`submit_tracked`] then knows a submit it
/// rejected (a frame for a ray-tracing level never built, rt_levels.rs).
pub(crate) fn note_gpu_error() {
    GPU_ERRORS.fetch_add(1, Ordering::Relaxed);
    THREAD_GPU_ERRORS.with(|n| n.set(n.get() + 1));
}

/// The errors of this thread's calls so far: more after a call than before
/// it, and the call was rejected (a photo frame's submit, renderer.rs). Only
/// this thread's: an error another thread made meanwhile is not the call's.
pub(crate) fn gpu_errors() -> u64 {
    THREAD_GPU_ERRORS.with(std::cell::Cell::get)
}

/// `queue.submit` noted for the line of a device loss: the submission is
/// noted before the call, and the GPU's own news of its end marks it
/// finished. Its entry in the unfinished work is timed from the call's
/// return, for the stall; the age of the newest submission is still
/// counted from before the call, as it was (a call that blocks across a
/// reset is the hang's own time). The frame's submits go through it: the
/// frame's, its uploads', the journal's copies. Some others
/// do not (the depth pick's, XR's and the VR mirror's, the frame
/// generation pacer's, DLSS's empty ones): the card finishing one of them
/// is not seen, so a long one ahead of tracked work counts toward the
/// stall. A submit with an error during it is no news of the work:
/// wgpu-core 30 returns from a rejected one before it reads the GPU's
/// progress (an error of another thread at the same time only skips one
/// news). Nor is one inside a [`crate::gpu_alloc::scoped`] (DLSS's
/// setup): its scopes take a refusal there, and the device's handler
/// never counts it. Nor is one once the loss is marked (`DeviceLost::news`):
/// a loss another thread found leaves the device's handler out too.
pub fn submit_tracked(
    lost: &DeviceLost,
    queue: &wgpu::Queue,
    frame: u64,
    commands: impl IntoIterator<Item = wgpu::CommandBuffer>,
) -> wgpu::SubmissionIndex {
    let (submission, index) = tracked(lost, frame, || queue.submit(commands));
    let lost = lost.clone();
    queue.on_submitted_work_done(move || lost.finished(submission));
    index
}

/// What a frame draws, after its `uploads` and, before both, `begin` (its
/// first timestamp). The uploads go in a submit of their own: wgpu refuses a
/// submit whole, for a single object that the card had no room for, and what
/// the scene counts as sent is never sent again. The meshes that came with
/// such a frame were drawn from whatever lay at their place before (#7157).
/// Return whether the draw itself was rejected. An earlier upload failure
/// alone does not invalidate the acceleration structures the GPU built.
pub(crate) fn submit_frame(
    lost: &DeviceLost,
    queue: &wgpu::Queue,
    frame: u64,
    [mut begin, uploads]: [Option<wgpu::CommandBuffer>; 2],
    drawn: impl IntoIterator<Item = wgpu::CommandBuffer>,
) -> (wgpu::SubmissionIndex, bool) {
    if uploads.is_some() {
        submit_tracked(lost, queue, frame, begin.take().into_iter().chain(uploads));
    }
    let before = gpu_errors();
    let index = submit_tracked(lost, queue, frame, begin.into_iter().chain(drawn));
    (index, gpu_errors() != before)
}

/// [`submit_tracked`]'s record around `submit`, its `queue.submit`.
fn tracked<T>(lost: &DeviceLost, frame: u64, submit: impl FnOnce() -> T) -> (Submission, T) {
    let submission = lost.submitting(frame);
    let errors = GPU_ERRORS.load(Ordering::Relaxed);
    let began = Instant::now();
    let submitted = submit();
    let news = GPU_ERRORS.load(Ordering::Relaxed) == errors && !crate::gpu_alloc::in_scope();
    lost.queued(submission, news.then_some(began), Instant::now());
    (submission, submitted)
}

/// The fixed endings of the line of a loss (see [`hang_or_fault`]): the
/// crash report only publishes one of them (aurora-viewer
/// crash/summary.rs). A new one goes at the end: the reports of older
/// versions keep theirs. The crash triage groups the reports by these
/// endings: a new or changed one goes in `scripts/tools/crash-triage.ps1`
/// (`Get-GpuLossKind`) too.
pub const GPU_WORK_VERDICTS: [&str; 5] = [
    "a fault found after that frame ended (not a hang)",
    "a hang (the driver reset the card while that frame ran)",
    "a fault in the work of that frame (not a hang)",
    "undecided (a slow frame that faulted, or a hang)",
    "a hang (the card had finished nothing for 0.5 s or more)",
];

/// The line of a loss before any submission.
pub const GPU_WORK_NONE: &str = "nothing submitted yet (lost while starting)";

impl DeviceLost {
    /// Waits for the GPU to finish the work submitted (read-backs: photos,
    /// captures, clicks). False, without waiting, once the device is lost:
    /// the read-back is then not mapped and the caller gives it up.
    pub fn wait(&self, device: &wgpu::Device) -> bool {
        self.poll_with(device, wgpu::PollType::wait_indefinitely())
            .is_some_and(|r| r.is_ok())
    }

    /// Runs the callbacks of the work already finished, without waiting.
    pub fn poll(&self, device: &wgpu::Device) {
        let _ = self.poll_with(device, wgpu::PollType::Poll);
    }

    /// Any wait on the device: `None`, without waiting, once it is lost, and
    /// the flag set when the loss comes during the wait itself.
    pub fn poll_with(&self, device: &wgpu::Device, poll: wgpu::PollType) -> Option<Result<wgpu::PollStatus, wgpu::PollError>> {
        if self.get() {
            return None;
        }
        self.timed_poll(poll, Instant::now, |poll| poll_guarded(device, poll))
    }

    /// [`DeviceLost::poll_with`]'s record around `run`, its poll, timed on
    /// `clock`: the newest submission whose submit had returned is read
    /// before the poll begins, for [`DeviceLost::polled`].
    fn timed_poll(
        &self,
        poll: wgpu::PollType,
        clock: impl Fn() -> Instant,
        run: impl FnOnce(wgpu::PollType) -> Option<Result<wgpu::PollStatus, wgpu::PollError>>,
    ) -> Option<Result<wgpu::PollStatus, wgpu::PollError>> {
        let timeout = match &poll {
            wgpu::PollType::Wait { timeout, .. } => *timeout,
            wgpu::PollType::Poll => None,
        };
        let returned = self.work.lock().ok().and_then(|w| w.returned);
        let began = clock();
        let result = run(poll);
        self.polled(result.as_ref(), returned, began, timeout, clock());
        result
    }

    /// What a poll that began at `began` and returned at `now` tells: the
    /// loss when it gave `None`, news of the work when it read the GPU's
    /// progress ([`poll_read_progress`], [`read_at`]). One that found wgpu's
    /// queue empty also saw done every submission it had when it began
    /// (wgpu-core 30 `Device::maintain` returns `QueueEmpty` once no
    /// submission is left active): `returned`, the newest whose submit had
    /// returned, and the ones before it, though their callbacks may not
    /// have run yet (the frame generation pacer's poll can take them off
    /// the queue and run them later, on its own thread). Both under one
    /// lock, so the line of a loss never reads the news without the work it
    /// saw finished; neither once the loss is marked ([`DeviceLost::news`]).
    fn polled(
        &self,
        result: Option<&Result<wgpu::PollStatus, wgpu::PollError>>,
        returned: Option<Submission>,
        began: Instant,
        timeout: Option<Duration>,
        now: Instant,
    ) {
        let r = match result {
            None => return self.set_by("wait"),
            Some(r) if poll_read_progress(r) => r,
            Some(_) => return,
        };
        // (the loss read once, under the lock: one marked between two reads
        // would keep the news and drop the work it saw finished)
        if let Ok(mut w) = self.work.lock()
            && !self.get()
        {
            w.news(read_at(r, began, timeout, now));
            if let (Ok(wgpu::PollStatus::QueueEmpty), Some(submission)) = (r, returned) {
                w.finished(submission, now);
            }
        }
    }
}

/// When a poll that began at `began` read the GPU's progress: a wait that
/// timed out read it after waiting its `timeout` out (wgpu-core 30
/// `Device::maintain` waits on the fence, then reads it), so the work was
/// still unfinished that much later; no later than `now`, the clocks of a
/// driver's wait being its own. Any other poll: its start.
fn read_at(result: &Result<wgpu::PollStatus, wgpu::PollError>, began: Instant, timeout: Option<Duration>, now: Instant) -> Instant {
    match (result, timeout) {
        (Err(wgpu::PollError::Timeout), Some(t)) => began.checked_add(t).map_or(began, |end| end.min(now)),
        _ => began,
    }
}

/// Whether a poll read the GPU's progress and handed over its news: a wait
/// that timed out did too (wgpu-core 30 `Device::maintain` reads the fence
/// and runs the finished work's callbacks before it returns `Timeout`); the
/// other errors return before reading it.
fn poll_read_progress(result: &Result<wgpu::PollStatus, wgpu::PollError>) -> bool {
    matches!(result, Ok(_) | Err(wgpu::PollError::Timeout))
}

/// A submission the GPU had not finished this long after it, when the
/// loss came, hung: the driver's watchdog reset the card. Measured, not
/// the 2 s of the Windows TDR setting: an RTX 5070 Ti (driver 621.01)
/// declared `AURORA_DEMO_GPU_HANG`'s submission lost 1.101 s after it.
const HANG_AFTER: Duration = Duration::from_millis(500);
/// A loss this soon after a submission the GPU had not finished is a fault
/// the driver found in that work (an invalid access on NVIDIA:
/// VK_ERROR_DEVICE_LOST at once, well within a frame).
const FAULT_WITHIN: Duration = Duration::from_millis(100);

/// Hang or fault: the line the device-lost callback logs, from the newest
/// submission and the newest finished one, each with its frame and its age
/// at the loss, and whether the newest submission is the finished one
/// (`done`). A loss with the last submission finished is a fault found
/// after it; one with it not finished is a hang past [`HANG_AFTER`], a
/// fault within [`FAULT_WITHIN`], and left undecided between the two (a
/// frame that slow may have faulted, or hung). The crash reports showed
/// neither: the main thread's own stall warning (STALL_AFTER, 2 s) comes
/// too late for a hang.
///
/// `stalled` is how long the GPU was known to have finished nothing while
/// a submission waited ([`Work::at_loss`]): from the oldest unfinished
/// submission, or from the last finish when that came later, to the last
/// news of the work. Past [`HANG_AFTER`] it is a hang too, however fresh
/// the newest submission, with an ending of its own that names no frame
/// (the stuck work came before the newest). A render thread that goes on
/// submitting while the GPU finishes nothing (a frame's uploads, the
/// journal's copies) made the newest one a few ms old, and the reports
/// called such hangs faults: Intel UHD losses with the GPU finishing
/// nothing for 2 to 23 s before them (#3240). Under it, a stall past
/// [`FAULT_WITHIN`] leaves the loss undecided, however fresh the newest
/// submission: the stuck work may have hung or faulted, or the fresh one
/// faulted.
fn hang_or_fault(submitted: Option<(u64, Duration)>, finished: Option<(u64, Duration)>, done: bool, stalled: Duration) -> String {
    let secs = |d: Duration| format!("{:.3} s", d.as_secs_f64());
    let Some((frame, age)) = submitted else {
        return GPU_WORK_NONE.to_owned();
    };
    let last = match finished {
        Some((f, a)) => format!("frame {f} finished {} before", secs(a)),
        None => "none finished yet".to_owned(),
    };
    // (fixed words and numbers: the crash report parses the line and
    // publishes it rebuilt, aurora-viewer crash/summary.rs)
    let verdict = if done {
        GPU_WORK_VERDICTS[0]
    } else if age >= HANG_AFTER {
        GPU_WORK_VERDICTS[1]
    } else if stalled >= HANG_AFTER {
        GPU_WORK_VERDICTS[4]
    } else if age < FAULT_WITHIN && stalled < FAULT_WITHIN {
        GPU_WORK_VERDICTS[2]
    } else {
        GPU_WORK_VERDICTS[3]
    };
    format!(
        "last submission frame {frame}, {} before, {}, {last}, {verdict}",
        secs(age),
        if done { "finished" } else { "not finished" }
    )
}

/// The renderers made so far in the run, for the lists of
/// `AURORA_DEMO_GPU_LOST` and `AURORA_DEMO_GPU_HANG`.
pub(crate) static DEMO_RENDERERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `AURORA_DEMO_GPU_HANG=<frame>,<frame>…`: a real GPU hang, for the
/// recovery's test on a real driver reset; one for each renderer of the run,
/// as `AURORA_DEMO_GPU_LOST`'s list ([`demo_frame_of`]). One compute
/// dispatch whose loop runs about 12 s on a recent card: the driver's
/// watchdog resets the GPU first (a Windows TDR after 2 s, amdgpu's lockup
/// timeout on Linux), as in the crash reports; the loop ends by itself where
/// no watchdog does. Other programs using the GPU may lose their work in
/// flight with it.
pub(crate) fn demo_hang(device: &wgpu::Device, queue: &wgpu::Queue) {
    const SHADER: &str = "
        @group(0) @binding(0) var<storage, read_write> out: array<f32>;
        @group(0) @binding(1) var<uniform> n: vec4<u32>;
        @compute @workgroup_size(64)
        fn main(@builtin(global_invocation_id) id: vec3<u32>) {
            var x = f32(id.x) * 0.001;
            for (var i = 0u; i < n.x; i++) { x = fract(sin(x) * 43758.5453 + 0.1); }
            out[id.x] = x;
        }";
    const GROUPS: u32 = 4096;
    // ~6e11 loop steps a second on an RX 9070 XT: about 12 s
    const STEPS: u32 = 30_000_000;
    log::warn!(
        "AURORA_DEMO_GPU_HANG: submitting a GPU hang ({STEPS} steps in each of {} threads)",
        GROUPS * 64
    );
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("demo hang"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    use crate::pipeline_cache::CachedPipelines;
    let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
        label: Some("demo hang"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let out = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("demo hang"),
        size: u64::from(GROUPS) * 64 * 4,
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
    let steps = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("demo hang steps"),
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&steps, 0, &[STEPS.to_le_bytes(), [0; 4], [0; 4], [0; 4]].concat());
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("demo hang"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: out.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: steps.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(GROUPS, 1, 1);
    }
    queue.submit([encoder.finish()]);
}

/// `AURORA_DEMO_GPU_LOST=<frame>`, with `AURORA_DEMO` only: the device is
/// taken as lost at that frame, as the device-lost callback would after a
/// driver reset.
pub(crate) fn demo_frame(demo: bool, var: Option<&str>) -> Option<u64> {
    demo_frame_of(demo, var, 0)
}

/// `AURORA_DEMO_GPU_LOST=<frame>,<frame>…`: the frame the `renderer`-th
/// renderer of the run (0 at the start, then one per GPU recovery) takes its
/// device as lost at, counted from its own start; none past the list.
pub(crate) fn demo_frame_of(demo: bool, var: Option<&str>, renderer: usize) -> Option<u64> {
    if !demo {
        return None;
    }
    var?.split(',').nth(renderer)?.trim().parse().ok()
}

/// `AURORA_DEMO_GPU_LOST_UPLOAD=<frame>`, with `AURORA_DEMO` only: at that
/// frame (once in the run), render_view's interface upload loses the device
/// itself, right before egui-wgpu's `update_buffers`, after every check of
/// the frame (#5091: the loss its checks cannot see).
pub(crate) fn demo_upload_loss(frame: u64) -> bool {
    static AT: std::sync::LazyLock<Option<u64>> = std::sync::LazyLock::new(|| {
        demo_frame(
            std::env::var_os("AURORA_DEMO").is_some(),
            std::env::var("AURORA_DEMO_GPU_LOST_UPLOAD").ok().as_deref(),
        )
    });
    // once in the run: the frames count again from each new renderer
    static DONE: AtomicBool = AtomicBool::new(false);
    *AT == Some(frame) && !DONE.swap(true, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A GPU error another thread makes is not counted for this one: a photo
    /// frame submitted meanwhile is not taken for rejected.
    #[test]
    fn gpu_errors_counts_this_threads_own() {
        // the device's error count is the process's too: the GPU tests bump it
        let _gpu = crate::test_gpu::lock();
        let before = gpu_errors();
        std::thread::spawn(note_gpu_error).join().expect("the other thread ran");
        assert_eq!(gpu_errors(), before);
        note_gpu_error();
        assert_eq!(gpu_errors(), before + 1);
    }

    /// The tests that touch the process-wide loss details take turns: the
    /// test runner runs them in parallel.
    static DETAILS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    /// The tests that panic, or swap the process's panic hook to watch one,
    /// take turns: the hook is the process's.
    static PANICS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Runs `body` with `watch` as the panic hook for the panics of this
    /// thread alone. A test elsewhere in the binary that panics on purpose
    /// on a thread of its own, without [`PANICS`] (dlss.rs's poisoned lock),
    /// reaches the hook too: its panic goes to the hook in place before, as
    /// without this one, instead of being taken for this test's (the flaky
    /// "the hook knew the panic was the guarded drop's" on macOS).
    fn watching_panics<T>(watch: impl Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync + 'static, body: impl FnOnce() -> T) -> T {
        let me = std::thread::current().id();
        let before = Arc::new(std::panic::take_hook());
        let others = Arc::clone(&before);
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().id() == me {
                watch(info)
            } else {
                others(info)
            }
        }));
        let done = body();
        // drops this hook, and with it `others`
        drop(std::panic::take_hook());
        std::panic::set_hook(Arc::into_inner(before).expect("the hook held the only other reference"));
        done
    }

    /// A panic on another thread while a test watches its own goes past the
    /// watch: it can neither clear nor set what the test records.
    #[test]
    fn a_panic_on_another_thread_does_not_reach_the_watch() {
        let _turn = PANICS.lock().unwrap_or_else(|e| e.into_inner());
        static SEEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        watching_panics(
            |_| {
                SEEN.fetch_add(1, Ordering::Relaxed);
            },
            || {
                let other = std::thread::spawn(|| panic!("another test's thread"));
                assert!(other.join().is_err());
                assert!(std::panic::catch_unwind(|| panic!("this test's")).is_err());
            },
        );
        assert_eq!(SEEN.load(Ordering::Relaxed), 1, "only this thread's panic was watched");
    }

    #[test]
    fn a_panic_while_starting_comes_back_as_its_message() {
        let _turn = PANICS.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!in_guarded_start());
        assert_eq!(start_guarded(|| 7), Ok(7));
        let failed = start_guarded(|| -> u32 {
            assert!(in_guarded_start());
            panic!("Buffer with '' label is invalid")
        });
        assert_eq!(failed, Err("Buffer with '' label is invalid".to_owned()));
        assert!(!in_guarded_start(), "the flag is cleared after a panic too");
        assert_eq!(
            start_guarded(|| -> u32 { panic!("Parent device is lost") }),
            Err("Parent device is lost".to_owned())
        );
    }

    /// #3915: wgpu's queue panics on its last wait while the recovery drops
    /// the lost renderer. The guarded drop takes it, the hook sees the guard
    /// (so no crash is reported), what is dropped is dropped, and the guard
    /// is off afterwards.
    #[test]
    fn the_queue_s_panic_dropping_a_lost_renderer_is_logged_not_reported() {
        let _turn = PANICS.lock().unwrap_or_else(|e| e.into_inner());
        static SEEN: AtomicBool = AtomicBool::new(false);
        let dropped = Arc::new(AtomicBool::new(false));
        struct Owned(Arc<AtomicBool>);
        impl Drop for Owned {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let owned = Owned(dropped.clone());
        watching_panics(
            |info| {
                SEEN.store(
                    in_guarded_drop() && info.payload_as_str().is_some_and(is_drop_loss_panic),
                    Ordering::Relaxed,
                )
            },
            || {
                drop_guarded(true, move || {
                    let _owned = owned;
                    panic!("Unexpected error while waiting for queue idle on drop: {:?}", "Unexpected")
                })
            },
        );
        assert!(SEEN.load(Ordering::Relaxed), "the hook knew the panic was the guarded drop's");
        assert!(dropped.load(Ordering::Relaxed), "what the drop held is dropped while it unwinds");
        assert!(!in_guarded_drop(), "the guard is reset after the panic");
        assert!(is_drop_loss_panic("Error in Queue::submit: Parent device is lost"));
        assert!(!is_drop_loss_panic("index out of bounds"));
    }

    /// A panic in that drop is caught only for a lost device, and only when
    /// it is wgpu's for the loss: any other goes on, to be reported.
    #[test]
    fn another_panic_dropping_a_renderer_goes_on() {
        let _turn = PANICS.lock().unwrap_or_else(|e| e.into_inner());
        let (not_lost, bug) = watching_panics(
            |_| {},
            || {
                let not_lost = std::panic::catch_unwind(|| {
                    drop_guarded(false, || {
                        panic!("Unexpected error while waiting for queue idle on drop: Unexpected")
                    })
                });
                (
                    not_lost,
                    std::panic::catch_unwind(|| drop_guarded(true, || panic!("index out of bounds"))),
                )
            },
        );
        assert!(not_lost.is_err(), "a device not lost is not guarded");
        let payload = bug.expect_err("not taken as the loss");
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"index out of bounds"));
        assert!(!in_guarded_drop());
        let mut ran = false;
        drop_guarded(true, || ran = true);
        assert!(ran && !in_guarded_drop());
    }

    /// Any other panic while a renderer starts is a bug: it goes on, to be
    /// reported as a crash, and the flag is cleared.
    #[test]
    fn another_panic_while_starting_goes_on() {
        let _turn = PANICS.lock().unwrap_or_else(|e| e.into_inner());
        let other = std::panic::catch_unwind(|| start_guarded(|| -> u32 { panic!("index out of bounds") }));
        let payload = other.expect_err("not caught as a start failure");
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"index out of bounds"));
        assert!(!in_guarded_start());
        assert!(is_start_loss_panic("Failed to get mapped range…: Buffer with '' label is invalid"));
        assert!(!is_start_loss_panic("index out of bounds"));
    }

    /// #4508: a device lost while the renderer starts (the card still
    /// resetting) makes wgpu panic in the first buffer made on it, egui's;
    /// `start_guarded` returns that as a failed start.
    #[test]
    fn a_buffer_on_a_device_lost_while_starting_is_a_failed_start() {
        use wgpu::util::DeviceExt;
        let _turn = PANICS.lock().unwrap_or_else(|e| e.into_inner());
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        // what a driver reset does to it
        device.destroy();
        let started = start_guarded(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: &[0; 16],
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        let message = started.expect_err("a buffer on a lost device panics in wgpu 30");
        assert!(message.contains("invalid"), "{message}");
    }

    #[test]
    fn the_callback_s_copy_tells_every_other() {
        let _turn = DETAILS.lock().unwrap_or_else(|e| e.into_inner());
        let lost = DeviceLost::default();
        let (callback, render_thread) = (lost.clone(), lost.clone());
        assert!(!render_thread.get());
        callback.set_by("callback");
        assert!(lost.get() && render_thread.get());
    }

    #[test]
    fn the_first_sighting_and_the_class_of_the_message_are_kept() {
        let _turn = DETAILS.lock().unwrap_or_else(|e| e.into_inner());
        let lost = DeviceLost::for_new_renderer();
        assert_eq!(loss_details(), None);
        lost.note_reason(
            wgpu::DeviceLostReason::Unknown,
            "Parent device is lost: ERROR_DEVICE_LOST at /home/someone",
        );
        lost.set_by("callback");
        lost.set_by("wait");
        assert_eq!(loss_details(), Some(("unknown", "device-lost", "callback")));
        assert_eq!(cause_of("vk out of memory"), 2);
        assert_eq!(cause_of("something else"), 4);
        let _next = DeviceLost::for_new_renderer();
        assert_eq!(loss_details(), None);
    }

    /// A replaced renderer's device can outlive it (a render thread left
    /// behind, a pipeline worker): its loss coming late leaves the running
    /// renderer's record alone, and is still a loss of the process.
    #[test]
    fn a_replaced_renderer_s_late_loss_is_not_the_running_one_s() {
        let _turn = DETAILS.lock().unwrap_or_else(|e| e.into_inner());
        // the tests that lose a device all hold `DETAILS`: the mark starts
        // clear here, so the replaced renderer's loss must set it
        EVER_LOST.store(false, Ordering::Relaxed);
        let old = DeviceLost::for_new_renderer();
        let new = DeviceLost::for_new_renderer();
        assert!(new.is_current() && !old.is_current());
        assert_eq!(loss_details(), None);
        assert!(!ever_lost());
        old.note_reason(wgpu::DeviceLostReason::Unknown, "device lost");
        old.set_by("callback");
        assert!(old.get() && !new.get());
        assert_eq!(loss_details(), None);
        assert!(ever_lost());
        // the running renderer's own loss is recorded as before, with its
        // reason and cause
        new.note_reason(wgpu::DeviceLostReason::Unknown, "Device lost: timed out");
        new.set_by("wait");
        assert_eq!(loss_details(), Some(("unknown", "timeout", "wait")));
        let _next = DeviceLost::for_new_renderer();
        assert_eq!(loss_details(), None);
        assert!(ever_lost());
    }

    /// wgpu's panic for a device lost during a wait (`handle_error_fatal`)
    /// is taken as the loss: the hook sees the guard while it panics, the
    /// caller gets nothing back, and the guard is off afterwards.
    #[test]
    fn a_panic_during_a_guarded_wait_is_the_loss() {
        let _turn = PANICS.lock().unwrap_or_else(|e| e.into_inner());
        static SEEN: AtomicBool = AtomicBool::new(false);
        let lost: Option<u32> = watching_panics(
            |_| SEEN.store(in_guarded_poll(), Ordering::Relaxed),
            || guarded(|| panic!("Device::poll: Validation Error: Parent device is lost")),
        );
        assert_eq!(lost, None);
        assert!(SEEN.load(Ordering::Relaxed), "the hook knew the panic was the guarded wait's");
        assert!(!in_guarded_poll(), "the guard is reset after the panic");
        assert_eq!(guarded(|| 7), Some(7));
        assert!(!in_guarded_poll());
        // any other panic is not the loss: it goes on
        let bug = watching_panics(
            |_| {},
            || std::panic::catch_unwind(|| guarded(|| -> u32 { panic!("index out of bounds") })),
        );
        assert!(bug.is_err());
        assert!(!in_guarded_poll());
    }

    /// A wait that ran out of memory lost the device in wgpu-core before
    /// `Device::poll` panicked on it: the guard takes it as the loss, and
    /// takes no other out-of-memory panic.
    #[test]
    fn an_out_of_memory_wait_is_the_loss() {
        let oom = "Error in Device::poll: Validation Error\n\nCaused by:\n  Not enough memory left.\n";
        assert!(is_poll_loss_panic(oom));
        assert!(is_poll_loss_panic(
            "Error in Device::poll: Validation Error\n\nCaused by:\n  Parent device is lost\n"
        ));
        assert!(!is_poll_loss_panic(
            "Error in Queue::submit: Validation Error\n\nCaused by:\n  Not enough memory left.\n"
        ));
        assert!(!is_poll_loss_panic("index out of bounds"));
        let _turn = PANICS.lock().unwrap_or_else(|e| e.into_inner());
        let lost: Option<u32> = watching_panics(|_| {}, || guarded(|| panic!("{oom}")));
        assert_eq!(lost, None);
        assert!(!in_guarded_poll());
    }

    /// #5091: egui-wgpu's panic on a staging buffer the lost device refused
    /// is the loss: the hook sees the guard and the lost device, the caller
    /// gets nothing; the guard is off afterwards. With the device working,
    /// the same panic goes on, and the hook does not stand aside for it.
    #[test]
    fn a_panic_uploading_the_interface_of_a_lost_device_is_the_loss() {
        let _turn = PANICS.lock().unwrap_or_else(|e| e.into_inner());
        static SEEN: AtomicBool = AtomicBool::new(false);
        let lost = DeviceLost::default();
        let skipped: Option<u32> = watching_panics(
            |_| SEEN.store(in_guarded_ui_upload(), Ordering::Relaxed),
            || {
                ui_upload_guarded(&lost, || {
                    // as wgpu does: the loss marked first, then egui-wgpu panics
                    lost.lost.store(true, Ordering::Release);
                    panic!("Failed to create staging buffer for index data. Index count: 26523.")
                })
            },
        );
        assert_eq!(skipped, None);
        assert!(SEEN.load(Ordering::Relaxed), "the hook knew the panic was the lost device's");
        assert!(!in_guarded_ui_upload(), "the guard is reset after the panic");
        // the device working: the panic goes on, the hook does not stand aside
        let working = DeviceLost::default();
        assert_eq!(ui_upload_guarded(&working, || 7), Some(7));
        SEEN.store(true, Ordering::Relaxed);
        let bug = watching_panics(
            |_| SEEN.store(in_guarded_ui_upload(), Ordering::Relaxed),
            || std::panic::catch_unwind(|| ui_upload_guarded(&working, || -> u32 { panic!("Failed to create staging buffer") })),
        );
        assert!(bug.is_err());
        assert!(!SEEN.load(Ordering::Relaxed), "a panic with the device working is reported");
        assert!(!in_guarded_ui_upload());
    }

    /// The line of the loss tells a hang (the last frame not finished after
    /// `HANG_AFTER`: the real hang of `AURORA_DEMO_GPU_HANG` on an RTX 5070
    /// Ti was declared lost 1.101 s after its submission) from a fault (the
    /// last frame finished, or lost within `FAULT_WITHIN` of its
    /// submission), and leaves the band between undecided.
    #[test]
    fn the_loss_names_a_hang_or_a_fault_from_the_work_in_hand() {
        let ms = Duration::from_millis;
        assert_eq!(hang_or_fault(None, None, false, Duration::ZERO), GPU_WORK_NONE);
        let hang = hang_or_fault(Some((601, ms(1101))), Some((599, ms(1103))), false, Duration::ZERO);
        assert_eq!(
            hang,
            "last submission frame 601, 1.101 s before, not finished, frame 599 finished 1.103 s before, \
             a hang (the driver reset the card while that frame ran)"
        );
        assert!(hang_or_fault(Some((812, ms(500))), Some((811, ms(510))), false, Duration::ZERO).ends_with(GPU_WORK_VERDICTS[1]));
        let fault = hang_or_fault(Some((812, ms(9))), Some((812, ms(1))), true, Duration::ZERO);
        assert!(fault.ends_with(GPU_WORK_VERDICTS[0]), "{fault}");
        let early = hang_or_fault(Some((812, ms(8))), Some((811, ms(9))), false, Duration::ZERO);
        assert!(early.ends_with(GPU_WORK_VERDICTS[2]), "{early}");
        let slow = hang_or_fault(Some((812, ms(120))), Some((811, ms(130))), false, Duration::ZERO);
        assert!(slow.ends_with(GPU_WORK_VERDICTS[3]), "{slow}");
        let first = hang_or_fault(Some((0, ms(3000))), None, false, Duration::ZERO);
        assert!(
            first.contains("none finished yet") && first.ends_with(GPU_WORK_VERDICTS[1]),
            "{first}"
        );
        // the shared copies see the same work; the newest finished
        // submission is kept, whatever order the news comes in
        let lost = DeviceLost::default();
        let render_thread = lost.clone();
        let s3 = render_thread.submitting(3);
        let s4 = render_thread.submitting(4);
        let s5 = render_thread.submitting(5);
        render_thread.finished(s4);
        render_thread.finished(s3);
        let line = lost.work_at_loss();
        assert!(line.starts_with("last submission frame 5, 0."), "{line}");
        assert!(line.contains("not finished, frame 4 finished"), "{line}");
        render_thread.finished(s5);
        assert!(lost.work_at_loss().ends_with(GPU_WORK_VERDICTS[0]));
    }

    /// Two submissions of one frame (the eyes of an XR frame, the journal's
    /// copies then the frame's own): the first one finishing does not mark
    /// the second finished.
    #[test]
    fn submissions_of_one_frame_are_told_apart() {
        let lost = DeviceLost::default();
        let left = lost.submitting(601);
        let right = lost.submitting(601);
        assert_ne!(left, right);
        lost.finished(left);
        let line = lost.work_at_loss();
        assert!(line.contains("not finished, frame 601 finished"), "{line}");
        assert!(line.ends_with(GPU_WORK_VERDICTS[2]), "{line}");
        lost.finished(right);
        assert!(lost.work_at_loss().ends_with(GPU_WORK_VERDICTS[0]));
        // the first eye's late news does not undo the second's
        lost.finished(left);
        assert!(lost.work_at_loss().ends_with(GPU_WORK_VERDICTS[0]));
    }

    /// The work of crash reports, replayed: `finished_age` since the GPU
    /// last finished something, then `frames` submissions (each followed by
    /// the news a submit hands over), the first one `interval` after that
    /// finish, the newest `newest_age` before the loss. The reports do not
    /// say when the first unfinished one was sent: one frame's interval at
    /// their frame rate. `newest_news`: the newest submit returned before
    /// the loss and handed its news over; a loss that submit found itself
    /// gave none, wgpu-core running the device-lost callback inside it
    /// (`Device::lose`), before `tracked` records the submit.
    fn replay(finished_age: Duration, interval: Duration, frames: u64, newest_age: Duration, newest_news: bool) -> String {
        let t0 = Instant::now();
        let loss = t0 + finished_age;
        let mut w = Work::default();
        let done = w.submitting(100, t0);
        w.checked = Some(t0);
        w.finished(done, t0);
        let (first, newest) = (t0 + interval, t0 + (finished_age - newest_age));
        for i in 1..=frames {
            // spread between the first and the newest submission
            let share = if frames == 1 { 1.0 } else { (i - 1) as f64 / (frames - 1) as f64 };
            let at = first + newest.saturating_duration_since(first).mul_f64(share);
            w.submitting(100 + i, at);
            if i < frames || newest_news {
                w.checked = Some(at);
            }
        }
        w.at_loss(loss)
    }

    /// A render thread that went on submitting while the GPU finished
    /// nothing: the newest submission a few ms old, the oldest unfinished
    /// one seconds old. The reports called these faults (#3240).
    #[test]
    fn a_gpu_that_stopped_finishing_is_a_hang_however_fresh_the_last_submission() {
        let ms = Duration::from_millis;
        // an Intel UHD report of #3240 (30 fps): 5 frames since frame 100
        // finished 2.267 s before, the newest 5 ms before
        let intel = replay(ms(2267), ms(33), 5, ms(5), true);
        assert_eq!(
            intel,
            "last submission frame 105, 0.005 s before, not finished, frame 100 finished 2.267 s before, \
             a hang (the card had finished nothing for 0.5 s or more)"
        );
        // an RX 9070 XT at 240 fps: 3 frames queued, nothing finished for
        // 0.739 s, the newest 0.000 s before. A hang if a submit or a poll
        // brought news 0.5 s after the first unfinished one; the report does
        // not say. Found inside the newest submit, with no news since the
        // one before (0.371 s), it is undecided
        assert!(replay(ms(739), ms(4), 3, ms(0), true).ends_with(GPU_WORK_VERDICTS[4]));
        assert!(replay(ms(739), ms(4), 3, ms(0), false).ends_with(GPU_WORK_VERDICTS[3]));
        // a fault within a frame stays a fault: 1 frame, lost at once
        assert!(replay(ms(0), ms(0), 1, ms(0), false).ends_with(GPU_WORK_VERDICTS[2]));
        // under HANG_AFTER the stall leaves it undecided (an RX 7600 at
        // 157 fps: 2 frames, nothing finished for 0.472 s), as the same
        // stall without the fresh submission is
        assert!(replay(ms(472), ms(6), 2, ms(0), true).ends_with(GPU_WORK_VERDICTS[3]));
        assert!(replay(ms(472), ms(6), 1, ms(466), true).ends_with(GPU_WORK_VERDICTS[3]));
    }

    /// A GPU working through a queue of slow frames finishes one now and
    /// then: the time since the last finish is the stall, not the age of
    /// the oldest submission waiting behind it.
    #[test]
    fn a_gpu_still_finishing_work_has_not_stalled() {
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let mut w = Work::default();
        let first = w.submitting(1, t0);
        w.checked = Some(t0);
        w.submitting(2, t0 + ms(10));
        w.checked = Some(t0 + ms(10));
        // the first frame took 0.6 s; its news comes with the next submit,
        // which finds the loss of a fault in its own work
        w.finished(first, t0 + ms(600));
        w.checked = Some(t0 + ms(600));
        w.submitting(3, t0 + ms(605));
        let line = w.at_loss(t0 + ms(606));
        assert!(line.ends_with(GPU_WORK_VERDICTS[2]), "{line}");
    }

    /// A card left idle after its last finish has not stalled: the stall
    /// counts from the oldest unfinished submission when that came later,
    /// so a fault in the first work after the pause is a fault.
    #[test]
    fn an_idle_card_has_not_stalled() {
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let mut w = Work::default();
        let first = w.submitting(1, t0);
        w.finished(first, t0 + ms(5));
        w.checked = Some(t0 + ms(5));
        // a second with nothing to draw, then a frame, polled, that faults
        let second = w.submitting(2, t0 + ms(1000));
        w.queued(second, t0 + ms(1001));
        w.checked = Some(t0 + ms(1005));
        let line = w.at_loss(t0 + ms(1010));
        assert!(line.ends_with(GPU_WORK_VERDICTS[2]), "{line}");
    }

    /// Work finished during a render thread stall has no news until the next
    /// submit or poll: until then it is not counted as unfinished, so a
    /// fault in the first submission after the stall is not called a hang.
    #[test]
    fn a_stall_without_news_is_not_a_hang() {
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let mut w = Work::default();
        let early: Vec<Submission> = (0..3)
            .map(|i| {
                let s = w.submitting(10 + i, t0 + ms(16 * i));
                w.checked = Some(t0 + ms(16 * i));
                s
            })
            .collect();
        // 3 s without a frame, then a submit that finds the loss before
        // handing over the news of the three
        w.submitting(13, t0 + ms(3000));
        let line = w.at_loss(t0 + ms(3001));
        assert!(line.ends_with(GPU_WORK_VERDICTS[2]), "{line}");
        // the same submit, its news handed over first
        for s in early {
            w.finished(s, t0 + ms(3000));
        }
        w.checked = Some(t0 + ms(3000));
        let line = w.at_loss(t0 + ms(3001));
        assert!(line.ends_with(GPU_WORK_VERDICTS[2]), "{line}");
    }

    /// Past the limit the oldest unfinished submission is kept, and the
    /// last entry stands for the work beyond it: a GPU that finishes the
    /// first ones and stops on the next is still seen stalled. One finish
    /// of the newest ends them all.
    #[test]
    fn the_unfinished_work_is_kept_past_the_limit() {
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let mut w = Work::default();
        let sent: Vec<Submission> = (0..(OUTSTANDING_MAX as u64 + 10))
            .map(|i| {
                let s = w.submitting(i, t0 + ms(i));
                w.checked = Some(t0 + ms(i));
                s
            })
            .collect();
        assert_eq!(w.outstanding.len(), OUTSTANDING_MAX);
        assert_eq!(w.outstanding.front().map(|(s, _)| s.frame), Some(0));
        assert_eq!(w.submitted.map(|(s, _)| s.frame), Some(OUTSTANDING_MAX as u64 + 9));
        // a check 0.6 s after the oldest still finds it unfinished, and a
        // fresh submission finds the loss: a hang by the stall alone
        w.checked = Some(t0 + ms(600));
        w.submitting(1000, t0 + ms(600));
        let line = w.at_loss(t0 + ms(601));
        assert!(line.contains("0.001 s before") && line.ends_with(GPU_WORK_VERDICTS[4]), "{line}");
        // the GPU finishes the tracked ones and stops on the first beyond:
        // that one is still counted
        w.finished(sent[OUTSTANDING_MAX - 1], t0 + ms(650));
        assert_eq!(w.outstanding.len(), 1);
        w.checked = Some(t0 + ms(1300));
        let newest = w.submitting(1001, t0 + ms(1300));
        let line = w.at_loss(t0 + ms(1301));
        assert!(line.ends_with(GPU_WORK_VERDICTS[4]), "{line}");
        w.finished(newest, t0 + ms(1302));
        assert!(w.outstanding.is_empty());
        assert!(w.at_loss(t0 + ms(1303)).ends_with(GPU_WORK_VERDICTS[0]));
    }

    /// A submission's entry is timed from the end of its `queue.submit`: a
    /// thread slow in the call, with nothing else for the GPU, is not a
    /// stall (the newest's age is still from before the call). One folded
    /// into past the limit keeps the time of the first it stands for.
    #[test]
    fn a_submission_is_timed_from_its_submit_s_end() {
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let mut w = Work::default();
        // 0.6 s in the call, a poll at once, then a fault in the next one
        let first = w.submitting(1, t0);
        w.checked = Some(t0);
        w.queued(first, t0 + ms(600));
        w.checked = Some(t0 + ms(601));
        let next = w.submitting(2, t0 + ms(602));
        let line = w.at_loss(t0 + ms(603));
        assert!(line.ends_with(GPU_WORK_VERDICTS[2]), "{line}");
        // its own call returning is no time for an earlier entry
        w.queued(next, t0 + ms(602));
        assert_eq!(w.outstanding.front().map(|(_, at)| *at), Some(t0 + ms(600)));

        let mut w = Work::default();
        let sent: Vec<Submission> = (0..OUTSTANDING_MAX as u64).map(|i| w.submitting(i, t0)).collect();
        let folded = w.submitting(100, t0 + ms(900));
        w.queued(folded, t0 + ms(900));
        w.finished(sent[OUTSTANDING_MAX - 2], t0 + ms(100));
        assert_eq!(w.outstanding.len(), 1);
        w.checked = Some(t0 + ms(950));
        w.submitting(101, t0 + ms(950));
        let line = w.at_loss(t0 + ms(951));
        assert!(line.ends_with(GPU_WORK_VERDICTS[4]), "{line}");
    }

    /// A wait that timed out read the GPU's progress too; an error before
    /// the read did not.
    #[test]
    fn a_timed_out_wait_is_news_of_the_work() {
        assert!(poll_read_progress(&Ok(wgpu::PollStatus::Poll)));
        assert!(poll_read_progress(&Ok(wgpu::PollStatus::QueueEmpty)));
        assert!(poll_read_progress(&Err(wgpu::PollError::Timeout)));
        assert!(!poll_read_progress(&Err(wgpu::PollError::WrongSubmissionIndex(2, 1))));
    }

    /// A wait that timed out read the progress at its end: the work was
    /// unfinished the whole wait, not only at its start (a 0.1 s frame
    /// pacing wait, renderer.rs, and a stall it carries past HANG_AFTER).
    #[test]
    fn a_timed_out_wait_read_the_work_at_its_end() {
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let timeout = Err(wgpu::PollError::Timeout);
        assert_eq!(read_at(&timeout, t0, Some(ms(100)), t0 + ms(101)), t0 + ms(100));
        // never later than the call's return
        assert_eq!(read_at(&timeout, t0, Some(ms(100)), t0 + ms(98)), t0 + ms(98));
        // a poll, or a wait that ended with the work, read it at its start
        assert_eq!(read_at(&Ok(wgpu::PollStatus::Poll), t0, None, t0 + ms(5)), t0);
        assert_eq!(read_at(&Ok(wgpu::PollStatus::WaitSucceeded), t0, Some(ms(100)), t0 + ms(40)), t0);
        // the stall of a frame 0.42 s unfinished, then the wait: a hang
        let mut w = Work::default();
        let done = w.submitting(100, t0);
        w.finished(done, t0);
        w.submitting(101, t0 + ms(16));
        w.checked = Some(read_at(&timeout, t0 + ms(421), Some(ms(100)), t0 + ms(522)));
        w.submitting(102, t0 + ms(522));
        let line = w.at_loss(t0 + ms(523));
        assert!(line.ends_with(GPU_WORK_VERDICTS[4]), "{line}");
    }

    /// The record a submit and a poll leave: a submit's news timed from
    /// its start and its entry from its return; a poll's news from when it
    /// read the progress; no news moves an earlier one back.
    #[test]
    fn submits_and_polls_leave_their_times_in_the_record() {
        // the device's error count is the process's: the GPU tests bump it
        let _gpu = crate::test_gpu::lock();
        let ms = Duration::from_millis;
        let lost = DeviceLost::default();
        let checked = |lost: &DeviceLost| lost.work.lock().ok().and_then(|w| w.checked);
        let mut entered = None;
        let (first, ()) = tracked(&lost, 1, || {
            entered = Some(Instant::now());
            std::thread::sleep(ms(2));
        });
        let entered = entered.expect("the submit ran");
        let news = checked(&lost).expect("a submit the device took is news");
        assert!(news <= entered, "the news is timed from the end of the submit");
        let entry = lost.work.lock().ok().and_then(|w| w.outstanding.front().map(|(_, at)| *at));
        assert!(
            entry.is_some_and(|at| at >= entered + ms(2)),
            "the entry is timed from before the submit returned"
        );
        // a rejected submit is no news
        let (_, ()) = tracked(&lost, 2, note_gpu_error);
        assert_eq!(checked(&lost), Some(news));
        // a timed-out wait read the work at its end
        let t0 = news + ms(10);
        lost.polled(Some(&Err(wgpu::PollError::Timeout)), None, t0, Some(ms(100)), t0 + ms(101));
        assert_eq!(checked(&lost), Some(t0 + ms(100)));
        // older news, of a poll or a submit, moves nothing back; an error before the read is none
        lost.polled(Some(&Ok(wgpu::PollStatus::Poll)), None, t0, None, t0 + ms(1));
        lost.queued(first, Some(t0), t0);
        lost.polled(
            Some(&Err(wgpu::PollError::WrongSubmissionIndex(2, 1))),
            None,
            t0 + ms(200),
            None,
            t0 + ms(201),
        );
        assert_eq!(checked(&lost), Some(t0 + ms(100)));
    }

    /// A submit the device rejected (a frame for a ray-tracing level never
    /// built) returns before it reads the GPU's progress: it is no news of
    /// the work. One the device took is.
    #[test]
    fn a_rejected_submit_is_no_news_of_the_work() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        device.on_uncaptured_error(Arc::new(|_: wgpu::Error| note_gpu_error()));
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        let (from, to) = (buffer(wgpu::BufferUsages::COPY_SRC), buffer(wgpu::BufferUsages::COPY_DST));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(&from, 0, &to, 0, 16);
        let copy = encoder.finish();
        // a buffer destroyed after it was recorded: the device rejects the submit
        from.destroy();
        let lost = DeviceLost::default();
        let errors = GPU_ERRORS.load(Ordering::Relaxed);
        let own = gpu_errors();
        submit_tracked(&lost, &queue, 1, [copy]);
        assert!(GPU_ERRORS.load(Ordering::Relaxed) > errors, "the submit was not rejected");
        // wgpu tells the handler on the thread that submitted: what a photo
        // frame's `rejected` rests on
        assert!(gpu_errors() > own, "the rejection was not counted on the submitting thread");
        assert_eq!(lost.work.lock().map(|w| w.checked).ok(), Some(None));
        let empty = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default()).finish();
        submit_tracked(&lost, &queue, 2, [empty]);
        assert!(lost.work.lock().is_ok_and(|w| w.checked.is_some()));
    }

    /// A frame that the device rejects leaves what was uploaded with it on the
    /// card.
    #[test]
    fn a_rejected_frame_does_not_take_its_uploads_along() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        device.on_uncaptured_error(Arc::new(|_: wgpu::Error| note_gpu_error()));
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        let copy = |from: &wgpu::Buffer, to: &wgpu::Buffer| {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            encoder.copy_buffer_to_buffer(from, 0, to, 0, 16);
            encoder.finish()
        };
        let (sent, scene) = (
            buffer(wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST),
            buffer(wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST),
        );
        queue.write_buffer(&sent, 0, &[7; 16]);
        let uploads = copy(&sent, &scene);
        // the frame draws with an object that the card has no more
        let (gone, target) = (buffer(wgpu::BufferUsages::COPY_SRC), buffer(wgpu::BufferUsages::COPY_DST));
        let drawn = copy(&gone, &target);
        gone.destroy();
        let (lost, errors) = (DeviceLost::default(), gpu_errors());
        let (_, rejected) = submit_frame(&lost, &queue, 1, [None, Some(uploads)], [drawn]);
        assert!(rejected);
        assert!(gpu_errors() > errors, "the frame was not rejected");
        let read = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
        // Conversely, a refused upload does not imply a refused draw.
        let bad = buffer(wgpu::BufferUsages::COPY_SRC);
        let upload = copy(&bad, &target);
        bad.destroy();
        let before = gpu_errors();
        let (_, rejected) = submit_frame(&lost, &queue, 2, [None, Some(upload)], [copy(&scene, &read)]);
        assert!(gpu_errors() > before);
        assert!(!rejected);
        read.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        assert_eq!(read.get_mapped_range(..).expect("mapped")[..], [7; 16]);
    }

    /// Inside a `gpu_alloc::scoped`, a submit the device rejected goes to
    /// the scope, not to the device's handler: no submit there is news of
    /// the work. Out of it, one the device took is.
    #[test]
    fn a_submit_inside_an_error_scope_is_no_news_of_the_work() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        device.on_uncaptured_error(Arc::new(|_: wgpu::Error| note_gpu_error()));
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        let (from, to) = (buffer(wgpu::BufferUsages::COPY_SRC), buffer(wgpu::BufferUsages::COPY_DST));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(&from, 0, &to, 0, 16);
        let copy = encoder.finish();
        from.destroy();
        let lost = DeviceLost::default();
        let ((), refused) = crate::gpu_alloc::scoped_error(&device, || {
            submit_tracked(&lost, &queue, 1, [copy]);
            let empty = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default()).finish();
            submit_tracked(&lost, &queue, 2, [empty]);
        });
        assert!(refused.is_some(), "the scope did not take the refusal");
        assert_eq!(lost.work.lock().map(|w| w.checked).ok(), Some(None));
        let empty = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default()).finish();
        submit_tracked(&lost, &queue, 3, [empty]);
        assert!(lost.work.lock().is_ok_and(|w| w.checked.is_some()));
    }

    /// Once the loss is marked, no call is news of the work: wgpu rejects a
    /// submit on a lost device before it reads the GPU's progress, and
    /// keeps that error from the device's handler; a poll reads a device
    /// already lost. A submit of the render thread while another thread's
    /// callback runs keeps the verdict the news before the loss gave.
    #[test]
    fn no_call_is_news_once_the_loss_is_marked() {
        let ms = Duration::from_millis;
        let lost = DeviceLost::default();
        let checked = |lost: &DeviceLost| lost.work.lock().ok().and_then(|w| w.checked);
        let t0 = Instant::now();
        let first = lost.submitting(1);
        lost.queued(first, Some(t0), t0 + ms(1));
        assert_eq!(checked(&lost), Some(t0));
        // the flag alone: `set_by` also writes the process's first sighting,
        // which other tests read
        lost.lost.store(true, Ordering::Release);
        let second = lost.submitting(2);
        lost.queued(second, Some(t0 + ms(600)), t0 + ms(601));
        lost.polled(Some(&Ok(wgpu::PollStatus::Poll)), None, t0 + ms(700), None, t0 + ms(701));
        assert_eq!(checked(&lost), Some(t0));
        assert!(
            !lost.work_at_loss().ends_with(GPU_WORK_VERDICTS[4]),
            "a rejected call made the stall"
        );
    }

    /// A poll that finds the queue empty saw done every submission whose
    /// submit had returned when it began, before their callbacks run: not
    /// one still in its submit, and nothing once the loss is marked.
    #[test]
    fn an_empty_queue_finished_the_work_submitted_before_the_poll() {
        let ms = Duration::from_millis;
        let lost = DeviceLost::default();
        let t0 = Instant::now();
        let first = lost.submitting(1);
        lost.queued(first, Some(t0), t0 + ms(1));
        let second = lost.submitting(2);
        lost.queued(second, Some(t0 + ms(2)), t0 + ms(3));
        let returned = lost.work.lock().ok().and_then(|w| w.returned);
        assert_eq!(returned, Some(second));
        // a third still in its submit when the poll began
        let third = lost.submitting(3);
        lost.polled(Some(&Ok(wgpu::PollStatus::QueueEmpty)), returned, t0 + ms(10), None, t0 + ms(10));
        let left = |lost: &DeviceLost| {
            lost.work
                .lock()
                .map(|w| w.outstanding.iter().map(|(s, _)| s.token).collect::<Vec<_>>())
                .unwrap_or_default()
        };
        assert_eq!(left(&lost), vec![third.token]);
        lost.queued(third, Some(t0 + ms(11)), t0 + ms(12));
        lost.lost.store(true, Ordering::Release);
        lost.polled(Some(&Ok(wgpu::PollStatus::QueueEmpty)), Some(third), t0 + ms(20), None, t0 + ms(20));
        assert_eq!(left(&lost), vec![third.token]);
    }

    /// A poll's record: its news timed from its start (a timed-out wait's
    /// from its timeout's end), the work it saw finished only when it found
    /// the queue empty, and only the work whose submit had returned before
    /// it began.
    #[test]
    fn a_poll_is_timed_from_its_start_and_empties_only_an_empty_queue() {
        use std::cell::Cell;
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let left = |lost: &DeviceLost| {
            lost.work
                .lock()
                .map(|w| w.outstanding.iter().map(|(s, _)| s.token).collect::<Vec<_>>())
                .unwrap_or_default()
        };
        let checked = |lost: &DeviceLost| lost.work.lock().ok().and_then(|w| w.checked);
        // the clock reads the start, then the end 600 ms later
        let clock = |times: [Instant; 2]| {
            let next = Cell::new(0);
            move || {
                let at = times[next.get().min(1)];
                next.set(next.get() + 1);
                at
            }
        };
        let lost = DeviceLost::default();
        let first = lost.submitting(1);
        lost.queued(first, None, t0);
        for status in [wgpu::PollStatus::Poll, wgpu::PollStatus::WaitSucceeded] {
            let name = format!("{status:?}");
            lost.timed_poll(wgpu::PollType::Poll, clock([t0 + ms(10), t0 + ms(610)]), |_| Some(Ok(status)));
            assert_eq!(checked(&lost), Some(t0 + ms(10)), "{name}");
            assert_eq!(left(&lost), vec![first.token], "{name}");
        }
        lost.timed_poll(
            wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(ms(100)),
            },
            clock([t0 + ms(20), t0 + ms(620)]),
            |_| Some(Err(wgpu::PollError::Timeout)),
        );
        assert_eq!(checked(&lost), Some(t0 + ms(120)));
        // a submit returning while the poll runs is not among its work
        let second = lost.submitting(2);
        lost.timed_poll(wgpu::PollType::Poll, clock([t0 + ms(700), t0 + ms(701)]), |_| {
            lost.queued(second, None, t0 + ms(700));
            Some(Ok(wgpu::PollStatus::QueueEmpty))
        });
        assert_eq!(left(&lost), vec![second.token]);
    }

    /// On the GPU: a submission whose callback never runs (as when the
    /// pacer's poll took it) is seen finished by a wait that finds the
    /// queue empty.
    #[test]
    fn a_wait_that_empties_the_queue_finishes_the_submissions_before_it() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let lost = DeviceLost::default();
        let empty = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default()).finish();
        // the submit without its callback
        let (_, _) = tracked(&lost, 1, || queue.submit([empty]));
        assert!(lost.work.lock().is_ok_and(|w| w.outstanding.len() == 1));
        assert!(lost.wait(&device));
        assert!(lost.work.lock().is_ok_and(|w| w.outstanding.is_empty() && w.finished.is_some()));
    }

    /// On the GPU: a swapchain configuration waits for the device without
    /// the record (wgpu's own wait, whose callbacks a refused swapchain
    /// drops, and before which a loss in the configuration is marked). The
    /// record has waited first, so it is current when the configuration
    /// runs; the poll after it finishes in the record what was submitted in
    /// between and that wait saw done.
    #[test]
    fn a_swapchain_configuration_finds_the_record_current_and_leaves_it_so() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let lost = DeviceLost::default();
        let empty = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default()).finish();
        let (_, _) = tracked(&lost, 1, || queue.submit([empty]));
        crate::present::settled(&device, &lost, || {
            assert!(
                lost.work.lock().is_ok_and(|w| w.outstanding.is_empty()),
                "the work before the configuration is finished in the record when it runs"
            );
            // (another thread's submit, then wgpu's wait inside
            // `Surface::configure`, the record not told)
            let empty = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default()).finish();
            let (_, _) = tracked(&lost, 2, || queue.submit([empty]));
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            assert!(lost.work.lock().is_ok_and(|w| w.outstanding.len() == 1));
        });
        assert!(lost.work.lock().is_ok_and(|w| w.outstanding.is_empty() && w.finished.is_some()));
    }

    /// On the GPU: a device lost before the configuration's wait, or found
    /// lost by it (both marked by then), is not configured.
    #[test]
    fn a_swapchain_configuration_on_a_lost_device_is_skipped() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let lost = DeviceLost::default();
        // (marked as the callback or the wait would, without the loss on
        // record: that is the running renderer's)
        lost.lost.store(true, Ordering::Release);
        let mut configured = false;
        crate::present::settled(&device, &lost, || configured = true);
        assert!(!configured, "a lost device's configuration is skipped");
        let working = DeviceLost::default();
        crate::present::settled(&device, &working, || configured = true);
        assert!(configured, "a working device's configuration runs");
    }

    /// A wait that finds the device lost (wgpu's panic in `poll`, which
    /// `poll_guarded` gives as `None`) marks the loss: the mark the
    /// swapchain configuration's wait leaves for `present::settled`.
    #[test]
    fn a_wait_that_finds_the_loss_marks_it() {
        let _turn = DETAILS.lock().unwrap_or_else(|e| e.into_inner());
        let lost = DeviceLost::for_new_renderer();
        assert!(!lost.get());
        assert!(
            lost.timed_poll(wgpu::PollType::wait_indefinitely(), Instant::now, |_| None)
                .is_none()
        );
        assert!(lost.get());
        assert_eq!(loss_details().map(|(_, _, seen)| seen), Some("wait"));
        let _next = DeviceLost::for_new_renderer();
    }

    #[test]
    fn each_renderer_of_a_run_takes_the_next_loss_of_the_list() {
        assert_eq!(demo_frame_of(true, Some("600,700, 800"), 0), Some(600));
        assert_eq!(demo_frame_of(true, Some("600,700, 800"), 2), Some(800));
        assert_eq!(demo_frame_of(true, Some("600,700, 800"), 3), None);
        assert_eq!(demo_frame_of(true, Some("600"), 1), None, "a single loss, the first renderer's");
    }

    #[test]
    fn the_demo_loss_needs_the_demo_and_a_frame() {
        assert_eq!(demo_frame(true, Some("600")), Some(600));
        assert_eq!(demo_frame(true, Some(" 12 ")), Some(12));
        assert_eq!(demo_frame(false, Some("600")), None);
        assert_eq!(demo_frame(true, None), None);
        assert_eq!(demo_frame(true, Some("soon")), None);
    }
}
