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
        if e.retry_at.is_some_and(|at| now < at) {
            return None;
        }
        let (jobs, first) = match e.stage {
            Stage::New if e.has_work() => (1, true),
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

#[derive(Default)]
pub(super) struct Admission {
    ready: Vec<Candidate>,
    allowed: Vec<bool>,
    turn: u8,
    /// Deferred first builds still count as loading. Generated levels must
    /// never hold one another back (`MeshStreamer::loading`).
    pub(super) waiting_first: bool,
}

impl Admission {
    pub(super) fn allows(&self, index: usize) -> bool {
        self.allowed.is_empty() || self.allowed[index]
    }

    pub(super) fn plan(&mut self, todo: &[Uuid], entries: &FastMap<Uuid, MeshEntry>, now: Instant, mut room: usize) {
        self.waiting_first = false;
        self.allowed.clear();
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
        self.allowed.resize(todo.len(), false);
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
                self.waiting_first |= c.first;
            } else {
                self.allowed[c.index] = true;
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
        let entries = ids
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
        for i in 0..ids.len() {
            assert_eq!(admission.allows(i), i >= ids.len() - 32);
        }
        assert!(admission.waiting_first);
        admission.plan(&ids[..1], &entries, Instant::now(), 1);
        assert!(admission.allows(0));
        assert!(!admission.waiting_first);
    }
}
