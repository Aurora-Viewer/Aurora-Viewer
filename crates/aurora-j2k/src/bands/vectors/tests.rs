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

/// What the operations on bytes make of four vectors of colours and of an alpha each: two rows of pixels, and the smaller ones of both.
///
/// # Safety
/// The processor has what `V` is named after.
unsafe fn pixels_by<V: Pixels>(channels: &[[[i16; 16]; 2]; 4]) -> ([[u8; 64]; 2], [u8; 32]) {
    let (mut rows, mut smaller) = ([[0; 64]; 2], [0; 32]);
    // SAFETY: the caller's word; every pointer is that of an array of that size.
    unsafe {
        let bytes = |[first, second]: &[[i16; 16]; 2]| V::load(first.as_ptr()).to_bytes(V::load(second.as_ptr()));
        let [first, second] = rows.each_mut().map(|row| row.as_mut_ptr());
        V::store_pixels(channels.each_ref().map(bytes), first, second);
        V::halve(first, second, smaller.as_mut_ptr());
    }
    (rows, smaller)
}

/// How many alphas are below 250, how many from 13 to 242, and the smallest one, by the operations, when thirty-two of them come `times`
/// times. All are `others` but the one at `place`.
///
/// # Safety
/// The processor has what `V` is named after.
unsafe fn counted_by<V: Pixels>(place: usize, alpha: i16, others: i16, times: usize) -> ([usize; 2], u8) {
    let mut alphas = [[others; 16]; 2];
    alphas[place / 16][place % 16] = alpha;
    // SAFETY: the caller's word; every pointer is that of an array of that size.
    unsafe {
        let bytes = V::load(alphas[0].as_ptr()).to_bytes(V::load(alphas[1].as_ptr()));
        V::total((0..times).fold(V::nothing_counted(), |counts, _| V::count(bytes, counts)))
    }
}

/// Every kind of vector that has the operations on bytes and that this processor can run: `$work::<kind>($arguments)`, and its name.
macro_rules! by_each_kind {
    ($work:ident($($argument:expr),*)) => {{
        // SAFETY: plain Rust; and the others when the processor has what they are named after.
        #[allow(unused_mut)]
        let mut made = unsafe { vec![("plain", $work::<Portable>($($argument),*)), ("NEON", $work::<Neon>($($argument),*))] };
        #[cfg(target_arch = "x86_64")]
        {
            if is_x86_feature_detected!("sse4.1") {
                // SAFETY: it has them.
                made.push(("SSE4.1", unsafe { $work::<Sse41>($($argument),*) }));
            }
            if is_x86_feature_detected!("avx2") {
                // SAFETY: it has them.
                made.push(("AVX2", unsafe { $work::<Avx2>($($argument),*) }));
            }
        }
        made
    }};
}

#[test]
fn every_kind_of_vector_gives_the_same_pixels() {
    let mut dice = Dice::new(32);
    for turn in 0..2000 {
        // a little past both ends of a byte, or anywhere
        let most = [600, 32768][turn % 2];
        let channels = [0; 4].map(|_| [0; 2].map(|_| [0; 16].map(|_| number(&mut dice, most).clamp(-32768, 32767) as i16)));
        let made = by_each_kind!(pixels_by(&channels));
        let (rows, smaller) = made[0].1;
        for (x, y) in (0..2).flat_map(|y| (0..16).map(move |x| (x, y))) {
            let pixel = channels.map(|numbers| numbers[y][x].clamp(0, 255) as u8);
            assert_eq!(rows[y][4 * x..][..4], pixel, "column {x} of row {y}");
        }
        for (i, &mean) in smaller.iter().enumerate() {
            let left = i / 4 * 8 + i % 4;
            let four = [rows[0][left], rows[0][left + 4], rows[1][left], rows[1][left + 4]].map(u32::from);
            assert_eq!(u32::from(mean), (four.iter().sum::<u32>() + 2) / 4, "{four:?}");
        }
        for (kind, pixels) in &made[1..] {
            assert_eq!(*pixels, made[0].1, "{kind}");
        }
    }
}

#[test]
fn every_kind_of_vector_counts_any_alpha_at_any_place() {
    let clear = |alpha: i16| usize::from(alpha < 250);
    let partial = |alpha: i16| usize::from((13..=242).contains(&alpha));
    for alpha in 0..256 {
        for place in 0..32 {
            // (as many times as the counts can take, once for all)
            let times = if place == alpha as usize % 32 { 255 } else { 1 };
            for others in [255, 128, 127] {
                let right = [clear, partial].map(|counts| times * (counts(alpha) + 31 * counts(others)));
                for (kind, made) in by_each_kind!(counted_by(place, alpha, others, times)) {
                    assert_eq!(
                        made,
                        (right, alpha.min(others) as u8),
                        "{kind}: {alpha} at {place} among {others}, {times} times"
                    );
                }
            }
        }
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
