//! A block in flight: all that it is while no register has it.

use super::coder::{Coder, Source};
use super::refinement;
use super::registers::{Kind, Register, inlined};
use super::stripe;
use super::tables::{CONTEXTS, FIRST_STATES};
use crate::block::{Job, PLANES};
use crate::single::passes::{CLEANUP, FIRST_PASS};

/// Tiles of 8 columns by 4 rows in the largest block, counted 8 a stripe whatever the width of the block.
pub const TILES: usize = 128;
pub const STRIPES: usize = TILES / 8;

/// A bit a sample and a word a tile, bit `4 * column + row`: the order of the scan.
pub type Words = [u32; TILES];

/// Bytes of a stripe in [`Strings`].
pub const LINE: usize = 64;

/// The same bits with six a column, the rows being the middle four, and each stripe in one string: its tile `t` is the eight bytes from
/// byte `6 * t` on, with the column before it and the one after. So a tile that is read has the samples on both sides of it already, and
/// one that is written brings its own to the tiles beside it. Those above and below are in the strings of the other stripes; an empty one
/// comes before the first and after the last.
///
/// ```text
/// column   -1   0   1  ...   7   8      the bit of each sample in the word of its tile
/// row -1    0   6  12  ...  48  54
/// row  0    1   7  13  ...  49  55
/// ...
/// row  4    5  11  17  ...  53  59
/// ```
#[repr(C, align(64))]
pub struct Strings(pub [u8; LINE * (STRIPES + 2)]);

/// The rows above and below a tile, the columns beside it included.
pub const ABOVE: u64 = {
    let (mut rows, mut column) = (0, 0);
    while column < 10 {
        rows |= 1 << (6 * column);
        column += 1;
    }
    rows
};
pub const BELOW: u64 = ABOVE << 5;

/// The passes are counted as `single::passes` has them: from [`FIRST_PASS`] on, number `i` is of the kind `i % 3`, on the plane `i / 3`.
#[repr(C, align(64))]
pub struct InFlight {
    /// The samples that are significant, and those that are negative.
    pub significant: Strings,
    pub negative: Strings,
    /// The significant ones again; those that the significance pass of the plane under way has visited, and those that the block does not
    /// have; those refined once at least; those that had a significant neighbour when the last refinement pass began; and those that the
    /// block does not have.
    pub words: Words,
    pub visited: Words,
    pub refined: Words,
    pub near: Words,
    pub missing: Words,
    /// The bits of the magnitudes, plane after plane, the first one decoded first.
    pub magnitude: [Words; PLANES as usize],
    /// The states of its contexts, as `step` and `refinement` write them.
    pub states: [u8; CONTEXTS],
    pub refining: [u8; 3],
    pub coder: Coder,
    pub source: Source,
    /// The kind of its band: 0 for LL and LH, 1 for HL, 2 for HH.
    pub band: u8,
    pub stripes: usize,
    /// Columns and rows.
    pub size: (u8, u8),
    /// The next pass, and the one after the last.
    pub next: usize,
    pub end: usize,
}

impl InFlight {
    pub fn new() -> Box<InFlight> {
        const EMPTY: Strings = Strings([0; LINE * (STRIPES + 2)]);
        Box::new(InFlight {
            significant: EMPTY,
            negative: EMPTY,
            words: [0; TILES],
            visited: [0; TILES],
            refined: [0; TILES],
            near: [0; TILES],
            missing: [0; TILES],
            magnitude: [[0; TILES]; PLANES as usize],
            states: FIRST_STATES,
            refining: refinement::first_states(),
            coder: Coder::NONE,
            source: Source::default(),
            band: 0,
            stripes: 0,
            size: (0, 0),
            next: FIRST_PASS,
            end: FIRST_PASS,
        })
    }

    /// Ready for the first pass of a block. Only what a block of that size uses is cleared: a small one has little else to do.
    ///
    /// # Safety
    /// This processor is a `K`.
    pub unsafe fn open<K: Kind>(&mut self, job: &Job) {
        // SAFETY: asked of the caller.
        unsafe { self.source.read::<K>(job.data) }
        let work = inlined(
            #[inline(always)]
            move || self.open_here(job),
        );
        // SAFETY: asked of the caller.
        unsafe { K::with(work) }
    }
    #[inline(always)]
    fn open_here(&mut self, job: &Job) {
        self.coder = Coder::new(&mut self.source);
        (self.states, self.refining) = (FIRST_STATES, refinement::first_states());
        self.band = [0, 1, 0, 2][usize::from(job.band)];
        (self.next, self.end) = (FIRST_PASS, FIRST_PASS + usize::from(job.passes));
        let (w, h) = (usize::from(job.w), usize::from(job.h));
        self.stripes = h.div_ceil(4);
        if self.size != (job.w, job.h) {
            self.size = (job.w, job.h);
            for (tile, missing) in self.missing[..8 * self.stripes].iter_mut().enumerate() {
                let (columns, rows) = (w.saturating_sub(8 * (tile % 8)).min(8), (h - 4 * (tile / 8)).min(4));
                let all_rows = ((1u64 << (4 * columns)) - 1) as u32;
                *missing = !(all_rows & (((1 << rows) - 1) * 0x1111_1111));
            }
        }
        // (the string below the last stripe is read as well)
        for strings in [&mut self.significant, &mut self.negative] {
            strings.0.as_chunks_mut::<LINE>().0[..self.stripes + 2].fill([0; LINE]);
        }
        let used = 8 * self.stripes;
        for words in [&mut self.words, &mut self.refined, &mut self.near] {
            words[..used].fill(0);
        }
        self.visited[..used].copy_from_slice(&self.missing[..used]);
        if !h.is_multiple_of(4) {
            // A column that has not its four rows is never told as a whole (D.3.4). These samples below it, that nobody else looks at, make
            // every column of the last stripe look touched.
            let last = &mut self.significant.0[LINE * self.stripes..][..LINE];
            for tile in 0..8 {
                last[6 * tile..][..8].copy_from_slice(&BELOW.to_le_bytes());
            }
        }
    }

    /// The samples that have become significant on the plane of pass `next`, by the passes that are over and by what is done of the one
    /// under way, are ones there. The lanes do not write them one tile after the other: they are those that are significant, less those
    /// that were when the plane began. These are the ones that its refinement pass has just refined, if it had one, and then the plane has
    /// their bits already; if not, it has nothing yet, and they are those that the plane before had refined, and its new ones.
    ///
    /// # Safety
    /// This processor is a `K`.
    pub unsafe fn add_new<K: Kind>(&mut self, next: usize) {
        let work = inlined(
            #[inline(always)]
            move || {
                let read = inlined(
                    #[inline(always)]
                    |words: &Words, stripe: usize| {
                        // SAFETY: asked of the caller.
                        unsafe { stripe::read::<K::Stripe>(words, stripe) }
                    },
                );
                let plane = next / 3;
                if next % 3 == CLEANUP && plane > 0 {
                    for stripe in 0..self.stripes {
                        let new = read(&self.words, stripe).without(read(&self.refined, stripe));
                        let ones = &mut self.magnitude[plane];
                        stripe::write(ones, stripe, read(ones, stripe) | new);
                    }
                    return;
                }
                for stripe in 0..self.stripes {
                    let mut old = read(&self.refined, stripe);
                    if plane > 0 {
                        old = old | read(&self.magnitude[plane - 1], stripe);
                    }
                    stripe::write(&mut self.magnitude[plane], stripe, read(&self.words, stripe).without(old));
                }
            },
        );
        // SAFETY: asked of the caller.
        unsafe { K::with(work) }
    }

    /// The kind of the next pass, unless the last one is over.
    pub fn kind(&self) -> Option<usize> {
        (self.next < self.end).then_some(self.next % 3)
    }

    /// Its refinement pass is over. With `whole`, that pass had all the samples of the block: the clean-up and the significance pass that
    /// follow it, if they do, have none, and are over as well.
    pub fn refined(&mut self, whole: bool) {
        self.next += 1;
        if whole && self.next < self.end {
            // the clean-up
            self.next += 1;
            if self.next < self.end {
                // the significance pass, which has visited nothing
                self.visited = self.missing;
                self.next += 1;
            }
        }
    }
}
