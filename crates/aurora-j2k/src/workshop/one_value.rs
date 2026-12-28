//! Blocks whose samples are all alike, without going through them: those of a texture of one colour, or of an alpha that is opaque
//! everywhere.
//!
//! Such a block has some forty bytes, and costs as much as a picture of two thousand: 4096 samples, and a decision for each of them in each
//! of ten planes. But if all are alike, all become significant in the first plane, each with the same neighbours as the one before; from
//! then on a plane is one refinement pass, in one context. So it is known beforehand which decision comes next, and in which context, for
//! the whole block. As long as these are the likely ones, what `n` of them take off the interval is `n` times the same number: a division
//! says how many come before the next shift, and thousands go at once. At the first decision that is not the one foretold the samples are
//! not all alike, and the block goes to the machines like any other.
//!
//! Measured in December 2026 over 695 textures, on a large core: all their 381 blocks of one value are known, in 4,700 cycles instead of
//! 175,000; another block costs 250 cycles before it is given up. At 1/32 of the size they took 40 % of the time of all blocks: one texture
//! in four has one colour.

#[cfg(test)]
mod tests;

use crate::block::{Cell, Job, SIDE};
use crate::states::STATES;

/// A longer block has other samples too: 100 bytes at most over these textures.
const LONGEST: usize = 192;

/// The contexts of table D.1 in the band LL, by what is significant already: nothing; the sample above; the one at the left, with one at a
/// corner; both.
const NONE: usize = 0;
const ABOVE: usize = 3;
const LEFT: usize = 6;
const BOTH: usize = 7;
/// Those of the signs, where the neighbours have that of the sample; and those of a refinement.
const SIGN_ALONE: usize = 9;
const SIGN_ABOVE: usize = 10;
const SIGN_LEFT: usize = 12;
const SIGN_BOTH: usize = 13;
const FIRST_REFINEMENT: usize = 15;
const REFINEMENT: usize = 16;
const RUN_LENGTH: usize = 17;
const UNIFORM: usize = 18;

/// The arithmetic decoder of the standard, to the letter: whatever the bytes, it says what the block machines say.
struct Coder<'a> {
    data: &'a [u8],
    at: usize,
    a: u32,
    c: u32,
    /// Bits before the next byte.
    ct: u32,
    /// By context: twice the number of its state, and its likely decision.
    contexts: [u8; 19],
}

impl Coder<'_> {
    fn new(data: &[u8]) -> Coder<'_> {
        let mut contexts = [0; 19];
        (contexts[NONE], contexts[RUN_LENGTH], contexts[UNIFORM]) = (2 * 4, 2 * 3, 2 * 46);
        let mut coder = Coder {
            data,
            at: 0,
            a: 0x8000,
            c: 0,
            ct: 0,
            contexts,
        };
        coder.c = coder.byte(0) << 16;
        coder.byte_in();
        coder.c <<= 7;
        coder.ct -= 7;
        coder
    }

    fn byte(&self, at: usize) -> u32 {
        self.data.get(at).map_or(0xFF, |&byte| byte.into())
    }

    fn byte_in(&mut self) {
        let next = self.byte(self.at + 1);
        let (more, bits, bytes) = if self.byte(self.at) != 0xFF {
            (next << 8, 8, 1)
        } else if next > 0x8F {
            (0xFF00, 8, 0)
        } else {
            (next << 9, 7, 1)
        };
        self.c = self.c.wrapping_add(more);
        self.ct = bits;
        self.at += bytes;
    }

    /// The likely decision of a context, and what it takes off the interval.
    fn likely(&self, context: usize) -> bool {
        self.contexts[context] & 1 == 1
    }
    fn takes(&self, context: usize) -> u32 {
        STATES[usize::from(self.contexts[context] >> 1)].qe.into()
    }

    /// One decision.
    fn decision(&mut self, context: usize) -> bool {
        let likely = self.contexts[context] & 1;
        let state = STATES[usize::from(self.contexts[context] >> 1)];
        let qe = u32::from(state.qe);
        self.a -= qe;
        let is_unlikely = if self.c >> 16 < qe {
            let is_exchanged = self.a < qe;
            self.a = qe;
            !is_exchanged
        } else {
            self.c -= qe << 16;
            if self.a & 0x8000 != 0 {
                return likely == 1;
            }
            self.a < qe
        };
        while self.a & 0x8000 == 0 {
            if self.ct == 0 {
                self.byte_in();
            }
            let shift = (self.a.leading_zeros() - 16).min(self.ct);
            self.a <<= shift;
            self.c <<= shift;
            self.ct -= shift;
        }
        self.contexts[context] = if is_unlikely {
            2 * state.next_unlikely + (likely ^ u8::from(state.switch))
        } else {
            2 * state.next_likely + likely
        };
        (likely == 1) != is_unlikely
    }

    /// These decisions one after the other, all of it so many times over: whether each is the one foretold.
    fn decides<const N: usize>(&mut self, foretold: [(usize, bool); N], mut times: u32) -> bool {
        while times > 0 {
            if foretold.iter().all(|&(context, decision)| self.likely(context) == decision) {
                // as many as leave the interval at its half at least, and the code above what they take: none of them shifts anything
                let each: u32 = foretold.iter().map(|&(context, _)| self.takes(context)).sum();
                let room = (self.a - 0x8000).min(self.c >> 16);
                let now = if each * times <= room { times } else { room / each };
                self.a -= now * each;
                self.c -= (now * each) << 16;
                times -= now;
                if times == 0 {
                    return true;
                }
            }
            if !foretold.iter().all(|&(context, decision)| self.decision(context) == decision) {
                return false;
            }
            times -= 1;
        }
        true
    }
}

/// The value of all the samples of a block of the coarsest band, if they are all alike and an encoder has written them as it does; `None`
/// says nothing of them. The job is within its bounds.
pub fn value(job: &Job) -> Option<i16> {
    if job.band != 0 || job.data.len() > LONGEST {
        return None;
    }
    let (width, height, passes) = (u32::from(job.w), u32::from(job.h), u32::from(job.passes));
    let mut coder = Coder::new(job.data);
    // The clean-up of the first plane. Its first sample has no neighbour yet: a whole column of four is one decision, and two more say
    // which of them comes first.
    let is_significant = if height >= 4 {
        coder.decision(RUN_LENGTH) && !coder.decision(UNIFORM) && !coder.decision(UNIFORM)
    } else {
        coder.decision(NONE)
    };
    if !is_significant {
        return None;
    }
    let is_negative = coder.decision(SIGN_ALONE);
    // The others have their neighbours, with the same sign. (In a single row the left one is alone: another context, that starts alike.)
    let above = [(ABOVE, true), (SIGN_ABOVE, false)];
    let left = [(LEFT, true), (SIGN_LEFT, false)];
    let both = [(BOTH, true), (SIGN_BOTH, false)];
    let rows = height.min(4);
    let is_one_value = coder.decides(above, rows - 1)
        && if rows == 1 {
            coder.decides(left, width - 1)
        } else {
            (1..width).all(|_| coder.decides(left, 1) && coder.decides(both, rows - 1))
        }
        && (4..height).step_by(4).all(|y| {
            let rows = (height - y).min(4);
            coder.decides(above, rows) && coder.decides(both, (width - 1) * rows)
        });
    if !is_one_value {
        return None;
    }
    // Then a refinement a plane: nothing is left for the two other passes.
    let mut value = 1;
    let planes = (passes + 4) / 3;
    for plane in 1..planes {
        // (the last plane may stop before its own)
        let is_there = 3 * plane < passes + 1;
        // (a single sample has another context for its first one, that starts alike)
        let context = if plane == 1 { FIRST_REFINEMENT } else { REFINEMENT };
        let bit = is_there && coder.decision(context);
        if is_there && !coder.decides([(context, bit)], width * height - 1) {
            return None;
        }
        value = 2 * value + i32::from(bit);
    }
    // the middle of what is not known; a plane whose refinement never came is not known either
    let mut value = (2 * value + 1 + i32::from(passes % 3 == 2)) << (u32::from(job.planes) - planes);
    if job.lossless {
        value &= !1;
    }
    let value = if is_negative { -value } else { value };
    Some(i16::try_from(value).expect("14 planes in half steps are 15 bits and a sign"))
}

/// The cell of such a block, and its map, as the machines give them.
///
/// # Safety
/// `job.out` points to a cell that is valid for writes and that nothing else touches meanwhile.
pub unsafe fn fill(job: &Job, value: i16) -> u64 {
    let (width, height) = (usize::from(job.w), usize::from(job.h));
    // SAFETY: asked of the caller.
    let cell: &mut Cell = unsafe { &mut *job.out };
    let (across, down) = (width.div_ceil(8), height.div_ceil(8));
    // the squares that the block touches are written whole
    for (y, row) in cell.0.as_chunks_mut::<SIDE>().0.iter_mut().take(8 * down).enumerate() {
        let inside = if y < height { width } else { 0 };
        row[..inside].fill(value);
        row[inside..8 * across].fill(0);
    }
    let row = 0xFF >> (8 - across);
    (0..down).fold(0, |map, y| map | row << (8 * y))
}
