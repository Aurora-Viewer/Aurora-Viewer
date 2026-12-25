//! Files with every option of Part 1, made up for the tests: a slow and plain encoder, written from the standard and apart from the
//! decoder. The order of the packets comes from the loops that the standard writes, the wavelets go one line at a time, and what a file
//! must decode to is worked out from the samples that it was made from.

mod arithmetic;
pub mod bits;
pub mod block;
pub mod by_hand;
pub mod choices;
pub mod codestream;
pub mod expected;
pub mod options;
pub mod packets;
mod picture;
pub mod random;
pub mod rect;
mod tile;
mod wavelet;

use crate::witness::blocks::Dice;
use expected::Pixels;
use options::Options;
use std::ops::RangeInclusive;

/// A number of a range.
pub fn within(dice: &mut Dice, range: RangeInclusive<u64>) -> u64 {
    range.start() + dice.below((range.end() - range.start()) as usize + 1) as u64
}

/// A file, and what it was made from.
pub struct Example {
    pub options: Options,
    pub samples: Vec<Vec<i64>>,
    pub file: Vec<u8>,
}

impl Example {
    pub fn new(options: Options) -> Example {
        let samples = picture::samples(&options);
        let file = codestream::encode(&options, &samples);
        Example { options, samples, file }
    }

    /// A file with one choice of [`choices`], by its name.
    pub fn named(name: &str, seed: u64, is_reversible: bool) -> Example {
        Example::new(choices::named(name, seed, is_reversible))
    }

    /// The pixels that it must give, when they are known.
    pub fn expected(&self, discard: u32) -> Option<Pixels> {
        expected::expected(&self.options, &self.samples, discard)
    }
}
