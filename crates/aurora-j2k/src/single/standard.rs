//! The arithmetic decoder as annex C writes it, with its 32-bit register that overflows.
//!
//! It is there for segments that no encoder made. Once a late carry has taken the code out of the interval, the decisions depend on what
//! falls off that register, and the one of `coder` has nothing of the kind. The block is then decoded again from its first pass by this
//! one: it gives what any other decoder of the standard would.

use super::open_block::{Desk, OpenBlock};
use super::passes::{self, Arithmetic, FIRST_PASS, Left, REFINEMENT, SIGNIFICANCE};
use super::portable;
use super::tile::Stripe;
use crate::block::Job;

/// Its registers, and the segment that it reads.
struct Standard<'a> {
    /// A, C and CT.
    interval: u32,
    code: u32,
    shifts: u32,
    segment: &'a [u8],
    /// BP, from the start of the segment.
    at: usize,
}

/// All the passes of a block, from the first one.
#[cold]
#[inline(never)]
pub fn decode(desk: &mut Desk, block: &mut OpenBlock, job: &Job) {
    match job.band {
        1 => decode_band::<1>(desk, block, job),
        3 => decode_band::<3>(desk, block, job),
        _ => decode_band::<0>(desk, block, job),
    }
}

fn decode_band<const BAND: usize>(desk: &mut Desk, block: &mut OpenBlock, job: &Job) {
    block.clear(job.w.into(), job.h.into());
    desk.take(block);
    let mut coder = Standard::new(job.data);
    for i in FIRST_PASS..FIRST_PASS + usize::from(job.passes) {
        block.begin_pass(i);
        match i % 3 {
            SIGNIFICANCE => passes::significance::<_, BAND>(&mut coder, desk, block, i / 3),
            REFINEMENT => passes::refinement(&mut coder, desk, block, i / 3),
            _ => passes::cleanup::<_, BAND>(&mut coder, desk, block, i / 3),
        }
    }
}

impl<'a> Standard<'a> {
    /// INITDEC
    fn new(segment: &'a [u8]) -> Self {
        let mut coder = Standard {
            interval: 0x8000,
            code: 0,
            shifts: 0,
            segment,
            at: 0,
        };
        coder.code = coder.byte(0) << 16;
        coder.byte_in();
        coder.code <<= 7;
        coder.shifts -= 7;
        coder
    }

    /// Past the end of the segment, FF: two of them are a marker, where the decoder stays for good.
    fn byte(&self, at: usize) -> u32 {
        self.segment.get(at).map_or(0xFF, |byte| u32::from(*byte))
    }

    /// BYTEIN
    fn byte_in(&mut self) {
        let next = self.byte(self.at + 1);
        if self.byte(self.at) != 0xFF {
            self.at += 1;
            self.code = self.code.wrapping_add(next << 8);
            self.shifts = 8;
        } else if next > 0x8F {
            self.code = self.code.wrapping_add(0xFF00);
            self.shifts = 8;
        } else {
            self.at += 1;
            self.code = self.code.wrapping_add(next << 9);
            self.shifts = 7;
        }
    }
}

impl Arithmetic for Standard<'_> {
    /// DECODE
    fn step(&mut self, desk: &mut Desk, _block: &mut OpenBlock, state: &mut u64) -> u64 {
        let qe = (*state >> 48) as u32;
        let next = |less_likely: bool| desk.next_states[usize::from(less_likely)][(*state & 0xFF) as usize];
        self.interval -= qe;
        let less_likely = if self.code >> 16 < qe {
            let less_likely = self.interval >= qe;
            self.interval = qe;
            less_likely
        } else {
            self.code -= qe << 16;
            if self.interval & 0x8000 != 0 {
                return next(false);
            }
            self.interval < qe
        };
        while self.interval & 0x8000 == 0 {
            if self.shifts == 0 {
                self.byte_in();
            }
            self.interval <<= 1;
            self.code <<= 1;
            self.shifts -= 1;
        }
        *state = next(less_likely);
        *state
    }

    /// It never takes several decisions at once.
    fn room(&self) -> u64 {
        0
    }
    fn shrink(&mut self, _units: u64) {}

    fn near(&self, block: &mut OpenBlock, stripe: Stripe) -> u32 {
        portable::near(block, stripe)
    }
    fn left(&self, block: &mut OpenBlock, stripe: Stripe, left: &mut Left) -> u32 {
        portable::what_is_left(block, stripe, left)
    }
}
