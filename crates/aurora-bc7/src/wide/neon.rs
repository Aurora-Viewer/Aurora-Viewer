//! Two registers of 16 bytes, for ARM processors of 64 bits.

use super::Wide;
use crate::neon::*;

#[derive(Clone, Copy)]
pub(crate) struct Neon(uint8x16_t, uint8x16_t);

/// Operations on two operands, by the instruction of each, or by the function below that makes it of several.
macro_rules! of_two {
    ($($name:ident = $instruction:ident;)*) => { $(
        #[inline(always)]
        unsafe fn $name(self, other: Self) -> Self {
            // SAFETY: the processor has the instructions, by contract.
            unsafe {
                Self(
                    cast($instruction(cast(self.0), cast(other.0))),
                    cast($instruction(cast(self.1), cast(other.1))),
                )
            }
        }
    )* };
}
/// The same on one.
macro_rules! of_one {
    ($($name:ident = $instruction:ident;)*) => { $(
        #[inline(always)]
        unsafe fn $name(self) -> Self {
            // SAFETY: the processor has the instructions, by contract.
            unsafe { Self(cast($instruction(cast(self.0))), cast($instruction(cast(self.1)))) }
        }
    )* };
}
macro_rules! shifts {
    ($($name:ident = $instruction:ident;)*) => { $(
        #[inline(always)]
        unsafe fn $name<const N: i32>(self) -> Self {
            // SAFETY: the processor has the instructions, by contract.
            unsafe { Self(cast($instruction::<N>(cast(self.0))), cast($instruction::<N>(cast(self.1)))) }
        }
    )* };
}
/// A register full of one number.
macro_rules! all {
    ($($name:ident($number:ty) = $instruction:ident;)*) => { $(
        #[inline(always)]
        unsafe fn $name(x: $number) -> Self {
            // SAFETY: the processor has the instructions, by contract.
            unsafe { Self(cast($instruction(x)), cast($instruction(x))) }
        }
    )* };
}

impl Wide for Neon {
    all! {
        all16(i16) = vdupq_n_s16;
        all32(i32) = vdupq_n_s32;
        allf(f32) = vdupq_n_f32;
    }
    of_two! {
        add16 = vaddq_s16;
        sub16 = vsubq_s16;
        add16_saturating = vqaddq_s16;
        sub_u16_saturating = vqsubq_u16;
        mul16 = vmulq_s16;
        mul_q15 = vqrdmulhq_s16;
        min16 = vminq_s16;
        max16 = vmaxq_s16;
        gt16 = vcgtq_s16;
        eq16 = vceqq_u16;
        dot16 = dot16;
        dot8 = dot8;
        add32 = vaddq_s32;
        sub32 = vsubq_s32;
        eq32 = vceqq_u32;
        gt32 = vcgtq_s32;
        and = vandq_u8;
        or = vorrq_u8;
        xor = veorq_u8;
        and_not = vbicq_u8;
        pick = vqtbl1q_u8;
        pack_i16 = pack_i16;
        pack_u8 = pack_u8;
        min_u8 = vminq_u8;
        zip_low32 = vzip1q_u32;
        zip_high32 = vzip2q_u32;
        zip_low64 = vzip1q_u64;
        zip_high64 = vzip2q_u64;
        addf = vaddq_f32;
        subf = vsubq_f32;
        mulf = vmulq_f32;
        divf = vdivq_f32;
        minf = minf;
        maxf = maxf;
        ltf = vcltq_f32;
    }
    of_one! {
        abs16 = vabsq_s16;
        sqrtf = vsqrtq_f32;
        to_float = vcvtq_f32_s32;
        rounded = rounded;
    }
    shifts! {
        shl16 = vshlq_n_s16;
        shr16 = vshrq_n_u16;
        shr16_signed = vshrq_n_s16;
        shl32 = vshlq_n_s32;
        shr32 = vshrq_n_u32;
        shr32_signed = vshrq_n_s32;
    }

    #[inline(always)]
    unsafe fn load(from: *const u8) -> Self {
        // SAFETY: 32 readable bytes, by contract.
        unsafe { Self::load_halves(from, from.add(16)) }
    }
    #[inline(always)]
    unsafe fn store(self, to: *mut u8) {
        // SAFETY: room for 32 bytes, by contract.
        unsafe { self.store_halves(to, to.add(16)) }
    }
    #[inline(always)]
    unsafe fn load_halves(first: *const u8, second: *const u8) -> Self {
        // SAFETY: 16 readable bytes at each, by contract.
        unsafe { Self(vld1q_u8(first), vld1q_u8(second)) }
    }
    #[inline(always)]
    unsafe fn store_halves(self, first: *mut u8, second: *mut u8) {
        // SAFETY: room for 16 bytes at each, by contract.
        unsafe {
            vst1q_u8(first, self.0);
            vst1q_u8(second, self.1);
        }
    }
    /// (What the compiler makes of a shuffle that it knows is one instruction here, whatever it is: nothing is hidden from it.)
    #[inline(always)]
    unsafe fn in_both_halves(bytes: &[u8; 16]) -> Self {
        // SAFETY: the array has 16 bytes.
        unsafe { Self::load_halves(bytes.as_ptr(), bytes.as_ptr()) }
    }
    #[inline(always)]
    unsafe fn when(self, mask: Self, otherwise: Self) -> Self {
        // SAFETY: the processor has the instructions, by contract; so for all that follow.
        unsafe { Self(vbslq_u8(mask.0, self.0, otherwise.0), vbslq_u8(mask.1, self.1, otherwise.1)) }
    }
    #[inline(always)]
    unsafe fn top_bits(self) -> u32 {
        const WEIGHTS: [u16; 8] = [1, 2, 4, 8, 16, 32, 64, 128];
        // SAFETY: as above; the array has 16 bytes.
        unsafe {
            // the top halves of the i32, then a mask of the sign of each
            let signs = vshrq_n_s16::<15>(cast(vuzp2q_u16(cast(self.0), cast(self.1))));
            vaddvq_u16(vandq_u16(cast(signs), cast(vld1q_u8(WEIGHTS.as_ptr().cast())))).into()
        }
    }
}

/// # Safety
///
/// NEON. So for all that follow.
#[inline(always)]
unsafe fn dot16(a: int16x8_t, b: int16x8_t) -> int32x4_t {
    // SAFETY: by contract.
    unsafe { vpaddq_s32(vmull_s16(vget_low_s16(a), vget_low_s16(b)), vmull_high_s16(a, b)) }
}
#[inline(always)]
unsafe fn dot8(a: uint16x8_t, b: int16x8_t) -> int16x8_t {
    // SAFETY: by contract.
    unsafe {
        // (a product fits: 255 times -128 at most)
        let first = vmulq_s16(cast(vandq_u16(a, vdupq_n_u16(255))), vshrq_n_s16::<8>(vshlq_n_s16::<8>(b)));
        let second = vmulq_s16(cast(vshrq_n_u16::<8>(a)), vshrq_n_s16::<8>(b));
        vqaddq_s16(first, second)
    }
}
#[inline(always)]
unsafe fn pack_i16(a: int32x4_t, b: int32x4_t) -> int16x8_t {
    // SAFETY: by contract.
    unsafe { vqmovn_high_s32(vqmovn_s32(a), b) }
}
#[inline(always)]
unsafe fn pack_u8(a: int16x8_t, b: int16x8_t) -> uint8x16_t {
    // SAFETY: by contract.
    unsafe { vqmovun_high_s16(vqmovun_s16(a), b) }
}
/// (The instruction for the smaller one gives something else for zeros of both signs, and for what is not a number.)
#[inline(always)]
unsafe fn minf(a: float32x4_t, b: float32x4_t) -> float32x4_t {
    // SAFETY: by contract.
    unsafe { cast(vbslq_u8(cast(vcltq_f32(a, b)), cast(a), cast(b))) }
}
#[inline(always)]
unsafe fn maxf(a: float32x4_t, b: float32x4_t) -> float32x4_t {
    // SAFETY: by contract.
    unsafe { cast(vbslq_u8(cast(vcgtq_f32(a, b)), cast(a), cast(b))) }
}
/// The instruction stops at both ends, and makes 0 of what is not a number: `i32::MIN` replaces that, and the upper end.
#[inline(always)]
unsafe fn rounded(x: float32x4_t) -> int32x4_t {
    // SAFETY: by contract.
    unsafe {
        let fits = vcltq_f32(x, vdupq_n_f32(2_147_483_648.));
        cast(vbslq_u8(cast(fits), cast(vcvtnq_s32_f32(x)), cast(vdupq_n_s32(i32::MIN))))
    }
}
