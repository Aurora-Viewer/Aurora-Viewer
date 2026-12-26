//! From rows of texels to blocks: what each block needs, and queues where those that
//! need the same thing wait until every lane has work.
//!
//! What a block becomes depends on its texels alone, never on its neighbours, on the
//! queue where it waited nor on what became of the others: a level has the same
//! bytes in one go, by bands, or shared among threads.
//!
//! So the order is free, and it is chosen for the textures that have to be refused.
//! Blocks that do not count for the verdict get no second look before the bands have
//! all been judged. Once a level may be refused, those that do count wait as well:
//! the worst of them go first, no more at a time than it takes to refuse it.

mod in_place;
mod queues;
mod searches;
mod tally;

use std::marker::PhantomData;

use crate::{
    processor::Kernels,
    rule::Looked,
    texels::{BATCH, GROUPS, LANES},
};
pub(crate) use queues::Queues;
use tally::NONE;
pub(crate) use tally::{LEVELS, Tally};

/// Which of eight blocks side by side is in each lane, when a register is loaded with two of them.
pub(crate) const ORDER: [usize; LANES] = [0, 2, 4, 6, 1, 3, 5, 7];

/// Some whole rows of blocks of a level, or all of them.
#[derive(Clone, Copy)]
pub(crate) struct Band<'a> {
    pub(crate) texels: &'a [u8],
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// How many rows of blocks the level has before.
    pub(crate) rows_before: u32,
    /// Where its first block goes.
    pub(crate) out: *mut u8,
    /// Where its blocks that are off are counted, and which of its blocks the rule looks at.
    pub(crate) level: u8,
    pub(crate) looked: Looked,
}
impl Band<'_> {
    pub(crate) const NONE: Band<'static> = Band {
        texels: &[],
        width: 0,
        height: 0,
        rows_before: 0,
        out: std::ptr::null_mut(),
        level: 0,
        looked: Looked::NONE,
    };
    pub(crate) fn columns(&self) -> usize {
        self.width.div_ceil(4)
    }
    pub(crate) fn rows(&self) -> usize {
        self.height.div_ceil(4)
    }
    /// The level of the block that goes to `to`, or `NONE` if it does not count for the verdict.
    fn level_of(&self, to: *const u8) -> u8 {
        let at = (to as usize - self.out as usize) / 16;
        let (row, column) = (at / self.columns(), at % self.columns());
        if self.looked.has(column as u32, self.rows_before + row as u32) {
            self.level
        } else {
            NONE
        }
    }
}

/// A call of [`run`].
struct Run<'a, W> {
    bands: &'a [Band<'a>],
    queues: &'a mut Queues,
    tally: &'a mut Tally,
    /// How many blocks in doubt make it worth having a look at the worst of them.
    look_at: usize,
    /// Blocks can be put off, in `in_doubt` and `later`: not once those are being emptied.
    can_wait: bool,
    /// A level is about to be refused: few blocks at a time.
    judging: bool,
    instructions: PhantomData<W>,
}

/// Encodes these bands, `LEVELS` at the most. False as soon as a level has more blocks off than it may: what is written then is of no
/// use. `ALPHA`: the alpha is kept, and the colours count as it shows them; otherwise all comes out opaque.
///
/// # Safety
///
/// The instructions of `W`. Of each band: `texels` holds `width` by `height` texels of four bytes, `out` has room for
/// `width.div_ceil(4)` by `height.div_ceil(4)` blocks of 16 bytes, and `level` is below `LEVELS`.
#[inline(always)]
pub(crate) unsafe fn run<W: Kernels, const ALPHA: bool>(bands: &[Band], queues: &mut Queues, tally: &mut Tally) -> bool {
    queues.clear();
    let mut run = Run::<W> {
        bands,
        queues,
        tally,
        look_at: 0,
        can_wait: true,
        judging: false,
        instructions: PhantomData,
    };
    // SAFETY: by contract.
    unsafe {
        for (i, band) in bands.iter().enumerate() {
            run.band::<ALPHA>(i as u8, band);
            if run.tally.refused {
                return false;
            }
            run.queues.later.append(&mut run.queues.in_doubt);
        }
        run.can_wait = false;
        run.strip::<ALPHA>();
        run.one_colour();
        // (what has been put off joins what the queues still hold: more lanes at work)
        for i in 0..run.queues.later.len() {
            if run.tally.refused {
                return false;
            }
            run.back(run.queues.later[i]);
        }
        run.every_search();
    }
    !run.tally.refused
}

impl<'a, W: Kernels> Run<'a, W> {
    /// Band `i`: its blocks written, or in a queue. Returns early when a level is refused.
    ///
    /// # Safety
    ///
    /// As [`run`].
    #[inline(always)]
    unsafe fn band<const ALPHA: bool>(&mut self, i: u8, band: &Band<'a>) {
        let (columns, height, stride) = (band.columns(), band.height, 4 * band.width);
        // The columns of blocks that are read where they are. Small levels wait together in the strip: each of them alone would leave
        // most lanes without work.
        let whole = band.width / 4;
        let direct = if whole * (height / 4) >= BATCH { whole / LANES * LANES } else { 0 };
        self.queues.in_place[0].start(stride, i);
        self.look_at = 2 * (self.tally.may_be_off[usize::from(band.level)] as usize).min(1 << 20) + BATCH;
        // SAFETY: by contract: the pointers made here stay inside the texels of the band and its blocks.
        unsafe {
            for y in 0..band.rows() {
                let mut x = 0;
                if 4 * y + 4 <= height {
                    let (from, out) = (band.texels.as_ptr().add(4 * y * stride), band.out.add(16 * y * columns));
                    // the next row of blocks is most often in other pages of memory, where no processor looks ahead by itself
                    let next = if 4 * y + 8 <= height { 4 * stride } else { 0 };
                    while x < direct {
                        if next > 0 {
                            for line in 0..4 {
                                fetch(from.add(next + line * stride + 16 * x));
                                fetch(from.add(next + line * stride + 16 * x + 64));
                            }
                        }
                        let list = &mut self.queues.in_place[0];
                        let n = list.new_ones;
                        (list.eights[n], list.rows[n]) = (from.add(16 * x), out.add(16 * x));
                        list.new_ones = n + 1;
                        if n + 1 == GROUPS {
                            self.first_look::<ALPHA, false>(band);
                        }
                        x += LANES;
                    }
                }
                if x < columns {
                    self.copy::<ALPHA>(i, band, y, x);
                }
                if self.tally.refused {
                    return;
                }
            }
            self.first_look::<ALPHA, false>(band);
            self.one_line::<ALPHA, false>(band);
            if self.tally.may_be_at_risk(band.level) {
                self.with_alpha();
            }
            if self.tally.at_risk(band.level) {
                self.judge(band.level, true);
            }
        }
    }
}

/// Asks for the 64 bytes around `at`, which will be read soon. Any address will do.
#[inline(always)]
fn fetch(at: *const u8) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: it reads nothing, and every such processor has it.
    unsafe {
        std::arch::x86_64::_mm_prefetch::<{ std::arch::x86_64::_MM_HINT_T0 }>(at.cast())
    };
    #[cfg(not(target_arch = "x86_64"))]
    let _ = at;
}
