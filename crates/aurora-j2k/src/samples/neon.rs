//! What reading and writing with NEON share: every ARM processor of 64 bits has it.

use crate::neon::*;

/// The bit of each of 8 in a set of them, for a register whose first eight bytes count.
pub const ONE_EACH: [u8; 16] = [1, 2, 4, 8, 16, 32, 64, 128, 0, 0, 0, 0, 0, 0, 0, 0];

#[inline(always)]
pub fn load(bytes: &[u8; 16]) -> uint8x16_t {
    // SAFETY: the processor has NEON; 16 bytes.
    unsafe { vld1q_u8(bytes.as_ptr()) }
}

#[inline(always)]
pub fn load_words(words: &[u16; 8]) -> uint16x8_t {
    // SAFETY: the same.
    unsafe { cast(vld1q_u8(words.as_ptr().cast())) }
}

/// Eight bytes, in both halves.
#[inline(always)]
pub fn twice(bytes: u64) -> uint8x16_t {
    // SAFETY: the processor has NEON.
    unsafe { cast(vdupq_n_u64(bytes)) }
}

/// The first eight bytes.
#[inline(always)]
pub fn first_eight(bytes: uint8x16_t) -> u64 {
    // SAFETY: the processor has NEON.
    unsafe { vgetq_lane_u64::<0>(cast(bytes)) }
}

/// The sum of each four bytes.
#[inline(always)]
pub fn sums_of_four([a, b, c, d]: [uint8x16_t; 4]) -> uint8x16_t {
    // SAFETY: the processor has NEON.
    unsafe { vpaddq_u8(vpaddq_u8(a, b), vpaddq_u8(c, d)) }
}

/// The sum of each eight bytes, in both halves.
#[inline(always)]
pub fn sums_of_eight(bytes: [uint8x16_t; 4]) -> uint8x16_t {
    let sums = sums_of_four(bytes);
    // SAFETY: the processor has NEON.
    unsafe { vpaddq_u8(sums, sums) }
}
