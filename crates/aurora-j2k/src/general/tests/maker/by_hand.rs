//! Files written header by header: they may ask for what no encoder would.

use super::bits::{BitWriter, TagTree};
use super::codestream::{EOC, SOC, SOD, segment};
use super::packets::{length_bits_for, tell_lengths, tell_passes};

/// The main header of a file whose settings are the same for everything, with the 5/3 wavelet.
#[derive(Clone)]
pub struct Header {
    pub size: (u32, u32),
    pub tile: (u32, u32),
    pub components: usize,
    /// Of all the components but the first one.
    pub step: (u8, u8),
    pub depth: u8,
    pub order: u8,
    pub layers: u16,
    pub levels: u8,
    /// log2 of the sides of a block, and of a precinct.
    pub block: (u8, u8),
    pub precinct: Option<u8>,
    pub block_style: u8,
    pub guard_bits: u8,
    /// Of each band. The planes are as many, and the guard bits, less one.
    pub exponent: Option<u8>,
}

impl Default for Header {
    fn default() -> Header {
        Header {
            size: (256, 256),
            tile: (256, 256),
            components: 3,
            step: (1, 1),
            depth: 8,
            order: 0,
            layers: 1,
            levels: 5,
            block: (6, 6),
            precinct: None,
            block_style: 0,
            guard_bits: 2,
            exponent: None,
        }
    }
}

impl Header {
    /// With one tile.
    pub fn of_one_tile(width: u32, height: u32) -> Header {
        Header {
            size: (width, height),
            tile: (width, height),
            ..Header::default()
        }
    }

    pub fn tile_count(&self) -> u32 {
        self.size.0.div_ceil(self.tile.0) * self.size.1.div_ceil(self.tile.1)
    }

    /// What COD and COC end with.
    pub fn style(&self) -> Vec<u8> {
        let mut bytes = vec![self.levels, self.block.0 - 2, self.block.1 - 2, self.block_style, 1];
        if let Some(side) = self.precinct {
            bytes.resize(bytes.len() + usize::from(self.levels) + 1, side << 4 | side);
        }
        bytes
    }

    /// The file up to its first tile-part.
    pub fn start(&self) -> Vec<u8> {
        let mut file = SOC.to_vec();
        let mut size = vec![0, 0];
        let sides = [self.size.0, self.size.1, 0, 0, self.tile.0, self.tile.1, 0, 0];
        size.extend(sides.iter().flat_map(|side| side.to_be_bytes()));
        size.extend((self.components as u16).to_be_bytes());
        size.extend([self.depth - 1, 1, 1]);
        size.extend([self.depth - 1, self.step.0, self.step.1].repeat(self.components - 1));
        segment(&mut file, 0xFF51, &size);
        let [high, low] = self.layers.to_be_bytes();
        let own = [self.precinct.is_some().into(), self.order, high, low, 0];
        segment(&mut file, 0xFF52, &[&own[..], &self.style()].concat());
        let exponent = self.exponent.unwrap_or((self.depth + 1).min(31));
        let exponents = vec![exponent << 3; 3 * usize::from(self.levels) + 1];
        segment(&mut file, 0xFF5C, &[&[self.guard_bits << 5], &exponents[..]].concat());
        file
    }

    /// A file that has the same packets in each of its tiles.
    pub fn file(&self, packets: &[u8]) -> Vec<u8> {
        let mut file = self.start();
        (0..self.tile_count()).for_each(|tile| part(&mut file, tile, 0, &[], packets));
        file.extend(EOC);
        file
    }
}

/// Appends a tile-part: `number` is its own in the tile.
pub fn part(file: &mut Vec<u8>, tile: u32, number: u8, segments: &[u8], packets: &[u8]) {
    let size = (14 + segments.len() + packets.len()) as u32;
    let [high, low] = (tile as u16).to_be_bytes();
    let [a, b, c, d] = size.to_be_bytes();
    segment(file, 0xFF90, &[high, low, a, b, c, d, number, 0]);
    file.extend(segments);
    file.extend(SOD);
    file.extend(packets);
}

/// What a packet brings to a block: the bytes of each codeword segment, and how many coding passes they are for.
pub type Brought<'a> = Vec<(u32, &'a [u8])>;

/// The packets of a precinct that has one row of blocks in a single band, one layer after the other.
pub struct RowOfBlocks {
    inclusion: TagTree,
    empty_planes: TagTree,
    /// Whether some packet has included a block, and its Lblock.
    blocks: Vec<(bool, u32)>,
    layer: u32,
}

impl RowOfBlocks {
    /// The first layer of each block, and how many of its planes are empty.
    pub fn new(blocks: &[(u32, u32)]) -> RowOfBlocks {
        let tree = |value: fn(&(u32, u32)) -> u32| TagTree::new(blocks.len(), &blocks.iter().map(value).collect::<Vec<_>>());
        RowOfBlocks {
            inclusion: tree(|block| block.0),
            empty_planes: tree(|block| block.1),
            blocks: vec![(false, 3); blocks.len()],
            layer: 0,
        }
    }

    /// The header of the next packet and its body, with what it brings to each block: nothing when there is no segment.
    pub fn packet(&mut self, brings: &[Brought]) -> (Vec<u8>, Vec<u8>) {
        let (mut bits, mut body) = (BitWriter::default(), vec![]);
        bits.put(1);
        for (index, brought) in brings.iter().enumerate() {
            let is_there = !brought.is_empty();
            let (is_included, length_bits) = &mut self.blocks[index];
            if *is_included {
                bits.put(is_there.into());
            } else {
                self.inclusion.tell(&mut bits, (index, 0), self.layer + 1);
                if is_there {
                    self.empty_planes.tell(&mut bits, (index, 0), u32::MAX);
                }
                *is_included = is_there;
            }
            if is_there {
                tell_passes(&mut bits, brought.iter().map(|(passes, _)| passes).sum());
                let to = length_bits_for(brought).max(*length_bits);
                tell_lengths(brought, length_bits, to, &mut bits, &mut body);
            }
        }
        self.layer += 1;
        (bits.end_header(), body)
    }
}

/// The first packet of a precinct whose bands have `across` x `down` blocks each. Each block has that many coding passes, 1 or 37 to 164,
/// in that many segments of the same `bytes`: one for each pass, or a single one.
fn first_packet(across: u32, down: u32, bands: u32, passes: u32, segments: u32, bytes: &[u8]) -> Vec<u8> {
    // lengths of three bits, as many more as the passes of a segment make, and as many more as it takes
    let usual = 3 + (passes / segments).ilog2();
    let length_bits = usual.max(usize::BITS - bytes.len().leading_zeros());
    let mut bits = BitWriter::default();
    bits.put(1);
    let levels = across.max(down).next_power_of_two().ilog2() + 1;
    for _ in 0..bands {
        for (row, column) in (0..down).flat_map(|row| (0..across).map(move |column| (row, column))) {
            // The nodes of a tree that no block before has told: those of which it is the first one. In the tree of the layers all of them
            // say the first one, in that of the empty planes none
            let is_first = |level: &u32| (row | column).is_multiple_of(1 << level);
            let nodes = (0..levels).take_while(is_first).count();
            (0..2 * nodes).for_each(|_| bits.put(1));
            match passes {
                1 => bits.put(0),
                _ => bits.number((0x1FF << 7) + (passes - 37), 16),
            }
            (usual..length_bits).for_each(|_| bits.put(1));
            bits.put(0);
            (0..segments).for_each(|_| bits.number(bytes.len() as u32, length_bits));
        }
    }
    let mut packet = bits.end_header();
    packet.extend(bytes.repeat((across * down * bands * segments) as usize));
    packet
}

/// The packet of blocks that have one pass in one byte.
pub fn full_blocks(across: u32, down: u32, bands: u32) -> Vec<u8> {
    first_packet(across, down, bands, 1, 1, &[0x5A])
}

/// The packet of blocks that all have these bytes for all their passes, few or many.
pub fn blocks_of(bytes: &[u8], across: u32, down: u32, bands: u32, passes: u32) -> Vec<u8> {
    first_packet(across, down, bands, passes, 1, bytes)
}

/// The packet of blocks whose passes have segments of their own, without a byte.
pub fn hollow_blocks(across: u32, down: u32, bands: u32, passes: u32) -> Vec<u8> {
    first_packet(across, down, bands, passes, passes, &[])
}
