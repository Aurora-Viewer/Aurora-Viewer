//! Keep mesh cache reads and builds close to the workers that can run them.
//! A busy arrival queued thousands of jobs ahead of the first textures and
//! poses. Leave the excess in `MeshStreamer::todo`, where cancellations and
//! changes of rank still take effect. Downloads need no admission here.

use super::{FastMap, Instant, MeshEntry, Stage, Uuid};
use std::cmp::Reverse;

/// A short queue on small machines, more read-ahead on wider pools.
/// Even when other producers fill the pool, leave room for one mesh job
/// per worker, counting those already waiting for their result to be kept.
pub(super) fn room(workers: usize, pending: usize, meshes: usize) -> usize {
    let limit = workers * if workers <= 4 { 16 } else { 48 };
    // A completed build stops counting in Jobs before the scene places
    // its faces. Bound those results too, without counting running jobs twice.
    limit.saturating_sub(pending.max(meshes)).max(workers.saturating_sub(meshes))
}

struct Candidate {
    index: usize,
    own: bool,
    first: bool,
    px: f32,
    jobs: usize,
}

impl Candidate {
    fn new(index: usize, e: &MeshEntry, now: Instant) -> Option<Self> {
        // (until its retry time, only the levels already held)
        let waiting = e.retry_at.is_some_and(|at| now < at);
        if waiting && e.gone {
            return None;
        }
        let (jobs, first) = match e.stage {
            Stage::New if !waiting && e.has_work() => (1, true),
            Stage::Known | Stage::Failed if e.ready() && (e.stage == Stage::Known || e.retries()) => {
                let mut jobs = 0;
                let mut first = false;
                for &level in &e.wanted_lods {
                    if e.holds_level(level) {
                        jobs += 1;
                        first |= !e.generates(level);
                    }
                }
                (jobs, first)
            }
            _ => return None,
        };
        (jobs != 0).then_some(Self {
            index,
            own: e.own,
            first,
            px: e.px,
            jobs,
        })
    }

    fn rank(&self) -> (bool, bool, Reverse<u32>, usize) {
        // Pixel sizes are nonnegative. Break ties in original queue order.
        (!self.own, !self.first, Reverse(self.px.max(0.0).to_bits()), self.index)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Decision {
    Start,
    Defer,
    DeferFirst,
}

#[derive(Default)]
pub(super) struct Admission {
    ready: Vec<Candidate>,
    decisions: Vec<Decision>,
    turn: u8,
    /// Deferred first builds still count as loading. Generated levels must
    /// never hold one another back (`MeshStreamer::loading`).
    pub(super) waiting_first: usize,
}

impl Admission {
    pub(super) fn allows(&self, index: usize, e: &mut MeshEntry) -> bool {
        let decision = self.decisions.get(index).copied().unwrap_or(Decision::Start);
        e.deferred_first = decision == Decision::DeferFirst;
        decision == Decision::Start
    }

    /// A deferred mesh can lose a level between plans. Only recheck the
    /// affected mesh, including any other first level sharing its slot.
    pub(super) fn withdrawn(&mut self, e: &mut MeshEntry) {
        if e.deferred_first && !Candidate::new(0, e, Instant::now()).is_some_and(|c| c.first) {
            e.deferred_first = false;
            self.waiting_first -= 1;
        }
    }

    pub(super) fn plan(&mut self, todo: &[Uuid], entries: &FastMap<Uuid, MeshEntry>, now: Instant, mut room: usize) {
        self.waiting_first = 0;
        self.decisions.clear();
        // A mesh has at most sixteen level/variant codes.
        if todo.len() <= room / 16 {
            return;
        }
        self.ready.clear();
        self.ready.extend(
            todo.iter()
                .enumerate()
                .filter_map(|(i, id)| Candidate::new(i, entries.get(id)?, now)),
        );
        if self.ready.iter().map(|c| c.jobs).sum::<usize>() <= room {
            return;
        }
        self.decisions.resize(todo.len(), Decision::Defer);
        // One in four batches in arrival order, including when only one
        // slot becomes available at a time. Never reorder the waiting list.
        if room != 0 {
            self.turn = (self.turn + 1) % 4;
            if self.turn != 0 {
                let count = self.ready.len().min(room);
                if count < self.ready.len() {
                    self.ready.select_nth_unstable_by_key(count, Candidate::rank);
                }
                self.ready[..count].sort_unstable_by_key(Candidate::rank);
            }
        }
        for c in &self.ready {
            if room == 0 {
                if c.first {
                    self.decisions[c.index] = Decision::DeferFirst;
                    self.waiting_first += 1;
                }
            } else {
                self.decisions[c.index] = Decision::Start;
                // Start a mesh's levels together: its lighter variants can
                // share a single decode. Only the last group can go over.
                room = room.saturating_sub(c.jobs);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_pools_leave_a_bounded_share_for_meshes() {
        assert_eq!(room(2, 0, 0), 32);
        assert_eq!(room(2, 0, 1_000), 0);
        assert_eq!(room(2, 31, 10), 1);
        assert_eq!(room(2, 2_000, 15), 0);
        assert_eq!(room(2, 2_000, 1), 1);
        assert!(room(12, 200, 30) > 200);
    }

    #[test]
    fn a_crowd_only_starts_the_selected_reads() {
        let ids: Vec<_> = (1..=4_000).map(Uuid::from_u128).collect();
        let mut entries = ids
            .iter()
            .enumerate()
            .map(|(i, &id)| {
                let mut e = MeshEntry::default();
                e.wanted_lods.insert(1);
                e.px = i as f32;
                (id, e)
            })
            .collect();
        let mut admission = Admission::default();
        admission.plan(&ids, &entries, Instant::now(), room(2, 0, 0));
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(admission.allows(i, entries.get_mut(id).unwrap()), i >= ids.len() - 32);
        }
        assert_eq!(admission.waiting_first, ids.len() - 32);
        admission.plan(&ids[..1], &entries, Instant::now(), 1);
        assert!(admission.allows(0, entries.get_mut(&ids[0]).unwrap()));
        assert_eq!(admission.waiting_first, 0);
    }
}
