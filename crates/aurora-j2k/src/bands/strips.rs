//! The strips that a picture is cut into, and which rows of its blocks each of them reads.
//!
//! A level of the wavelets makes its rows out of pairs, a low row then a high one. Its rows `2 n` and `2 n + 1` read the pairs `n - 2` to
//! `n + 2` and no others (with the 9/7; the 5/3 reads fewer, and is held to the same). So a strip can start anywhere: it reads two more
//! pairs above and below, a level after the other.

#[cfg(test)]
mod tests;

use super::across;
use std::ops::Range;

/// Rows of a strip: those of a row of blocks of the finest level.
pub const ROWS: usize = 128;
/// A strip lies so many rows above its blocks: what it reads past its last row is still in its own blocks for the two finest levels.
pub const LEAD: usize = 16;
/// Levels that the strips make, the picture and its first mips: `LEAD` halved that often is still a whole row. The next ones are for
/// [`finish`](super::finish).
pub const LEVELS_BY_STRIP: usize = LEAD.trailing_zeros() as usize + 1;
/// The most resolutions: a side of 2^14 is a single sample after fourteen halvings, and a file may have two more.
pub const RESOLUTIONS: usize = 17;

/// A strip of the picture.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Strip {
    /// Made in order, it waits for that many blocks from the start of the list, those of the strips before it included.
    pub needs: usize,
    /// Its rows of pixels. They start on a multiple of 16.
    pub rows: Range<usize>,
}

/// How many strips there are for `height` rows and so many levels of wavelets. A short rest goes with the last one.
pub fn count(height: usize, depth: usize) -> usize {
    if depth == 0 {
        height.div_ceil(ROWS / 2)
    } else {
        ((height + ROWS / 2) / ROWS).max(1)
    }
}

/// The rows of a strip. Without wavelets nothing waits for the rows below: they are the 64 rows of its blocks.
pub fn rows(strip: usize, height: usize, depth: usize) -> Range<usize> {
    let count = count(height, depth);
    let start = |strip: usize| match strip {
        0 => 0,
        _ if strip >= count => height,
        _ if depth == 0 => ROWS / 2 * strip,
        _ => ROWS * strip - LEAD,
    };
    start(strip)..start(strip + 1)
}

/// The pairs that make rows `rows` of a level of `height` rows. An even number of them first: the loops go two by two.
fn pairs_around(rows: &Range<usize>, height: usize) -> Range<usize> {
    // the mirror at the bottom gives the last rows once more: it never reaches above what they read already
    let first = (rows.start / 2).saturating_sub(2);
    let end = rows.end.div_ceil(2) + 2;
    first / 2 * 2..end.next_multiple_of(2).min(height.div_ceil(2))
}

/// For a level that goes on from where it stopped: the pairs up to those that make its first `rows` rows, by whole cells of the blocks.
fn pairs_up_to(rows: usize, height: usize) -> usize {
    if rows == 0 {
        return 0;
    }
    let end = rows.div_ceil(2) + 2;
    end.next_multiple_of(across::ROWS).min(height.div_ceil(2))
}

/// The pairs of rows that a strip reads, by resolution: `[r]` for the bands that lead to resolution `r`, `[0]` for the coarsest low band.
pub type Reads = [Range<usize>; RESOLUTIONS];

/// What a strip reads: on its own, or after the strip before it. `sizes`: columns and rows of each resolution, the coarsest first.
pub fn reads(strip: usize, sizes: &[[usize; 2]], alone: bool) -> Reads {
    let mut all: Reads = std::array::from_fn(|_| 0..0);
    let depth = sizes.len() - 1;
    let height = |resolution: usize| sizes[resolution][1];
    let mut wanted = rows(strip, height(depth), depth);
    if depth == 0 {
        all[0] = wanted;
        return all;
    }
    // the low rows of the pairs of a level are the rows of the level above
    if alone {
        for resolution in (1..=depth).rev() {
            wanted = pairs_around(&wanted, height(resolution));
            all[resolution] = wanted.clone();
        }
    } else {
        // the finest level goes to the end of its blocks, so that their cells are free after the strip
        let (pairs, last) = (height(depth).div_ceil(2), count(height(depth), depth));
        let end = |strip: usize| if strip + 1 == last { pairs } else { ROWS / 2 * (strip + 1) };
        all[depth] = if strip == 0 { 0 } else { end(strip - 1) }..end(strip);
        for resolution in (1..depth).rev() {
            let wanted = &all[resolution + 1];
            all[resolution] = pairs_up_to(wanted.start, height(resolution))..pairs_up_to(wanted.end, height(resolution));
        }
    }
    all[0] = all[1].clone();
    all
}
