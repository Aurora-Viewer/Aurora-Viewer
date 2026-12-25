//! From the bytes of a file to the list of its code-blocks: which ones there are to decode, where their bytes lie, and which strips of the
//! picture wait for them.
//!
//! It is the reader of the textures of the grid, and it is quick at that: at 1/32 of its size, where a texture is a few blocks, 1.6 us with
//! all its packets. Only the resolutions that are asked for are ever looked at, and nothing is allocated for a texture once a larger one
//! went through.
//!
//! # What it takes
//! A codestream of one tile at the origin, 2^14 pixels a side at most, with 1 to 5 components of 8 bits, none of them reduced (a fifth one
//! is passed over); packets by layer then resolution, or by resolution then layer, of one precinct each; blocks of 64 x 64 without any
//! option; 14 bit-planes a block; the same settings for all the components. The 695 textures of the grid that it was tried on are all like
//! that (December 2026). The rest of Part 1 gets a [`Refusal`], before a block is decoded: it is for the general path.
//!
//! # Cut and damaged files
//! A file that is cut gives all the passes that its bytes hold. A packet header that makes no sense gets a [`Refusal`] too; one that does
//! by chance, and leaves the packets elsewhere than at the end of the tile, is told by [`Texture::is_full`].

mod blocks;
mod grid;
mod packet_bits;
mod packets;
mod profile;
mod record;
mod tag_tree;
#[cfg(test)]
pub(crate) mod tests;

use crate::bands::{Layout, Readers};
use crate::block::{Cell, Job};
use crate::codestream::Codestream;
use blocks::Found;
use grid::Grid;
use packets::Packets;
use profile::Header;
use std::ops::Deref;

pub use record::InRecord;

/// Why a file is for the general path: what in it is damaged, or not what this reader takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal(pub &'static str);

/// A code-block to decode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Block {
    pub width: u8,
    pub height: u8,
    /// 0 LL, 1 HL (high-pass across), 2 LH, 3 HH.
    pub band: u8,
    pub planes: u8,
    pub passes: u8,
    pub component: u8,
    /// The resolution that its band leads to: 0 for the coarsest low band, the last one is the picture.
    pub resolution: u8,
    /// Its place among the blocks of its band.
    pub column: u16,
    pub row: u16,
    /// The strips that read it: the first of them waits for it.
    pub readers: Readers,
    /// Its bytes: where they are, how many, and whether they were put together from several layers.
    at: u32,
    pub length: u32,
    is_joined: bool,
}

/// The headers of a file, read for one reduction: what there is to decode, and the [`Layout`] of what comes out of it. Its memory is kept
/// from one texture to the next.
#[derive(Default)]
pub struct Texture {
    layout: Layout,
    discard: usize,
    is_complete: bool,
    is_full: bool,
    /// The bytes were a record.
    is_record: bool,
    blocks: Vec<Block>,
    grid: Grid,
    packets: Packets,
    /// The packets of a file that has them in several parts, and the bytes of the blocks that are not in one piece.
    parts: Vec<u8>,
    joined: Vec<u8>,
    /// The blocks of a strip, and their order by length.
    found: Vec<Found>,
    order: Vec<u64>,
}

impl Deref for Texture {
    type Target = Layout;

    fn deref(&self) -> &Layout {
        &self.layout
    }
}

impl Texture {
    /// Reads the packets of `bytes`, a whole file or its beginning whose headers are those of `stream`, for a picture halved `discard`
    /// times (or as often as the file has levels, if there are fewer). After an error it holds nothing.
    pub fn read(&mut self, bytes: &[u8], stream: &Codestream, discard: usize) -> Result<(), Refusal> {
        let read = self.read_all(bytes, stream, discard);
        if read.is_err() {
            self.clear();
        }
        read
    }

    fn clear(&mut self) {
        self.blocks.clear();
        self.layout.clear();
        (self.is_complete, self.is_full, self.is_record) = (false, false, false);
    }

    fn read_all(&mut self, bytes: &[u8], stream: &Codestream, discard: usize) -> Result<(), Refusal> {
        self.clear();
        if u32::try_from(bytes.len()).is_err() {
            // (the places of the blocks are on 32 bits)
            return Err(Refusal("size of the file"));
        }
        let header = Header::of(stream)?;
        let discard = discard.min(header.levels);
        self.lay_out(&header, discard, bytes.len())?;

        // (out of `self` while it is read)
        let mut parts = std::mem::take(&mut self.parts);
        // where the packets start in the file, unless they came in several parts: these are then in `parts`, one after the other
        let (start, body) = match header.parts {
            [only] => (Some(only.body.start), &bytes[only.body.clone()]),
            several => {
                parts.clear();
                several.iter().for_each(|part| parts.extend_from_slice(&bytes[part.body.clone()]));
                (None, &parts[..])
            }
        };
        let read = self.packets.read(&mut self.grid, &header, self.layout.shape.levels, body);
        let listed = read.and_then(|end| {
            self.is_complete = end.is_some();
            // (what lies after the packets of the resolutions that are kept was not read)
            self.is_full = end.is_some_and(|end| discard > 0 || end == body.len());
            self.list(body, start)
        });
        self.parts = parts;
        listed
    }

    /// All that the headers say of the picture halved `discard` times. They come from a file of `length` bytes.
    fn lay_out(&mut self, header: &Header, discard: usize, length: usize) -> Result<(), Refusal> {
        if header.announces_too_much(discard, length) {
            return Err(Refusal("announces far more pixels than it holds"));
        }
        self.discard = discard;
        let shape = &mut self.layout.shape;
        [shape.width, shape.height] = [header.width, header.height].map(|side| side.div_ceil(1 << discard));
        shape.components = header.components.min(4);
        (shape.lossless, shape.has_colour_transform) = (header.lossless, header.has_colour_transform);
        shape.levels = header.levels - discard;
        self.grid.set(header, shape.levels, &mut shape.steps)?;
        self.layout.arrange();
        Ok(())
    }

    /// Halvings done: as many as were asked for, or as the file has levels.
    pub fn discard(&self) -> usize {
        self.discard
    }

    /// False when the bytes stop before the last packet of the resolutions that are kept.
    pub fn is_complete(&self) -> bool {
        self.is_complete
    }

    /// `is_complete`, and the packets end where the tile does, when they were all read. If they do not, in a file that is not cut, a byte
    /// of a packet header is damaged, however well the rest went.
    pub fn is_full(&self) -> bool {
        self.is_full
    }

    /// What there is to decode, in the order of the strips, and in each of these the longest first. A block without a pass is not there.
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// The bytes of a block; `bytes`: as given to `read`.
    pub fn data<'a>(&'a self, bytes: &'a [u8], block: usize) -> &'a [u8] {
        let block = &self.blocks[block];
        let from = if block.is_joined { &self.joined } else { bytes };
        &from[block.at as usize..][..block.length as usize]
    }

    /// A block as the machines take it.
    pub fn job<'a>(&'a self, bytes: &'a [u8], block: usize, out: *mut Cell) -> Job<'a> {
        let data = self.data(bytes, block);
        let block = &self.blocks[block];
        Job {
            data,
            w: block.width,
            h: block.height,
            band: block.band,
            planes: block.planes,
            passes: block.passes,
            lossless: self.is_lossless(),
            out,
        }
    }

    /// Cells in use at the same time when the strips are made in order, and the blocks started `ahead` strips before their turn.
    pub fn most_cells(&self, ahead: usize) -> usize {
        // by strip: those that start to be in use, less those that were for the last time in the one before
        let mut changes = vec![0_isize; self.strips().len() + 1];
        for block in &self.blocks {
            let [first, last] = block.readers.in_order.map(usize::from);
            changes[first.saturating_sub(ahead)] += 1;
            changes[last + 1] -= 1;
        }
        let in_use = changes.iter().scan(0, |count, change| {
            *count += change;
            Some(*count)
        });
        in_use.max().unwrap_or(0) as usize
    }
}
