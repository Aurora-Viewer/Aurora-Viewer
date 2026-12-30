//! A refinement pass in three steps: laid out as a list of decisions, decoded, put back in the tiles.
//!
//! Nothing becomes significant during such a pass: its samples and their contexts are known before its first decision. So all that depends
//! on the block can be done beforehand, and what is left is the same work for every block, that several of them can do side by side.
//!
//! The first and the third step are written here without PEXT and PDEP, for the processors that have none or that run them one bit at a
//! time. That is worth it for the lanes alone: when a block refines by itself, `passes::refinement` is faster on those processors.

use super::open_block::{Desk, OpenBlock};
use super::passes::{Arithmetic, to_refine, touching};
use super::tables::{AGAIN, ALONE, DECISION, FIRST};
use super::tile::Stripe;
use std::hint::select_unpredictable;

/// The pass, laid out.
#[repr(C, align(32))]
pub struct Refinement {
    /// The tiles that have something to refine: their samples, and the number of their place.
    pub set: [u64; ROOM],
    pub place: [u8; ROOM],
    pub tiles: usize,
    /// Whether the context of each decision is [`FIRST`]. It is [`AGAIN`] for the others, but for those of `alone`.
    pub first: Bits,
    /// What the decisions gave.
    pub ones: Bits,
    /// How many there are, and how many of them are done.
    pub count: usize,
    pub done: usize,
    /// The decisions whose context is [`ALONE`], in order: a quarter of a block at most, since no two of them touch.
    pub alone: [u16; 1024],
    pub alones: usize,
}

/// The 128 tiles of a block. They are written four at a time, wherever the last ones begin.
pub const ROOM: usize = 128 + 4;

/// A bit a decision, the first one lowest.
#[repr(C, align(8))]
pub struct Bits([u8; 8 * 66]);

impl Bits {
    /// The 64 bits from a byte on. There are 512 bytes for the 4096 decisions of the largest pass, and 8 bytes to read from any of them.
    #[inline(always)]
    pub fn word_at(&self, byte: usize) -> u64 {
        u64::from_le_bytes(self.0[byte..byte + 8].try_into().expect("8 bytes"))
    }
    #[inline(always)]
    pub fn set_word_at(&mut self, byte: usize, bits: u64) {
        self.0[byte..byte + 8].copy_from_slice(&bits.to_le_bytes());
    }

    /// The decisions 32 `row` to 32 `row` + 31.
    #[inline(always)]
    pub fn row(&self, row: usize) -> u32 {
        u32::from_le_bytes(self.0.as_chunks().0[row])
    }
    #[inline(always)]
    pub fn set_row(&mut self, row: usize, bits: u32) {
        self.0.as_chunks_mut().0[row] = bits.to_le_bytes();
    }

    /// The bits from number `k` on, as far as their word of 64 bits goes.
    #[inline(always)]
    pub fn since(&self, k: usize) -> u64 {
        self.word_at(k / 64 * 8) >> (k % 64)
    }
    /// Writes there; what the word had above is lost.
    #[inline(always)]
    pub fn set_since(&mut self, k: usize, bits: u64) {
        let before = if k.is_multiple_of(64) { 0 } else { self.word_at(k / 64 * 8) };
        self.set_word_at(k / 64 * 8, before | bits << (k % 64));
    }
}

impl Refinement {
    pub const NONE: Refinement = Refinement {
        set: [0; ROOM],
        place: [0; ROOM],
        tiles: 0,
        first: Bits([0; 8 * 66]),
        ones: Bits([0; 8 * 66]),
        count: 0,
        done: 0,
        alone: [0; 1024],
        alones: 0,
    };

    /// How many of `alone` come before the decisions that are left.
    pub fn alones_done(&self) -> usize {
        self.alone[..self.alones].partition_point(|k| usize::from(*k) < self.done)
    }
    /// The decision that number `n` of `alone` is, or the end of the pass past the last one.
    #[inline(always)]
    pub fn alone(&self, n: usize) -> usize {
        self.alone[..self.alones].get(n).map_or(self.count, |k| usize::from(*k))
    }
}

/// First step.
#[inline(always)]
pub fn lay_out(block: &mut OpenBlock) {
    let (mut n, mut k, mut alones) = (0, 0, 0);
    // the decisions listed that do not fill a word yet
    let mut word = 0;
    for stripe in 0..block.stripes {
        for tile in 0..block.tiles {
            let i = Stripe::new(stripe).tile(tile);
            let (significant, set) = to_refine(block, i);
            if set == 0 {
                continue;
            }
            let first = set & !block.refined[i];
            block.refined[i] |= set;
            let list = &mut block.refinement;
            let mut alone = first & !touching(significant);
            while alone != 0 {
                let before = set & (alone.isolate_lowest_one() - 1);
                list.alone[alones] = (k + before.count_ones() as usize) as u16;
                alones += 1;
                alone &= alone - 1;
            }
            (list.set[n], list.place[n]) = (set, i.number() as u8);
            n += 1;
            let (bits, count) = (squeeze(first, set), set.count_ones() as usize);
            word |= bits << (k % 64);
            list.first.set_word_at(k / 64 * 8, word);
            if k % 64 + count >= 64 {
                // what did not fit
                word = bits >> 1 >> (63 - k % 64);
                list.first.set_word_at(k / 64 * 8 + 8, word);
            }
            k += count;
        }
    }
    let list = &mut block.refinement;
    (list.tiles, list.count, list.done, list.alones) = (n, k, 0, alones);
}

/// Second step, for one block: what is left of its decisions, one after the other.
#[inline(always)]
pub fn decode<A: Arithmetic>(coder: &mut A, desk: &mut Desk, block: &mut OpenBlock) {
    let (mut again, mut first) = (desk.states[AGAIN], desk.states[FIRST]);
    let (mut k, mut n) = (block.refinement.done, block.refinement.alones_done());
    loop {
        let stop = block.refinement.alone(n);
        while k < stop {
            let count = (64 - k % 64).min(stop - k);
            let (mut is_first, mut ones) = (block.refinement.first.since(k), 0);
            for _ in 0..count {
                let now = is_first & 1 == 1;
                let mut state = select_unpredictable(now, first, again);
                let decision = coder.step(desk, block, &mut state);
                again = select_unpredictable(now, again, state);
                first = select_unpredictable(now, state, first);
                ones = ones >> 1 | (decision & DECISION) << 56;
                is_first >>= 1;
            }
            block.refinement.ones.set_since(k, ones >> (64 - count));
            k += count;
        }
        if k == block.refinement.count {
            break;
        }
        let decision = coder.decide(desk, block, ALONE);
        block.refinement.ones.set_since(k, u64::from(decision & DECISION != 0));
        (k, n) = (k + 1, n + 1);
    }
    (desk.states[AGAIN], desk.states[FIRST]) = (again, first);
}

/// Third step.
#[inline(always)]
pub fn put_back(block: &mut OpenBlock, plane: usize) {
    let list = &block.refinement;
    let mut k = 0;
    for (&set, &place) in list.set[..list.tiles].iter().zip(&list.place) {
        // 32 samples at most, from the byte where the first one is
        let ones = list.ones.word_at(k / 8) >> (k % 8);
        block.magnitude[plane].0[usize::from(place)] |= stretch(ones, set);
        k += set.count_ones() as usize;
    }
}

/// By the four rows of a column that are in a set (low half of the index) and by four bits (high half): the bits of these rows, one behind
/// the other; and the other way round, the first bits, each in its row.
static COLUMN: [[u8; 256]; 2] = {
    let (mut column, mut i) = ([[0; 256]; 2], 0);
    while i < 256 {
        let (mut row, mut n) = (0, 0);
        while row < 4 {
            if i >> row & 1 == 1 {
                column[0][i] |= (i as u8 >> (4 + row) & 1) << n;
                column[1][i] |= (i as u8 >> (4 + n) & 1) << row;
                n += 1;
            }
            row += 1;
        }
        i += 1;
    }
    column
};

/// The bits of `word` at the samples of `set`, one behind the other: PEXT.
#[inline(always)]
fn squeeze(word: u64, set: u64) -> u64 {
    // the four rows of every second column, 12 bits apart: there is room beside each for as many bits of `word`
    const EVERY_SECOND: u64 = 0xF | 0xF << 12 | 0xF << 24 | 0xF << 36;
    let every_second = |from: u32| set >> from & EVERY_SECOND | (word >> from & EVERY_SECOND) << 4;
    let mut columns = [every_second(7), every_second(13)];
    let (mut bits, mut count) = (0, 0);
    for _ in 0..4 {
        for two in &mut columns {
            let index = *two as u8;
            *two >>= 12;
            bits |= u64::from(COLUMN[0][usize::from(index)]) << count;
            count += (index & 15).count_ones();
        }
    }
    bits
}

/// The first bits of `bits`, each at a sample of `set`: PDEP.
#[inline(always)]
fn stretch(mut bits: u64, set: u64) -> u64 {
    let mut word = 0;
    for column in 0..8 {
        let first = 6 * column + 7;
        let rows = set >> first & 15;
        word |= u64::from(COLUMN[1][(rows | (bits & 15) << 4) as usize]) << first;
        bits >>= rows.count_ones();
    }
    word
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::single::tile::columns;
    use crate::witness::blocks::Dice;

    #[test]
    fn squeezing_and_stretching_are_what_pext_and_pdep_do() {
        let samples = columns(0b01_1110, 8);
        let mut dice = Dice::new(5);
        for _ in 0..5000 {
            let sparse = if dice.one_in(3) { dice.bits() } else { !0 };
            let (set, word) = (dice.bits() & sparse & samples, dice.bits() & samples);
            let places: Vec<u32> = (0..64).filter(|i| set >> i & 1 == 1).collect();
            let packed: u64 = places.iter().enumerate().map(|(n, i)| (word >> i & 1) << n).sum();
            assert_eq!(squeeze(word, set), packed);
            assert_eq!(stretch(packed | dice.bits() << places.len(), set), word & set);
        }
    }
}
