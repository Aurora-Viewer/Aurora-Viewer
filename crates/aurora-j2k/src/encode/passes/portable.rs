//! Sets of samples in four words, for any processor.

use super::super::instructions::Portable;
use super::codes::one_by_one;
use super::sets::{Machine, Set, WRITTEN};
use std::ops::{BitAnd, BitOr, BitXor, Not};

#[derive(Clone, Copy)]
pub struct Words([u64; 4]);

impl Words {
    #[inline(always)]
    fn with(self, other: Self, each: impl Fn(u64, u64) -> u64) -> Self {
        let (a, b) = (self.0, other.0);
        Words([each(a[0], b[0]), each(a[1], b[1]), each(a[2], b[2]), each(a[3], b[3])])
    }
}

impl BitAnd for Words {
    type Output = Self;
    #[inline(always)]
    fn bitand(self, other: Self) -> Self {
        self.with(other, |a, b| a & b)
    }
}

impl BitOr for Words {
    type Output = Self;
    #[inline(always)]
    fn bitor(self, other: Self) -> Self {
        self.with(other, |a, b| a | b)
    }
}

impl BitXor for Words {
    type Output = Self;
    #[inline(always)]
    fn bitxor(self, other: Self) -> Self {
        self.with(other, |a, b| a ^ b)
    }
}

impl Not for Words {
    type Output = Self;
    #[inline(always)]
    fn not(self) -> Self {
        Words(self.0.map(|row| !row))
    }
}

impl Set for Words {
    #[inline(always)]
    fn store(self, rows: &mut [u64], y: usize) {
        rows[y..y + 4].copy_from_slice(&self.0);
    }

    #[inline(always)]
    fn is_empty(self) -> bool {
        self.0[0] | self.0[1] | self.0[2] | self.0[3] == 0
    }

    #[inline(always)]
    fn further<const COLUMNS: i32>(self) -> Self {
        Words(self.0.map(|row| row << COLUMNS))
    }

    #[inline(always)]
    fn back<const COLUMNS: i32>(self) -> Self {
        Words(self.0.map(|row| row >> COLUMNS))
    }

    #[inline(always)]
    fn down(self, above: Self) -> Self {
        Words([above.0[3], self.0[0], self.0[1], self.0[2]])
    }

    #[inline(always)]
    fn up(self, below: Self) -> Self {
        Words([self.0[1], self.0[2], self.0[3], below.0[0]])
    }
}

impl Machine for Portable {
    type Set = Words;
    type Sum = i32;
    type Bytes = [Words; 8];

    #[inline(always)]
    fn load(self, rows: &[u64], y: usize) -> Words {
        Words(*rows[y..].first_chunk().expect("a stripe has four rows"))
    }

    #[inline(always)]
    fn count(self, count: Words, set: Words) -> Words {
        count.with(set, |count, row| count + u64::from(row.count_ones()))
    }

    #[inline(always)]
    fn no_sum(self) -> i32 {
        0
    }

    #[inline(always)]
    fn twice_and(self, sum: i32, count: Words) -> i32 {
        2 * sum + count.0.iter().sum::<u64>() as i32
    }

    #[inline(always)]
    fn total(self, sum: i32) -> i32 {
        sum
    }

    #[inline(always)]
    fn arrange(self, bytes: &[Words; 8]) -> [Words; 8] {
        *bytes
    }

    #[inline(always)]
    fn take_out<const COUNT: usize>(
        self,
        bytes: &[Words; 8],
        members: [Words; COUNT],
        _groups: usize,
        to: [&mut [u8; WRITTEN]; COUNT],
    ) -> [usize; COUNT] {
        let mut counts = [0; COUNT];
        for ((Words(members), to), written) in members.into_iter().zip(to).zip(&mut counts) {
            let mut columns = members[0] | members[1] | members[2] | members[3];
            while columns != 0 {
                let x = columns.trailing_zeros() as usize;
                columns &= columns - 1;
                for (row, samples) in members.iter().enumerate() {
                    // (written for nothing when it is not a member: the next one takes its place)
                    to[*written] = (bytes[x % 8].0[row] >> (x / 8 * 8)) as u8;
                    *written += (samples >> x & 1) as usize;
                }
            }
        }
        counts
    }

    #[inline(always)]
    fn decisions(self, codes: &[u8], count: usize, to: &mut [u8]) -> usize {
        one_by_one(&codes[..count], to)
    }
}
