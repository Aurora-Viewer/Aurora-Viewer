//! The registers that the lanes are made of, and what is done with them. All that a kind of processor has of its own is behind this door:
//! the rest of the machine is one text for all of them, that asks for operations by what they do.
//!
//! A register is some bytes. It is looked at as bytes, as halves of 16 bits, as words of 32, or as pairs of words, the lowest part of each
//! coming first: the number at the end of a name says which. Sums that do not fit go round, unless the name says `capped`.
//!
//! A register of 32 bytes works by SIDES of 16 that know nothing of each other: what is said of the order in a register, wherever something
//! is looked up, put side by side or made narrower, is then true of each side.
//!
//! - `x86`: 16 bytes with SSE4.1, the same with the instructions of AVX, 32 bytes with AVX2.
//! - `neon`: 16 bytes, on an ARM processor of 64 bits.
//! - `pair`: two registers of 16 bytes as one of 32, for the eight tiles of a stripe.
//! - `plain`, for the tests: the same operations written out. They say what each of them does, hold the others to it, and show that the
//!   machine asks for nothing else.
//!
//! What another processor needs to have the lanes: a [`Register`], with what windows of words ask for ([`ForWords`]), and a [`Kind`] whose
//! way is `ByBytes`.

#[cfg(any(target_arch = "aarch64", test))]
pub mod neon;
mod pair;
#[cfg(test)]
pub mod plain;
#[cfg(test)]
mod tests;
#[cfg(target_arch = "x86_64")]
pub mod x86;

use super::way::Way;
use std::ops::{BitAnd, BitOr, BitXor};

/// The most lanes that a unit has, for the arrays that have an entry a lane whatever the registers are.
pub const MOST: usize = 32;

/// A kind of processor: what the machine is made of there.
pub trait Kind: Sized + 'static {
    /// The registers of the lanes. A unit has as many lanes as one of them has bytes.
    type Lanes: Register;
    /// 32 bytes: the words of the eight tiles of a stripe.
    type Stripe: Register;
    /// 16 bytes: the words of four tiles.
    type Words: Register;
    /// How the lanes do what takes a shift of its own in each of them.
    type Way: Way<Self>;
    const LANES: usize = <Self::Lanes as Register>::BYTES;
    /// Once nothing is left to start and so few blocks are in flight, `single` ends them. A round of the two units takes the time of some
    /// thirty decisions made one by one, however few it brings. Measured in December 2026 by lists of 32 to 512 blocks at three sizes: with
    /// 32 lanes, the same time from 24 to 40, within 2 %; with 16, 24 are the best or within 2 % of it, but for lists of 48 blocks of 190
    /// bytes, which would rather have 32 (5 %).
    const LAST: usize = if Self::LANES > 16 { 32 } else { 24 };

    /// Whether [`Kind::together`] and [`Kind::apart`] are operations like the others. If not, nothing asks for them.
    const PEXT: bool = false;
    /// The bits of `bits` that are at the ones of `places`, side by side from the lowest place on.
    ///
    /// # Safety
    /// This processor is one of them. That holds for the next two as well.
    #[inline(always)]
    unsafe fn together(_bits: u64, _places: u64) -> u64 {
        unreachable!("not without PEXT")
    }
    /// And back: the lowest bits of `bits`, each at one of the ones of `places`.
    #[inline(always)]
    unsafe fn apart(_bits: u64, _places: u64) -> u64 {
        unreachable!("not without PEXT")
    }

    /// Whether [`Kind::ones`] and [`Kind::nth`] take less than to take the ones off a word one after the other. If not, nothing asks for
    /// them.
    const COUNTS: bool = false;
    /// By byte of a word: how many ones there are in it and in those below it.
    ///
    /// # Safety
    /// This processor is one of them. That holds for the next one as well.
    #[inline(always)]
    unsafe fn ones(_word: u64) -> u64 {
        unreachable!("not without COUNTS")
    }
    /// The one of `word` that has `n` others below it, or zero. `ones` are those of the word.
    #[inline(always)]
    unsafe fn nth(_word: u64, _ones: u64, _n: u32) -> u64 {
        unreachable!("not without COUNTS")
    }

    /// Whether this processor is one of them.
    fn is_here() -> bool;
    /// Does `work`, compiled for them. That holds for what is compiled into `work` as well (`#[inline(always)]`), but not for the functions
    /// that it calls: those that use registers begin with a `with` of their own.
    unsafe fn with<T>(work: impl FnMut() -> T) -> T;
}

/// A register, and its operations.
///
/// Only a processor that has the instructions of a kind of register may have one. Whoever makes one out of something else promises that:
/// hence nothing is asked for the operations between registers.
///
/// They are for what is done inside [`Kind::with`]: elsewhere each of them would be a call.
///
/// # Safety
/// It is [`Register::BYTES`] bytes in memory, in their order, and any bytes are one.
pub unsafe trait Register: Copy + 'static + BitAnd<Output = Self> + BitOr<Output = Self> + BitXor<Output = Self> {
    /// 16 or 32.
    const BYTES: usize;
    /// Whether [`Register::all_8`] of a number that is known makes a register out of nothing, in an operation: nobody then reads one that
    /// is ready (`Look::byte`).
    const MADE: bool = false;

    // Registers out of something else.

    /// # Safety
    /// The processor has the instructions. That holds for all those that follow; and here, all the bytes of a register may be read.
    unsafe fn read(from: *const u8) -> Self;
    /// 16 bytes for each side. (A register of one side has the first ones.)
    ///
    /// # Safety
    /// They may be read.
    unsafe fn read_sides(first: *const u8, second: *const u8) -> Self;
    /// The same 16 bytes on each side; the same four words.
    unsafe fn sides(bytes: &[u8; 16]) -> Self;
    unsafe fn words(words: [u32; 4]) -> Self;
    unsafe fn zero() -> Self;
    unsafe fn all_8(byte: u8) -> Self;
    unsafe fn all_16(half: u16) -> Self;
    unsafe fn all_32(word: u32) -> Self;
    unsafe fn all_64(pair: u64) -> Self;

    // And back.

    /// # Safety
    /// The bytes of a register may be written there.
    unsafe fn write(self, to: *mut u8);
    /// # Safety
    /// 16 bytes may be written in each place.
    unsafe fn write_sides(self, first: *mut u8, second: *mut u8);
    /// The two pairs of words of the first side.
    fn pairs(self) -> [u64; 2];
    /// The words at the places that `self` tells, halves that count bytes from `from`: for the first four on each side, then for the
    /// others.
    ///
    /// # Safety
    /// They may be read.
    unsafe fn words_at(self, from: *const u8) -> [Self; 2];
    /// The same register, that the compiler knows nothing of any more: it would make several operations of the one that follows.
    fn hidden(self) -> Self;

    // Bits.

    /// The bits that `others` does not have.
    fn without(self, others: Self) -> Self;
    /// The bits of `other` where `mask` has ones, and those of `self` elsewhere.
    #[inline(always)]
    fn or_where(self, mask: Self, other: Self) -> Self {
        self.without(mask) | mask & other
    }
    fn is_zero(self) -> bool;
    /// Whether a bit is in both.
    fn meets(self, other: Self) -> bool;
    /// The top bit of each byte.
    fn tops_8(self) -> u32;
    /// The same for the bytes of all lanes, in the order of the lanes (`unit::byte_of`).
    fn tops_of_lanes(self) -> u32;
    /// The words that are zero, a bit each.
    fn zeros_32(self) -> u32;
    fn up_32<const N: i32>(self) -> Self;
    fn up_64<const N: i32>(self) -> Self;
    fn down_16<const N: i32>(self) -> Self;
    fn down_32<const N: i32>(self) -> Self;
    fn down_64<const N: i32>(self) -> Self;
    /// The sign comes in at the top.
    fn down_signed_16<const N: i32>(self) -> Self;
    /// By 64, nothing is left.
    fn up_64_by(self, count: u32) -> Self;
    fn down_64_by(self, count: u32) -> Self;

    // Numbers.

    fn add_8(self, other: Self) -> Self;
    fn add_16(self, other: Self) -> Self;
    fn add_32(self, other: Self) -> Self;
    fn sub_8(self, other: Self) -> Self;
    fn sub_16(self, other: Self) -> Self;
    fn sub_32(self, other: Self) -> Self;
    /// The sum, or 255.
    fn add_capped_8(self, other: Self) -> Self;
    /// The sum of signed bytes, or the nearest one to it.
    fn add_signed_capped_8(self, other: Self) -> Self;
    /// Half of the sum and one more, in full.
    fn mean_8(self, other: Self) -> Self;
    /// The low half of the product, then the high one.
    fn mul_16(self, other: Self) -> Self;
    fn mul_top_16(self, other: Self) -> Self;
    /// The product of signed halves that have 15 bits after the point, to the nearest. Never -1 times -1, which has none: the instructions
    /// of ARM give the nearest number, those of x86-64 go round.
    fn mul_fraction_16(self, other: Self) -> Self;
    fn mul_32(self, other: Self) -> Self;
    fn max_8(self, other: Self) -> Self;
    fn max_16(self, other: Self) -> Self;
    fn min_16(self, other: Self) -> Self;
    fn min_32(self, other: Self) -> Self;
    /// All ones where it is so.
    fn is_8(self, other: Self) -> Self;
    fn is_16(self, other: Self) -> Self;
    fn is_32(self, other: Self) -> Self;
    /// Of signed bytes.
    fn is_above_8(self, other: Self) -> Self;
    /// All ones where it has the bit that is alone in each byte of `bit`.
    #[inline(always)]
    fn has_8(self, bit: Self) -> Self {
        (self & bit).is_8(bit)
    }
    /// What it has where `other` is not zero, and zero elsewhere. No byte of `other` has its top bit set.
    fn where_some_8(self, other: Self) -> Self;

    // Order.

    /// The bytes of `self` at some places: the low four bits of each of these, and zero where its top bit is set.
    fn look_up(self, places: Self) -> Self;
    /// The same at places that are all below 16, or have their top bit set.
    #[inline(always)]
    fn pick(self, places: Self) -> Self {
        self.look_up(places)
    }
    /// The first bytes of both, in turn; then the last ones. The same for halves, words, pairs of words.
    fn zip_low_8(self, other: Self) -> Self;
    fn zip_high_8(self, other: Self) -> Self;
    fn zip_low_16(self, other: Self) -> Self;
    fn zip_high_16(self, other: Self) -> Self;
    fn zip_low_32(self, other: Self) -> Self;
    fn zip_high_32(self, other: Self) -> Self;
    fn zip_low_64(self, other: Self) -> Self;
    fn zip_high_64(self, other: Self) -> Self;
    /// The numbers of `self`, then those of `other`, in half the room. They are signed, and what does not fit becomes the nearest that
    /// does.
    fn pack_32(self, other: Self) -> Self;
    fn pack_16(self, other: Self) -> Self;
    /// A byte for each word, in the order of [`Register::pack_16`], that has its top bit; the others may be anything.
    #[inline(always)]
    fn tops_of_words([a, b, c, d]: [Self; 4]) -> Self {
        a.pack_32(b).pack_16(c.pack_32(d))
    }
    /// All words but the last, after the last one of `before`; all but the first, before the first one of `after`. Across the sides.
    fn after_word(self, before: Self) -> Self;
    fn before_word(self, after: Self) -> Self;
    /// The first pair of each side of `self`, then those of `other`.
    fn first_pairs(self, other: Self) -> Self;

    // What each processor has its own way for.

    /// What these ways look up.
    type Own: Copy;
    /// # Safety
    /// The processor has the instructions.
    unsafe fn own() -> Self::Own;
    /// Both moved up by as many places as it takes for their sum to reach bit 30: it has at most 16 bits from its highest one on, is not
    /// zero, and has nothing above that bit. The third one is for [`Register::raised_by`].
    fn raise(self, other: Self, own: &Self::Own) -> [Self; 3];
    /// How many places that was for each word, a byte each, in the order of [`Register::pack_16`].
    fn raised_by(raised: [Self; 4], own: &Self::Own) -> Self;
    /// In the first side: the second word of each pair, right above the bits of its first word. Those are so many, 32 at most, with nothing
    /// above them; and if there is none, the second word is zero.
    fn closed_up(self, first: [u32; 2]) -> [u64; 2];
}

/// What the lanes ask for as well where the windows of their samples are words (`way::by_words`): everywhere but on ARM processors.
#[cfg(any(target_arch = "x86_64", test))]
pub trait ForWords: Register {
    /// The sign comes in at the top.
    fn down_signed_32<const N: i32>(self) -> Self;
    /// In each half, twice its low byte and its high one. `weights` is 0102, in hexadecimal, all over.
    fn weigh(self, weights: Self) -> Self;
    /// The first pair of `self` and the second one of `other`.
    fn first_then_second(self, other: Self) -> Self;
    /// Like [`Register::pack_32`] and [`Register::pack_16`]: signed numbers, and the nearest one that has no sign.
    fn pack_unsigned_32(self, other: Self) -> Self;
    fn pack_unsigned_16(self, other: Self) -> Self;
    /// Where the only bit of each word is, a byte each, in the order of [`Register::pack_16`]. For a word without any: an odd byte whose
    /// top bit is set.
    fn places(words: [Self; 4], own: &Self::Own) -> Self;
}

/// A closure as it is. Those that use registers need `#[inline(always)]`, which may stand before an argument, but not behind the sign of a
/// `let`. Without it, the compiler counts a call for each operation, finds the closure long, and leaves it outside [`Kind::with`].
#[inline(always)]
pub fn inlined<F>(closure: F) -> F {
    closure
}

/// The number at `place` in some registers, seen as numbers of that type. (Those of the tests are plain bytes, which may lie anywhere.)
///
/// # Safety
/// They have that place; `T` is an integer.
#[inline(always)]
pub unsafe fn get<T: Copy, R: Register, const N: usize>(registers: &[R; N], place: usize) -> T {
    debug_assert!((place + 1) * size_of::<T>() <= N * R::BYTES);
    // SAFETY: asked of the caller; any bytes are an integer.
    unsafe { registers.as_ptr().cast::<T>().add(place).read_unaligned() }
}
/// # Safety
/// That of [`get`].
#[inline(always)]
pub unsafe fn set<T: Copy, R: Register, const N: usize>(registers: &mut [R; N], place: usize, number: T) {
    debug_assert!((place + 1) * size_of::<T>() <= N * R::BYTES);
    // SAFETY: asked of the caller.
    unsafe { registers.as_mut_ptr().cast::<T>().add(place).write_unaligned(number) }
}
