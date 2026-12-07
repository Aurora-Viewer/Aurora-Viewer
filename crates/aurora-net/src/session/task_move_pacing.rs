// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/llinventorybridge.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Pace original folder-copy MoveTaskInventory requests (#5250), without
//! changing reliable retransmission. Deliberately differs from Firestorm's
//! unrestricted move_task_inventory_callback (indra/newview/llinventorybridge.cpp):
//! on Agni the simulator rejected requests under sustained load, while the
//! experiment delivered a 5,506-item box without losses at actual spacings
//! of 5.6–6.4 ms. Use a 4 ms minimum and measure actual dispatch spacing across platforms.

use crate::build::{TaskMoveInterruption, TaskMoveProgress};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) const SPACING: Duration = Duration::from_millis(4);

/// Bind the whole transfer to its original circuit, even between batches.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Circuit {
    pub(super) addr: SocketAddr,
    pub(super) started: Instant,
    pub(super) main: Option<SocketAddr>,
}

pub(super) struct Transfer {
    pub(super) progress: Arc<TaskMoveProgress>,
    pub(super) circuit: Circuit,
}

impl Transfer {
    pub(super) fn valid(&self, current: Option<Circuit>, ending: bool) -> bool {
        if ending {
            self.progress.interrupt(TaskMoveInterruption::SessionEnded);
        } else if current != Some(self.circuit) {
            self.progress.interrupt(TaskMoveInterruption::CircuitChanged);
        }
        !self.progress.cancelled()
    }

    pub(super) fn dispatch(&self, current: Option<Circuit>, ending: bool, send: impl FnOnce()) -> bool {
        self.valid(current, ending) && self.progress.dispatch(send)
    }
}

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

    // The session may be delayed between the wake and the actual send.
    pub(super) fn sent_at(&mut self, now: Instant) {
        self.next = now + self.spacing;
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

    #[test]
    fn task_move_pacing_spaces_from_a_delayed_actual_send() {
        let now = Instant::now();
        let mut pacer = Pacer::new(SPACING, now);
        pacer.push(1);
        pacer.push(2);
        assert_eq!(pacer.pop_due(now), Some(1));
        let sent = now + SPACING * 2;
        pacer.sent_at(sent);
        assert_eq!(pacer.pop_due(sent), None);
        assert_eq!(pacer.deadline(), sent + SPACING);
        assert_eq!(pacer.pop_due(sent + SPACING), Some(2));
    }

    #[test]
    fn task_move_pacing_session_stops_on_circuit_change_region_change_or_logout() {
        let now = Instant::now();
        let addr = "127.0.0.1:9000".parse().unwrap();
        let circuit = Circuit {
            addr,
            started: now,
            main: Some(addr),
        };
        for (current, ending, expected) in [
            (
                Some(Circuit {
                    started: now + SPACING,
                    ..circuit
                }),
                false,
                TaskMoveInterruption::CircuitChanged,
            ),
            (Some(Circuit { main: None, ..circuit }), false, TaskMoveInterruption::CircuitChanged),
            (None, false, TaskMoveInterruption::CircuitChanged),
            (Some(circuit), true, TaskMoveInterruption::SessionEnded),
        ] {
            let progress = Arc::new(TaskMoveProgress::default());
            let transfer = Transfer {
                progress: progress.clone(),
                circuit,
            };
            assert!(transfer.dispatch(Some(circuit), false, || {}));
            // The same validity check runs even when no request is queued.
            assert!(!transfer.valid(current, ending));
            assert_eq!(progress.interruption(), Some(expected));
            assert!(!transfer.dispatch(Some(circuit), false, || panic!("interrupted request sent")));
            assert_eq!(progress.dispatched(), 1);
        }
    }

    #[test]
    fn task_move_pacing_session_refuses_already_cancelled_ticket() {
        let addr = "127.0.0.1:9000".parse().unwrap();
        let circuit = Circuit {
            addr,
            started: Instant::now(),
            main: Some(addr),
        };
        let progress = Arc::new(TaskMoveProgress::default());
        let transfer = Transfer {
            progress: progress.clone(),
            circuit,
        };
        progress.interrupt(TaskMoveInterruption::Restricted);
        assert!(!transfer.dispatch(Some(circuit), false, || panic!("cancelled request sent")));
        assert!(!transfer.valid(None, true));
        assert_eq!(progress.dispatched(), 0);
        assert_eq!(progress.interruption(), Some(TaskMoveInterruption::Restricted));
    }
}
