//! What the header of a packet says of the blocks of one band.

use super::bits::HeaderBits;
use super::contributions::{Contributions, LONGEST_LENGTH, write_number};
use super::packet::Stop;
use super::states::{BlockState, NONE, Pair};
use super::tag_tree::TagTree;
use crate::codestream::BlockStyle;
use crate::general::memory::grow_by;

/// The part of a packet header that is about one band.
pub struct BandHeader<'a, 'b> {
    pub bits: &'a mut HeaderBits<'b>,
    /// Planes of the band, with those of a region of interest.
    pub planes: u32,
    pub style: BlockStyle,
    pub layer: u32,
    /// The number of the packet among those that have contributions, and the bytes that it brings until now.
    pub packet: u32,
    pub length: &'a mut usize,
    /// Where what it brings is kept, when a pixel needs it.
    pub contributions: Option<&'a mut Contributions>,
    /// The length of each piece that is not kept, when a proof wants to look at them.
    pub lengths: Option<&'a mut Vec<u8>>,
    /// Bytes of memory left.
    pub free: &'a mut usize,
    /// Counts what no encoder says: more passes than a block has planes for.
    pub oddities: &'a mut u32,
    /// Then the first of them ends it all: what is left of a header that makes no sense may be long.
    pub is_guess: bool,
    /// Steps taken so far, whatever they led to.
    pub steps: u64,
    /// Blocks that have their first contribution.
    pub filled: usize,
}

impl BandHeader<'_, '_> {
    /// Reads it, for `across` x `down` blocks. `pairs`: those of the blocks, and of the nodes of their trees.
    #[inline(always)]
    pub fn read(&mut self, (across, down): (u32, u32), tree: &TagTree, pairs: &mut [Pair]) -> Result<(), Stop> {
        let mut row = 0;
        while row < down {
            // the next row where something may still come: a node without a block speaks for all the rows that it covers
            let (mut column, mut next) = (0, u32::MAX);
            while column < across {
                self.steps += 1;
                let index = (row * across + column) as usize;
                let pair = pairs[index];
                let mut block;
                if BlockState::is_included(pair) {
                    next = row + 1;
                    if !self.bits.bit() {
                        column += 1;
                        continue;
                    }
                    block = BlockState::of(pair);
                } else {
                    if let Err(level) = tree.is_below(pairs, self.bits, (column, row), self.layer + 1) {
                        if self.bits.are_over() {
                            return Err(Stop::Cut);
                        }
                        // all the blocks under that node are left out as well
                        let after = |place: u32| ((place >> level) + 1) << level;
                        (column, next) = (after(column), next.min(after(row)));
                        continue;
                    }
                    next = row + 1;
                    let empty = tree.empty_planes(pairs, self.bits, (column, row)).ok_or(Stop::Cut)?;
                    // a block with too many has nothing to show, but its neighbours may be good
                    block = BlockState::new(self.planes.saturating_sub(empty));
                }
                self.block(&mut block)?;
                pairs[index] = block.pair();
                column += 1;
            }
            row = next;
        }
        Ok(())
    }

    /// What the packet brings to a block that it includes.
    #[inline(always)]
    pub fn block(&mut self, block: &mut BlockState) -> Result<(), Stop> {
        let more = self.bits.passes();
        let more_bits = self.bits.ones();
        if self.bits.are_over() {
            return Err(Stop::Cut);
        }
        // once a block, however many packets go on with it
        let most = 3 * block.planes;
        *self.oddities += u32::from(block.passes + more + 2 > most && (block.passes == 0 || block.passes + 2 <= most));
        if self.is_guess && *self.oddities > 0 {
            return Err(Stop::Cut);
        }
        block.add_length_bits(more_bits).ok_or(Stop::Cut)?;
        // (what follows a piece that is cut is of no use)
        let mut kept = self.contributions.as_deref_mut().filter(|_| !block.is_cut);
        let place = match &mut kept {
            Some(contributions) => contributions.begin(self.packet, *self.length, more, self.free)?,
            None => NONE,
        };
        // the new passes, by codeword segment
        let (mut passes, end) = (block.passes, block.passes + more);
        while passes < end {
            let some = (end - passes).min(self.style.passes_left(passes));
            let length = self.bits.long(block.length_bits() + some.ilog2()).ok_or(Stop::Cut)?;
            if let Some(contributions) = &mut kept {
                contributions.add_length(length);
            } else if let Some(lengths) = &mut self.lengths {
                grow_by(lengths, LONGEST_LENGTH, self.free)?;
                write_number(lengths, length.into());
            }
            *self.length += length as usize;
            passes += some;
        }
        if let Some(contributions) = kept {
            self.filled += usize::from(block.last == NONE);
            contributions.link(place, &mut block.last);
        }
        block.add_passes(more);
        Ok(())
    }
}
