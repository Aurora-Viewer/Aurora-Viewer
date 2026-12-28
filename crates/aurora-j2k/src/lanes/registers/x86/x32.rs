//! Thirty-two bytes, with AVX2: two sides of sixteen.

use super::*;
use std::arch::asm;

#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct X32(pub __m256i);

bits!(X32: _mm256_and_si256 _mm256_or_si256 _mm256_xor_si256);

// SAFETY: 32 bytes of an integer.
unsafe impl Register for X32 {
    const BYTES: usize = 32;

    #[inline(always)]
    unsafe fn read(from: *const u8) -> Self {
        // SAFETY: asked of the caller.
        unsafe { X32(_mm256_loadu_si256(from.cast())) }
    }
    #[inline(always)]
    unsafe fn read_sides(first: *const u8, second: *const u8) -> Self {
        // SAFETY: asked of the caller.
        unsafe { X32(_mm256_loadu2_m128i(second.cast(), first.cast())) }
    }
    #[inline(always)]
    unsafe fn sides(bytes: &[u8; 16]) -> Self {
        // SAFETY: asked of the caller; 16 bytes.
        unsafe { X32(_mm256_broadcastsi128_si256(_mm_loadu_si128(bytes.as_ptr().cast()))) }
    }
    #[inline(always)]
    unsafe fn words(words: [u32; 4]) -> Self {
        // SAFETY: asked of the caller.
        unsafe { X32(_mm256_broadcastsi128_si256(X16::words(words).0)) }
    }
    #[inline(always)]
    unsafe fn zero() -> Self {
        // SAFETY: asked of the caller.
        unsafe { X32(_mm256_setzero_si256()) }
    }
    of_number! {
        all_8(u8 as i8) _mm256_set1_epi8
        all_16(u16 as i16) _mm256_set1_epi16
        all_32(u32 as i32) _mm256_set1_epi32
        all_64(u64 as i64) _mm256_set1_epi64x
    }

    #[inline(always)]
    unsafe fn write(self, to: *mut u8) {
        // SAFETY: asked of the caller.
        unsafe { _mm256_storeu_si256(to.cast(), self.0) }
    }
    #[inline(always)]
    unsafe fn write_sides(self, first: *mut u8, second: *mut u8) {
        // SAFETY: asked of the caller.
        unsafe {
            _mm_storeu_si128(first.cast(), _mm256_castsi256_si128(self.0));
            _mm_storeu_si128(second.cast(), _mm256_extracti128_si256::<1>(self.0));
        }
    }
    #[inline(always)]
    fn pairs(self) -> [u64; 2] {
        // SAFETY: a processor that has a register has its instructions (`Register`).
        unsafe { X16(_mm256_castsi256_si128(self.0)).pairs() }
    }
    #[inline(always)]
    unsafe fn words_at(self, from: *const u8) -> [Self; 2] {
        // SAFETY: asked of the caller.
        unsafe {
            let zero = _mm256_setzero_si256();
            [
                X32(_mm256_i32gather_epi32::<1>(from.cast(), _mm256_unpacklo_epi16(self.0, zero))),
                X32(_mm256_i32gather_epi32::<1>(from.cast(), _mm256_unpackhi_epi16(self.0, zero))),
            ]
        }
    }
    #[inline(always)]
    fn hidden(self) -> Self {
        #[inline]
        #[target_feature(enable = "avx")]
        fn hide(mut register: __m256i) -> __m256i {
            // SAFETY: no instruction.
            unsafe { asm!("/* {0} */", inout(ymm_reg) register, options(pure, nomem, nostack, preserves_flags)) }
            register
        }
        // SAFETY: a processor that has a register has its instructions.
        unsafe { X32(hide(self.0)) }
    }

    #[inline(always)]
    fn without(self, others: Self) -> Self {
        // SAFETY: a processor that has a register has its instructions. That holds for all that follow.
        unsafe { X32(_mm256_andnot_si256(others.0, self.0)) }
    }
    #[inline(always)]
    fn is_zero(self) -> bool {
        // SAFETY: the same.
        unsafe { _mm256_testz_si256(self.0, self.0) != 0 }
    }
    #[inline(always)]
    fn meets(self, other: Self) -> bool {
        // SAFETY: the same.
        unsafe { _mm256_testz_si256(self.0, other.0) == 0 }
    }
    #[inline(always)]
    fn tops_8(self) -> u32 {
        // SAFETY: the same.
        unsafe { _mm256_movemask_epi8(self.0) as u32 }
    }
    #[inline(always)]
    fn tops_of_lanes(self) -> u32 {
        // (a group has four bytes on each side)
        // SAFETY: the same.
        unsafe { X32(_mm256_permutevar8x32_epi32(self.0, _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7))).tops_8() }
    }
    #[inline(always)]
    fn zeros_32(self) -> u32 {
        // SAFETY: the same.
        unsafe { _mm256_movemask_ps(_mm256_castsi256_ps(_mm256_cmpeq_epi32(self.0, _mm256_setzero_si256()))) as u32 }
    }
    shifts! {
        up_32 _mm256_slli_epi32
        up_64 _mm256_slli_epi64
        down_16 _mm256_srli_epi16
        down_32 _mm256_srli_epi32
        down_64 _mm256_srli_epi64
        down_signed_16 _mm256_srai_epi16
    }
    #[inline(always)]
    fn up_64_by(self, count: u32) -> Self {
        // SAFETY: the same.
        unsafe { X32(_mm256_sll_epi64(self.0, _mm_cvtsi32_si128(count as i32))) }
    }
    #[inline(always)]
    fn down_64_by(self, count: u32) -> Self {
        // SAFETY: the same.
        unsafe { X32(_mm256_srl_epi64(self.0, _mm_cvtsi32_si128(count as i32))) }
    }

    of_two! {
        add_8 _mm256_add_epi8
        add_16 _mm256_add_epi16
        add_32 _mm256_add_epi32
        sub_8 _mm256_sub_epi8
        sub_16 _mm256_sub_epi16
        sub_32 _mm256_sub_epi32
        add_capped_8 _mm256_adds_epu8
        add_signed_capped_8 _mm256_adds_epi8
        mean_8 _mm256_avg_epu8
        mul_16 _mm256_mullo_epi16
        mul_top_16 _mm256_mulhi_epu16
        mul_fraction_16 _mm256_mulhrs_epi16
        mul_32 _mm256_mullo_epi32
        max_8 _mm256_max_epu8
        max_16 _mm256_max_epu16
        min_16 _mm256_min_epu16
        min_32 _mm256_min_epu32
        is_8 _mm256_cmpeq_epi8
        is_16 _mm256_cmpeq_epi16
        is_32 _mm256_cmpeq_epi32
        is_above_8 _mm256_cmpgt_epi8
        where_some_8 _mm256_sign_epi8
        look_up _mm256_shuffle_epi8
        zip_low_8 _mm256_unpacklo_epi8
        zip_high_8 _mm256_unpackhi_epi8
        zip_low_16 _mm256_unpacklo_epi16
        zip_high_16 _mm256_unpackhi_epi16
        zip_low_32 _mm256_unpacklo_epi32
        zip_high_32 _mm256_unpackhi_epi32
        zip_low_64 _mm256_unpacklo_epi64
        zip_high_64 _mm256_unpackhi_epi64
        pack_32 _mm256_packs_epi32
        pack_16 _mm256_packs_epi16
    }
    #[inline(always)]
    fn after_word(self, before: Self) -> Self {
        // SAFETY: the same.
        unsafe {
            X32(_mm256_alignr_epi8::<12>(
                self.0,
                _mm256_permute2x128_si256::<0x21>(before.0, self.0),
            ))
        }
    }
    #[inline(always)]
    fn before_word(self, after: Self) -> Self {
        // SAFETY: the same.
        unsafe { X32(_mm256_alignr_epi8::<4>(_mm256_permute2x128_si256::<0x21>(self.0, after.0), self.0)) }
    }
    #[inline(always)]
    fn first_pairs(self, other: Self) -> Self {
        // SAFETY: the same.
        unsafe { X32(_mm256_permute4x64_epi64::<0b11_01_10_00>(self.zip_low_64(other).0)) }
    }

    /// 127, that of an exponent, and 30.
    type Own = X32;
    #[inline(always)]
    unsafe fn own() -> X32 {
        // SAFETY: asked of the caller.
        unsafe { X32::all_32(157) }
    }
    #[inline(always)]
    fn raise(self, other: Self, own: &X32) -> [Self; 3] {
        // SAFETY: the same.
        unsafe {
            let sum = X32(_mm256_castps_si256(_mm256_cvtepi32_ps(self.add_32(other).0)));
            let count = own.sub_32(sum.down_32::<23>());
            [
                X32(_mm256_sllv_epi32(self.0, count.0)),
                X32(_mm256_sllv_epi32(other.0, count.0)),
                count,
            ]
        }
    }
    #[inline(always)]
    fn raised_by([a, b, c, d]: [Self; 4], _own: &X32) -> Self {
        a.pack_32(b).pack_16(c.pack_32(d))
    }
    #[inline(always)]
    fn closed_up(self, first: [u32; 2]) -> [u64; 2] {
        // SAFETY: the same.
        unsafe { X16(_mm256_castsi256_si128(self.0)).closed_up(first) }
    }
}

impl ForWords for X32 {
    shifts! { down_signed_32 _mm256_srai_epi32 }
    of_two! {
        weigh _mm256_maddubs_epi16
        pack_unsigned_32 _mm256_packus_epi32
        pack_unsigned_16 _mm256_packus_epi16
    }
    #[inline(always)]
    fn first_then_second(self, other: Self) -> Self {
        // SAFETY: the same.
        unsafe { X32(_mm256_blend_epi32::<0b1100_1100>(self.0, other.0)) }
    }
    /// As those of 16 bytes find them. (Nothing asks: these lanes go `ByShifts`.)
    #[inline(always)]
    fn places(words: [Self; 4], _own: &X32) -> Self {
        // SAFETY: the same.
        let exponent = |i: usize| unsafe { X32(_mm256_castps_si256(_mm256_cvtepi32_ps(words[i].0))).down_32::<23>() };
        // SAFETY: the same.
        let (low_byte, bias) = unsafe { (X32::all_16(0xFF), X32::all_8(127)) };
        let two = |i: usize| exponent(i).pack_32(exponent(i + 1)) & low_byte;
        two(0).pack_unsigned_16(two(2)).sub_8(bias)
    }
}
