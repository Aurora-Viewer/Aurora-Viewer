//! What a block is from its first pass to its last ([`OpenBlock`]), and what a thread has at hand to decode one ([`Desk`]).

use super::coder::Coder;
#[cfg(target_arch = "x86_64")]
use super::laid_out::{ROOM, Refinement};
use super::passes::FIRST_PASS;
use super::stream::Stream;
use super::tables::{self, States, Windows};
use super::tile::{LINE, Stripe, TILES, Tiles, columns};
use crate::block::PLANES;

/// A block under way.
///
/// Another machine may put one there for this one to go on with (`Feed::resume`): `clear`, then all the fields down to `coder`, and
/// `stream`, `carries`, `first_tile` and `broken`. A tile has the columns beside it in its border; the rows above and below may lack what
/// has come since, for each pass looks at them again. The planes that no pass has begun hold anything.
#[repr(C, align(64))]
pub struct OpenBlock {
    /// The samples that are significant, those that are negative, those that the significance pass of the plane under way has visited,
    /// which its clean-up forgets tile after tile, and those that were refined at least once.
    pub(crate) significant: Tiles,
    pub(crate) negative: Tiles,
    pub(crate) visited: Tiles,
    pub(crate) refined: Tiles,
    /// The samples that the block has.
    pub(crate) valid: Tiles,
    /// The bits of the magnitudes, plane after plane, the first one decoded first.
    pub(crate) magnitude: [Tiles; PLANES as usize],
    /// Columns and rows that `valid` was made for.
    size: (usize, usize),
    /// Stripes, and tiles in each.
    pub(crate) stripes: usize,
    pub(crate) tiles: usize,
    /// Its contexts and its arithmetic decoder, while the desk is another's.
    pub(crate) states: States,
    pub(crate) coder: Coder,
    /// Its refinement pass, once it is laid out.
    #[cfg(target_arch = "x86_64")]
    pub(crate) refinement: Refinement,
    pub(crate) stream: Stream,
    /// Late carries that its decoder has met.
    pub(crate) carries: usize,
    /// The tile that its next pass begins with, counted 8 a stripe: 0, but for a block that another machine has left in the middle of a
    /// significance pass or of a clean-up. It serves once.
    pub(crate) first_tile: usize,
    /// One of them took the code out of the interval: its samples are not those that the decoder of the standard gives.
    pub(crate) broken: bool,
}

/// What a pass has at hand: the tables, and what changes all the time in the block under way.
#[repr(C, align(64))]
pub struct Desk {
    pub windows: Windows,
    pub next_states: [[u64; 256]; 2],
    pub states: States,
    pub inverses: [u32; 128],
    pub coder: Coder,
    /// While `pext` lists the tiles that have something to refine: their samples that are for the first time, and those of these
    /// that touch no significant one.
    #[cfg(target_arch = "x86_64")]
    pub first: [u64; ROOM],
    #[cfg(target_arch = "x86_64")]
    pub alone: [u64; ROOM],
}

impl Desk {
    pub fn new() -> Box<Desk> {
        Box::new(Desk {
            windows: Windows::new(),
            next_states: tables::next_states(),
            states: States::INITIAL,
            inverses: tables::inverses(),
            coder: Coder::NONE,
            #[cfg(target_arch = "x86_64")]
            first: [0; ROOM],
            #[cfg(target_arch = "x86_64")]
            alone: [0; ROOM],
        })
    }

    /// The desk goes to `block`: its passes find its contexts and its decoder here, until it leaves.
    pub fn take(&mut self, block: &OpenBlock) {
        self.states = block.states;
        self.coder = block.coder;
    }

    /// The block that has the desk leaves it.
    #[cfg(target_arch = "x86_64")]
    pub fn leave(&self, block: &mut OpenBlock) {
        block.states = self.states;
        block.coder = self.coder;
    }
}

impl OpenBlock {
    pub fn new() -> Box<OpenBlock> {
        const EMPTY: Tiles = Tiles([0; TILES]);
        Box::new(OpenBlock {
            significant: EMPTY,
            negative: EMPTY,
            visited: EMPTY,
            refined: EMPTY,
            valid: EMPTY,
            magnitude: [EMPTY; PLANES as usize],
            size: (0, 0),
            stripes: 0,
            tiles: 0,
            states: States::INITIAL,
            coder: Coder::NONE,
            #[cfg(target_arch = "x86_64")]
            refinement: Refinement::NONE,
            stream: Stream::default(),
            carries: 0,
            first_tile: 0,
            broken: false,
        })
    }

    /// Ready for the first pass of a block of `w` by `h` samples.
    pub fn open(&mut self, segment: &[u8], w: usize, h: usize) {
        self.stream.read(segment);
        self.clear(w, h);
        self.carries = 0;
        self.broken = false;
        self.coder = Coder::new(self);
    }

    /// Nothing is decoded yet. Only what a block of that size uses is cleared: a small one has little else to do.
    pub fn clear(&mut self, w: usize, h: usize) {
        for tiles in [&mut self.significant, &mut self.negative, &mut self.visited, &mut self.refined] {
            tiles.0[..used(h.div_ceil(4))].fill(0);
        }
        if self.size != (w, h) {
            self.size = (w, h);
            (self.stripes, self.tiles) = (h.div_ceil(4), w.div_ceil(8));
            self.valid.0.fill(0);
            for s in 0..self.stripes {
                let rows = (1 << (h - 4 * s).min(4)) - 1;
                for t in 0..self.tiles {
                    self.valid[Stripe::new(s).tile(t)] = columns(rows << 1, (w - 8 * t).min(8) as u32);
                }
            }
        }
        self.states = States::INITIAL;
        self.first_tile = 0;
    }

    /// Pass `i` is about to begin. (`passes` says how they are counted.)
    pub fn begin_pass(&mut self, i: usize) {
        // (a pass that goes on has written in its plane already)
        if (i.is_multiple_of(3) || i == FIRST_PASS) && self.first_tile == 0 {
            self.clear_plane(i / 3);
        }
    }

    /// Columns and rows, as a job has them.
    pub fn size(&self) -> (u8, u8) {
        (self.size.0 as u8, self.size.1 as u8)
    }

    /// Nothing is known of a plane yet.
    pub fn clear_plane(&mut self, plane: usize) {
        self.magnitude[plane].0[..used(self.stripes)].fill(0);
    }
}

/// The words of the lines that a block of so many stripes uses, with the border, and with the stripe below its last one when their number
/// is odd: the samples are written by areas of 8 x 8, two stripes at a time.
fn used(stripes: usize) -> usize {
    (stripes + 2) * LINE
}
