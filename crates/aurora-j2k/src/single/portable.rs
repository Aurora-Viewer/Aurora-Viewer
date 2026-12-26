//! For any processor: plain Rust.

use super::coder::Registers;
use super::open_block::{Desk, OpenBlock};
use super::passes::{self, Left, Operations};
use super::tile::{BOTTOM, BOTTOM_LINE, Place, Stripe, TOP_LINE, Tiles, around, columns};
use std::hint::select_unpredictable;
use std::num::NonZeroU64;

pub struct Portable;

impl Operations for Portable {
    /// Without a branch on anything that the decision is: half of them would be guessed wrong.
    #[inline(always)]
    unsafe fn step(registers: &mut Registers, desk: &Desk, state: &mut u64) -> u64 {
        let byte = (*state & 0xFF) as usize;
        let Registers {
            interval,
            code: before,
            scale,
        } = *registers;
        let qe = *state >> scale;
        let rest = interval - qe;
        let code = before.wrapping_add(qe);
        // the code is in the rest; that is the likely symbol, unless the rest is the smaller part
        let in_rest = (code as i64) < 0;
        let likely = ((code ^ rest.wrapping_sub(qe)) as i64) < 0;
        registers.interval = select_unpredictable(in_rest, rest, qe);
        registers.code = select_unpredictable(in_rest, code, before);
        let next = select_unpredictable(likely, desk.next_states[0][byte], desk.next_states[1][byte]);
        // SAFETY: neither part is ever empty: Qe is 1 at least, and 5601 at most of an interval of 8000 or more.
        registers.scale = u64::from(unsafe { NonZeroU64::new_unchecked(registers.interval) }.leading_zeros());
        *state = select_unpredictable(registers.scale == scale, *state, next);
        next
    }
}

/// The word of a tile with the rows above and below it, which is also written back.
#[inline(always)]
fn with_borders(tiles: &mut Tiles, i: Place) -> u64 {
    let word = tiles[i] | (tiles[i.above()] & BOTTOM_LINE) >> 4 | (tiles[i.below()] & TOP_LINE) << 4;
    tiles[i] = word;
    word
}

/// `Operations::near`, a tile at a time.
#[inline(always)]
pub fn near(block: &mut OpenBlock, stripe: Stripe) -> u32 {
    let mut tiles = 0;
    for tile in 0..block.tiles {
        let i = stripe.tile(tile);
        with_borders(&mut block.negative, i);
        let significant = with_borders(&mut block.significant, i);
        let near = around(significant) & !significant & block.valid[i];
        tiles |= u32::from(near != 0) << tile;
    }
    tiles
}

/// `Operations::left`, a tile at a time.
#[inline(always)]
pub fn what_is_left(block: &mut OpenBlock, stripe: Stripe, left: &mut Left) -> u32 {
    let mut tiles = 0;
    for tile in 0..block.tiles {
        let i = stripe.tile(tile);
        with_borders(&mut block.negative, i);
        let significant = with_borders(&mut block.significant, i);
        let valid = block.valid[i];
        let samples = valid & !significant & !block.visited[i];
        block.visited[i] = 0;
        // bit 5 of each column: whether something is significant in its six bits, or in those of a column beside
        let beside = significant | significant << 6 | significant >> 6;
        let touched = beside | ((beside & LOW_FIVE) + LOW_FIVE);
        // the bit of the first row of each column that is told as a whole, which has all its four rows
        let whole = ((valid & BOTTOM) << 1 & !touched) >> 4;
        let items = samples & !(whole * 15) | whole;
        (left.items[tile], left.whole[tile]) = (items, whole);
        tiles |= u32::from(items != 0) << tile;
    }
    tiles
}

/// The low five bits of each column. With them added, whatever a column holds there comes up at its bit 5, and goes no further.
pub const LOW_FIVE: u64 = columns(0b01_1111, 8);

/// A pass, on any processor.
pub fn pass<const BAND: usize, const KIND: usize>(desk: &mut Desk, block: &mut OpenBlock, plane: usize) {
    // SAFETY: `Portable` has no instruction of its own.
    unsafe { passes::pass::<Portable, BAND, KIND>(desk, block, plane) }
}
