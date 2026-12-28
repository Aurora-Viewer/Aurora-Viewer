//! What the ways of reading share: the room that a block is read from, and the start of the head of each tile.

#[cfg(target_arch = "x86_64")]
pub mod avx2;
#[cfg(any(target_arch = "aarch64", test))]
pub mod neon;
pub mod plain;
#[cfg(target_arch = "x86_64")]
pub mod sse41;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", test))]
mod vectors;

use super::MOST;
use super::layout::Layout;
use super::tables::{ESCAPE, FIRST_FOLLOWS, LONGEST, SYMBOLS, meaning};

/// The places of a room: a power of two, so that a place is made one of them by a mask, for less than it takes to see that it is.
const PLACES: usize = MOST.next_power_of_two();

/// Bytes after the last place: what is read at one goes on for so many at most. A group of a tile starts less than 256 bytes after the
/// first one, and 16 are read.
const PAST: usize = 255 + 16;

/// A block, and after it what was there before. The fast ways look at some bytes more than there are, and in a damaged block at any place:
/// here all of these are ours. Nothing of a block that they accept comes from outside it: each part ended before the next one started.
#[repr(C, align(64))]
pub struct Room([u8; PLACES + PAST]);

impl Default for Room {
    fn default() -> Self {
        Room([0; PLACES + PAST])
    }
}

impl Room {
    /// With a block in it, of [`MOST`] bytes at most.
    pub fn with(&mut self, block: &[u8]) -> &Room {
        self.0[..block.len()].copy_from_slice(block);
        self
    }

    /// The bytes from place `at` on, modulo the places.
    #[inline(always)]
    fn bytes<const COUNT: usize>(&self, at: usize) -> &[u8; COUNT] {
        const { assert!(COUNT <= PAST) }
        self.0[at % PLACES..].first_chunk().expect("a room goes on after its places")
    }

    /// 57 bits at least from bit `at` on, the first one in the lowest bit.
    #[inline(always)]
    fn bits(&self, at: usize) -> u64 {
        u64::from_le_bytes(*self.bytes(at / 8)) >> (at % 8)
    }
}

/// Where the reader is in the heads of the tiles, in bits from the start of the block: the next code, and the bit after the next flags.
pub struct Heads<'r> {
    room: &'r Room,
    up: usize,
    down: usize,
    /// Where the codes after the last tile start in [`SYMBOLS`]: its largest width times the codes of one.
    row: usize,
}

impl<'r> Heads<'r> {
    pub fn new(layout: &Layout, room: &'r Room) -> Self {
        Heads {
            room,
            up: 8 * layout.heads,
            down: 8 * layout.groups,
            row: FIRST_FOLLOWS << LONGEST,
        }
    }

    /// The next code: the bits after it, 45 at least, and the span of the tile.
    ///
    /// A tile waits for the one before it here, and for nothing else but the flags: hence a table with all of it ready.
    #[inline(always)]
    fn code(&mut self) -> (u64, usize) {
        let mut next = self.room.bits(self.up);
        let mut code = SYMBOLS.as_flattened()[(self.row | (next as usize % (1 << LONGEST))) % (16 << LONGEST)];
        if code & ESCAPE != 0 {
            let length = code % 8;
            code = length | meaning((next >> length) as usize % 64);
            next >>= 6;
            self.up += 6;
        }
        let code = usize::from(code);
        self.row = code & 15 << LONGEST;
        self.up += code % 64;
        (next >> (code % 8), code >> 3 & 7)
    }
}
