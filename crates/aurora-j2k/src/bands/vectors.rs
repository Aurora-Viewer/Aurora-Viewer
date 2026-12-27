//! Sixteen numbers at a time: the operations that the loops of `bands` are written with, once for every processor.
//!
//! A vector is two halves of eight numbers: one register with AVX2, two elsewhere. What moves numbers from one place to another does it
//! within each half, since only that is one instruction everywhere: the loops put two rows side by side in a vector, or the two halves of
//! one.
//!
//! Each operation gives the same numbers whatever the type, so that a loop gives the same bytes on every processor. [`Portable`] says what
//! the operations are; [`Wide`] is the same in 32 bits, where nothing ever overflows, and two other types give its numbers faster.
//!
//! The loops have macros where one would expect closures: a closure does not get the processor features of the function around it, and
//! every operation in it would become a call.

#[cfg(target_arch = "x86_64")]
mod avx2;
#[cfg(any(target_arch = "aarch64", test))]
mod neon;
mod portable;
#[cfg(target_arch = "x86_64")]
mod sse41;
#[cfg(test)]
mod tests;
mod wide;
#[cfg(target_arch = "x86_64")]
mod wide_avx2;
#[cfg(any(target_arch = "aarch64", test))]
mod wide_neon;
#[cfg(target_arch = "x86_64")]
mod wide_sse41;

#[cfg(target_arch = "x86_64")]
pub use avx2::Avx2;
#[cfg(any(target_arch = "aarch64", test))]
pub use neon::Neon;
pub use portable::Portable;
#[cfg(target_arch = "x86_64")]
pub use sse41::Sse41;
pub use wide::Wide;
#[cfg(target_arch = "x86_64")]
pub use wide_avx2::WideAvx2;
#[cfg(any(target_arch = "aarch64", test))]
pub use wide_neon::WideNeon;
#[cfg(target_arch = "x86_64")]
pub use wide_sse41::WideSse41;

/// Where each byte of eight numbers comes from: a byte of the first eight, or else a byte of the second eight; 128 is none, a zero.
pub type Choice = [[u8; 16]; 2];

/// Sixteen numbers, and what the wavelets do with them.
///
/// # Safety
/// Of every function: the processor has what the type is named after, and the pointers are valid for what is read or written there. They
/// need no alignment.
pub trait Vector: Copy {
    /// A number in the memory between two loops.
    type Number: Copy + Default;

    unsafe fn splat(value: i32) -> Self;
    unsafe fn load(from: *const Self::Number) -> Self;
    unsafe fn store(self, to: *mut Self::Number);
    /// Eight coefficients of a row in the first half, eight of another row in the second.
    unsafe fn load_rows(first: *const i16, second: *const i16) -> Self;
    /// The same for eight columns that are not all where they should be: each of them is taken among the eight `before` them or among
    /// their `own` eight, as `choice` says.
    unsafe fn load_chosen(before: [*const i16; 2], own: [*const i16; 2], choice: &Choice) -> Self;
    unsafe fn store_rows(self, first: *mut Self::Number, second: *mut Self::Number);
    /// In 16 bits whatever the numbers are in, stopped at their ends.
    unsafe fn store_samples(self, to: *mut i16);
    /// Where the eight groups of eight columns of a block are: from `at` on, or at `nothing` for those whose bit is not set in `map`.
    #[inline(always)]
    unsafe fn aim(at: *const i16, map: u64, nothing: *const i16, to: &mut [*const i16; 8]) {
        for (group, to) in to.iter_mut().enumerate() {
            *to = if map >> group & 1 == 1 {
                at.wrapping_add(8 * group)
            } else {
                nothing
            };
        }
    }

    unsafe fn add(self, other: Self) -> Self;
    unsafe fn sub(self, other: Self) -> Self;
    /// Numbers of 16 bits stop at their ends with these two, and go round with the two above. Those of 32 bits never come to an end.
    #[inline(always)]
    unsafe fn saturating_add(self, other: Self) -> Self {
        // SAFETY: the caller's word.
        unsafe { self.add(other) }
    }
    #[inline(always)]
    unsafe fn saturating_sub(self, other: Self) -> Self {
        // SAFETY: the caller's word.
        unsafe { self.sub(other) }
    }
    /// The sum that stops at the ends with `CHECK`, else the one that goes round.
    #[inline(always)]
    unsafe fn plus<const CHECK: bool>(self, other: Self) -> Self {
        // SAFETY: the caller's word.
        unsafe { if CHECK { self.saturating_add(other) } else { self.add(other) } }
    }
    /// Times a factor on 15 bits, to the nearest: `(self * factor + 0x4000) >> 15`. The factor is never -32768: of its product with itself
    /// not all processors make the same.
    unsafe fn times(self, factor: Self) -> Self;
    /// Times a whole number, then a factor on 15 bits: `(self * whole * part + 0x4000) >> 15`.
    unsafe fn scaled(self, whole: Self, part: Self) -> Self;
    /// `self >> 1`
    unsafe fn halved(self) -> Self;

    /// In each half, the last number of `before`, then the first seven of `self`.
    unsafe fn one_later(self, before: Self) -> Self;
    /// In each half, number `BYTES / 2` in the last place. The others do not matter.
    unsafe fn to_last<const BYTES: i32>(self) -> Self;
    /// In each half, a number of `self` then one of `other`, by turns: with the first four of each, then with the last four.
    unsafe fn by_turns(self, other: Self) -> (Self, Self);

    /// The larger of `self`, that is never negative, and `|other|`.
    unsafe fn peak(self, other: Self) -> Self;
    /// The largest of the numbers that `peak` made.
    unsafe fn largest(self) -> i32;
}

/// What the colours and the mips need on top of it: bytes.
///
/// # Safety
/// As for [`Vector`].
pub trait Pixels: Vector<Number = i16> {
    /// Thirty-two bytes: sixteen for each half.
    type Bytes: Copy;

    /// In each half, eight numbers of `self`, then eight of `other`, stopped at 0 and 255.
    unsafe fn to_bytes(self, other: Self) -> Self::Bytes;
    /// An alpha of 255.
    unsafe fn opaque() -> Self::Bytes;
    /// Two rows of sixteen pixels, out of their red, green, blue and alpha: in each half, eight pixels of the first row, then eight of the
    /// second.
    unsafe fn store_pixels(channels: [Self::Bytes; 4], first: *mut u8, second: *mut u8);

    /// The counts of `count` before the first of them.
    unsafe fn nothing_counted() -> [Self::Bytes; 3];
    /// Lane by lane: how many alphas were below 250, how many from 13 to 242, and the smallest of them. For 255 calls at most.
    unsafe fn count(alpha: Self::Bytes, counts: [Self::Bytes; 3]) -> [Self::Bytes; 3];
    /// The same for all the lanes together.
    unsafe fn total(counts: [Self::Bytes; 3]) -> ([usize; 2], u8);

    /// Eight pixels, each the mean of 2 x 2 out of sixteen in two rows.
    unsafe fn halve(first: *const u8, second: *const u8, to: *mut u8);
}

/// The operations of a vector type, one a line: each of them is unsafe for the reasons that the traits give, and for no other.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", test))]
macro_rules! operations {
    ($(
        fn $name:ident $(<const $constant:ident: $kind:ty>)? ($($argument:tt)*) $(-> $result:ty)? { $($body:tt)* }
    )*) => {$(
        #[inline(always)]
        unsafe fn $name $(<const $constant: $kind>)? ($($argument)*) $(-> $result)? {
            // SAFETY: the caller's word: the processor has these instructions, and the pointers are valid.
            unsafe { $($body)* }
        }
    )*};
}
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", test))]
use operations;
