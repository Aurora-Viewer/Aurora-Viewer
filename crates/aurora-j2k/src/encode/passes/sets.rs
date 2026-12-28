//! Sets of samples of a stripe, the four rows of a code-block that a coding pass goes through before the next four (D.1 of the standard).
//!
//! A row of a bit-plane is a word, so a stripe is four words, or one vector: 256 samples at most. What the standard tells of one sample
//! after the other is told here of all of them by a few operations on sets.

use super::super::bit_planes::SIDE;
use std::ops::{BitAnd, BitOr, BitXor, Not};

/// Bytes that [`Machine::take_out`] may touch: one for each sample of a stripe, and eight more.
pub const WRITTEN: usize = 4 * SIDE + 8;

/// What each level of instructions does its own way.
pub trait Machine: Copy {
    type Set: Set;
    /// A sum of the counts that [`Machine::count`] makes.
    type Sum: Copy;
    /// A byte for each sample of a stripe.
    type Bytes;

    /// The stripe that starts with row `y`.
    fn load(self, rows: &[u64], y: usize) -> Self::Set;

    /// The same columns in the first `height` rows, and nothing under them.
    #[inline(always)]
    fn stripe_of(self, row: u64, height: usize) -> Self::Set {
        self.load(&std::array::from_fn::<_, 4, _>(|y| if y < height { row } else { 0 }), 0)
    }

    /// The same columns in all rows.
    #[inline(always)]
    fn rows_of(self, row: u64) -> Self::Set {
        self.load(&[row; 4], 0)
    }

    #[inline(always)]
    fn none(self) -> Self::Set {
        self.rows_of(0)
    }

    /// How many samples some sets have together, in four parts of a form that only [`Machine::twice_and`] knows: `count`, and the samples
    /// of one more set. Thirty-one sets at most, more than the stripes of a block; no sample is all zeros.
    fn count(self, count: Self::Set, set: Self::Set) -> Self::Set;

    fn no_sum(self) -> Self::Sum;
    /// Twice `sum`, and what was counted.
    fn twice_and(self, sum: Self::Sum, count: Self::Set) -> Self::Sum;
    fn total(self, sum: Self::Sum) -> i32;

    /// The bytes of a stripe, made ready for [`Machine::take_out`]: byte `g` of row `r` of the set `k` is that of column `8 g + k` of the
    /// same row.
    fn arrange(self, bytes: &[Self::Set; 8]) -> Self::Bytes;

    /// Writes the bytes of the members of some sets, three at most, each to its own place, in the order of the scan: column after column,
    /// from top to bottom. Tells how many. `groups`: how many times eight columns the block has.
    fn take_out<const COUNT: usize>(
        self,
        bytes: &Self::Bytes,
        members: [Self::Set; COUNT],
        groups: usize,
        to: [&mut [u8; WRITTEN]; COUNT],
    ) -> [usize; COUNT];

    /// The decisions of the first `count` codes ([`super::codes`]) one after the other: how many. 32 more codes can be read, and `to` has
    /// room for four decisions a code, and 64 more.
    fn decisions(self, codes: &[u8], count: usize, to: &mut [u8]) -> usize;
}

/// A set of samples of a stripe.
pub trait Set: Copy + BitAnd<Output = Self> + BitOr<Output = Self> + BitXor<Output = Self> + Not<Output = Self> {
    fn store(self, rows: &mut [u64], y: usize);
    fn is_empty(self) -> bool;

    #[inline(always)]
    fn rows(self) -> [u64; 4] {
        let mut rows = [0; 4];
        self.store(&mut rows, 0);
        rows
    }

    /// Moved to higher columns. By one, these are the samples that have one of the set on their left.
    fn further<const COLUMNS: i32>(self) -> Self;
    /// Moved to lower columns. By one, these are the samples that have one of the set on their right.
    fn back<const COLUMNS: i32>(self) -> Self;
    /// Moved one row down: the samples that have one of the set above them, or one of the stripe `above` for those of the first row.
    fn down(self, above: Self) -> Self;
    /// Moved one row up: the samples that have one of the set below them, or one of the stripe `below` for those of the last row.
    fn up(self, below: Self) -> Self;
}

/// Eight sets, one for each bit of a byte that all samples have, turned into the bytes that [`Machine::arrange`] takes.
#[inline(always)]
pub fn bytes_of_bits<M: Machine>(machine: M, mut sets: [M::Set; 8]) -> [M::Set; 8] {
    /// Exchanges the high columns of one set with the low ones of another, by groups of twice `$by` columns.
    macro_rules! exchange {
        ($by:literal, $low:literal: $($i:literal $j:literal),*) => { $(
            let moved = (sets[$i].back::<$by>() ^ sets[$j]) & machine.rows_of($low);
            (sets[$i], sets[$j]) = (sets[$i] ^ moved.further::<$by>(), sets[$j] ^ moved);
        )* };
    }
    // a square of 8 x 8 bits turns round in three exchanges of its halves
    exchange!(1, 0x5555_5555_5555_5555: 0 1, 2 3, 4 5, 6 7);
    exchange!(2, 0x3333_3333_3333_3333: 0 2, 1 3, 4 6, 5 7);
    exchange!(4, 0x0F0F_0F0F_0F0F_0F0F: 0 4, 1 5, 2 6, 3 7);
    sets
}
