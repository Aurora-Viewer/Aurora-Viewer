//! Bottom levels that a submitted ray query can still visit.
//!
//! In wgpu-core 30 a submission keeps the top level, but rebuilding it
//! replaces its dependencies (command/ray_tracing.rs). A frame that only
//! traced it can still be reading the previous list. Fence only the bottom
//! levels leaving our caches, never copy a whole scene per submission.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The last scene may stand for many frames if its replacement was refused.
/// Keep its possible members apart so it cannot pin every newer level made
/// while memory is tight. A posed level leaves with its pose, independently.
pub(crate) struct Removed<T> {
    scene: Vec<T>,
    pub(crate) out: Vec<T>,
}

impl<T> Default for Removed<T> {
    fn default() -> Self {
        Self {
            scene: Vec::new(),
            out: Vec::new(),
        }
    }
}

impl<T> Removed<T> {
    pub(crate) fn object(&mut self, level: T, made: u64, built_at: u64) {
        if made <= built_at {
            self.scene.push(level);
        } else {
            self.out.push(level);
        }
    }

    /// The old scene has gone, or the current one already excludes
    /// everything swept from the caches (no pending change of set).
    pub(crate) fn scene_replaced(&mut self) {
        if self.out.is_empty() {
            std::mem::swap(&mut self.out, &mut self.scene);
        } else {
            self.out.append(&mut self.scene);
        }
    }
}

/// One callback per nonempty batch. A callback can run inside a submit or
/// poll, on another thread. It only signals. Destruction stays on the render
/// thread and shares one time budget across tracers, even after RT is off.
pub(crate) struct Retired<T> {
    batches: VecDeque<(Arc<AtomicBool>, Vec<T>)>,
    held: usize,
    peak: usize,
}

impl<T> Default for Retired<T> {
    fn default() -> Self {
        Self {
            batches: VecDeque::new(),
            held: 0,
            peak: 0,
        }
    }
}

// A region can leave thousands of levels at once (1–4 µs each).
const RELEASE_TIME: Duration = Duration::from_micros(250);

impl<T> Retired<T> {
    fn enqueue(&mut self, levels: Vec<T>) -> Option<Arc<AtomicBool>> {
        if levels.is_empty() {
            return None;
        }
        let done = Arc::new(AtomicBool::new(false));
        self.held += levels.len();
        self.peak = self.peak.max(self.held);
        self.batches.push_back((done.clone(), levels));
        Some(done)
    }

    fn release(&mut self, mut time_left: impl FnMut() -> bool) {
        while let Some((done, levels)) = self.batches.front_mut() {
            if !done.load(Ordering::Acquire) {
                break;
            }
            // Even one expensive destruction must make progress.
            while let Some(level) = levels.pop() {
                drop(level);
                self.held -= 1;
                if !levels.is_empty() && !time_left() {
                    return;
                }
            }
            self.batches.pop_front();
            if !time_left() {
                break;
            }
        }
        if self.held == 0 {
            if crate::renderer::profile() && self.peak >= 16 {
                log::info!("rt levels: drained, peak {} bottom levels awaiting release", self.peak);
            }
            self.peak = 0;
        }
    }

    /// All that the GPU is through with, at once and whatever time it takes:
    /// a full video memory needs their room for the targets asked for next,
    /// not over the frames to come (`Backend::let_targets_go`, #7166). After
    /// a wait for the GPU, which is what tells it is through.
    pub(crate) fn collect_all(&mut self) {
        if self.held != 0 {
            self.release(|| true);
        }
    }
}

impl Retired<wgpu::Blas> {
    /// Register after submission. If wgpu rejected the frame the queue
    /// still covers all earlier uses. Frame numbers, pacing and the number
    /// of skipped frames play no part in the decision.
    pub(crate) fn submit(&mut self, queue: &wgpu::Queue, levels: Vec<wgpu::Blas>) {
        if let Some(done) = self.enqueue(levels) {
            queue.on_submitted_work_done(move || done.store(true, Ordering::Release));
        }
    }

    #[cfg(test)]
    pub(crate) fn pending(&self) -> usize {
        self.held
    }

    pub(crate) fn collect(&mut self) {
        if self.held == 0 {
            return;
        }
        let start = Instant::now();
        self.release(|| start.elapsed() < RELEASE_TIME);
    }

    /// Only at final teardown when no more frames can collect. Never put a
    /// queue, timer or the renderer itself in its own completion callback.
    pub(crate) fn finish(&mut self, queue: &wgpu::Queue) {
        if self.held != 0 {
            let last = std::mem::take(self);
            queue.on_submitted_work_done(move || drop(last));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_scene_keeps_only_possible_members_until_replaced() {
        let mut staging = Removed::default();
        let mut queue = Retired::default();
        let old = Arc::new(1);
        staging.object(old.clone(), 3, 4);
        staging.object(Arc::new(2), 4, 4);
        // Repeated failures to grow the scene. Newer objects and
        // removed poses still leave as soon as their own work finishes.
        for frame in 5..100 {
            staging.object(Arc::new(frame), frame, 4);
            staging.out.push(Arc::new(0));
            let done = queue.enqueue(std::mem::take(&mut staging.out)).unwrap();
            assert_eq!(queue.held, 2);
            done.store(true, Ordering::Release);
            queue.release(|| true);
            assert_eq!(queue.held, 0);
            assert_eq!(Arc::strong_count(&old), 2);
        }
        staging.scene_replaced();
        let done = queue.enqueue(staging.out).unwrap();
        for _ in 0..1000 {
            queue.release(|| true);
        }
        assert_eq!(Arc::strong_count(&old), 2);
        done.store(true, Ordering::Release);
        queue.release(|| true);
        assert_eq!(Arc::strong_count(&old), 1);
        assert_eq!(queue.held, 0);
    }

    #[test]
    fn a_new_renderer_collects_the_old_tracers_work_even_on_raster_frames() {
        let mut queue = Retired::default();
        let first = queue.enqueue(vec![1, 2]).unwrap();
        let second = queue.enqueue(vec![3]).unwrap();
        let mut fresh = std::mem::take(&mut queue);
        assert_eq!(queue.held, 0);
        second.store(true, Ordering::Release);
        fresh.release(|| true);
        assert_eq!(fresh.held, 3);
        first.store(true, Ordering::Release);
        for remaining in (0..3).rev() {
            fresh.release(|| false);
            assert_eq!(fresh.held, remaining);
        }
        assert!(fresh.batches.is_empty());
        assert!(fresh.enqueue(Vec::new()).is_none());
    }

    #[test]
    fn a_burst_drains_over_frames_without_releasing_the_next_batch_early() {
        let mut retired = Retired::default();
        let first = retired.enqueue(vec![0; 1000]).unwrap();
        let last = retired.enqueue(vec![1; 5]).unwrap();
        first.store(true, Ordering::Release);
        for frame in 1..=10 {
            let mut budget = 100;
            retired.release(|| {
                budget -= 1;
                budget > 0
            });
            assert_eq!(retired.held, 1005 - frame * 100);
        }
        retired.release(|| true);
        assert_eq!(retired.held, 5);
        last.store(true, Ordering::Release);
        retired.release(|| true);
        assert_eq!(retired.held, 0);
    }

    /// A full card gets back at once what thousands of frames' budgets would
    /// give it, and never what the GPU may still read.
    #[test]
    fn a_full_card_gets_all_the_gpu_is_through_with_at_once() {
        let mut retired = Retired::default();
        let level = Arc::new(());
        let first = retired.enqueue(vec![level.clone(); 5000]).unwrap();
        let second = retired.enqueue(vec![level.clone(); 5000]).unwrap();
        let last = retired.enqueue(vec![level.clone()]).unwrap();
        retired.collect_all();
        assert_eq!(Arc::strong_count(&level), 10_002);
        first.store(true, Ordering::Release);
        second.store(true, Ordering::Release);
        retired.collect_all();
        assert_eq!((retired.held, Arc::strong_count(&level)), (1, 2));
        last.store(true, Ordering::Release);
        retired.collect_all();
        assert_eq!((retired.held, retired.peak, Arc::strong_count(&level)), (0, 0, 1));
    }
}
