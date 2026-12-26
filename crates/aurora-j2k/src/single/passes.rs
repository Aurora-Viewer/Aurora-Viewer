//! The three coding passes of annex D, whatever the processor. What each kind does its own way is behind [`Operations`].
//!
//! The passes of a block are counted from 2, as if its first plane had all three: number `i` is on the plane `i / 3`, 0 being the first one
//! decoded, and its kind is `i % 3`.

use super::coder::{FULL, Registers};
use super::open_block::{Desk, OpenBlock};
use super::portable;
use super::tables::{AGAIN, ALONE, Context, DECISION, FIRST, RUN, UNIFORM};
use super::tile::{ACROSS, AHEAD, BOTTOM_LINE, FIRST_COLUMN, LAST_COLUMN, Place, Stripe, TOP_LINE, around, columns};
use std::hint::select_unpredictable;
use std::marker::PhantomData;

/// The number of the first pass of a block.
pub const FIRST_PASS: usize = 2;
/// The kinds of pass, in the order of a plane.
pub const SIGNIFICANCE: usize = 0;
pub const REFINEMENT: usize = 1;
pub const CLEANUP: usize = 2;

/// What each kind of processor does its own way.
pub trait Operations: Sized {
    /// One decision of the context whose state word is `state`, which becomes the next one; the answer is in the bit [`DECISION`]. New bits
    /// of the segment are due when `scale` ends above [`FULL`].
    ///
    /// # Safety
    /// The processor has the instructions that these operations are made of.
    unsafe fn step(registers: &mut Registers, desk: &Desk, state: &mut u64) -> u64;

    /// The tiles of a stripe where a sample that is not significant has a significant neighbour, a bit each. The borders of its words
    /// `significant` and `negative` are brought up to date with the stripes above and below.
    ///
    /// # Safety
    /// That of `step`.
    #[inline(always)]
    unsafe fn near(block: &mut OpenBlock, stripe: Stripe) -> u32 {
        portable::near(block, stripe)
    }

    /// The tiles of a stripe that have something left for the clean-up, and what, in [`Left`]. The borders are brought up to date here
    /// too, and the samples visited are forgotten.
    ///
    /// # Safety
    /// That of `step`.
    #[inline(always)]
    unsafe fn left(block: &mut OpenBlock, stripe: Stripe, left: &mut Left) -> u32 {
        portable::what_is_left(block, stripe, left)
    }
}

/// What a stripe has left for its clean-up, tile by tile, and an empty tile past the last one.
#[derive(Default)]
pub struct Left {
    /// A bit for each sample to code; but a single one, that of its first row, for a column that is told as a whole (D.3.4): four samples
    /// that are not significant, nor any of their neighbours.
    pub items: [u64; 9],
    /// The bits of these columns alone.
    pub whole: [u64; 9],
}

/// An arithmetic decoder, held in registers for the length of a pass, on the processor that it runs on.
pub trait Arithmetic {
    /// `Operations::step`, new bits included.
    fn step(&mut self, desk: &mut Desk, block: &mut OpenBlock, state: &mut u64) -> u64;
    /// How much the interval may lose, in units of Qe, without being renormalised nor reaching the code.
    fn room(&self) -> u64;
    /// Takes as much off it: decisions that all gave the likely symbol and changed nothing else.
    fn shrink(&mut self, units: u64);
    /// `Operations::near`
    fn near(&self, block: &mut OpenBlock, stripe: Stripe) -> u32;
    /// `Operations::left`
    fn left(&self, block: &mut OpenBlock, stripe: Stripe, left: &mut Left) -> u32;

    /// One decision of a context.
    #[inline(always)]
    fn decide(&mut self, desk: &mut Desk, block: &mut OpenBlock, context: Context) -> u64 {
        let mut state = desk.states[context];
        let decision = self.step(desk, block, &mut state);
        desk.states[context] = state;
        decision
    }

    /// Decides the samples of `left`, brought down to bit 0, until one of them becomes significant: its place. None of them does when it
    /// gives `None`. Those that it has decided are no longer in `left`.
    #[inline(always)]
    fn first_one<const BAND: usize>(&mut self, desk: &mut Desk, block: &mut OpenBlock, significant: u64, left: &mut u64) -> Option<u32> {
        while *left != 0 {
            let at = left.trailing_zeros();
            *left &= *left - 1;
            let context = desk.windows.zero::<BAND>(significant, at);
            if self.decide(desk, block, context) & DECISION != 0 {
                return Some(at);
            }
        }
        None
    }

    /// Up to `count` decisions of [`RUN`], 64 at most, as long as they are zeros: the place of the first one, or `count`. Those that change
    /// nothing but the interval are taken together, their number being a quotient: a dozen columns or more are often told at once.
    #[inline(always)]
    fn zeros(&mut self, desk: &mut Desk, block: &mut OpenBlock, count: u64) -> u64 {
        let mut left = count;
        loop {
            let state = desk.states[RUN];
            if state & 1 == 0 {
                let (room, qe) = (self.room(), state >> 48);
                let free = if left * qe <= room {
                    left
                } else {
                    (room * u64::from(desk.inverses[(state & 127) as usize])) >> 32
                };
                self.shrink(free * qe);
                left -= free;
                if left == 0 {
                    return count;
                }
            }
            left -= 1;
            if self.decide(desk, block, RUN) & DECISION != 0 {
                return count - left - 1;
            }
            if left == 0 {
                return count;
            }
        }
    }
}

/// The arithmetic decoder of every processor: that of `coder`, its registers taken from the desk and its source left there.
pub struct Floating<P: Operations>(pub Registers, PhantomData<P>);

impl<P: Operations> Floating<P> {
    /// # Safety
    /// The processor has the instructions that `P` wants, and the desk has the decoder of the block that every call will be given.
    #[inline(always)]
    pub unsafe fn take(desk: &Desk) -> Self {
        Floating(desk.coder.registers, PhantomData)
    }

    #[inline(always)]
    pub fn leave(self, desk: &mut Desk) {
        desk.coder.registers = self.0;
    }
}

impl<P: Operations> Arithmetic for Floating<P> {
    #[inline(always)]
    fn step(&mut self, desk: &mut Desk, block: &mut OpenBlock, state: &mut u64) -> u64 {
        // SAFETY: asked of whoever made `self`.
        let decision = unsafe { P::step(&mut self.0, desk, state) };
        if self.0.scale > FULL {
            // SAFETY: the same.
            unsafe { self.0.refill(&mut desk.coder.source, block) }
        }
        decision
    }

    #[inline(always)]
    fn room(&self) -> u64 {
        // A may go down to its top bit alone, and V up to -1
        let Registers { interval, code, scale } = self.0;
        (interval - (1 << (63 - scale))).min(!code) >> (48 - scale)
    }

    #[inline(always)]
    fn shrink(&mut self, units: u64) {
        let units = units << (48 - self.0.scale);
        self.0.interval -= units;
        self.0.code = self.0.code.wrapping_add(units);
    }

    #[inline(always)]
    fn near(&self, block: &mut OpenBlock, stripe: Stripe) -> u32 {
        // SAFETY: asked of whoever made `self`.
        unsafe { P::near(block, stripe) }
    }

    #[inline(always)]
    fn left(&self, block: &mut OpenBlock, stripe: Stripe, left: &mut Left) -> u32 {
        // SAFETY: the same.
        unsafe { P::left(block, stripe, left) }
    }
}

/// A pass of the block that has the desk, for a kind of processor to compile with its instructions.
///
/// # Safety
/// The processor has the instructions that `P` wants.
#[inline(always)]
pub unsafe fn pass<P: Operations, const BAND: usize, const KIND: usize>(desk: &mut Desk, block: &mut OpenBlock, plane: usize) {
    // SAFETY: asked of the caller; the desk has the decoder of the block.
    let mut coder = unsafe { Floating::<P>::take(desk) };
    match KIND {
        SIGNIFICANCE => significance::<_, BAND>(&mut coder, desk, block, plane),
        REFINEMENT => refinement(&mut coder, desk, block, plane),
        _ => cleanup::<_, BAND>(&mut coder, desk, block, plane),
    }
    coder.leave(desk);
}

/// Bit 7 of a tile, its first sample. Inside a tile, a sample is told by its distance to this one.
const SAMPLE: u32 = 7;
const FIRST_SAMPLE: u64 = 1 << SAMPLE;

/// Significance propagation: the samples that have a significant neighbour, those that become significant on the way included.
#[inline(always)]
pub fn significance<A: Arithmetic, const BAND: usize>(coder: &mut A, desk: &mut Desk, block: &mut OpenBlock, plane: usize) {
    let first = std::mem::take(&mut block.first_tile);
    // in the stripe that it begins with, only the tiles from there on
    let mut to_see = !0 << (first % 8);
    for stripe in (first / 8..block.stripes).map(Stripe::new) {
        let mut tiles = coder.near(block, stripe) & std::mem::replace(&mut to_see, !0);
        while tiles != 0 {
            let tile = tiles.trailing_zeros() as usize;
            tiles &= tiles - 1;
            let i = stripe.tile(tile);
            let before = block.significant[i];
            let (mut significant, mut negative) = (before, block.negative[i]);
            let free = block.valid[i] & !before;
            let near = around(before) & free;
            let (mut left, may_come) = (near >> SAMPLE, free >> SAMPLE);
            // (nothing, when the tile before has told of this one for samples that are significant already, or that the block does not
            // have)
            if left == 0 {
                continue;
            }
            while let Some(at) = coder.first_one::<BAND>(desk, block, significant, &mut left) {
                let (context, flip) = desk.windows.sign(significant, negative, at);
                significant |= FIRST_SAMPLE << at;
                left |= AHEAD << at & may_come;
                let sign = coder.decide(desk, block, context);
                negative |= ((sign ^ flip) & DECISION) << at;
            }
            let new = significant ^ before;
            block.visited[i] = near | (new << 1 | new << 5 | new << 6 | new << 7) & free;
            block.magnitude[plane][i] |= new;
            put_back(block, i, significant, negative);
            // a new one in the last column: the next tile, if there is one, has something to do
            tiles |= u32::from(new & LAST_COLUMN != 0) << (tile + 1) & 0xFF;
        }
    }
}

/// The words of a tile that is done, and its outer columns in the borders of the tiles beside it.
#[inline(always)]
fn put_back(block: &mut OpenBlock, i: Place, significant: u64, negative: u64) {
    for (tiles, word) in [(&mut block.significant, significant), (&mut block.negative, negative)] {
        tiles[i] = word;
        tiles[i.right()] |= (word & LAST_COLUMN) >> ACROSS;
        tiles[i.left()] |= (word & FIRST_COLUMN) << ACROSS;
    }
}

/// Magnitude refinement, sample after sample. Nearly all its decisions have the contexts [`AGAIN`] and [`FIRST`], in no foreseeable order:
/// their two states stay in registers, and in the tiles that have no other nothing branches on which one is used.
#[inline(always)]
pub fn refinement<A: Arithmetic>(coder: &mut A, desk: &mut Desk, block: &mut OpenBlock, plane: usize) {
    let (mut again, mut first) = (desk.states[AGAIN], desk.states[FIRST]);
    for stripe in 0..block.stripes {
        for tile in 0..block.tiles {
            let i = Stripe::new(stripe).tile(tile);
            let (significant, mut left) = to_refine(block, i);
            if left == 0 {
                continue;
            }
            let new = left & !block.refined[i];
            block.refined[i] |= left;
            let alone = new & !touching(significant);
            let mut ones = 0;
            if alone == 0 {
                while left != 0 {
                    let sample = left.isolate_lowest_one();
                    left ^= sample;
                    let is_new = new & sample != 0;
                    let mut state = select_unpredictable(is_new, first, again);
                    let decision = coder.step(desk, block, &mut state);
                    again = select_unpredictable(is_new, again, state);
                    first = select_unpredictable(is_new, state, first);
                    ones |= select_unpredictable(decision & DECISION == 0, 0, sample);
                }
            } else {
                let mut states = [again, first, desk.states[ALONE]];
                while left != 0 {
                    let sample = left.isolate_lowest_one();
                    left ^= sample;
                    let context = usize::from(new & sample != 0) + usize::from(alone & sample != 0);
                    let decision = coder.step(desk, block, &mut states[context]);
                    ones |= if decision & DECISION != 0 { sample } else { 0 };
                }
                (again, first, desk.states[ALONE]) = (states[0], states[1], states[2]);
            }
            block.magnitude[plane][i] |= ones;
        }
    }
    (desk.states[AGAIN], desk.states[FIRST]) = (again, first);
}

/// The significant samples of a tile with the rows above and below it, and those that a refinement pass has to refine: significant before
/// the plane began.
#[inline(always)]
pub fn to_refine(block: &OpenBlock, i: Place) -> (u64, u64) {
    let all = &block.significant;
    let significant = all[i] | (all[i.above()] & BOTTOM_LINE) >> 4 | (all[i.below()] & TOP_LINE) << 4;
    (significant, significant & block.valid[i] & !block.visited[i])
}

/// The samples that have a neighbour among `significant`.
#[inline(always)]
pub fn touching(significant: u64) -> u64 {
    let column = significant | significant << 1 | significant >> 1;
    significant << 1 | significant >> 1 | column << 6 | column >> 6
}

/// Clean-up: what the two others have left. The columns that are told as a whole are decoded many at a time, across the tiles: only when
/// one of them turns out not to be empty does the pass come back to it.
#[inline(always)]
pub fn cleanup<A: Arithmetic, const BAND: usize>(coder: &mut A, desk: &mut Desk, block: &mut OpenBlock, plane: usize) {
    let mut left = Left::default();
    let first = std::mem::take(&mut block.first_tile);
    // in the stripe that it begins with, only the tiles from there on
    let mut to_see = !0 << (first % 8);
    for stripe in (first / 8..block.stripes).map(Stripe::new) {
        let all = coder.left(block, stripe, &mut left) & std::mem::replace(&mut to_see, !0);
        // tiles still to come
        let mut tiles = all;
        // whole columns passed over and not decoded yet: how many, from which ones of which tile on
        let (mut waiting, mut from_tile, mut from) = (0, 0, 0);
        // the tile under way: its number, what is left of its items and of its whole columns, its samples
        let (mut tile, mut items, mut whole) = (0, 0, 0);
        let (mut significant, mut negative) = (0, 0);
        // the samples to code before its next whole column, brought down to bit 0
        let mut samples = 0u64;
        'stripe: loop {
            // the place, less `SAMPLE`, of a sample that becomes significant
            let at;
            'found: {
                if samples == 0 {
                    // on to the next samples, over the whole columns on the way
                    loop {
                        if items == 0 {
                            if tiles == 0 {
                                break;
                            }
                            tile = tiles.trailing_zeros() as usize % 8;
                            tiles &= tiles - 1;
                            (items, whole) = (left.items[tile], left.whole[tile]);
                            if items == whole {
                                if waiting == 0 {
                                    (from_tile, from) = (tile, whole);
                                }
                                waiting += u64::from(whole.count_ones());
                                items = 0;
                                continue;
                            }
                            (significant, negative) = (block.significant[stripe.tile(tile)], block.negative[stripe.tile(tile)]);
                        }
                        let coded = items & !whole;
                        let before = items & whole & coded.wrapping_sub(1) & !coded;
                        if before != 0 {
                            if waiting == 0 {
                                (from_tile, from) = (tile, items & whole);
                            }
                            waiting += u64::from(before.count_ones());
                            items ^= before;
                            if items == 0 {
                                continue;
                            }
                        }
                        let next = items & whole;
                        samples = items & next.isolate_lowest_one().wrapping_sub(1);
                        items ^= samples;
                        samples >>= SAMPLE;
                        break;
                    }
                    if waiting != 0 {
                        let mut empty = coder.zeros(desk, block, waiting);
                        if empty < waiting {
                            // back to the column after so many: one of its samples becomes significant
                            waiting = 0;
                            loop {
                                let here = u64::from(from.count_ones());
                                if empty < here {
                                    break;
                                }
                                empty -= here;
                                from_tile += 1;
                                from = left.whole[from_tile];
                            }
                            let column = nth_column(from, empty);
                            tile = from_tile % 8;
                            tiles = all & !((2 << tile) - 1);
                            (significant, negative) = (block.significant[stripe.tile(tile)], block.negative[stripe.tile(tile)]);
                            let later = !((column << 6) - 1);
                            (items, whole) = (left.items[tile] & later, left.whole[tile] & later);
                            let high = coder.decide(desk, block, UNIFORM) >> 6 & 2;
                            let row = high | coder.decide(desk, block, UNIFORM) >> 7 & 1;
                            at = column.trailing_zeros() + row as u32 - SAMPLE;
                            // the samples below it are coded one by one
                            samples = ((column * 15) >> SAMPLE) & (!1 << at);
                            break 'found;
                        }
                        waiting = 0;
                    }
                    if samples == 0 {
                        break 'stripe;
                    }
                }
                let Some(one) = coder.first_one::<BAND>(desk, block, significant, &mut samples) else {
                    continue 'stripe;
                };
                at = one;
            }
            let i = stripe.tile(tile);
            let (context, flip) = desk.windows.sign(significant, negative, at);
            let sample = FIRST_SAMPLE << at;
            significant |= sample;
            let sign = coder.decide(desk, block, context);
            negative |= ((sign ^ flip) & DECISION) << at;
            block.significant[i] = significant;
            block.negative[i] = negative;
            block.magnitude[plane][i] |= sample;
            block.significant[i.left()] |= (significant & FIRST_COLUMN) << ACROSS;
            block.negative[i.left()] |= (negative & FIRST_COLUMN) << ACROSS;
            // the next column has a neighbour now: if it was to be told as a whole, its samples are coded one by one
            let next = items & whole & (0b1111 << 3 << SAMPLE) << at;
            if next != 0 {
                items ^= next;
                whole ^= next;
                samples |= (next * 15) >> SAMPLE;
                left.whole[tile] ^= next;
                left.items[tile] += next * 14;
            }
            if at >= LAST {
                block.significant[i.right()] |= (significant & LAST_COLUMN) >> ACROSS;
                block.negative[i.right()] |= (negative & LAST_COLUMN) >> ACROSS;
                let next = left.whole[tile + 1] & FIRST_SAMPLE;
                left.whole[tile + 1] ^= next;
                left.items[tile + 1] += next * 14;
            }
        }
    }
}

/// The distance from the first sample of a tile to the first one of its last column.
const LAST: u32 = ACROSS - 6;

/// The column of number `n` in a set of columns, each told by the bit of its first row.
#[inline(always)]
fn nth_column(set: u64, n: u64) -> u64 {
    const EACH: u64 = columns(1, 8);
    // in the six bits of each column, how many of the set there are up to it
    let up_to = (set >> 1).wrapping_mul(EACH >> 6) & (EACH * 63);
    // the first one with more than `n`: with 31 - n added, they reach bit 5
    let more = (up_to + EACH * (31 - n)) & (EACH * 32);
    more.isolate_lowest_one() >> 4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_is_found_by_its_number_in_every_set() {
        for set in 1..256u64 {
            let set: u64 = (0..8).filter(|c| set >> c & 1 == 1).map(|c| FIRST_SAMPLE << (6 * c)).sum();
            let mut left = set;
            for n in 0..u64::from(set.count_ones()) {
                assert_eq!(nth_column(set, n), left.isolate_lowest_one(), "{n} of {set:x}");
                left &= left - 1;
            }
        }
    }
}
