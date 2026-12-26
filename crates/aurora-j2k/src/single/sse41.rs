//! For the x86-64 processors of 2008 to 2012: SSE4.1, SSSE3 and POPCNT.
//!
//! Its significance and clean-up passes are those of `Portable`, compiled for any processor. With the `step` of this file, which wants ten
//! registers at once, what these two hold besides goes through memory. Measured in December 2026 on an i3-3240, 22 textures at full size:
//! 33.6 cycles a decision against 37.1 for significance, 28.1 against 31.4 for the clean-up; but 25.0 against 26.4 for refinement.

use super::coder::Registers;
use super::laid_out;
use super::open_block::{Desk, OpenBlock};
use super::passes::{self, Floating, Operations, REFINEMENT};
use std::arch::asm;
use std::mem::offset_of;

pub struct Sse41;

/// The states that follow the more likely symbol, and the less likely one.
const MORE: usize = offset_of!(Desk, next_states);
const LESS: usize = MORE + size_of::<[u64; 256]>();

impl Operations for Sse41 {
    /// That of `Portable`, written out: these processors have no LZCNT, and shift by CL alone. The compiler makes 40 operations of it, a
    /// shift by a variable taking three of them and a conditional move two; here are 26, S staying where a shift wants it.
    #[inline(always)]
    unsafe fn step(registers: &mut Registers, desk: &Desk, state: &mut u64) -> u64 {
        let next: u64;
        // SAFETY: it reads the two tables of the desk alone, 256 entries each, at the low byte of the state word.
        unsafe {
            asm!(
                "movzx {i:e}, {state:l}",
                "mov {qe}, {state}",
                "shr {qe}, cl",
                "mov {next}, [{desk} + {i}*8 + {more}]",
                "sub {interval}, {qe}",
                "mov {less_than}, {interval}",
                "sub {less_than}, {qe}",        // below zero: the rest is the smaller part
                "mov {sum}, {code}",
                "add {sum}, {qe}",              // below zero: the code is in the rest
                "cmovs {code}, {sum}",
                "cmovns {interval}, {qe}",
                "xor {sum}, {less_than}",       // below zero: the likely symbol
                "cmovns {next}, [{desk} + {i}*8 + {less}]",
                "bsr {i}, {interval}",
                "xor {i:e}, 63",
                "cmp {i:e}, ecx",               // no shift, no new state
                "cmovne {state}, {next}",
                "mov ecx, {i:e}",
                desk = in(reg) desk,
                state = inout(reg) *state,
                interval = inout(reg) registers.interval,
                code = inout(reg) registers.code,
                inout("rcx") registers.scale,
                next = out(reg) next,
                i = out(reg) _,
                qe = out(reg) _,
                less_than = out(reg) _,
                sum = out(reg) _,
                more = const MORE,
                less = const LESS,
                options(nostack, readonly, pure),
            )
        }
        next
    }
}

/// The refinement pass of a block that refines by itself, whatever its band.
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
pub fn pass(desk: &mut Desk, block: &mut OpenBlock, plane: usize) {
    // SAFETY: `Sse41` wants the instructions that this function is compiled with.
    unsafe { passes::pass::<Sse41, 0, REFINEMENT>(desk, block, plane) }
}

/// The three steps of a refinement (see `laid_out`).
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
pub fn lay_out(_desk: &mut Desk, block: &mut OpenBlock) {
    laid_out::lay_out(block);
}
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
pub fn decode(desk: &mut Desk, block: &mut OpenBlock) {
    // SAFETY: the same; the desk has the decoder of the block.
    let mut coder = unsafe { Floating::<Sse41>::take(desk) };
    laid_out::decode(&mut coder, desk, block);
    coder.leave(desk);
}
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
pub fn put_back(block: &mut OpenBlock, plane: usize) {
    laid_out::put_back(block, plane);
}
