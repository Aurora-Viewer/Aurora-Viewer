//! ARM processors of 64 bits: registers of 16 bytes ([`N16`]), with NEON, that all of them have.

mod by_tables;

use super::pair::Pair;
use super::{Kind, Register};
use crate::neon::*;
use crate::processor::Processor;
use by_tables::ByTables;
use std::ops::{BitAnd, BitOr, BitXor};

/// With NEON.
pub struct Neon;

impl Kind for Neon {
    type Lanes = N16;
    type Stripe = Pair<N16>;
    type Words = N16;
    type Way = ByTables;
    const COUNTS: bool = true;
    #[inline(always)]
    unsafe fn ones(word: u64) -> u64 {
        // SAFETY: asked of the caller; eight bytes in both.
        let each: u64 = unsafe { std::mem::transmute(vcnt_u8(vcreate_u8(word))) };
        each.wrapping_mul(EACH_BYTE)
    }
    #[inline(always)]
    unsafe fn nth(word: u64, ones: u64, n: u32) -> u64 {
        const TOPS: u64 = EACH_BYTE << 7;
        // (64 of them at most in a byte, and 64 at most before)
        let past = ((ones | TOPS) - (u64::from(n) + 1) * EACH_BYTE) & TOPS;
        if past == 0 {
            return 0;
        }
        // the first byte that has more than `n` up to its end
        let at = past.trailing_zeros() & 56;
        let before = (ones << 8 >> at) as u8;
        let byte = (word >> at) as u8;
        // SAFETY: a byte, and what is left of `n` is below the ones that it has.
        let bit = unsafe { *NTH.get_unchecked(usize::from(byte)).get_unchecked((n - u32::from(before)) as usize) };
        1 << (at + u32::from(bit))
    }
    fn is_here() -> bool {
        Processor::best() >= Processor::Neon
    }
    /// (All the code for these processors is compiled with it.)
    #[inline(always)]
    unsafe fn with<T>(mut work: impl FnMut() -> T) -> T {
        work()
    }
}

/// 1 in every byte.
const EACH_BYTE: u64 = u64::MAX / 255;
/// The place in a byte of the one that has so many others below it.
static NTH: [[u8; 8]; 256] = {
    let (mut all, mut byte) = ([[0; 8]; 256], 0);
    while byte < 256 {
        let (mut n, mut bit) = (0, 0);
        while bit < 8 {
            if byte >> bit & 1 == 1 {
                all[byte][n] = bit;
                n += 1;
            }
            bit += 1;
        }
        byte += 1;
    }
    all
};

#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct N16(uint8x16_t);

macro_rules! bits {
    ($($trait:ident $name:ident $instruction:ident)*) => { $(
        impl $trait for N16 {
            type Output = Self;
            #[inline(always)]
            fn $name(self, other: Self) -> Self {
                // SAFETY: a processor that has a register has its instructions (`Register`).
                unsafe { N16($instruction(self.0, other.0)) }
            }
        }
    )* };
}
bits! { BitAnd bitand vandq_u8 BitOr bitor vorrq_u8 BitXor bitxor veorq_u8 }

/// Operations of two registers that are an instruction, or one of the functions below.
macro_rules! of_two {
    ($($name:ident $instruction:ident)*) => { $(
        #[inline(always)]
        fn $name(self, other: Self) -> Self {
            // SAFETY: a processor that has a register has its instructions (`Register`).
            unsafe { N16(cast($instruction(cast(self.0), cast(other.0)))) }
        }
    )* };
}
/// The shifts by a count that is known.
macro_rules! shifts {
    ($($name:ident $instruction:ident)*) => { $(
        #[inline(always)]
        fn $name<const N: i32>(self) -> Self {
            // SAFETY: the same.
            unsafe { N16(cast($instruction::<N>(cast(self.0)))) }
        }
    )* };
}
/// Those that make a register out of a number.
macro_rules! of_number {
    ($($name:ident $number:ty = $instruction:ident)*) => { $(
        #[inline(always)]
        unsafe fn $name(number: $number) -> Self {
            // SAFETY: asked of the caller.
            unsafe { N16(cast($instruction(number))) }
        }
    )* };
}

// SAFETY: 16 bytes.
unsafe impl Register for N16 {
    const BYTES: usize = 16;
    const MADE: bool = true;

    #[inline(always)]
    unsafe fn read(from: *const u8) -> Self {
        // SAFETY: asked of the caller.
        unsafe { N16(vld1q_u8(from)) }
    }
    #[inline(always)]
    unsafe fn read_sides(first: *const u8, _second: *const u8) -> Self {
        // SAFETY: asked of the caller.
        unsafe { N16::read(first) }
    }
    #[inline(always)]
    unsafe fn sides(bytes: &[u8; 16]) -> Self {
        // SAFETY: asked of the caller; 16 bytes.
        unsafe { N16::read(bytes.as_ptr()) }
    }
    #[inline(always)]
    unsafe fn words(words: [u32; 4]) -> Self {
        // SAFETY: asked of the caller; 16 bytes.
        unsafe { N16::read(words.as_ptr().cast()) }
    }
    #[inline(always)]
    unsafe fn zero() -> Self {
        // SAFETY: asked of the caller.
        unsafe { N16::all_8(0) }
    }
    of_number! { all_8 u8 = vdupq_n_u8 all_16 u16 = vdupq_n_u16 all_32 u32 = vdupq_n_u32 all_64 u64 = vdupq_n_u64 }

    #[inline(always)]
    unsafe fn write(self, to: *mut u8) {
        // SAFETY: asked of the caller.
        unsafe { vst1q_u8(to, self.0) }
    }
    #[inline(always)]
    unsafe fn write_sides(self, first: *mut u8, _second: *mut u8) {
        // SAFETY: asked of the caller.
        unsafe { self.write(first) }
    }
    #[inline(always)]
    fn pairs(self) -> [u64; 2] {
        // SAFETY: a processor that has a register has its instructions (`Register`). That holds for all that follow.
        unsafe { [vgetq_lane_u64::<0>(cast(self.0)), vgetq_lane_u64::<1>(cast(self.0))] }
    }
    #[inline(always)]
    unsafe fn words_at(self, from: *const u8) -> [Self; 2] {
        // SAFETY: asked of the caller.
        let word = |places: u64| unsafe { from.add(usize::from(places as u16)).cast::<u32>().read_unaligned() };
        // SAFETY: the same.
        self.pairs()
            .map(|places| unsafe { N16::words([word(places), word(places >> 16), word(places >> 32), word(places >> 48)]) })
    }
    #[inline(always)]
    fn hidden(self) -> Self {
        self
    }

    #[inline(always)]
    fn is_zero(self) -> bool {
        // SAFETY: the same.
        unsafe { vmaxvq_u32(cast(self.0)) == 0 }
    }
    #[inline(always)]
    fn meets(self, other: Self) -> bool {
        !(self & other).is_zero()
    }
    #[inline(always)]
    fn tops_8(self) -> u32 {
        const WEIGHTS: [u8; 16] = [1, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128];
        // SAFETY: the same; 16 bytes.
        unsafe {
            let bits = vandq_u8(cast(vshrq_n_s8::<7>(cast(self.0))), vld1q_u8(WEIGHTS.as_ptr()));
            // (the first eight bytes beside the last eight, and the sum of each)
            let both = vzip1q_u8(bits, vextq_u8::<8>(bits, bits));
            vaddvq_u16(cast(both)).into()
        }
    }
    #[inline(always)]
    fn tops_of_lanes(self) -> u32 {
        self.tops_8()
    }
    #[inline(always)]
    fn zeros_32(self) -> u32 {
        const WEIGHTS: [u32; 4] = [1, 2, 4, 8];
        // SAFETY: the same; 16 bytes.
        unsafe {
            let zeros = vceqzq_u32(cast(self.0));
            vaddvq_u32(vandq_u32(zeros, cast(vld1q_u8(WEIGHTS.as_ptr().cast()))))
        }
    }
    shifts! {
        up_32 vshlq_n_u32
        up_64 vshlq_n_u64
        down_16 vshrq_n_u16
        down_32 vshrq_n_u32
        down_64 vshrq_n_u64
        down_signed_16 vshrq_n_s16
        down_signed_32 vshrq_n_s32
    }
    #[inline(always)]
    fn up_64_by(self, count: u32) -> Self {
        // SAFETY: the same.
        unsafe { N16(cast(vshlq_u64(cast(self.0), vdupq_n_s64(count.into())))) }
    }
    #[inline(always)]
    fn down_64_by(self, count: u32) -> Self {
        // (up by less than nothing)
        // SAFETY: the same.
        unsafe { N16(cast(vshlq_u64(cast(self.0), vdupq_n_s64(-i64::from(count))))) }
    }

    of_two! {
        without vbicq_u8
        add_8 vaddq_u8
        add_16 vaddq_u16
        add_32 vaddq_u32
        sub_8 vsubq_u8
        sub_16 vsubq_u16
        sub_32 vsubq_u32
        add_capped_8 vqaddq_u8
        add_signed_capped_8 vqaddq_s8
        mean_8 vrhaddq_u8
        mul_16 vmulq_u16
        mul_top_16 mul_top_16
        mul_fraction_16 vqrdmulhq_s16
        mul_32 vmulq_u32
        max_8 vmaxq_u8
        max_16 vmaxq_u16
        min_16 vminq_u16
        min_32 vminq_u32
        is_8 vceqq_u8
        is_16 vceqq_u16
        is_32 vceqq_u32
        is_above_8 vcgtq_s8
        has_8 vtstq_u8
        where_some_8 where_some
        weigh weigh
        look_up look_up
        pick vqtbl1q_u8
        zip_low_8 vzip1q_u8
        zip_high_8 vzip2q_u8
        zip_low_16 vzip1q_u16
        zip_high_16 vzip2q_u16
        zip_low_32 vzip1q_u32
        zip_high_32 vzip2q_u32
        zip_low_64 vzip1q_u64
        zip_high_64 vzip2q_u64
        first_then_second first_then_second
        first_pairs vzip1q_u64
        pack_32 pack_32
        pack_16 pack_16
        pack_unsigned_32 pack_unsigned_32
        pack_unsigned_16 pack_unsigned_16
    }
    #[inline(always)]
    fn or_where(self, mask: Self, other: Self) -> Self {
        // SAFETY: the same.
        unsafe { N16(vbslq_u8(mask.0, other.0, self.0)) }
    }
    #[inline(always)]
    fn tops_of_words([a, b, c, d]: [Self; 4]) -> Self {
        // SAFETY: the same.
        unsafe {
            N16(vuzp2q_u8(
                cast(vuzp2q_u16(cast(a.0), cast(b.0))),
                cast(vuzp2q_u16(cast(c.0), cast(d.0))),
            ))
        }
    }
    #[inline(always)]
    fn after_word(self, before: Self) -> Self {
        // SAFETY: the same.
        unsafe { N16(vextq_u8::<12>(before.0, self.0)) }
    }
    #[inline(always)]
    fn before_word(self, after: Self) -> Self {
        // SAFETY: the same.
        unsafe { N16(vextq_u8::<4>(self.0, after.0)) }
    }

    type Own = ();
    #[inline(always)]
    unsafe fn own() {}
    #[inline(always)]
    fn places(words: [Self; 4], _own: &()) -> Self {
        // SAFETY: the same.
        unsafe {
            // (without a bit there are 32 of them: 255)
            N16(vsubq_u8(vdupq_n_u8(31), zeros_above(words)))
        }
    }
    #[inline(always)]
    fn raise(self, other: Self, _own: &()) -> [Self; 3] {
        // SAFETY: the same.
        unsafe {
            let (a, b) = (cast(self.0), cast(other.0));
            // (how many of the bits below the top one are zeros, as it is)
            let count = vclsq_s32(cast(vaddq_u32(a, b)));
            [cast(vshlq_u32(a, count)), cast(vshlq_u32(b, count)), cast(count)].map(N16)
        }
    }
    #[inline(always)]
    fn raised_by(raised: [Self; 4], _own: &()) -> Self {
        // SAFETY: the same.
        unsafe { N16(low_bytes(raised.map(|count| cast(count.0)))) }
    }
    #[inline(always)]
    fn closed_up(self, first: [u32; 2]) -> [u64; 2] {
        let [a, b] = self.pairs();
        let close = |pair: u64, first: u32| pair & 0xFFFF_FFFF | (pair >> 32) << first;
        [close(a, first[0]), close(b, first[1])]
    }
}

/// The instruction answers zero to any place past the last one.
///
/// # Safety
/// The processor has the instructions. That holds for all that follow.
#[inline(always)]
unsafe fn look_up(bytes: uint8x16_t, places: uint8x16_t) -> uint8x16_t {
    // SAFETY: asked of the caller.
    unsafe { vqtbl1q_u8(bytes, vandq_u8(places, vdupq_n_u8(0x8F))) }
}
#[inline(always)]
unsafe fn where_some(bytes: uint8x16_t, other: uint8x16_t) -> uint8x16_t {
    // SAFETY: asked of the caller.
    unsafe { vandq_u8(bytes, vtstq_u8(other, other)) }
}
/// The low byte, then both of them once more.
#[inline(always)]
unsafe fn weigh(halves: uint16x8_t, _weights: uint16x8_t) -> uint16x8_t {
    // SAFETY: asked of the caller.
    unsafe { vpadalq_u8(vandq_u16(halves, vdupq_n_u16(0xFF)), cast(halves)) }
}
#[inline(always)]
unsafe fn mul_top_16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t {
    // SAFETY: asked of the caller.
    unsafe {
        let (low, high) = (vmull_u16(vget_low_u16(a), vget_low_u16(b)), vmull_high_u16(a, b));
        vuzp2q_u16(cast(low), cast(high))
    }
}
#[inline(always)]
unsafe fn first_then_second(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t {
    // SAFETY: asked of the caller.
    unsafe { vcombine_u8(vget_low_u8(a), vget_high_u8(b)) }
}
#[inline(always)]
unsafe fn pack_32(a: int32x4_t, b: int32x4_t) -> int16x8_t {
    // SAFETY: asked of the caller.
    unsafe { vqmovn_high_s32(vqmovn_s32(a), b) }
}
#[inline(always)]
unsafe fn pack_16(a: int16x8_t, b: int16x8_t) -> int8x16_t {
    // SAFETY: asked of the caller.
    unsafe { vqmovn_high_s16(vqmovn_s16(a), b) }
}
#[inline(always)]
unsafe fn pack_unsigned_32(a: int32x4_t, b: int32x4_t) -> uint16x8_t {
    // SAFETY: asked of the caller.
    unsafe { vqmovun_high_s32(vqmovun_s32(a), b) }
}
#[inline(always)]
unsafe fn pack_unsigned_16(a: int16x8_t, b: int16x8_t) -> uint8x16_t {
    // SAFETY: asked of the caller.
    unsafe { vqmovun_high_s16(vqmovun_s16(a), b) }
}
/// How many zeros each word has above its highest one, a byte each.
#[inline(always)]
unsafe fn zeros_above(words: [N16; 4]) -> uint8x16_t {
    // SAFETY: asked of the caller.
    unsafe { low_bytes(words.map(|word| vclzq_u32(cast(word.0)))) }
}
/// The lowest byte of each word.
#[inline(always)]
unsafe fn low_bytes([a, b, c, d]: [uint32x4_t; 4]) -> uint8x16_t {
    // SAFETY: asked of the caller.
    unsafe { vuzp1q_u8(cast(vuzp1q_u16(cast(a), cast(b))), cast(vuzp1q_u16(cast(c), cast(d)))) }
}
