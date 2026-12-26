//! Every operation of every register, held to what `plain` says of it.

use super::pair::Pair;
use super::plain::Plain;
use super::{Kind, Register, get, set};
use crate::lanes::tests::for_every_kind;
use crate::witness::blocks::Dice;
use std::ops::{BitAnd, BitOr, BitXor};

/// Bytes where nothing is rare: the values at the ends of what a byte, a half or a word holds come as often as the others.
pub fn bytes<const N: usize>(dice: &mut Dice) -> [u8; N] {
    let mut bytes = [0; N];
    let ends = dice.one_in(2);
    for byte in &mut bytes {
        *byte = if ends {
            dice.of(&[0, 1, 0x7F, 0x80, 0xFF])
        } else {
            dice.bits() as u8
        };
    }
    bytes
}

/// # Safety
/// The processor has the instructions of these registers. That holds for all that follow.
pub unsafe fn register<R: Register, const N: usize>(Plain(bytes): Plain<N>) -> R {
    assert_eq!(N, R::BYTES);
    // SAFETY: asked of the caller; so many bytes.
    unsafe { R::read(bytes.as_ptr()) }
}
pub unsafe fn plain<R: Register, const N: usize>(register: R) -> Plain<N> {
    assert_eq!(N, R::BYTES);
    let mut bytes = [0; N];
    // SAFETY: so many bytes.
    unsafe { register.write(bytes.as_mut_ptr()) };
    Plain(bytes)
}

unsafe fn try_register<R: Register, const N: usize>(name: &str) {
    let mut dice = Dice::new(11);
    for _ in 0..400 {
        let [a, b, c, d] = [0; 4].map(|_| Plain::<N>(bytes(&mut dice)));
        let number = dice.bits();
        // SAFETY: asked of the caller.
        unsafe {
            /// What some operation gives, by the registers and by the plain ones.
            macro_rules! same {
                ($operation:ident($($more:expr),*)) => {{
                    let right = a.$operation($($more),*);
                    same!($operation, register::<R, N>(a).$operation($($more),*), right)
                }};
                ($operation:ident, $found:expr, $right:expr) => {
                    assert_eq!(plain::<R, N>($found), $right, "{name}, {}: {a:02X?} and {b:02X?}", stringify!($operation))
                };
            }
            macro_rules! of_two {
                ($($operation:ident)*) => { $(
                    same!($operation, register::<R, N>(a).$operation(register(b)), a.$operation(b));
                )* };
            }
            macro_rules! shifts {
                ($($operation:ident: $($count:literal)*;)*) => { $( $(
                    same!($operation, register::<R, N>(a).$operation::<$count>(), a.$operation::<$count>());
                )* )* };
            }
            macro_rules! numbers {
                ($($operation:ident $($found:expr)?;)*) => { $(
                    assert_eq!(register::<R, N>(a).$operation($(register($found))?), a.$operation($($found)?), "{name}, {}: {a:02X?} and {b:02X?}", stringify!($operation));
                )* };
            }
            macro_rules! all {
                ($($operation:ident)*) => { $(
                    same!($operation, R::$operation(number as _), Plain::$operation(number as _));
                )* };
            }
            of_two! {
                bitand bitor bitxor without
                add_8 add_16 add_32 sub_8 sub_16 sub_32 add_capped_8 add_signed_capped_8 mean_8
                mul_16 mul_top_16 mul_32
                max_8 max_16 min_16 min_32
                is_8 is_16 is_32 is_above_8
                look_up zip_low_8 zip_high_8 zip_low_16 zip_high_16 zip_low_32 zip_high_32 zip_low_64 zip_high_64
                pack_32 pack_16
                after_word before_word first_pairs
            }
            // (-32768 is not to come twice)
            let odd = b | Plain::all_16(1);
            same!(
                mul_fraction_16,
                register::<R, N>(a).mul_fraction_16(register(odd)),
                a.mul_fraction_16(odd)
            );
            shifts! {
                up_32: 1 4 28 31;
                up_64: 1 4 63;
                down_16: 1 4 15;
                down_32: 1 16 31;
                down_64: 1 9 63;
                down_signed_16: 1 15;
            }
            numbers! { is_zero; tops_8; zeros_32; pairs; meets b; }
            all! { all_8 all_16 all_32 all_64 }
            let count = dice.below(65) as u32;
            same!(up_64_by(count));
            same!(down_64_by(count));
            same!(hidden());
            same!(zero, R::zero(), Plain([0; N]));
            // (nothing in common, as often as not)
            let apart = b.without(a);
            assert_eq!(register::<R, N>(a).meets(register(apart)), a.meets(apart), "{name}");

            let low = b & Plain::all_8(0x7F);
            same!(where_some_8, register::<R, N>(a).where_some_8(register(low)), a.where_some_8(low));
            let mask = Plain::<N>(c.0.map(|byte| if byte % 2 == 0 { 0 } else { 0xFF }));
            for mask in [mask, c] {
                same!(
                    or_where,
                    register::<R, N>(a).or_where(register(mask), register(b)),
                    a.or_where(mask, b)
                );
            }
            let bit = Plain::<N>(c.0.map(|byte| 1 << (byte % 8)));
            same!(has_8, register::<R, N>(a).has_8(register(bit)), a.has_8(bit));
            let places = Plain::<N>(b.0.map(|byte| if byte > 127 { byte } else { byte % 16 }));
            same!(pick, register::<R, N>(a).pick(register(places)), a.pick(places));
            let tops = R::tops_of_words([a, b, c, d].map(|plain| register::<R, N>(plain)));
            let tops = register::<R, N>(plain::<R, N>(tops) & Plain::all_8(0x80));
            same!(tops_of_words, tops, Plain::tops_of_words([a, b, c, d]) & Plain::all_8(0x80));

            // memory
            let (first, second) = (bytes::<16>(&mut dice), bytes::<16>(&mut dice));
            let right = Plain::read_sides(first.as_ptr(), second.as_ptr());
            same!(read_sides, R::read_sides(first.as_ptr(), second.as_ptr()), right);
            same!(sides, R::sides(&first), Plain::sides(&first));
            let words = [0; 4].map(|_: u32| dice.bits() as u32);
            same!(words, R::words(words), Plain::words(words));
            let sides = |write: &dyn Fn(*mut u8, *mut u8)| {
                let mut sides = [[0u8; 16]; 2];
                let [first, second] = &mut sides;
                write(first.as_mut_ptr(), second.as_mut_ptr());
                sides
            };
            let right = sides(&|first, second| a.write_sides(first, second));
            assert_eq!(
                sides(&|first, second| register::<R, N>(a).write_sides(first, second)),
                right,
                "{name}"
            );
            let memory: Vec<u8> = (0..1 << 16).step_by(97).map(|i| i as u8).collect();
            let places = b.down_16::<7>();
            let (found, right) = (register::<R, N>(places).words_at(memory.as_ptr()), places.words_at(memory.as_ptr()));
            for (found, right) in found.into_iter().zip(right) {
                same!(words_at, found, right);
            }
            let mut four = [a, b, c, d].map(|plain| register::<R, N>(plain));
            let (place, half) = (dice.below(2 * N), dice.bits() as u16);
            assert_eq!(get::<u16, _, 4>(&four, place), get::<u16, _, 4>(&[a, b, c, d], place), "{name}");
            set(&mut four, place, half);
            let mut right = [a, b, c, d];
            set(&mut right, place, half);
            assert!(four.map(|register| plain::<R, N>(register)) == right, "{name}");

            // two parts of an interval of 16 bits at most, from any place on
            let interval = |dice: &mut Dice| Plain::<N>(bytes(dice)).every_word(|word| (word >> 16 | 1) << (word % 15));
            let sums = [0; 4].map(|_| interval(&mut dice));
            let parts = sums.map(|sum| (sum & Plain(bytes(&mut dice)), sum));
            let (mut found, mut right) = ([R::zero(); 4], [Plain::zero(); 4]);
            for (i, (first, sum)) in parts.into_iter().enumerate() {
                let second = sum.sub_32(first);
                let own = R::own();
                let raised = register::<R, N>(first).raise(register(second), &own);
                let plain_raised = first.raise(second, &());
                same!(raise, raised[0], plain_raised[0]);
                same!(raise, raised[1], plain_raised[1]);
                (found[i], right[i]) = (raised[2], plain_raised[2]);
            }
            same!(raised_by, R::raised_by(found, &R::own()), Plain::raised_by(right, &()));

            let counts = [0; 2].map(|_: u32| dice.below(33) as u32);
            let kept = Plain::<N>(bytes(&mut dice));
            let pair = |i: usize| {
                let (low, high) = (kept.pairs()[i] as u32, kept.pairs()[i] >> 32);
                let low = u64::from(low) & ((1 << counts[i]) - 1);
                if counts[i] == 0 { 0 } else { low | high << 32 }
            };
            let mut closed = kept;
            for i in 0..2 {
                closed.0[8 * i..][..8].copy_from_slice(&pair(i).to_le_bytes());
            }
            assert_eq!(register::<R, N>(closed).closed_up(counts), closed.closed_up(counts), "{name}");
        }
    }
}

impl<const N: usize> Plain<N> {
    pub fn every_word(self, of: impl Fn(u32) -> u32) -> Self {
        let mut out = self;
        for word in out.0.as_chunks_mut::<4>().0 {
            *word = of(u32::from_le_bytes(*word)).to_le_bytes();
        }
        out
    }
}

#[test]
fn every_register_does_what_the_plain_ones_do() {
    fn try_registers<K: Kind>(name: &str) {
        // SAFETY: this processor is one of them.
        unsafe {
            match K::LANES {
                16 => try_register::<K::Lanes, 16>(name),
                _ => try_register::<K::Lanes, 32>(name),
            }
            try_register::<K::Stripe, 32>(name);
            try_register::<K::Words, 16>(name);
            assert_eq!(
                <K::Lanes>::read(&raw const LANES as *const u8).tops_of_lanes(),
                tops(K::LANES),
                "{name}"
            );
        }
    }
    /// The last bytes of the first half of the lanes, and some of the others.
    static LANES: [u8; 32] = {
        let (mut bytes, mut i) = ([0; 32], 0);
        while i < 32 {
            bytes[i] = if i % 3 == 0 || i % 7 == 1 { 0x80 } else { 0x7F };
            i += 1;
        }
        bytes
    };
    fn tops(lanes: usize) -> u32 {
        (0..lanes).fold(0, |all, lane| {
            all | u32::from(LANES[crate::lanes::unit::byte_of(lanes, lane)] >> 7) << lane
        })
    }
    for_every_kind!(try_registers);
    // SAFETY: they are everywhere.
    unsafe { try_register::<Pair<Plain<16>>, 32>("two plain ones") }
}

#[test]
fn the_ones_of_a_word_are_counted_and_found() {
    fn try_words<K: Kind>(name: &str) {
        if !K::COUNTS {
            return;
        }
        let mut dice = Dice::new(13);
        let ends = [0, 1, 1 << 63, u64::MAX, 0xFF, 0xFF << 56, u64::MAX / 255, (u64::MAX / 255) << 7];
        for i in 0..1_000 {
            // many ones, or few
            let mut few = || (0..i % 4).fold(dice.bits(), |word, _| word & dice.bits());
            let word = ends.get(i).copied().unwrap_or_else(&mut few);
            // SAFETY: this processor is one of them.
            unsafe {
                let ones = K::ones(word);
                let right = [0, 1, 2, 3, 4, 5, 6, 7].map(|byte| (word << (56 - 8 * byte)).count_ones() as u8);
                assert_eq!(ones.to_le_bytes(), right, "{name}: {word:X}");
                let mut left = word;
                for n in 0..=64 {
                    assert_eq!(K::nth(word, ones, n), left.isolate_lowest_one(), "{name}: number {n} of {word:X}");
                    left &= left.wrapping_sub(1);
                }
            }
        }
    }
    for_every_kind!(try_words);
}
