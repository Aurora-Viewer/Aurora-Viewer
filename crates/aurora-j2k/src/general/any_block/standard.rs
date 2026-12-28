//! The arithmetic decoder as annex C writes it, with its 32-bit register that overflows.
//!
//! It is there for segments that no encoder made. Once a late carry has taken the code out of the interval, the decisions depend on what
//! falls off that register, and the one of `coder` has nothing of the kind. The block is then decoded again from its first pass by this
//! one: it gives what any other decoder of the standard would.

use super::coder::{Arithmetic, Desk, Segment, TABLES};
use super::passes;
use super::samples::Samples;

/// Its registers, and the segment that it reads.
pub struct Standard<'a> {
    /// A, C and CT.
    interval: u32,
    code: u32,
    shifts: u32,
    segment: &'a [u8],
    /// BP, from the start of the segment.
    at: usize,
    /// Bits shifted into the interval, those past the end of the segment included.
    used: u64,
}

impl<'a> Standard<'a> {
    /// INITDEC
    pub fn open(segment: &'a [u8]) -> Self {
        let mut coder = Standard {
            interval: 0x8000,
            code: 0,
            shifts: 0,
            segment,
            at: 0,
            used: 15,
        };
        coder.code = coder.byte(0) << 16;
        coder.byte_in();
        coder.code <<= 7;
        coder.shifts -= 7;
        coder
    }

    pub fn used(&self) -> u64 {
        self.used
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

    /// Pass `number` of a block, on its last plane.
    pub fn pass(&mut self, band: u8, number: u32, desk: &mut Desk, samples: &mut Samples) {
        // (what the late planes count costs nothing here: every plane is one)
        match (number % 3, band) {
            (0, 1) => passes::cleanup::<_, 1, true>(self, desk, samples),
            (0, 3) => passes::cleanup::<_, 3, true>(self, desk, samples),
            (0, _) => passes::cleanup::<_, 0, true>(self, desk, samples),
            (1, 1) => passes::significance::<_, 1, true>(self, desk, samples),
            (1, 3) => passes::significance::<_, 3, true>(self, desk, samples),
            (1, _) => passes::significance::<_, 0, true>(self, desk, samples),
            _ => passes::refinement(self, desk, samples),
        }
    }
}

impl Arithmetic for Standard<'_> {
    /// DECODE
    fn step(&mut self, _segment: &mut Segment, state: &mut u64) -> u64 {
        let qe = (*state >> 48) as u32;
        let next = |less_likely: bool| TABLES.next_states[usize::from(less_likely)][(*state & 0xFF) as usize];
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
            self.used += 1;
        }
        *state = next(less_likely);
        *state
    }

    fn room(&self) -> u64 {
        u64::from((self.interval - 0x8000).min(self.code >> 16))
    }

    fn shrink(&mut self, units: u64) {
        self.interval -= units as u32;
        self.code -= (units as u32) << 16;
    }
}
