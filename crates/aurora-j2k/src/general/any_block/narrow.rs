//! Blocks of 8 columns at most: a single tile in each stripe.
//!
//! They have few samples for each of their passes: what a pass costs before its first decision counts as much as its decisions. So all the
//! passes of a segment are made in one go, and a stripe is looked at once in each.

use super::calm::{self, Census};
use super::coder::{Arithmetic, Desk, TABLES};
use super::passes::{SAMPLE, first_one, nth_column, refine, zeros};
use super::samples::{Samples, Words};
use super::tables::{AGAIN, DECISION, FIRST, UNIFORM};
use super::tile::{AHEAD, around, whole_columns};
use std::ops::Range;

/// The passes `numbers` of a block, the first of which codes the plane of number `plane`: there is room for all of theirs.
#[inline(always)]
pub fn passes<A: Arithmetic, const BAND: usize, const IS_DEEP: bool>(
    coder: &mut A,
    desk: &mut Desk,
    samples: &mut Samples,
    mut plane: usize,
    numbers: Range<u32>,
) {
    let stripes = samples.stripes();
    let from = numbers.start;
    for number in numbers {
        if number != from && number % 3 == 1 {
            plane += 1;
        }
        let mut words = samples.words_of(plane);
        let tiles = (0..stripes).map(|stripe| 2 * stripe + 3);
        match number % 3 {
            0 => tiles.for_each(|i| cleanup::<A, BAND, IS_DEEP>(coder, desk, &mut words, i)),
            1 => tiles.for_each(|i| significance::<A, BAND, IS_DEEP>(coder, desk, &mut words, i)),
            _ => {
                let mut two = [desk.states[AGAIN], desk.states[FIRST]];
                tiles.for_each(|i| refine(coder, desk, &mut two, &mut words, i));
                [desk.states[AGAIN], desk.states[FIRST]] = two;
            }
        }
    }
}

#[inline(always)]
fn significance<A: Arithmetic, const BAND: usize, const IS_DEEP: bool>(coder: &mut A, desk: &mut Desk, words: &mut Words, i: usize) {
    let before = words.bring_borders(i);
    let free = words.valid[i] & !before;
    let near = around(before) & free;
    if near == 0 {
        return;
    }
    if IS_DEEP && calm::take::<A, false>(coder, desk, &Census::of::<BAND>(before, near, 0)) {
        words.visited[i] = near;
        return;
    }
    let (mut significant, mut negative) = (before, words.negative[i]);
    let (mut left, may_come) = (near >> SAMPLE, free >> SAMPLE);
    while let Some(at) = first_one::<A, BAND>(coder, desk, significant, &mut left) {
        let sample = appear(coder, desk, &mut significant, &mut negative, at);
        left |= ((sample >> SAMPLE) * AHEAD) & may_come;
    }
    let new = significant ^ before;
    if IS_DEEP {
        desk.calm.has_new |= new != 0;
    }
    words.visited[i] = near | (new << 1 | new << 5 | new << 6 | new << 7) & free;
    words.plane[i] = new;
    (words.significant[i], words.negative[i]) = (significant, negative);
}

/// The sample at `at` becomes significant: its sign.
#[inline(always)]
fn appear<A: Arithmetic>(coder: &mut A, desk: &mut Desk, significant: &mut u64, negative: &mut u64, at: u32) -> u64 {
    let (context, flip) = TABLES.windows.sign(*significant, *negative, at);
    let sample = 1 << SAMPLE << at;
    *significant |= sample;
    let sign = coder.decide(desk, context);
    *negative |= ((sign ^ flip) & DECISION) << at;
    sample
}

#[inline(always)]
fn cleanup<A: Arithmetic, const BAND: usize, const IS_DEEP: bool>(coder: &mut A, desk: &mut Desk, words: &mut Words, i: usize) {
    let before = words.bring_borders(i);
    let valid = words.valid[i];
    // the samples to come
    let mut samples = valid & !before & !words.visited[i];
    words.visited[i] = 0;
    if samples == 0 {
        return;
    }
    let mut whole = whole_columns(before, valid);
    if IS_DEEP && calm::take::<A, true>(coder, desk, &Census::of::<BAND>(before, samples & !(whole * 15), whole)) {
        return;
    }
    let (mut significant, mut negative) = (before, words.negative[i]);
    while samples != 0 {
        // those before the next column that is told as a whole
        let mut left = samples & whole.isolate_lowest_one().wrapping_sub(1);
        let mut found;
        if left == 0 {
            // such columns, up to the next sample that is coded by itself
            let coded = samples & !(whole * 15);
            let columns = whole & coded.isolate_lowest_one().wrapping_sub(1);
            let count = u64::from(columns.count_ones());
            let empty = zeros(coder, desk, count);
            if empty == count {
                whole ^= columns;
                samples ^= columns * 15;
                continue;
            }
            let column = nth_column(columns, empty);
            let done = columns & (column | (column - 1));
            whole ^= done;
            samples ^= done * 15;
            let high = coder.decide(desk, UNIFORM) >> 6 & 2;
            let row = high | coder.decide(desk, UNIFORM) >> 7 & 1;
            let at = column.trailing_zeros() + row as u32 - SAMPLE;
            // the samples below it are coded one by one
            left = (column * 15) >> SAMPLE & (!1 << at);
            found = Some(at);
        } else {
            samples ^= left;
            left >>= SAMPLE;
            found = first_one::<A, BAND>(coder, desk, significant, &mut left);
        }
        while let Some(at) = found {
            appear(coder, desk, &mut significant, &mut negative, at);
            // the next column has a neighbour now: if it was to be told as a whole, its samples are coded one by one
            let next = whole & (0b1111 << 3 << SAMPLE) << at;
            whole ^= next;
            samples ^= next * 15;
            left |= (next * 15) >> SAMPLE;
            found = first_one::<A, BAND>(coder, desk, significant, &mut left);
        }
    }
    if IS_DEEP {
        desk.calm.has_new |= significant != before;
    }
    words.plane[i] |= significant ^ before;
    (words.significant[i], words.negative[i]) = (significant, negative);
}
