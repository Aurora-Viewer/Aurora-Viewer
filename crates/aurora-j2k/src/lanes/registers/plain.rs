//! The operations of the registers written out, for the tests: they say what each of them does, and the other registers are held to it. The
//! whole machine runs on them as well, on any processor that has lanes.

use super::{ForWords, Kind, Register};
use crate::lanes::way::ByBytes;
use std::ops::{BitAnd, BitOr, BitXor};

/// `N` bytes, 16 or 32. As a [`Kind`], the lanes made of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Plain<const N: usize>(pub [u8; N]);

impl<const N: usize> Kind for Plain<N> {
    type Lanes = Plain<N>;
    type Stripe = Plain<32>;
    type Words = Plain<16>;
    type Way = ByBytes;
    fn is_here() -> bool {
        true
    }
    unsafe fn with<T>(mut work: impl FnMut() -> T) -> T {
        work()
    }
}

/// The unsigned integer that is `SIZE` bytes, from byte `at` on.
fn number<const SIZE: usize>(bytes: &[u8], at: usize) -> u64 {
    let mut all = [0; 8];
    all[..SIZE].copy_from_slice(&bytes[at..][..SIZE]);
    u64::from_le_bytes(all)
}
/// The nearest number to `signed` from `least` to `most`.
fn capped(signed: i64, least: i64, most: i64) -> u64 {
    signed.clamp(least, most) as u64
}
const SIGNED_16: (i64, i64) = (i16::MIN as i64, i16::MAX as i64);
const SIGNED_8: (i64, i64) = (i8::MIN as i64, i8::MAX as i64);

impl<const N: usize> Plain<N> {
    /// Each number of `SIZE` bytes, out of those of `self` and of `other` at the same place.
    fn each<const SIZE: usize>(self, other: Self, of: impl Fn(u64, u64) -> u64) -> Self {
        let mut out = self.0;
        for (i, out) in out.as_chunks_mut::<SIZE>().0.iter_mut().enumerate() {
            let sum = of(number::<SIZE>(&self.0, SIZE * i), number::<SIZE>(&other.0, SIZE * i));
            out.copy_from_slice(&sum.to_le_bytes()[..SIZE]);
        }
        Plain(out)
    }
    fn every<const SIZE: usize>(self, of: impl Fn(u64) -> u64) -> Self {
        self.each::<SIZE>(self, |a, _| of(a))
    }
    /// The numbers of `SIZE` bytes of each side of both, `self` first, in the order that `place` tells.
    fn order<const SIZE: usize>(self, other: Self, place: impl Fn(usize) -> usize) -> Self {
        let mut out = self.0;
        for (i, out) in out.as_chunks_mut::<SIZE>().0.iter_mut().enumerate() {
            let side = 16 * (SIZE * i / 16);
            let from = SIZE * place(i % (16 / SIZE));
            let bytes = if from < 16 { &self.0 } else { &other.0 };
            out.copy_from_slice(&bytes[side + from % 16..][..SIZE]);
        }
        Plain(out)
    }
    /// The signed numbers of `SIZE` bytes of both, `self` first on each side, in half the room.
    fn pack<const SIZE: usize>(self, other: Self, (least, most): (i64, i64)) -> Self {
        let mut out = self.0;
        for (i, out) in out.chunks_exact_mut(SIZE / 2).enumerate() {
            let (side, i) = (i / (32 / SIZE), i % (32 / SIZE));
            let bytes = if i < 16 / SIZE { &self.0 } else { &other.0 };
            let wide = signed::<SIZE>(number::<SIZE>(bytes, 16 * side + SIZE * (i % (16 / SIZE))));
            out.copy_from_slice(&capped(wide, least, most).to_le_bytes()[..SIZE / 2]);
        }
        Plain(out)
    }
}
fn signed<const SIZE: usize>(number: u64) -> i64 {
    let up = 64 - 8 * SIZE;
    (number << up) as i64 >> up
}

macro_rules! bits {
    ($($trait:ident $name:ident $sign:tt)*) => { $(
        impl<const N: usize> $trait for Plain<N> {
            type Output = Self;
            fn $name(self, other: Self) -> Self {
                self.each::<1>(other, |a, b| a $sign b)
            }
        }
    )* };
}
bits! { BitAnd bitand & BitOr bitor | BitXor bitxor ^ }

/// Operations on the numbers of so many bytes at the same place.
macro_rules! each {
    ($($name:ident $size:literal |$a:ident, $b:ident| $sum:expr;)*) => { $(
        fn $name(self, other: Self) -> Self {
            self.each::<$size>(other, |$a, $b| $sum)
        }
    )* };
}
macro_rules! shifts {
    ($($name:ident $size:literal |$a:ident, $n:ident| $shifted:expr;)*) => { $(
        fn $name<const BY: i32>(self) -> Self {
            self.every::<$size>(|$a| { let $n = BY as u32; $shifted })
        }
    )* };
}
/// Those that make a register out of a number.
macro_rules! all {
    ($($name:ident $number:ty;)*) => { $(
        unsafe fn $name(number: $number) -> Self {
            Plain([0; N]).every::<{ size_of::<$number>() }>(|_| number.into())
        }
    )* };
}
fn mask(yes: bool) -> u64 {
    if yes { !0 } else { 0 }
}

// SAFETY: bytes.
unsafe impl<const N: usize> Register for Plain<N> {
    const BYTES: usize = N;

    unsafe fn read(from: *const u8) -> Self {
        // SAFETY: asked of the caller.
        unsafe { from.cast::<Self>().read() }
    }
    unsafe fn read_sides(first: *const u8, second: *const u8) -> Self {
        let mut out = [0; N];
        for (side, from) in out.as_chunks_mut::<16>().0.iter_mut().zip([first, second]) {
            // SAFETY: asked of the caller.
            *side = unsafe { from.cast::<[u8; 16]>().read() };
        }
        Plain(out)
    }
    unsafe fn sides(bytes: &[u8; 16]) -> Self {
        // SAFETY: 16 bytes.
        unsafe { Self::read_sides(bytes.as_ptr(), bytes.as_ptr()) }
    }
    unsafe fn words(words: [u32; 4]) -> Self {
        let bytes = words.map(u32::to_le_bytes);
        // SAFETY: 16 bytes.
        unsafe { Self::read_sides(bytes.as_ptr().cast(), bytes.as_ptr().cast()) }
    }
    unsafe fn zero() -> Self {
        Plain([0; N])
    }
    all! { all_8 u8; all_16 u16; all_32 u32; all_64 u64; }

    unsafe fn write(self, to: *mut u8) {
        // SAFETY: asked of the caller.
        unsafe { to.cast::<Self>().write(self) }
    }
    unsafe fn write_sides(self, first: *mut u8, second: *mut u8) {
        for (side, to) in self.0.as_chunks::<16>().0.iter().zip([first, second]) {
            // SAFETY: asked of the caller.
            unsafe { to.cast::<[u8; 16]>().write(*side) }
        }
    }
    fn pairs(self) -> [u64; 2] {
        [number::<8>(&self.0, 0), number::<8>(&self.0, 8)]
    }
    unsafe fn words_at(self, from: *const u8) -> [Self; 2] {
        [0, 1].map(|half| {
            let mut out = [0; N];
            for (i, word) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let place = 16 * (i / 4) + 8 * half + 2 * (i % 4);
                // SAFETY: asked of the caller.
                *word = unsafe { from.add(number::<2>(&self.0, place) as usize).cast::<[u8; 4]>().read() };
            }
            Plain(out)
        })
    }
    fn hidden(self) -> Self {
        self
    }

    fn is_zero(self) -> bool {
        self.0 == [0; N]
    }
    fn meets(self, other: Self) -> bool {
        !(self & other).is_zero()
    }
    fn tops_8(self) -> u32 {
        (0..N).fold(0, |all, i| all | u32::from(self.0[i] >> 7) << i)
    }
    fn tops_of_lanes(self) -> u32 {
        (0..N).fold(0, |all, lane| {
            all | u32::from(self.0[crate::lanes::unit::byte_of(N, lane)] >> 7) << lane
        })
    }
    fn zeros_32(self) -> u32 {
        let words = self.0.as_chunks::<4>().0.iter().enumerate();
        words.fold(0, |all, (i, word)| all | u32::from(*word == [0; 4]) << i)
    }
    shifts! {
        up_32 4 |a, n| a << n;
        up_64 8 |a, n| a << n;
        down_16 2 |a, n| a >> n;
        down_32 4 |a, n| a >> n;
        down_64 8 |a, n| a >> n;
        down_signed_16 2 |a, n| (signed::<2>(a) >> n) as u64;
    }
    fn up_64_by(self, count: u32) -> Self {
        self.every::<8>(|a| a.checked_shl(count).unwrap_or(0))
    }
    fn down_64_by(self, count: u32) -> Self {
        self.every::<8>(|a| a.checked_shr(count).unwrap_or(0))
    }

    each! {
        without 1 |a, b| a & !b;
        add_8 1 |a, b| a.wrapping_add(b);
        add_16 2 |a, b| a.wrapping_add(b);
        add_32 4 |a, b| a.wrapping_add(b);
        sub_8 1 |a, b| a.wrapping_sub(b);
        sub_16 2 |a, b| a.wrapping_sub(b);
        sub_32 4 |a, b| a.wrapping_sub(b);
        add_capped_8 1 |a, b| (a + b).min(255);
        add_signed_capped_8 1 |a, b| capped(signed::<1>(a) + signed::<1>(b), SIGNED_8.0, SIGNED_8.1);
        mean_8 1 |a, b| (a + b).div_ceil(2);
        mul_16 2 |a, b| a * b;
        mul_top_16 2 |a, b| (a * b) >> 16;
        mul_fraction_16 2 |a, b| ((signed::<2>(a) * signed::<2>(b) + (1 << 14)) >> 15) as u64;
        mul_32 4 |a, b| a * b;
        max_8 1 |a, b| a.max(b);
        max_16 2 |a, b| a.max(b);
        min_16 2 |a, b| a.min(b);
        min_32 4 |a, b| a.min(b);
        is_8 1 |a, b| mask(a == b);
        is_16 2 |a, b| mask(a == b);
        is_32 4 |a, b| mask(a == b);
        is_above_8 1 |a, b| mask(signed::<1>(a) > signed::<1>(b));
        where_some_8 1 |a, b| if b == 0 { 0 } else { a };
    }

    fn look_up(self, places: Self) -> Self {
        let mut out = [0; N];
        for (i, out) in out.iter_mut().enumerate() {
            let place = places.0[i];
            *out = if place > 127 {
                0
            } else {
                self.0[i / 16 * 16 + usize::from(place % 16)]
            };
        }
        Plain(out)
    }
    fn zip_low_8(self, other: Self) -> Self {
        self.order::<1>(other, |i| i / 2 + i % 2 * 16)
    }
    fn zip_high_8(self, other: Self) -> Self {
        self.order::<1>(other, |i| 8 + i / 2 + i % 2 * 16)
    }
    fn zip_low_16(self, other: Self) -> Self {
        self.order::<2>(other, |i| i / 2 + i % 2 * 8)
    }
    fn zip_high_16(self, other: Self) -> Self {
        self.order::<2>(other, |i| 4 + i / 2 + i % 2 * 8)
    }
    fn zip_low_32(self, other: Self) -> Self {
        self.order::<4>(other, |i| i / 2 + i % 2 * 4)
    }
    fn zip_high_32(self, other: Self) -> Self {
        self.order::<4>(other, |i| 2 + i / 2 + i % 2 * 4)
    }
    fn zip_low_64(self, other: Self) -> Self {
        self.order::<8>(other, |i| [0, 2][i])
    }
    fn zip_high_64(self, other: Self) -> Self {
        self.order::<8>(other, |i| [1, 3][i])
    }
    fn pack_32(self, other: Self) -> Self {
        self.pack::<4>(other, SIGNED_16)
    }
    fn pack_16(self, other: Self) -> Self {
        self.pack::<2>(other, SIGNED_8)
    }
    fn after_word(self, before: Self) -> Self {
        let mut out = self.0;
        out.copy_within(..N - 4, 4);
        out[..4].copy_from_slice(&before.0[N - 4..]);
        Plain(out)
    }
    fn before_word(self, after: Self) -> Self {
        let mut out = self.0;
        out.copy_within(4.., 0);
        out[N - 4..].copy_from_slice(&after.0[..4]);
        Plain(out)
    }
    fn first_pairs(self, other: Self) -> Self {
        let mut out = self.0;
        for (i, out) in out.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let sides = N / 16;
            let bytes = if i < sides { &self.0 } else { &other.0 };
            out.copy_from_slice(&bytes[16 * (i % sides)..][..8]);
        }
        Plain(out)
    }

    type Own = ();
    unsafe fn own() {}
    fn raise(self, other: Self, _own: &()) -> [Self; 3] {
        let count = self.add_32(other).every::<4>(|sum| {
            assert!(sum != 0 && sum < 1 << 31, "{sum:x} is not to be raised");
            u64::from(sum.leading_zeros() - 33)
        });
        let up = |register: Self| register.each::<4>(count, |a, n| a << n);
        [up(self), up(other), count]
    }
    fn raised_by([a, b, c, d]: [Self; 4], _own: &()) -> Self {
        a.pack_32(b).pack_16(c.pack_32(d))
    }
    fn closed_up(self, first: [u32; 2]) -> [u64; 2] {
        let pairs = self.pairs();
        [0, 1].map(|i| {
            let (low, high) = (pairs[i] & 0xFFFF_FFFF, pairs[i] >> 32);
            assert!(
                low >> first[i] == 0 && (first[i] > 0 || high == 0),
                "{:x} after {} bits",
                pairs[i],
                first[i]
            );
            low | high << first[i]
        })
    }
}

impl<const N: usize> ForWords for Plain<N> {
    shifts! { down_signed_32 4 |a, n| (signed::<4>(a) >> n) as u64; }
    each! { weigh 2 |a, _weights| 2 * (a & 0xFF) + (a >> 8); }
    fn first_then_second(self, other: Self) -> Self {
        self.order::<8>(other, |i| [0, 3][i])
    }
    fn pack_unsigned_32(self, other: Self) -> Self {
        self.pack::<4>(other, (0, 0xFFFF))
    }
    fn pack_unsigned_16(self, other: Self) -> Self {
        self.pack::<2>(other, (0, 0xFF))
    }
    fn places(words: [Self; 4], _own: &()) -> Self {
        let place = |word: Self| word.every::<4>(|bit| if bit == 0 { 0x81 } else { bit.trailing_zeros().into() });
        let [a, b, c, d] = words.map(place);
        a.pack_32(b).pack_unsigned_16(c.pack_32(d))
    }
}
