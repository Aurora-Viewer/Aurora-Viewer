// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llinventorybridge.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llviewerobject.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Pace original folder-copy MoveTaskInventory requests (#5250), without
//! changing reliable retransmission. Deliberately differs from the Second Life viewer's
//! unrestricted move_task_inventory_callback (indra/newview/llinventorybridge.cpp):
//! on Agni the simulator rejected requests under sustained load, while the
//! experiment delivered a 5,506-item box without losses at actual spacings
//! of 5.6–6.4 ms. Target a 6 ms mean across platforms, compensating
//! for timer wake latency while retaining a 4 ms actual dispatch floor.
//! Restart the schedule after stalls longer than the target interval.

use crate::build::{TaskMoveInterruption, TaskMoveProgress};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) const SPACING: Duration = Duration::from_millis(6);
const MIN_SPACING: Duration = Duration::from_millis(4);

/// Bind the whole transfer to its original circuit, even between batches.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Circuit {
    pub(super) addr: SocketAddr,
    pub(super) started: Instant,
    // A main-region change invalidates the viewer's source context. The
    // Second Life viewer sends to the object's region even across a border;
    // stop unsent work rather than continue a delayed transfer on stale context.
    pub(super) main: Option<SocketAddr>,
}

pub(super) struct Transfer {
    pub(super) progress: Arc<TaskMoveProgress>,
    pub(super) circuit: Circuit,
}

impl Transfer {
    fn start(progress: Arc<TaskMoveProgress>, current: Option<Circuit>, ending: bool) -> Option<Self> {
        if ending {
            progress.interrupt(TaskMoveInterruption::SessionEnded);
            return None;
        }
        let Some(circuit) = current else {
            progress.interrupt(TaskMoveInterruption::CircuitChanged);
            return None;
        };
        progress.pending().then_some(Self { progress, circuit })
    }

    pub(super) fn valid(&self, current: Option<Circuit>, ending: bool) -> bool {
        if ending {
            self.progress.interrupt(TaskMoveInterruption::SessionEnded);
        } else if current != Some(self.circuit) {
            self.progress.interrupt(TaskMoveInterruption::CircuitChanged);
        }
        self.progress.pending()
    }

    pub(super) fn dispatch(&self, current: Option<Circuit>, ending: bool, send: impl FnOnce()) -> bool {
        self.valid(current, ending) && self.progress.dispatch(send)
    }
}

/// The same lifecycle is used by the session command, timer and end-of-loop
/// branches. Keep the original circuit across empty queues between batches,
/// but release it immediately after the last original request is dispatched.
pub(super) struct Transfers<K, T> {
    active: Option<(K, Transfer)>,
    pacer: Pacer<T>,
}

impl<K: Copy, T> Transfers<K, T> {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            active: None,
            pacer: Pacer::new(SPACING, now),
        }
    }

    pub(super) fn handle(&self) -> Option<K> {
        self.active.as_ref().map(|(handle, _)| *handle)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.pacer.is_empty()
    }

    pub(super) fn deadline(&self) -> Instant {
        self.pacer.deadline()
    }

    pub(super) fn enqueue(
        &mut self,
        handle: K,
        progress: Arc<TaskMoveProgress>,
        current: Option<Circuit>,
        ending: bool,
        command: T,
        now: Instant,
    ) {
        if !progress.pending() {
            return;
        }
        if self
            .active
            .as_ref()
            .is_none_or(|(_, transfer)| !Arc::ptr_eq(&transfer.progress, &progress))
        {
            let Some(transfer) = Transfer::start(progress, current, ending) else {
                return;
            };
            if let Some((_, previous)) = self.active.take() {
                previous.progress.cancel();
            }
            self.pacer.drain().for_each(drop);
            self.active = Some((handle, transfer));
        }
        if let Some((_, transfer)) = &self.active
            && transfer.valid(current, ending)
        {
            transfer.progress.queue_ready(now);
            self.pacer.push(command);
        }
    }

    pub(super) fn dispatch_due(&mut self, now: Instant, current: Option<Circuit>, ending: bool, send: impl FnOnce(T) -> Instant) {
        let mut sent_at = now;
        let due = self.pacer.next;
        if let Some(command) = self.pacer.pop_due(now)
            && let Some((_, transfer)) = &self.active
            && transfer.dispatch(current, ending, || sent_at = send(command))
        {
            self.pacer.sent_at(due, sent_at);
            if self.pacer.is_empty() {
                transfer.progress.queue_empty(self.pacer.deadline());
            }
        }
    }

    pub(super) fn validate(&mut self, current: Option<Circuit>, ending: bool) {
        if self.active.as_ref().is_some_and(|(_, transfer)| !transfer.valid(current, ending)) {
            self.pacer.drain().for_each(drop);
            self.active = None;
        }
    }
}

pub(super) struct Pacer<T> {
    queue: VecDeque<T>,
    spacing: Duration,
    next: Instant,
    wake: Instant,
    earliest: Instant,
}

impl<T> Pacer<T> {
    pub(super) fn new(spacing: Duration, now: Instant) -> Self {
        Self {
            queue: VecDeque::new(),
            spacing,
            next: now,
            wake: now,
            earliest: now,
        }
    }

    pub(super) fn push(&mut self, request: T) {
        self.queue.push_back(request);
    }

    pub(super) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub(super) fn deadline(&self) -> Instant {
        if self.queue.is_empty() {
            self.next.max(self.earliest)
        } else {
            self.wake
        }
    }

    pub(super) fn pop_due(&mut self, now: Instant) -> Option<T> {
        if now < self.wake || self.queue.is_empty() {
            return None;
        }
        // Enforce the floor at dispatch, not before the timer's wake lag.
        if now < self.earliest {
            self.wake = self.earliest;
            return None;
        }
        let request = self.queue.pop_front()?;
        self.sent_at(self.next, now);
        Some(request)
    }

    // Recompute from the served deadline and the actual send timestamp.
    // Ordinary wake lag is absorbed; long stalls restart the schedule.
    pub(super) fn sent_at(&mut self, due: Instant, now: Instant) {
        self.next = if now > due + self.spacing {
            now + self.spacing
        } else {
            due + self.spacing
        };
        self.earliest = now + MIN_SPACING;
        self.wake = self.next;
    }

    pub(super) fn drain(&mut self) -> impl Iterator<Item = T> + '_ {
        self.queue.drain(..)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_move_pacing_enforces_actual_dispatch_floor() {
        let now = Instant::now();
        let mut pacer = Pacer::new(SPACING, now);
        pacer.push(1);
        pacer.push(2);
        let sent = now + Duration::from_micros(2400);
        assert_eq!(pacer.pop_due(sent), Some(1));
        assert_eq!(pacer.deadline(), now + SPACING);
        assert_eq!(pacer.pop_due(now + SPACING), None);
        assert_eq!(pacer.deadline(), sent + MIN_SPACING);
        assert_eq!(pacer.pop_due(sent + MIN_SPACING), Some(2));
    }

    #[test]
    fn task_move_pacing_targets_mean_under_timer_latency() {
        for lags in [
            &[1060_u64][..],
            &[1400][..],
            &[2400][..],
            &[1060, 1400, 2400, 0, 1800, 800, 2200, 1200][..],
        ] {
            let now = Instant::now();
            let circuit = circuit(now);
            let mut moves = Transfers::new(now);
            let progress = Arc::new(TaskMoveProgress::new(5506));
            progress.submit(5506);

            for item in 0..5506 {
                moves.enqueue(1, progress.clone(), Some(circuit), false, item, now);
            }

            let mut first = None;
            let mut previous = None;
            let mut wake_index = 0;

            for item in 0..5506 {
                for _ in 0..2 {
                    let wake = moves.deadline() + Duration::from_micros(lags[wake_index % lags.len()]);
                    wake_index += 1;

                    moves.dispatch_due(wake, Some(circuit), false, |sent| {
                        assert_eq!(sent, item);
                        if let Some(last) = previous {
                            assert!(wake.duration_since(last) >= MIN_SPACING);
                        }
                        if first.is_none() {
                            first = Some(wake);
                        }
                        previous = Some(wake);
                        wake
                    });

                    if progress.dispatched() == item + 1 {
                        break;
                    }
                }

                assert_eq!(progress.dispatched(), item + 1);
                moves.validate(Some(circuit), false);
            }

            let mean = previous.unwrap().duration_since(first.unwrap()) / 5505;
            assert!(
                mean.abs_diff(SPACING) <= Duration::from_micros(100),
                "Wake latency {lags:?}: actual mean {mean:?}"
            );
            assert!(moves.is_empty());
            assert_eq!(moves.handle(), None);
            assert_eq!(progress.starvation(), (0, Duration::ZERO));
            assert!(!progress.cancelled());
        }
    }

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
        let progress = crate::build::TaskMoveProgress::new(3);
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
        pacer.sent_at(now, sent);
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
            let progress = Arc::new(TaskMoveProgress::new(2));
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
        let progress = Arc::new(TaskMoveProgress::new(2));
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

    fn circuit(now: Instant) -> Circuit {
        let addr = "127.0.0.1:9000".parse().unwrap();
        Circuit {
            addr,
            started: now,
            main: Some(addr),
        }
    }

    #[test]
    fn task_move_pacing_session_start_refuses_missing_circuit_logout_and_cancelled_ticket() {
        let now = Instant::now();
        let circuit = circuit(now);
        let mut moves = Transfers::new(now);
        for (current, ending, reason) in [
            (None, false, TaskMoveInterruption::CircuitChanged),
            (Some(circuit), true, TaskMoveInterruption::SessionEnded),
        ] {
            let progress = Arc::new(TaskMoveProgress::new(1));
            moves.enqueue(1, progress.clone(), current, ending, 0, now);
            assert!(moves.is_empty());
            assert_eq!(moves.handle(), None);
            assert_eq!(progress.interruption(), Some(reason));
            assert_eq!(progress.dispatched(), 0);
        }
        let progress = Arc::new(TaskMoveProgress::new(1));
        progress.interrupt(TaskMoveInterruption::Restricted);
        moves.enqueue(1, progress.clone(), Some(circuit), false, 0, now);
        assert!(moves.is_empty());
        assert_eq!(moves.handle(), None);
        assert_eq!(progress.interruption(), Some(TaskMoveInterruption::Restricted));
    }

    #[test]
    fn task_move_pacing_session_keeps_identity_between_batches_and_stops_before_final_send() {
        let now = Instant::now();
        let circuit = circuit(now);
        let changed = Circuit {
            started: now + SPACING,
            ..circuit
        };
        for (current, ending, reason) in [
            (Some(changed), false, TaskMoveInterruption::CircuitChanged),
            (Some(Circuit { main: None, ..circuit }), false, TaskMoveInterruption::CircuitChanged),
            (None, false, TaskMoveInterruption::CircuitChanged),
            (Some(circuit), true, TaskMoveInterruption::SessionEnded),
        ] {
            // Exercise both the idle end-of-loop check and a refill command
            // arriving on a changed circuit before that check runs.
            for refill in [false, true] {
                let mut moves = Transfers::new(now);
                let progress = Arc::new(TaskMoveProgress::new(2));
                progress.submit(1);
                moves.enqueue(1, progress.clone(), Some(circuit), false, 0, now);
                moves.dispatch_due(now, Some(circuit), false, |item| {
                    assert_eq!(item, 0);
                    now
                });
                moves.validate(Some(circuit), false);
                assert!(moves.is_empty());
                assert_eq!(moves.handle(), Some(1));
                let later = now + Duration::from_secs(1);
                if refill {
                    progress.submit(1);
                    moves.enqueue(1, progress.clone(), current, ending, 1, later);
                }
                moves.validate(current, ending);
                assert_eq!(progress.interruption(), Some(reason));
                assert!(moves.is_empty());
                assert_eq!(moves.handle(), None);
                moves.enqueue(1, progress.clone(), Some(circuit), false, 1, later);
                moves.dispatch_due(later, Some(circuit), false, |_| panic!("cancelled request sent"));
                assert_eq!(progress.dispatched(), 1);
            }
        }
    }

    #[test]
    fn task_move_pacing_session_refuses_queued_request_on_changed_circuit_at_send() {
        let now = Instant::now();
        let circuit = circuit(now);
        let changed = Circuit {
            started: now + SPACING,
            ..circuit
        };
        for (current, ending, reason) in [
            (Some(changed), false, TaskMoveInterruption::CircuitChanged),
            (None, false, TaskMoveInterruption::CircuitChanged),
            (Some(circuit), true, TaskMoveInterruption::SessionEnded),
        ] {
            let mut moves = Transfers::new(now);
            let progress = Arc::new(TaskMoveProgress::new(2));
            progress.submit(2);
            for item in 0..2 {
                moves.enqueue(1, progress.clone(), Some(circuit), false, item, now);
            }
            moves.dispatch_due(now, Some(circuit), false, |item| {
                assert_eq!(item, 0);
                now
            });
            moves.dispatch_due(now + SPACING, current, ending, |_| panic!("request sent on invalid circuit"));
            moves.validate(current, ending);
            assert_eq!(progress.dispatched(), 1);
            assert_eq!(progress.interruption(), Some(reason));
            assert!(moves.is_empty());
            assert_eq!(moves.handle(), None);
        }
    }

    #[test]
    fn task_move_pacing_session_releases_final_dispatch_without_interruption_and_accepts_next_transfer() {
        let now = Instant::now();
        let circuit = circuit(now);
        let changed = Circuit { main: None, ..circuit };
        let mut moves = Transfers::new(now);
        let progress = Arc::new(TaskMoveProgress::new(2));
        progress.submit(1);
        moves.enqueue(1, progress.clone(), Some(circuit), false, 0, now);
        moves.dispatch_due(now, Some(circuit), false, |item| {
            assert_eq!(item, 0);
            now
        });
        moves.validate(Some(circuit), false);
        let later = now + Duration::from_secs(1);
        progress.submit(1);
        moves.enqueue(1, progress.clone(), Some(circuit), false, 1, later);
        moves.dispatch_due(later, Some(circuit), false, |item| {
            assert_eq!(item, 1);
            later
        });
        // Even a circuit change before the end-of-loop check is harmless.
        moves.validate(Some(changed), false);
        moves.validate(None, true);
        assert_eq!(moves.handle(), None);
        assert!(moves.is_empty());
        assert_eq!(progress.dispatched(), 2);
        assert_eq!(progress.interruption(), None);
        assert!(!progress.cancelled());
        assert_eq!(progress.starvation(), (0, Duration::ZERO));
        let next = Arc::new(TaskMoveProgress::new(1));
        next.submit(1);
        moves.enqueue(2, next.clone(), Some(changed), false, 2, later);
        moves.dispatch_due(later, Some(changed), false, |_| panic!("pacing reset at next transfer"));
        let due = later + SPACING;
        moves.dispatch_due(due, Some(changed), false, |item| {
            assert_eq!(item, 2);
            due
        });
        moves.validate(Some(changed), false);
        assert_eq!(next.dispatched(), 1);
        assert_eq!(next.interruption(), None);
        assert_eq!(moves.handle(), None);
        assert!(!progress.cancelled());
    }

    #[test]
    fn task_move_pacing_session_large_transfer_never_starves_at_viewer_frame_cadences() {
        for frame in [Duration::from_millis(16), Duration::from_millis(100)] {
            let now = Instant::now();
            let circuit = circuit(now);
            let mut moves = Transfers::new(now);
            let progress = Arc::new(TaskMoveProgress::new(5506));
            progress.submit(5506);
            for item in 0..5506 {
                moves.enqueue(1, progress.clone(), Some(circuit), false, item, now);
            }
            let mut next_frame = now + frame;
            for item in 0..5506 {
                let due = now + SPACING * item;
                while next_frame <= due {
                    moves.validate(Some(circuit), false);
                    assert!(!moves.is_empty());
                    next_frame += frame;
                }
                assert_eq!(moves.deadline(), due);
                moves.dispatch_due(due, Some(circuit), false, |sent| {
                    assert_eq!(sent, item);
                    due
                });
                moves.validate(Some(circuit), false);
                assert_eq!(progress.dispatched(), item as usize + 1);
            }
            assert!(moves.is_empty());
            assert_eq!(moves.handle(), None);
            assert_eq!(progress.starvation(), (0, Duration::ZERO));
            assert!(!progress.cancelled());
        }
    }

    #[test]
    fn task_move_pacing_session_counts_only_queue_gaps_beyond_the_send_deadline() {
        let now = Instant::now();
        let circuit = circuit(now);
        let mut moves = Transfers::new(now);
        let progress = Arc::new(TaskMoveProgress::new(4));
        progress.submit(3);
        moves.enqueue(1, progress.clone(), Some(circuit), false, 0, now);
        moves.dispatch_due(now, Some(circuit), false, |_| now);
        // A command arrives within the minimum spacing: no lost send time.
        let early = now + SPACING / 2;
        moves.enqueue(1, progress.clone(), Some(circuit), false, 1, early);
        let due = now + SPACING;
        moves.dispatch_due(due, Some(circuit), false, |_| due);
        // Submitted work was missing from the queue past its due time.
        let gap = Duration::from_millis(20);
        let late = due + SPACING + gap;
        moves.enqueue(1, progress.clone(), Some(circuit), false, 2, late);
        moves.dispatch_due(late, Some(circuit), false, |_| late);
        assert_eq!(progress.starvation(), (1, gap));
        // Waiting for the next arrival-confirmed batch is not starvation.
        let later = late + Duration::from_secs(1);
        moves.validate(Some(circuit), false);
        progress.submit(1);
        moves.enqueue(1, progress.clone(), Some(circuit), false, 3, later);
        moves.dispatch_due(later, Some(circuit), false, |_| later);
        moves.validate(Some(circuit), false);
        assert_eq!(progress.starvation(), (1, gap));
        assert_eq!(progress.dispatched(), 4);
        assert_eq!(moves.handle(), None);
    }
}

#[cfg(test)]
#[test]
fn task_move_policy_revocation_prevents_queued_dispatch() {
    let progress = TaskMoveProgress::new(1).with_main_region(Some(42));
    assert!(progress.accepts_main_region(Some(42)));
    assert!(!progress.accepts_main_region(Some(43)));
    let guard = progress.hold_for_policy_update();
    let started = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        // The network thread waits until the viewer finishes its policy update.
        let dispatch = scope.spawn(|| {
            started.wait();
            progress.dispatch(|| panic!("revoked task move dispatched"))
        });
        started.wait();
        progress.interrupt(TaskMoveInterruption::Restricted);
        drop(guard);
        assert!(!dispatch.join().expect("network thread panicked"));
    });
}
