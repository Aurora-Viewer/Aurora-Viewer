// Original copyright notices of the code this file ports or follows, from the
// Alchemy viewer's sources (https://github.com/AlchemyViewer/Alchemy, indra/):
//   llimagej2crs/alimagej2crs.cpp
//     Copyright (C) 2026, Rye
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// December 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! The threads every pnj2k decode and encode of the viewer spreads over:
//! one pool shared by them all, as the Alchemy viewer has it
//! (`alimagej2crs.cpp`, `sharedPool`, `poolForCall` and `PoolShare`).
//!
//! - **One pool** ([`pool`], Alchemy's `sharedPool`): as many threads as
//!   the viewer's job pool has (the machine's cores but two, which the
//!   frame keeps), made by the first decode or encode that may spread over
//!   it and never freed, asleep while no decode has work for them. Its
//!   threads start as the viewer says ([`set_thread_start`]): below normal
//!   priority, as the job pool's, so that decodes give way to the frame. Without it (`AURORA_J2K_THREADS=1`, or a pool that could not be
//!   made), every decode runs on its caller's thread alone, as Alchemy's
//!   `poolForCall` gives none while `LLImageJ2C::getCodecThreads` is off.
//! - **A share of it per decode** ([`Share`], Alchemy's `PoolShare` and
//!   `sPoolDecodes`): the pool's threads divided among the decodes on it
//!   as one starts, itself counted, and never fewer than two jobs at once,
//!   its caller's and one on the pool. A texture decoded alone takes every
//!   thread, and the more decodes run the fewer each takes, so that a
//!   small texture's jobs do not queue behind those of large ones. An
//!   encode takes its share the same way (Alchemy gives an upload's encode
//!   every thread, `threads = 0`; here it counts among the decodes).
//! - **The caller's thread works and waits apart from the pool.** A
//!   decode's jobs are claimed in turn by its caller and by the pool's
//!   threads that come ([`Run`]): the caller decodes on its own until
//!   threads come free, as in Alchemy, where a decode's first job runs on
//!   its caller's thread and the rest go to the pool. Different from
//!   Alchemy: the caller is a thread of the viewer's job pool (rayon,
//!   scene/jobs.rs), and a rayon thread that waits on another rayon pool
//!   runs its own pool's queued jobs meanwhile, nested on its stack (the
//!   stack overflow of #1689). So pnj2k's own rayon executor is not used:
//!   the caller waits on a condition variable for the pool's threads that
//!   took one of its jobs, and a pool thread that comes once the caller has
//!   finished leaves at once.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

/// The threads one decode may spread over at most, its caller's included
/// (`AURORA_J2K_THREADS`; 1 for none, every decode on its caller's thread).
const MAX_SHARE: usize = 16;

fn max_share() -> usize {
    static MAX: OnceLock<usize> = OnceLock::new();
    *MAX.get_or_init(|| {
        std::env::var("AURORA_J2K_THREADS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(MAX_SHARE)
    })
}

/// What each thread of the shared pool runs as it starts, set by the
/// viewer before its first decode (the job pool's `below_normal_priority`,
/// scene/jobs.rs).
static THREAD_START: OnceLock<fn()> = OnceLock::new();

/// Says what each thread of the shared pool runs as it starts: to call
/// before the first decode (the pool is made then). A second call is
/// ignored.
pub fn set_thread_start(start: fn()) {
    let _ = THREAD_START.set(start);
}

/// The shared pool (Alchemy's `sharedPool`): as many threads as the
/// viewer's job pool (the cores but two), made on first use and never freed
/// (a decode may still run on another thread as the process exits; the
/// system ends the pool's threads with it). `None` when it could not be
/// made: decodes then run on their callers' threads.
fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        rayon::ThreadPoolBuilder::new()
            .num_threads(cores.saturating_sub(2).max(2))
            .thread_name(|i| format!("aurora-j2k-{i}"))
            .start_handler(|_| {
                if let Some(start) = THREAD_START.get() {
                    start();
                }
            })
            .build()
            .inspect_err(|e| log::warn!(target: "aurora_assets::j2k", "JPEG 2000 thread pool: {e}; decoding on one thread each"))
            .ok()
    })
    .as_ref()
}

/// The decodes and encodes holding a share of the pool (Alchemy's
/// `sPoolDecodes`).
static SHARES: AtomicUsize = AtomicUsize::new(0);

/// The threads a share gives: the pool's divided among the `holders`
/// (this one counted), at least two, and at most `max`.
fn share_of(pool_threads: usize, holders: usize, max: usize) -> usize {
    (pool_threads / holders.max(1)).max(2).min(max)
}

/// One decode's or encode's share of the shared pool, held while it runs
/// (Alchemy's `PoolShare`), and the [`pnj2k::decode::Executor`] it hands
/// pnj2k.
pub(super) struct Share {
    pool: &'static rayon::ThreadPool,
    threads: usize,
}

impl Share {
    /// A share for a decode or an encode starting now; `None` where every
    /// decode runs on its caller's thread (no pool, or
    /// `AURORA_J2K_THREADS` under 2).
    pub(super) fn take() -> Option<Share> {
        let max = max_share();
        if max < 2 {
            return None;
        }
        let pool = pool()?;
        let holders = SHARES.fetch_add(1, Ordering::Relaxed) + 1;
        Some(Share {
            pool,
            threads: share_of(pool.current_num_threads(), holders, max),
        })
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        SHARES.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A job of pnj2k's, its lifetime erased: see [`Share::run`].
#[derive(Clone, Copy)]
struct JobPtr(*const (dyn Fn(usize) + Sync + 'static));

/// One call of [`Share::run`]: its jobs, claimed in turn by the caller and
/// by the pool's threads that come.
struct Run {
    job: JobPtr,
    count: usize,
    next: AtomicUsize,
    state: Mutex<RunState>,
    finished: Condvar,
}

#[derive(Default)]
struct RunState {
    /// The caller has run out of jobs: a pool thread that comes now leaves
    /// without touching `job`.
    closed: bool,
    /// Pool threads inside `job`.
    working: usize,
    /// The first panic of a pool thread, resumed on the caller's.
    panic: Option<Box<dyn Any + Send>>,
}

// SAFETY: `job` points to a `Sync` closure (`dyn Fn + Sync`), so calling it
// from several threads at once is sound; it is only dereferenced while the
// caller of `Share::run` waits for it (see there), and the rest of `Run` is
// atomics and a mutex.
unsafe impl Send for Run {}
// SAFETY: as above.
unsafe impl Sync for Run {}

impl Run {
    fn lock(&self) -> MutexGuard<'_, RunState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Claims and runs the jobs nobody has taken.
    fn work(&self) {
        loop {
            let i = self.next.fetch_add(1, Ordering::Relaxed);
            if i >= self.count {
                break;
            }
            // SAFETY: `work` runs on the caller's thread inside `Share::run`,
            // or on a pool thread counted in `working` before `closed` was
            // set; `Share::run` does not return (nor unwind past its
            // `Close` guard) while either is the case, so the closure behind
            // `job` is alive.
            unsafe { (*self.job.0)(i) };
        }
    }

    /// A pool thread's part: the jobs left, unless the caller has finished.
    fn help(&self) {
        {
            let mut s = self.lock();
            if s.closed {
                return;
            }
            s.working += 1;
        }
        let result = catch_unwind(AssertUnwindSafe(|| self.work()));
        let mut s = self.lock();
        s.working -= 1;
        if let Err(panic) = result {
            s.panic.get_or_insert(panic);
        }
        drop(s);
        self.finished.notify_all();
    }

    /// No pool thread takes a job from now on; waits for those working.
    fn close(&self) {
        let mut s = self.lock();
        s.closed = true;
        while s.working > 0 {
            s = self.finished.wait(s).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// Closes a [`Run`] when [`Share::run`] leaves, by returning or by a panic
/// of one of its jobs on the caller's thread.
struct Close<'a>(&'a Run);

impl Drop for Close<'_> {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl pnj2k::decode::Executor for Share {
    fn threads(&self) -> usize {
        self.threads
    }

    /// The jobs on the caller's thread and on as many of the pool's as the
    /// share gives, less one (the caller's), queued on the pool. Whichever
    /// thread comes first takes the next job; a job may run alone, as pnj2k
    /// allows (`Executor::run`: a worker run before the transform decodes
    /// what it can and returns).
    fn run(&self, count: usize, job: &(dyn Fn(usize) + Sync)) {
        if count <= 1 {
            (0..count).for_each(job);
            return;
        }
        let job: *const (dyn Fn(usize) + Sync + '_) = job;
        // SAFETY: only the lifetime of the pointer changes. The pool's
        // threads hold the `Run` past this call (a queued task that comes
        // late), but dereference `job` only once counted in `working`
        // before `closed`, and this function closes the run and waits for
        // every such thread before it returns or unwinds (`Close`).
        let job = unsafe { std::mem::transmute::<*const (dyn Fn(usize) + Sync + '_), *const (dyn Fn(usize) + Sync + 'static)>(job) };
        let run = Arc::new(Run {
            job: JobPtr(job),
            count,
            next: AtomicUsize::new(0),
            state: Mutex::new(RunState::default()),
            finished: Condvar::new(),
        });
        // (closed on every way out from here, a panic included)
        let close = Close(&run);
        for _ in 1..count.min(self.threads) {
            let run = Arc::clone(&run);
            self.pool.spawn(move || run.help());
        }
        run.work();
        drop(close);
        if let Some(panic) = run.lock().panic.take() {
            resume_unwind(panic);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pnj2k::decode::Executor;

    #[test]
    fn a_share_divides_the_pool_among_its_holders() {
        assert_eq!(share_of(16, 1, 16), 16);
        assert_eq!(share_of(16, 4, 16), 4);
        assert_eq!(share_of(16, 16, 16), 2);
        assert_eq!(share_of(16, 40, 16), 2);
        assert_eq!(share_of(32, 1, 16), 16);
        assert_eq!(share_of(8, 1, 4), 4);
    }

    #[test]
    fn every_job_runs_once() {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build().expect("pool");
        let pool: &'static rayon::ThreadPool = Box::leak(Box::new(pool));
        let share = Share { pool, threads: 4 };
        SHARES.fetch_add(1, Ordering::Relaxed);
        for count in [0, 1, 2, 7, 64] {
            let seen: Vec<AtomicUsize> = (0..count).map(|_| AtomicUsize::new(0)).collect();
            share.run(count, &|i| {
                seen[i].fetch_add(1, Ordering::Relaxed);
            });
            assert!(seen.iter().all(|s| s.load(Ordering::Relaxed) == 1), "{count} jobs");
        }
    }

    /// A job's panic on a pool thread reaches the caller, after the run has
    /// closed: no thread is still inside the jobs.
    #[test]
    fn a_job_s_panic_reaches_the_caller() {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().expect("pool");
        let pool: &'static rayon::ThreadPool = Box::leak(Box::new(pool));
        let share = Share { pool, threads: 2 };
        SHARES.fetch_add(1, Ordering::Relaxed);
        let result = catch_unwind(AssertUnwindSafe(|| {
            share.run(32, &|i| {
                if i == 31 {
                    panic!("job 31");
                }
            })
        }));
        assert!(result.is_err());
    }

    /// The caller waits on its own: a pool whose threads are all busy
    /// leaves every job to the caller, which still finishes.
    #[test]
    fn a_busy_pool_leaves_the_jobs_to_the_caller() {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().expect("pool");
        let pool: &'static rayon::ThreadPool = Box::leak(Box::new(pool));
        let (hold, release) = std::sync::mpsc::channel::<()>();
        pool.spawn(move || {
            let _ = release.recv();
        });
        let share = Share { pool, threads: 2 };
        SHARES.fetch_add(1, Ordering::Relaxed);
        let done = AtomicUsize::new(0);
        share.run(8, &|_| {
            done.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(done.load(Ordering::Relaxed), 8);
        drop(hold);
    }
}
