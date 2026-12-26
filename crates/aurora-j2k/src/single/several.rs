//! Several blocks open at the same time on one thread, for the sake of their refinement passes. Each goes on by itself, one pass after the
//! other, up to its next refinement, which is only laid out; those wait for each other, and go through the lanes together.

use super::functions::ThreeSteps;
use super::lanes::{LANES, Lanes};
use super::open_block::OpenBlock;
use super::passes::{FIRST_PASS, REFINEMENT};
use super::{Decoder, finish, open_next, pass};
use crate::block::{Feed, Job};
use std::collections::VecDeque;

/// Blocks open at most.
const OPEN: usize = LANES;
/// A refinement of fewer decisions than that is not worth the way to the lanes and back.
const SHORT: usize = 64;

/// The memory of several blocks.
pub struct Several {
    lanes: Box<Lanes>,
    /// The places for blocks. One is known by its number everywhere else.
    blocks: Vec<Box<OpenBlock>>,
    /// Blocks laid out that no lane has taken yet, and blocks whose refinement is decoded.
    waiting: VecDeque<usize>,
    back: Vec<usize>,
}

impl Several {
    fn new() -> Box<Several> {
        Box::new(Several {
            lanes: Lanes::new(),
            blocks: (0..OPEN).map(|_| OpenBlock::new()).collect(),
            waiting: VecDeque::with_capacity(OPEN),
            back: Vec::with_capacity(OPEN),
        })
    }
}

/// What is in a place: the job, the number that the feed knows it by, and its next pass, counted as in `passes`.
struct Open<'a> {
    tag: u32,
    job: Job<'a>,
    next: usize,
}

impl Decoder {
    /// [`Decoder::feed`], for a processor that has the `steps` of a refinement for several blocks.
    ///
    /// # Safety
    /// That of `feed`; this processor runs the steps.
    pub(super) unsafe fn feed_several<'a>(&mut self, steps: ThreeSteps, feed: &mut dyn Feed<'a>) {
        // Put back only when all is over: after a panic of the feed's, blocks are left in the lanes, and the next call starts with new
        // ones.
        let mut several = self.several.take().unwrap_or_else(Several::new);
        let Several {
            lanes,
            blocks,
            waiting,
            back,
        } = &mut *several;
        let mut open = [const { None::<Open> }; OPEN];
        let mut free: Vec<usize> = (0..OPEN).collect();
        loop {
            // those that come back from the lanes go on
            while let Some(place) = back.pop() {
                let (block, Some(of)) = (&mut *blocks[place], &mut open[place]) else {
                    unreachable!("an open block")
                };
                // SAFETY: asked of the caller.
                let over = unsafe {
                    (steps.put_back)(block, of.next / 3);
                    of.next += 1;
                    self.go_on(steps, block, of, feed)
                };
                if let Some(map) = over {
                    feed.done(of.tag, map);
                    open[place] = None;
                    free.push(place);
                } else {
                    waiting.push_back(place);
                }
            }
            // new ones take the free places
            while let Some(&place) = free.last() {
                let block = &mut *blocks[place];
                let Some((tag, job, next)) = open_next(block, feed) else { break };
                let mut of = Open { tag, job, next };
                // SAFETY: asked of the caller.
                if let Some(map) = unsafe { self.go_on(steps, block, &mut of, feed) } {
                    feed.done(tag, map);
                    continue;
                }
                open[place] = Some(of);
                free.pop();
                waiting.push_back(place);
            }
            if waiting.is_empty() && lanes.idle() {
                break;
            }
            // SAFETY: this processor runs the function; the blocks that wait are laid out, and those in the lanes wait there for this call.
            unsafe { (steps.refine)(lanes, &mut self.desk, blocks, waiting, back) }
        }
        self.several = Some(several);
    }

    /// A block goes on, up to its next refinement, which is laid out, or to its end: its samples are written, and here is their map.
    ///
    /// # Safety
    /// That of `feed_several`.
    #[inline(always)]
    unsafe fn go_on(&mut self, steps: ThreeSteps, block: &mut OpenBlock, of: &mut Open, feed: &mut dyn Feed) -> Option<u64> {
        let Decoder { functions, desk, .. } = self;
        desk.take(block);
        // SAFETY: this processor runs the functions, and the block has the desk to itself until it leaves it; the rest is asked of the
        // caller.
        unsafe {
            while of.next < FIRST_PASS + usize::from(of.job.passes) {
                if of.next % 3 == REFINEMENT {
                    (steps.lay_out)(desk, block);
                    if block.refinement.count >= SHORT {
                        desk.leave(block);
                        return None;
                    }
                    (steps.decode)(desk, block);
                    (steps.put_back)(block, of.next / 3);
                } else {
                    pass(functions, desk, block, of.job.band, of.next);
                }
                of.next += 1;
            }
            if of.job.out.is_null() {
                of.job.out = feed.cell(of.tag);
            }
            Some(finish(functions, desk, block, &of.job))
        }
    }
}
