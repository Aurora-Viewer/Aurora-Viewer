//! The loops that check, on lines of samples: each of their sums at the end of 16 bits, then one past it; and sums that go past it and come
//! back.

mod lines;

use super::*;
use crate::bands::across::ROWS;
use crate::bands::lifting::Peaks;
use crate::witness::blocks::Dice;
use lines::{
    BEFORE, INSIDE, KINDS, Kind, Line, Pass, Place, all_loops, among_quiet_ones, check, fits, go_across, go_down, is_right, largest_out,
};

/// The line where everything is zero but what makes the largest number of kind `kind`, around pair `pair` of the tile, out of `size`.
fn loud_line(kind: Kind, pair: usize, size: i64, pairs: usize, lossless: bool) -> Line {
    let mut lifted = vec![0; BEFORE + pairs];
    let mut high = lifted.clone();
    let (at, half) = (BEFORE + pair, if size < 0 { -16000 } else { 16000 });
    match kind {
        Kind::Highs => (high[at - 1], high[at]) = (half, size),
        Kind::Lows => (lifted[at - 1], lifted[at]) = (half, size),
        // the last one of the tile, that no sample tells of
        Kind::Lifted => (lifted[at - 1], lifted[at], high[at]) = (-half / 3, size, -half / 4),
        Kind::Partial => (high[at - 1], lifted[at - 1], lifted[at]) = (size, half / 2, half / 2),
        // an odd sample, then an even one
        Kind::Out if pair.is_multiple_of(2) => high[at - 1] = size,
        Kind::Out => lifted[at - 1] = size,
    }
    Line::of(&lifted, &high, lossless)
}

/// Each sum of each pass, alone at the largest number that the loops take, then one past it: with both signs, wherever it is in the tile,
/// between two tiles too.
#[test]
fn sixteen_bits_do_up_to_the_end_of_each_sum_and_no_further() {
    let mut dice = Dice::new(32);
    for (pass, lossless) in [Pass::Across, Pass::Down].iter().flat_map(|&pass| [(pass, false), (pass, true)]) {
        let pairs = pass.pairs();
        for (kind, pair, sign) in KINDS
            .iter()
            .flat_map(|&kind| (0..2 * pairs).map(move |n| (kind, n / 2, if n % 2 == 0 { 1 } else { -1 })))
        {
            let is_last_only = matches!(kind, Kind::Lifted | Kind::Partial);
            if is_last_only && pair + 1 < pairs || kind == Kind::Partial && lossless {
                continue;
            }
            let line = |size: i64| loud_line(kind, pair, sign * size, pairs, lossless);
            let reach = |size: i64| kind.largest(&line(size).undo(lossless)[BEFORE..]);
            for (goal, does) in [(kind.end(), true), (kind.end() + 1, false)] {
                // the least size that goes that far: one more makes one more, or none
                let (mut below, mut size) = (0, 33_000);
                while size - below > 1 {
                    let middle = (below + size) / 2;
                    if reach(middle) < goal { below = middle } else { size = middle }
                }
                assert_eq!(reach(size), goal, "{pass:?}, lossless {lossless}: {kind:?} of pair {pair}");
                assert_eq!(
                    check(&line(size), pass, lossless, &mut dice),
                    does,
                    "{pass:?}, lossless {lossless}: {kind:?} of pair {pair} at {goal}, sign {sign}"
                );
            }
        }
    }
}

/// The loops that check nothing, as loud as they are asked: every sample is at its peak, with signs that come back every two pairs. Those
/// that make the most of each sum are among these.
#[test]
fn the_loudest_lines_that_fit_are_right_without_a_check() {
    let mut dice = Dice::new(37);
    for (pass, lossless) in [Pass::Across, Pass::Down].iter().flat_map(|&pass| [(pass, false), (pass, true)]) {
        for [low, high] in [[1, 0], [0, 1], [1, 1], [5, 1], [1, 5]] {
            let sizes = (1..16_384).map(|size| Peaks {
                low: size * low,
                high: size * high,
            });
            let peaks = sizes.take_while(|peaks| peaks.fits(32767)).last().expect("quiet ones fit");
            let mut largest = 0;
            for signs in 0..16 {
                let with_sign = |place: usize, peak: i32| i64::from(if signs >> (place % 4) & 1 == 1 { -peak } else { peak });
                let pairs = || 0..BEFORE + pass.pairs();
                let line = Line {
                    low: pairs().map(|pair| with_sign(2 * pair, peaks.low)).collect(),
                    high: pairs().map(|pair| with_sign(2 * pair + 1, peaks.high)).collect(),
                };
                let lines = among_quiet_ones(&line, pass, lossless, &mut dice);
                largest = line.undo(lossless).iter().fold(largest, |largest, made| {
                    KINDS.iter().map(|kind| kind.largest(&[*made])).fold(largest, i64::max)
                });
                for (processor, loops, reads_high) in all_loops(&line) {
                    for tells in [Tells::Nothing, Tells::Largest] {
                        let (seen, given) = match pass {
                            Pass::Across => {
                                let across = loops.wavelets.across[tells as usize][options([lossless, reads_high, false])];
                                go_across(across, &lines, lossless)
                            }
                            Pass::Down => go_down(loops.wavelets.down[tells as usize][options([lossless, reads_high])], &lines, INSIDE),
                        };
                        let who = || format!("{processor:?}, {pass:?}, lossless {lossless}, {peaks:?}, signs {signs}, {tells:?}");
                        assert!(is_right(&given, &lines, false), "{}", who());
                        assert!(tells == Tells::Nothing || Some(seen.out.into()) == largest_out(&lines), "{}", who());
                    }
                }
            }
            // the bounds are those of the 9/7, and leave some room for the roundings
            assert!(
                (32_700 - i64::from(low.max(high))..32768).contains(&largest) || lossless && largest < 32768,
                "{peaks:?}: {largest}"
            );
        }
    }
}

/// `L1`, or `H2` without its last term, past the end; the last term then brings the sample back to where 16 bits hold it. All the others
/// fit.
#[test]
fn a_sum_that_goes_past_the_end_and_comes_back_is_seen() {
    let mut dice = Dice::new(33);
    for (pass, sign) in [Pass::Across, Pass::Down].iter().flat_map(|&pass| [(pass, 1), (pass, -1)]) {
        for (kind, pair) in [Kind::Lifted, Kind::Partial]
            .iter()
            .flat_map(|&kind| (1..5).map(move |pair| (kind, pair)))
        {
            let mut lifted = vec![0; BEFORE + pass.pairs()];
            let mut high = lifted.clone();
            let at = BEFORE + pair;
            if kind == Kind::Lifted {
                lifted[at - 1..=at + 1].copy_from_slice(&[-5000, 33_500, -5000]);
                high[at - 1..=at].copy_from_slice(&[-5000; 2]);
            } else {
                lifted[at - 1..=at + 2].copy_from_slice(&[-15_000, 15_000, 15_000, 15_000]);
                high[at - 1..=at + 1].copy_from_slice(&[17_000, 12_000, -30_000]);
            }
            for number in lifted.iter_mut().chain(&mut high) {
                *number *= sign;
            }
            let line = Line::of(&lifted, &high, false);
            let made = line.undo(false);
            for other in KINDS {
                let largest = other.largest(&made[BEFORE..]);
                assert_eq!(largest > 32767, other == kind, "{other:?} up to {largest}, for {kind:?}");
            }
            assert!(!check(&line, pass, false, &mut dice), "{pass:?}: {kind:?} of pair {pair}");
        }
    }
}

/// Numbers so far past the end that 16 bits would go round to one that fits: the last `L1` of a tile and its last `H2` without its last
/// term, that no sample of the tile tells of and that the next tile starts from; and an `H1` of the 5/3.
#[test]
fn what_would_go_round_to_a_number_that_fits_is_seen() {
    let mut dice = Dice::new(35);
    let cases = [
        (Kind::Lifted, false, [3000, 33_500], [-5000; 2]),
        (Kind::Lifted, true, [3000, 33_500], [-5000; 2]),
        (Kind::Partial, false, [15_000; 2], [20_000, 0]),
        (Kind::Out, true, [16_000; 2], [32_000, 0]),
    ];
    for (pass, sign) in [Pass::Across, Pass::Down].iter().flat_map(|&pass| [(pass, 1), (pass, -1)]) {
        for (kind, lossless, lifted, high) in cases {
            let quiet = vec![0; BEFORE + pass.pairs() - 2];
            let ends_with = |two: [i64; 2]| [&quiet[..], &two.map(|number| sign * number)].concat();
            let line = Line::of(&ends_with(lifted), &ends_with(high), lossless);
            let made = line.undo(lossless);
            let reach = |kind: Kind| kind.largest(&made[BEFORE..]);
            assert!(reach(kind) > 32_770, "{kind:?}: {}", reach(kind));
            assert!(
                kind == Kind::Out || reach(Kind::Out) <= Kind::Out.end(),
                "{kind:?}: a sample tells of it"
            );
            assert!(!check(&line, pass, lossless, &mut dice), "{pass:?}, lossless {lossless}: {kind:?}");
        }
    }
}

/// In a tile without high samples, `L1` is the low sample itself but for the first one, that the last high sample before the tile goes
/// into. When the tile has one pair of rows, only the state that it leaves tells that this one is past the end. And here is one that goes
/// round to a number that fits, with whatever makes all the others fit too: looked for by linear programming (December 2026), 150 units
/// from an end that would show.
#[test]
fn a_first_sample_past_the_end_is_seen_in_a_tile_without_high_ones() {
    let mut dice = Dice::new(42);
    for sign in [1, -1] {
        let after = |before: usize, numbers: &[i64], rest: usize| {
            let numbers = numbers.iter().map(|number| sign * number);
            [vec![0; before], numbers.collect(), vec![0; rest]].concat()
        };
        for lossless in [false, true] {
            let (lifted, high) = (after(BEFORE - 1, &[-5000, 33_500], 0), after(BEFORE - 1, &[-5000], 1));
            let line = Line::of(&lifted, &high, lossless);
            assert!(
                !check(&line, Pass::Down, lossless, &mut dice),
                "one pair of rows, lossless {lossless}"
            );
        }
        for pass in [Pass::Across, Pass::Down] {
            let lifted = [-32_613, 32_613, -32_613, 32_613, -32_613, 21_397, 42_946, -10_023, -22_590];
            let high = [27_700, -32_079, 32_419, -32_445, 28_305, -23_296];
            let line = Line::of(
                &after(BEFORE - 6, &lifted, pass.pairs() - 3),
                &after(BEFORE - 6, &high, pass.pairs()),
                false,
            );
            let made = line.undo(false);
            for kind in [Kind::Lows, Kind::Partial, Kind::Out] {
                // what a loop that goes round makes of the line
                let mut gone_round = line.clone();
                gone_round.low[BEFORE] -= 65_536 * sign;
                let largest = kind.largest(&gone_round.undo(false)[BEFORE..]);
                assert!(largest <= kind.end(), "{kind:?} tells of it: {largest}");
            }
            assert!(
                line.low[BEFORE].abs() < 32_767 && made[BEFORE].lifted.abs() > 40_000,
                "what the test is made for"
            );
            assert!(!check(&line, pass, false, &mut dice), "{pass:?}");
        }
    }
}

/// A line with a few loud samples, the last ones one time in two, whose sums are around the ends of 16 bits. One time in four its tile has
/// no high ones.
fn loud_somewhere(pairs: usize, lossless: bool, dice: &mut Dice) -> Line {
    let mut lifted = vec![0; BEFORE + pairs];
    let mut high = lifted.clone();
    let most = dice.of(&[9000, 14_000, 20_000, 32_766, 60_000]);
    let end = lifted.len() - if dice.one_in(2) { 0 } else { dice.below(pairs + 2) };
    for at in end - 1 - dice.below(4)..end {
        for number in [&mut lifted[at], &mut high[at]] {
            let any = dice.below(most + 1);
            let size = dice.of(&[0, most / 2, most, any]) as i64;
            *number = if dice.one_in(2) { size } else { -size };
        }
        high[at] = high[at].clamp(-32_766, 32_766);
    }
    // (what a coefficient cannot be changes its `L1`, that may go past the end too)
    let mut line = Line::of(&lifted, &high, lossless);
    line.low.iter_mut().for_each(|low| *low = (*low).clamp(-32_766, 32_766));
    if dice.one_in(4) {
        line.high[BEFORE..].fill(0);
    }
    line
}

#[test]
fn whatever_16_bits_say_that_they_hold_is_right() {
    let (mut dice, mut count) = (Dice::new(34), [0; 2]);
    for n in 0..3000 {
        let (pass, lossless) = (if n % 2 == 0 { Pass::Across } else { Pass::Down }, n % 6 == 0);
        let line = loud_somewhere(pass.pairs(), lossless, &mut dice);
        // what comes before the tile is a state that 16 bits hold
        if fits(&line.undo(lossless)[..BEFORE]) {
            count[usize::from(check(&line, pass, lossless, &mut dice))] += 1;
        }
    }
    assert!(count.iter().all(|&count| count > 500), "refused and accepted: {count:?}");
}

/// The top and the bottom of pictures of even and odd heights, where the mirrors make other sums: what 16 bits say that they hold is there
/// what 32 bits give.
#[test]
fn at_the_top_and_at_the_bottom_too_what_16_bits_say_that_they_hold_is_right() {
    let mut dice = Dice::new(36);
    let ends = [None, Some(false), Some(true)];
    for (is_first, end) in ends.iter().flat_map(|&end| [(false, end), (true, end)]) {
        let mut count = [0; 2];
        for n in 0..1500 {
            let place = Place {
                is_first,
                end,
                rows: 1 + dice.below(ROWS),
            };
            let lossless = n % 3 == 0;
            let mut line = loud_somewhere(place.rows, lossless, &mut dice);
            if is_first {
                line.low[..BEFORE].fill(0);
                line.high[..BEFORE].fill(0);
            }
            let made = line.undo(lossless);
            if !fits(&made[..BEFORE]) {
                continue;
            }
            let none = vec![0; line.low.len()];
            let none = Line::of(&none, &none, lossless);
            let none_made = none.undo(lossless);
            let mut lines = vec![(none, none_made); 16];
            lines[dice.below(16)] = (line.clone(), made);
            for (_, loops, reads_high) in all_loops(&line) {
                let whether = loops.wavelets.down[Tells::Whether as usize][options([lossless, reads_high])];
                let (seen, short) = go_down(whether, &lines, place);
                let (seen_wide, wide) = go_down(loops.wide.down[usize::from(lossless)], &lines, place);
                let does = seen.is_exact(32767);
                assert!(
                    !does || short == wide && seen.out == seen_wide.out,
                    "{place:?}, lossless {lossless}: {lines:?}"
                );
                count[usize::from(does)] += 1;
            }
        }
        assert!(count.iter().all(|&count| count > 300), "refused and accepted: {count:?}");
    }
}
