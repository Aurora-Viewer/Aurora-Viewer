//! What windows of words ask for ([`ForWords`]), held to what `plain` says of it.

use super::*;
use crate::lanes::registers::plain::Plain;
use crate::lanes::registers::tests::{bytes, plain, register};
use crate::witness::blocks::Dice;

/// # Safety
/// The processor has the instructions of these registers.
unsafe fn try_register<R: ForWords, const N: usize>(name: &str) {
    let mut dice = Dice::new(12);
    for _ in 0..400 {
        let [a, b] = [0; 2].map(|_| Plain::<N>(bytes(&mut dice)));
        // SAFETY: asked of the caller.
        unsafe {
            let weights = Plain::<N>::all_16(0x0102);
            macro_rules! same {
                ($($operation:ident $(::<$count:literal>)? ($($other:expr)?);)*) => { $(
                    assert_eq!(
                        plain::<R, N>(register::<R, N>(a).$operation$(::<$count>)?($(register::<R, N>($other))?)),
                        a.$operation$(::<$count>)?($($other)?),
                        "{name}, {}: {a:02X?} and {b:02X?}",
                        stringify!($operation)
                    );
                )* };
            }
            same! {
                down_signed_32::<1>();
                down_signed_32::<16>();
                down_signed_32::<31>();
                weigh(weights);
                first_then_second(b);
                pack_unsigned_32(b);
                pack_unsigned_16(b);
            }

            // a word that has one bit, or none
            let one = |dice: &mut Dice| Plain::<N>(bytes(dice)).every_word(|word| if word % 9 == 0 { 0 } else { 1 << (word % 32) });
            let four = [0; 4].map(|_| one(&mut dice));
            let right = Plain::places(four, &());
            let found = plain::<R, N>(R::places(four.map(|four| register(four)), &R::own()));
            for (found, right) in found.0.into_iter().zip(right.0) {
                assert!(
                    found == right || found > 128 && right > 128 && found % 2 == 1,
                    "{name}: {found} for the place {right}"
                );
            }
        }
    }
}

#[test]
fn the_registers_of_these_processors_do_what_the_plain_ones_do_for_windows_of_words() {
    // SAFETY: this processor is one of them.
    unsafe {
        if Sse41::is_here() {
            try_register::<X16, 16>("16 bytes");
        }
        if Avx2::<false>::is_here() {
            try_register::<X32, 32>("32 bytes");
        }
    }
}
