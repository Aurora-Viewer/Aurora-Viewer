//! A block that another decoder has begun: the witness, stopped anywhere, and what it knows then in the words of [`OpenBlock`].

use crate::block::Job;
use crate::single::OpenBlock;
use crate::single::coder::{Coder, FULL, Registers, Source};
use crate::single::passes::{FIRST_PASS, REFINEMENT};
use crate::single::tables::{States, state_word};
use crate::single::tile::{ACROSS, FIRST_COLUMN, LAST_COLUMN, Stripe};
use crate::witness::blocks::{Block, Dice};
use crate::witness::{Samples, arithmetic, begin, place};

pub struct Begun<'a> {
    pub block: &'a Block,
    /// The pass that is next or under way, counted as in `passes`, and the tile that it goes on with, counted 8 a stripe.
    pub next: usize,
    pub tile: usize,
    samples: Samples,
    arithmetic: arithmetic::Decoder<'a>,
}

impl<'a> Begun<'a> {
    /// After so many whole passes, and the tiles before `tile` in the next one.
    pub fn new(block: &'a Block, passes: u32, tile: usize) -> Self {
        let w = usize::from(block.w);
        let (samples, arithmetic) = begin(block, passes, tile / 8 * w + (8 * (tile % 8)).min(w));
        Begun {
            block,
            next: FIRST_PASS + passes as usize,
            tile,
            samples,
            arithmetic,
        }
    }

    /// Anywhere: before the first pass, after the last one, between two others or in the middle of one. (A refinement has no such middle:
    /// the machines never leave a block there.)
    pub fn anywhere(block: &'a Block, dice: &mut Dice) -> Self {
        let passes = dice.below(usize::from(block.passes) + 1);
        let whole = passes == usize::from(block.passes) || (FIRST_PASS + passes) % 3 == REFINEMENT || dice.one_in(4);
        let tiles = 8 * usize::from(block.h).div_ceil(4);
        Begun::new(block, passes as u32, if whole { 0 } else { dice.below(tiles + 1) })
    }

    /// What `Feed::resume` asks for.
    pub fn open(&self, to: &mut OpenBlock) -> usize {
        let Begun {
            block,
            next,
            tile,
            samples,
            arithmetic,
        } = self;
        let (w, h) = (usize::from(block.w), usize::from(block.h));
        to.stream.read(&block.data);
        to.clear(w, h);
        (to.first_tile, to.broken) = (*tile, arithmetic.outside);
        // a late carry counts once the first bit after it is in
        to.carries = to.stream.late.iter().take_while(|late| **late < arithmetic.taken).count();
        let begun = (next + usize::from(*tile > 0)).div_ceil(3);
        for plane in 0..begun {
            to.clear_plane(plane);
        }
        for y in 0..h {
            for x in 0..w {
                let (i, at) = (place(x, y), Stripe::new(y / 4).tile(x / 8));
                let sample = 1 << (6 * (x % 8 + 1) + y % 4 + 1);
                if samples.visited[i] {
                    to.visited[at] |= sample;
                }
                if samples.significant[i] == 0 {
                    continue;
                }
                to.significant[at] |= sample;
                if samples.negative[i] == 1 {
                    to.negative[at] |= sample;
                }
                if samples.refined[i] {
                    to.refined[at] |= sample;
                }
                for (plane, bits) in to.magnitude[..begun].iter_mut().enumerate() {
                    if samples.magnitude[i] >> (usize::from(block.planes) - 1 - plane) & 1 == 1 {
                        bits[at] |= sample;
                    }
                }
            }
        }
        // the columns beside each tile
        for stripe in 0..to.stripes {
            for tile in 0..to.tiles {
                let at = Stripe::new(stripe).tile(tile);
                for words in [&mut to.significant, &mut to.negative] {
                    let word = words[at];
                    words[at.right()] |= (word & LAST_COLUMN) >> ACROSS;
                    words[at.left()] |= (word & FIRST_COLUMN) << ACROSS;
                }
            }
        }
        let contexts = arithmetic
            .contexts
            .map(|context| state_word(2 * usize::from(context.index) + context.mps as usize, 0));
        to.states = States::of(contexts);
        // (a code that is outside is nowhere: any place will do, since the block will be decoded again)
        let code = if arithmetic.outside { 0 } else { arithmetic.c >> 16 };
        to.coder = Coder {
            registers: Registers {
                interval: arithmetic.a.into(),
                code: !u64::from(code),
                scale: FULL,
            },
            source: Source {
                taken: arithmetic.taken,
                late: to.stream.late[to.carries],
                end: to.stream.len(),
                bits: to.stream.bits.as_ptr(),
            },
        };
        *next
    }

    /// Its job, for a feed that has a cell for it, or that will give one.
    pub fn job(&self, out: *mut crate::block::Cell) -> Job<'a> {
        self.block.job(out)
    }
}
