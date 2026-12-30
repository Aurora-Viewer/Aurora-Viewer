//! What the packets of a tile said until now: all that a reading changes, so that it can be taken up again from where it was.

use super::contributions::{Contributions, CutPiece};
use super::sparse::Sparse;
use super::states::{NONE, Pairs};
use crate::general::memory::held;
use std::collections::BTreeMap;

/// Bytes that a precinct takes in a map: its nodes are half full at least.
pub const FAR_PRECINCT: usize = 48;

/// A precinct that has a packet that is not empty.
#[derive(Clone, Copy, Default)]
pub struct OpenPrecinct {
    /// Its number in the tile.
    pub precinct: u64,
    /// Blocks across and down in each band. (2^13 at most: a precinct has 2^15 samples a side, and a block four.)
    pub blocks: [(u16, u16); 3],
    /// Where the pairs of its bands are: the chunk of them all, and the first one of each band. Those of the blocks come row after row,
    /// then those of the nodes. When there are far more of them than the file has bytes, the chunk is [`NONE`], and these are the numbers
    /// of the bands in [`Told::sparse`].
    pub chunk: u32,
    pub first_pairs: [u32; 3],
}

impl OpenPrecinct {
    pub fn is_sparse(&self) -> bool {
        self.chunk == NONE
    }

    pub fn block_count(&self, band: usize) -> u32 {
        u32::from(self.blocks[band].0) * u32::from(self.blocks[band].1)
    }
}

/// How far a reading is, and what it found on its way.
#[derive(Clone, Copy, Default)]
pub struct Position {
    /// The place of the next packet, and that of its header when these are packed.
    pub at: usize,
    pub header_at: usize,
    /// Packets still to come: those that the picture needs, and the others when they are wanted too.
    pub needed: u64,
    pub others: u64,
    /// Packets read.
    pub count: u32,
    /// Something is not as an encoder makes it. Only looked for when that is to be proved.
    pub is_unsound: bool,
    /// The bytes stopped before the pieces of a packet did.
    pub is_cut: bool,
    /// Things that no encoder says. The first one is a damaged block, if all the rest makes sense; with two, it is the headers that are
    /// damaged.
    pub oddities: u32,
    /// Where the contributions of the packet of the first one start.
    pub sane: u32,
    /// Where the contributions of the last packet end.
    pub end: u32,
    /// The bits that fill the last bytes of the packet headers: how many there are in headers where they are all zeros, and how many
    /// headers have others.
    pub padding: u32,
    pub dirty_headers: u32,
    /// Set once the last packet that the picture needs was read, so that a proof, which reads on, changes nothing to the picture: whether
    /// all was well until then, and where the contributions that count end.
    pub verdict: Option<(bool, u32)>,
    /// The first piece that goes past the end of the bytes.
    pub cut_piece: Option<CutPiece>,
    /// Blocks that may still be in a row.
    pub free_blocks: u64,
}

impl Position {
    pub fn is_waiting(&self) -> bool {
        self.needed + self.others > 0
    }
}

#[derive(Default)]
pub struct Told {
    /// For each precinct of the tile, 1 + its place in `opened`; 0 as long as its packets are empty. When there are far more precincts than
    /// the bytes can fill, only those that are opened are there.
    pub precincts: Vec<u32>,
    pub far_precincts: BTreeMap<usize, u32>,
    pub opened: Vec<OpenPrecinct>,
    pub pairs: Pairs,
    pub sparse: Sparse,
    pub contributions: Contributions,
    /// Where the body of each packet that has contributions starts.
    pub bodies: Vec<usize>,
    /// Blocks that have some, and which components have: bit by bit, the lowest one first.
    pub block_count: usize,
    pub filled_components: u8,
    pub position: Position,
    /// Bytes that it may still ask of the system.
    pub free: usize,
}

impl Told {
    /// Nothing was said yet, of as many precincts.
    pub fn clear(&mut self) {
        self.precincts.fill(0);
        self.far_precincts.clear();
        self.opened.clear();
        self.pairs.clear();
        self.sparse.clear();
        self.contributions.clear();
        self.bodies.clear();
        (self.block_count, self.filled_components) = (0, 0);
        self.position = Position::default();
    }

    /// The same as `other`, in the memory that is there.
    pub fn copy_from(&mut self, other: &Told) {
        self.precincts.clone_from(&other.precincts);
        self.far_precincts.clone_from(&other.far_precincts);
        self.opened.clone_from(&other.opened);
        self.pairs.copy_from(&other.pairs);
        self.sparse.copy_from(&other.sparse);
        self.contributions.copy_from(&other.contributions);
        self.bodies.clone_from(&other.bodies);
        (self.block_count, self.filled_components) = (other.block_count, other.filled_components);
        self.position = other.position;
    }

    /// Bytes that it holds on to.
    pub fn held(&self) -> usize {
        let precincts = held(&self.precincts) + FAR_PRECINCT * self.far_precincts.len() + held(&self.opened);
        precincts + self.pairs.held() + self.sparse.held() + self.contributions.held() + held(&self.bodies)
    }

    /// Steps that a copy takes, or a look at all the blocks, about.
    pub fn steps(&self) -> u64 {
        // an open precinct is a step, 32 bytes of a list or so are another one, and an entry of a map is many
        let lists = size_of_val(&self.precincts[..])
            + self.contributions.end() as usize
            + 8 * self.pairs.len()
            + self.sparse.weight()
            + size_of_val(&self.bodies[..]);
        48 + self.opened.len() as u64 + lists as u64 / 32 + 32 * self.far_precincts.len() as u64
    }
}
