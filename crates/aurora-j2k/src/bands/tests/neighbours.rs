//! What a tile leaves to the one on its right, to the one below it and to the next strip: its last samples, that go on with theirs, and a
//! state. What they make of it does not show in their own coefficients.

use super::model::Picture;
use super::trial::{Trial, makers};
use crate::block::SIDE;
use crate::witness::blocks::Dice;

/// A picture that loses nothing in its colours: they take samples as large as 16 bits hold, and what the test asks for is lossy.
fn picture_of(dice: &mut Dice, size: [usize; 2], levels: usize) -> Picture {
    let mut picture = Picture::new(dice, size, levels, 0);
    (picture.shape.lossless, picture.shape.has_colour_transform) = (false, false);
    picture
}

/// Tiles without a coefficient, or without a high one, next to others: they start from what the samples above and to the left have left,
/// and not from what an older tile did.
#[test]
fn silence_after_something_is_right() {
    let (mut dice, mut makers) = (Dice::new(5), makers());
    for n in 0..60 {
        let (short, long) = (1 + dice.below(50), 100 + dice.below(500));
        let size = if n % 2 == 0 { [short, long] } else { [long, short] };
        let levels = 1 + dice.below(3);
        let mut picture = Picture::new(&mut dice, size, levels, 200);
        picture.silence_tiles(&mut dice);
        let mut trial = Trial::of(&picture, "silent tiles", &mut dice);
        trial.tell_all_silence();
        trial.check(&mut makers, &mut dice);
    }
}

/// Whether a tile is made in 16 bits or in 32 depends on what it holds, on what its neighbours have left, and on what the bit-planes of its
/// blocks say.
#[test]
fn tiles_go_from_16_bits_to_32_and_back() {
    let (mut dice, mut makers, mut tiles) = (Dice::new(9), makers(), [0; 3]);
    for n in 0..300 {
        // a line of tiles, across or down, that cannot hide much; and now and then a picture with many of them
        let size = match n % 20 {
            0 => [129 + dice.below(500), 17 + dice.below(80)],
            n if n % 2 == 1 => [130 + dice.below(400), 1 + dice.below(3)],
            _ => [1 + dice.below(3), 17 + dice.below(150)],
        };
        let levels = 1 + dice.below(2);
        let picture = Picture::patchy(&mut dice, size, levels);
        Trial::of(&picture, "by patches", &mut dice).check(&mut makers, &mut dice);
        tiles = std::array::from_fn(|n| tiles[n] + makers[0].tiles()[n]);
    }
    let [all, _, wide] = tiles;
    assert!(wide > all / 20 && wide < all / 2, "{wide} tiles of {all} in 32 bits");
}

/// The signs of four samples in a row that make the most of a pass that goes along them: 1.1096 times what they are.
const LOUDEST: [i64; 4] = [1, 1, -1, -1];

/// A quiet tile after a loud one, across and down: the last high sample of the one goes into the first low sample of the other, that may
/// not fit in 16 bits then, whatever its own coefficients say. The loud one may have no low sample that tells of it.
#[test]
fn a_quiet_tile_counts_what_a_loud_one_leaves() {
    let (mut dice, mut makers) = (Dice::new(12), makers());
    for (low, high) in (20..33).flat_map(|low| (10..24).map(move |high| (500 * low, 500 * high))) {
        // the bit-planes say no more than there is
        let units = [low, high, high, high].map(|units| units as f64 / 1023.0);
        for (size, details, has_low) in [([256, 2], 1, true), ([256, 2], 1, false), ([16, 64], 2, true), ([16, 64], 2, false)] {
            let mut picture = Picture::new(&mut dice, size, 1, 0);
            picture.fill(&units, |_, band, column, row| {
                let is_loud = column < SIDE && row < 8;
                let sign = if details == 2 { LOUDEST[column % 4] } else { 1 };
                match band {
                    0 if has_low || !is_loud => sign * low,
                    _ if band != details || !is_loud => 0,
                    _ if (if details == 1 { column } else { row }) % 2 == 0 => sign * high,
                    _ => -sign * high,
                }
            });
            let kind = format!("{low} after {high}, low samples too: {has_low}");
            Trial::of(&picture, &kind, &mut dice).check(&mut makers, &mut dice);
        }
    }
}

/// The same from a row of blocks to the one below it. What the loudest tile of a row may reach says there whether 16 bits do for all of
/// them, and what the rows above have left counts too: rows that 16 bits do for without a look, or rows that had to be looked at.
#[test]
fn a_quiet_row_counts_what_the_one_above_leaves() {
    let (mut dice, mut makers) = (Dice::new(22), makers());
    for (low, high) in (20..30).flat_map(|low| (3..15).map(move |high| (500 * low, 1500 * high))) {
        let units = [low, high, high, high].map(|units| units as f64 / 1023.0);
        let mut picture = Picture::new(&mut dice, [16, 200], 1, 0);
        picture.fill(&units, |_, band, column, row| {
            let sign = LOUDEST[column % 4];
            match band {
                0 if row >= SIDE => sign * low,
                2 if row < SIDE => sign * if row % 2 == 0 { high } else { -high },
                _ => 0,
            }
        });
        Trial::of(&picture, &format!("{low} under {high}"), &mut dice).check(&mut makers, &mut dice);
    }
}

/// A tile that goes across in 16 bits and down in 32, because of what the rows above have left: its last columns go on to the next one,
/// that is silent here.
#[test]
fn a_tile_under_a_louder_one_leaves_its_last_columns() {
    let (mut dice, mut makers) = (Dice::new(23), makers());
    for loud in (24..32).map(|loud| 1000 * loud) {
        // the last `L1` above is 1.17 times that: more than 16 bits hold from 28,000 on
        let mut picture = picture_of(&mut dice, [256, 200], 1);
        picture.fill(&[30.0; 4], |_, band, column, row| match (band, row / 8) {
            _ if column >= SIDE => 0,
            (0, 7) => loud,
            (2, 7) if row >= 62 => -loud / 2,
            (0, 8) => 100 * (column as i64 % 32),
            _ => 0,
        });
        let mut trial = Trial::of(&picture, &format!("under {loud}"), &mut dice);
        trial.tell_all_silence();
        let told = trial.check(&mut makers, &mut dice);
        assert_eq!(told[1], 0, "{loud} fits in the picture");
    }
}

/// The last columns of a tile go down with the one on its right, that may have nothing of its own: in 16 bits, in 32, and also when 16 bits
/// do not hold them, though they hold the picture.
#[test]
fn a_silent_tile_counts_the_last_columns_of_a_loud_one() {
    let (mut dice, mut makers) = (Dice::new(20), makers());
    for (loud, first) in (2..10).flat_map(|loud| (53..64).map(move |first| (5000 * loud, first))) {
        let mut picture = picture_of(&mut dice, [256, 20], 1);
        picture.fill(&[45.0; 4], |_, band, column, _| {
            let is_loud = band == 0 && (first..first + 4).contains(&column);
            if is_loud { loud } else { 0 }
        });
        let mut trial = Trial::of(&picture, &format!("{loud} from column {first} on"), &mut dice);
        trial.tell_all_silence();
        trial.check(&mut makers, &mut dice);
    }
}

/// A strip that goes on from the one before it may begin below a tile of two pairs of rows: too few for what the rows above have left to be
/// gone. Here that is all there is.
#[test]
fn a_strip_hears_the_last_loud_row_of_the_one_before() {
    let (mut dice, mut makers) = (Dice::new(16), makers());
    for (loud, row) in [300, 5000, 10_000, 50_000]
        .into_iter()
        .flat_map(|loud| (48..64).map(move |row| (loud, row)))
    {
        // (in the coarsest of three levels, such a tile may be the first one of its blocks, that hold nothing then)
        let (height, levels) = if row % 2 == 0 { (400, 1) } else { (640, 3) };
        let mut picture = picture_of(&mut dice, [16, height], levels);
        picture.fill(&[50.0; 10], |_, band, _, at| if band == 2 && at == row { loud } else { 0 });
        let mut trial = Trial::of(&picture, &format!("{loud} in row {row}"), &mut dice);
        trial.tell_all_silence();
        trial.check(&mut makers, &mut dice);
    }
}

/// What a tile in 32 bits leaves to the one on its right may have a single number that 16 bits do not hold, and what it becomes there may
/// look right to all the checks of that one. These samples are among the few that do so while the picture fits. All of them were looked for
/// by linear programming (December 2026): the best ones are 60 units from an end that would show for the last `H`, 120 for the last `L1`,
/// 3500 for a sample of the last columns. There is none for the other numbers of a state, nor for any of them downwards.
#[test]
fn a_number_that_16_bits_do_not_hold_is_not_taken_for_another() {
    let (mut dice, mut makers) = (Dice::new(21), makers());
    // from a pair on, near the end of the first tile: low samples, and high ones
    let left: [(&str, usize, [i64; 3], [i64; 2]); 3] = [
        ("H", 62, [0, 15_751, 13_113], [0, 35_515]),
        ("L1", 62, [-1481, 42_990, 0], [-3338, 0]),
        ("column", 60, [13_757, 11_078, 1465], [31_018, 3302]),
    ];
    for ((name, first, lows, highs), sign) in left.into_iter().flat_map(|left| [(left, 1), (left, -1)]) {
        let mut picture = picture_of(&mut dice, [256, 1], 1);
        picture.fill(&[2.0; 4], |_, band, column, _| {
            let samples: &[i64] = if band == 0 { &lows } else { &highs };
            sign * samples.get(column.wrapping_sub(first)).copied().unwrap_or(0)
        });
        let told = Trial::of(&picture, &format!("only a {name}, {sign}"), &mut dice).check(&mut makers, &mut dice);
        assert_eq!(told[1], 0, "{name}, {sign}: it does not fit");
    }
}

/// -32768 is its own opposite, in 16 bits: a low sample that comes to it, alone in its tile, is a large one all the same.
#[test]
fn the_number_that_has_no_opposite_is_large() {
    let (mut dice, mut makers) = (Dice::new(13), makers());
    // one of these low samples makes just that with the high one: across, then down
    for (size, details, lows, high) in [([64, 1], 1, 30_080..30_130, 6000), ([1, 64], 2, 31_950..32_050, 9353)] {
        for low in lows {
            let mut picture = Picture::new(&mut dice, size, 1, 0);
            picture.shape.lossless = false;
            picture.fill(&[0.9999; 4], |_, band, column, row| match (band, column + row) {
                (0, 9) => -200,
                (0, 10) => -low,
                (_, 9) if band == details => high,
                _ => 0,
            });
            Trial::of(&picture, &format!("{low} and {high}"), &mut dice).check(&mut makers, &mut dice);
        }
    }
}
