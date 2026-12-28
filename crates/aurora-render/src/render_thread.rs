//! The render thread and the hand-off of frames to it.
//!
//! The main thread builds a frame packet (packet.rs) and goes on with the
//! next frame; this thread turns the packet into GPU work: queue writes,
//! pass encoding, `finish`, `submit`, `present`. A frame then costs the
//! longer of the two, not their sum.
//!
//! The hand-off ([`handoff`]) is a rendezvous, not a queue: the worker
//! holds at most one job and nothing waits behind it. When the main thread
//! comes with frame N+1 while frame N is still being drawn, it waits
//! (back-pressure) until N is presented, then hands N+1 over. A queued
//! frame would only add a frame of latency: the rate is bounded by the
//! slower thread either way. Each side measures its wait, reported by the
//! frame profile.
//!
//! Nothing here can block for ever: when the worker goes away (it
//! returned, or it panicked and its guard is dropped), every wait of the
//! owner ends with [`WorkerGone`]; when the owner closes or is dropped, the
//! worker's wait ends and it leaves its loop.
//!
//! AURORA_RENDER_THREAD=0 keeps the renderer on the main thread
//! ([`Host::Inline`]): the same packet, executed in place.

use crate::packet::{FramePacket, FrameResult};
use crate::renderer::Backend;
use glam::Vec3;
use parking_lot::{Condvar, Mutex};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The worker of a hand-off is gone: it returned or panicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerGone;

struct State<J, R> {
    /// Handed over, not taken by the worker yet.
    job: Option<J>,
    /// The worker is on a job it took.
    busy: bool,
    /// Result of the last finished job, until the owner takes it.
    result: Option<R>,
    /// The owner asked the worker to stop.
    closed: bool,
    worker_gone: bool,
    /// When the job the worker holds (or has not taken yet) was handed
    /// over: how long the GPU has kept it; and the worker's setup time then
    /// ([`crate::setup_work`]), to leave out what the hold spent in setup.
    handed: Option<(Instant, Duration)>,
    /// Tests: an owner / the worker is blocked in its wait, so that a test
    /// can time a wait from a moment it knows the wait had begun.
    #[cfg(test)]
    owner_waiting: usize,
    #[cfg(test)]
    worker_waiting: usize,
}

struct Shared<J, R> {
    state: Mutex<State<J, R>>,
    /// The worker's setup time, which its thread enters ([`Worker::setup`]).
    setup: Arc<crate::setup_work::Ledger>,
    to_worker: Condvar,
    to_owner: Condvar,
}

/// A rendezvous between the thread that makes jobs (owner) and the one
/// that runs them (worker): one job at a time, none queued.
pub fn handoff<J, R>() -> (Owner<J, R>, Worker<J, R>) {
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            job: None,
            busy: false,
            result: None,
            closed: false,
            worker_gone: false,
            handed: None,
            #[cfg(test)]
            owner_waiting: 0,
            #[cfg(test)]
            worker_waiting: 0,
        }),
        setup: Arc::default(),
        to_worker: Condvar::new(),
        to_owner: Condvar::new(),
    });
    (Owner(shared.clone()), Worker(shared))
}

/// What a `submit` returns.
#[derive(Debug, PartialEq)]
pub struct Submitted<R> {
    /// Result of the job before this one, when it was not taken yet.
    pub previous: Option<R>,
    /// Time spent waiting for the worker to be free (back-pressure).
    pub waited: Duration,
}

pub struct Owner<J, R>(Arc<Shared<J, R>>);

impl<J, R> Owner<J, R> {
    /// Wait until the worker holds nothing; the time it took.
    fn wait_free(&self, s: &mut parking_lot::MutexGuard<'_, State<J, R>>) -> Result<Duration, WorkerGone> {
        let mut waited = Duration::ZERO;
        if (s.busy || s.job.is_some()) && !s.worker_gone {
            let t = Instant::now();
            #[cfg(test)]
            {
                s.owner_waiting += 1;
            }
            while (s.busy || s.job.is_some()) && !s.worker_gone {
                self.0.to_owner.wait(s);
            }
            #[cfg(test)]
            {
                s.owner_waiting -= 1;
            }
            waited = t.elapsed();
        }
        if s.worker_gone { Err(WorkerGone) } else { Ok(waited) }
    }

    /// Hand a job over, waiting first for the worker to finish the one it
    /// has. Returns as soon as the job is handed over.
    pub fn submit(&self, job: J) -> Result<Submitted<R>, WorkerGone> {
        let mut s = self.0.state.lock();
        let waited = self.wait_free(&mut s)?;
        let previous = s.result.take();
        s.job = Some(job);
        let now = Instant::now();
        s.handed = Some((now, self.0.setup.spent_at(now)));
        self.0.to_worker.notify_one();
        Ok(Submitted { previous, waited })
    }

    /// Wait for the job handed over to be done; its result unless already
    /// taken (None also when nothing was submitted).
    pub fn finish(&self) -> Result<Option<R>, WorkerGone> {
        let mut s = self.0.state.lock();
        self.wait_free(&mut s)?;
        Ok(s.result.take())
    }

    /// Wait until the worker holds nothing, but not past `deadline`: false
    /// when it still holds its job then (a GPU that stopped answering keeps
    /// the render thread in a driver call; the main thread must not wait
    /// with it, or the window stops answering too). Nothing is handed over.
    pub fn wait_until_free(&self, deadline: Instant) -> Result<bool, WorkerGone> {
        let mut s = self.0.state.lock();
        while (s.busy || s.job.is_some()) && !s.worker_gone {
            if self.0.to_owner.wait_until(&mut s, deadline).timed_out() {
                break;
            }
        }
        if s.worker_gone {
            return Err(WorkerGone);
        }
        Ok(!(s.busy || s.job.is_some()))
    }

    /// Like [`Self::finish`], but not past `deadline`: Ok(None) also when
    /// the job is still in the worker's hands then.
    pub fn finish_until(&self, deadline: Instant) -> Result<Option<R>, WorkerGone> {
        if !self.wait_until_free(deadline)? {
            return Ok(None);
        }
        Ok(self.0.state.lock().result.take())
    }

    /// How long the worker has held the job handed over; None when it holds
    /// nothing.
    pub fn held_for(&self) -> Option<Duration> {
        let s = self.0.state.lock();
        (s.busy || s.job.is_some()).then(|| s.handed.map(|(t, _)| t.elapsed())).flatten()
    }

    /// [`Owner::held_for`] less the worker's setup during the hold
    /// ([`crate::setup_work::outside_setup`]): a library's one-time start
    /// is not a graphics card that stopped answering.
    pub fn held_outside_setup(&self) -> Option<Duration> {
        self.held_and_setup().map(|(held, setup)| held - setup)
    }

    /// [`Owner::held_for`] and the setup during it (up to
    /// [`crate::setup_work::SETUP_CAP`]), read at one instant: the setup is
    /// never more than the hold.
    pub fn held_and_setup(&self) -> Option<(Duration, Duration)> {
        let s = self.0.state.lock();
        let (handed, setup_then) = s.handed.filter(|_| s.busy || s.job.is_some())?;
        let now = Instant::now();
        let held = now.saturating_duration_since(handed);
        let setup = self.0.setup.spent_at(now).saturating_sub(setup_then);
        Some((held, held - crate::setup_work::outside_setup(held, setup)))
    }

    /// The setup the worker is in now and for how long, for the log.
    pub fn setup_running(&self) -> Option<(&'static str, Duration)> {
        self.0.setup.current_at(Instant::now())
    }

    /// The result of the job handed over when the worker is already done
    /// with it, without waiting; None while it is not (or once taken).
    pub fn take_ready(&self) -> Result<Option<R>, WorkerGone> {
        let mut s = self.0.state.lock();
        if s.worker_gone {
            return Err(WorkerGone);
        }
        if s.busy || s.job.is_some() {
            return Ok(None);
        }
        Ok(s.result.take())
    }

    /// Ask the worker to stop: its wait for a job ends, a job not taken
    /// yet is dropped.
    pub fn close(&self) {
        let mut s = self.0.state.lock();
        s.closed = true;
        s.job = None;
        self.0.to_worker.notify_all();
    }
}

impl<J, R> Drop for Owner<J, R> {
    fn drop(&mut self) {
        self.close();
    }
}

pub struct Worker<J, R>(Arc<Shared<J, R>>);

impl<J, R> Worker<J, R> {
    /// Wait for the next job; the time spent waiting for it. None once
    /// the owner closed.
    pub fn next(&self) -> Option<(J, Duration)> {
        let mut s = self.0.state.lock();
        let t = Instant::now();
        #[cfg(test)]
        {
            s.worker_waiting += 1;
        }
        while s.job.is_none() && !s.closed {
            self.0.to_worker.wait(&mut s);
        }
        #[cfg(test)]
        {
            s.worker_waiting -= 1;
        }
        if s.closed {
            return None;
        }
        let job = s.job.take()?;
        s.busy = true;
        Some((job, t.elapsed()))
    }

    /// The setup time of this worker, for its thread to enter
    /// ([`crate::setup_work::enter`]).
    pub fn setup(&self) -> Arc<crate::setup_work::Ledger> {
        self.0.setup.clone()
    }

    /// The job taken is done: the owner may hand the next one over.
    pub fn complete(&self, result: R) {
        let mut s = self.0.state.lock();
        s.result = Some(result);
        s.busy = false;
        s.handed = None;
        self.0.to_owner.notify_all();
    }
}

impl<J, R> Drop for Worker<J, R> {
    /// Also runs when the worker thread unwinds from a panic: the owner
    /// must never wait for a thread that is gone.
    fn drop(&mut self) {
        let mut s = self.0.state.lock();
        s.worker_gone = true;
        s.busy = false;
        s.job = None;
        self.0.to_owner.notify_all();
    }
}

/// What the render thread is asked to do.
pub(crate) enum Job {
    Frame(Box<FramePacket>),
    /// Depth under a pixel of the last frame drawn, waiting for the GPU
    /// (clicks). Handed over like a frame, so it runs after the frame in
    /// flight: the depth and the camera are those of the last frame built.
    Pick {
        x: f32,
        y: f32,
    },
}

pub(crate) enum Done {
    Frame(Box<FrameResult>),
    Pick(Option<Vec3>),
}

/// What the surface is made from (the window), kept alive with the
/// backend: dropped after it, or kept by a render thread left behind in
/// the driver, which may still be in acquire / present on its swapchain.
pub(crate) type KeepAlive = Arc<dyn std::any::Any + Send + Sync>;

/// Where the backend runs. The backend drops before its keep-alive
/// (`Host`'s drop, then field order).
pub(crate) enum Host {
    /// On the calling thread (AURORA_RENDER_THREAD=0). Dropped by `Host`'s
    /// drop, through [`drop_backend`].
    Inline(
        std::mem::ManuallyDrop<Box<Backend>>,
        // only held, to drop after the backend
        #[allow(dead_code)] KeepAlive,
    ),
    Thread {
        owner: Owner<Job, Done>,
        /// Gives the backend and its keep-alive back when it ends.
        thread: Option<std::thread::JoinHandle<Option<(Backend, KeepAlive)>>>,
        /// Whether `Host`'s drop left the thread behind, which then drops
        /// the backend itself.
        leave: Leave,
    },
}

/// Who drops the backend of a render thread `Host`'s drop stopped waiting
/// for (`LEAVE_WAIT`): the thread, once the driver lets it go, or `Host`,
/// when the thread gave it back just as the wait ended. Exactly one of them:
/// whichever comes second sees what the first one decided. A backend given
/// back to a `JoinHandle` that is gone would drop in std's thread result,
/// outside `drop_guarded`, where a panic aborts the process ("thread result
/// panicked on drop").
#[derive(Clone, Default)]
pub(crate) struct Leave(Arc<Mutex<LeaveState>>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LeaveState {
    #[default]
    Running,
    /// The thread gave the backend back: `Host` joins it.
    Returned,
    /// `Host` stopped waiting: the thread drops the backend itself.
    LeftBehind,
    /// The thread ended by a panic: its backend dropped as it unwound, on a
    /// device that may be lost without the renderer knowing yet.
    Panicked,
}

impl Leave {
    /// The thread, its loop over: true when it gives the backend back to
    /// `Host`, false when `Host` left it behind and it drops it itself.
    fn thread_returns(&self) -> bool {
        let mut state = self.0.lock();
        if *state == LeaveState::LeftBehind {
            return false;
        }
        *state = LeaveState::Returned;
        true
    }

    /// `Host`, its wait over with the thread still running: true when it
    /// leaves the thread behind, false when the thread has just given the
    /// backend back (it is then joined at once).
    fn host_leaves(&self) -> bool {
        let mut state = self.0.lock();
        if *state == LeaveState::Returned {
            return false;
        }
        *state = LeaveState::LeftBehind;
        true
    }

    /// `Host`'s drop left the thread behind in the driver.
    pub(crate) fn left_behind(&self) -> bool {
        *self.0.lock() == LeaveState::LeftBehind
    }

    /// `Host`'s drop found the thread ended by a panic.
    fn host_saw_panic(&self) {
        *self.0.lock() = LeaveState::Panicked;
    }

    /// The thread ended by a panic (`Host`'s drop).
    pub(crate) fn panicked(&self) -> bool {
        *self.0.lock() == LeaveState::Panicked
    }
}

/// AURORA_RENDER_THREAD=0 turns the render thread off (comparison,
/// debugging); anything else, or nothing, leaves it on.
pub(crate) fn thread_wanted(var: Option<&str>) -> bool {
    !matches!(var.map(str::trim), Some("0" | "off" | "false" | "no"))
}

impl Host {
    pub fn new(backend: Backend, keep: KeepAlive, threaded: bool) -> Host {
        if !threaded {
            return Host::Inline(std::mem::ManuallyDrop::new(Box::new(backend)), keep);
        }
        let (owner, worker) = handoff();
        // the backend goes to the thread; it comes back only if the thread
        // cannot be started
        let slot = Arc::new(Mutex::new(Some((backend, keep))));
        let for_thread = slot.clone();
        let leave = Leave::default();
        let for_leave = leave.clone();
        // the renderer's cache, for every pipeline made on this thread and
        // the workers it starts: a thread left behind in the driver (`drop`)
        // that comes back after a recovery never takes the next renderer's
        // cache, whose device has the same id (#5387)
        let cache = slot.lock().as_ref().map(|(backend, _)| backend.pipeline_cache());
        let spawned = render_thread().spawn(move || {
            enter_render_thread();
            let _cache = cache.as_ref().map(crate::pipeline_cache::enter);
            let _setup = crate::setup_work::enter(worker.setup());
            let (backend, keep) = for_thread.lock().take()?;
            let backend = run(backend, worker);
            if for_leave.thread_returns() {
                return Some((backend, keep));
            }
            // left behind by `Host`'s drop while in the driver: the backend
            // drops here, guarded as `Host` would have, then its keep-alive
            log::warn!("render thread back from the GPU after it was left behind: its backend drops now");
            drop_backend(backend);
            drop(keep);
            None
        });
        match spawned {
            Ok(thread) => Host::Thread {
                owner,
                thread: Some(thread),
                leave,
            },
            Err(e) => {
                log::warn!("render thread not started ({e}): rendering on the main thread");
                match slot.lock().take() {
                    Some((backend, keep)) => Host::Inline(std::mem::ManuallyDrop::new(Box::new(backend)), keep),
                    // the closure never ran, so the backend is still there;
                    // were it not, every hand-over would report the worker gone
                    None => Host::Thread {
                        owner,
                        thread: None,
                        leave,
                    },
                }
            }
        }
    }

    pub fn threaded(&self) -> bool {
        matches!(self, Host::Thread { .. })
    }

    /// The render thread's leaving, to read after the host is dropped.
    pub(crate) fn leave_watch(&self) -> Option<Leave> {
        match self {
            Host::Thread { leave, .. } => Some(leave.clone()),
            Host::Inline(..) => None,
        }
    }
}

/// How long closing waits for the render thread to leave. A GPU that
/// stopped answering keeps it in a driver call for ever: the viewer then
/// closes without it (the process ends it) instead of hanging at exit.
const LEAVE_WAIT: Duration = Duration::from_secs(3);

/// A render thread of this process was left behind in the GPU (`Host`'s
/// drop), even one that returned since: it drops its own reference to the
/// device when its frame ends, and that frame might still start frame
/// generation (Windows) or sl-ngx's presenter (Linux with DLSS), or make a
/// window outside's first swapchain, after the exit looked, so the device
/// stays to the process (`outside::device_kept_at_exit`).
#[cfg(any(windows, all(feature = "dlss", target_os = "linux")))]
static LEFT_BEHIND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a render thread of this process was ever left behind.
#[cfg(any(windows, all(feature = "dlss", target_os = "linux")))]
pub(crate) fn ever_left_behind() -> bool {
    LEFT_BEHIND.load(std::sync::atomic::Ordering::Relaxed)
}

/// The render thread's stack. DLSS starts at the bottom of `render_frame`
/// (`dlss::optimal_size` from `make_targets_now`), and NVIDIA's start
/// (`NVSDK_NGX_VULKAN_Init_ProjectID_Ext`, under `slSetVulkanInfo`) clears a
/// 1 MB frame of its own under the renderer's, about 0.9 MB in December 2026
/// and growing: Rust's default 2 MB overflowed (#5946). This much leaves the
/// renderer room to grow; only the pages the thread touches are used.
const RENDER_STACK: usize = 16 << 20;

thread_local! {
    // no destructor and nothing to set up: readable inside the allocator
    static RENDERS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Called as a thread that draws or presents the window's frames starts.
pub(crate) fn enter_render_thread() {
    RENDERS.set(true);
}

/// Whether the calling thread draws or presents the window's frames: the
/// viewer's allocator waits less there for memory the system refused
/// (allocator/refused.rs).
pub fn on_render_thread() -> bool {
    RENDERS.get()
}

fn render_thread() -> std::thread::Builder {
    std::thread::Builder::new().name("aurora-render".into()).stack_size(RENDER_STACK)
}

/// Runs `f` on a thread with the render thread's stack and waits for it:
/// for what the render thread does that a renderer's start needs before
/// there is one. The main thread's is 1 MB on Windows, all of it NVIDIA's
/// frame (see [`RENDER_STACK`]). `None` when no thread could be made.
pub(crate) fn on_render_stack<T: Send>(f: impl FnOnce() -> T + Send) -> Option<T> {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .name("aurora-render-start".into())
            .stack_size(RENDER_STACK)
            .spawn_scoped(scope, f);
        match thread {
            Ok(thread) => Some(thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))),
            Err(e) => {
                log::warn!("no thread for the renderer's start: {e}");
                None
            }
        }
    })
}

/// Drops the backend; a lost device's through `drop_guarded`, where wgpu's
/// queue may panic on its last wait (#3915, device_lost.rs).
/// AURORA_DEMO_GPU_DROP_FAIL=1 (with AURORA_DEMO and AURORA_DEMO_GPU_LOST):
/// that panic, as wgpu gives it, for the lost backend the recovery drops.
fn drop_backend(backend: Backend) {
    let lost = backend.device_lost();
    let demo_fail = lost && std::env::var_os("AURORA_DEMO").is_some() && std::env::var_os("AURORA_DEMO_GPU_DROP_FAIL").is_some();
    crate::device_lost::drop_guarded(lost, move || {
        if demo_fail {
            // the backend drops while this unwinds, inside the guard
            panic!("Unexpected error while waiting for queue idle on drop: Unexpected (AURORA_DEMO_GPU_DROP_FAIL)");
        }
        drop(backend);
    });
}

impl Drop for Host {
    /// The render thread finishes the frame in its hands, then leaves and
    /// gives the backend back: the surface and the swapchain are destroyed
    /// by the thread that created them, as without a render thread.
    fn drop(&mut self) {
        if let Host::Inline(backend, _) = self {
            // SAFETY: taken once, here, and never used again: the host is
            // being dropped, and its keep-alive drops after this.
            let backend = unsafe { std::mem::ManuallyDrop::take(backend) };
            drop_backend(*backend);
            return;
        }
        if let Host::Thread { owner, thread, leave } = self {
            owner.close();
            if let Some(t) = thread.take() {
                let deadline = Instant::now() + LEAVE_WAIT;
                while !t.is_finished() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
                // (a thread that gave the backend back just now is joined)
                if !t.is_finished() && leave.host_leaves() {
                    // the window stays with it (its keep-alive); the thread
                    // drops the backend itself if the driver lets it go
                    log::error!("render thread still in the GPU after {LEAVE_WAIT:?}: left behind");
                    // its DLSS may still submit once the call returns:
                    // Streamline, started on a device that works, is not ended
                    // under it by the next device, which opens without
                    // DLSS (dlss.rs). If the thread returns at last, its
                    // result (the backend) is dropped as it ends, and the
                    // backend's drop shuts Streamline down there (dlss::closing)
                    crate::dlss::left_behind();
                    #[cfg(any(windows, all(feature = "dlss", target_os = "linux")))]
                    LEFT_BEHIND.store(true, std::sync::atomic::Ordering::Relaxed);
                    return;
                }
                match t.join() {
                    Ok(Some((backend, keep))) => {
                        drop_backend(backend);
                        drop(keep);
                    }
                    Ok(None) => {}
                    Err(_) => {
                        log::error!("render thread ended by a panic");
                        leave.host_saw_panic();
                    }
                }
            }
        }
    }
}

/// `AURORA_DEMO_GPU_STALL=<frame>[:<seconds>]`, with `AURORA_DEMO` only: the
/// render thread holds that frame as a GPU that stopped answering would
/// (30 s by default), to show what the window does meanwhile.
/// `AURORA_DEMO_GPU_SETUP` takes the same value and holds the frame as a
/// library's one-time setup would (NGX's after a driver update), inside
/// [`crate::setup_work::begin`]: no notice for it.
fn demo_stall(demo: bool, var: Option<&str>) -> Option<(u64, Duration)> {
    if !demo {
        return None;
    }
    let (frame, seconds) = match var?.split_once(':') {
        Some((frame, seconds)) => (frame, seconds.trim().parse().ok()?),
        None => (var?, 30),
    };
    Some((frame.trim().parse().ok()?, Duration::from_secs(seconds)))
}

/// Trial (AURORA_TEXTURE_TRACE of the viewer): told each frame handed to this
/// thread, then to the screen.
pub static ON_HANDED: std::sync::OnceLock<fn(u64)> = std::sync::OnceLock::new();
pub static ON_PRESENTED: std::sync::OnceLock<fn(u64)> = std::sync::OnceLock::new();

/// The render thread's loop; returns the backend when the owner closes.
fn run(mut backend: Backend, worker: Worker<Job, Done>) -> Backend {
    let demo = std::env::var_os("AURORA_DEMO").is_some();
    let stall = demo_stall(demo, std::env::var("AURORA_DEMO_GPU_STALL").ok().as_deref());
    let setup = demo_stall(demo, std::env::var("AURORA_DEMO_GPU_SETUP").ok().as_deref());
    while let Some((job, idle)) = worker.next() {
        crate::frame_priority::apply();
        crate::frame_priority::frame_thread_turn();
        let mut presented = None;
        let done = match job {
            Job::Frame(packet) => {
                presented = Some(packet.index);
                // the frame before already done: the main thread hears it now
                backend.poll_finished();
                if let Some((frame, hold)) = stall
                    && packet.index == frame
                {
                    log::warn!("AURORA_DEMO_GPU_STALL: frame {frame} held {hold:?}");
                    std::thread::sleep(hold);
                }
                if let Some((frame, hold)) = setup
                    && packet.index == frame
                {
                    log::warn!("AURORA_DEMO_GPU_SETUP: frame {frame} held {hold:?} in setup");
                    let _setup = crate::setup_work::begin("a demo setup (AURORA_DEMO_GPU_SETUP)");
                    std::thread::sleep(hold);
                }
                let t = Instant::now();
                let index = packet.index;
                let mut result = backend.render(*packet);
                if let Some(told) = ON_PRESENTED.get() {
                    told(index);
                }
                result.stats.thread_ms = t.elapsed().as_secs_f32() * 1000.0;
                result.stats.thread_idle_ms = idle.as_secs_f32() * 1000.0;
                Done::Frame(Box::new(result))
            }
            Job::Pick { x, y } => Done::Pick(backend.pick_world(x, y)),
        };
        worker.complete(done);
        // frame pacing (pacing.rs): the frame is handed back; the main
        // thread reads the next input once the GPU is through the frame
        // before it (while a queue drains, not past its bound)
        if let Some(frame) = presented {
            backend.finish_frames_before(frame, Instant::now() + crate::main_thread::GPU_WAIT);
        }
    }
    backend
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc;

    const TICK: Duration = Duration::from_millis(40);

    /// The start's own use of it (Ray Reconstruction asked for before there
    /// is a render thread) has the same stack, and gives its answer back.
    #[test]
    fn a_start_borrows_the_render_threads_stack() {
        const DEEP: usize = 3 << 20;
        let held = 7u8;
        let read = on_render_stack(|| {
            let mut frame = [0u8; DEEP];
            std::hint::black_box(&mut frame)[DEEP - 1] = held;
            std::hint::black_box(&frame)[DEEP - 1]
        });
        assert_eq!(read, Some(7));
    }

    /// #5946: DLSS's start (a 1 MB frame of NVIDIA's) under the renderer's
    /// own frames overflowed the default 2 MB. A 3 MB frame on the render
    /// thread aborts the test run if its stack shrinks back.
    #[test]
    fn render_thread_stack_holds_dlss_start_under_the_renderer() {
        const DEEP: usize = 3 << 20;
        fn deep() -> usize {
            let mut frame = [0u8; DEEP];
            std::hint::black_box(&mut frame);
            frame.len()
        }
        let thread = render_thread().spawn(deep).expect("spawn");
        assert_eq!(thread.join().expect("no overflow"), DEEP);
    }

    /// #5092: a render thread `Host`'s drop stopped waiting for drops its
    /// backend itself, and one that gave it back just as the wait ended is
    /// joined: exactly one side drops it, whichever order they come in.
    #[test]
    fn exactly_one_side_drops_the_backend_of_a_thread_left_behind() {
        // the wait ended first: the thread, back later, keeps it
        let leave = Leave::default();
        assert!(leave.host_leaves());
        assert!(!leave.thread_returns());
        // the thread gave it back first: Host joins it
        let leave = Leave::default();
        assert!(leave.thread_returns());
        assert!(!leave.host_leaves());
        // both at once, many times over: never both, never neither
        for _ in 0..200 {
            let leave = Leave::default();
            let other = leave.clone();
            let thread = std::thread::spawn(move || other.thread_returns());
            let host_left = leave.host_leaves();
            let thread_returned = thread.join().expect("thread");
            assert_ne!(host_left, thread_returned, "one side and only one drops the backend");
        }
    }

    /// #5440: a render thread that ended by a panic reads as such once
    /// `Host`'s drop joined it, so the renderer keeps a device Virtual
    /// Desktop's runtime made; one that just returned reads as neither.
    #[test]
    fn a_panicked_render_thread_is_seen_after_the_join() {
        let leave = Leave::default();
        assert!(leave.thread_returns());
        assert!(!leave.panicked() && !leave.left_behind());
        leave.host_saw_panic();
        assert!(leave.panicked());
        assert!(!leave.left_behind());
    }

    /// Wait for a state the other thread reaches, without assuming how long
    /// the scheduler takes to run it (CI runners and busy PCs can hold a
    /// thread back for tens of milliseconds).
    fn until<J, R>(owner: &Owner<J, R>, what: &str, reached: impl Fn(&State<J, R>) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !reached(&owner.0.state.lock()) {
            assert!(Instant::now() < deadline, "never reached: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn the_switch_only_turns_the_thread_off_explicitly() {
        assert!(thread_wanted(None));
        assert!(thread_wanted(Some("1")));
        assert!(thread_wanted(Some("")));
        assert!(!thread_wanted(Some("0")));
        assert!(!thread_wanted(Some(" off ")));
        assert!(!thread_wanted(Some("false")));
    }

    #[test]
    fn results_come_back_in_order_one_frame_late() {
        let (owner, worker) = handoff::<u32, u32>();
        let t = std::thread::spawn(move || {
            while let Some((job, _)) = worker.next() {
                worker.complete(job * 10);
            }
        });
        // the first hand-over has no previous result; each next one brings
        // the result of the job before it
        assert_eq!(owner.submit(1).map(|s| s.previous), Ok(None));
        assert_eq!(owner.submit(2).map(|s| s.previous), Ok(Some(10)));
        assert_eq!(owner.submit(3).map(|s| s.previous), Ok(Some(20)));
        // a synchronous job (capture, pick): its own result
        assert_eq!(owner.finish(), Ok(Some(30)));
        // already taken
        assert_eq!(owner.finish(), Ok(None));
        assert_eq!(owner.submit(4).map(|s| s.previous), Ok(None));
        drop(owner);
        t.join().expect("worker");
    }

    #[test]
    fn a_finished_result_can_be_taken_early_without_waiting() {
        let (owner, worker) = handoff::<u32, u32>();
        let (release, gate) = mpsc::channel::<()>();
        let (done, finished) = mpsc::channel::<()>();
        let t = std::thread::spawn(move || {
            while let Some((job, _)) = worker.next() {
                let _ = gate.recv();
                worker.complete(job * 10);
                let _ = done.send(());
            }
        });
        // nothing handed over: nothing to take
        assert_eq!(owner.take_ready(), Ok(None));
        owner.submit(1).expect("worker alive");
        until(&owner, "worker on frame 1", |s| s.busy);
        // the frame is still being drawn (held until released below): no
        // result, and no wait. A take_ready that waited would never return
        // here, so it runs on its own thread with a generous bound.
        let owner = Arc::new(owner);
        let (o, (sent, got)) = (owner.clone(), mpsc::channel());
        std::thread::spawn(move || {
            let _ = sent.send(o.take_ready());
        });
        let early = got.recv_timeout(Duration::from_secs(10)).expect("take_ready waited for the worker");
        assert_eq!(early, Ok(None));
        release.send(()).expect("worker on its job");
        finished.recv().expect("job done");
        // done: its result now, and not a second time with the next job
        assert_eq!(owner.take_ready(), Ok(Some(10)));
        assert_eq!(owner.take_ready(), Ok(None));
        assert_eq!(owner.submit(2).map(|s| s.previous), Ok(None));
        release.send(()).expect("worker on its job");
        assert_eq!(owner.finish(), Ok(Some(20)));
        drop(release);
        drop(owner);
        t.join().expect("worker");
    }

    #[test]
    fn the_owner_waits_while_the_worker_is_busy() {
        let (owner, worker) = handoff::<u32, u32>();
        let (release, gate) = mpsc::channel::<()>();
        let in_hand = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let (ih, mo) = (in_hand.clone(), most.clone());
        let t = std::thread::spawn(move || {
            while let Some((job, _)) = worker.next() {
                let n = ih.fetch_add(1, Ordering::SeqCst) + 1;
                mo.fetch_max(n, Ordering::SeqCst);
                // a slow frame: held until the test lets it go
                let _ = gate.recv();
                ih.fetch_sub(1, Ordering::SeqCst);
                worker.complete(job);
            }
        });
        // frame 1 is handed over at once: nothing was in the worker's hands
        let first = owner.submit(1).expect("worker alive");
        assert_eq!(first.waited, Duration::ZERO, "{first:?}");
        until(&owner, "worker on frame 1", |s| s.busy);
        // frame 2 must wait for frame 1: nothing is queued behind it
        let owner = Arc::new(owner);
        let handed = Arc::new(AtomicBool::new(false));
        let (o2, h2) = (owner.clone(), handed.clone());
        let second = std::thread::spawn(move || {
            let s = o2.submit(2).expect("worker alive");
            h2.store(true, Ordering::SeqCst);
            s
        });
        // from the moment frame 2 is known to wait, hold frame 1 one more
        // tick: the wait it measures cannot be shorter than that
        until(&*owner, "frame 2 waiting", |s| s.owner_waiting == 1);
        std::thread::sleep(TICK);
        assert!(!handed.load(Ordering::SeqCst), "frame 2 handed over while frame 1 is being drawn");
        release.send(()).expect("worker waiting");
        let s = second.join().expect("second submit");
        assert_eq!(s.previous, Some(1));
        assert!(s.waited >= TICK, "back-pressure not measured: {s:?}");
        release.send(()).expect("worker waiting");
        assert_eq!(owner.finish(), Ok(Some(2)));
        assert_eq!(most.load(Ordering::SeqCst), 1, "the worker held two jobs");
        drop(release);
        drop(owner);
        t.join().expect("worker");
    }

    #[test]
    fn the_worker_measures_its_wait_for_the_owner() {
        let (owner, worker) = handoff::<u32, Duration>();
        let t = std::thread::spawn(move || {
            while let Some((_, idle)) = worker.next() {
                worker.complete(idle);
            }
        });
        // the worker is known to wait for a job, then the owner takes one
        // more tick: the idle time it reports cannot be shorter than that
        until(&owner, "worker waiting for a job", |s| s.worker_waiting == 1);
        std::thread::sleep(TICK);
        owner.submit(1).expect("worker alive");
        let idle = owner.finish().expect("worker alive").expect("result");
        assert!(idle >= TICK, "{idle:?}");
        drop(owner);
        t.join().expect("worker");
    }

    #[test]
    fn the_demo_stall_names_a_frame_and_a_length_in_demo_only() {
        assert_eq!(demo_stall(true, Some("900")), Some((900, Duration::from_secs(30))));
        assert_eq!(demo_stall(true, Some("900:12")), Some((900, Duration::from_secs(12))));
        assert_eq!(demo_stall(false, Some("900")), None);
        assert_eq!(demo_stall(true, Some("soon")), None);
        assert_eq!(demo_stall(true, None), None);
    }

    #[test]
    fn a_stuck_worker_only_holds_the_owner_until_its_deadline() {
        let (owner, worker) = handoff::<u32, u32>();
        let (release, gate) = mpsc::channel::<()>();
        let t = std::thread::spawn(move || {
            while let Some((job, _)) = worker.next() {
                // a GPU that does not answer: held until released
                let _ = gate.recv();
                worker.complete(job);
            }
        });
        assert_eq!(owner.held_for(), None);
        assert_eq!(owner.wait_until_free(Instant::now()), Ok(true), "nothing handed over");
        owner.submit(1).expect("worker alive");
        until(&owner, "worker on the job", |s| s.busy);
        let start = Instant::now();
        assert_eq!(owner.wait_until_free(start + TICK), Ok(false));
        assert!(start.elapsed() >= TICK);
        assert_eq!(owner.finish_until(Instant::now() + TICK), Ok(None));
        assert!(owner.held_for().is_some_and(|d| d >= TICK * 2), "{:?}", owner.held_for());
        release.send(()).expect("worker on its job");
        assert_eq!(owner.finish_until(Instant::now() + Duration::from_secs(10)), Ok(Some(1)));
        assert_eq!(owner.held_for(), None);
        drop(release);
        drop(owner);
        t.join().expect("worker");
    }

    /// A job held in the worker's setup (NGX's start after a driver
    /// update) is held, but not held outside setup: the stall notice
    /// counts only the rest (the crash records the whole hold); the setup
    /// is named meanwhile.
    #[test]
    fn a_job_held_in_setup_is_not_held_outside_it() {
        let (owner, worker) = handoff::<u32, u32>();
        let (in_setup, setup_begun) = mpsc::channel();
        let (end_setup, setup_ends) = mpsc::channel::<()>();
        let (release, released) = mpsc::channel::<()>();
        let t = std::thread::spawn(move || {
            let _entered = crate::setup_work::enter(worker.setup());
            let (job, _) = worker.next().expect("job");
            {
                let _setup = crate::setup_work::begin("a test setup");
                in_setup.send(()).expect("owner");
                let _ = setup_ends.recv();
            }
            let _ = released.recv();
            worker.complete(job);
            // until the owner closes: a worker gone would hide the result
            assert!(worker.next().is_none());
        });
        owner.submit(1).expect("handed over");
        setup_begun.recv().expect("setup begun");
        // while the setup runs the hold grows, the hold outside it does not
        let before = owner.held_outside_setup().expect("held");
        std::thread::sleep(TICK * 2);
        assert!(owner.held_for().is_some_and(|d| d >= TICK * 2), "{:?}", owner.held_for());
        assert_eq!(owner.held_outside_setup(), Some(before), "the setup is left out");
        assert_eq!(owner.setup_running().map(|(what, _)| what), Some("a test setup"));
        end_setup.send(()).expect("worker in setup");
        until(&owner, "setup over", |_| owner.setup_running().is_none());
        // held on after the setup: that part counts
        std::thread::sleep(TICK * 2);
        assert!(
            owner.held_outside_setup().is_some_and(|d| d >= TICK * 2),
            "the hold after the setup counts: {:?}",
            owner.held_outside_setup()
        );
        release.send(()).expect("worker on its job");
        assert_eq!(owner.finish_until(Instant::now() + Duration::from_secs(10)), Ok(Some(1)));
        assert_eq!(owner.held_outside_setup(), None);
        drop(owner);
        t.join().expect("worker");
    }

    #[test]
    fn a_dead_worker_never_blocks_the_owner() {
        let (owner, worker) = handoff::<u32, u32>();
        let t = std::thread::spawn(move || {
            let (job, _) = worker.next().expect("job");
            // the frame fails for good (device lost, a bug): the thread
            // unwinds with the job in its hands
            if job == 1 {
                std::panic::resume_unwind(Box::new("render thread down"));
            }
            worker.complete(job);
        });
        owner.submit(1).expect("handed over");
        assert!(t.join().is_err());
        // waiting for the frame, or handing the next one over, ends at once
        assert_eq!(owner.finish(), Err(WorkerGone));
        assert_eq!(owner.submit(2).map(|s| s.previous), Err(WorkerGone));
    }

    #[test]
    fn a_worker_that_leaves_while_the_owner_waits_wakes_it() {
        let (owner, worker) = handoff::<u32, u32>();
        let t = std::thread::spawn(move || {
            let _job = worker.next();
            std::thread::sleep(TICK);
            // returns without completing: `worker` is dropped
        });
        owner.submit(1).expect("handed over");
        assert_eq!(owner.finish(), Err(WorkerGone));
        t.join().expect("worker");
    }

    #[test]
    fn closing_ends_the_worker_loop() {
        let (owner, worker) = handoff::<u32, u32>();
        let done = Arc::new(AtomicUsize::new(0));
        let d = done.clone();
        let t = std::thread::spawn(move || {
            while let Some((job, _)) = worker.next() {
                d.fetch_add(1, Ordering::SeqCst);
                worker.complete(job);
            }
        });
        owner.submit(1).expect("worker alive");
        assert_eq!(owner.finish(), Ok(Some(1)));
        // the window closes (during a login, a teleport: whenever): the
        // worker, idle or not, leaves
        drop(owner);
        t.join().expect("worker");
        assert_eq!(done.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn closing_while_a_job_is_in_hand_lets_it_finish() {
        let (owner, worker) = handoff::<u32, u32>();
        let (release, gate) = mpsc::channel::<()>();
        let finished = Arc::new(AtomicBool::new(false));
        let f = finished.clone();
        let t = std::thread::spawn(move || {
            while let Some((job, _)) = worker.next() {
                let _ = gate.recv();
                f.store(true, Ordering::SeqCst);
                worker.complete(job);
            }
        });
        owner.submit(1).expect("worker alive");
        // closing drops a job not taken yet: wait until it is in hand
        until(&owner, "worker on the job", |s| s.busy);
        owner.close();
        release.send(()).expect("worker on its job");
        t.join().expect("worker");
        assert!(finished.load(Ordering::SeqCst));
    }
}
