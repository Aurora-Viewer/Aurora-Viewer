//! Keep mesh cache reads and builds close to the workers that can run them.
//! A busy arrival queued thousands of jobs ahead of the first textures and
//! poses. Leave the excess in `MeshStreamer::todo`, where cancellations and
//! changes of rank still take effect. Downloads need no admission here.

use super::{FastMap, Instant, MeshEntry, Stage, Uuid};
use std::cmp::Reverse;

/// How many mesh jobs may be under way: twice those that ended since the frame
/// before, so that the workers have something to do until the next one, however
/// long it lasts, and no more than that is out of reach of a change of rank.
///
/// It was 16 for each of the two workers of an old PC, whatever the frame: at
/// 12 frames per second they were done in 15 ms and slept for the other 70,
/// while thousands of meshes waited, 22 s on average (counted in the log of an
/// arrival, 2026-12-24).
#[derive(Default)]
pub(super) struct Depth {
    limit: usize,
    /// Under way once the last frame had started its own, and all that has
    /// started since.
    started: usize,
}

impl Depth {
    /// How many more may start, `meshes` of them being under way, or waiting
    /// for the scene to place what they made. A few at least on small
    /// machines, more on wider pools, whose results take more memory.
    pub(super) fn room(&mut self, workers: usize, pending: usize, meshes: usize) -> usize {
        let (least, most) = if workers <= 4 { (16, 128) } else { (48, 96) };
        let ended = self.started.saturating_sub(meshes);
        // (a frame with little to do does not forget the ones before)
        let limit = (2 * ended).max(self.limit - self.limit / 8);
        self.limit = limit.clamp(workers * least, workers * most);
        // A completed build stops counting in Jobs before the scene places
        // its faces. Bound those results too, without counting running jobs
        // twice. Even when other producers fill the pool, leave room for one
        // mesh job per worker.
        let left = self.limit.saturating_sub(pending.max(meshes));
        left.max(workers.saturating_sub(meshes))
    }

    /// The frame has started its own: so many are under way.
    pub(super) fn started(&mut self, meshes: usize) {
        self.started = meshes;
    }

    /// So many more start before the next one counts what ended: the replies
    /// of the network, the levels that were held back.
    pub(super) fn also_started(&mut self, meshes: usize) {
        self.started += meshes;
    }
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
    pub(super) depth: Depth,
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

    fn room(workers: usize, pending: usize, meshes: usize) -> usize {
        Depth::default().room(workers, pending, meshes)
    }

    /// Frames of so many ms, on workers that take one ms for a mesh: how many
    /// they build in each, and how many were under way at most.
    fn arrival(depth: &mut Depth, workers: usize, ms: usize, frames: usize) -> (usize, usize) {
        download(depth, workers, ms, frames, 0)
    }

    /// The same, where each frame first hands them so many replies.
    fn download(depth: &mut Depth, workers: usize, ms: usize, frames: usize, replies: usize) -> (usize, usize) {
        let (mut under_way, mut built, mut most) = (depth.started, 0, 0);
        for _ in 0..frames {
            under_way += replies;
            depth.also_started(replies);
            under_way += depth.room(workers, under_way, under_way);
            depth.started(under_way);
            most = most.max(under_way);
            built = under_way.min(workers * ms);
            under_way -= built;
        }
        (built, most)
    }

    #[test]
    fn the_workers_have_enough_until_the_next_frame() {
        for (workers, ms) in [(2, 16), (2, 40), (2, 60), (4, 60), (22, 16), (22, 40)] {
            let mut depth = Depth::default();
            let (built, most) = arrival(&mut depth, workers, ms, 40);
            assert_eq!(built, workers * ms, "{workers} workers, {ms} ms");
            // and little more than one frame's work ahead
            assert!(most <= (2 * workers * ms).max(48 * workers), "{workers} workers, {ms} ms: {most}");
            // soon after the first frames
            let (soon, _) = arrival(&mut Depth::default(), workers, ms, 5);
            assert_eq!(soon, built, "{workers} workers, {ms} ms");
        }
        // frames much shorter from then on: what is out of reach shrinks
        let mut depth = Depth::default();
        arrival(&mut depth, 2, 60, 40);
        assert!(depth.room(2, 0, 0) > 200);
        arrival(&mut depth, 2, 10, 30);
        assert!(depth.limit <= 50, "{}", depth.limit);
        // a frame of a second, or a scene that places nothing: still bounded
        assert!(arrival(&mut Depth::default(), 2, 1000, 20).1 <= 256);
        assert_eq!(arrival(&mut Depth::default(), 2, 0, 20), (0, 32));
    }

    #[test]
    fn the_replies_of_the_network_do_not_hide_what_ended() {
        // (counted by what is left alone, 40 replies a frame kept the workers
        // at those 40 out of the 120 they have the time for)
        for replies in [10, 40, 100] {
            let (built, most) = download(&mut Depth::default(), 2, 60, 40, replies);
            assert_eq!(built, 120, "{replies} replies");
            assert!(most <= 240, "{replies} replies: {most}");
        }
        // more than they can do: nothing else is added to them
        assert_eq!(download(&mut Depth::default(), 2, 60, 2, 300), (120, 480));
    }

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
