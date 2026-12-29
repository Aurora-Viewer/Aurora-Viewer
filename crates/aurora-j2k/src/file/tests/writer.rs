//! A writer of files for the tests: it writes blocks as annexes A and B of the standard ask, and knows what a reader must find in the file,
//! whole or cut. It shares nothing with the reader.

use crate::block::SIDE;
use crate::witness::blocks::Dice;
use std::ops::Range;

/// What the main header says.
#[derive(Clone, Debug)]
pub struct Header {
    pub width: usize,
    pub height: usize,
    pub components: usize,
    pub levels: usize,
    pub layers: usize,
    pub is_by_resolution: bool,
    pub lossless: bool,
    pub has_colour_transform: bool,
    pub guard_bits: usize,
    /// By band, in the order of [`Header::bands`]: the exponent and the mantissa of its quantiser step.
    pub steps: Vec<(usize, usize)>,
    /// Only the first step is written, the others follow from it.
    pub is_derived: bool,
    /// A packet that brings nothing is a single bit. Else some of them say of each block that it brings nothing.
    pub is_terse: bool,
}

/// A band: the resolution that it leads to, and its kind: 0 LL, 1 HL, 2 LH, 3 HH.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Band {
    pub resolution: usize,
    pub kind: usize,
}

/// A block, and what each layer brings of it: so many passes, in so many bytes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Block {
    pub component: usize,
    pub band: Band,
    pub row: usize,
    pub column: usize,
    pub width: usize,
    pub height: usize,
    /// Its bit-planes, without the empty ones above them. (0, or a number that wraps below 0: more empty ones than its band has planes.)
    pub planes: usize,
    pub layers: Vec<(usize, Vec<u8>)>,
}

/// Bytes that a packet brings to a block: its number, the layer, and where they are in the file.
pub struct Piece {
    pub block: usize,
    pub layer: usize,
    pub at: Range<usize>,
}

pub struct Packet {
    pub component: usize,
    pub resolution: usize,
    /// Where its header has said everything.
    pub header_end: usize,
    pub pieces: Vec<Piece>,
}

/// A file, and what is where in it.
pub struct File {
    pub bytes: Vec<u8>,
    pub packets: Vec<Packet>,
    /// Where the bytes of the first tile-part start.
    pub start: usize,
    /// It is in one part, whose length its header tells.
    pub is_plain: bool,
}

impl Header {
    pub fn bands(&self) -> Vec<Band> {
        let of_level = |resolution: usize| [1, 2, 3].map(|kind| Band { resolution, kind });
        let coarsest = Band { resolution: 0, kind: 0 };
        std::iter::once(coarsest).chain((1..=self.levels).flat_map(of_level)).collect()
    }

    /// The exponent and the mantissa of the step of a band (E.1.1).
    pub fn step(&self, number: usize) -> (usize, usize) {
        let (exponent, mantissa) = self.steps[if self.is_derived { 0 } else { number }];
        let levels_below = if self.is_derived {
            self.bands()[number].resolution.saturating_sub(1)
        } else {
            0
        };
        (exponent - levels_below, mantissa)
    }

    /// The planes of a band, empty ones included (equation E-2).
    pub fn most_planes(&self, number: usize) -> usize {
        self.guard_bits + self.step(number).0 - 1
    }

    /// Columns and rows of a band: its samples lie on one column in `2^n` of the picture, and one row, half that further for the high ones.
    pub fn size_of(&self, band: Band) -> [usize; 2] {
        let halvings = self.levels - band.resolution.saturating_sub(1);
        [(self.width, band.kind & 1), (self.height, band.kind >> 1)]
            .map(|(side, is_high)| ((is_high << halvings >> 1)..side).step_by(1 << halvings).count())
    }

    /// All the blocks, that hold nothing yet: by component, then band, row and column.
    pub fn blocks(&self) -> Vec<Block> {
        let mut blocks = Vec::new();
        for (component, band) in (0..self.components).flat_map(|component| self.bands().into_iter().map(move |band| (component, band))) {
            let [width, height] = self.size_of(band);
            for (row, column) in (0..height.div_ceil(SIDE)).flat_map(|row| (0..width.div_ceil(SIDE)).map(move |column| (row, column))) {
                blocks.push(Block {
                    component,
                    band,
                    row,
                    column,
                    width: (width - SIDE * column).min(SIDE),
                    height: (height - SIDE * row).min(SIDE),
                    planes: 1,
                    layers: vec![(0, Vec::new()); self.layers],
                });
            }
        }
        blocks
    }

    /// The segments of the main header, and those that a tile-part may have: some that are needed, and others that change nothing.
    fn segments(&self, dice: &mut Dice) -> [Vec<Vec<u8>>; 2] {
        let long = |value: usize| (value as u32).to_be_bytes();
        let short = |value: usize| (value as u16).to_be_bytes();
        let segment = |marker: u8, held: Vec<u8>| [&[0xFF, marker], &short(held.len() + 2)[..], &held].concat();
        let tile = [
            self.width + dice.below(2) * dice.below(100),
            self.height + dice.below(2) * dice.below(100),
        ];
        let sides = [[self.width, self.height], [0, 0], tile, [0, 0]].concat();
        let size = [
            vec![0; 2],
            sides.iter().flat_map(|&side| long(side)).collect(),
            short(self.components).to_vec(),
            [7, 1, 1].repeat(self.components),
        ];
        let layers = short(self.layers);
        let blocks = vec![self.levels as u8, 4, 4, 0, self.lossless.into()];
        let general = vec![
            0,
            self.is_by_resolution.into(),
            layers[0],
            layers[1],
            self.has_colour_transform.into(),
        ];
        let style = (self.guard_bits << 5) as u8 | if self.lossless { 0 } else { 2 - u8::from(self.is_derived) };
        let steps = self.steps.iter().flat_map(|&(exponent, mantissa)| {
            let both = short(exponent << 11 | mantissa);
            both[..if self.lossless { 1 } else { 2 }].to_vec()
        });
        let quantiser: Vec<u8> = std::iter::once(style).chain(steps).collect();
        let coding = [general, blocks.clone()].concat();
        // the same settings once more, for one component
        let component = dice.below(self.components) as u8;
        let again = [
            segment(0x53, [vec![component, 0], blocks].concat()),
            segment(0x5D, [vec![component], quantiser.clone()].concat()),
        ];
        let comment = segment(0x64, [vec![0, 1], b"made up".to_vec()].concat());
        let some = |dice: &mut Dice, all: Vec<Vec<u8>>| all.into_iter().filter(|_| dice.one_in(4)).collect::<Vec<_>>();
        let (needed, settings) = (segment(0x51, size.concat()), vec![segment(0x52, coding), segment(0x5C, quantiser)]);
        let lengths = segment(0x55, vec![0, 0x40, 0, 0, 0, 0]);
        let packet_lengths = segment(0x58, vec![0, 1, 2, 3]);
        [
            [
                vec![needed],
                some(dice, vec![comment.clone()]),
                settings.clone(),
                some(dice, again.to_vec()),
                some(dice, vec![lengths]),
            ]
            .concat(),
            [
                some(dice, settings),
                some(dice, again.to_vec()),
                some(dice, vec![comment, packet_lengths]),
            ]
            .concat(),
        ]
    }
}

/// The bits of a packet header: after a byte FF, the first bit of the next one is a zero (B.10.1).
#[derive(Default)]
pub struct Bits {
    bytes: Vec<u8>,
    free: usize,
}

impl Bits {
    fn push(&mut self, bit: bool) {
        if self.free == 0 {
            self.free = if self.bytes.last() == Some(&0xFF) { 7 } else { 8 };
            self.bytes.push(0);
        }
        self.free -= 1;
        if let Some(last) = self.bytes.last_mut() {
            *last |= u8::from(bit) << self.free;
        }
    }

    pub fn number(&mut self, value: usize, bits: usize) {
        for bit in (0..bits).rev() {
            self.push(value >> bit & 1 == 1);
        }
    }

    /// A number of coding passes, table B.4.
    pub fn passes(&mut self, passes: usize) {
        match passes {
            1 => self.number(0, 1),
            2 => self.number(0b10, 2),
            3..=5 => self.number(0b1100 | (passes - 3), 4),
            6..=36 => self.number(0b1111 << 5 | (passes - 6), 9),
            _ => self.number(0b1_1111_1111 << 7 | (passes - 37), 16),
        }
    }

    /// The bytes of the header, and how many of them say something: a header never ends with an FF.
    pub fn end(mut self) -> (Vec<u8>, usize) {
        let said = self.bytes.len();
        if self.bytes.last() == Some(&0xFF) {
            self.bytes.push(0);
        }
        (self.bytes, said)
    }
}

/// A tag tree (B.10.2): by level, the leaves first, its nodes in a row and all of them.
struct Tree {
    levels: Vec<(usize, Vec<Node>)>,
}

#[derive(Clone, Copy)]
struct Node {
    value: usize,
    /// It is this much at least, as the header said so far; or this, once that is known.
    told: usize,
    is_known: bool,
}

impl Tree {
    fn new(across: usize, leaves: impl Iterator<Item = usize>) -> Tree {
        let node = |value| Node {
            value,
            told: 0,
            is_known: false,
        };
        let mut levels = vec![(across, leaves.map(node).collect::<Vec<_>>())];
        while let Some((across, nodes)) = levels.last().filter(|(_, nodes)| nodes.len() > 1) {
            let (half, down) = (across.div_ceil(2), nodes.len() / across);
            let least = |n: usize| {
                let under = nodes
                    .iter()
                    .enumerate()
                    .filter(|(place, _)| place / across / 2 * half + place % across / 2 == n);
                under.map(|(_, node)| node.value).min().unwrap_or(0)
            };
            levels.push((half, (0..half * down.div_ceil(2)).map(|n| node(least(n))).collect()));
        }
        Tree { levels }
    }

    /// Says whether the value of a leaf is below `limit`, and what it is if so.
    fn tell(&mut self, bits: &mut Bits, row: usize, column: usize, limit: usize) {
        let mut least = 0;
        for (level, (across, nodes)) in self.levels.iter_mut().enumerate().rev() {
            let node = &mut nodes[(row >> level) * *across + (column >> level)];
            node.told = node.told.max(least);
            while node.told < limit && !node.is_known {
                node.is_known = node.told == node.value;
                bits.push(node.is_known);
                node.told += usize::from(!node.is_known);
            }
            least = node.told;
        }
    }
}

/// What the packets said so far of the blocks of a band, from number `first` on.
struct Told {
    first: usize,
    count: usize,
    first_layers: Tree,
    empty_planes: Tree,
    length_bits: Vec<usize>,
}

/// The header of a packet, how many of its bytes say something, and which blocks it has passes of.
fn packet(all: &mut [Told], blocks: &[Block], layer: usize, is_terse: bool, dice: &mut Dice) -> ((Vec<u8>, usize), Vec<usize>) {
    let mut bits = Bits::default();
    let has_any = |told: &Told| blocks[told.first..][..told.count].iter().any(|block| block.layers[layer].0 > 0);
    if !all.iter().any(has_any) && (is_terse || !dice.one_in(5)) {
        bits.push(false);
        return (bits.end(), Vec::new());
    }
    bits.push(true);
    let mut brought = Vec::new();
    for told in all {
        for n in 0..told.count {
            let block = &blocks[told.first + n];
            let (passes, length) = (block.layers[layer].0, block.layers[layer].1.len());
            let has_come = block.layers[..layer].iter().any(|(passes, _)| *passes > 0);
            if has_come {
                bits.push(passes > 0);
            } else {
                told.first_layers.tell(&mut bits, block.row, block.column, layer + 1);
            }
            if passes == 0 {
                continue;
            }
            brought.push(told.first + n);
            if !has_come {
                told.empty_planes.tell(&mut bits, block.row, block.column, usize::MAX);
            }
            bits.passes(passes);
            // B.10.7: as many bits as the length needs, or a few more
            let (length_bits, of_passes) = (&mut told.length_bits[n], passes.ilog2() as usize);
            let needed = (usize::BITS - length.leading_zeros()) as usize;
            let spare = if *length_bits < 12 && dice.one_in(9) { dice.below(3) } else { 0 };
            let more = needed.saturating_sub(*length_bits + of_passes) + spare;
            (0..more).for_each(|_| bits.push(true));
            bits.push(false);
            *length_bits += more;
            bits.number(length, *length_bits + of_passes);
        }
    }
    (bits.end(), brought)
}

/// Writes a file that holds `blocks`, all those of [`Header::blocks`] in their order.
pub fn write(header: &Header, blocks: &[Block], dice: &mut Dice) -> File {
    let bands = header.bands();
    // by component, then by resolution
    let mut told: Vec<Vec<Vec<Told>>> = Vec::new();
    let mut first = 0;
    for _ in 0..header.components {
        let mut resolutions: Vec<Vec<Told>> = (0..=header.levels).map(|_| Vec::new()).collect();
        for (number, &band) in bands.iter().enumerate() {
            let [across, down] = header.size_of(band).map(|samples| samples.div_ceil(SIDE));
            let of_band = &blocks[first..][..across * down];
            let first_layer = |block: &Block| block.layers.iter().position(|(passes, _)| *passes > 0).unwrap_or(header.layers);
            if !of_band.is_empty() {
                resolutions[band.resolution].push(Told {
                    first,
                    count: of_band.len(),
                    first_layers: Tree::new(across, of_band.iter().map(first_layer)),
                    empty_planes: Tree::new(
                        across,
                        of_band.iter().map(|block| header.most_planes(number).wrapping_sub(block.planes)),
                    ),
                    length_bits: vec![3; of_band.len()],
                });
            }
            first += of_band.len();
        }
        told.push(resolutions);
    }

    let (layers, resolutions) = (0..header.layers, 0..=header.levels);
    let order: Vec<(usize, usize)> = if header.is_by_resolution {
        resolutions
            .flat_map(|resolution| layers.clone().map(move |layer| (layer, resolution)))
            .collect()
    } else {
        layers
            .flat_map(|layer| resolutions.clone().map(move |resolution| (layer, resolution)))
            .collect()
    };
    let order: Vec<_> = order
        .into_iter()
        .flat_map(|(layer, resolution)| (0..header.components).map(move |n| (layer, resolution, n)))
        .collect();
    let [main, of_parts] = header.segments(dice);
    let mut bytes = [vec![0xFF, 0x4F], main.concat()].concat();
    let mut packets = Vec::new();
    let mut start = 0;
    // a part of the tile ends after any packet
    let count = 1 + dice.below(3) * dice.below(4);
    let ends: Vec<usize> = (1..=count)
        .map(|part| if part == count { order.len() } else { dice.below(order.len() + 1) })
        .collect();
    let mut next = 0;
    let mut is_plain = count == 1;
    for (part, end) in ends.into_iter().enumerate() {
        let at = bytes.len();
        // (its length comes once it is known)
        bytes.extend([0xFF, 0x90, 0, 10, 0, 0, 0, 0, 0, 0, part as u8, count as u8]);
        for segment in &of_parts {
            // settings are for the first one
            if part == 0 || matches!(segment[1], 0x64 | 0x58) {
                bytes.extend(segment);
            }
        }
        bytes.extend([0xFF, 0x93]);
        if part == 0 {
            start = bytes.len();
        }
        for &(layer, resolution, component) in order.get(next..end).unwrap_or(&[]) {
            let ((packet_header, said), brought) = packet(&mut told[component][resolution], blocks, layer, header.is_terse, dice);
            let header_end = bytes.len() + said;
            bytes.extend(packet_header);
            let pieces = brought.into_iter().map(|block| {
                let at = bytes.len();
                bytes.extend(&blocks[block].layers[layer].1);
                Piece {
                    block,
                    layer,
                    at: at..bytes.len(),
                }
            });
            let pieces = pieces.collect();
            packets.push(Packet {
                component,
                resolution,
                header_end,
                pieces,
            });
        }
        next = next.max(end);
        // the last part may leave it to the end of the file
        let is_told = part + 1 < count || !dice.one_in(8);
        is_plain &= is_told;
        if is_told {
            let length = (bytes.len() - at) as u32;
            bytes[at + 6..at + 10].copy_from_slice(&length.to_be_bytes());
        }
    }
    bytes.extend([0xFF, 0xD9]);
    File {
        bytes,
        packets,
        start,
        is_plain,
    }
}

impl File {
    /// What its first `length` bytes say of the resolutions up to `kept` and of the first four components: the blocks that have passes,
    /// each with a single layer that holds all of them; and whether no packet of these resolutions is missing.
    pub fn held(&self, blocks: &[Block], length: usize, kept: usize) -> (Vec<Block>, bool) {
        let mut held: Vec<Option<Block>> = vec![None; blocks.len()];
        let last = self.packets.iter().rposition(|packet| packet.resolution <= kept);
        let needed = &self.packets[..last.map_or(0, |last| last + 1)];
        for packet in needed.iter().take_while(|packet| packet.header_end <= length) {
            // passes that take no byte are there as soon as the header is
            for piece in packet.pieces.iter().filter(|piece| piece.at.end <= length || piece.at.is_empty()) {
                let block = &blocks[piece.block];
                if packet.resolution > kept || packet.component >= 4 {
                    continue;
                }
                let of_block = held[piece.block].get_or_insert_with(|| Block {
                    layers: vec![(0, Vec::new())],
                    ..block.clone()
                });
                of_block.layers[0].0 += block.layers[piece.layer].0;
                of_block.layers[0].1.extend(&self.bytes[piece.at.clone()]);
            }
        }
        let is_whole = |packet: &Packet| packet.pieces.last().map_or(packet.header_end, |piece| piece.at.end) <= length;
        (held.into_iter().flatten().collect(), needed.iter().all(is_whole))
    }
}
