//! Two registers of 16 bytes, for the processors without AVX2: 1.5 to 1.6 times as
//! long with SSE4.1 (December 2026). Without it, on x86-64 as it began, three
//! operations take several instructions: 2.4 to 2.6 times as long again.

use super::{BY_CHANNEL, HIGH_TWICE, INTERLEAVE16, LOW_TWICE, Wide};
use std::arch::x86_64::*;

/// With the instructions of SSE4.1, or without.
#[derive(Clone, Copy)]
pub(crate) struct Sse<const SSE41: bool>(__m128i, __m128i);
pub(crate) type Sse41 = Sse<true>;
pub(crate) type Sse2 = Sse<false>;

/// Operations on two operands of integers, by the instruction of each.
macro_rules! integers {
    ($($name:ident = $instruction:ident;)*) => { $(
        #[inline(always)]
        unsafe fn $name(self, other: Self) -> Self {
            // SAFETY: the processor has the instructions, by contract.
            unsafe { Self($instruction(self.0, other.0), $instruction(self.1, other.1)) }
        }
    )* };
}
/// The same for floats.
macro_rules! floats {
    ($($name:ident = $instruction:ident;)*) => { $(
        #[inline(always)]
        unsafe fn $name(self, other: Self) -> Self {
            // SAFETY: the processor has the instructions, by contract.
            unsafe {
                Self(
                    _mm_castps_si128($instruction(_mm_castsi128_ps(self.0), _mm_castsi128_ps(other.0))),
                    _mm_castps_si128($instruction(_mm_castsi128_ps(self.1), _mm_castsi128_ps(other.1))),
                )
            }
        }
    )* };
}
macro_rules! shifts {
    ($($name:ident = $instruction:ident;)*) => { $(
        #[inline(always)]
        unsafe fn $name<const N: i32>(self) -> Self {
            // SAFETY: the processor has the instructions, by contract.
            unsafe { Self($instruction::<N>(self.0), $instruction::<N>(self.1)) }
        }
    )* };
}

impl<const SSE41: bool> Wide for Sse<SSE41> {
    integers! {
        add16 = _mm_add_epi16;
        sub16 = _mm_sub_epi16;
        add16_saturating = _mm_adds_epi16;
        sub_u16_saturating = _mm_subs_epu16;
        mul16 = _mm_mullo_epi16;
        min16 = _mm_min_epi16;
        max16 = _mm_max_epi16;
        gt16 = _mm_cmpgt_epi16;
        eq16 = _mm_cmpeq_epi16;
        dot16 = _mm_madd_epi16;
        add32 = _mm_add_epi32;
        sub32 = _mm_sub_epi32;
        eq32 = _mm_cmpeq_epi32;
        gt32 = _mm_cmpgt_epi32;
        and = _mm_and_si128;
        or = _mm_or_si128;
        xor = _mm_xor_si128;
        pack_i16 = _mm_packs_epi32;
        pack_u8 = _mm_packus_epi16;
        min_u8 = _mm_min_epu8;
        zip_low32 = _mm_unpacklo_epi32;
        zip_high32 = _mm_unpackhi_epi32;
        zip_low64 = _mm_unpacklo_epi64;
        zip_high64 = _mm_unpackhi_epi64;
    }
    floats! {
        addf = _mm_add_ps;
        subf = _mm_sub_ps;
        mulf = _mm_mul_ps;
        divf = _mm_div_ps;
        minf = _mm_min_ps;
        maxf = _mm_max_ps;
        ltf = _mm_cmplt_ps;
    }
    shifts! {
        shl16 = _mm_slli_epi16;
        shr16 = _mm_srli_epi16;
        shr16_signed = _mm_srai_epi16;
        shl32 = _mm_slli_epi32;
        shr32 = _mm_srli_epi32;
        shr32_signed = _mm_srai_epi32;
    }

    #[inline(always)]
    unsafe fn load(from: *const u8) -> Self {
        // SAFETY: the instructions and 32 readable bytes, by contract.
        unsafe { Self::load_halves(from, from.add(16)) }
    }
    #[inline(always)]
    unsafe fn store(self, to: *mut u8) {
        // SAFETY: the instructions and room for 32 bytes, by contract.
        unsafe { self.store_halves(to, to.add(16)) }
    }
    #[inline(always)]
    unsafe fn load_halves(first: *const u8, second: *const u8) -> Self {
        // SAFETY: the instructions and 16 readable bytes at each, by contract.
        unsafe { Self(_mm_loadu_si128(first.cast()), _mm_loadu_si128(second.cast())) }
    }
    #[inline(always)]
    unsafe fn store_halves(self, first: *mut u8, second: *mut u8) {
        // SAFETY: the instructions and room for 16 bytes at each, by contract.
        unsafe {
            _mm_storeu_si128(first.cast(), self.0);
            _mm_storeu_si128(second.cast(), self.1);
        }
    }

    #[inline(always)]
    unsafe fn all16(x: i16) -> Self {
        // SAFETY: the processor has the instructions, by contract; so for all that follow.
        unsafe { Self(_mm_set1_epi16(x), _mm_set1_epi16(x)) }
    }
    #[inline(always)]
    unsafe fn all32(x: i32) -> Self {
        // SAFETY: as above.
        unsafe { Self(_mm_set1_epi32(x), _mm_set1_epi32(x)) }
    }
    #[inline(always)]
    unsafe fn allf(x: f32) -> Self {
        // SAFETY: as above.
        unsafe { Self(_mm_castps_si128(_mm_set1_ps(x)), _mm_castps_si128(_mm_set1_ps(x))) }
    }
    #[inline(always)]
    unsafe fn in_both_halves(bytes: &[u8; 16]) -> Self {
        // SAFETY: as above; the array has 16 bytes, and there is no instruction in the assembly.
        unsafe {
            let mut x = _mm_loadu_si128(bytes.as_ptr().cast());
            std::arch::asm!("/* {0} */", inout(xmm_reg) x, options(pure, nomem, nostack, preserves_flags));
            Self(x, x)
        }
    }

    #[inline(always)]
    unsafe fn mul_q15(self, other: Self) -> Self {
        // SAFETY: as above.
        unsafe { Self(mul_q15::<SSE41>(self.0, other.0), mul_q15::<SSE41>(self.1, other.1)) }
    }
    #[inline(always)]
    unsafe fn dot8(self, other: Self) -> Self {
        // SAFETY: as above.
        unsafe {
            if SSE41 {
                return Self(_mm_maddubs_epi16(self.0, other.0), _mm_maddubs_epi16(self.1, other.1));
            }
            let even = self.and(Self::all16(255)).mul16(other.shl16::<8>().shr16_signed::<8>());
            even.add16_saturating(self.shr16::<8>().mul16(other.shr16_signed::<8>()))
        }
    }
    #[inline(always)]
    unsafe fn abs16(self) -> Self {
        // SAFETY: as above.
        unsafe {
            if SSE41 {
                Self(_mm_abs_epi16(self.0), _mm_abs_epi16(self.1))
            } else {
                self.max16(Self::all16(0).sub16(self))
            }
        }
    }
    #[inline(always)]
    unsafe fn pick(self, places: Self) -> Self {
        // SAFETY: as above.
        unsafe {
            if SSE41 {
                Self(_mm_shuffle_epi8(self.0, places.0), _mm_shuffle_epi8(self.1, places.1))
            } else {
                Self(pick(self.0, places.0), pick(self.1, places.1))
            }
        }
    }
    #[inline(always)]
    unsafe fn and_not(self, other: Self) -> Self {
        // SAFETY: as above.
        unsafe { Self(_mm_andnot_si128(other.0, self.0), _mm_andnot_si128(other.1, self.1)) }
    }
    #[inline(always)]
    unsafe fn top_bits(self) -> u32 {
        // SAFETY: as above.
        unsafe { (_mm_movemask_ps(_mm_castsi128_ps(self.0)) | _mm_movemask_ps(_mm_castsi128_ps(self.1)) << 4) as u32 }
    }
    #[inline(always)]
    unsafe fn sqrtf(self) -> Self {
        // SAFETY: as above.
        unsafe {
            Self(
                _mm_castps_si128(_mm_sqrt_ps(_mm_castsi128_ps(self.0))),
                _mm_castps_si128(_mm_sqrt_ps(_mm_castsi128_ps(self.1))),
            )
        }
    }
    #[inline(always)]
    unsafe fn to_float(self) -> Self {
        // SAFETY: as above.
        unsafe { Self(_mm_castps_si128(_mm_cvtepi32_ps(self.0)), _mm_castps_si128(_mm_cvtepi32_ps(self.1))) }
    }
    #[inline(always)]
    unsafe fn rounded(self) -> Self {
        // SAFETY: as above.
        unsafe { Self(_mm_cvtps_epi32(_mm_castsi128_ps(self.0)), _mm_cvtps_epi32(_mm_castsi128_ps(self.1))) }
    }
}

/// # Safety
///
/// SSE4.1 where it says so.
#[inline(always)]
unsafe fn mul_q15<const SSE41: bool>(a: __m128i, b: __m128i) -> __m128i {
    // SAFETY: by contract.
    unsafe {
        if SSE41 {
            return _mm_mulhrs_epi16(a, b);
        }
        // the bits 15 to 30 of the product, and the one below them, which rounds
        let (low, high) = (_mm_mullo_epi16(a, b), _mm_mulhi_epi16(a, b));
        let whole = _mm_or_si128(_mm_slli_epi16::<1>(high), _mm_srli_epi16::<15>(low));
        _mm_add_epi16(whole, _mm_and_si128(_mm_srli_epi16::<14>(low), _mm_set1_epi16(1)))
    }
}

/// `_mm_shuffle_epi8`: a few cheap shuffles for the places that the kernels ask for the most, byte after byte for any other. A
/// function of its own: it is as fast, and the kernels take less long to compile.
#[inline(never)]
fn pick(bytes: __m128i, places: __m128i) -> __m128i {
    // SAFETY: every x86-64 has SSE2, and an array has the 16 bytes that are read or written.
    unsafe {
        macro_rules! are {
            ($known:expr) => {
                _mm_movemask_epi8(_mm_cmpeq_epi8(places, _mm_loadu_si128($known.as_ptr().cast()))) == 0xffff
            };
        }
        let second_half = _mm_srli_si128::<8>(bytes);
        if are!(LOW_TWICE) {
            return _mm_shufflehi_epi16::<0b10_10_00_00>(_mm_shufflelo_epi16::<0b10_10_00_00>(bytes));
        }
        if are!(HIGH_TWICE) {
            return _mm_shufflehi_epi16::<0b11_11_01_01>(_mm_shufflelo_epi16::<0b11_11_01_01>(bytes));
        }
        if are!(INTERLEAVE16) {
            return _mm_unpacklo_epi16(bytes, second_half);
        }
        if are!(BY_CHANNEL) {
            let every_other = _mm_unpacklo_epi8(bytes, second_half);
            return _mm_unpacklo_epi8(every_other, _mm_srli_si128::<8>(every_other));
        }
        let (mut from, mut at) = ([0u8; 16], [0u8; 16]);
        _mm_storeu_si128(from.as_mut_ptr().cast(), bytes);
        _mm_storeu_si128(at.as_mut_ptr().cast(), places);
        let picked = at.map(|place| if place > 127 { 0 } else { from[usize::from(place & 15)] });
        _mm_loadu_si128(picked.as_ptr().cast())
    }
}
