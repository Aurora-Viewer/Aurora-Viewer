//! A block as its passes see it: cut in tiles of 8 columns by 4 rows, the height of a coding stripe. Each notion of the standard (is the
//! sample significant, is it negative...) is a bit a sample; the 32 bits of a tile are in one word, together with those of the samples
//! around it, so that all the neighbours of a sample are in the same word, always at the same distances.
//!
//! ```text
//! column   -1   0   1  ...   7   8
//! row -1    0   6  12  ...  48  54     the bit of each sample; -1 and 8, -1 and 4 are the border
//! row  0    1   7  13  ...  49  55
//! row  1    2   8  14  ...  50  56
//! row  2    3   9  15  ...  51  57
//! row  3    4  10  16  ...  52  58
//! row  4    5  11  17  ...  53  59
//! ```
//!
//! The order of the bits is the order of the scan: down a column, then on to the next one.

/// The bit of a sample, from its number row after row.
pub const fn bit_of(sample: usize) -> usize {
    6 * (sample % 8 + 1) + sample / 8 + 1
}

/// `column`, six bits, in each of the first `count` columns of a tile.
pub const fn columns(column: u64, count: u32) -> u64 {
    let (mut word, mut c) = (0, 0);
    while c < count {
        word |= column << (6 * (c + 1));
        c += 1;
    }
    word
}

/// The rows 0 and 3 of a tile, without the border and with it.
const TOP: u64 = columns(0b00_0010, 8);
const BOTTOM: u64 = columns(0b01_0000, 8);
pub const TOP_LINE: u64 = TOP | 1 << 1 | 1 << 55;
pub const BOTTOM_LINE: u64 = BOTTOM | 1 << 4 | 1 << 58;
/// The columns 0 and 7, border included, and how far they are from the border of the tile beside.
pub const FIRST_COLUMN: u64 = 0b11_1111 << 6;
pub const LAST_COLUMN: u64 = 0b11_1111 << 48;
pub const ACROSS: u32 = 48;
/// From a sample to its neighbours that the scan has yet to reach: the one below, and those of the next column.
pub const AHEAD: u64 = 1 << 1 | 1 << 5 | 1 << 6 | 1 << 7;

/// All the samples that touch one of `set`, itself included, border and all.
#[inline(always)]
pub const fn around(set: u64) -> u64 {
    let column = set | set << 1 | set >> 1;
    column | column << 6 | column >> 6
}

/// The samples that have a neighbour among `significant`.
#[inline(always)]
pub const fn touching(significant: u64) -> u64 {
    let column = significant | significant << 1 | significant >> 1;
    significant << 1 | significant >> 1 | column << 6 | column >> 6
}

/// The columns that a clean-up tells as a whole (D.3.4), by the bit of their first row: they have their four rows, and nothing is
/// significant in them nor around them.
#[inline(always)]
pub const fn whole_columns(significant: u64, valid: u64) -> u64 {
    /// The low five bits of each column. With them added, whatever a column holds there comes up at its bit 5, and goes no further.
    const LOW_FIVE: u64 = columns(0b01_1111, 8);
    // bit 5 of each column: whether something is significant in its six bits, or in those of a column beside
    let beside = significant | significant << 6 | significant >> 6;
    let touched = beside | ((beside & LOW_FIVE) + LOW_FIVE);
    ((valid & BOTTOM) << 1 & !touched) >> 4
}
