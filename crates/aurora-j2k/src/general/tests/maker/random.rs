//! Options drawn at random: every one of them may come with any other. What is drawn agrees with itself.

use super::options::{Boxes, Change, Component, Content, Options, Place, Quantiser, Steps, Style};
use super::rect::Rect;
use super::within;
use crate::witness::blocks::Dice;
use std::collections::BTreeMap;
use std::ops::Range;

/// The loops that order the packets are slow: that many are enough for a random file.
const MOST_PACKETS: u64 = 6000;

fn style(dice: &mut Dice, is_reversible: bool) -> Style {
    let levels = if dice.one_in(25) {
        within(dice, 7..=32)
    } else {
        within(dice, 0..=6)
    } as u32;
    // 4 to 1024 a side, and 4096 samples at most
    let across = within(dice, 2..=10) as u32;
    let down = within(dice, 2..=u64::from(12 - across).min(10)) as u32;
    let block_style = (0..6).filter(|_| dice.one_in(4)).fold(0, |style, bit| style | 1 << bit);
    let mut precincts = vec![];
    if dice.one_in(3) {
        // a precinct of a high band is half as large
        let least = if dice.one_in(8) { 1 } else { 3 };
        let sides = (0..=levels).map(|resolution| {
            let least = if resolution == 0 { least - 1 } else { least };
            (within(dice, least..=9) as u32, within(dice, least..=9) as u32)
        });
        precincts.extend(sides);
    }
    Style {
        levels,
        block: (across, down),
        block_style,
        is_reversible,
        precincts,
    }
}

fn quantiser(dice: &mut Dice, is_reversible: bool) -> Quantiser {
    let lossy = [
        Steps::None,
        Steps::Derived,
        Steps::Derived,
        Steps::Derived,
        Steps::EachBand,
        Steps::EachBand,
        Steps::EachBand,
        Steps::EachBand,
    ];
    Quantiser {
        steps: if is_reversible { Steps::None } else { dice.of(&lossy) },
        guard_bits: within(dice, 2..=4) as u32,
        finest: dice.of(&[0.0625, 0.5, 2.0, 7.0]),
    }
}

/// The picture on its grid, and its tiles.
fn draw_place(options: &mut Options, dice: &mut Dice) {
    let side = |dice: &mut Dice| {
        let start = if dice.one_in(3) { within(dice, 1..=50) } else { 0 };
        let length = if dice.one_in(6) {
            within(dice, 1..=5)
        } else {
            within(dice, 6..=90)
        };
        start..start + length
    };
    options.place = Rect::new(side(dice), side(dice));
    let has_many = dice.one_in(3);
    let mut tiles = |side: &Range<u64>| {
        let start = if side.start > 0 && dice.one_in(2) {
            within(dice, 0..=side.start)
        } else {
            0
        };
        let least = side.start + 1 - start;
        let length = if has_many {
            within(dice, ((side.end - side.start) / 5).max(7)..=64)
        } else {
            side.end - start
        };
        (start, length.max(least))
    };
    let (across, down) = (tiles(&options.place.columns), tiles(&options.place.rows));
    (options.tile_start, options.tile_size) = ((across.0, down.0), (across.1, down.1));
}

fn draw_components(options: &mut Options, dice: &mut Dice) {
    let count = dice.of(&[1, 2, 3, 3, 3, 4, 4, 5]);
    let depth = |dice: &mut Dice| if dice.one_in(3) { within(dice, 1..=16) as u32 } else { 8 };
    let first = Component {
        depth: depth(dice),
        is_signed: dice.one_in(8),
        step: (1, 1),
    };
    let (are_unlike, are_subsampled) = (dice.one_in(8), dice.one_in(6));
    options.components = vec![first; count];
    for index in 0..count {
        let component = &mut options.components[index];
        if are_unlike {
            (component.depth, component.is_signed) = (depth(dice), dice.one_in(4));
        }
        if are_subsampled && (index > 0 || dice.one_in(4)) {
            component.step = (within(dice, 1..=3), within(dice, 1..=3));
            // one without a sample is not worth a file
            if options.area(index).is_empty() {
                options.components[index].step = (1, 1);
            }
        }
    }
    let shown = &options.components;
    options.mixes_colours = count >= 3 && shown[1] == shown[0] && shown[2] == shown[0] && dice.one_in(2);
}

/// Styles and quantisers, for all or for some.
fn draw_coding(options: &mut Options, dice: &mut Dice) {
    let count = options.components.len();
    let is_reversible = dice.one_in(2);
    options.style = style(dice, is_reversible);
    options.quantiser = quantiser(dice, is_reversible);
    if dice.one_in(6) {
        let component = dice.below(count) as u32;
        // the colours that are mixed have the same wavelet
        let is_colour = options.mixes_colours && component < 3;
        let is_reversible = if is_colour { is_reversible } else { dice.one_in(2) };
        options.own_styles.insert(component, style(dice, is_reversible));
        options.own_quantisers.insert(component, quantiser(dice, is_reversible));
    }
    if dice.one_in(6) {
        let tile = within(dice, 0..=options.tile_count() - 1);
        let component = dice.one_in(2).then(|| dice.below(count) as u32);
        let is_reversible = if component.is_some() && options.mixes_colours {
            options.style_of(tile, 0).is_reversible
        } else {
            dice.one_in(2)
        };
        // COC of the main header would count against COD of a tile
        if component.is_some() || options.own_styles.is_empty() {
            options.tile_styles.insert((tile, component), style(dice, is_reversible));
            options.tile_quantisers.insert((tile, component), quantiser(dice, is_reversible));
        }
    }
    if dice.one_in(8) {
        options.interest.insert(dice.below(count) as u32);
        options.interest_in_tiles = dice.one_in(3);
        options
            .components
            .iter_mut()
            .for_each(|component| component.depth = component.depth.min(9));
    }
}

/// Some stretches of any kind, then one that has all that is left.
fn draw_changes(options: &mut Options, dice: &mut Dice) {
    let count = options.components.len() as u32;
    for _ in 0..dice.below(4) {
        let (resolution, component) = (dice.below(5) as u32, dice.below(count as usize) as u32);
        options.changes.push(Change {
            resolutions: resolution..resolution + 1 + dice.below(4) as u32,
            components: component..within(dice, u64::from(component) + 1..=count.into()) as u32,
            layers: within(dice, 1..=options.layers.into()) as u32,
            order: dice.below(5) as u8,
        });
    }
    options.changes.push(Change {
        resolutions: 0..33,
        components: 0..count,
        layers: options.layers,
        order: dice.below(5) as u8,
    });
    options.changes_in = dice.of(&[Place::MainHeader, Place::Tiles, Place::Parts]);
}

/// The options of a seed.
pub fn any(seed: u64) -> Options {
    let dice = &mut Dice::new(seed);
    let mut options = Options {
        seed,
        ..Options::default()
    };
    draw_place(&mut options, dice);
    draw_components(&mut options, dice);
    draw_coding(&mut options, dice);
    options.order = dice.below(5) as u8;
    options.layers = if dice.one_in(20) {
        within(dice, 7..=40)
    } else {
        within(dice, 1..=6)
    } as u32;
    options.has_sop = dice.one_in(4);
    options.has_eph = dice.one_in(4);
    if dice.one_in(5) {
        options.packed_headers = dice.of(&[Place::MainHeader, Place::Tiles]);
    }
    options.has_lengths = dice.one_in(4);
    options.has_notes = dice.one_in(4);
    options.parts = if dice.one_in(3) { 2 + dice.below(5) } else { 1 };
    options.takes_turns = dice.one_in(2);
    options.is_open = dice.one_in(6);
    options.cuts_passes = dice.one_in(5);
    options.ends_in_ff = dice.one_in(6);
    if dice.one_in(10) {
        options.boxes = dice.of(&[Boxes::Plain, Boxes::Long, Boxes::Open, Boxes::Many]);
    }
    while options.packet_count() > MOST_PACKETS && options.layers > 1 {
        options.styles_mut().for_each(|style| style.precincts.clear());
        options.layers = options.layers.div_ceil(2);
    }
    options.layers = options.layers.max(options.layers_needed());
    if dice.one_in(5) {
        draw_changes(&mut options, dice);
    }
    options
}

/// The same, but that one in three is close to what the grid sends, and one in six is within it.
pub fn often_common(seed: u64) -> Options {
    let mut options = any(seed);
    if !seed.is_multiple_of(3) {
        return options;
    }
    let style = &mut options.style;
    (style.block, style.block_style, style.levels) = ((6, 6), 0, style.levels.min(16));
    style.precincts.clear();
    (options.own_styles, options.own_quantisers) = (BTreeMap::new(), BTreeMap::new());
    (options.tile_styles, options.tile_quantisers) = (BTreeMap::new(), BTreeMap::new());
    options.changes.clear();
    (options.changes_in, options.packed_headers) = (Place::Nowhere, Place::Nowhere);
    (options.has_sop, options.has_eph, options.boxes) = (false, false, Boxes::None);
    options.order %= 2;
    options.interest.clear();
    if seed.is_multiple_of(6) {
        let size = (options.place.width() as u64, options.place.height() as u64);
        options.place = Rect::new(0..size.0, 0..size.1);
        (options.tile_start, options.tile_size) = ((0, 0), size);
        let common = Component {
            depth: 8,
            is_signed: false,
            step: (1, 1),
        };
        options.components.fill(common);
    }
    options
}

/// Pictures that hold next to nothing, in small blocks and in many layers: a precinct has many times more blocks than the file has bytes,
/// and its packets tell of a few of them only.
pub fn hollow(seed: u64) -> Options {
    let dice = &mut Dice::new(seed ^ 0x4011);
    let count = dice.of(&[1, 1, 1, 2, 3, 3, 4, 5]);
    let samples = within(dice, 15..=18) as u32;
    let across = within(dice, 5..=12) as u32;
    let mut side = |most: u64| {
        let start = if dice.one_in(3) { within(dice, 1..=50) } else { 0 };
        start..start + within(dice, most / 2 + 1..=most)
    };
    let place = Rect::new(
        side(1 << across),
        side((1 << (samples - across).min(12)) / (count as u64).div_ceil(2)),
    );
    let is_reversible = dice.one_in(2);
    let mut style = style(dice, is_reversible);
    style.levels = style.levels.min(5);
    style.block = dice.of(&[
        (2, 2),
        (2, 2),
        (2, 2),
        (2, 3),
        (3, 2),
        (3, 3),
        (4, 2),
        (2, 5),
        (2, 10),
        (10, 2),
        (4, 4),
    ]);
    style.precincts = if dice.one_in(4) {
        vec![(8, 9); style.levels as usize + 1]
    } else {
        vec![]
    };
    let quantiser = quantiser(dice, is_reversible);
    // (the blocks are gone through for each layer by the maker, and by any reader that has no better way)
    let layers = dice.of(&[1, 3, 10, 40, 100, 200]);
    let mut options = Options {
        tile_size: (place.columns.end, place.rows.end),
        place,
        components: vec![
            Component {
                depth: 8,
                is_signed: dice.one_in(8),
                step: (1, 1)
            };
            count
        ],
        style,
        quantiser,
        mixes_colours: count >= 3 && dice.one_in(3),
        layers,
        content: Content::Dots,
        has_sop: dice.one_in(6),
        has_eph: dice.one_in(6),
        cuts_passes: dice.one_in(6),
        seed,
        ..Options::default()
    };
    // by position the maker goes from sample to sample
    options.order = dice.below(if samples < 17 { 5 } else { 2 }) as u8;
    if dice.one_in(5) {
        draw_changes(&mut options, dice);
        options.changes.iter_mut().for_each(|change| change.order %= 2);
    }
    options
}
