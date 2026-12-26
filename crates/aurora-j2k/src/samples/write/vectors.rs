//! What the ways of writing with vectors share: the form of a block as they work it out, and small tables.

#[cfg(target_arch = "x86_64")]
use super::super::tables::SHAPES;
use super::super::{AS_IS, FIRST_PASS, HALF_BITS};

/// The form of a block.
pub struct Form {
    pub form: u8,
    pub low: u32,
    /// The number of a magnitude: with this added, times that, rounded to a multiple of 2^15.
    pub add: i16,
    pub times: i16,
    /// Some number may have more than 8 bits.
    pub is_large: bool,
}

impl Form {
    /// From the magnitudes of a block: the lowest bit of each of them, together; all their bits, together; the least one that is not zero,
    /// less one; and, for those whose lowest bit is `1 << low`, whether all of them are `3 << low`.
    ///
    /// None: there is -32768 in it, or [`AS_IS`] has to hold a half step. No block decoder gives them, and the fast ways do not hold them.
    #[inline(always)]
    pub fn of(lowest: u16, all: u16, least: u16, are_threes: impl FnOnce(u32) -> bool) -> Option<Form> {
        if all >> 15 != 0 {
            return None;
        }
        // (0 for a block of zeros)
        let low = lowest.trailing_zeros() % 16;
        let form = if lowest == 0 {
            HALF_BITS
        } else if least < (3 << low) - 1 {
            // (a bit alone)
            AS_IS
        } else if lowest == 1 << low {
            HALF_BITS
        } else if lowest == 3 << low && are_threes(low) {
            FIRST_PASS
        } else {
            AS_IS
        };
        // (of a zero the first form has half a number less than nothing, which is nothing too)
        let (add, times) = match form {
            HALF_BITS => (-1 << low, 1 << (14 - low)),
            FIRST_PASS => (0, 1 << (13 - low)),
            _ => (0, 1 << (15 - low)),
        };
        let largest = ((i32::from(all) + add) * times + (1 << 14)) >> 15;
        (times <= 1 << 14).then_some(Form {
            form,
            low,
            add: add as i16,
            times: times as i16,
            is_large: largest > 255,
        })
    }
}

/// How many bits a number has, by 4 of them when those above are zero: with no bit below them, 4, 8 and 12.
#[cfg(target_arch = "x86_64")]
pub const LENGTHS: [[u8; 16]; 4] = {
    let mut lengths = [[0; 16]; 4];
    let mut i = 0;
    while i < 64 {
        if i % 16 > 0 {
            lengths[i / 16][i % 16] = (4 * (i / 16) + 1 + (i % 16).ilog2() as usize) as u8;
        }
        i += 1;
    }
    lengths
};

/// 8 times the span of a tile, by 15 less its largest difference.
#[cfg(target_arch = "x86_64")]
pub const SPANS: [u8; 16] = [32, 32, 32, 32, 32, 32, 32, 32, 24, 24, 24, 24, 16, 16, 8, 8];

/// Where each group of a shape is in what `by_group` gives, which goes from rows 0, 1, 4 and 5 to rows 2, 3, 6 and 7.
#[cfg(target_arch = "x86_64")]
pub const PLACES: [[usize; 8]; SHAPES] = [
    [0, 1, 4, 5, 2, 3, 6, 7],
    [0, 1, 4, 5, 2, 3, 6, 7],
    [0, 1, 4, 5, 2, 3, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
];
