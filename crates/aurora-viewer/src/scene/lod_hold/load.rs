//! Admit optional mesh work only when there is time for it. Sampling the
//! whole machine also accounts for builds and other applications. Use a
//! background job for the counters (on Linux this reads /proc/stat).

use super::super::jobs::Jobs;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const SAMPLE: Duration = Duration::from_millis(125);
const STALE: Duration = Duration::from_secs(1);
const CPU_LIMIT: f32 = 70.0;
const RECOVER: Duration = Duration::from_millis(250);
const BACKSTOP: Duration = Duration::from_millis(500);

type Sample = (Instant, Option<(u64, u64)>);

#[derive(Default)]
pub(super) struct Load {
    last: Option<Sample>,
    demanded: Option<Instant>,
    pending: Option<Arc<OnceLock<Sample>>>,
    busy: Option<f32>,
    last_frame: Option<Instant>,
    frame_ms: f32,
    recover_until: Option<Instant>,
    next_overdue: Option<Instant>,
}

fn usage((idle, total): (u64, u64), (next_idle, next_total): (u64, u64)) -> Option<f32> {
    let time = next_total.checked_sub(total)?;
    let free = next_idle.checked_sub(idle)?;
    (time > 0 && free <= time).then(|| (time - free) as f32 * 100.0 / time as f32)
}

/// Stop admitting work at the limit. One available slot on a dual-core
/// with four logical processors, up to four on a larger worker pool.
fn slots(workers: usize, busy: f32) -> usize {
    if busy >= CPU_LIMIT || workers < 2 {
        return 0;
    }
    let unused = ((CPU_LIMIT - busy) * (workers + 2) as f32 / 100.).ceil() as usize;
    unused.min(workers / 2).min(super::LOCAL_BATCH)
}

/// Even the single overdue job must leave some time for the rest
/// of the system. The pool excludes two processors on this path.
fn spare_core(workers: usize, busy: f32) -> bool {
    (100. - busy) * (workers + 2) as f32 > 100.
}

/// New work is already queued ahead of the optional levels. A small pool
/// can be full at this instant on every single frame. If it had room
/// before submission, let one job follow, with a fresh CPU reading only.
fn batch(workers: usize, busy: Option<f32>, spare: usize, spare_before: bool, fallback: bool) -> usize {
    match busy {
        Some(percent) => slots(workers, percent).min(spare.max(usize::from(spare_before))),
        None => usize::from(fallback && spare > 0),
    }
}

impl Load {
    pub(super) fn last_percent(&self) -> Option<f32> {
        self.busy
    }

    fn record(&mut self, sample: Sample) {
        self.busy = self.last.replace(sample).and_then(|(at, old)| {
            let time = sample.0.saturating_duration_since(at);
            (time >= SAMPLE && time <= STALE).then_some(())?;
            usage(old?, sample.1?)
        });
    }

    /// Keep a sample ready between nearby requests. Never queue another
    /// read behind a delayed one or block the frame waiting for a worker.
    fn sample(&mut self, now: Instant, jobs: &Jobs) -> Option<f32> {
        if let Some(sample) = self.pending.as_ref().and_then(|p| p.get()).copied() {
            self.pending = None;
            self.record(sample);
        }
        let age = self.last.map(|(at, _)| now.saturating_duration_since(at));
        if self.pending.is_none() && age.is_none_or(|d| d >= SAMPLE) {
            let next = Arc::new(OnceLock::new());
            self.pending = Some(next.clone());
            jobs.run_skipped_at_quit(move || {
                let counters = crate::sys_probe::machine_times();
                let _ = next.set((Instant::now(), counters));
            });
        }
        self.busy.filter(|_| age.is_some_and(|d| d <= STALE))
    }

    /// A stable slow frame on a modest card is still a usable frame.
    /// Ignore a single long gap when learning the usual interval.
    fn steady(&mut self, now: Instant) -> bool {
        if let Some(prev) = self.last_frame.replace(now) {
            let ms = now.saturating_duration_since(prev).as_secs_f32() * 1000.;
            if self.frame_ms == 0. {
                self.frame_ms = ms;
            } else {
                if ms > (self.frame_ms * 1.5).max(25.) {
                    self.recover_until = Some(now + RECOVER);
                }
                self.frame_ms += (ms.min(2. * self.frame_ms) - self.frame_ms) * 0.125;
            }
        }
        self.recover_until.is_none_or(|end| now >= end)
    }

    pub(super) fn capacity(&mut self, now: Instant, jobs: &Jobs, demand: bool, calm: bool, spare_before: bool) -> (usize, bool) {
        let steady = self.steady(now);
        if demand {
            self.demanded = Some(now);
        } else if self.demanded.is_none_or(|at| now.saturating_duration_since(at) >= STALE) {
            return (0, false);
        }
        let spare = jobs.spare_workers().saturating_sub(1);
        let busy = self.sample(now, jobs);
        if !demand || !steady {
            return (0, false);
        }
        let fallback = calm && self.last.is_some_and(|(_, v)| v.is_none());
        let limit = batch(jobs.workers(), busy, spare, spare_before, fallback);
        let late = self.overdue(now, spare) && busy.is_none_or(|pct| spare_core(jobs.workers(), pct));
        (limit, late)
    }

    fn overdue(&self, now: Instant, spare: usize) -> bool {
        spare > 0 && self.next_overdue.is_none_or(|due| now >= due)
    }

    pub(super) fn started_overdue(&mut self, now: Instant) {
        self.next_overdue = Some(now + BACKSTOP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_deltas_of_complete_machine_readings_count() {
        assert_eq!(usage((800, 900), (880, 1000)), Some(20.));
        assert_eq!(usage((5, 6), (5, 8)), Some(100.));
        assert_eq!(usage((5, 6), (7, 8)), Some(0.));
        for next in [(5, 5), (5, 6), (4, 7), (15, 7)] {
            assert_eq!(usage((5, 6), next), None);
        }
        let mut load = Load::default();
        let now = Instant::now();
        load.record((now, Some((800, 900))));
        assert_eq!(load.busy, None);
        load.record((now + SAMPLE, Some((880, 1000))));
        assert_eq!(load.busy, Some(20.));
        load.record((now + STALE * 2, Some((890, 1100))));
        assert_eq!(load.busy, None);
        load.record((now + STALE * 2 + SAMPLE, None));
        assert_eq!(load.busy, None);
    }

    #[test]
    fn back_off_at_seventy_percent_and_reserve_at_least_half_the_pool() {
        assert_eq!(slots(1, 0.), 0);
        assert_eq!(slots(2, 0.), 1);
        assert_eq!(slots(2, 69.9), 1);
        assert_eq!(slots(2, 70.), 0);
        assert_eq!(slots(6, 50.), 2);
        assert_eq!(slots(16, 69.), 1);
        assert_eq!(slots(24, 0.), 4);
        assert_eq!(slots(24, 85.), 0);
        assert!(spare_core(2, 72.));
        assert!(!spare_core(2, 75.));
        assert!(spare_core(8, 85.));
        assert!(!spare_core(8, 90.));
        assert!(!spare_core(24, 100.));
    }

    #[test]
    fn short_jobs_each_frame_cannot_starve_a_cool_two_worker_pool() {
        // Both workers were free. A new texture just took one of them
        // and the usual reservation now leaves no spare slot.
        assert_eq!(batch(2, Some(38.), 0, true, false), 1);
        assert_eq!(batch(2, Some(38.), 0, false, false), 0);
        assert_eq!(batch(2, Some(70.), 0, true, false), 0);
        assert_eq!(batch(2, None, 0, true, true), 0);
        assert_eq!(batch(2, None, 1, false, true), 1);
        assert_eq!(batch(2, None, 1, false, false), 0);
        assert_eq!(batch(22, Some(20.), 0, true, true), 1);
        assert_eq!(batch(22, Some(20.), 3, true, true), 3);
    }

    #[test]
    fn long_waits_never_take_the_last_worker_or_start_a_burst() {
        let mut load = Load::default();
        let now = Instant::now();
        assert!(!load.overdue(now, 0));
        assert!(load.overdue(now, 1));
        load.started_overdue(now);
        assert!(!load.overdue(now, 8));
        assert!(!load.overdue(now + BACKSTOP / 2, 1));
        assert!(load.overdue(now + BACKSTOP, 1));
        assert!(!load.overdue(now + 2 * BACKSTOP, 0));
    }

    #[test]
    fn a_hitch_interrupts_a_stable_twenty_or_ten_fps_scene() {
        for step in [12, 50, 100] {
            let mut load = Load::default();
            let mut now = Instant::now();
            let tick = Duration::from_millis(step);
            for _ in 0..10 {
                assert!(load.steady(now));
                now += tick;
            }
            now += tick * 2;
            assert!(!load.steady(now));
            for i in 1..=30 {
                let elapsed = tick * i;
                assert_eq!(load.steady(now + elapsed), elapsed >= RECOVER);
            }
        }
    }
}
