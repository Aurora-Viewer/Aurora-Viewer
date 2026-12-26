//! 32 bytes worked on at once, seen as 32 u8, 16 i16, 8 i32 or 8 f32: AVX2, or
//! two registers of SSE or of NEON, or plain loops on the other processors.
//!
//! Every operation gives the same bits on all of them: that is why a texture has
//! the same blocks on every computer. Hence no multiply-add and no approximate
//! inverse, since IEEE 754 fixes the other operations to the last bit. What x86
//! does at the edges (a number too large for an i32, a NaN in `minf`) is part of
//! the contract, and the others do it too; but for two edges that the kernels
//! never come to, and that ARM has otherwise ([`Wide::mul_q15`], [`Wide::pick`]).
//!
//! The kernels are generic over [`Wide`], and are inlined with every operation
//! into one function for each set of instructions (`processor`). Never put a
//! closure around operations: it is a function of its own, without the
//! instructions of the one around it, and each operation in it becomes a call.
//! That is why the kernels have macros where a closure would do.

#[cfg(target_arch = "x86_64")]
mod avx2;
#[cfg(any(target_arch = "aarch64", test))]
mod neon;
#[cfg(any(test, not(any(target_arch = "x86_64", target_arch = "aarch64"))))]
mod portable;
#[cfg(target_arch = "x86_64")]
mod sse;
#[cfg(test)]
mod tests;

#[cfg(target_arch = "x86_64")]
pub(crate) use avx2::Avx2;
#[cfg(any(target_arch = "aarch64", test))]
pub(crate) use neon::Neon;
#[cfg(any(test, not(any(target_arch = "x86_64", target_arch = "aarch64"))))]
pub(crate) use portable::Portable;
#[cfg(target_arch = "x86_64")]
pub(crate) use sse::{Sse2, Sse41};

/// Operations on 32 bytes. The suffix says what they are seen as: `16` for i16, `32` for i32, `f` for f32.
///
/// # Safety
///
/// So for all of them: the processor has the instructions of the type, and pointers, of any alignment, are good for the
/// bytes that the operation says.
pub(crate) trait Wide: Copy {
    /// Reads 32 bytes.
    unsafe fn load(from: *const u8) -> Self;
    /// Writes 32 bytes.
    unsafe fn store(self, to: *mut u8);
    /// Reads 16 bytes for each half.
    unsafe fn load_halves(first: *const u8, second: *const u8) -> Self;
    /// Writes the 16 bytes of each half.
    unsafe fn store_halves(self, first: *mut u8, second: *mut u8);

    unsafe fn all16(x: i16) -> Self;
    unsafe fn all32(x: i32) -> Self;
    unsafe fn allf(x: f32) -> Self;
    /// `a` and `b` in turn.
    #[inline(always)]
    unsafe fn pairs16(a: i16, b: i16) -> Self {
        // SAFETY: as the caller's.
        unsafe { Self::all32(i32::from(a as u16) | i32::from(b) << 16) }
    }
    /// The same 16 bytes in both halves, for `pick`. The compiler is not told what they are: where it knows, it replaces the
    /// one shuffle by several cheaper operations, which together cost more.
    unsafe fn in_both_halves(bytes: &[u8; 16]) -> Self;

    unsafe fn add16(self, other: Self) -> Self;
    unsafe fn sub16(self, other: Self) -> Self;
    unsafe fn add16_saturating(self, other: Self) -> Self;
    /// The difference of u16, 0 where it would be negative.
    unsafe fn sub_u16_saturating(self, other: Self) -> Self;
    /// The low half of the product.
    unsafe fn mul16(self, other: Self) -> Self;
    /// `(a * b + 2^14) >> 15`: a product by a fraction of 2^15, rounded. Never -32768 times itself.
    unsafe fn mul_q15(self, other: Self) -> Self;
    unsafe fn min16(self, other: Self) -> Self;
    unsafe fn max16(self, other: Self) -> Self;
    unsafe fn gt16(self, other: Self) -> Self;
    unsafe fn eq16(self, other: Self) -> Self;
    unsafe fn abs16(self) -> Self;
    /// In each i32, the sum of the products of its two pairs of i16.
    unsafe fn dot16(self, other: Self) -> Self;
    /// In each i16, the sum of the products of the two u8 of `self` with the two i8 of `other`, saturated.
    unsafe fn dot8(self, other: Self) -> Self;

    unsafe fn add32(self, other: Self) -> Self;
    unsafe fn sub32(self, other: Self) -> Self;
    unsafe fn eq32(self, other: Self) -> Self;
    unsafe fn gt32(self, other: Self) -> Self;

    unsafe fn and(self, other: Self) -> Self;
    unsafe fn or(self, other: Self) -> Self;
    unsafe fn xor(self, other: Self) -> Self;
    /// `self & !other`
    unsafe fn and_not(self, other: Self) -> Self;
    /// `self` where the mask is set, `otherwise` elsewhere.
    #[inline(always)]
    unsafe fn when(self, mask: Self, otherwise: Self) -> Self {
        // SAFETY: as the caller's.
        unsafe { self.and(mask).or(otherwise.and_not(mask)) }
    }

    unsafe fn shl16<const N: i32>(self) -> Self;
    /// To the right, zeros coming in.
    unsafe fn shr16<const N: i32>(self) -> Self;
    /// To the right, the sign coming in.
    unsafe fn shr16_signed<const N: i32>(self) -> Self;
    unsafe fn shl32<const N: i32>(self) -> Self;
    unsafe fn shr32<const N: i32>(self) -> Self;
    unsafe fn shr32_signed<const N: i32>(self) -> Self;

    /// In each half, the bytes of `self` at the places that `places` says: below 16, or 0 comes where the top bit is set.
    unsafe fn pick(self, places: Self) -> Self;
    /// In each half, the i32 of `self` then those of `other`, to i16, saturated.
    unsafe fn pack_i16(self, other: Self) -> Self;
    /// In each half, the i16 of `self` then those of `other`, to u8, saturated.
    unsafe fn pack_u8(self, other: Self) -> Self;
    unsafe fn min_u8(self, other: Self) -> Self;
    /// The first eight bytes of each half of both, interleaved by four.
    unsafe fn zip_low32(self, other: Self) -> Self;
    /// The last eight.
    unsafe fn zip_high32(self, other: Self) -> Self;
    /// The first eight bytes of each half of `self`, then of `other`.
    unsafe fn zip_low64(self, other: Self) -> Self;
    /// The last eight.
    unsafe fn zip_high64(self, other: Self) -> Self;
    /// The top bit of each i32.
    unsafe fn top_bits(self) -> u32;

    unsafe fn addf(self, other: Self) -> Self;
    unsafe fn subf(self, other: Self) -> Self;
    unsafe fn mulf(self, other: Self) -> Self;
    unsafe fn divf(self, other: Self) -> Self;
    unsafe fn sqrtf(self) -> Self;
    /// `self` where it is the smaller, `other` elsewhere, also where one of them is not a number.
    unsafe fn minf(self, other: Self) -> Self;
    /// The same with the larger.
    unsafe fn maxf(self, other: Self) -> Self;
    /// A mask, 0 where one of them is not a number.
    unsafe fn ltf(self, other: Self) -> Self;
    /// i32 to f32.
    unsafe fn to_float(self) -> Self;
    /// f32 to the nearest i32, the even one of two as near; `i32::MIN` for what does not fit.
    unsafe fn rounded(self) -> Self;
}

/// Places for [`Wide::pick`]: the low i16 of each i32 in both of its halves.
pub(crate) const LOW_TWICE: [u8; 16] = [0, 1, 0, 1, 4, 5, 4, 5, 8, 9, 8, 9, 12, 13, 12, 13];
/// The first byte of each i32, four times.
pub(crate) const FIRST_BYTE: [u8; 16] = [0, 0, 0, 0, 4, 4, 4, 4, 8, 8, 8, 8, 12, 12, 12, 12];
/// The high i16 of each i32 in both of its halves.
pub(crate) const HIGH_TWICE: [u8; 16] = [2, 3, 2, 3, 6, 7, 6, 7, 10, 11, 10, 11, 14, 15, 14, 15];
/// Four i16, then four more: one of each in turn.
pub(crate) const INTERLEAVE16: [u8; 16] = [0, 1, 8, 9, 2, 3, 10, 11, 4, 5, 12, 13, 6, 7, 14, 15];
/// The bytes of four texels, by channel: the four R, then G, B and A.
pub(crate) const BY_CHANNEL: [u8; 16] = [0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15];
