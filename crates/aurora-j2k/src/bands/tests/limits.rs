//! Where the loops end, to one unit: a picture is said to be too much when one of its samples is, and for nothing else. What the columns
//! past its right border hold goes through the loops too, and may be anything: nothing of it may show.

use super::model::{LARGEST, LAST, Picture};
use super::trial::{Trial, makers};
use crate::bands::StripMaker;
use crate::witness::blocks::Dice;

/// How far the largest sample of a picture is past the last one that the loops take: it is that one at 0.
fn past(picture: &Picture) -> i64 {
    let limits = if picture.shape.has_colour_transform {
        LARGEST[usize::from(picture.shape.lossless)]
    } else {
        [LAST; 4]
    };
    let of_component = |component: usize| {
        let samples = picture.samples(component);
        (samples.largest_between - LAST).max(samples.largest() - limits[component])
    };
    (0..picture.shape.components).map(of_component).max().expect("a component")
}

/// By every maker, in every order, with anything past its borders.
fn check(picture: &mut Picture, makers: &mut [StripMaker], dice: &mut Dice) {
    let past = past(picture);
    for rubbish in [0, 0x7A7A, i16::MAX, i16::MIN] {
        picture.past_the_edges = rubbish;
        let kind = format!("{past} past the last sample, next to {rubbish}");
        let told = Trial::of(picture, &kind, dice).check(makers, dice);
        // (a coefficient may be judged too much by its bit-planes: not here)
        assert_eq!(told[usize::from(past <= 0)], 0, "{:?}, {kind}: {told:?}", picture.shape);
    }
}

/// Narrow pictures and low ones: much of what the loops go through is not theirs.
fn small_picture(dice: &mut Dice, lossless: bool) -> Picture {
    let size = [1 + dice.below(40), 1 + dice.below(40)];
    let levels = dice.below(4);
    std::iter::repeat_with(|| Picture::new(dice, size, levels, 900))
        .find(|picture| picture.shape.lossless == lossless)
        .expect("one in two is so")
}

/// The quantiser steps as large as they may be, to one unit in the largest sample, and then a hair larger.
#[test]
fn a_picture_is_too_much_from_the_first_sample_that_does_not_fit_on() {
    let (mut dice, mut makers, mut at_the_border) = (Dice::new(38), makers(), 0);
    for _ in 0..150 {
        let mut picture = small_picture(&mut dice, false);
        let steps = picture.shape.steps.clone();
        let past_with = |picture: &mut Picture, times: f64| {
            for (to, step) in picture.shape.steps.iter_mut().zip(&steps) {
                *to = step * times;
            }
            past(picture)
        };
        let (mut fits, mut does_not) = (0.0, 1.0);
        while past_with(&mut picture, does_not) <= 0 && does_not < 1e6 {
            (fits, does_not) = (does_not, 2.0 * does_not);
        }
        for _ in 0..22 {
            let middle = (fits + does_not) / 2.0;
            if past_with(&mut picture, middle) > 0 {
                does_not = middle
            } else {
                fits = middle
            }
        }
        for times in [fits, does_not] {
            let past = past_with(&mut picture, times);
            let largest = (0..picture.shape.components).map(|component| picture.samples(component).largest_coefficient);
            if past.abs() > 1000 || largest.max() > Some(60_000) {
                // (nothing at all in it; or coefficients that no picture has, which are said to be too much as well)
                continue;
            }
            at_the_border += usize::from(past == 0 || past == 1);
            check(&mut picture, &mut makers, &mut dice);
        }
    }
    assert!(at_the_border > 100, "{at_the_border} pictures at the very border");
}

/// Without losses the colours take half of what 16 bits hold: here are some that go past that, though the largest samples that such
/// coefficients may give fit in 16 bits.
#[test]
fn colours_that_the_wavelets_hold_may_be_too_much_all_the_same() {
    let (mut dice, mut makers) = (Dice::new(40), makers());
    for low in [0, 1, 2, 500] {
        let mut picture = std::iter::repeat_with(|| Picture::new(&mut dice, [32, 32], 1, 0))
            .find(|picture| picture.shape.lossless && picture.shape.has_colour_transform)
            .expect("some are so");
        // the signs that make one of the samples the sum of all four bands
        let sign = |place: usize| if place.is_multiple_of(2) { 1 } else { -1 };
        picture.fill(&[1.0; 4], |component, band, column, row| match (component, band) {
            (0 | 3, _) | (_, 2) => 0,
            (_, 0) => low,
            (_, 1) => 8191 * sign(column),
            _ => 8191 * sign(column + row),
        });
        assert_eq!(past(&picture), low - 1);
        check(&mut picture, &mut makers, &mut dice);
    }
}

/// What goes from a level to the next is held to 16 bits too, though the picture may be quieter: a sample at their very end may be what is
/// left of a larger one.
#[test]
fn a_sample_between_two_levels_may_be_too_much_when_the_picture_is_not() {
    let (mut dice, mut makers) = (Dice::new(41), makers());
    for more in [0, 1, 2, 300] {
        let mut picture = std::iter::repeat_with(|| Picture::new(&mut dice, [40, 40], 2, 0))
            .find(|picture| picture.shape.lossless)
            .expect("one in two is so");
        picture.shape.has_colour_transform = false;
        // the loudest samples of the half are the sums of these three; and the high ones of the picture take 2000 away from each of them
        let sign = |place: usize| if place.is_multiple_of(2) { 1 } else { -1 };
        picture.fill(&[1.0; 7], |_, band, column, row| match band {
            0 => 16_383,
            1 => 16_383 * sign(column),
            2 => more * sign(row),
            4 => 4000,
            _ => 0,
        });
        let samples = picture.samples(0);
        assert!(
            samples.largest_between == LAST + more && samples.largest() < LAST,
            "what the test is made for"
        );
        check(&mut picture, &mut makers, &mut dice);
    }
}

/// Without losses, one more in the coarsest band is one more everywhere.
#[test]
fn a_lossless_picture_is_too_much_from_the_first_sample_that_does_not_fit_on() {
    let (mut dice, mut makers, mut count) = (Dice::new(39), makers(), 0);
    for n in 0..150 {
        let mut picture = small_picture(&mut dice, true);
        picture.shape.has_colour_transform = picture.shape.components >= 3;
        let component = if picture.shape.has_colour_transform { 1 + dice.below(2) } else { 0 };
        let sign = if dice.one_in(2) { 1 } else { -1 };
        let largest = picture.samples(component).all.values.iter().map(|sample| sign * sample).max();
        let more = LARGEST[1][component] + n % 2 - largest.expect("a sample");
        // (a cell holds twice its samples)
        let band = &mut picture.bands[component][0];
        let is_held = |value: &i64| (value + 2 * sign * more).abs() <= 32_767;
        if !band.values.iter().all(is_held) {
            continue;
        }
        band.values.iter_mut().for_each(|value| *value += 2 * sign * more);
        if past(&picture) == n % 2 {
            count += 1;
            check(&mut picture, &mut makers, &mut dice);
        }
    }
    assert!(count > 30, "{count} pictures at the very border");
}
