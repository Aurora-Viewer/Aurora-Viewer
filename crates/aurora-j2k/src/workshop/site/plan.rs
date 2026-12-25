//! In which order the blocks of a texture start, and who takes the next one.
//!
//! A texture that one worker has for itself starts them as they come in the file. On the board each block starts at the *hour* that makes
//! it end with the last ones of its strip: a long one before the short ones of the strips before it, and of the textures before. In this
//! way the samples of a strip do not wait for its longest block, out of the caches meanwhile. The hours are bytes of blocks that all the
//! workers have decoded together: a strip is due when its own are over, and a block takes as many times its length as there are blocks open
//! at a time.

use super::super::machines::Load;
use crate::bands::Strip;
use crate::memory::{List, Plain};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering::Relaxed};

struct Start {
    hour: i64,
    block: u32,
    /// Bytes of the blocks that start with it or later.
    left: usize,
}

// SAFETY: numbers.
unsafe impl Plain for Start {}

#[derive(Default)]
pub struct Plan {
    /// What each block costs, in coded bytes.
    costs: Vec<u32>,
    /// On the board: the blocks by their hours, which count from there.
    order: List<Start>,
    begins: i64,
    /// The next one to start; past the last one when there is none.
    next: AtomicUsize,
}

impl Plan {
    /// Blocks that cost so much, none of them started.
    pub fn set(&mut self, costs: impl Iterator<Item = u32>) {
        self.costs.clear();
        self.costs.extend(costs);
        self.order.clear();
        *self.next.get_mut() = 0;
    }

    /// The texture goes on the board, where so many blocks are `open` at the same time, about. (Those that are started already keep their
    /// place.)
    pub fn by_hours(&mut self, strips: &[Strip], open: usize, clock: &AtomicI64) {
        self.order.clear();
        let begun = *self.next.get_mut();
        let cost = |block: usize| self.costs[block] as i64;
        let (mut first, mut due) = (0, 0);
        for strip in strips {
            let end = strip.needs.clamp(first, self.costs.len());
            due += (first.max(begun).min(end)..end).map(cost).sum::<i64>();
            for block in first..end {
                self.order.push(Start {
                    hour: due - open as i64 * cost(block),
                    block: block as u32,
                    left: 0,
                })
            }
            first = end;
        }
        if let Some(rest) = self.order.get_mut(begun..) {
            rest.sort_unstable_by_key(|start| (start.hour, start.block))
        }
        let mut left = 0;
        for start in self.order.iter_mut().rev() {
            left += self.costs[start.block as usize] as usize;
            start.left = left;
        }
        self.begins = clock.fetch_add(due, Relaxed);
    }

    pub fn has_blocks(&self) -> bool {
        self.next.load(Relaxed) < self.costs.len()
    }

    /// The hour of the next block, on the board. The end of times: there is none.
    pub fn hour(&self) -> i64 {
        self.order
            .get(self.next.load(Relaxed))
            .map_or(i64::MAX, |start| self.begins + start.hour)
    }

    /// What is not started yet.
    pub fn load(&self) -> Load {
        let next = self.next.load(Relaxed);
        let Some(rest) = self.costs.get(next..).filter(|rest| !rest.is_empty()) else {
            return Load::default();
        };
        let bytes = match self.order.get(next) {
            Some(start) => start.left,
            None => rest.iter().map(|&cost| cost as usize).sum(),
        };
        Load { blocks: rest.len(), bytes }
    }

    /// The next block, for the caller alone; and whether it is the last one.
    pub fn take(&self) -> Option<(u32, bool)> {
        // (a look first: the counter must not run away)
        if !self.has_blocks() {
            return None;
        }
        let place = self.next.fetch_add(1, Relaxed);
        if place >= self.costs.len() {
            return None;
        }
        let block = self.order.get(place).map_or(place as u32, |start| start.block);
        Some((block, place + 1 == self.costs.len()))
    }

    /// No block is started any more.
    pub fn stop(&self) {
        self.next.store(self.costs.len(), Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::witness::blocks::Dice;

    /// Strips whose blocks are over with block 3, 7 and 12.
    fn strips() -> Vec<Strip> {
        [3, 7, 12].map(|needs| Strip { needs, rows: 0..0 }).to_vec()
    }

    #[test]
    fn a_long_block_starts_before_the_short_ones_of_its_strip_and_of_the_one_before() {
        let mut plan = Plan::default();
        let costs = [10, 10, 10, 10, 900, 10, 10, 500, 10, 10, 10, 10];
        plan.set(costs.into_iter());
        assert_eq!(
            plan.load(),
            Load {
                blocks: 12,
                bytes: costs.iter().sum::<u32>() as usize
            }
        );
        let clock = AtomicI64::new(5000);
        plan.by_hours(&strips(), 4, &clock);
        assert_eq!(clock.into_inner(), 5000 + i64::from(costs.iter().sum::<u32>()));
        let mut taken = vec![];
        while plan.has_blocks() {
            let hour = plan.hour();
            let load = plan.load();
            let (block, is_last) = plan.take().expect("it has some");
            assert_eq!(is_last, load.blocks == 1);
            assert_eq!(load.bytes - plan.load().bytes, costs[block as usize] as usize);
            assert!(hour <= plan.hour(), "the hours go on");
            taken.push(block);
        }
        assert_eq!(taken[..2], [4, 7], "the two long ones");
        assert_eq!((plan.take(), plan.hour(), plan.load()), (None, i64::MAX, Load::default()));
        taken.sort_unstable();
        assert!(taken.into_iter().eq(0..12));
    }

    /// Blocks that are started before the texture goes on the board are not started again.
    #[test]
    fn every_block_starts_once() {
        let mut dice = Dice::new(9);
        for _ in 0..60 {
            let mut plan = Plan::default();
            plan.set((0..12).map(|_| dice.below(700) as u32));
            let mut taken: Vec<u32> = (0..dice.below(13)).filter_map(|_| plan.take()).map(|taken| taken.0).collect();
            plan.by_hours(&strips(), dice.below(60), &AtomicI64::new(0));
            let more = std::thread::scope(|scope| {
                let take_all = || std::iter::from_fn(|| plan.take()).collect::<Vec<_>>();
                [0; 3]
                    .map(|_| scope.spawn(take_all))
                    .map(|thread| thread.join().expect("nothing panics there"))
            });
            let more = more.concat();
            assert!(more.iter().filter(|taken| taken.1).count() <= 1);
            taken.extend(more.iter().map(|taken| taken.0));
            taken.sort_unstable();
            assert!(taken.into_iter().eq(0..12));
        }
    }

    #[test]
    fn one_that_is_given_up_starts_nothing_more() {
        let mut plan = Plan::default();
        plan.set([5; 12].into_iter());
        assert_eq!(plan.take(), Some((0, false)));
        plan.stop();
        assert_eq!((plan.has_blocks(), plan.take(), plan.load()), (false, None, Load::default()));
    }
}
