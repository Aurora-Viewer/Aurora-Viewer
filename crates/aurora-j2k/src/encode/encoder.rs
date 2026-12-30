// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llimage/llimage.h, llkdu/llimagej2ckdu.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! From a picture to its file, phase after phase: the pixels to the bit-planes of the blocks, these to code strings, and the strings to
//! layers.
//!
//! The layers end where those of Firestorm's release builds do (`LLImageJ2CKDU::encodeImpl`, indra/llkdu/llimagej2ckdu.cpp, originally LGPL
//! 2.1): after 600 bytes, 2,000, four times more each, and an eighth of the pixels.

use super::Picture;
use super::bands::Layout;
use super::bit_planes::Blocks;
use super::choice::{Choice, Outlook};
use super::instructions::Instructions;
use super::layers::Layers;
use super::markers;
use super::packets::Packets;
use super::rounds::CodedBlocks;
use super::transform::transform;

#[cfg(test)]
mod tests;

/// The most rounds of coding for a lossy picture. Of 26,400 made-up ones, none has taken more than four; of 1,500 large ones, more than
/// six (measured 2026-12-23).
const MOST_ROUNDS: usize = 8;

/// The end of the first layer, and that of the second one, in bytes of the file. Each of the next ones ends four times further.
const FIRST_LAYER: usize = 600;
const SECOND_LAYER: usize = 2000;
/// How many times smaller than its pixels a lossy file is, at least.
const COMPRESSION: usize = 8;

/// A lossy file that has more than a hundredth of its room left is made again, with small passes at its end that nothing had asked for.
/// That is for small pictures: at 64 x 64 and 128 x 128, some had up to 6 % left, and were up to 0.25 dB behind what they are now (measured
/// 2026-12-23). For less than a hundredth, a code string that goes on may take more in the layers before than it gives at the end.
const MUCH_ROOM: usize = 100;

/// The file of a picture, through the colour transform or not.
pub fn file(instructions: Instructions, picture: &Picture, lossless: bool, colour: bool) -> Vec<u8> {
    let mut encoder = Encoder::new(instructions, picture, lossless, colour);
    let mut ends = layer_ends(picture.pixels.len(), lossless);
    let layers = ends.len();
    let mut file = Vec::with_capacity(picture.pixels.len() / if lossless { 2 } else { COMPRESSION } + 1024);
    let tile = markers::open(&mut file, &encoder.layout, layers as u8);
    let start = file.len();
    let mut packets = encoder.packets();
    // where the last layer that has an end may stop, at the latest
    let mut last = *ends.iter().flatten().last().expect("the first layer has an end");
    let mut choice = None;
    if lossless {
        encoder.code(layers, None);
    } else {
        let room = last - start - markers::END.len();
        let chosen = encoder.code_what_is_worth_it(layers, room);
        let enough = encoder.enough(&chosen, layers, room, &mut packets);
        last = start + enough;
        // (a file that does not need its room has no end to fill)
        choice = (enough == room).then_some((chosen, start + room));
    }
    for end in ends.iter_mut().rev().flatten() {
        *end = (*end).min(last).saturating_sub(start);
        // (a layer that adds nothing still takes a byte for each packet)
        last = last.saturating_sub(encoder.layout.packets());
    }
    let packets = encoder.write(packets, &ends, &mut file);
    if let Some((mut choice, end)) = choice {
        let gap = end - file.len();
        let (coded, passes) = (|block| encoder.coded.of(block), |block| packets.passes(block));
        if gap > (end - start) / MUCH_ROOM && choice.fill_the_end(gap, coded, passes) {
            encoder.code(layers, Some(&mut choice));
            // from the start: code strings that go on may have changed, even in the first layers
            file.truncate(start);
            encoder.write(encoder.packets(), &ends, &mut file);
        }
    }
    markers::close_tile(&mut file, tile);
    file
}

/// A picture on its way to its file.
struct Encoder {
    instructions: Instructions,
    layout: Layout,
    blocks: Blocks,
    coded: CodedBlocks,
}

impl Encoder {
    /// Brings the pixels to the blocks, of which nothing is coded yet.
    fn new(instructions: Instructions, picture: &Picture, lossless: bool, colour: bool) -> Self {
        let mut layout = Layout::of(picture.width, picture.height, picture.components, lossless, colour);
        let blocks = if lossless {
            transform::<i16>(instructions, &layout, picture.pixels)
        } else {
            transform::<f32>(instructions, &layout, picture.pixels)
        };
        layout.settle(|block| blocks.of(block).planes());
        Encoder {
            instructions,
            coded: CodedBlocks::new(&layout.bands),
            blocks,
            layout,
        }
    }

    /// Empty packets for the blocks.
    fn packets(&self) -> Packets {
        let lacking = self.layout.bands.iter().flat_map(|band| {
            band.blocks().map(|block| match self.blocks.of(block).planes() {
                0 => u8::MAX,
                planes => (band.planes - planes) as u8,
            })
        });
        Packets::new(&self.layout.bands, lacking)
    }

    /// Codes the blocks further: as far as `choice` says, or all their passes.
    fn code(&mut self, layers: usize, choice: Option<&mut Choice>) {
        self.coded.code(self.instructions, &self.layout.bands, &self.blocks, layers, choice);
    }

    /// Codes the passes that a file needs whose packets take `room` bytes at most.
    fn code_what_is_worth_it(&mut self, layers: usize, room: usize) -> Choice {
        let mut choice = Choice::new(layers, self.layout.packets(), room);
        for band in &self.layout.bands {
            for block in band.blocks() {
                let (width, height) = band.size_of(block);
                let block = self.blocks.of(block);
                choice.push(&Outlook {
                    samples: width * height,
                    counts: block.counts(),
                    pairs: block.pairs(),
                    weight: band.weight as f32,
                    // (a file of one layer has room for everything)
                    lowest_is_fine: layers > 1,
                });
            }
        }
        choice.guess();
        for round in 1.. {
            self.code(layers, Some(&mut choice));
            if round == MOST_ROUNDS || !choice.correct(|block| self.coded.of(block)) {
                break;
            }
        }
        choice
    }

    /// How many bytes the packets should take: `room` at most, and no more than all the passes that a quantiser with a step of one grey
    /// level would give. `packets` are empty, and are so again afterwards.
    fn enough(&self, choice: &Choice, layers: usize, room: usize, packets: &mut Packets) -> usize {
        // what the coarse passes take in one layer, and a quarter more for the headers of several
        let mut bytes = 0.0;
        for block in 0..self.blocks.len() {
            let (passes, own) = choice.coarse(block, &self.coded.of(block));
            if passes > 0 {
                packets.add(block, passes as u8, own as u32, usize::MAX);
                bytes += own;
            }
        }
        // (up: what was added and taken off again may leave a hair less than a whole number)
        let size = bytes.ceil() as usize + packets.header_bytes() * 5 / 4 + (layers - 1) * self.layout.packets();
        packets.undo();
        // (that is a guess, more or less: a picture that nearly fills the room has all of it)
        if size + size / 10 < room { size } else { room }
    }

    /// Fills the layers and appends their `packets`, which are empty so far. `ends`: how many bytes the packets of the layers up to each
    /// may take; `None` for all that is left. Gives the packets back, with all that the file has.
    fn write(&self, mut packets: Packets, ends: &[Option<usize>], file: &mut Vec<u8>) -> Packets {
        let coded = &self.coded;
        let mut layers = Layers::new((0..self.blocks.len()).map(|block| coded.of(block).corners));
        let first = file.len();
        for (layer, end) in ends.iter().enumerate() {
            let from = file.len();
            let Some(end) = end else {
                for block in 0..self.blocks.len() {
                    let lengths = coded.of(block).lengths;
                    if let Some(&bytes) = lengths.last()
                        && lengths.len() > packets.passes(block).into()
                    {
                        packets.add(block, lengths.len() as u8, bytes, usize::MAX);
                    }
                }
                packets.write(file, |block| coded.string(block));
                packets.keep();
                continue;
            };
            let mut room = (first + end).saturating_sub(from);
            loop {
                let any = layers.fill(&mut packets, room, layer + 1 == ends.len());
                packets.write(file, |block| coded.string(block));
                let over = (file.len() - from).saturating_sub(room);
                if over == 0 || !any {
                    break;
                }
                // the bytes FF of the headers have cost more than what was kept for them
                room = room.saturating_sub(over);
                file.truncate(from);
                layers.undo();
                packets.undo();
            }
            packets.keep();
        }
        packets
    }
}

/// Where the layers of a file end whose pixels take `raw` bytes: a viewer asks for the first 600 bytes of a texture, then for more as it is
/// seen from nearer. A lossless file has a last layer with all that is left.
fn layer_ends(raw: usize, lossless: bool) -> Vec<Option<usize>> {
    let mut ends = vec![Some(FIRST_LAYER)];
    let mut end = SECOND_LAYER;
    while end < raw / COMPRESSION {
        ends.push(Some(end));
        end *= 4;
    }
    if raw / COMPRESSION > FIRST_LAYER {
        ends.push(Some(raw / COMPRESSION));
    }
    if lossless {
        ends.push(None);
    }
    ends
}
