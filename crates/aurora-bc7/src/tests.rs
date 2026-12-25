//! What the crate promises, on made-up pictures, by every set of instructions that
//! the processor has.

mod interface;
mod limits;
mod parts;
pub(crate) mod pictures;
mod reading;
pub(crate) mod reference;
mod same_blocks;
mod verdict;

use crate::*;

/// The levels of a chain as [`encode_into`] takes them.
fn views(levels: &Chain) -> Vec<(u32, u32, &[u8])> {
    levels
        .iter()
        .map(|(width, height, texels)| (*width, *height, &texels[..]))
        .collect()
}

/// Bytes of the blocks of a chain.
fn size_of(levels: &Chain) -> usize {
    levels.iter().map(|(width, height, _)| level_size(*width, *height).unwrap()).sum()
}
