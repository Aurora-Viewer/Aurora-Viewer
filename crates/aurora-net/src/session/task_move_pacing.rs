//! Pace original folder-copy MoveTaskInventory requests (#5250), without
//! changing reliable retransmission. Deliberately differs from Firestorm's
//! unrestricted move_task_inventory_callback (indra/newview/llinventorybridge.cpp):
//! on Agni the simulator rejected requests under sustained load, while the
//! 4 ms experiment delivered a 5,506-item box without losses.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub(super) const SPACING: Duration = Duration::from_millis(4);

pub(super) struct Pacer<T> {
    queue: VecDeque<T>,
    spacing: Duration,
    next: Instant,
}

impl<T> Pacer<T> {
    pub(super) fn new(spacing: Duration, now: Instant) -> Self {
        Self {
            queue: VecDeque::new(),
            spacing,
            next: now,
        }
    }

    pub(super) fn push(&mut self, request: T) {
        self.queue.push_back(request);
    }

    pub(super) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub(super) fn deadline(&self) -> Instant {
        self.next
    }

    pub(super) fn pop_due(&mut self, now: Instant) -> Option<T> {
        if now < self.next {
            return None;
        }
        let request = self.queue.pop_front()?;
        // No catch-up burst after a delayed wake: space from the actual dispatch.
        self.next = now + self.spacing;
        Some(request)
    }

    pub(super) fn drain(&mut self) -> impl Iterator<Item = T> + '_ {
        self.queue.drain(..)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_move_pacing_preserves_order_and_minimum_spacing() {
        let now = Instant::now();
        let spacing = SPACING;
        let mut pacer = Pacer::new(spacing, now);
        for item in 0..5506 {
            pacer.push(item);
        }
        for item in 0..5506 {
            let due = now + spacing * item;
            assert_eq!(pacer.deadline(), due);
            assert_eq!(pacer.pop_due(due - Duration::from_micros(1)), None);
            assert_eq!(pacer.pop_due(due), Some(item));
            assert_eq!(pacer.pop_due(due), None);
        }
        assert!(pacer.is_empty());
    }

    #[test]
    fn task_move_pacing_progress_only_counts_dispatched_requests_and_cancellation_stops_the_rest() {
        let progress = crate::build::TaskMoveProgress::default();
        let now = Instant::now();
        let mut pacer = Pacer::new(SPACING, now);
        for item in 0..3 {
            pacer.push(item);
        }
        assert_eq!(progress.dispatched(), 0);
        assert_eq!(pacer.pop_due(now), Some(0));
        assert!(progress.dispatch(|| {}));
        assert_eq!(progress.dispatched(), 1);
        progress.cancel();
        assert!(progress.cancelled());
        assert_eq!(pacer.pop_due(now + SPACING), Some(1));
        assert!(!progress.dispatch(|| panic!("cancelled request must not be sent")));
        assert_eq!(progress.dispatched(), 1);
        assert_eq!(pacer.drain().collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn task_move_pacing_does_not_catch_up_after_a_delayed_wake() {
        let now = Instant::now();
        let spacing = SPACING;
        let mut pacer = Pacer::new(spacing, now);
        pacer.push(1);
        pacer.push(2);
        let late = now + Duration::from_secs(1);
        assert_eq!(pacer.pop_due(late), Some(1));
        assert_eq!(pacer.pop_due(late), None);
        assert_eq!(pacer.deadline(), late + spacing);
        assert_eq!(pacer.pop_due(late + spacing), Some(2));
        pacer.push(3);
        assert_eq!(pacer.drain().collect::<Vec<_>>(), [3]);
        assert!(pacer.is_empty());
        assert_eq!(pacer.pop_due(late + spacing * 2), None);
    }
}
