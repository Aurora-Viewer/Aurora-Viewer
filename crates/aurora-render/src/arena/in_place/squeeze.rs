//! Where video memory is short, the runs that hold the most for nothing are
//! squeezed: only the pages where something lies keep memory.
//!
//! A block goes back once it is empty, and in a crowd the meshes that leave
//! empty few of them. In five minutes at a club, on a card of 2 GB, the blocks
//! held 160 MB on average, and up to 460, between the meshes that stayed: as
//! much less for the textures. Smaller blocks would give a third of it back.
//!
//! The memory of a buffer may only change where no frame reads it. So there are
//! two sets of buffers over the same memory, and the frames use one of them:
//!
//! 1. the thread of geometry_memory.rs makes memory of the size of the pages in
//!    use and binds it behind the other set, at the places that they have;
//! 2. a frame copies those pages there and goes over to that set, as all those
//!    after it do;
//! 3. once the GPU is through with the frames before, the set that they left
//!    gets the same, and what the runs had goes back to the driver.
//!
//! No mesh changes its place. None goes to the pages that have no memory: a run
//! with little left gets it again before a new block comes. The small ones still
//! fill what is free in the pages that kept theirs.

use super::{Change, InPlace, Kind, Memory, Open, PAGE, Part, Run, UNITS, bytes_of};
use std::cmp::Reverse;
use std::time::{Duration, Instant};

/// From one squeeze to the next, and half of it at least from the end of one:
/// the copies and the orders stay a small part of the time of the card.
const EVERY: Duration = Duration::from_secs(1);
/// After one that the card had no memory for.
const AGAIN: Duration = Duration::from_secs(5);
/// What a frame copies at most (3 to 5 ms of a GTX 660), but for a run that is
/// longer by itself.
const AT_ONCE: u64 = 32 << 20;
/// Each run also takes two separate binds on the geometry thread.
const RUNS_AT_ONCE: usize = 8;
/// A run is worth it once it holds this part of its memory for nothing, and
/// this much.
const LOST_PART: u64 = 8;
const LOST_LEAST: u64 = 256 << 10;

/// A run on its way to memory of its size.
#[derive(Debug)]
pub(crate) struct Squeezed {
    pub run: Run,
    /// What keeps memory, and what has none any more, buffer by buffer.
    pub kept: Vec<Part>,
    pub holes: Vec<Part>,
}

pub(super) struct Moving {
    pub run: Run,
    pub kept: Vec<Part>,
    /// The pages that had no memory before.
    before: Vec<Part>,
}

/// Where the squeeze stands: there is one at a time.
pub(super) enum Squeeze {
    /// None, and the next one not before this.
    Rest(Instant),
    /// Its memory is asked for.
    Asked(Vec<Moving>),
    /// Its memory is there: the next frame goes over.
    Ready(Vec<Moving>),
    /// The frames have gone over: what the runs had is on its way back.
    Over(Vec<Moving>),
}

/// For the log.
#[derive(Default)]
pub(super) struct Count {
    pub times: u32,
    /// Batches where even the first copy did not get memory.
    pub stalled: u32,
    /// Bytes returned in whole runs without copying anything.
    pub returned: u64,
    /// What the runs had, and what they have.
    pub from: u64,
    pub to: u64,
    /// Given again to those that needed it.
    pub again: u64,
}

/// `AURORA_GEOMETRY_SQUEEZE`: from which pressure on, None for never.
pub(super) fn wanted(asked: Option<&str>) -> Option<u8> {
    match asked {
        Some("0") => None,
        Some("1") => Some(0),
        _ => Some(1),
    }
}

impl Open {
    /// Elements that meshes take.
    pub(super) fn used(&self) -> u32 {
        self.ranges.used() - self.held_len
    }

    /// Bytes of memory behind it.
    pub(super) fn backed(&self) -> u64 {
        self.run.bytes() - bytes_of(&self.holes)
    }

    /// There is memory to restore, and the run kept less than half of
    /// its own. A long mesh has a run of its own that is never refilled.
    pub(super) fn refillable(&self) -> bool {
        self.change.is_none() && !self.holes.is_empty() && self.run.units <= UNITS && 2 * self.backed() < self.run.bytes()
    }

    /// The elements where no mesh lies, with memory or without, in order.
    fn empty(&self) -> Vec<(u32, u32)> {
        let mut empty: Vec<_> = self.ranges.holes().chain(self.held.iter().copied()).collect();
        empty.sort_unstable();
        empty.dedup_by(|next, last| {
            let touch = last.0 + last.1 == next.0;
            last.1 += if touch { next.1 } else { 0 };
            touch
        });
        empty
    }

    /// The longest range where no mesh lies.
    pub(super) fn longest_empty(&self) -> u32 {
        self.empty().into_iter().map(|(_, len)| len).max().unwrap_or(0)
    }

    /// The pages where no mesh lies, buffer by buffer.
    fn empty_pages(&self) -> Vec<Part> {
        let empty = self.empty();
        let mut pages = Vec::new();
        for (stream, start, _) in self.run.parts() {
            let size = stream.element();
            for &(at, len) in &empty {
                let from = (u64::from(at) * size).next_multiple_of(PAGE);
                let to = u64::from(at + len) * size / PAGE * PAGE;
                if to > from {
                    pages.push((stream, start + from, to - from));
                }
            }
        }
        pages
    }

    /// What is left of it without these pages.
    fn without(&self, holes: &[Part]) -> Vec<Part> {
        let mut kept = Vec::new();
        for (stream, start, len) in self.run.parts() {
            let mut from = start;
            for &(_, at, gone) in holes.iter().filter(|hole| hole.0 == stream) {
                if at > from {
                    kept.push((stream, from, at - from));
                }
                from = at + gone;
            }
            if start + len > from {
                kept.push((stream, from, start + len - from));
            }
        }
        kept
    }

    /// These pages, where no mesh lies, have no memory from now on, and none
    /// goes there; those that had none may have some again. The latter.
    fn hold(&mut self, holes: Vec<Part>) -> Vec<Part> {
        for (at, len) in std::mem::take(&mut self.held) {
            self.ranges.free(at, len);
        }
        // (a page of the second stream spans two of the first one: what has no
        // memory there has none here)
        let stream = self.run.kind.streams()[0];
        let size = stream.element();
        let start = u64::from(self.run.start()) * size;
        for &(_, at, len) in holes.iter().filter(|hole| hole.0 == stream) {
            // (with the elements that touch it)
            let (from, to) = ((at - start) / size, (at + len - start).div_ceil(size));
            let held = (from as u32, (to - from) as u32);
            self.ranges.take_at(held.0, held.1);
            self.held.push(held);
        }
        self.held_len = self.held.iter().map(|&(_, len)| len).sum();
        self.longest = self.ranges.largest();
        std::mem::replace(&mut self.holes, holes)
    }
}

impl<M: Memory> InPlace<M> {
    /// Memory again for the run that has the least left, under half of its own,
    /// among those where that leaves room for `len` elements side by side.
    /// False when there is none.
    pub(super) fn fill(&mut self, kind: Kind, len: u32, units: u32) -> bool {
        let need = if len == 0 { kind.block() / 8 } else { len };
        let fits = |o: &&mut Open| {
            // Do not refill a large run for a mesh that could have a small
            // one. If virtual space runs out, a whole block is allowed again.
            o.run.kind == kind && o.run.units <= units && o.run.elements() >= need && o.refillable() && o.longest_empty() >= need
        };
        let least = self.space(kind).open.iter_mut().filter(fits).min_by_key(|o| o.backed());
        let Some(open) = least else { return false };
        open.change = Some(Change::Fill);
        let (run, holes) = (open.run, open.holes.clone());
        self.memory.fill(run, holes);
        true
    }

    /// A run has gone back to the driver. Shorten only the longer pause
    /// after a refusal, leaving the normal copy rate unchanged.
    pub(super) fn room_returned(&mut self, now: Instant) {
        if self.pressure() >= 2
            && let Squeeze::Rest(next) = &mut self.squeeze
        {
            *next = (*next).min(now + EVERY);
        }
    }

    /// The driver has answered for it: `given` or not. The bytes that came.
    pub(super) fn filled(&mut self, run: Run, given: bool) -> u64 {
        let Some(open) = self.space(run.kind).find(run) else { return 0 };
        open.change = None;
        if given { bytes_of(&open.hold(Vec::new())) } else { 0 }
    }

    /// The runs where the next meshes go: while some arrive, those with the
    /// least to give back, as many as the room ahead takes. (Squeezed, they
    /// would need their memory again at once.)
    fn spared(&self, kind: Kind, now: Instant) -> Vec<Run> {
        if !self.arriving(kind, now) || self.ahead(kind) == 0 {
            return Vec::new();
        }
        let mut with: Vec<&Open> = self.of(kind).open.iter().filter(|o| o.run.kind == kind && o.room() > 0).collect();
        with.sort_by_key(|open| open.run.elements() - open.ranges.used());
        let (mut room, ahead) = (0, self.ahead(kind));
        let needed = |open: &&Open| {
            let short = room < ahead;
            room += u64::from(open.room());
            short
        };
        with.into_iter().take_while(needed).map(|open| open.run).collect()
    }

    /// Asks for the next squeeze, when it is time for one and some runs are
    /// worth it: those that give back the most for each byte copied.
    pub(super) fn squeeze(&mut self, now: Instant) {
        let short = self.squeezes_from.is_some_and(|from| self.pressure() >= from);
        if !(short && matches!(self.squeeze, Squeeze::Rest(next) if now >= next)) {
            return;
        }
        self.squeeze = Squeeze::Rest(now + EVERY);
        let mut worth = Vec::new();
        for kind in Kind::ALL {
            let spared = self.spared(kind, now);
            for open in self.of(kind).open.iter().filter(|o| o.run.kind == kind) {
                if open.change.is_some() || open.used() == 0 || spared.contains(&open.run) {
                    continue;
                }
                let holes = open.empty_pages();
                let kept = open.run.bytes() - bytes_of(&holes);
                let lost = open.backed() - kept;
                if lost >= LOST_LEAST && lost * LOST_PART >= open.backed() {
                    worth.push((open.run, holes, kept, lost));
                }
            }
        }
        worth.sort_by_key(|&(_, _, kept, lost)| Reverse(lost * 1024 / kept));
        // The driver stops at the first refusal. On a tight card start
        // with the smallest copy so a larger one cannot block it forever.
        if self.pressure() >= 2
            && let Some((at, _)) = worth.iter().enumerate().min_by_key(|(_, (_, _, kept, _))| *kept)
        {
            worth[..=at].rotate_right(1);
        }
        let mut copied = 0;
        let (mut moving, mut asked) = (Vec::new(), Vec::new());
        for (run, holes, size, _) in worth {
            if moving.len() == RUNS_AT_ONCE {
                break;
            }
            if copied > 0 && copied + size > AT_ONCE {
                continue;
            }
            let Some(open) = self.space(run.kind).find(run) else { continue };
            copied += size;
            open.change = Some(Change::Squeeze);
            let kept = open.without(&holes);
            let before = open.hold(holes.clone());
            moving.push(Moving {
                run,
                kept: kept.clone(),
                before,
            });
            asked.push(Squeezed { run, kept, holes });
        }
        if !asked.is_empty() {
            self.squeezed_at = now;
            self.squeeze = Squeeze::Asked(moving);
            self.memory.squeeze(asked);
        } else {
            self.release_ahead = false;
        }
    }

    /// The memory of these runs is there. That of the others asked for did not
    /// come: they stay as they were.
    pub(super) fn squeezed(&mut self, done: &[Run], now: Instant) {
        let Squeeze::Asked(runs) = std::mem::replace(&mut self.squeeze, Squeeze::Rest(now + AGAIN)) else {
            debug_assert!(false, "no squeeze was asked for");
            return;
        };
        let (moved, left): (Vec<_>, Vec<_>) = runs.into_iter().partition(|m| done.contains(&m.run));
        for Moving { run, before, .. } in left {
            if let Some(open) = self.space(run.kind).find(run) {
                open.hold(before);
                open.change = None;
            }
        }
        if moved.is_empty() {
            self.count.stalled += 1;
            // Give up the advance reservation only for a substantial
            // backlog. During the initial load most bytes are still used.
            self.release_ahead = self.bytes().saturating_sub(self.used_bytes()) >= 2 * AT_ONCE;
        } else {
            let more: u64 = moved.iter().map(|m| bytes_of(&m.kept)).sum();
            self.bytes += more;
            self.grown += more;
            self.squeeze = Squeeze::Ready(moved);
        }
    }

    /// At the end of a frame, after [`Self::end_frame`]: what it copies from
    /// its buffers to the others, at the same places, to use those from then
    /// on.
    pub fn go_over(&mut self) -> Option<Vec<Part>> {
        if !matches!(self.squeeze, Squeeze::Ready(_)) {
            return None;
        }
        let Squeeze::Ready(runs) = std::mem::replace(&mut self.squeeze, Squeeze::Over(Vec::new())) else {
            unreachable!("just seen");
        };
        let parts = runs.iter().flat_map(|m| m.kept.iter().copied()).collect();
        self.squeeze = Squeeze::Over(runs);
        Some(parts)
    }

    /// Both sets of buffers have the same behind them again: what the runs had
    /// before went back.
    pub(super) fn settled(&mut self, now: Instant) {
        let Squeeze::Over(runs) = std::mem::replace(&mut self.squeeze, Squeeze::Rest(now)) else {
            debug_assert!(false, "no frame went over");
            return;
        };
        self.count.times += 1;
        self.release_ahead = false;
        for Moving { run, kept, before } in runs {
            let had = run.bytes() - bytes_of(&before);
            self.bytes -= had;
            self.count.from += had;
            self.count.to += bytes_of(&kept);
            if let Some(open) = self.space(run.kind).find(run) {
                open.change = None;
            }
        }
        // Catch up after many meshes leave together. Keep the same limit
        // per frame and count only the gap after the old backing has gone.
        let many = self.pressure() >= 2 && self.bytes().saturating_sub(self.used_bytes()) >= 4 * AT_ONCE;
        let interval = if many { EVERY / 2 } else { EVERY };
        self.squeeze = Squeeze::Rest((self.squeezed_at + interval).max(now + interval / 2));
    }
}
