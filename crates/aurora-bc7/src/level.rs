//! A level by bands, as soon as its texels are there.

use crate::{
    Keep,
    chain::level_size,
    encode::Band,
    parts::{Part, encode_some},
    processor::Processor,
    rule::Looked,
};

/// A level encoded by bands: some of its rows of blocks at a time, in any order, on any thread. Its blocks and its verdict are
/// those that it has in one go.
#[derive(Clone, Copy, Debug)]
pub struct Level {
    width: u32,
    height: u32,
    keep_alpha: bool,
    may_be_off: u32,
    looked: Looked,
}

impl Level {
    /// `keep_alpha`: as in [`encode_chain`](crate::encode_chain). None when a side is 0, or when the level is larger than the
    /// machine can count.
    pub fn new(width: u32, height: u32, keep_alpha: bool) -> Option<Self> {
        level_size(width, height).filter(|size| *size > 0)?;
        let looked = Looked::at(width, height);
        Some(Level {
            width,
            height,
            keep_alpha,
            may_be_off: looked.may_be_off(),
            looked,
        })
    }

    /// The same level, which is never refused: it has to be in blocks whatever they lose. All of them are made, and all those that
    /// are off are counted. So a few blocks of a texture also tell beforehand how likely it is to be refused.
    pub fn always(self) -> Self {
        Level {
            may_be_off: u32::MAX,
            ..self
        }
    }

    pub(crate) fn keeps_alpha(&self) -> bool {
        self.keep_alpha
    }

    /// Bytes of a row of blocks.
    pub fn row_size(&self) -> usize {
        self.width.div_ceil(4) as usize * 16
    }

    /// How many blocks may be off; `u32::MAX` for a level that is never refused. When the numbers that the bands give add up to
    /// more, the level is refused, and the texture with it. (So is one whose first level is not made of whole blocks: see
    /// [`encode_chain`](crate::encode_chain).)
    pub fn may(&self) -> u32 {
        self.may_be_off
    }

    /// The rows of blocks from `first` on, as many as `texels` holds: 4 rows of texels for each of them, fewer at the end of a
    /// level whose height is not a multiple of 4. They go to `blocks`, [`row_size`](Self::row_size) bytes each.
    ///
    /// Returns how many of the blocks that count are off. Beyond [`may`](Self::may) the rest of the band may not have been
    /// written, since the level is refused.
    ///
    /// # Panics
    ///
    /// When `texels` is not made of such rows, or when `blocks` is too short for them.
    pub fn band(&self, first: u32, texels: &[u8], blocks: &mut [u8], keep: &mut Keep) -> u32 {
        self.band_on(Processor::best(), first, texels, blocks, keep)
    }

    pub(crate) fn band_on(&self, processor: Processor, first: u32, texels: &[u8], blocks: &mut [u8], keep: &mut Keep) -> u32 {
        let mut part = [Part::new(*self, first, texels, blocks)];
        // (whether it is refused is for the caller to add up)
        let _ = encode_some::<1>(processor, &mut part, keep);
        part[0].off
    }

    /// Its rows from `first` on, as band `i` of a call of the encoder. Panics unless `texels` are those of whole rows of blocks, and
    /// `blocks` has room for these.
    pub(crate) fn as_band<'a>(&self, i: u8, first: u32, texels: &'a [u8], blocks: &mut [u8]) -> Band<'a> {
        let stride = self.width as usize * 4;
        let height = texels.len() / stride;
        let left = (self.height as usize).saturating_sub(first as usize * 4);
        let whole = texels.len().is_multiple_of(stride) && (height.is_multiple_of(4) || height == left);
        assert!(whole && height <= left, "whole rows of blocks");
        assert!(blocks.len() >= height.div_ceil(4) * self.row_size(), "room for the blocks");
        Band {
            texels,
            width: self.width as usize,
            height,
            rows_before: first,
            out: blocks.as_mut_ptr(),
            level: i,
            looked: self.looked,
        }
    }
}
