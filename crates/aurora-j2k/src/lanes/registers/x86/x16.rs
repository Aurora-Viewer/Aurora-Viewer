//! Sixteen bytes, with SSE4.1 and SSSE3.

use super::*;
use std::arch::asm;

#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct X16(pub __m128i);

bits!(X16: _mm_and_si128 _mm_or_si128 _mm_xor_si128);

/// What the ways of 16 bytes look up.
#[derive(Clone, Copy)]
pub struct Exponents {
    /// What an exponent has too many, in every byte; the low byte of every half.
    bias: X16,
    low_byte: X16,
    /// The exponent of a float; and there, what the one of an interval and that of the power that raises it make together.
    exponent: X16,
    shared: X16,
}

// SAFETY: 16 bytes of an integer.
unsafe impl Register for X16 {
    const BYTES: usize = 16;

    #[inline(always)]
    unsafe fn read(from: *const u8) -> Self {
        // SAFETY: asked of the caller.
        unsafe { X16(_mm_loadu_si128(from.cast())) }
    }
    #[inline(always)]
    unsafe fn read_sides(first: *const u8, _second: *const u8) -> Self {
        // SAFETY: asked of the caller.
        unsafe { X16::read(first) }
    }
    #[inline(always)]
    unsafe fn sides(bytes: &[u8; 16]) -> Self {
        // SAFETY: asked of the caller; 16 bytes.
        unsafe { X16::read(bytes.as_ptr()) }
    }
    #[inline(always)]
    unsafe fn words([a, b, c, d]: [u32; 4]) -> Self {
        // SAFETY: asked of the caller.
        unsafe { X16(_mm_setr_epi32(a as i32, b as i32, c as i32, d as i32)) }
    }
    #[inline(always)]
    unsafe fn zero() -> Self {
        // SAFETY: asked of the caller.
        unsafe { X16(_mm_setzero_si128()) }
    }
    of_number! {
        all_8(u8 as i8) _mm_set1_epi8
        all_16(u16 as i16) _mm_set1_epi16
        all_32(u32 as i32) _mm_set1_epi32
        all_64(u64 as i64) _mm_set1_epi64x
    }

    #[inline(always)]
    unsafe fn write(self, to: *mut u8) {
        // SAFETY: asked of the caller.
        unsafe { _mm_storeu_si128(to.cast(), self.0) }
    }
    #[inline(always)]
    unsafe fn write_sides(self, first: *mut u8, _second: *mut u8) {
        // SAFETY: asked of the caller.
        unsafe { self.write(first) }
    }
    #[inline(always)]
    fn pairs(self) -> [u64; 2] {
        // SAFETY: a processor that has a register has its instructions (`Register`).
        unsafe { [_mm_cvtsi128_si64(self.0) as u64, _mm_extract_epi64::<1>(self.0) as u64] }
    }
    #[inline(always)]
    unsafe fn words_at(self, from: *const u8) -> [Self; 2] {
        let [low, high] = self.pairs();
        // SAFETY: asked of the caller.
        let word = |places: u64| unsafe { from.add(usize::from(places as u16)).cast::<i32>().read_unaligned() };
        // SAFETY: a processor that has a register has its instructions.
        let four = |places: u64| unsafe {
            let first = _mm_insert_epi32::<1>(_mm_cvtsi32_si128(word(places)), word(places >> 16));
            let second = _mm_insert_epi32::<1>(_mm_cvtsi32_si128(word(places >> 32)), word(places >> 48));
            X16(_mm_unpacklo_epi64(first, second))
        };
        [four(low), four(high)]
    }
    #[inline(always)]
    fn hidden(mut self) -> Self {
        // SAFETY: no instruction.
        unsafe { asm!("/* {0} */", inout(xmm_reg) self.0, options(pure, nomem, nostack, preserves_flags)) }
        self
    }

    #[inline(always)]
    fn without(self, others: Self) -> Self {
        // SAFETY: a processor that has a register has its instructions. That holds for all that follow.
        unsafe { X16(_mm_andnot_si128(others.0, self.0)) }
    }
    #[inline(always)]
    fn is_zero(self) -> bool {
        // SAFETY: the same.
        unsafe { _mm_testz_si128(self.0, self.0) != 0 }
    }
    #[inline(always)]
    fn meets(self, other: Self) -> bool {
        // SAFETY: the same.
        unsafe { _mm_testz_si128(self.0, other.0) == 0 }
    }
    #[inline(always)]
    fn tops_8(self) -> u32 {
        // SAFETY: the same.
        unsafe { _mm_movemask_epi8(self.0) as u32 }
    }
    #[inline(always)]
    fn tops_of_lanes(self) -> u32 {
        self.tops_8()
    }
    #[inline(always)]
    fn zeros_32(self) -> u32 {
        // SAFETY: the same.
        unsafe { _mm_movemask_ps(_mm_castsi128_ps(_mm_cmpeq_epi32(self.0, _mm_setzero_si128()))) as u32 }
    }
    shifts! {
        up_32 _mm_slli_epi32
        up_64 _mm_slli_epi64
        down_16 _mm_srli_epi16
        down_32 _mm_srli_epi32
        down_64 _mm_srli_epi64
        down_signed_16 _mm_srai_epi16
    }
    #[inline(always)]
    fn up_64_by(self, count: u32) -> Self {
        // SAFETY: the same.
        unsafe { X16(_mm_sll_epi64(self.0, _mm_cvtsi32_si128(count as i32))) }
    }
    #[inline(always)]
    fn down_64_by(self, count: u32) -> Self {
        // SAFETY: the same.
        unsafe { X16(_mm_srl_epi64(self.0, _mm_cvtsi32_si128(count as i32))) }
    }

    of_two! {
        add_8 _mm_add_epi8
        add_16 _mm_add_epi16
        add_32 _mm_add_epi32
        sub_8 _mm_sub_epi8
        sub_16 _mm_sub_epi16
        sub_32 _mm_sub_epi32
        add_capped_8 _mm_adds_epu8
        add_signed_capped_8 _mm_adds_epi8
        mean_8 _mm_avg_epu8
        mul_16 _mm_mullo_epi16
        mul_top_16 _mm_mulhi_epu16
        mul_fraction_16 _mm_mulhrs_epi16
        mul_32 _mm_mullo_epi32
        max_8 _mm_max_epu8
        max_16 _mm_max_epu16
        min_16 _mm_min_epu16
        min_32 _mm_min_epu32
        is_8 _mm_cmpeq_epi8
        is_16 _mm_cmpeq_epi16
        is_32 _mm_cmpeq_epi32
        is_above_8 _mm_cmpgt_epi8
        where_some_8 _mm_sign_epi8
        look_up _mm_shuffle_epi8
        zip_low_8 _mm_unpacklo_epi8
        zip_high_8 _mm_unpackhi_epi8
        zip_low_16 _mm_unpacklo_epi16
        zip_high_16 _mm_unpackhi_epi16
        zip_low_32 _mm_unpacklo_epi32
        zip_high_32 _mm_unpackhi_epi32
        zip_low_64 _mm_unpacklo_epi64
        zip_high_64 _mm_unpackhi_epi64
        first_pairs _mm_unpacklo_epi64
        pack_32 _mm_packs_epi32
        pack_16 _mm_packs_epi16
    }
    #[inline(always)]
    fn after_word(self, before: Self) -> Self {
        // SAFETY: the same.
        unsafe { X16(_mm_alignr_epi8::<12>(self.0, before.0)) }
    }
    #[inline(always)]
    fn before_word(self, after: Self) -> Self {
        // SAFETY: the same.
        unsafe { X16(_mm_alignr_epi8::<4>(after.0, self.0)) }
    }

    type Own = Exponents;
    #[inline(always)]
    unsafe fn own() -> Exponents {
        // SAFETY: asked of the caller.
        unsafe {
            Exponents {
                bias: X16::all_8(127),
                low_byte: X16::all_16(0xFF),
                exponent: X16::all_32(0xFF << 23),
                // (30 + 127, that of a float whose highest bit is 30, and 127 for the bias of the power)
                shared: X16::all_32((157 + 127) << 23),
            }
        }
    }
    /// By multiplications: the power of two that raises a sum, as a float, has the exponent that the one of the sum lacks.
    #[inline(always)]
    fn raise(self, other: Self, own: &Exponents) -> [Self; 3] {
        // SAFETY: the same.
        unsafe {
            let sum = X16(_mm_castps_si128(_mm_cvtepi32_ps(self.add_32(other).0)));
            let lacking = own.shared.sub_32(sum & own.exponent);
            let power = X16(_mm_cvttps_epi32(_mm_castsi128_ps(lacking.0)));
            [self.mul_32(power), other.mul_32(power), lacking.down_32::<23>()]
        }
    }
    #[inline(always)]
    fn raised_by([a, b, c, d]: [Self; 4], own: &Exponents) -> Self {
        // (up to 142, with the bias)
        a.pack_32(b).pack_unsigned_16(c.pack_32(d)).sub_8(own.bias)
    }
    /// The second word goes down to the first one, and up from there by a multiplication.
    #[inline(always)]
    fn closed_up(self, first: [u32; 2]) -> [u64; 2] {
        /// Half of the power of two, which has to fit into a word.
        static HALF: [u64; 64] = {
            let (mut all, mut n) = ([0; 64], 1);
            while n < 33 {
                all[n] = 1 << (n - 1);
                n += 1;
            }
            all
        };
        let [a, b] = first.map(|n| HALF[n as usize % 64] as i64);
        // SAFETY: the same.
        unsafe {
            let second = _mm_mul_epu32(_mm_srli_epi64::<32>(self.0), _mm_set_epi64x(b, a));
            let first = _mm_blend_epi16::<0b1100_1100>(self.0, _mm_setzero_si128());
            X16(_mm_or_si128(first, _mm_add_epi64(second, second))).pairs()
        }
    }
}

impl ForWords for X16 {
    shifts! { down_signed_32 _mm_srai_epi32 }
    of_two! {
        weigh _mm_maddubs_epi16
        pack_unsigned_32 _mm_packus_epi32
        pack_unsigned_16 _mm_packus_epi16
    }
    #[inline(always)]
    fn first_then_second(self, other: Self) -> Self {
        // SAFETY: the same.
        unsafe { X16(_mm_blend_epi16::<0xF0>(self.0, other.0)) }
    }
    /// The place of a bit is the exponent of its float, less 127.
    #[inline(always)]
    fn places(words: [Self; 4], own: &Exponents) -> Self {
        // (The last bit makes a negative number: its sign, above the exponent, is taken off. Without a bit the exponent is zero: 129.)
        // SAFETY: the same.
        let exponent = |i: usize| unsafe { X16(_mm_castps_si128(_mm_cvtepi32_ps(words[i].0))).down_32::<23>() };
        let two = |i: usize| exponent(i).pack_32(exponent(i + 1)) & own.low_byte;
        two(0).pack_unsigned_16(two(2)).sub_8(own.bias)
    }
}
