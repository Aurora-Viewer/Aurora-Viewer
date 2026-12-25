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

use std::ops::{Index, IndexMut};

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
pub const BOTTOM: u64 = columns(0b01_0000, 8);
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

/// Tiles and stripes of the largest block.
const ACROSS_BLOCK: usize = 8;
const STRIPES: usize = 16;
/// A line of tiles in memory: those of a stripe between two empty ones. An empty line comes before the first and after the last.
pub const LINE: usize = ACROSS_BLOCK + 2;
pub const TILES: usize = (STRIPES + 2) * LINE;

/// A stripe of the block.
#[derive(Clone, Copy)]
pub struct Stripe(usize);

impl Stripe {
    #[inline(always)]
    pub fn new(number: usize) -> Stripe {
        assert!(number < STRIPES);
        Stripe((number + 1) * LINE + 1)
    }

    /// Its tile `number`, 0 to 7.
    #[inline(always)]
    pub fn tile(self, number: usize) -> Place {
        debug_assert!(number < ACROSS_BLOCK);
        Place(self.0 + number % ACROSS_BLOCK)
    }

    /// Its tiles 0 to 3, then 4 to 7.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub fn fours(self) -> [Four; 2] {
        [Four(self.0), Four(self.0 + 4)]
    }
}

/// Where a tile of the block is in a [`Tiles`].
#[derive(Clone, Copy)]
pub struct Place(usize);

impl Place {
    #[cfg(target_arch = "x86_64")]
    pub fn number(self) -> usize {
        self.0
    }
    #[inline(always)]
    pub fn left(self) -> Beside {
        Beside(self.0 - 1)
    }
    #[inline(always)]
    pub fn right(self) -> Beside {
        Beside(self.0 + 1)
    }
    #[inline(always)]
    pub fn above(self) -> Beside {
        Beside(self.0 - LINE)
    }
    #[inline(always)]
    pub fn below(self) -> Beside {
        Beside(self.0 + LINE)
    }
}

/// Where a tile beside one of the block is: another one of the block, or one of the border.
#[derive(Clone, Copy)]
pub struct Beside(usize);

/// Where four tiles side by side are, for a register that holds them all.
#[cfg(target_arch = "x86_64")]
#[derive(Clone, Copy)]
pub struct Four(usize);

#[cfg(target_arch = "x86_64")]
impl Four {
    /// The number of the place of the first one.
    #[inline(always)]
    pub fn number(self) -> usize {
        self.0
    }
}

/// A word a tile.
#[derive(Clone)]
#[repr(transparent)]
pub struct Tiles(pub [u64; TILES]);

#[cfg(target_arch = "x86_64")]
impl Tiles {
    /// Four words, or those of the tiles above them, or below.
    #[inline(always)]
    pub fn four(&self, i: Four) -> &[u64; 4] {
        // SAFETY: only `Stripe` makes fours, all of them within the lines of the block.
        unsafe { &*self.0.as_ptr().add(i.0).cast() }
    }
    #[inline(always)]
    pub fn four_above(&self, i: Four) -> &[u64; 4] {
        // SAFETY: the same, and there is a line before that of the first stripe.
        unsafe { &*self.0.as_ptr().add(i.0 - LINE).cast() }
    }
    #[inline(always)]
    pub fn four_below(&self, i: Four) -> &[u64; 4] {
        // SAFETY: the same, and there is a line after that of the last stripe.
        unsafe { &*self.0.as_ptr().add(i.0 + LINE).cast() }
    }
    #[inline(always)]
    pub fn four_mut(&mut self, i: Four) -> &mut [u64; 4] {
        // SAFETY: that of `four`.
        unsafe { &mut *self.0.as_mut_ptr().add(i.0).cast() }
    }
}

impl Index<Place> for Tiles {
    type Output = u64;
    #[inline(always)]
    fn index(&self, i: Place) -> &u64 {
        // SAFETY: only `Stripe` makes places, all of them within the lines of the block.
        unsafe { self.0.get_unchecked(i.0) }
    }
}

impl IndexMut<Place> for Tiles {
    #[inline(always)]
    fn index_mut(&mut self, i: Place) -> &mut u64 {
        // SAFETY: the same.
        unsafe { self.0.get_unchecked_mut(i.0) }
    }
}

impl Index<Beside> for Tiles {
    type Output = u64;
    #[inline(always)]
    fn index(&self, i: Beside) -> &u64 {
        // SAFETY: a step from a place of the block, which has a border of one tile on all sides.
        unsafe { self.0.get_unchecked(i.0) }
    }
}

impl IndexMut<Beside> for Tiles {
    #[inline(always)]
    fn index_mut(&mut self, i: Beside) -> &mut u64 {
        // SAFETY: the same.
        unsafe { self.0.get_unchecked_mut(i.0) }
    }
}
