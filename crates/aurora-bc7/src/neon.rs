//! The instructions of NEON, by their real names: every ARM processor of 64 bits has them.
//!
//! A test has them on any processor. Where they are not there, they are plain Rust ([`simulated`]), and the code for ARM runs in every
//! suite as that of one more kind of processor.
//!
//! This file is a module of `aurora-j2k` as well.

#[cfg(test)]
#[path = "neon/simulated.rs"]
mod simulated;

#[cfg(not(target_arch = "aarch64"))]
pub(crate) use simulated::*;
#[cfg(target_arch = "aarch64")]
pub(crate) use std::arch::aarch64::*;

// The lowest byte of a number comes first in memory: what is read as bytes is then used as numbers of any size.
const _: () = assert!(cfg!(target_endian = "little"));

/// A register of 16 bytes.
///
/// # Safety
/// It is 16 bytes, and any bytes are one.
pub unsafe trait Bits: Copy {}

macro_rules! bits {
    ($($register:ident)*) => { $(
        // SAFETY: 16 bytes, of numbers.
        unsafe impl Bits for $register {}
    )* };
}
bits! {
    uint8x16_t uint16x8_t uint32x4_t uint64x2_t
    int8x16_t int16x8_t int32x4_t int64x2_t
    float32x4_t
}

/// The same register, seen as the numbers that an instruction asks for or gives.
#[inline(always)]
pub fn cast<A: Bits, B: Bits>(register: A) -> B {
    const { assert!(size_of::<A>() == size_of::<B>()) }
    // SAFETY: 16 bytes in both, and any of them will do.
    unsafe { std::mem::transmute_copy(&register) }
}
