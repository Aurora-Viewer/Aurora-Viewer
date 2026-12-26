//! Every operation of every kind of vector, against the plain one of the same size of numbers.

use super::*;
use crate::bands::lifting::Scale;
use crate::witness::blocks::Dice;

/// What a type is given: two vectors, coefficients of two rows and of the eight columns before them, a factor, a scale.
struct Given<Number> {
    numbers: [[Number; 16]; 2],
    coefficients: [[i16; 16]; 2],
    choice: Choice,
    factor: i32,
    scale: Scale,
}

/// All that the operations make of it.
///
/// # Safety
/// The processor has what `V` is named after.
unsafe fn made_by<V: Vector>(given: &Given<V::Number>) -> (Vec<V::Number>, [i16; 16], i32) {
    let mut made = Vec::new();
    // SAFETY: the caller's word; every pointer is that of an array of that size.
    unsafe {
        let mut keep = |vector: V| {
            let mut numbers = [V::Number::default(); 16];
            vector.store(numbers.as_mut_ptr());
            made.extend(numbers);
        };
        let [first, second] = given.numbers.each_ref().map(|numbers| V::load(numbers.as_ptr()));
        for vector in [
            first.add(second),
            first.sub(second),
            first.saturating_add(second),
            first.saturating_sub(second),
        ] {
            keep(vector);
        }
        keep(first.times(V::splat(given.factor)));
        keep(first.halved());
        keep(first.one_later(second));
        // (one number of each half counts)
        keep(V::splat(0).one_later(first.to_last::<2>()));
        keep(V::splat(0).one_later(first.to_last::<4>()));
        let (left, right) = first.by_turns(second);
        keep(left);
        keep(right);

        let [before, own] = given
            .coefficients
            .each_ref()
            .map(|two| [two.as_ptr(), two.as_ptr().wrapping_add(8)]);
        let rows = V::load_rows(own[0], own[1]);
        keep(rows);
        keep(V::load_chosen(before, own, &given.choice));
        keep(rows.scaled(V::splat(given.scale.whole), V::splat(given.scale.part)));

        let mut rows = [[V::Number::default(); 8]; 2];
        let [to_first, to_second] = rows.each_mut().map(|row| row.as_mut_ptr());
        first.store_rows(to_first, to_second);
        made.extend(rows.as_flattened());
        let mut samples = [0; 16];
        first.store_samples(samples.as_mut_ptr());
        (made, samples, V::splat(0).peak(first).peak(second).largest())
    }
}

/// Numbers up to `most`, many of them at the ends or around zero.
fn number(dice: &mut Dice, most: i32) -> i32 {
    let near = dice.below(4) as i32;
    let value = match dice.below(4) {
        0 => most - near,
        1 => near,
        _ => dice.below(most as usize + 1) as i32,
    };
    if dice.one_in(2) { value } else { -value }
}

fn given<Number>(dice: &mut Dice, most: i32, of: impl Fn(i32) -> Number) -> Given<Number> {
    // any place among sixteen bytes, by twos, on one side or the other; or none
    let mut choice = [[128; 16]; 2];
    for lane in (0..8).filter(|lane| lane % 5 != 4) {
        let (side, place) = (dice.below(2), 2 * dice.below(8) as u8);
        (choice[side][2 * lane], choice[side][2 * lane + 1]) = (place, place + 1);
    }
    let units = 0.0005 * 1.37_f64.powi(dice.below(110) as i32) * (1.0 + dice.below(1000) as f64 / 1000.0);
    Given {
        numbers: [0; 2].map(|_| [0; 16].map(|_| of(number(dice, most)))),
        coefficients: [0; 2].map(|_| [0; 16].map(|_| number(dice, 32767) as i16)),
        choice,
        factor: number(dice, 32767),
        scale: Scale::new(units),
    }
}

#[test]
fn every_kind_of_vector_gives_the_same_numbers() {
    let mut dice = Dice::new(31);
    for _ in 0..3000 {
        // (-32768 has no opposite in 16 bits)
        let short = given(&mut dice, 32768, |number| number.clamp(-32768, 32767) as i16);
        // the sums of the wavelets stay below that in 32 bits
        let wide = given(&mut dice, 1 << 26, |number| number);
        // SAFETY: plain Rust; and the others when the processor has what they are named after.
        unsafe {
            let (right, right_wide) = (made_by::<Portable>(&short), made_by::<Wide>(&wide));
            assert_eq!(made_by::<Neon>(&short), right);
            assert_eq!(made_by::<WideNeon>(&wide), right_wide, "{:?}, {}", wide.scale, wide.factor);
            #[cfg(target_arch = "x86_64")]
            {
                if is_x86_feature_detected!("sse4.1") {
                    assert_eq!(made_by::<Sse41>(&short), right);
                    assert_eq!(made_by::<WideSse41>(&wide), right_wide, "{:?}, {}", wide.scale, wide.factor);
                }
                if is_x86_feature_detected!("avx2") {
                    assert_eq!(made_by::<Avx2>(&short), right);
                    assert_eq!(made_by::<WideAvx2>(&wide), right_wide, "{:?}, {}", wide.scale, wide.factor);
                }
            }
        }
    }
}
