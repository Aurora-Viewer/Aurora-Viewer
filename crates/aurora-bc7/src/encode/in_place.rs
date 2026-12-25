//! Blocks that are read where they are: those of the levels that are large enough,
//! and the others in the strip, where they are copied side by side. They all have
//! the first look, which writes most of them; `one_line` takes what is left of
//! those that have a single alpha, and the others go to the queues.

use super::{
    Band, ORDER, Run,
    queues::{Next, Queues, Waiting},
    tally::NONE,
};
use crate::{
    bits,
    processor::Kernels,
    texels::{BATCH, GROUPS, LANES},
};

/// Blocks that have the same distance between their rows: those of a band, or of the strip.
pub(super) struct InPlace {
    /// Eight by eight, those that have not had their first look: 4 rows of 128 bytes; where the blocks go in a row, for a band; a bit for
    /// each lane (`ORDER`) that has a block, which only the end of the strip does not have.
    pub(super) eights: [*const u8; GROUPS],
    pub(super) rows: [*mut u8; GROUPS],
    real: [u8; GROUPS],
    pub(super) new_ones: usize,
    /// One by one, those that wait for the kernel `one_line`. Fewer than a batch, but for the time of a first look.
    from: [*const u8; 2 * BATCH],
    to: [*mut u8; 2 * BATCH],
    alpha: [u32; 2 * BATCH],
    len: usize,
    pub(super) stride: usize,
    /// As `Waiting::band`.
    pub(super) band: u8,
}
impl InPlace {
    pub(super) const EMPTY: InPlace = InPlace {
        eights: [std::ptr::null(); GROUPS],
        rows: [std::ptr::null_mut(); GROUPS],
        real: [255; GROUPS],
        new_ones: 0,
        from: [std::ptr::null(); 2 * BATCH],
        to: [std::ptr::null_mut(); 2 * BATCH],
        alpha: [255; 2 * BATCH],
        len: 0,
        stride: 0,
        band: NONE,
    };

    /// Nothing is left of an earlier band, nor of a call that was cut short.
    pub(super) fn start(&mut self, stride: usize, band: u8) {
        (self.new_ones, self.len, self.stride, self.band) = (0, 0, stride, band);
    }
}

/// Runs `$what` for each bit of `$lanes`, a lane of the 64 of a batch, which is in group `$n` and holds the block at `$at` bytes
/// there. (One loop for each kind of block: a branch for each block would often be taken by surprise.)
macro_rules! each {
    ($lanes:expr, |$lane:ident, $n:ident, $at:ident| $what:block) => {
        let mut lanes: u64 = $lanes;
        while lanes != 0 {
            let $lane = lanes.trailing_zeros() as usize;
            lanes &= lanes - 1;
            let ($n, $at) = ($lane / LANES, 16 * ORDER[$lane % LANES]);
            $what
        }
    };
}

/// `STRIP`: the blocks of the strip, not those of `band`.
///
/// # Safety
///
/// For all of them: as [`super::run`].
impl<W: Kernels> Run<'_, W> {
    /// The columns from `x` on of row `y` of a band, copied into the strip.
    #[inline(always)]
    pub(super) unsafe fn copy<const ALPHA: bool>(&mut self, i: u8, band: &Band, y: usize, mut x: usize) {
        let (width, height, stride) = (band.width, band.height, 4 * band.width);
        // those that the level fills
        let whole = if 4 * y + 4 <= height { width / 4 } else { 0 };
        // SAFETY: by contract: the pointers made here stay inside the texels of the band, its blocks and the strip.
        unsafe {
            let from = band.texels.as_ptr().add(4 * y * stride);
            let out = band.out.add(16 * y * band.columns());
            while x < band.columns() {
                if self.queues.strip.len == BATCH {
                    self.strip::<ALPHA>();
                }
                let strip = &mut self.queues.strip;
                let at = strip.len;
                let mut many = 1;
                if x + LANES <= whole && at + LANES <= BATCH {
                    many = LANES;
                    for (line, to) in strip.rows.iter_mut().enumerate() {
                        let eight = from.add(line * stride + 16 * x).cast::<[u8; 16 * LANES]>().read_unaligned();
                        to.as_mut_ptr().add(16 * at).cast::<[u8; 16 * LANES]>().write_unaligned(eight);
                    }
                } else if x < whole {
                    for (line, to) in strip.rows.iter_mut().enumerate() {
                        let one = from.add(line * stride + 16 * x).cast::<[u8; 16]>().read_unaligned();
                        to.as_mut_ptr().add(16 * at).cast::<[u8; 16]>().write_unaligned(one);
                    }
                } else {
                    // padded with the texels of its edge
                    for (line, to) in strip.rows.iter_mut().enumerate() {
                        let line = (4 * y + line).min(height - 1);
                        for (column, to) in to[16 * at..][..16].as_chunks_mut::<4>().0.iter_mut().enumerate() {
                            let column = (4 * x + column).min(width - 1);
                            to.copy_from_slice(&band.texels[line * stride + 4 * column..][..4]);
                        }
                    }
                }
                for block in 0..many {
                    strip.to[at + block] = out.add(16 * (x + block));
                    strip.band[at + block] = i;
                }
                strip.len += many;
                x += many;
            }
        }
    }

    /// The blocks of the strip.
    #[inline(never)]
    pub(super) unsafe fn strip<const ALPHA: bool>(&mut self) {
        let count = std::mem::take(&mut self.queues.strip.len);
        let from = self.queues.strip.rows.as_ptr().cast::<u8>();
        self.queues.in_place[1].start(16 * BATCH, NONE);
        // SAFETY: by contract; nothing is added to the strip while its blocks are read.
        unsafe {
            let list = &mut self.queues.in_place[1];
            for (n, first) in (0..count).step_by(LANES).enumerate() {
                let real = (0..LANES).fold(0, |real, lane| real | u8::from(first + ORDER[lane] < count) << lane);
                (list.eights[n], list.real[n]) = (from.add(16 * first), real);
                list.new_ones += 1;
            }
            self.first_look::<ALPHA, true>(&Band::NONE);
            self.one_line::<ALPHA, true>(&Band::NONE);
        }
    }

    /// The first look at the blocks that have not had it. Those that are easy, or of one texel, are written; the others go to the end
    /// of the list, or to a queue.
    #[inline(never)]
    pub(super) unsafe fn first_look<const ALPHA: bool, const STRIP: bool>(&mut self, band: &Band) {
        // (field by field: `list.eights` points into another one, the strip)
        let Queues {
            ref mut in_place,
            ref strip,
            ref mut aside,
            ref mut seen,
            ..
        } = *self.queues;
        let list = &mut in_place[usize::from(STRIP)];
        let count = std::mem::take(&mut list.new_ones);
        if count == 0 {
            return;
        }
        // the blocks of the strip do not go in a row: they are written aside first
        let out = if STRIP {
            aside.each_mut().map(|eight| eight.as_mut_ptr())
        } else {
            list.rows
        };
        // SAFETY: by contract.
        unsafe { W::first_look::<ALPHA>(&list.eights, list.stride, &out, count, seen) };

        let real = u64::from_le_bytes(list.real) & u64::MAX >> (BATCH - LANES * count);
        let is_done = u64::from_le_bytes(seen.is_done) & real;
        let one_colour = u64::from_le_bytes(seen.one_colour) & real;
        let one_alpha = if ALPHA { u64::from_le_bytes(seen.one_alpha) } else { u64::MAX };
        // SAFETY: by contract.
        unsafe {
            macro_rules! goes_to {
                ($lane:ident, $n:ident, $at:ident) => {
                    if STRIP {
                        strip.to[LANES * $n + ORDER[$lane % LANES]]
                    } else {
                        list.rows[$n].add($at)
                    }
                };
            }
            if STRIP {
                each!(is_done, |lane, n, at| {
                    let made = aside[n].as_ptr().add(at).cast::<[u8; 16]>().read();
                    goes_to!(lane, n, at).cast::<[u8; 16]>().write_unaligned(made);
                });
            }
            each!(one_colour & one_alpha, |lane, n, at| {
                let texel = list.eights[n].add(at).cast::<u32>().read_unaligned() | if ALPHA { 0 } else { 0xff00_0000 };
                if seen.last.0 != texel {
                    seen.last = (texel, bits::one_texel(texel.to_le_bytes()).to_le_bytes());
                }
                goes_to!(lane, n, at).cast::<[u8; 16]>().write_unaligned(seen.last.1);
            });
            let mut len = list.len;
            each!(one_alpha & real & !one_colour & !is_done, |lane, n, at| {
                list.from[len] = list.eights[n].add(at);
                list.to[len] = goes_to!(lane, n, at);
                if ALPHA {
                    list.alpha[len] = seen.alpha[lane];
                }
                len += 1;
            });
            list.len = len;
            let others = real & !one_alpha & !is_done;
            if ALPHA && others != 0 {
                self.others::<STRIP>(band, others & one_colour, others & !one_colour);
            }
            if len >= BATCH {
                self.one_line::<ALPHA, STRIP>(band);
            }
        }
    }

    /// Of the last batch that had its first look, these lanes: blocks of one colour whose alpha varies, and those where both vary.
    #[inline(never)]
    unsafe fn others<const STRIP: bool>(&mut self, band: &Band, one_colour: u64, others: u64) {
        let list = &self.queues.in_place[usize::from(STRIP)];
        let (stride, eights, rows) = (list.stride, list.eights, list.rows);
        // SAFETY: by contract.
        unsafe {
            macro_rules! goes_to {
                ($lane:ident, $n:ident, $at:ident) => {
                    if STRIP {
                        self.queues.strip.to[LANES * $n + ORDER[$lane % LANES]]
                    } else {
                        rows[$n].add($at)
                    }
                };
            }
            each!(one_colour, |lane, n, at| {
                let to = goes_to!(lane, n, at);
                if self.queues.one_colour.len == BATCH {
                    self.one_colour();
                }
                self.queues
                    .one_colour
                    .add(eights[n].add(at), stride, Waiting { to, ..Waiting::NONE });
            });
            each!(others, |lane, n, at| {
                let (from, to) = (eights[n].add(at), goes_to!(lane, n, at));
                self.ask(self.left::<STRIP>(band, from, to), stride);
            });
        }
    }

    /// What a search has to know of a block that is at `from`, in `band` or in the strip, and goes to `to`.
    #[inline(always)]
    fn left<const STRIP: bool>(&self, band: &Band, from: *const u8, to: *mut u8) -> Waiting {
        let mut block = Waiting { from, to, ..Waiting::NONE };
        if STRIP {
            let strip = &self.queues.strip;
            let at = (from as usize - strip.rows.as_ptr() as usize) / 16;
            block.level = self.bands[usize::from(strip.band[at])].level_of(to);
        } else {
            (block.level, block.band) = (band.level_of(to), self.queues.in_place[0].band);
        }
        block
    }

    /// The first blocks of the list for the kernel `one_line`: `BATCH` of them, or all there are.
    #[inline(never)]
    pub(super) unsafe fn one_line<const ALPHA: bool, const STRIP: bool>(&mut self, band: &Band) {
        static OPAQUE: [u32; BATCH] = [255; BATCH];
        let Queues {
            ref mut in_place,
            ref mut found,
            ..
        } = *self.queues;
        let list = &mut in_place[usize::from(STRIP)];
        let count = list.len.min(BATCH);
        if count == 0 {
            return;
        }
        // the lanes without a block read the last one, and write aside
        let mut aside = [0u8; 16];
        let aside = aside.as_mut_ptr();
        for lane in count..count.next_multiple_of(LANES) {
            (list.from[lane], list.alpha[lane], list.to[lane]) = (list.from[count - 1], list.alpha[count - 1], aside);
        }
        let ([from, _], [to, _], [alpha, _]) = (
            list.from.as_chunks::<BATCH>().0,
            list.to.as_chunks::<BATCH>().0,
            list.alpha.as_chunks::<BATCH>().0,
        ) else {
            unreachable!()
        };
        let alpha = if ALPHA { alpha } else { &OPAQUE };
        // SAFETY: by contract.
        unsafe { W::one_line::<ALPHA>(from, list.stride, alpha, to, count.div_ceil(LANES), found) };
        let mut off = u64::from_le_bytes(found.off) & u64::MAX >> (BATCH - count);
        while off != 0 {
            let lane = off.trailing_zeros() as usize;
            off &= off - 1;
            // SAFETY: by contract.
            unsafe { self.is_off::<ALPHA, STRIP>(band, lane) };
        }
        // SAFETY: by contract.
        unsafe { self.look() };
        // the few that did not fit come to the front
        let list = &mut self.queues.in_place[usize::from(STRIP)];
        list.len -= count;
        if list.len > 0 {
            list.from.copy_within(BATCH.., 0);
            list.to.copy_within(BATCH.., 0);
            list.alpha.copy_within(BATCH.., 0);
        }
    }

    /// The kernel `one_line` has left the block of this lane off.
    #[inline(never)]
    unsafe fn is_off<const ALPHA: bool, const STRIP: bool>(&mut self, band: &Band, lane: usize) {
        let list = &self.queues.in_place[usize::from(STRIP)];
        let (from, to, alpha, stride) = (list.from[lane], list.to[lane], list.alpha[lane], list.stride);
        let mut block = self.left::<STRIP>(band, from, to);
        // SAFETY: by contract.
        unsafe {
            if ALPHA && alpha != 255 {
                self.ask(block, stride);
            } else {
                (block.loss, block.next) = (self.queues.found.error[lane], Next::Opaque);
                self.tally.doubt(block.level);
                self.ask_again(block, from, stride);
            }
        }
    }
}
