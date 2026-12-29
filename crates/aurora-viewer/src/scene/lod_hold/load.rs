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
/// However busy the machine or uneven the frames, a level that waited long
/// enough still starts this often while a worker is free.
const FLOOR: Duration = Duration::from_secs(2);
/// And this often when none ever is: textures can fill the pool again at
/// every frame. The job takes its turn behind them.
const QUEUED: Duration = Duration::from_secs(10);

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
    overdue_at: Option<Instant>,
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

/// Whether a single overdue job leaves some time for the rest of the
/// system: it then starts every `BACKSTOP`, and seldom otherwise. The pool
/// excludes two processors on this path.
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
    /// One regular worker can use a long frame for consecutive reductions.
    /// Wait for a CPU sample. At higher load reserve at most one follow-up.
    pub(super) fn follow_up_budget(&self) -> Option<(usize, Duration)> {
        let busy = self.last_percent()?;
        if self.frame_ms < 32. || busy > 60. {
            return None;
        }
        let limit = if self.frame_ms >= 64. && busy <= 45. { 3 } else { 2 };
        // Leave the last 30% of the usual interval for the next frame.
        let budget = Duration::from_secs_f32(self.frame_ms.min(120.) * 0.0007);
        Some((limit, budget))
    }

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

    fn tracking(&self, now: Instant) -> bool {
        self.demanded.is_some_and(|at| now.saturating_duration_since(at) < STALE)
    }

    fn sample(&mut self, now: Instant) -> Option<f32> {
        if let Some(sample) = self.pending.as_ref().and_then(|p| p.get()).copied() {
            self.pending = None;
            self.record(sample);
        }
        self.busy
            .filter(|_| self.last.is_some_and(|(at, _)| now.saturating_duration_since(at) <= STALE))
    }

    /// Keep a sample ready between nearby requests. Never queue another
    /// read behind a delayed one or block the frame waiting for a worker.
    pub(super) fn request_sample(&mut self, now: Instant, jobs: &Jobs) {
        if !self.tracking(now) {
            return;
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
        } else if !self.tracking(now) {
            return (0, false);
        }
        let (workers, free) = (jobs.workers(), jobs.spare_workers());
        let busy = self.sample(now);
        if !demand {
            return (0, false);
        }
        let limit = if steady {
            let fallback = calm && self.last.is_some_and(|(_, v)| v.is_none());
            batch(workers, busy, free.saturating_sub(1), spare_before, fallback)
        } else {
            0
        };
        let room = steady && free > 1 && busy.is_none_or(|pct| spare_core(workers, pct));
        (limit, self.overdue(now, room, free > 0 || spare_before))
    }

    /// Whether a single level that waited long enough may start: soon after
    /// the last one while the machine has room for it, slowly otherwise, and
    /// slower still without a `free` worker. A computer that stays busy, or a
    /// frame rate that never settles, makes these levels late but never keeps
    /// them away.
    fn overdue(&self, now: Instant, room: bool, free: bool) -> bool {
        let every = match (room, free) {
            (true, _) => BACKSTOP,
            (false, true) => FLOOR,
            (false, false) => QUEUED,
        };
        self.overdue_at.is_none_or(|at| now.saturating_duration_since(at) >= every)
    }

    pub(super) fn started_overdue(&mut self, now: Instant) {
        self.overdue_at = Some(now);
    }

    /// For the tests that step their own clock: no reading of the processor
    /// is taken, none ever comes.
    #[cfg(test)]
    pub(super) fn without_readings() -> Self {
        Load {
            pending: Some(Arc::default()),
            ..Load::default()
        }
    }

    /// The same on a system that gives no reading: there is one place once
    /// the scene is calm.
    #[cfg(test)]
    pub(super) fn with_one_place() -> Self {
        Load {
            last: Some((Instant::now(), None)),
            ..Load::without_readings()
        }
    }

    #[cfg(test)]
    pub(super) fn with_spare_cpu(start: Instant) -> Self {
        let mut load = Load::without_readings();
        load.record((start, Some((800, 900))));
        load.record((start + SAMPLE, Some((880, 1000))));
        load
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
    fn follow_up_requires_a_cpu_sample_and_a_long_frame() {
        let mut load = Load {
            frame_ms: 100.,
            ..Load::default()
        };
        assert_eq!(load.follow_up_budget(), None);
        for (frame_ms, busy, expected) in [
            (100., 60.01, None),
            (31.99, 10., None),
            (32., 60., Some((2, 22.4))),
            (100., 60., Some((2, 70.))),
            (63.99, 20., Some((2, 44.793))),
            (64., 45.01, Some((2, 44.8))),
            (64., 45., Some((3, 44.8))),
            (1000., 10., Some((3, 84.))),
        ] {
            load.frame_ms = frame_ms;
            load.busy = Some(busy);
            let budget = load.follow_up_budget();
            assert_eq!(budget.map(|(limit, _)| limit), expected.map(|(limit, _)| limit));
            if let Some((_, ms)) = expected {
                let (_, duration) = budget.unwrap();
                assert!((duration.as_secs_f32() * 1000. - ms).abs() < 0.001);
            }
        }
    }

    #[test]
    fn a_due_cpu_probe_leaves_both_workers_free_for_the_admission_check() {
        let (jobs, _) = Jobs::with_parallelism(4);
        let mut load = Load::default();
        let start = Instant::now();
        let now = start + SAMPLE * 2;
        load.request_sample(start, &jobs);
        assert!(load.pending.is_none());
        load.record((start, Some((800, 900))));
        load.record((start + SAMPLE, Some((880, 1000))));
        assert_eq!(load.capacity(now, &jobs, true, false, false).0, 1);
        assert_eq!(jobs.spare_workers(), 2);
        assert!(load.pending.is_none());

        load.request_sample(now, &jobs);
        let first = load.pending.clone().unwrap();
        load.request_sample(now + SAMPLE, &jobs);
        assert!(Arc::ptr_eq(load.pending.as_ref().unwrap(), &first));
    }

    #[test]
    fn only_a_recent_pair_of_readings_can_admit_more_work() {
        let mut load = Load::default();
        let start = Instant::now();
        load.record((start, Some((800, 900))));
        let ready = start + SAMPLE;
        load.record((ready, Some((880, 1000))));
        assert_eq!(load.sample(ready + STALE), Some(20.));
        let late = ready + STALE + Duration::from_nanos(1);
        assert_eq!(load.sample(late), None);
        load.record((late, Some((900, 1100))));
        assert_eq!(load.sample(late), None);
        load.record((late + SAMPLE, Some((950, 1200))));
        assert_eq!(load.sample(late + SAMPLE), Some(50.));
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
    fn long_waits_start_one_at_a_time_as_often_as_the_machine_allows() {
        let mut load = Load::default();
        let now = Instant::now();
        for (room, free) in [(true, true), (false, true), (false, false)] {
            assert!(load.overdue(now, room, free));
        }
        load.started_overdue(now);
        for (room, free, every) in [(true, true, BACKSTOP), (false, true, FLOOR), (false, false, QUEUED)] {
            assert!(!load.overdue(now, room, free));
            assert!(!load.overdue(now + every - Duration::from_millis(1), room, free));
            assert!(load.overdue(now + every, room, free));
        }
    }

    /// One minute on two workers of a frame missed every 200 ms, of a
    /// computer whose other programs leave 10 % of it, or of a pool that
    /// other jobs keep full: normal admission is closed all along, and a
    /// level that waited long enough starts every two seconds, every ten
    /// without a worker.
    #[test]
    fn a_busy_computer_slows_long_waits_without_ending_them() {
        for (missed, percent, taken, expected) in [(true, 20., 0, 28..=32), (false, 90., 0, 28..=32), (false, 20., 2, 6..=7)] {
            let (jobs, _rx) = Jobs::with_parallelism(4);
            let (release, wait) = crossbeam_channel::bounded::<()>(0);
            for _ in 0..taken {
                let wait = wait.clone();
                jobs.run_skipped_at_quit(move || {
                    let _ = wait.recv();
                });
            }
            assert_eq!((jobs.workers(), jobs.spare_workers()), (2, 2 - taken));
            let mut load = Load::without_readings();
            let first = Instant::now();
            let (mut now, mut frame, mut started) = (first, 0, 0);
            while now < first + Duration::from_secs(60) {
                frame += 1;
                now += Duration::from_millis(if missed && frame % 10 == 0 { 50 } else { 17 });
                load.last = Some((now, Some((0, 0))));
                load.busy = Some(percent);
                let (limit, overdue) = load.capacity(now, &jobs, true, false, false);
                assert!(frame < 11 || limit == 0, "frame {frame}");
                if overdue {
                    load.started_overdue(now);
                    started += 1;
                }
            }
            drop(release);
            assert!(
                expected.contains(&started),
                "{started} started, frames missed: {missed}, jobs: {taken}"
            );
        }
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
