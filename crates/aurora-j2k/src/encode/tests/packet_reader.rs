//! Reads the packets of a file as annex B of the standard defines them, bit by bit.

use super::super::bands::Layout;

/// The bits of a packet header (B.10.1).
struct Bits<'a> {
    bytes: &'a [u8],
    /// Bytes that are begun, and bits left in the last one.
    begun: usize,
    left: u32,
}

impl Bits<'_> {
    fn next(&mut self) -> u32 {
        if self.left == 0 {
            // an FF is followed by a 0 that is no part of the header
            self.left = if self.ends_with_ff() { 7 } else { 8 };
            self.begun += 1;
        }
        self.left -= 1;
        u32::from(self.bytes[self.begun - 1] >> self.left & 1)
    }

    fn number(&mut self, bits: u32) -> u32 {
        (0..bits).fold(0, |number, _| number << 1 | self.next())
    }

    fn ends_with_ff(&self) -> bool {
        self.begun > 0 && self.bytes[self.begun - 1] == 0xFF
    }

    /// A number of passes (table B.4).
    fn passes(&mut self) -> u32 {
        for (bits, first) in [(1, 1), (1, 2), (2, 3), (5, 6)] {
            let number = self.number(bits);
            if number + 1 < 1 << bits {
                return first + number;
            }
        }
        37 + self.number(7)
    }
}

/// A tag tree (B.10.2), from the leaves up: the width of each level, and for each node the number that it has at least, and whether that is
/// its number.
struct Tree(Vec<(usize, Vec<(u32, bool)>)>);

impl Tree {
    fn new(mut across: usize, mut down: usize) -> Self {
        let mut levels = vec![(across, vec![(0, false); across * down])];
        while across * down > 1 {
            (across, down) = (across.div_ceil(2), down.div_ceil(2));
            levels.push((across, vec![(0, false); across * down]));
        }
        Tree(levels)
    }

    /// Whether the number of a leaf is `most` at most.
    fn is_at_most(&mut self, bits: &mut Bits, (x, y): (usize, usize), most: u32) -> bool {
        // no node has less than its parent
        let mut above = (0, false);
        for (level, (across, nodes)) in self.0.iter_mut().enumerate().rev() {
            let node = &mut nodes[(y >> level) * *across + (x >> level)];
            node.0 = node.0.max(above.0);
            while !node.1 && node.0 <= most {
                if bits.next() == 1 {
                    node.1 = true;
                } else {
                    node.0 += 1;
                }
            }
            above = *node;
        }
        above.1 && above.0 <= most
    }
}

/// What the packets have said of a block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub passes: u32,
    pub bytes: Vec<u8>,
    /// Bit-planes that it does not have.
    pub lacking: u32,
    length_bits: u32,
}

pub struct PacketReader<'a> {
    layout: &'a Layout,
    /// For each band: the layer in which each block comes, and what it lacks.
    trees: Vec<[Tree; 2]>,
    pub blocks: Vec<Seen>,
    layer: u32,
    /// The headers of the last layer that was read.
    pub headers: Vec<u8>,
}

impl<'a> PacketReader<'a> {
    pub fn new(layout: &'a Layout) -> Self {
        let trees = layout.bands.iter().map(|band| [(); 2].map(|()| Tree::new(band.across, band.down)));
        PacketReader {
            layout,
            trees: trees.collect(),
            blocks: vec![Seen::default(); layout.blocks],
            layer: 0,
            headers: vec![],
        }
    }

    /// Reads the next layer, which is where `file` starts, and tells how many bytes it takes.
    pub fn layer(&mut self, file: &[u8]) -> usize {
        self.headers.clear();
        let (mut at, mut band) = (0, 0);
        while band < self.layout.bands.len() {
            // LL is alone in its packet, and the three other bands of a level are together
            let count = if self.layout.bands[band].orientation == 0 { 1 } else { 3 };
            at += self.packet(band..band + count, &file[at..]);
            band += count;
        }
        self.layer += 1;
        at
    }

    fn packet(&mut self, bands: std::ops::Range<usize>, file: &[u8]) -> usize {
        let mut bits = Bits {
            bytes: file,
            begun: 0,
            left: 0,
        };
        let mut lengths = vec![];
        if bits.next() == 1 {
            for band in bands {
                let own = &self.layout.bands[band];
                let [layers, lacking] = &mut self.trees[band];
                for (i, number) in own.blocks().enumerate() {
                    let (place, block) = ((i % own.across, i / own.across), &mut self.blocks[number]);
                    if block.passes == 0 {
                        if !layers.is_at_most(&mut bits, place, self.layer) {
                            continue;
                        }
                        block.lacking = (0..).find(|&most| lacking.is_at_most(&mut bits, place, most)).expect("a number");
                        block.length_bits = 3;
                    } else if bits.next() == 0 {
                        continue;
                    }
                    let passes = bits.passes();
                    while bits.next() == 1 {
                        block.length_bits += 1;
                    }
                    lengths.push((number, bits.number(block.length_bits + passes.ilog2()) as usize));
                    block.passes += passes;
                }
            }
        }
        // a header ends with its byte, or with the one after it if that is an FF
        let mut at = bits.begun + usize::from(bits.ends_with_ff());
        self.headers.extend(&file[..at]);
        for (block, length) in lengths {
            self.blocks[block].bytes.extend(&file[at..at + length]);
            at += length;
        }
        at
    }
}
