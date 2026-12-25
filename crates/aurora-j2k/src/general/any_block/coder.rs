//! The arithmetic decoder of annex C, in registers of 64 bits: that of `single::coder`, for a block of several codeword segments.
//!
//! The standard keeps an interval A and the place C of the code in it. A decision cuts the interval in two, Qe at the bottom and the rest
//! above; the part that holds the code is kept, and tells the symbol: the likely one for the larger part. Here:
//!
//! - the code is kept complemented, `V = !C`, so that a single addition compares and subtracts;
//! - A and V stay where they are in their registers when the interval has halved: it is Qe that is shifted down to their scale, by as many
//!   places S as A has leading zeros. A renormalisation is then one operation, whatever the number of its shifts, and new bits of the
//!   segment come 41 at a time or more;
//! - a context changes state when, and only when, the interval is renormalised: when S has changed.

use super::calm::Calm;
#[cfg(target_arch = "x86_64")]
use super::laid_out::LaidOut;
use super::stream::Stream;
use super::tables::{self, Context, States, Windows};
use std::hint::select_unpredictable;
use std::marker::PhantomData;
use std::num::NonZeroU64;

/// What the decisions look up.
#[repr(C, align(64))]
pub struct Tables {
    /// The state words that follow the more and the less likely symbol, by the low byte of a word.
    pub next_states: [[u64; 256]; 2],
    /// 2^32 / Qe, by the low bits of a state word.
    pub inverses: [u32; 128],
    pub windows: Windows,
}

pub static TABLES: Tables = Tables {
    next_states: tables::next_states(),
    inverses: tables::inverses(),
    windows: Windows::new(),
};

/// What changes all the time.
#[derive(Default)]
pub struct Desk {
    /// The states of the contexts of the block.
    pub states: States,
    /// The arithmetic-coded segment under way.
    pub segment: Segment,
    /// What is known of the late planes of a block.
    pub calm: Calm,
    /// Room for a refinement pass that is laid out.
    #[cfg(target_arch = "x86_64")]
    pub laid_out: LaidOut,
}

/// An arithmetic decoder.
pub trait Arithmetic {
    /// One decision of the context whose state word is `state`, which becomes the next one: the answer is in the bit [`tables::DECISION`].
    fn step(&mut self, segment: &mut Segment, state: &mut u64) -> u64;
    /// How much the interval may lose, in units of Qe, without being renormalised nor reaching the code: as long as they take no more than
    /// that, decisions all give their likely symbol and change nothing else.
    fn room(&self) -> u64;
    /// Takes as much off it.
    fn shrink(&mut self, units: u64);

    #[inline(always)]
    fn decide(&mut self, desk: &mut Desk, context: Context) -> u64 {
        let mut state = desk.states[context];
        let decision = self.step(&mut desk.segment, &mut state);
        desk.states[context] = state;
        decision
    }
}

/// What a decision needs, held in registers for the length of a pass.
#[derive(Clone, Copy)]
pub struct Registers {
    /// A: 16 bits, the top one at bit `63 - scale`.
    pub interval: u64,
    /// V, at the same scale, with bits of the segment that are still to be used below: its last one is the last that was taken.
    pub code: u64,
    /// S. At least 8, so that the low byte of a state word falls off when it is shifted; [`FULL`] when the last bit of Qe is at bit 0.
    pub scale: u64,
}

/// New bits are due when S goes past this.
pub const FULL: u64 = 48;

/// The segment under way, and how far it is read: one decision in twenty looks at it.
#[derive(Default)]
pub struct Segment {
    stream: Stream,
    /// Bits taken from it, and those that come before its next late carry (`Stream::late`).
    taken: u64,
    late: u64,
    /// Late carries met.
    carries: usize,
    /// One of them took the code out of the interval: what the standard says next is for [`super::standard`] to tell.
    pub is_broken: bool,
}

impl Segment {
    /// Before the first decision of a segment.
    pub fn open(&mut self, bytes: &[u8]) -> Registers {
        self.stream.read(bytes);
        (self.taken, self.late) = (0, self.stream.late[0]);
        (self.carries, self.is_broken) = (0, false);
        // The 16 bits of the interval begin with a zero of ours, then come the first 15 of the segment: as if they were due.
        let mut registers = Registers {
            interval: 1,
            code: !0,
            scale: 63,
        };
        registers.refill(self);
        registers
    }

    /// Bits of the segment that the decisions have used so far, those past its end included: as many as the decoder of the standard has
    /// shifted into its interval.
    pub fn used(&self, registers: &Registers) -> u64 {
        self.taken + registers.scale - FULL
    }
}

impl Registers {
    /// Takes as many bits of the segment as it needs for S to be 8 again. S is above [`FULL`].
    #[inline(always)]
    pub fn refill(&mut self, segment: &mut Segment) {
        let count = self.scale - 8;
        if segment.taken + count > segment.late {
            *self = self.refill_over_a_carry(segment);
            return;
        }
        // (A is never zero: `count` is 41 to 55)
        self.take(count, segment);
    }

    /// Takes `count` more bits, 1 to 55.
    #[inline(always)]
    fn take(&mut self, count: u64, segment: &mut Segment) {
        // (`len` leaves 8 bytes to read)
        let at = segment.taken.min(segment.stream.len());
        let next = segment.stream.bits[(at >> 3) as usize..]
            .first_chunk()
            .expect("the zeros behind a segment");
        let next = u64::from_be_bytes(*next) << (at & 7);
        self.interval <<= count;
        self.code = (self.code << count).wrapping_add(next >> (64 - count));
        self.scale -= count;
        segment.taken += count;
    }

    /// The same when a late carry is on the way: nothing is taken past it until all the bits before it are used and one more is wanted.
    /// That is when the decoder of the standard reads the byte that holds it, and adds it to C.
    ///
    /// By value both ways: a pointer to the registers, even on a way that is hardly ever taken, would keep them in memory all along a pass.
    #[cold]
    #[inline(never)]
    fn refill_over_a_carry(mut self, segment: &mut Segment) -> Registers {
        while self.scale > FULL {
            let count = (self.scale - 8).min(segment.late - segment.taken);
            if count > 0 {
                self.take(count, segment);
            }
            if self.scale > FULL {
                self.code = self.code.wrapping_sub(1);
                segment.carries += 1;
                segment.late = segment.stream.late[segment.carries];
                // No encoder makes the code leave the interval. Where a damaged segment does, what the registers of the standard say next
                // depends on how they overflow: the block will be decoded again, and until then any place in the interval will do.
                if (self.code.wrapping_add(self.interval) as i64) < 0 {
                    segment.is_broken = true;
                    self.code = self.interval.wrapping_neg();
                }
            }
        }
        self
    }
}

/// What a processor does its own way: a decision, without the bits that it may ask for.
pub trait Step {
    /// The state word `state` becomes the next one; the answer is in the bit [`tables::DECISION`].
    ///
    /// # Safety
    /// The processor has the instructions that this way wants.
    unsafe fn step(registers: &mut Registers, state: &mut u64) -> u64;
}

/// The decoder of a pass, on the processor that it runs on.
pub struct Floating<S: Step> {
    registers: Registers,
    step: PhantomData<S>,
}

impl<S: Step> Floating<S> {
    /// # Safety
    /// The processor has the instructions that `S` wants.
    #[inline(always)]
    pub unsafe fn take(registers: &Registers) -> Self {
        Floating {
            registers: *registers,
            step: PhantomData,
        }
    }

    #[inline(always)]
    pub fn leave(self) -> Registers {
        self.registers
    }
}

impl<S: Step> Arithmetic for Floating<S> {
    #[inline(always)]
    fn step(&mut self, segment: &mut Segment, state: &mut u64) -> u64 {
        // SAFETY: asked of whoever made `self`.
        let decision = unsafe { S::step(&mut self.registers, state) };
        if self.registers.scale > FULL {
            self.registers.refill(segment);
        }
        decision
    }

    #[inline(always)]
    fn room(&self) -> u64 {
        // A may go down to its top bit alone, and V up to -1
        let Registers { interval, code, scale } = self.registers;
        (interval - (1 << (63 - scale))).min(!code) >> (FULL - scale)
    }

    #[inline(always)]
    fn shrink(&mut self, units: u64) {
        let units = units << (FULL - self.registers.scale);
        self.registers.interval -= units;
        self.registers.code = self.registers.code.wrapping_add(units);
    }
}

/// Plain Rust, any processor.
pub struct Portable;

impl Step for Portable {
    /// Without a branch on anything that the decision is: half of them would be guessed wrong.
    #[inline(always)]
    unsafe fn step(registers: &mut Registers, state: &mut u64) -> u64 {
        let byte = (*state & 0xFF) as usize;
        let Registers {
            interval,
            code: before,
            scale,
        } = *registers;
        let qe = *state >> scale;
        let rest = interval - qe;
        let code = before.wrapping_add(qe);
        // the code is in the rest; that is the likely symbol, unless the rest is the smaller part
        let in_rest = (code as i64) < 0;
        let likely = ((code ^ rest.wrapping_sub(qe)) as i64) < 0;
        registers.interval = select_unpredictable(in_rest, rest, qe);
        registers.code = select_unpredictable(in_rest, code, before);
        let next = select_unpredictable(likely, TABLES.next_states[0][byte], TABLES.next_states[1][byte]);
        // SAFETY: neither part is ever empty: Qe is 1 at least, and 5601 at most of an interval of 8000 or more.
        registers.scale = u64::from(unsafe { NonZeroU64::new_unchecked(registers.interval) }.leading_zeros());
        *state = select_unpredictable(registers.scale == scale, *state, next);
        next
    }
}
