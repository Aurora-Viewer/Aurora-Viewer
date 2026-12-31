//! What the ways of reading with vectors share: a tile, as its head says it, ready for them.
//!
//! They read the heads one tile ahead of the samples. What was just written as one number of 64 bits cannot be read again byte by byte at
//! once: the processor would wait until it is in the cache.

/// What the head of a tile says of its 8 groups: in each of the first four fields a byte for each of them, the first one in the lowest.
#[derive(Default)]
#[repr(C)]
pub struct Tile {
    /// 16 times the bits of each number that are with the group, 15 of them at most.
    pub kept: u64,
    /// Where the group ends, from the start of the first one.
    pub ends: u64,
    /// 8 times the number of its top plane among the usual ones, or 128: it is with the group.
    pub plane: u64,
    pub widths: u64,
    /// Not zero: more than 8 bits are with some group.
    pub large: u64,
    /// Where the reader was before it, in the heads.
    pub up: usize,
    pub down: usize,
}

impl Tile {
    /// One of the bytes of the first four fields. Volatile: the compiler would keep the numbers in registers and take the bytes out of
    /// these, in three times as many instructions.
    #[inline(always)]
    fn byte(&self, at: usize) -> u8 {
        assert!(at < 4 * 8);
        // SAFETY: a byte of the first four fields, which are numbers of 8 bytes one after the other.
        unsafe { (&raw const *self).cast::<u8>().add(at).read_volatile() }
    }

    #[inline(always)]
    pub fn kept(&self, group: usize) -> u8 {
        self.byte(group % 8)
    }

    #[inline(always)]
    pub fn plane(&self, group: usize) -> u8 {
        self.byte(16 + group % 8)
    }

    /// Where a group starts, from the start of the first one; for 8, where the last one ends.
    #[inline(always)]
    pub fn start(&self, group: usize) -> u8 {
        if group == 0 { 0 } else { self.byte(8 + (group - 1) % 8) }
    }

    /// For the one that is read after the last one: whether the heads ended there, and took all the bytes that they were said to.
    pub fn is_the_end(&self) -> bool {
        self.up <= self.down && self.down - self.up < 8
    }
}
