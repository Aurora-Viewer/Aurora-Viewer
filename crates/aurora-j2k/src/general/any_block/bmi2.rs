//! A decision on an x86-64 processor with BMI2 and LZCNT.

use super::coder::{Registers, Step, TABLES, Tables};
use std::arch::asm;
use std::mem::offset_of;

pub struct Bmi2;

/// The states that follow the more likely symbol, and the less likely one.
pub const MORE: usize = offset_of!(Tables, next_states);
pub const LESS: usize = MORE + size_of::<[u64; 256]>();

/// The decision of `Portable::step`, for the text of an `asm!`: the compiler brings back a branch, or one conditional move too many, in one
/// place or another. `scale` is also in `i` when it ends; `qe`, `less_than` and `sum` are spoilt.
macro_rules! decision {
    () => {
        concat!(
            "movzx {i:e}, {state:l}\n",
            "shrx {qe}, {state}, {scale}\n",
            "mov {next}, [{tables} + {i}*8 + {more}]\n",
            "sub {interval}, {qe}\n",
            "mov {less_than}, {interval}\n",
            "sub {less_than}, {qe}\n", // below zero: the rest is the smaller part
            "mov {sum}, {code}\n",
            "add {sum}, {qe}\n", // below zero: the code is in the rest
            "cmovs {code}, {sum}\n",
            "cmovns {interval}, {qe}\n",
            "xor {sum}, {less_than}\n", // below zero: the likely symbol
            "cmovns {next}, [{tables} + {i}*8 + {less}]\n",
            "lzcnt {i}, {interval}\n",
            "cmp {i:e}, {scale:e}\n", // no shift, no new state
            "cmovne {state}, {next}\n",
            "mov {scale}, {i}\n",
        )
    };
}
pub(super) use decision;

impl Step for Bmi2 {
    #[inline(always)]
    unsafe fn step(registers: &mut Registers, state: &mut u64) -> u64 {
        let next: u64;
        // SAFETY: it reads the two arrays of `next_states` alone, 256 entries each, at the low byte of the state word; the processor has
        // BMI2 and LZCNT, which is asked of the caller.
        unsafe {
            asm!(
                decision!(),
                tables = in(reg) &raw const TABLES,
                state = inout(reg) *state,
                interval = inout(reg) registers.interval,
                code = inout(reg) registers.code,
                scale = inout(reg) registers.scale,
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
