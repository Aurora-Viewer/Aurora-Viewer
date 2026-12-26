//! Tag trees: how a packet header tells a number for each block of a precinct, the lowest ones of a neighbourhood first.
//!
//! The blocks of a band in a precinct have two trees of the same shape: in which layer a block comes first, and how many of its planes are
//! empty. The numbers of a node are a [`Pair`], one for each tree.

use super::bits::HeaderBits;
use super::states::Pair;

/// The most levels of a tree. A precinct has 2^15 samples a side at most and a block 4 at least, unless its precinct is smaller: that makes
/// 2^13 blocks a side.
pub const DEPTH: usize = 14;

/// The most empty planes above a block that are worth a look: no band has as many planes.
pub const EMPTY_PLANES: u32 = 1 << 20;

/// Zeros looked at together: as many as [`HeaderBits::zeros`] can.
const ZEROS: u32 = 48;

/// The shape of the two trees.
pub struct TagTree {
    /// The first node of each level, the leaves first, and how many the level has in a row.
    levels: [(u32, u32); DEPTH],
    depth: usize,
}

impl TagTree {
    /// Over `width` x `height` leaves, one at least.
    #[inline(always)]
    pub fn new(mut width: u32, mut height: u32) -> TagTree {
        let mut tree = TagTree {
            levels: [(0, 1); DEPTH],
            depth: 0,
        };
        let mut nodes = 0;
        loop {
            tree.levels[tree.depth] = (nodes, width);
            tree.depth += 1;
            if width * height <= 1 {
                return tree;
            }
            nodes += width * height;
            (width, height) = (width.div_ceil(2), height.div_ceil(2));
        }
    }

    /// The leaves and all the nodes above them.
    pub fn node_count(&self) -> usize {
        self.levels[self.depth - 1].0 as usize + 1
    }

    #[inline(always)]
    fn node(&self, level: usize, (column, row): (u32, u32)) -> usize {
        let (first, width) = self.levels[level];
        (first + (row >> level) * width + (column >> level)) as usize
    }

    /// Reads whether the layer that includes a block, which none did yet, is below `limit`. If it is not, gives the level of the node that
    /// said so, 0 being the leaves: all the blocks under it have the same answer, without another bit.
    ///
    /// A node is twice the lowest layer that is still possible under it, plus 1 once it is that one.
    #[inline(always)]
    pub fn is_below(&self, nodes: &mut [Pair], bits: &mut HeaderBits, block: (u32, u32), limit: u32) -> Result<(), usize> {
        let mut least = 0;
        for level in (0..self.depth).rev() {
            let node = &mut nodes[self.node(level, block)][0];
            if *node & 1 == 0 {
                let known = number_below(bits, least.max(*node >> 1), limit);
                *node = known.map_or(limit << 1, |layer| layer << 1 | 1);
                least = known.ok_or(level)?;
            } else {
                least = *node >> 1;
                if least >= limit {
                    return Err(level);
                }
            }
        }
        Ok(())
    }

    /// Reads how many planes of a block are empty; `None` when the bits are over, or say more than any band has.
    ///
    /// A node is 1 more than the least number under it, once that was read: always to its end, so that the leaves need none.
    #[inline(always)]
    pub fn empty_planes(&self, nodes: &mut [Pair], bits: &mut HeaderBits, block: (u32, u32)) -> Option<u32> {
        let mut least = 0;
        for level in (1..self.depth).rev() {
            let node = &mut nodes[self.node(level, block)][1];
            if *node == 0 {
                *node = number(bits, least, EMPTY_PLANES)? + 1;
            }
            least = *node - 1;
        }
        number(bits, least, EMPTY_PLANES)
    }
}

/// Reads the number of a node, `least` at least, as far as `limit`: `None` when it is that at least, or when the bits are over.
#[inline(always)]
pub fn number_below(bits: &mut HeaderBits, mut least: u32, limit: u32) -> Option<u32> {
    while least < limit && !bits.are_over() {
        let (zeros, is_known) = bits.zeros((limit - least).min(ZEROS));
        least += zeros;
        if is_known {
            return Some(least);
        }
    }
    None
}

/// Reads the number of a node, `least` at least, to its end: `None` when it is more than `most`, or when the bits are over.
#[inline(always)]
pub fn number(bits: &mut HeaderBits, mut least: u32, most: u32) -> Option<u32> {
    loop {
        let (zeros, is_known) = bits.zeros(ZEROS);
        least += zeros;
        if least > most || bits.are_over() {
            return None;
        }
        if is_known {
            return Some(least);
        }
    }
}
