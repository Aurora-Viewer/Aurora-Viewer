//! The list of the blocks that hold something, in the order in which the strips want them, and their bytes in one piece.

use super::Refusal;
use super::packets::Piece;
use super::{Block, Texture};
use crate::bands::{Content, RESOLUTIONS};
use crate::block::{PLANES, SIDE};

/// A block of the strip that is being listed.
#[derive(Clone, Copy)]
pub struct Found {
    block: Block,
    /// Where it is among the states of the packets, and among the contents of the layout.
    state: u32,
    place: u32,
}

impl Texture {
    /// Lists the blocks that the packets of `body` said something of. `start`: where `body` is in the file; `None` when it was in several
    /// parts, and so is not a part of the file.
    pub(super) fn list(&mut self, body: &[u8], start: Option<usize>) -> Result<(), Refusal> {
        let bands = self.layout.shape.steps.len();
        // by band, the next row of blocks; and the bytes that are to be put together so far
        let (mut rows, mut length) = ([0; 3 * RESOLUTIONS], 0);
        for strip in 0..self.layout.strips.len() {
            self.found.clear();
            for (band, row) in rows[..bands].iter_mut().enumerate() {
                let (resolution, down) = (self.grid.bands[band].resolution, self.grid.bands[band].down);
                while *row < down && usize::from(self.layout.readers_of_row(resolution, *row).in_order[0]) == strip {
                    self.find_row(band, *row, start)?;
                    *row += 1;
                }
            }
            // the longest first: a machine that has many blocks open at once then ends them all together
            self.order.clear();
            let keys = self.found.iter().zip(0..);
            self.order
                .extend(keys.map(|(found, number)| u64::from(!found.block.length) << 32 | number));
            self.order.sort_unstable();
            for &key in &self.order {
                let Found { mut block, state, place } = self.found[key as u32 as usize];
                let content = Content::new(self.blocks.len(), block.planes.into());
                self.layout.set_content(place as usize, content);
                if block.is_joined {
                    self.packets.states[state as usize].last = length;
                    block.at = length;
                    length += block.length;
                }
                self.blocks.push(block);
            }
            self.layout.strips[strip].needs = self.blocks.len();
        }
        if length > 0 {
            self.join(body, length as usize, start.is_none());
        }
        Ok(())
    }

    /// The blocks of a row of a band, in all the components.
    fn find_row(&mut self, number: usize, row: usize, start: Option<usize>) -> Result<(), Refusal> {
        let band = &self.grid.bands[number];
        let mut block = Block {
            width: SIDE as u8,
            height: (band.height - SIDE * row).min(SIDE) as u8,
            band: band.kind as u8,
            resolution: band.resolution as u8,
            row: row as u16,
            readers: self.layout.readers_of_row(band.resolution, row),
            ..Block::default()
        };
        for component in 0..self.layout.shape.components {
            // (else its states are those of another texture)
            if !self.packets.has_come[component][band.resolution] {
                continue;
            }
            block.component = component as u8;
            let first = component * self.grid.blocks + band.first + row * band.across;
            let place = self.layout.place_of(component, number, row, 0);
            for (column, state) in self.packets.states[first..][..band.across].iter().enumerate() {
                if state.passes() == 0 {
                    continue;
                }
                let planes = state.planes();
                if planes > band.taken_planes.into() {
                    return Err(Refusal(if planes > PLANES { "bit-planes" } else { "range" }));
                }
                self.found.push(Found {
                    block: Block {
                        width: (band.width - SIDE * column).min(SIDE) as u8,
                        planes: planes as u8,
                        passes: state.passes() as u8,
                        column: column as u16,
                        at: self.packets.only_piece(state) + start.unwrap_or(0) as u32,
                        length: state.length,
                        is_joined: state.pieces() > 1 || start.is_none(),
                        ..block
                    },
                    state: (first + column) as u32,
                    place: (place + column) as u32,
                });
            }
        }
        Ok(())
    }

    /// Puts together the bytes of the blocks that came in several pieces, `length` in all; those of every block when `all`.
    fn join(&mut self, body: &[u8], length: usize, all: bool) {
        if self.joined.len() < length {
            self.joined.resize(length.next_power_of_two(), 0);
        }
        let (pieces, states) = self.packets.pieces();
        for &Piece { block, at, length, .. } in pieces {
            let state = &mut states[block as usize];
            // (the blocks that a cut left with nothing are not in the list)
            if length > 0 && (state.pieces() > 1 || all) {
                self.joined[state.last as usize..][..length as usize].copy_from_slice(&body[at as usize..][..length as usize]);
                state.last += length;
            }
        }
    }
}
