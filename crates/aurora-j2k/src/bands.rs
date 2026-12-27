//! From the samples of the code-blocks to RGBA8 pixels with all their mips: the inverse wavelets, the colours, the 8 bits and the mips.
//!
//! The picture is made by strips of 128 rows that stay in the cache, from the coefficients to the mips. On one thread they are made in
//! order, and [`picture`] does it with any block decoder:
//! ```ignore
//! let headers = Codestream::read(bytes)?;
//! texture.read(bytes, &headers, discard)?;           // the packets; its memory is kept from one texture to the next
//! maker.start(&texture);
//! for (i, strip) in texture.strips().iter().enumerate() {
//!     // ... decode texture.blocks()[done..strip.needs]: `texture.job(bytes, n, cell)`, then `decoded[n] = Decoded { cell, map }`
//!     unsafe { maker.next(&texture, i, &decoded, pixels) }
//!     // the cells of the blocks whose `readers.in_order` ends with `i` are free again
//! }
//! unsafe { finish(&texture, pixels) }                // the mips that are too small to be cut into strips
//! let (alpha, is_right) = (maker.alpha(), !maker.is_beyond());
//! ```
//! On several threads, any strip by any thread, as soon as the blocks that it reads are over:
//! ```ignore
//! maker.start(&texture);                             // one `StripMaker` a thread, when it comes to another texture
//! unsafe { maker.alone(&texture, i, &decoded, pixels) }
//! // then, once: `finish`; the sum of the alphas of the threads; and the picture is right if none of them says `is_beyond`
//! ```
//!
//! One texture in four is of one colour, and needs no strip: once the blocks of the first strip are over, and if
//! [`may_be_of_one_colour`](crate::file::Texture::may_be_of_one_colour) says that it is worth it, ask
//! [`one_colour`](crate::file::Texture::one_colour): it gives the colour of every pixel, mips included, and [`Alpha::of_one`] counts their
//! alphas.
//!
//! # What a scheduler can count on
//! - Made in order, a strip waits for the blocks `..needs` of the list, and the cells of the blocks whose `readers.in_order` ends with it
//!   are never read again once it is made.
//! - Made alone, a strip reads the blocks whose `readers.alone` hold it: a few rows of the row of blocks above are among them. The cell of
//!   a block is free once all these strips are made. Right after the strip before it, by the same `StripMaker`, a strip goes on from there
//!   and costs 5 to 9 % less: a thread had better take strips that follow each other.
//! - A strip writes its rows and nothing else: [`Layout::rows`], in the picture and in its first mips ([`LEVELS_BY_STRIP`]). They start on
//!   a multiple of 16, so that no block of 4 x 4 pixels of the levels 0 to 2 is shared by two strips. In order it may write the rows after
//!   them too, 13 of them, or 14 of a lossless picture, and their mips, ahead of the next strip.
//! - Cells are only read: two strips may read the same one at the same time.
//! - A strip may also read its blocks itself, one after the other as it comes to them, from wherever their samples were kept:
//!   [`StripMaker::alone_reading`].
//! - The blocks of a picture, once decoded, do for its smaller sizes too. Before they are kept for that in a form that no other decoder
//!   reads, ask [`StripMaker::is_beyond_when_halved`], of the maker of each thread.
//! - The bytes that come out depend neither on the processor, nor on the threads, nor on `next` or `alone`, nor on whether a cell of zeros
//!   was announced by its map.
//!
//! # Exactness
//! A lossless picture is identical. The samples of the 9/7 go through 16 bits, and through 32 for the tiles where these could be too short:
//! a picture is right to one level of 255, as often above as below, or [`StripMaker::is_beyond`] says that it is not to be used. Against an
//! exact computation, on 590 files of the grid, 1.5 % of the samples are one level away at full size, 0.35 % at 1/32, and none is two away
//! (December 2026). A picture of one colour is rounded once, from the exact value; where that one lies halfway, the strips may say one
//! level more or less: whoever wants the bytes of [`picture`] asks for the colour as it does.

mod across;
mod alpha;
mod colour;
mod down;
mod layout;
mod lifting;
mod loops;
mod maker;
mod mips;
mod one_colour;
mod one_thread;
mod strips;
#[cfg(test)]
mod tests;
mod vectors;

pub use alpha::Class;
pub(crate) use layout::{Content, band_of};
pub use layout::{Layout, Readers};
pub use maker::StripMaker;
pub use mips::finish;
pub use one_thread::{Work, picture};
pub(crate) use strips::RESOLUTIONS;
pub use strips::{LEVELS_BY_STRIP, Strip};

use crate::block::Cell;
use crate::picture::{Alpha, Mip};

/// Where the samples of a block are, and the map that its decoder gave: see [`Blocks`](crate::block::Blocks). With a map of 0 the cell is
/// never touched, any pointer will do.
#[derive(Clone, Copy)]
pub struct Decoded {
    pub cell: *mut Cell,
    pub map: u64,
}

// SAFETY: an address and a number. What may touch the cell, and when, is what the functions of `StripMaker` ask for.
unsafe impl Send for Decoded {}
// SAFETY: as above.
unsafe impl Sync for Decoded {}

impl Default for Decoded {
    fn default() -> Self {
        Decoded {
            cell: std::ptr::null_mut(),
            map: 0,
        }
    }
}
