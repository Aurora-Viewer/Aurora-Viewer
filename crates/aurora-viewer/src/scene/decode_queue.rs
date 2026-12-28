//! The decodes that wait for a worker, the most urgent first.
//!
//! The frame used to hand the jobs as many decodes as the computer has
//! threads, and to give a slot back when it took the result, one frame later
//! at the soonest: with small textures of a tenth of a millisecond each, the
//! workers slept for most of the frame while thousands waited. Here the
//! frame files everything it wants, and the workers empty the queue by
//! themselves. What no worker has taken yet can still be ranked again,
//! lowered to a coarser level or withdrawn, as the camera moves.
//!
//! A worker takes a decode only when the staging memory has room for what it
//! will give, so a burst of large textures waits here and not in the middle
//! of a job, where it would hold a worker that the meshes need as well. (In
//! chunks, that room may be in several pieces: a large texture may still wait
//! in its job, a few frames at most.)
//!
//! A worker may have several decodes in hand, and several workers one: the
//! crew counts those who came and have not left, whatever they do. Those who
//! were called and have not come are counted apart: the jobs that were in
//! the pool before them go first, for a second and more when a region
//! arrives. Taken for present, they made the others leave, and nobody was
//! left at the textures.
//!
//! The workers give way to the frame's threads, and share the processors with
//! the other programs. One that the system sets aside for a build, for
//! instance, may hold the queue then, for tens of milliseconds: the frame
//! never waits for it (`file_soon`, `revisit`).

use super::texture_turn::Turn;
use std::collections::{BinaryHeap, VecDeque};
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// What the frame gives the queue to come free: a worker at work lets it go
/// sooner than that.
const SOON: Duration = Duration::from_micros(100);

/// A decode, and what decides its turn.
pub(super) struct Filed<T> {
    pub turn: Turn,
    pub id: Uuid,
    pub level: u8,
    /// Staging memory its result should take.
    pub bytes: u64,
    /// The worker reads it on the disk first.
    pub on_disk: bool,
    pub work: T,
}

impl<T> PartialEq for Filed<T> {
    fn eq(&self, o: &Self) -> bool {
        self.turn == o.turn
    }
}

impl<T> Eq for Filed<T> {}

impl<T> PartialOrd for Filed<T> {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

impl<T> Ord for Filed<T> {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.turn.cmp(&o.turn)
    }
}

/// What a worker does next.
pub(super) enum Next<T, A> {
    /// A reply of the network, short to see to.
    Arrival(A),
    Decode(Filed<T>),
}

/// Who may come to what waits.
#[derive(Clone, Copy)]
pub(super) struct Reach {
    /// Workers of the crew at once.
    pub most: usize,
    /// One that no other job waits for has nothing to do (the texture worker
    /// of a small pool). It comes besides them: those that were called may
    /// all wait for their turn, behind the meshes that were in the pool
    /// before them.
    pub lent: bool,
}

impl From<usize> for Reach {
    fn from(most: usize) -> Self {
        Self { most, lent: false }
    }
}

struct State<T, A> {
    arrivals: VecDeque<A>,
    waiting: BinaryHeap<Filed<T>>,
    /// Workers at it: they came and have not left.
    crew: usize,
    /// Workers called that have not come yet.
    called: usize,
    /// Decodes taken and not over, and the staging memory promised to them.
    under_way: usize,
    promised: u64,
    /// What those that wait cost (`Turn::cost`).
    cost: u64,
}

impl<T, A> State<T, A> {
    /// The most urgent decode has a place in `room` bytes of staging memory.
    /// The first one always goes, whatever the room: nothing under way would
    /// bring any back.
    fn fits(&self, room: impl FnOnce() -> u64) -> bool {
        self.waiting
            .peek()
            .is_some_and(|w| self.under_way == 0 || self.promised + w.bytes <= room())
    }

    fn add(&mut self, new: impl IntoIterator<Item = Filed<T>>, reach: Reach) -> usize {
        let cost = &mut self.cost;
        self.waiting
            .extend(new.into_iter().inspect(|w| *cost = cost.saturating_add(w.turn.cost)));
        // (one at work on what it took does not count for those that wait)
        let waiting = self.waiting.len();
        let more = (waiting + self.under_way)
            .min(reach.most)
            .saturating_sub(self.expected())
            .min(waiting);
        self.call(more, reach)
    }

    /// `more` workers, and the one that is lent in any case when something
    /// waits.
    fn call(&mut self, more: usize, reach: Reach) -> usize {
        let waits = !(self.waiting.is_empty() && self.arrivals.is_empty());
        let more = more.max(usize::from(reach.lent && waits));
        self.called += more;
        more
    }

    /// Workers at it, and those on their way.
    fn expected(&self) -> usize {
        self.crew + self.called
    }

    fn gone(&mut self) {
        self.crew = self.crew.saturating_sub(1);
    }
}

pub(super) struct DecodeQueue<T, A = ()> {
    state: Mutex<State<T, A>>,
    counts: Counts,
}

/// How many decodes and replies waited, and how many workers were at them,
/// once the last holder of the queue let it go, for who only asks that.
#[derive(Default)]
struct Counts {
    decodes: AtomicUsize,
    cost: AtomicU64,
    replies: AtomicUsize,
    crew: AtomicUsize,
    /// The most urgent decode is one to read on the disk.
    on_disk: AtomicBool,
}

/// The queue in one's hands.
struct Held<'a, T, A> {
    state: MutexGuard<'a, State<T, A>>,
    counts: &'a Counts,
}

impl<T, A> Deref for Held<'_, T, A> {
    type Target = State<T, A>;

    fn deref(&self) -> &State<T, A> {
        &self.state
    }
}

impl<T, A> DerefMut for Held<'_, T, A> {
    fn deref_mut(&mut self) -> &mut State<T, A> {
        &mut self.state
    }
}

impl<T, A> Drop for Held<'_, T, A> {
    fn drop(&mut self) {
        self.counts.decodes.store(self.state.waiting.len(), Relaxed);
        self.counts.cost.store(self.state.cost, Relaxed);
        self.counts.replies.store(self.state.arrivals.len(), Relaxed);
        self.counts.crew.store(self.state.crew, Relaxed);
        let on_disk = self.state.waiting.peek().is_some_and(|w| w.on_disk);
        self.counts.on_disk.store(on_disk, Relaxed);
    }
}

impl<T, A> Default for DecodeQueue<T, A> {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                arrivals: VecDeque::new(),
                waiting: BinaryHeap::new(),
                crew: 0,
                called: 0,
                under_way: 0,
                promised: 0,
                cost: 0,
            }),
            counts: Counts::default(),
        }
    }
}

/// What becomes of a decode that nobody has taken.
pub(super) enum Again {
    /// It stays, at this level or a coarser one. `first`: it is waited for
    /// (`Turn::first`), `pixels` is its side on screen now.
    Keep { first: bool, pixels: f32, level: u8 },
    /// Nothing wants it any more.
    Withdraw,
}

impl<T, A> DecodeQueue<T, A> {
    fn held<'a>(&'a self, state: MutexGuard<'a, State<T, A>>) -> Held<'a, T, A> {
        Held {
            state,
            counts: &self.counts,
        }
    }

    fn lock(&self) -> Held<'_, T, A> {
        // (a panic while it was held leaves plain data behind)
        self.held(self.state.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// The queue, as a worker that the system sets aside may hold it.
    #[cfg(test)]
    pub fn hold(&self) -> impl Drop {
        self.lock()
    }

    /// As [`Self::lock`], for the frame. None: the worker that holds it was
    /// set aside by the system, most likely.
    fn lock_soon(&self) -> Option<Held<'_, T, A>> {
        let mut since = None;
        loop {
            match self.state.try_lock() {
                Ok(state) => return Some(self.held(state)),
                Err(TryLockError::Poisoned(e)) => return Some(self.held(e.into_inner())),
                Err(TryLockError::WouldBlock) => {}
            }
            if since.get_or_insert_with(Instant::now).elapsed() >= SOON {
                return None;
            }
            std::hint::spin_loop();
        }
    }

    /// Adds decodes. Returns how many workers to call besides those already
    /// at it; each of them then asks for its [`Self::next`] decodes until
    /// there is none for it.
    #[must_use = "that many workers are counted on"]
    pub fn file(&self, new: impl IntoIterator<Item = Filed<T>>, reach: impl Into<Reach>) -> usize {
        self.lock().add(new, reach.into())
    }

    /// As [`Self::file`], for the frame. It gets them back when the queue
    /// does not come free soon, to file them at the next one.
    pub fn file_soon(&self, new: Vec<Filed<T>>, reach: impl Into<Reach>) -> Result<usize, Vec<Filed<T>>> {
        if new.is_empty() && self.len() == 0 && self.counts.replies.load(Relaxed) == 0 {
            return Ok(0);
        }
        match self.lock_soon() {
            Some(mut s) => Ok(s.add(new, reach.into())),
            None => Err(new),
        }
    }

    /// Up to `n` more workers for what is under way. Returns how many to
    /// call, as [`Self::file`].
    #[must_use = "that many workers are counted on"]
    pub fn invite(&self, n: usize, most: usize) -> usize {
        let mut s = self.lock();
        let more = most.saturating_sub(s.expected()).min(n);
        s.called += more;
        more
    }

    /// A worker that was called is there.
    pub fn come(&self) {
        let mut s = self.lock();
        s.called = s.called.saturating_sub(1);
        s.crew += 1;
    }

    /// A worker that nobody called is there, on its way to another job: it
    /// stays when something waits that fits in `room` bytes of staging
    /// memory, with fewer than `part` of them at it.
    pub fn take_in(&self, part: usize, room: impl FnOnce() -> u64) -> bool {
        // (asked before every job of the pool: without the lock first)
        let waits = self.counts.replies.load(Relaxed) + self.counts.decodes.load(Relaxed);
        if waits == 0 || self.counts.crew.load(Relaxed) >= part {
            return false;
        }
        let mut s = self.lock();
        let stays = s.crew < part && (!s.arrivals.is_empty() || s.fits(room));
        s.crew += usize::from(stays);
        stays
    }

    /// Adds a reply, seen to before any decode. Returns how many workers to
    /// call, as [`Self::file`].
    #[must_use = "that many workers are counted on"]
    pub fn arrive(&self, reply: A, reach: impl Into<Reach>) -> usize {
        let (mut s, reach) = (self.lock(), reach.into());
        s.arrivals.push_back(reply);
        let more = usize::from(s.expected() < reach.most);
        s.call(more, reach)
    }

    /// A worker of the crew is gone without a word: a panic.
    pub fn lose(&self) {
        self.lock().gone();
    }

    /// What a worker of the crew does next: a decode only while `room` bytes
    /// of staging memory are free. None: nothing for now.
    pub fn next(&self, room: impl FnOnce() -> u64) -> Option<Next<T, A>> {
        let mut s = self.lock();
        if let Some(reply) = s.arrivals.pop_front() {
            return Some(Next::Arrival(reply));
        }
        if !s.fits(room) {
            return None;
        }
        let taken = s.waiting.pop()?;
        s.cost = s.cost.saturating_sub(taken.turn.cost);
        s.under_way += 1;
        s.promised += taken.bytes;
        Some(Next::Decode(taken))
    }

    /// A worker has nothing left to do and leaves the crew. False: it stays,
    /// something came meanwhile that [`Self::next`] will give it.
    pub fn leave(&self, room: impl FnOnce() -> u64) -> bool {
        let mut s = self.lock();
        if !s.arrivals.is_empty() || s.fits(room) {
            return false;
        }
        s.gone();
        true
    }

    /// A worker leaves the crew when it counts more than `most`: false when
    /// it stays. The last one sees to the replies first: the frame calls
    /// workers for the decodes that wait, nobody does for those.
    pub fn leave_above(&self, most: usize) -> bool {
        let mut s = self.lock();
        let leaves = s.crew > most && (s.crew > 1 || s.arrivals.is_empty());
        if leaves {
            s.gone();
        }
        leaves
    }

    /// The result of a decode of `bytes` is in the staging memory, or given
    /// up.
    pub fn staged(&self, bytes: u64) {
        let mut s = self.lock();
        s.under_way = s.under_way.saturating_sub(1);
        s.promised = s.promised.saturating_sub(bytes);
    }

    /// Takes back a decode, unless a worker has it already.
    pub fn withdraw(&self, which: impl Fn(&Filed<T>) -> bool) -> Option<Filed<T>> {
        let mut s = self.lock();
        let mut waiting = std::mem::take(&mut s.waiting).into_vec();
        let found = waiting.iter().position(which).map(|at| waiting.swap_remove(at));
        s.waiting = waiting.into();
        s.cost = s.cost.saturating_sub(found.as_ref().map_or(0, |w| w.turn.cost));
        found
    }

    /// Goes over the decodes that nobody has taken, for the frame. Returns
    /// those withdrawn; None when the queue does not come free soon, to go
    /// over them at the next one.
    pub fn revisit(&self, mut again: impl FnMut(&Filed<T>) -> Again) -> Option<Vec<Filed<T>>> {
        if self.len() == 0 {
            return Some(Vec::new());
        }
        let mut s = self.lock_soon()?;
        let mut waiting = std::mem::take(&mut s.waiting).into_vec();
        let withdrawn = waiting.extract_if(.., |w| match again(w) {
            Again::Keep { first, pixels, level } => {
                (w.turn.first, w.turn.pixels) = (first, pixels);
                // (a finer one may not be within the bytes held)
                for _ in w.level..level {
                    w.bytes /= 4;
                    w.turn.coarser();
                }
                w.level = w.level.max(level);
                false
            }
            Again::Withdraw => true,
        });
        let withdrawn = withdrawn.collect();
        s.cost = waiting.iter().fold(0, |sum, w| sum.saturating_add(w.turn.cost));
        s.waiting = waiting.into();
        Some(withdrawn)
    }

    /// Decodes that wait, or a little ago.
    pub fn len(&self) -> usize {
        self.counts.decodes.load(Relaxed)
    }

    /// What those decodes cost (`Turn::cost`), or did a little ago.
    pub fn cost(&self) -> u64 {
        self.counts.cost.load(Relaxed)
    }

    /// Workers at it, or a little ago.
    pub fn crew(&self) -> usize {
        self.counts.crew.load(Relaxed)
    }

    /// What [`Self::next`] gives is to be read on the disk first, or was a
    /// little ago.
    pub fn reads_next(&self) -> bool {
        self.counts.on_disk.load(Relaxed) && self.counts.replies.load(Relaxed) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::super::texture_turn::decode_cost;
    use super::*;

    /// The decode a worker is given, replies apart. None: it has left.
    fn next(q: &DecodeQueue<u32>, room: u64) -> Option<Filed<u32>> {
        loop {
            match q.next(|| room) {
                Some(Next::Decode(filed)) => return Some(filed),
                Some(Next::Arrival(())) => panic!("no reply was filed"),
                None if q.leave(|| room) => return None,
                None => {}
            }
        }
    }

    /// Workers at it, and those that were called and are not there yet.
    fn at_it<A>(q: &DecodeQueue<u32, A>) -> (usize, usize) {
        let held = q.lock();
        (held.crew, held.called)
    }

    /// The workers that were called are there.
    fn come<A>(q: &DecodeQueue<u32, A>, called: usize) -> usize {
        (0..called).for_each(|_| q.come());
        called
    }

    /// Those of the same `bytes` go by their size on screen.
    fn filed(n: u32, first: bool, pixels: f32, bytes: u64) -> Filed<u32> {
        Filed {
            turn: Turn {
                first,
                pixels: 10.0 * pixels,
                cost: decode_cost(bytes, 0),
                seq: n.into(),
                ..Default::default()
            },
            id: Uuid::from_u128(n.into()),
            level: 2,
            bytes,
            on_disk: false,
            work: n,
        }
    }

    #[test]
    fn a_worker_gets_the_most_urgent_one_and_the_crew_is_never_called_twice() {
        let q = DecodeQueue::default();
        assert_eq!(come(&q, q.file([filed(1, false, 900.0, 1), filed(2, true, 10.0, 1)], 4)), 2);
        // two are at it: one more is enough for the third
        assert_eq!(come(&q, q.file([filed(3, true, 20.0, 1)], 4)), 1);
        let order: Vec<u32> = std::iter::from_fn(|| next(&q, 100).map(|f| f.work)).collect();
        assert_eq!(order, [3, 2, 1], "what shows nothing first, then the largest");
        (0..3).for_each(|_| q.staged(1));
        // the first of the crew left with the None; the two others leave too
        assert!(next(&q, 100).is_none() && next(&q, 100).is_none());
        assert_eq!(q.file([], 4), 0);
        assert_eq!(q.file([filed(4, true, 1.0, 1)], 4), 1);
    }

    #[test]
    fn a_burst_waits_for_room_but_never_for_ever() {
        let q = DecodeQueue::default();
        assert_eq!(come(&q, q.file((1..4).map(|n| filed(n, true, 9.0 - n as f32, 60)), 8)), 3);
        // larger than the room: goes all the same, alone
        assert_eq!(next(&q, 50).map(|f| f.work), Some(1));
        assert!(next(&q, 50).is_none(), "no room while the first is under way");
        assert!(next(&q, 119).is_none());
        q.staged(60);
        // (one worker of the crew is left, which held the first)
        assert_eq!(q.file([], 8), 1);
        assert_eq!(next(&q, 0).map(|f| f.work), Some(2));
        assert_eq!(next(&q, 120).map(|f| f.work), Some(3));
        assert_eq!(q.len(), 0);
    }

    #[test]
    fn what_nobody_took_follows_the_camera() {
        let q = DecodeQueue::default();
        let _ = q.file((1..5).map(|n| filed(n, true, n as f32, 640)), 1);
        let gone = q.revisit(|w| match w.work {
            1 => Again::Keep {
                first: true,
                pixels: 100.0,
                level: w.level + 2,
            },
            2 => Again::Withdraw,
            _ => Again::Keep {
                first: true,
                pixels: 5.0,
                level: 0,
            },
        });
        let gone: Vec<u32> = gone.expect("nobody holds the queue").iter().map(|w| w.work).collect();
        assert_eq!((gone, q.len()), (vec![2], 3));
        let first = next(&q, u64::MAX).unwrap();
        assert_eq!((first.work, first.level, first.bytes), (1, 4, 40));
        let second = next(&q, u64::MAX).unwrap();
        assert_eq!((second.work, second.level, second.bytes), (3, 2, 640), "never finer than filed");
    }

    #[test]
    fn it_knows_what_those_that_wait_cost() {
        let q = DecodeQueue::<u32, ()>::default();
        let waits = |all: &[u64]| all.iter().map(|&bytes| decode_cost(bytes, 0)).sum::<u64>();
        let _ = q.file((1..=4).map(|n| filed(n, true, 1.0, 640 * u64::from(n))), 1);
        assert_eq!(q.cost(), waits(&[640, 1280, 1920, 2560]));
        assert_eq!(
            next(&q, u64::MAX).map(|w| w.work),
            Some(1),
            "the cheapest of those that show as much"
        );
        assert_eq!(q.cost(), waits(&[1280, 1920, 2560]));
        assert!(q.withdraw(|w| w.work == 3).is_some());
        assert!(q.withdraw(|w| w.work == 3).is_none());
        assert_eq!(q.cost(), waits(&[1280, 2560]));
        let gone = q.revisit(|w| match w.work {
            2 => Again::Withdraw,
            _ => Again::Keep {
                first: true,
                pixels: 9.0,
                level: 3,
            },
        });
        assert_eq!(gone.map(|gone| gone.len()), Some(1));
        assert_eq!(q.cost(), waits(&[640]), "a level coarser");
        assert_eq!(next(&q, u64::MAX).map(|w| (w.work, w.bytes)), Some((4, 640)));
        assert_eq!(q.cost(), 0);
    }

    #[test]
    fn one_that_waits_can_be_taken_back_once() {
        let q = DecodeQueue::default();
        let _ = q.file((1..6).map(|n| filed(n, true, n as f32, 1)), 1);
        assert_eq!(q.withdraw(|w| w.work == 3).map(|w| w.work), Some(3));
        assert!(q.withdraw(|w| w.work == 3).is_none());
        let order: Vec<u32> = std::iter::from_fn(|| next(&q, 100).map(|f| f.work)).collect();
        assert_eq!(order, [5, 4, 2, 1]);
        assert!(q.withdraw(|w| w.work == 5).is_none(), "a worker has it");
    }

    #[test]
    fn the_frame_never_waits_for_a_worker_that_holds_the_queue() {
        let q = DecodeQueue::<u32, ()>::default();
        assert_eq!(q.file([filed(1, true, 1.0, 1)], 4), 1);
        let held = q.lock();
        let started = Instant::now();
        let back = q.file_soon(vec![filed(2, true, 2.0, 1)], 4).expect_err("someone holds it");
        assert_eq!(back.iter().map(|w| w.work).collect::<Vec<_>>(), [2]);
        assert!(q.revisit(|_| Again::Withdraw).is_none());
        assert_eq!(q.len(), 1, "how many wait costs no waiting");
        // (a wide bound: the machine may be busy)
        assert!(started.elapsed() < Duration::from_secs(60));
        drop(held);
        assert_eq!(q.file_soon(back, 4).ok(), Some(1));
        assert_eq!(q.len(), 2);
        // nothing to file and nothing that waits: the queue is left alone
        assert_eq!(q.revisit(|_| Again::Withdraw).map(|gone| gone.len()), Some(2));
        let held = q.lock();
        assert_eq!(q.file_soon(Vec::new(), 4).ok(), Some(0));
        assert_eq!(q.revisit(|_| Again::Withdraw).map(|gone| gone.len()), Some(0));
        drop(held);
    }

    #[test]
    fn it_tells_that_the_next_one_is_on_the_disk() {
        let q = DecodeQueue::<u32, &str>::default();
        assert!(!q.reads_next(), "nothing waits");
        let on_disk = |n, pixels| Filed {
            on_disk: true,
            ..filed(n, true, pixels, 1)
        };
        let _ = q.file([on_disk(1, 5.0), filed(2, true, 9.0, 1), on_disk(3, 7.0)], 1);
        let mut told = Vec::new();
        while q.len() > 0 {
            told.push(q.reads_next());
            assert!(matches!(q.next(|| 100), Some(Next::Decode(f)) if f.on_disk == told[told.len() - 1]));
        }
        assert_eq!((told, q.reads_next()), (vec![false, true, true], false));
        // a reply goes first
        let _ = q.file([on_disk(4, 1.0)], 1);
        let _ = q.arrive("a", 1);
        assert!(!q.reads_next());
        assert!(matches!(q.next(|| 100), Some(Next::Arrival("a"))) && q.reads_next());
    }

    #[test]
    fn a_reply_goes_before_the_decodes() {
        let q = DecodeQueue::<u32, &str>::default();
        assert_eq!(q.file([filed(1, true, 9.0, 1)], 2), 1);
        assert_eq!((q.arrive("a", 2), q.arrive("b", 2)), (1, 0));
        come(&q, 2);
        assert!(matches!(q.next(|| 0), Some(Next::Arrival("a"))));
        assert!(matches!(q.next(|| 0), Some(Next::Arrival("b"))));
        assert!(matches!(q.next(|| 0), Some(Next::Decode(f)) if f.work == 1));
        assert!(q.next(|| 0).is_none(), "nothing for now");
        assert_eq!(q.arrive("c", 2), 0, "the crew is there");
        assert!(!q.leave(|| 0), "and one of it stays for that");
        assert!(matches!(q.next(|| 0), Some(Next::Arrival("c"))));
        assert!(q.leave(|| 0) && q.leave(|| 0));
        assert_eq!(q.arrive("d", 2), 1, "the crew had left");
    }

    #[test]
    fn a_worker_busy_on_a_large_one_does_not_keep_the_others_waiting() {
        let q = DecodeQueue::default();
        assert_eq!(come(&q, q.file([filed(1, true, 9.0, 1)], 4)), 1);
        assert_eq!(next(&q, 100).map(|f| f.work), Some(1));
        // it has its hands full: another worker comes for the second
        assert_eq!(come(&q, q.file([filed(2, true, 8.0, 1)], 4)), 1);
        // and two for the large one, as many as may come
        assert_eq!((q.invite(5, 4), q.invite(5, 4)), (2, 0));
        come(&q, 2);
        assert_eq!(next(&q, 100).map(|f| f.work), Some(2));
        q.staged(1);
        q.staged(1);
        for _ in 0..4 {
            assert!(q.leave(|| 100));
        }
        assert_eq!(q.lock().expected(), 0);
    }

    #[test]
    fn who_was_called_and_has_not_come_makes_nobody_leave() {
        let q = DecodeQueue::default();
        assert_eq!(q.file((0..9).map(|n| filed(n, true, 1.0, 1)), 4), 4);
        // the others are behind the meshes: the one that is there stays
        q.come();
        assert!(!q.leave_above(2));
        assert_eq!((q.file([], 4), q.invite(9, 4), q.arrive((), 4)), (0, 0, 0), "nobody twice");
        q.come();
        assert!(!q.leave_above(2));
        q.come();
        assert!(q.leave_above(2) && !q.leave_above(2), "three were");
        q.come();
        assert_eq!(at_it(&q), (3, 0));
    }

    #[test]
    fn a_worker_on_its_way_elsewhere_stays_where_one_is_missing() {
        let q: DecodeQueue<u32> = DecodeQueue::default();
        assert!(!q.take_in(2, || 100), "nothing waits");
        // three are called, and do not come
        assert_eq!(q.file((0..3).map(|n| filed(n, true, 9.0 - n as f32, 60)), 8), 3);
        assert!(!q.take_in(0, || 100), "no part of the workers");
        assert!(q.take_in(2, || 100));
        assert_eq!(next(&q, 100).map(|f| f.work), Some(0));
        assert!(!q.take_in(2, || 119), "no room for the second");
        assert!(q.take_in(2, || 120));
        assert!(!q.take_in(2, || 120), "its part is there");
        assert!(q.leave_above(1));
        // a reply takes no room
        assert_eq!(q.arrive((), 8), 1);
        assert!(q.take_in(2, || 0));
        assert_eq!(at_it(&q), (2, 4));
    }

    #[test]
    fn the_worker_that_is_lent_comes_whoever_was_called_before() {
        let q: DecodeQueue<u32, u32> = DecodeQueue::default();
        let lent = Reach { most: 2, lent: true };
        // two are called, and wait behind the meshes
        assert_eq!(q.file([filed(1, true, 2.0, 1), filed(2, true, 1.0, 1)], 2), 2);
        assert_eq!(q.arrive(7, 2), 0, "as many as may come");
        assert_eq!(q.file_soon(Vec::new(), lent).ok(), Some(1), "one besides");
        q.come();
        // (it is at work: nobody else comes)
        assert_eq!((q.arrive(8, 2), q.file_soon(Vec::new(), 2).ok()), (0, Some(0)));
        while q.next(|| 100).is_some() {}
        assert!(q.leave(|| 100));
        assert_eq!(q.file_soon(Vec::new(), lent).ok(), Some(0), "nothing waits");
        // the two have still not come when a reply does
        assert_eq!(q.arrive(9, lent), 1);
        q.come();
        assert_eq!(q.crew(), 1);
        assert!(!q.leave_above(0) && !q.leave(|| 100), "that reply");
        assert!(matches!(q.next(|| 0), Some(Next::Arrival(9))));
        // one that a panic takes away is not counted on
        assert_eq!(at_it(&q), (1, 2));
        q.lose();
        assert_eq!(at_it(&q), (0, 2));
    }

    #[test]
    fn the_last_worker_never_leaves_a_reply_behind() {
        let q: DecodeQueue<u32, u32> = DecodeQueue::default();
        assert_eq!((q.arrive(7, 1), q.arrive(8, 1)), (1, 0));
        q.come();
        // others wait for the only worker: these first
        assert!(!q.leave_above(0));
        assert!(matches!(q.next(|| 0), Some(Next::Arrival(7))));
        assert!(!q.leave_above(0));
        assert!(matches!(q.next(|| 0), Some(Next::Arrival(8))));
        assert!(q.leave_above(0));
        // two of them: one is enough
        assert_eq!((q.arrive(9, 2), q.arrive(10, 2)), (1, 1));
        come(&q, 2);
        assert!(q.leave_above(0) && !q.leave_above(0));
    }

    #[test]
    fn many_workers_take_each_decode_once() {
        let q = DecodeQueue::default();
        let calls = q.file((0..5000).map(|n| filed(n, n % 2 == 0, (n % 77) as f32, 10)), 8);
        assert_eq!(calls, 8);
        let taken = Mutex::new(vec![0u8; 5000]);
        std::thread::scope(|s| {
            for _ in 0..calls {
                s.spawn(|| {
                    q.come();
                    while let Some(f) = next(&q, 1 << 40) {
                        taken.lock().unwrap()[f.work as usize] += 1;
                        q.staged(f.bytes);
                    }
                });
            }
        });
        assert!(taken.into_inner().unwrap().iter().all(|n| *n == 1));
        let s = q.lock();
        assert_eq!((s.expected(), s.under_way, s.promised, s.waiting.len(), s.cost), (0, 0, 0, 0, 0));
    }
}
