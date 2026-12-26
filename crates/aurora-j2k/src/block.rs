//! What a block machine takes and gives. A texture is cut into code-blocks that know nothing of each other; every machine of this crate
//! takes them as [`Job`]s, one after the other from a list ([`Blocks`]) or from whoever has some ([`Feed`]), and leaves their samples in
//! [`Cell`]s. All machines give the same samples for the same bytes, whole, cut or damaged.

use crate::lanes::Begun;
use crate::single::OpenBlock;

/// The most columns and rows that a block may have here, and the distance in a [`Cell`] from a sample to the one below it, whatever the
/// width of the block. Part 1 also allows longer, flatter blocks: the general path has them.
pub const SIDE: usize = 64;

/// The most bit-planes that a block may have here: with one more, [`Cell`] would need more than 16 bits a sample. The files of the grid
/// have 13 at most (measured on 695 textures, December 2026); the general path has the others.
pub const PLANES: u32 = 14;

/// The samples of one block, row after row, in two's complement and in HALVES of a quantiser step.
///
/// The passes of a block tell a magnitude down to some bit-plane `p`, below which nothing is known: it lies between `m` and `m + 2^p`
/// steps. The sample is the middle, `2 m + 2^p` half steps, so that it is a whole number at the last plane too. A block of a lossless band
/// is exact once its last plane is there, and holds twice its values: `2 m + 2^p` as well, but `2 m` for `p = 0`. A sample that no pass has
/// told anything of is zero.
///
/// It starts a cache line, and fills 128 of them: two threads that write two blocks never share one.
#[repr(C, align(64))]
#[derive(Clone)]
pub struct Cell(pub [i16; SIDE * SIDE]);

impl Default for Cell {
    fn default() -> Self {
        Cell([0; SIDE * SIDE])
    }
}

/// One block to decode, in the style that all the grid's files have: a single arithmetic-coded segment, in which no pass is bypassed,
/// terminated, reset or marked, and whose contexts look at all their neighbours. A job cannot say otherwise: whoever reads the headers
/// keeps the other styles for the general path, and so the blocks that [`Job::in_bounds`] says no to.
#[derive(Clone, Copy)]
pub struct Job<'a> {
    /// Its segment: whole, cut or damaged. Past its end, a decoder reads ones, as the standard asks.
    pub data: &'a [u8],
    /// Columns and rows, 1 to [`SIDE`] each.
    pub w: u8,
    pub h: u8,
    /// Its band: 0 LL, 1 HL (high-pass across), 2 LH (high-pass down), 3 HH.
    pub band: u8,
    /// Bit-planes from its highest one that is not empty to the last of the band, 1 to [`PLANES`].
    pub planes: u8,
    /// Coding passes that `data` holds, 1 to `3 * planes - 2`: the first plane has a clean-up only, the others three passes.
    pub passes: u8,
    /// Its samples are integers that the encoder kept whole, not steps of a quantiser.
    pub lossless: bool,
    /// Where the samples go. Two jobs in the machine at the same time never have the same cell. May be null in a job of a [`Feed`], which
    /// is then asked for the cell once the samples are about to be written.
    pub out: *mut Cell,
}

impl Job<'_> {
    /// Whether every field is within what it states. A machine asks before it touches anything: its reads and writes hold on to these
    /// bounds. What the segment holds, on the other hand, is never a reason to refuse a block.
    pub fn in_bounds(&self) -> bool {
        (1..=SIDE).contains(&self.w.into())
            && (1..=SIDE).contains(&self.h.into())
            && self.band < 4
            && (1..=PLANES).contains(&self.planes.into())
            && (1..=3 * u32::from(self.planes) - 2).contains(&self.passes.into())
    }
}

/// A block decoder, with the memory that it keeps from one call to the next: one a thread.
pub trait Blocks {
    /// Decodes the jobs, started in their order as far as the machine can, and over in any order. When job `i` is over, its samples are in
    /// its cell and `done(i, map)` is called on this thread.
    ///
    /// `map` says where they are: bit `8 * (y / 8) + x / 8` is set when the 8 x 8 samples there may hold something else than zero. They are
    /// written all 64, zeros past the edges of the block. Those of a clear bit are zeros that were NOT written: the cell still holds there
    /// what it held before.
    ///
    /// Never fails: a cut or damaged segment gives all that its bytes still say, and always the same samples for the same bytes. A job out
    /// of its bounds is passed over: nothing is touched and `done` is not called for it.
    ///
    /// # Safety
    /// Every `out` points to a cell that is valid for writes and that nothing else touches until its `done`.
    unsafe fn run(&mut self, jobs: &[Job], done: &mut dyn FnMut(usize, u64));
}

/// Where a machine that has several blocks open takes its work from, one block at a time.
///
/// With a list, the places of the machine empty one after the other at the end of every list, and a list cannot be shared once it is given.
/// A machine that asks for a block only when it has room for one runs dry once, when nothing is left anywhere, and threads share the work
/// down to the last block.
pub trait Feed<'a> {
    /// The next block, under the number that the caller knows it by. `None`: nothing to start now. The machine asks again after a block
    /// that ends, and returns once it has none left.
    fn next(&mut self) -> Option<(u32, Job<'a>)>;
    /// The cell of that block, whose samples are about to be written: asked for a job that came without one. So the cells in use are those
    /// of the blocks that are over, not of all those that are open.
    fn cell(&mut self, _tag: u32) -> *mut Cell {
        std::ptr::null_mut()
    }
    /// That block is over, its samples are in their cell; `map` as for [`Blocks::run`].
    fn done(&mut self, tag: u32, map: u64);
    /// That job is out of its bounds: nothing was touched, and it will not be done.
    fn refused(&mut self, tag: u32);

    /// Nothing is left to start: should the blocks that the machine has begun go to threads that have nothing to do? After a yes they all
    /// leave, each by [`Feed::begun`]. Only the machine that has a hundred of them in flight (`lanes`) asks, once a microsecond or so from
    /// the moment when `next` has given nothing: the answer must cost no more than a look at a number that the threads share.
    fn share(&mut self) -> bool {
        false
    }
    /// That block has left the machine, to end elsewhere: neither its cell will be asked for here, nor its end told.
    fn begun(&mut self, tag: u32, _begun: Begun) {
        unreachable!("block {tag} leaves for a feed that does not share")
    }
    /// A block that another machine has begun, for `single` to go on with: put in its words by [`Begun::open`]. Its job, and what that
    /// function gave. Asked before `next`, each time there is room for a block.
    fn resume(&mut self, _block: &mut OpenBlock) -> Option<(u32, Job<'a>, usize)> {
        None
    }
}

/// A list as a feed, for [`Blocks::run`].
pub(crate) struct List<'l, 'a> {
    pub jobs: &'l [Job<'a>],
    /// Jobs given so far.
    pub given: usize,
    pub done: &'l mut dyn FnMut(usize, u64),
}

impl<'a> Feed<'a> for List<'_, 'a> {
    fn next(&mut self) -> Option<(u32, Job<'a>)> {
        let job = *self.jobs.get(self.given)?;
        self.given += 1;
        Some((self.given as u32 - 1, job))
    }
    fn done(&mut self, tag: u32, map: u64) {
        (self.done)(tag as usize, map)
    }
    fn refused(&mut self, _tag: u32) {}
}
