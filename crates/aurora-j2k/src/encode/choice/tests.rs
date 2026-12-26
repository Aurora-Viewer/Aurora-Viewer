//! The parts of the choice. What it is worth as a whole is for the tests of the encoder.

use super::guesses::LOGARITHMS;
use super::*;
use crate::witness::blocks::Dice;

/// D.3: the top plane has a clean-up alone. In each of the next ones, a significance propagation comes first, then two passes that are one
/// step here.
#[test]
fn steps_and_passes_count_the_same_things() {
    let mut passes = 0;
    for steps in 0..=30 {
        assert_eq!((passes_of(steps), steps_of(passes)), (passes, steps));
        passes += if steps > 0 && steps % 2 == 0 { 2 } else { 1 };
    }
}

#[test]
fn the_table_has_the_logarithms() {
    for (x, &found) in LOGARITHMS.iter().enumerate().skip(1) {
        let wanted = x as f64 * (x as f64).log2();
        assert!((f64::from(found) - wanted).abs() <= 2e-7 * wanted, "{x}: {found} for {wanted}");
    }
}

/// Slopes are only known within a sixteenth of an octave: that much is lost, and no more.
#[test]
fn the_best_slope_is_the_one_that_fills_the_room() {
    let mut dice = Dice::new(16);
    let mut slopes = Slopes::default();
    for _ in 0..200 {
        slopes.clear();
        let octaves = dice.of(&[1, 10, 60]);
        let mut all: Vec<(f32, f32)> = (0..dice.below(300))
            .map(|_| ((dice.below(octaves * 100) as f32 / 100.0 - 20.0).exp2(), dice.below(500) as f32))
            .collect();
        all.iter().for_each(|&(slope, bytes)| slopes.add(slope, bytes));
        all.sort_by(|one, other| other.0.total_cmp(&one.0));
        let room = dice.below(60_000) as f32;
        let (mut left, mut gain, mut least) = (room, 0.0, 0.0);
        for (slope, bytes) in all {
            gain += f64::from(slope * bytes.min(left));
            left -= bytes;
            if left < 0.0 {
                least = slope;
                break;
            }
        }
        let (slope, found) = slopes.best(room);
        assert!(slope <= least && least <= slope * 17.0 / 16.0, "{slope} for {least}");
        assert!(found <= gain * 1.000_01 && gain <= found * 17.0 / 16.0 + 1e-9, "{found} for {gain}");
    }
}

/// Of blocks that look the same before they are coded, the one that gives more than was guessed goes further than the others, and the one
/// that gives less stops.
#[test]
fn what_the_passes_give_corrects_what_was_guessed() {
    let counts = [3900, 3500, 2800, 1900, 1000, 400, 120, 30];
    let mut choice = Choice::new(1, 1, 3000);
    let factors = [1.0, 1.0, 4.0, 1.0, 0.25, 1.0];
    for _ in factors {
        choice.push(&Outlook {
            samples: 4096,
            counts: &counts,
            pairs: 10,
            weight: 1.0,
            lowest_is_fine: false,
        });
    }
    choice.guess();
    let before = choice.hoped(0);
    assert!(before > 0 && before < 22 && (0..factors.len()).all(|block| choice.hoped(block) == before));
    // each gives as much for its last two steps as this many times the guess, for the same bytes
    let steps = steps_of(before);
    let of_steps = |steps: Range<usize>| {
        let steps = choice.steps[steps].iter();
        steps.fold((0.0, 0.0), |sum, step| (sum.0 + step.bytes, sum.1 + step.gain))
    };
    let (bytes, _) = of_steps(0..steps);
    let (_, recent) = of_steps(steps - 2..steps);
    let lengths: Vec<u32> = (1..=before)
        .map(|pass| (bytes - headers(before, choice.a_pass)) as u32 * pass as u32 / before as u32)
        .collect();
    let corners = [Corner {
        slope: 2.0 * choice.slope,
        bytes: lengths[before - 1],
        passes: before as u8,
        late: false,
    }];
    let goes_on = choice.correct(|block| Coded {
        lengths: &lengths,
        corners: &corners,
        recent: f64::from(recent * factors[block]),
    });
    assert!(goes_on);
    let after: Vec<usize> = (0..factors.len()).map(|block| choice.hoped(block)).collect();
    assert_eq!(after, [after[0], after[0], after[2], after[0], before, after[0]]);
    assert!(after[2] > after[0], "{after:?} from {before}");
}

/// The steps for the end of a file are the best ones that fit there, among those that come next in blocks of which it has everything.
#[test]
fn the_end_of_a_file_is_for_small_steps() {
    let mut dice = Dice::new(28);
    let mut chosen = 0;
    for _ in 0..200 {
        let mut choice = Choice::new(2, 9, 2500);
        let blocks = dice.below(30) + 1;
        for _ in 0..blocks {
            let samples = dice.of(&[4096, 1024, 256, 64, 16]);
            let mut counts: Vec<u16> = (0..dice.below(9)).map(|_| dice.below(samples + 1) as u16).collect();
            counts.sort_unstable_by(|one, other| other.cmp(one));
            counts.retain(|&count| count > 0);
            choice.push(&Outlook {
                samples,
                counts: &counts,
                pairs: 0,
                weight: 1.0,
                lowest_is_fine: false,
            });
        }
        choice.guess();
        // each block has coded what was hoped of it, for as much as was guessed, and the file has no room for the last passes of some
        let lengths = (0..blocks).map(|block| (1..=choice.hoped(block) as u32).map(|pass| 10 * pass).collect());
        let lengths: Vec<Vec<u32>> = lengths.collect();
        let refused: Vec<bool> = (0..blocks).map(|_| dice.one_in(4)).collect();
        let corners: Vec<Vec<Corner>> = lengths
            .iter()
            .map(|lengths| {
                let last = lengths.last().map(|&bytes| Corner {
                    slope: 1.0,
                    bytes,
                    passes: lengths.len() as u8,
                    late: false,
                });
                last.into_iter().collect()
            })
            .collect();
        let coded = |block: usize| Coded {
            lengths: &lengths[block],
            corners: &corners[block],
            recent: 1.0,
        };
        choice.correct(coded);
        let gap = dice.below(200) + 1;
        let done: Vec<usize> = lengths.iter().map(|lengths| steps_of(lengths.len())).collect();
        let in_file = |block: usize| (lengths[block].len() - usize::from(refused[block] && done[block] > 0)) as u8;
        let any = choice.fill_the_end(gap, coded, in_file);
        // the steps that may be taken of each block: their slopes, going down, and whether they are taken
        let (mut taken, mut left, mut bytes) = (vec![], vec![], 0.0);
        for (block, &done) in done.iter().enumerate() {
            let hoped = steps_of(choice.hoped(block));
            assert_eq!(choice.ends(block)[0], choice.hoped(block));
            assert!(choice.ends(block)[1] >= choice.hoped(block), "nothing is left to what is found");
            if refused[block] && done > 0 {
                assert_eq!(hoped, done, "what comes after passes that are not in the file is of no use");
                continue;
            }
            let own = &choice.blocks[block];
            let (mut slope, mut all) = (f32::MAX, 0.0);
            for (at, step) in choice.steps[own.range()].iter().enumerate().skip(done) {
                let size = step.bytes / own.better;
                (slope, all) = (slope.min(step.gain / size), all + size);
                if at < hoped {
                    assert!(all <= gap as f32, "a step has no room");
                    taken.push(slope);
                    bytes += size;
                } else if all <= gap as f32 && slope >= 0.25 * choice.slope {
                    left.push(slope);
                } else {
                    break;
                }
            }
        }
        assert_eq!(any, !taken.is_empty());
        let least = taken.iter().copied().fold(f32::MAX, f32::min);
        assert!(least >= 0.25 * choice.slope);
        assert!(left.iter().all(|&slope| slope <= least), "a better step is left");
        assert!(left.is_empty() || bytes >= 3.0 * gap as f32, "{bytes} bytes for {gap}");
        assert!(taken.is_empty() || bytes < 4.0 * gap as f32, "{bytes} bytes for {gap}");
        chosen += taken.len();
    }
    assert!(chosen > 400, "{chosen}");
}
