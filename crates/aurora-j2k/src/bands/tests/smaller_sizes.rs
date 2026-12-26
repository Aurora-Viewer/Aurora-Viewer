//! What the strips say of the smaller sizes of their picture. [`Trial::check`] holds all the made-up pictures to it, and few of them are
//! near the limits: those of here are.

use super::model::{LARGEST, Picture};
use super::trial::{Trial, makers};
use crate::bands::layout::{Content, Shape};
use crate::bands::{Layout, StripMaker};
use crate::witness::blocks::Dice;

/// The first sample of the second component and of the third one that the colours do not take, without losses.
const TOO_MUCH: i64 = LARGEST[1][1] + 1;

/// Three components at least, with their colours, and nothing in them.
fn silent_picture(dice: &mut Dice, size: [usize; 2], levels: usize) -> Picture {
    let mut picture = std::iter::repeat_with(|| Picture::new(dice, size, levels, 0))
        .find(|picture| picture.shape.components >= 3)
        .expect("one in two is so");
    (picture.shape.lossless, picture.shape.has_colour_transform) = (true, true);
    picture
}

/// High samples of the picture that take 100 at least away from a sample between two levels: it would be itself again there. `spot`: its
/// place along the direction of these samples, then beside it, where the next one may be the same at the border.
fn takes_away(spot: [usize; 2], [along, beside]: [usize; 2]) -> i64 {
    // (the one before it only: past the border there may be the spot again, and nothing to make up for the high sample in between)
    let is_before = along + 1 == spot[0];
    if is_before && beside.wrapping_sub(spot[1]) < 2 { 400 } else { 0 }
}

/// Between two levels a sample may be larger than the colours take: they never see it, but they would at a smaller size.
#[test]
fn a_picture_that_is_right_tells_that_a_smaller_one_would_not_be() {
    let (mut dice, mut makers) = (Dice::new(31), makers());
    for n in 0..30 {
        // enough for several tiles and strips; the picture at half its size has one sample above the others, wherever it is
        let size = [8 + dice.below(300), 8 + dice.below(300)];
        let mut picture = silent_picture(&mut dice, size, 2);
        // from a high coefficient across, or down
        let is_down = dice.one_in(2);
        let [high, low] = [size[usize::from(is_down)], size[usize::from(!is_down)]].map(|side| side.div_ceil(2));
        // (one in three at the end)
        let along = if dice.one_in(3) { high / 2 - 1 } else { dice.below(high / 2) };
        let other = dice.below(low.div_ceil(2));
        let spot = if is_down { (1, 2, other, along) } else { (1, 1, along, other) };
        let with = |picture: &mut Picture, low: i64| {
            picture.fill(&[1.0; 7], |component, band, column, row| {
                if (component, band) == (1, 0) {
                    low
                } else if (component, band, column, row) == spot {
                    14_000
                } else if (component, band) == (1, 4 + usize::from(is_down)) {
                    takes_away([2 * along + 1, 2 * other], if is_down { [row, column] } else { [column, row] })
                } else {
                    0
                }
            });
        };
        with(&mut picture, 0);
        let above = picture.samples(1).largest_between;
        // (and the blocks of the coarsest band, less than 2^13, tell nothing of themselves)
        with(&mut picture, TOO_MUCH - above - n % 2);
        assert_eq!(picture.samples(1).largest_between, TOO_MUCH - n % 2, "what the test is made for");
        let told = Trial::of(&picture, &format!("a spot at {spot:?}"), &mut dice).check(&mut makers, &mut dice);
        assert_eq!(told[1], 0, "the picture itself is right");
        assert_eq!(makers[0].is_beyond_when_halved(), n % 2 == 0);
    }
}

/// A strip made alone starts a few rows above its own, from nothing: what comes out of these is no sample of the picture, at any size.
#[test]
fn the_rows_that_a_strip_starts_from_tell_nothing_of_a_smaller_size() {
    let (mut dice, mut makers) = (Dice::new(32), makers());
    for (phase, is_told) in [(0, false), (1, false), (0, true), (1, true)] {
        let mut picture = silent_picture(&mut dice, [40, 700], 3);
        // In the third component, one row in two of the quarter of the picture is as large as the colours take, and the others 0. Then the
        // half has high rows that go one way and the other, and cancel each other: 2000 more comes out of one of the first kind without
        // what is above it. (The coarsest band, that is judged by its bit-planes, has 8191 at most: the high samples across make 8192 of
        // them.) In the second one, a true sample is too much, or none is: near the bottom, in the strip that some orders begin with.
        let low = if is_told { TOO_MUCH - 10_500 } else { 0 };
        picture.fill(&[1.0; 10], |component, band, column, row| match (component, band) {
            (1, 0) => low,
            (1, 1) if is_told && [column, row] == [2, 80] => 14_000,
            (1, 4) if is_told => takes_away([5, 160], [column, row]),
            (2, 0) => 8_191,
            (2, 1) => -2,
            (2, 2) => (TOO_MUCH - 1) * (1 - 2 * phase),
            // (none at the top where it would have no other to cancel it)
            (2, 5) if row > 0 || phase == 0 => 8_000 - 16_000 * ((row as i64 + phase) % 2),
            _ => 0,
        });
        let largest = [1, 2].map(|component| picture.samples(component).largest_between);
        assert_eq!(
            largest,
            [if is_told { TOO_MUCH } else { 0 }, TOO_MUCH - 1],
            "what the test is made for"
        );
        let told = Trial::of(&picture, &format!("phase {phase}"), &mut dice).check(&mut makers, &mut dice);
        assert_eq!(told[1], 0, "the picture itself is right");
        assert_eq!(makers[0].is_beyond_when_halved(), is_told);
    }
}

/// The smallest size is judged before a strip is made, by the bit-planes of its blocks, wherever they are.
#[test]
fn a_loud_block_of_the_coarsest_band_is_told() {
    let mut layout = Layout::default();
    layout.shape = Shape {
        width: 600,
        height: 300,
        components: 3,
        has_colour_transform: true,
        lossless: true,
        levels: 1,
        steps: Vec::new(),
    };
    layout.arrange();
    let blocks = layout.bands[0].across * layout.bands[0].down;
    assert_eq!(blocks, 15);
    let mut maker = StripMaker::default();
    let mut is_told = |layout: &mut Layout, component: usize, block: usize, planes: usize| {
        let place = layout.place_of(component, 0, 0, 0) + block;
        layout.set_content(place, Content::new(0, planes));
        maker.start(layout);
        layout.set_content(place, Content::default());
        maker.is_beyond_when_halved()
    };
    // up to 2^planes; the colours take 32639 for the first component, and 16383 for the others
    for (component, planes, is_too_much) in [(0, 14, false), (1, 13, false), (1, 14, true), (2, 13, false), (2, 14, true)] {
        for block in 0..blocks {
            let told = is_told(&mut layout, component, block, planes);
            assert_eq!(told, is_too_much, "component {component}, block {block}, {planes} planes");
        }
    }
    // with losses each component has its units: 2^10 steps of 0.45 grey level are 21725 of 26732 for the first one, 38508 of 32766 for the
    // others
    layout.shape.lossless = false;
    for (step, is_too_much) in [(0.35, [false, false]), (0.45, [false, true]), (0.6, [true, true])] {
        layout.shape.steps = vec![step; 4];
        let told = [0, 1].map(|component| is_told(&mut layout, component, 0, 10));
        assert_eq!(told, is_too_much, "steps of {step}");
    }
    // without wavelets it is the picture itself
    layout.shape.levels = 0;
    (layout.shape.width, layout.shape.height) = (300, 150);
    layout.arrange();
    assert!(!is_told(&mut layout, 0, 0, 14));
}
