//! The samples of a code-block in a dense form of our own, for the cache of the viewer. A texture that comes back is made from it again,
//! without its longest work, the arithmetic decoder, and its pixels are the same to the bit: what is kept is what the block decoders gave,
//! before the wavelets.
//!
//! * [`write()`]: one block, to the end of a buffer. Any thread, any order.
//! * [`Reader`]: the same block again.
//! * [`crate::record`]: how what goes to the disk starts, and where the blocks are in it.
//!
//! # What is left out of a sample
//! A block decoder gives samples in halves of the quantiser's step ([`Cell`]). As long as a block has bit-planes that it did not decode,
//! all that is not zero ends with a half bit and with zeros below it. [`write()`] looks for the form that says it, among three, and proves
//! on every sample that the form gives this very sample back. The magnitudes, by their numbers `n`, 0 for 0:
//!
//! | form | magnitude | when |
//! |---|---|---|
//! | 0 | `(2n + 1) << low` | the last plane went through its three passes, or through the first two |
//! | 1 | `3 << low` for 1, `(4n - 2) << low` above | the last plane had its first pass only: what that one found has one plane more |
//! | 2 | `n << low` | anything else, a lossless block for one |
//!
//! # A block
//! It is cut into tiles of 8 x 8 samples, and each tile that may hold something into 8 groups of 8 neighbours, whose numbers `n` take as
//! many bits as the largest of the group needs: its width. A group is 4 x 2 samples, 2 x 4, 8 x 1 or 1 x 8, whichever is shortest for the
//! tile: that follows the edges of the picture. The tiles come by shape, and in the order of the map for each shape: the fast ways have a
//! loop for each shape, that never has to choose.
//! ```text
//! 2 bytes         the form (2 bits), `low` (4), and how many bytes the heads of the tiles take (10)
//! 8 bytes         the map: bit `8 * (y / 8) + x / 8` for each tile that may hold something (`Blocks::run`)
//! 2 bits a tile   its shape, the tiles in the order of the map: all the low bits first, then all the high ones
//! heads of tiles  from their start up, one bit after the other, the lowest ones first, for each tile:
//!                   the code of its largest width and of its span
//!                   by how much each group is less wide than that, `span` bits each (1 to 4)
//!                 from their end down, for each tile, the first group in the lowest bits of each:
//!                   for each group that holds something, 1 if its top plane is one of the 16 usual ones of its shape
//!                   below, for each of these, which one: 4 bits
//! w bytes a group the numbers of a group, `w` bits each: its width, or one less when its top plane is a usual one, which is left out.
//!                 Above 8 bits: the low byte of each first, then what is over it
//! 1 bit a sample  its sign, 1 below zero, for those that are not zero: half a tile after the other, from the end of the block down; rows
//!                 0, 1, 4 and 5 are a half, the others the second one, the first sample in the lowest bit
//! ```
//! Bytes are filled from their lowest bit up, and numbers of several bytes have the lowest one first. Fewer than 8 bits are left between
//! what goes up and what goes down in the heads, and between the groups and the signs, all of them 0 when they are written.
//!
//! * The samples of a group: `tables::PLACE`.
//! * The span of a tile is how many bits the largest of its 8 differences takes, 1 at least.
//! * The code of a tile depends on the largest width of the tile before, 1 for the first one: `tables::LENGTHS` has for each the length of
//!   the code of every symbol, `4 * width + span - 1`. The codes go up by length, then by symbol, the escape after the others of its
//!   length, and the first bit of a code is its highest one. The 6 bits after an escape are the symbol, the lowest one first.
//! * The top plane of a group: the highest bit of each of its numbers, `width - 1`, that of number `k` in bit `k`. `tables::USUAL` has the
//!   usual ones.
//! * The shape of a tile is the first one of the shortest ones, without the code: `8 * span`, and for each group that holds something
//!   `1 + 8 * width`, less 4 if its top plane is a usual one. A reader takes any shape.
//!
//! Counted in December 2026 over 695 textures, cut as the viewer asks for them: 146 KB received a texture, 160 KB kept, 1043 KB in BC7; at
//! half the size 62, 51 and 261. Lossy textures: 2.35 bits a pixel received, 2.63 kept; lossless ones: 13.1 and 13.5.

mod lanes;
mod layout;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", test))]
mod lookups;
#[cfg(any(target_arch = "aarch64", test))]
mod neon;
mod read;
mod tables;
#[cfg(test)]
mod tests;
mod write;

use crate::block::{Cell, SIDE};
use crate::processor::Processor;
use layout::Layout;

/// Tiles of a block.
const TILES: usize = 64;

/// The most bytes that a block takes: its start, 64 shapes, the heads of 64 tiles, of 84 bits each at most, 512 groups of 15 bits a sample,
/// and 4096 signs.
pub const MOST: usize = START + TILES / 4 + 11 * TILES + 15 * 8 * TILES + SIDE * SIDE / 8;

/// Bytes before the shapes: the form and the map.
const START: usize = 10;

/// The forms, as a block says them.
const HALF_BITS: u8 = 0;
const FIRST_PASS: u8 = 1;
const AS_IS: u8 = 2;

/// Appends the dense form of a block to `out`: at most [`MOST`] bytes. `cell` and `map` are as a block decoder gave them
/// ([`Blocks::run`](crate::block::Blocks::run)): nothing is read of a tile whose bit is clear.
///
/// False, and nothing appended, if a sample is -32768: no block of [`PLANES`](crate::block::PLANES) planes holds one.
#[must_use]
pub fn write(cell: &Cell, map: u64, out: &mut Vec<u8>) -> bool {
    match Processor::best() {
        #[cfg(target_arch = "x86_64")]
        // SAFETY: the processor has the instructions.
        Processor::Avx2Pext => unsafe { write::avx2::write(cell, map, out) },
        // (where PEXT is slow, the way without it is the faster one)
        #[cfg(target_arch = "x86_64")]
        // SAFETY: the processor has the instructions.
        Processor::Sse41 | Processor::Avx | Processor::Avx2 => unsafe { write::sse41::write(cell, map, out) },
        #[cfg(any(target_arch = "aarch64", test))]
        Processor::Neon => write::neon::write(cell, map, out),
        _ => write::plain::write(cell, map, out),
    }
}

/// Reads blocks back. One a thread: it keeps 17 KB.
#[derive(Default)]
pub struct Reader {
    room: Box<read::Room>,
}

impl Reader {
    /// The samples of the block that `bytes` is, in `cell`, and its map; tiles whose bit is clear are not written. `planes`: the bit-planes
    /// of the block; no sample comes out that a block of so many could not hold.
    ///
    /// None: these bytes are not such a block, whatever they are, and what is in `cell` means nothing.
    pub fn read(&mut self, bytes: &[u8], planes: u8, cell: &mut Cell) -> Option<u64> {
        let layout = Layout::of(bytes, planes)?;
        let room = self.room.with(bytes);
        match Processor::best() {
            #[cfg(target_arch = "x86_64")]
            // SAFETY: the processor has the instructions.
            Processor::Avx2Pext => unsafe { read::avx2::read(&layout, room, cell)? },
            #[cfg(target_arch = "x86_64")]
            // SAFETY: the processor has the instructions.
            Processor::Sse41 | Processor::Avx | Processor::Avx2 => unsafe { read::sse41::read(&layout, room, cell)? },
            #[cfg(any(target_arch = "aarch64", test))]
            Processor::Neon => read::neon::read(&layout, room, cell)?,
            _ => read::plain::read(&layout, room, cell)?,
        }
        Some(layout.map)
    }
}
