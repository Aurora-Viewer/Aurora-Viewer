//! One register of 32 bytes.

use super::Wide;
use std::arch::x86_64::*;

#[derive(Clone, Copy)]
pub(crate) struct Avx2(__m256i);

/// Operations on two registers of integers, by the instruction of each.
macro_rules! integers {
    ($($name:ident = $instruction:ident;)*) => { $(
        #[inline(always)]
        unsafe fn $name(self, other: Self) -> Self {
            // SAFETY: the processor has AVX2, by contract.
            unsafe { Avx2($instruction(self.0, other.0)) }
        }
    )* };
}
/// The same for floats.
macro_rules! floats {
    ($($name:ident = $instruction:ident;)*) => { $(
        #[inline(always)]
        unsafe fn $name(self, other: Self) -> Self {
            // SAFETY: the processor has AVX2, by contract.
            unsafe { Avx2(_mm256_castps_si256($instruction(_mm256_castsi256_ps(self.0), _mm256_castsi256_ps(other.0)))) }
        }
    )* };
}
macro_rules! shifts {
    ($($name:ident = $instruction:ident;)*) => { $(
        #[inline(always)]
        unsafe fn $name<const N: i32>(self) -> Self {
            // SAFETY: the processor has AVX2, by contract.
            unsafe { Avx2($instruction::<N>(self.0)) }
        }
    )* };
}

impl Wide for Avx2 {
    integers! {
        add16 = _mm256_add_epi16;
        sub16 = _mm256_sub_epi16;
        add16_saturating = _mm256_adds_epi16;
        sub_u16_saturating = _mm256_subs_epu16;
        mul16 = _mm256_mullo_epi16;
        mul_q15 = _mm256_mulhrs_epi16;
        min16 = _mm256_min_epi16;
        max16 = _mm256_max_epi16;
        gt16 = _mm256_cmpgt_epi16;
        eq16 = _mm256_cmpeq_epi16;
        dot16 = _mm256_madd_epi16;
        dot8 = _mm256_maddubs_epi16;
        add32 = _mm256_add_epi32;
        sub32 = _mm256_sub_epi32;
        eq32 = _mm256_cmpeq_epi32;
        gt32 = _mm256_cmpgt_epi32;
        and = _mm256_and_si256;
        or = _mm256_or_si256;
        xor = _mm256_xor_si256;
        pick = _mm256_shuffle_epi8;
        pack_i16 = _mm256_packs_epi32;
        pack_u8 = _mm256_packus_epi16;
        min_u8 = _mm256_min_epu8;
        zip_low32 = _mm256_unpacklo_epi32;
        zip_high32 = _mm256_unpackhi_epi32;
        zip_low64 = _mm256_unpacklo_epi64;
        zip_high64 = _mm256_unpackhi_epi64;
    }
    floats! {
        addf = _mm256_add_ps;
        subf = _mm256_sub_ps;
        mulf = _mm256_mul_ps;
        divf = _mm256_div_ps;
        minf = _mm256_min_ps;
        maxf = _mm256_max_ps;
    }
    shifts! {
        shl16 = _mm256_slli_epi16;
        shr16 = _mm256_srli_epi16;
        shr16_signed = _mm256_srai_epi16;
        shl32 = _mm256_slli_epi32;
        shr32 = _mm256_srli_epi32;
        shr32_signed = _mm256_srai_epi32;
    }

    #[inline(always)]
    unsafe fn load(from: *const u8) -> Self {
        // SAFETY: AVX2 and 32 readable bytes, by contract.
        unsafe { Avx2(_mm256_loadu_si256(from.cast())) }
    }
    #[inline(always)]
    unsafe fn store(self, to: *mut u8) {
        // SAFETY: AVX2 and room for 32 bytes, by contract.
        unsafe { _mm256_storeu_si256(to.cast(), self.0) }
    }
    #[inline(always)]
    unsafe fn load_halves(first: *const u8, second: *const u8) -> Self {
        // SAFETY: AVX2 and 16 readable bytes at each, by contract.
        unsafe {
            let first = _mm256_castsi128_si256(_mm_loadu_si128(first.cast()));
            Avx2(_mm256_inserti128_si256::<1>(first, _mm_loadu_si128(second.cast())))
        }
    }
    #[inline(always)]
    unsafe fn store_halves(self, first: *mut u8, second: *mut u8) {
        // SAFETY: AVX2 and room for 16 bytes at each, by contract.
        unsafe {
            _mm_storeu_si128(first.cast(), _mm256_castsi256_si128(self.0));
            _mm_storeu_si128(second.cast(), _mm256_extracti128_si256::<1>(self.0));
        }
    }

    #[inline(always)]
    unsafe fn all16(x: i16) -> Self {
        // SAFETY: AVX2, by contract; so for all that follow.
        unsafe { Avx2(_mm256_set1_epi16(x)) }
    }
    #[inline(always)]
    unsafe fn all32(x: i32) -> Self {
        // SAFETY: as above.
        unsafe { Avx2(_mm256_set1_epi32(x)) }
    }
    #[inline(always)]
    unsafe fn allf(x: f32) -> Self {
        // SAFETY: as above.
        unsafe { Avx2(_mm256_castps_si256(_mm256_set1_ps(x))) }
    }
    #[inline(always)]
    unsafe fn in_both_halves(bytes: &[u8; 16]) -> Self {
        /// The register as it came; what is in it, the compiler does not know any more.
        #[inline]
        #[target_feature(enable = "avx2")]
        fn hidden(mut x: __m256i) -> __m256i {
            // SAFETY: there is no instruction in it.
            unsafe { std::arch::asm!("/* {0} */", inout(ymm_reg) x, options(pure, nomem, nostack, preserves_flags)) }
            x
        }
        // SAFETY: as above; the array has 16 bytes.
        unsafe { Avx2(hidden(_mm256_broadcastsi128_si256(_mm_loadu_si128(bytes.as_ptr().cast())))) }
    }

    #[inline(always)]
    unsafe fn abs16(self) -> Self {
        // SAFETY: as above.
        unsafe { Avx2(_mm256_abs_epi16(self.0)) }
    }
    #[inline(always)]
    unsafe fn and_not(self, other: Self) -> Self {
        // SAFETY: as above.
        unsafe { Avx2(_mm256_andnot_si256(other.0, self.0)) }
    }
    #[inline(always)]
    unsafe fn top_bits(self) -> u32 {
        // SAFETY: as above.
        unsafe { _mm256_movemask_ps(_mm256_castsi256_ps(self.0)) as u32 }
    }
    #[inline(always)]
    unsafe fn sqrtf(self) -> Self {
        // SAFETY: as above.
        unsafe { Avx2(_mm256_castps_si256(_mm256_sqrt_ps(_mm256_castsi256_ps(self.0)))) }
    }
    #[inline(always)]
    unsafe fn ltf(self, other: Self) -> Self {
        // SAFETY: as above.
        unsafe {
            let less = _mm256_cmp_ps::<_CMP_LT_OQ>(_mm256_castsi256_ps(self.0), _mm256_castsi256_ps(other.0));
            Avx2(_mm256_castps_si256(less))
        }
    }
    #[inline(always)]
    unsafe fn to_float(self) -> Self {
        // SAFETY: as above.
        unsafe { Avx2(_mm256_castps_si256(_mm256_cvtepi32_ps(self.0))) }
    }
    #[inline(always)]
    unsafe fn rounded(self) -> Self {
        // SAFETY: as above.
        unsafe { Avx2(_mm256_cvtps_epi32(_mm256_castsi256_ps(self.0))) }
    }
}
