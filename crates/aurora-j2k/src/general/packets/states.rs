//! What the packets said of each block until now, in as few bytes as can be: a file may have millions of blocks, and tell of each of them
//! in eight bits.
//!
//! Eight bytes a block, as soon as some packet of its precinct is not empty, and eight for every three blocks: the nodes of the tag trees.
//! They are in chunks of memory that never move: growing takes what is asked, without a copy beside what is there.

use crate::general::memory::{Full, copy_lists, grow, held, pay};

/// A block, or a node of the two tag trees of a band above their leaves: one number for each tree, that of the layers, then that of the
/// empty planes. A block that no packet has included yet is a leaf of the first tree, and its first number is that node. (A leaf of the
/// second one is read to its end at once, and becomes the planes of the block.)
pub type Pair = [u32; 2];

/// The place of no contribution.
pub const NONE: u32 = u32::MAX;

/// What the packets said of a block that is included. It is kept as a [`Pair`]: the place, then 10 bits of passes, 9 of planes, 12 of
/// length bits, and whether the block is cut.
#[derive(Clone, Copy)]
pub struct BlockState {
    /// The place of its last contribution, or [`NONE`].
    pub last: u32,
    /// Its passes: that number up to 1000, which no block has, and then as good as right. See [`BlockState::add_passes`].
    pub passes: u32,
    /// Its bit-planes: 292 at most, for 7 guard bits, an exponent of 31, and a region of interest that is moved up by 255.
    pub planes: u32,
    /// Bits of the length of a segment, before those that its number of passes adds: Lblock.
    length_bits: u32,
    /// A segment of it is not there: those that follow are of no use.
    pub is_cut: bool,
}

/// Lblock starts there, and has twelve bits here from there on.
const FIRST_LENGTH_BITS: u32 = 3;
const MORE_LENGTH_BITS: u32 = (1 << 12) - 1;

impl BlockState {
    /// That of a block that a packet includes for the first time.
    pub fn new(planes: u32) -> BlockState {
        BlockState {
            last: NONE,
            passes: 0,
            planes,
            length_bits: FIRST_LENGTH_BITS,
            is_cut: false,
        }
    }

    /// Whether some packet has included the block of that pair.
    #[inline(always)]
    pub fn is_included(pair: Pair) -> bool {
        // (with one pass at least)
        pair[1] & 1023 != 0
    }

    /// The state that a pair holds, once the block is included.
    #[inline(always)]
    pub fn of(pair: Pair) -> BlockState {
        let told = pair[1];
        BlockState {
            last: pair[0],
            passes: told & 1023,
            planes: told >> 10 & 511,
            length_bits: FIRST_LENGTH_BITS + (told >> 19 & MORE_LENGTH_BITS),
            is_cut: told >> 31 != 0,
        }
    }

    #[inline(always)]
    pub fn pair(self) -> Pair {
        let length_bits = self.length_bits - FIRST_LENGTH_BITS;
        [
            self.last,
            self.passes | self.planes << 10 | length_bits << 19 | u32::from(self.is_cut) << 31,
        ]
    }

    pub fn length_bits(&self) -> u32 {
        self.length_bits
    }

    /// `None` when Lblock becomes what no encoder needs: each length would have hundreds of bytes.
    #[inline(always)]
    pub fn add_length_bits(&mut self, more: u32) -> Option<()> {
        let bits = self.length_bits.checked_add(more)?;
        self.length_bits = Some(bits).filter(|bits| bits - FIRST_LENGTH_BITS <= MORE_LENGTH_BITS)?;
        Some(())
    }

    /// Only a damaged block goes past 1000, with any number of passes. Then it stays between 998 and 1000, at the same place among the
    /// three passes of a plane: the lengths of what follows ask for no more than that.
    #[inline(always)]
    pub fn add_passes(&mut self, more: u32) {
        self.passes += more;
        if self.passes > 1000 {
            self.passes -= (self.passes - 1000).next_multiple_of(3);
        }
    }
}

/// Where some pairs in a row are: their chunk, and the first of them there.
pub type PairPlace = (u32, u32);

/// The pairs of the precincts, those of each in a row.
#[derive(Default)]
pub struct Pairs {
    chunks: Vec<Vec<Pair>>,
    current: usize,
}

impl Pairs {
    pub fn clear(&mut self) {
        self.chunks.iter_mut().for_each(Vec::clear);
        self.current = 0;
    }

    pub fn copy_from(&mut self, other: &Pairs) {
        copy_lists(&mut self.chunks, &other.chunks);
        self.current = other.current;
    }

    pub fn len(&self) -> usize {
        self.chunks.iter().map(Vec::len).sum()
    }

    pub fn held(&self) -> usize {
        held(&self.chunks) + self.chunks.iter().map(held).sum::<usize>()
    }

    /// Adds `count` pairs of zeros.
    pub fn add(&mut self, count: usize, free: &mut usize) -> Result<PairPlace, Full> {
        let is_too_small = |chunk: &Vec<Pair>| chunk.capacity() - chunk.len() < count;
        while self.chunks.get(self.current).is_some_and(is_too_small) {
            self.current += 1;
        }
        if self.current == self.chunks.len() {
            grow(&mut self.chunks, free)?;
            // There may be millions of precincts, and there must not be as many chunks: each takes a quarter of what there is, or half of
            // what is left
            let there: usize = self.chunks.iter().map(Vec::capacity).sum();
            let left = *free / size_of::<Pair>();
            let more = (there / 4).max(512).min(left / 2).max(count);
            pay(free, more * size_of::<Pair>())?;
            self.chunks.push(Vec::with_capacity(more));
        }
        let chunk = &mut self.chunks[self.current];
        let first = chunk.len();
        chunk.resize(first + count, [0; 2]);
        Ok((self.current as u32, first as u32))
    }

    #[inline(always)]
    pub fn at(&self, (chunk, first): PairPlace, count: usize) -> &[Pair] {
        &self.chunks[chunk as usize][first as usize..][..count]
    }

    #[inline(always)]
    pub fn at_mut(&mut self, (chunk, first): PairPlace, count: usize) -> &mut [Pair] {
        &mut self.chunks[chunk as usize][first as usize..][..count]
    }
}
