//! x86-64. Registers of 16 bytes ([`X16`]) with SSE4.1, or with the instructions of AVX, which do the same operations; and registers of 32
//! bytes with AVX2 ([`X32`]).

use super::pair::Pair;
use super::{ForWords, Kind, Register};
use crate::lanes::way::ByBytes;
use crate::processor::Processor;
use std::arch::x86_64::*;
use std::ops::{BitAnd, BitOr, BitXor};

/// With SSE4.1, SSSE3 and POPCNT: from 2008 on.
pub struct Sse41;

/// With AVX, and without all that [`Avx2`] asks for: Intel's of 2011 to 2013, AMD's of 2011 to 2015. The registers are the same, and their
/// instructions write elsewhere than where they read, which saves the copies: 18.6 cycles a decision against 21.0 on an i3-3240, and 31.7
/// against 35.9 with two threads on each of its cores (2026-12-24).
pub struct Avx;

/// With AVX2, BMI1, BMI2, LZCNT and POPCNT: Intel since 2013, AMD since 2015. With `PEXT`, PEXT and PDEP are operations like the others.
pub struct Avx2<const PEXT: bool>;

macro_rules! compiled_for {
    ($features:literal) => {
        #[inline(always)]
        unsafe fn with<T>(work: impl FnMut() -> T) -> T {
            #[target_feature(enable = $features)]
            fn compiled<T>(mut work: impl FnMut() -> T) -> T {
                work()
            }
            // SAFETY: asked of the caller.
            unsafe { compiled(work) }
        }
    };
}

impl Kind for Sse41 {
    type Lanes = X16;
    type Stripe = Pair<X16>;
    type Words = X16;
    type Way = ByBytes;
    fn is_here() -> bool {
        Processor::best() >= Processor::Sse41
    }
    compiled_for!("sse4.1,ssse3,popcnt");
}

impl Kind for Avx {
    type Lanes = X16;
    type Stripe = Pair<X16>;
    type Words = X16;
    type Way = ByBytes;
    fn is_here() -> bool {
        Processor::best() >= Processor::Avx
    }
    compiled_for!("avx,popcnt");
}

impl<const PEXT: bool> Kind for Avx2<PEXT> {
    type Lanes = X32;
    type Stripe = X32;
    type Words = X16;
    type Way = ByShifts;
    const PEXT: bool = PEXT;
    #[inline(always)]
    unsafe fn together(bits: u64, places: u64) -> u64 {
        // SAFETY: asked of the caller.
        unsafe { _pext_u64(bits, places) }
    }
    #[inline(always)]
    unsafe fn apart(bits: u64, places: u64) -> u64 {
        // SAFETY: asked of the caller.
        unsafe { _pdep_u64(bits, places) }
    }
    fn is_here() -> bool {
        // (the others have PEXT as well, and take long for it)
        Processor::best() >= if PEXT { Processor::Avx2Pext } else { Processor::Avx2 }
    }
    compiled_for!("avx2,bmi1,bmi2,lzcnt,popcnt");
}

macro_rules! bits {
    ($register:ident: $and:ident $or:ident $xor:ident) => {
        impl BitAnd for $register {
            type Output = Self;
            #[inline(always)]
            fn bitand(self, other: Self) -> Self {
                // SAFETY: a processor that has a register has its instructions (`Register`).
                unsafe { Self($and(self.0, other.0)) }
            }
        }
        impl BitOr for $register {
            type Output = Self;
            #[inline(always)]
            fn bitor(self, other: Self) -> Self {
                // SAFETY: the same.
                unsafe { Self($or(self.0, other.0)) }
            }
        }
        impl BitXor for $register {
            type Output = Self;
            #[inline(always)]
            fn bitxor(self, other: Self) -> Self {
                // SAFETY: the same.
                unsafe { Self($xor(self.0, other.0)) }
            }
        }
    };
}
/// Operations that are an instruction of two registers.
macro_rules! of_two {
    ($($name:ident $instruction:ident)*) => { $(
        #[inline(always)]
        fn $name(self, other: Self) -> Self {
            // SAFETY: a processor that has a register has its instructions (`Register`).
            unsafe { Self($instruction(self.0, other.0)) }
        }
    )* };
}
/// The shifts by a count that is known.
macro_rules! shifts {
    ($($name:ident $instruction:ident)*) => { $(
        #[inline(always)]
        fn $name<const N: i32>(self) -> Self {
            // SAFETY: the same.
            unsafe { Self($instruction::<N>(self.0)) }
        }
    )* };
}
/// Those that make a register out of a number.
macro_rules! of_number {
    ($($name:ident($number:ty as $signed:ty) $instruction:ident)*) => { $(
        #[inline(always)]
        unsafe fn $name(number: $number) -> Self {
            // SAFETY: asked of the caller.
            unsafe { Self($instruction(number as $signed)) }
        }
    )* };
}

mod by_shifts;
#[cfg(test)]
mod tests;
mod x16;
mod x32;

use by_shifts::ByShifts;
use x16::X16;
use x32::X32;
