//! Which block each of the thirty-two lanes has, and when it goes on to its next pass or to another block.

use super::super::eight::UnderWay;
use super::super::registers::alone;
use super::super::{CodeString, Decisions, GROUP, NOTHING, Source};
use super::ThirtyTwoLanes;

/// With fewer blocks than this, eight at a time in plain registers are faster. (Any number from 13 to 24 does as well: measured
/// 2026-12-23.)
const LEAST: usize = 20;

/// What a lane is at.
#[derive(Clone, Copy)]
struct Lane {
    /// `None` when it has no block.
    block: Option<u32>,
    /// Passes that are over, and groups left in the next one.
    pass: usize,
    left: u32,
}

const IDLE: Lane = Lane {
    block: None,
    pass: 0,
    left: 0,
};

/// What a lane without a block codes.
static NOTHINGS: [u8; GROUP] = [NOTHING; GROUP];

/// The lanes, with the decisions and the string of each.
pub struct Lanes {
    lanes: [Lane; 32],
    decisions: [Decisions; 32],
    strings: [CodeString; 32],
}

impl Default for Lanes {
    fn default() -> Self {
        Lanes {
            lanes: [IDLE; 32],
            decisions: std::array::from_fn(|_| Decisions::default()),
            strings: std::array::from_fn(|_| CodeString::default()),
        }
    }
}

impl Lanes {
    /// Codes the blocks of `source` until it has no more and fewer than [`LEAST`] lanes are at work: gives the blocks of these, those with
    /// the most left last.
    #[inline(always)]
    pub fn run(&mut self, coder: &mut ThirtyTwoLanes, source: &mut impl Source) -> Vec<UnderWay> {
        // Nothing happens to a lane but at the end of a pass. So the groups are counted for all the lanes together, `now` of them so far: a
        // lane only has the count that its pass ends at, and the place where its decisions would have started when the count was 0.
        let (mut now, mut lists, mut ends) = (0_u32, [NOTHINGS.as_ptr(); 32], [u32::MAX; 32]);
        let mut more = true;
        loop {
            for k in 0..32 {
                // (a block whose passes have no decision is over at once)
                while more && self.lanes[k].block.is_none() {
                    more = self.take(k, coder, source);
                    (lists[k], ends[k]) = self.route(k, now);
                }
            }
            let busy = self.busy();
            if !more && (busy.count_ones() as usize) < LEAST {
                for k in ones(busy) {
                    self.lanes[k].left = ends[k] - now;
                }
                return self.leave(coder);
            }
            // until a lane can have another block
            loop {
                for k in ones(!busy) {
                    (lists[k], ends[k]) = (NOTHINGS.as_ptr().wrapping_sub(now as usize * GROUP), u32::MAX);
                }
                // SAFETY: a lane with a block has whole groups of decisions up to the end of its pass, where it has another look; one
                // without has a group to read from here on.
                let lost = unsafe { coder.code(&lists, now as usize, &mut self.strings) };
                now += 1;
                let mut free = !busy != 0 && more;
                for k in ones(lost & busy) {
                    self.code_again(k, source);
                    (ends[k], free) = (u32::MAX, true);
                }
                for k in ones(coder.due(&ends, now)) {
                    self.lanes[k].left = 0;
                    self.end_passes(k, coder, source);
                    ends[k] = now + self.lanes[k].left;
                    if self.lanes[k].block.is_none() {
                        (ends[k], free) = (u32::MAX, true);
                    }
                }
                if free {
                    break;
                }
            }
        }
    }

    /// The set of the lanes that have a block.
    fn busy(&self) -> u32 {
        let lanes = self.lanes.iter().enumerate();
        lanes.fold(0, |set, (k, lane)| set | u32::from(lane.block.is_some()) << k)
    }

    /// Where a lane's decisions would have started `now` groups ago, and the count that its pass ends at.
    fn route(&self, k: usize, now: u32) -> (*const u8, u32) {
        let (lane, decisions) = (&self.lanes[k], &self.decisions[k]);
        if lane.block.is_none() {
            return (NOTHINGS.as_ptr().wrapping_sub(now as usize * GROUP), u32::MAX);
        }
        let at = decisions.ends[lane.pass] as usize - lane.left as usize * GROUP;
        let start = decisions.all.as_ptr().wrapping_add(at).wrapping_sub(now as usize * GROUP);
        (start, now + lane.left)
    }

    /// Gives a lane the next block of `source`. `false` when there is none.
    fn take(&mut self, k: usize, coder: &mut ThirtyTwoLanes, source: &mut impl Source) -> bool {
        let decisions = &mut self.decisions[k];
        decisions.clear(GROUP);
        let Some(block) = source.next(decisions) else { return false };
        let state = source.resume(block, &mut self.strings[k]);
        coder.start(k, &state, &self.strings[k]);
        if decisions.refines(0) {
            coder.swap_refined(k);
        }
        self.lanes[k] = Lane {
            block: Some(block),
            pass: 0,
            left: decisions.ends[0] / GROUP as u32,
        };
        self.end_passes(k, coder, source);
        true
    }

    /// Closes the pass of a lane if no group of it is left, and those after it that have none. The last one closes the block.
    #[inline(always)]
    fn end_passes(&mut self, k: usize, coder: &mut ThirtyTwoLanes, source: &mut impl Source) {
        let (lane, decisions, string) = (&mut self.lanes[k], &self.decisions[k], &mut self.strings[k]);
        while let (Some(block), 0) = (lane.block, lane.left) {
            let (low, range) = coder.interval(k);
            coder.settle(k, string);
            string.end_pass(string.shifts(), low, range);
            let end = decisions.ends[lane.pass];
            // into the passes that refine samples, and out of them
            let is_last = lane.pass + 1 == decisions.passes();
            if decisions.refines(lane.pass) || !is_last && decisions.refines(lane.pass + 1) {
                coder.swap_refined(k);
            }
            if is_last {
                source.done(block, string, coder.state(k));
                *lane = IDLE;
            } else {
                lane.pass += 1;
                lane.left = (decisions.ends[lane.pass] - end) / GROUP as u32;
            }
        }
    }

    /// Codes the block of a lane that got lost from the start.
    #[cold]
    fn code_again(&mut self, k: usize, source: &mut impl Source) {
        let block = self.lanes[k].block.take().expect("only a lane with a block gets lost");
        let string = &mut self.strings[k];
        let state = source.resume(block, string);
        let state = alone(&self.decisions[k], &state, string);
        source.done(block, string, state);
    }

    /// Takes their blocks from all the lanes.
    fn leave(&mut self, coder: &mut ThirtyTwoLanes) -> Vec<UnderWay> {
        let blocks = ones(self.busy()).map(|k| {
            let Lane { block, pass, left } = std::mem::replace(&mut self.lanes[k], IDLE);
            let (decisions, mut string) = (std::mem::take(&mut self.decisions[k]), std::mem::take(&mut self.strings[k]));
            coder.settle(k, &mut string);
            if decisions.refines(pass) {
                coder.swap_refined(k);
            }
            UnderWay {
                block: block.expect("the lane is at work"),
                at: decisions.ends[pass] - left * GROUP as u32,
                decisions,
                string,
                state: coder.state(k),
                pass,
            }
        });
        let mut blocks: Vec<UnderWay> = blocks.collect();
        blocks.sort_unstable_by_key(|block| block.decisions.all.len() as u32 - block.at);
        blocks
    }
}

/// The members of a set.
fn ones(mut set: u32) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let first = (set != 0).then(|| set.trailing_zeros() as usize);
        set &= set.wrapping_sub(1);
        first
    })
}
