//! The packets of the file (annex B of the standard): which blocks a layer adds to, by how many passes and bytes.
//!
//! A layer gets its passes piece by piece, best first, until it is full: what each piece makes the headers grow by must be known at once,
//! thousands of times. Nothing is written for that, because the bits of a header are a sum:
//! - a block that has come in an earlier layer takes a bit, and one that this layer adds to, its number of passes and its length;
//! - a node of a tag tree is told once its parent is known: in as many bits as there are layers since the packet last said something if the
//!   parent was known then, and in one bit if this layer makes it known. So a node that becomes known adds a bit for each of its children.
//!
//! Only the bits that a byte FF costs (B.10.1) are not in the sum: some room is kept for them, and a layer that does not fit is made again.

use super::bands::Band;

#[cfg(test)]
mod tests;

/// A layer that never comes, and a node that is not there.
const NEVER: u8 = u8::MAX;
const NONE: u32 = u32::MAX;

/// The most levels of a tag tree: a band has 32 blocks a side at most.
const TREE_LEVELS: usize = 6;

/// A node of the two tag trees of a band, which have the same shape (B.10.2). The leaves are the blocks, under their own numbers.
#[derive(Clone, Copy)]
struct Node {
    parent: u32,
    children: u8,
    /// The first layer that adds to a block under this node.
    layer: u8,
    /// Bits that tell how many bit-planes all the blocks under it lack, once it is known for its parent; and whether they have been
    /// written.
    lacking: u8,
    told: bool,
}

impl Node {
    const LONELY: Node = Node {
        parent: NONE,
        children: 0,
        layer: NEVER,
        lacking: u8::MAX,
        told: false,
    };
}

/// What a file has of a block.
#[derive(Clone, Copy, Default)]
struct Share {
    passes: u8,
    /// How many bits its lengths are told in, but for those that the number of passes adds (B.10.7.1).
    length_bits: u8,
    bytes: u32,
}

#[derive(Clone, Copy, Default)]
struct Block {
    packet: u32,
    /// Before the layer under way, and with it.
    before: Share,
    now: Share,
    /// Bits that the number of passes and the length take in the header of this layer.
    header_bits: u32,
}

/// The blocks of a band and the tag trees over them.
struct Trees {
    across: usize,
    down: usize,
    /// The first node and the width of each level: the blocks, then their parents, up to the one node of level `top`.
    levels: [(u32, u32); TREE_LEVELS],
    top: usize,
}

/// The packet that some bands have in every layer.
#[derive(Clone, Copy, Default)]
struct Packet {
    /// Its bands: the first one, and the one after the last.
    bands: (u32, u32),
    /// One more than the last layer that added something here.
    last: u8,
    /// Blocks that have come, and nodes that are not known while their parents are: before the layer under way, and with it.
    came: [u32; 2],
    open: [u32; 2],
    /// Bits of its header in this layer, or 0 as long as nothing is added.
    bits: u32,
}

impl Packet {
    /// The bits of its header in a layer, before those of the blocks that are added to.
    fn least_bits(&self, layer: u8) -> u32 {
        1 + self.came[0] + u32::from(layer + 1 - self.last) * self.open[0]
    }
}

/// How a number of passes is told (table B.4): the code word, and how many bits.
const PASSES: [(u16, u8); 128] = {
    let mut table = [(0, 0); 128];
    let mut passes = 1;
    while passes < 128 {
        table[passes] = match passes {
            1 => (0, 1),
            2 => (0b10, 2),
            3..=5 => (0b1100 | (passes as u16 - 3), 4),
            6..=36 => (0b1111 << 5 | (passes as u16 - 6), 9),
            _ => (0x1FF << 7 | (passes as u16 - 37), 16),
        };
        passes += 1;
    }
    table
};

/// How the `bytes` of so many `passes` are told in a block whose lengths have `length_bits` bits so far: by how many bits these grow, and
/// how many bits this length then takes.
#[inline(always)]
fn length_code(passes: u8, bytes: u32, length_bits: u8) -> (u32, u32) {
    let bits = u32::from(length_bits) + passes.ilog2();
    let growth = (u32::BITS - bytes.leading_zeros()).saturating_sub(bits);
    (growth, bits + growth)
}

/// The packets of a file, layer after layer.
pub struct Packets {
    nodes: Vec<Node>,
    blocks: Vec<Block>,
    trees: Vec<Trees>,
    packets: Vec<Packet>,
    layer: u8,
    /// Bytes of the layer under way: of its headers, and with those of the blocks.
    header_bytes: usize,
    bytes: usize,
    /// The blocks that this layer adds to, and the nodes that it makes known.
    added: Vec<u32>,
    known: Vec<u32>,
}

impl Packets {
    /// Those of a file with these bands, which are in the order of their blocks and of their packets. `lacking`: for each block, how many
    /// of the bit-planes that a decoder expects it does not have.
    pub fn new(bands: &[Band], lacking: impl Iterator<Item = u8>) -> Self {
        let nodes: Vec<Node> = lacking.map(|lacking| Node { lacking, ..Node::LONELY }).collect();
        let mut packets = Packets {
            blocks: vec![Block::default(); nodes.len()],
            nodes,
            trees: vec![],
            packets: vec![],
            layer: 0,
            header_bytes: 0,
            bytes: 0,
            added: vec![],
            known: vec![],
        };
        for (i, band) in bands.iter().enumerate() {
            // LL is alone in its packet, and the three other bands of a level are together
            if band.orientation < 2 {
                packets.packets.push(Packet {
                    bands: (i as u32, i as u32),
                    ..Packet::default()
                });
            }
            let number = packets.packets.len() - 1;
            let packet = &mut packets.packets[number];
            packet.bands.1 += 1;
            packet.open = [packet.open[0] + 1; 2];
            for block in &mut packets.blocks[band.blocks()] {
                block.packet = number as u32;
                (block.before.length_bits, block.now.length_bits) = (3, 3);
            }
            packets.plant(band);
        }
        packets.empty();
        packets
    }

    /// The trees over the blocks of a band.
    fn plant(&mut self, band: &Band) {
        let mut trees = Trees {
            across: band.across,
            down: band.down,
            levels: [(0, 0); TREE_LEVELS],
            top: 0,
        };
        let (mut start, mut width, mut height) = (band.first, band.across, band.down);
        loop {
            trees.levels[trees.top] = (start as u32, width as u32);
            if (width, height) == (1, 1) {
                // (without a bit-plane, no block of the band ever comes, and this is never told)
                self.nodes[start].lacking = self.nodes[start].lacking.saturating_add(1);
                break;
            }
            let (above, half) = (self.nodes.len(), width.div_ceil(2));
            self.nodes.resize(above + half * height.div_ceil(2), Node::LONELY);
            for (x, y) in places(width, height) {
                let (own, parent) = (start + y * width + x, above + y / 2 * half + x / 2);
                self.nodes[own].parent = parent as u32;
                self.nodes[parent].children += 1;
                self.nodes[parent].lacking = self.nodes[parent].lacking.min(self.nodes[own].lacking);
            }
            // a number is told by how much it is above the parent's
            for own in start..start + width * height {
                let parent = self.nodes[self.nodes[own].parent as usize].lacking;
                self.nodes[own].lacking = (self.nodes[own].lacking - parent).saturating_add(1);
            }
            (start, width, height) = (above, half, height.div_ceil(2));
            trees.top += 1;
        }
        self.trees.push(trees);
    }

    /// Nothing in the layer yet: a byte for each packet.
    fn empty(&mut self) {
        (self.bytes, self.header_bytes) = (self.packets.len(), self.packets.len());
        self.added.clear();
        self.known.clear();
    }

    /// The passes that the file has of a block, with the layer under way.
    pub fn passes(&self, block: usize) -> u8 {
        self.blocks[block].now.passes
    }

    /// Bytes of the headers of the layer under way, and some room for the bits that bytes FF cost.
    pub fn header_bytes(&self) -> usize {
        self.header_bytes + self.header_bytes / 64
    }

    /// Brings a block to `passes` passes that need `bytes` bytes, more than it has, if the layer then takes `room` bytes at most.
    #[inline]
    pub fn add(&mut self, block: usize, passes: u8, bytes: u32, room: usize) -> bool {
        let own = &mut self.blocks[block];
        let packet = &mut self.packets[own.packet as usize];
        // the nodes that become known: the block, if it is new, and those above it that nothing under them has made known
        let leaf = if own.now.passes == 0 { block as u32 } else { NONE };
        let mut bits = if packet.bits == 0 {
            packet.least_bits(self.layer)
        } else {
            packet.bits
        };
        let mut place = leaf;
        while let Some(node) = self.nodes.get(place as usize).filter(|node| node.layer == NEVER) {
            bits += u32::from(node.children) + u32::from(node.lacking);
            place = node.parent;
        }
        let (more_passes, more_bytes) = (passes - own.before.passes, bytes - own.before.bytes);
        let (growth, length) = length_code(more_passes, more_bytes, own.before.length_bits);
        let header_bits = u32::from(PASSES[usize::from(more_passes)].1) + growth + 1 + length;
        bits = bits + header_bits - own.header_bits;
        // (a header may become shorter: a length takes the fewer bits the more passes it is for)
        let header_bytes = self.header_bytes + bits.div_ceil(8) as usize - packet.bits.div_ceil(8).max(1) as usize;
        let all_bytes = self.bytes + header_bytes - self.header_bytes + (bytes - own.now.bytes) as usize;
        if all_bytes + header_bytes / 64 > room {
            return false;
        }
        (self.header_bytes, self.bytes) = (header_bytes, all_bytes);
        if own.now.passes == own.before.passes {
            self.added.push(block as u32);
        }
        own.now = Share {
            passes,
            length_bits: own.before.length_bits + growth as u8,
            bytes,
        };
        (own.header_bits, packet.bits) = (header_bits, bits);
        let mut place = leaf;
        while let Some(node) = self.nodes.get_mut(place as usize).filter(|node| node.layer == NEVER) {
            node.layer = self.layer;
            // it is not open any more, but its children are
            packet.open[1] = packet.open[1] + u32::from(node.children) - 1;
            packet.came[1] += u32::from(node.children == 0);
            self.known.push(place);
            place = node.parent;
        }
        true
    }

    /// Appends the packets of the layer. `body` gives all the bytes that a block has.
    pub fn write<'a>(&mut self, out: &mut Vec<u8>, body: impl Fn(usize) -> &'a [u8]) {
        for packet in &self.packets {
            if packet.bits == 0 {
                out.push(0);
                continue;
            }
            let trees = &self.trees[packet.bands.0 as usize..packet.bands.1 as usize];
            let mut bits = Bits::to(out);
            bits.put(1, 1);
            for trees in trees {
                for (x, y) in places(trees.across, trees.down) {
                    let block = &self.blocks[trees.node(0, x, y)];
                    if block.before.passes == 0 {
                        trees.tell_layer(&self.nodes, &mut bits, (x, y), self.layer, packet.last);
                        if block.now.passes > 0 {
                            trees.tell_lacking(&mut self.nodes, &mut bits, (x, y));
                        }
                    } else {
                        bits.put(u32::from(block.now.passes > block.before.passes), 1);
                    }
                    if block.now.passes > block.before.passes {
                        block.tell_share(&mut bits);
                    }
                }
            }
            bits.end();
            for trees in trees {
                let first = trees.node(0, 0, 0);
                for (i, block) in self.blocks[first..first + trees.across * trees.down].iter().enumerate() {
                    if block.now.bytes > block.before.bytes {
                        out.extend_from_slice(&body(first + i)[block.before.bytes as usize..block.now.bytes as usize]);
                    }
                }
            }
        }
    }

    /// The layer stays as it is, and the next one begins.
    pub fn keep(&mut self) {
        self.layer += 1;
        for &block in &self.added {
            let block = &mut self.blocks[block as usize];
            (block.before, block.header_bits) = (block.now, 0);
        }
        for packet in self.packets.iter_mut().filter(|packet| packet.bits > 0) {
            packet.last = self.layer;
            (packet.came[0], packet.open[0], packet.bits) = (packet.came[1], packet.open[1], 0);
        }
        self.empty();
    }

    /// Takes back all that the layer has.
    pub fn undo(&mut self) {
        for &block in &self.added {
            let block = &mut self.blocks[block as usize];
            (block.now, block.header_bits) = (block.before, 0);
        }
        for &node in &self.known {
            let node = &mut self.nodes[node as usize];
            (node.layer, node.told) = (NEVER, false);
        }
        for packet in &mut self.packets {
            (packet.came[1], packet.open[1], packet.bits) = (packet.came[0], packet.open[0], 0);
        }
        self.empty();
    }
}

/// The columns and rows of a rectangle, row after row.
fn places(width: usize, height: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..height).flat_map(move |y| (0..width).map(move |x| (x, y)))
}

impl Trees {
    /// The node of a level that is over the block in column `x` and row `y`.
    fn node(&self, level: usize, x: usize, y: usize) -> usize {
        let (first, width) = self.levels[level];
        first as usize + (y >> level) * width as usize + (x >> level)
    }

    /// Whether a block that had not come yet comes in this `layer` (B.10.4). `last`: one more than the last layer that said something here.
    fn tell_layer(&self, nodes: &[Node], bits: &mut Bits, (x, y): (usize, usize), layer: u8, last: u8) {
        // only the nodes whose first block this is: the others have been told with an earlier one
        let highest = ((x | y).trailing_zeros() as usize).min(self.top);
        // (the root is told as if there was a node over it that was known from the start)
        let mut above = if highest == self.top {
            None
        } else {
            Some(nodes[self.node(highest + 1, x, y)].layer)
        };
        for level in (0..=highest).rev() {
            let own = nodes[self.node(level, x, y)].layer;
            if own >= last && above.is_none_or(|above| above <= layer) {
                // a 0 for each layer that it is not, since `last` or since the one of its parent, which says it of those before
                let first = above.map_or(last, |above| above.max(last));
                bits.put(u32::from(own == layer), (layer + 1 - first).into());
            }
            above = Some(own);
        }
    }

    /// How many bit-planes a block lacks that comes for the first time (B.10.5).
    fn tell_lacking(&self, nodes: &mut [Node], bits: &mut Bits, (x, y): (usize, usize)) {
        for level in (0..=self.top).rev() {
            let node = &mut nodes[self.node(level, x, y)];
            if !node.told {
                node.told = true;
                bits.put(1, node.lacking.into());
            }
        }
    }
}

impl Block {
    /// What the layer adds to it: how many passes (B.10.6) and how many bytes (B.10.7).
    fn tell_share(&self, bits: &mut Bits) {
        let (passes, bytes) = (self.now.passes - self.before.passes, self.now.bytes - self.before.bytes);
        let (word, length) = PASSES[usize::from(passes)];
        bits.put(word.into(), length.into());
        let (growth, length) = length_code(passes, bytes, self.before.length_bits);
        bits.put((2 << growth) - 2, growth + 1);
        bits.put(bytes, length);
    }
}

/// Bits on their way to bytes (B.10.1).
struct Bits<'a> {
    out: &'a mut Vec<u8>,
    held: u64,
    count: u32,
    /// How many bits the next byte has: 7 after an FF, so that no marker comes out.
    room: u32,
}

impl<'a> Bits<'a> {
    fn to(out: &'a mut Vec<u8>) -> Self {
        Bits {
            out,
            held: 0,
            count: 0,
            room: 8,
        }
    }

    /// The `count` low bits of `value`, 32 at most, the highest first. The bits above them are zeros.
    #[inline(always)]
    fn put(&mut self, value: u32, count: u32) {
        self.held = self.held << count | u64::from(value);
        self.count += count;
        while self.count >= self.room {
            self.count -= self.room;
            let byte = (self.held >> self.count) as u8 & (0xFF >> (8 - self.room));
            self.out.push(byte);
            self.room = if byte == 0xFF { 7 } else { 8 };
        }
    }

    /// Fills the last byte. A header does not end with an FF.
    fn end(mut self) {
        if self.count > 0 || self.room == 7 {
            self.put(0, self.room - self.count);
        }
    }
}
