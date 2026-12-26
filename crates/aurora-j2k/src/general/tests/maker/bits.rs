//! Bits from the high end of each byte on. A byte that follows 0xFF has seven of them, for nothing to look like a marker: so it is in the
//! packet headers, and in the segments that go around the arithmetic coder.

#[derive(Default)]
pub struct BitWriter {
    bytes: Vec<u8>,
    /// The byte under way, and how many bits it has.
    byte: u8,
    count: u32,
}

impl BitWriter {
    pub fn put(&mut self, bit: u32) {
        self.byte = self.byte << 1 | bit as u8;
        self.count += 1;
        let width = if self.bytes.last() == Some(&0xFF) { 7 } else { 8 };
        if self.count == width {
            self.bytes.push(self.byte);
            (self.byte, self.count) = (0, 0);
        }
    }

    /// `value` on `count` bits, of which it may need far fewer.
    pub fn number(&mut self, value: u32, count: u32) {
        for bit in (0..count).rev() {
            self.put(value.checked_shr(bit).unwrap_or(0) & 1);
        }
    }

    /// Bytes that hold all that was written so far.
    pub fn bytes_used(&self) -> usize {
        self.bytes.len() + usize::from(self.count > 0)
    }

    /// The end of a packet header: zeros, and one more byte after 0xFF.
    pub fn end_header(mut self) -> Vec<u8> {
        while self.count > 0 {
            self.put(0);
        }
        if self.bytes.last() == Some(&0xFF) {
            self.bytes.push(0);
        }
        self.bytes
    }

    /// The end of a codeword segment: 0, 1, 0, 1, .. and never 0xFF as its last byte.
    pub fn end_segment(mut self) -> Vec<u8> {
        let mut bit = 0;
        while self.count > 0 {
            self.put(bit);
            bit = 1 - bit;
        }
        if self.bytes.last() == Some(&0xFF) {
            self.bytes.push(0x2A);
        }
        self.bytes
    }
}

/// A tag tree while it is told.
pub struct TagTree {
    /// The nodes of each level, the leaves first, and how many of them are in a row.
    levels: Vec<(usize, Vec<Node>)>,
}

#[derive(Clone, Copy)]
struct Node {
    /// The least of those below it.
    value: u32,
    /// What a reader knows by now: the value is that at least, or that.
    told: u32,
    is_known: bool,
}

impl TagTree {
    /// The tree over `values`, row after row.
    pub fn new(across: usize, values: &[u32]) -> TagTree {
        let node = |&value: &u32| Node {
            value,
            told: 0,
            is_known: false,
        };
        let mut levels: Vec<(usize, Vec<Node>)> = vec![(across, values.iter().map(node).collect())];
        while let Some((across, below)) = levels.last()
            && below.len() > 1
        {
            let (half, down) = (across.div_ceil(2), (below.len() / across).div_ceil(2));
            let mut least = vec![u32::MAX; half * down];
            for (index, node) in below.iter().enumerate() {
                let above = &mut least[index / across / 2 * half + index % across / 2];
                *above = node.value.min(*above);
            }
            let above = least.iter().map(node).collect();
            levels.push((half, above));
        }
        TagTree { levels }
    }

    /// Tells whether the value of a leaf is below `limit`; and which it is, if so.
    pub fn tell(&mut self, bits: &mut BitWriter, (column, row): (usize, usize), limit: u32) {
        let mut least = 0;
        for (level, (across, nodes)) in self.levels.iter_mut().enumerate().rev() {
            let node = &mut nodes[(row >> level) * *across + (column >> level)];
            node.told = node.told.max(least);
            while node.told < limit && !node.is_known {
                node.is_known = node.told == node.value;
                node.told += u32::from(!node.is_known);
                bits.put(node.is_known.into());
            }
            least = node.told;
        }
    }
}
