//! What a file of the maker shows: samples made up for its options.

use super::options::{Content, Options};
use super::within;
use crate::witness::blocks::Dice;

/// Above that, a file of many components shows something in the first ones only, or it would take minutes to make.
const MANY_SAMPLES: usize = 2_000_000;
const SHOWN: usize = 8;

/// The samples of each component on its own grid, row after row, over the whole range that the options leave them.
pub fn samples(options: &Options) -> Vec<Vec<i64>> {
    let dice = &mut Dice::new(options.seed ^ 77);
    let areas = (0..options.components.len()).map(|component| options.area(component));
    let areas: Vec<_> = areas.collect();
    let is_heavy = areas.iter().map(|area| area.width() * area.height()).sum::<usize>() > MANY_SAMPLES;
    let mut all = vec![];
    for (number, (component, area)) in options.components.iter().zip(&areas).enumerate() {
        let most = component.depth.min(options.most_bits);
        let bits = (most - options.spare_bits.min(component.depth - 1)).max(1);
        let middle = if component.is_signed { 0 } else { 1i64 << (component.depth - 1) };
        let (lowest, range) = (middle - (1 << (bits - 1)), 1i64 << bits);
        let wave = (within(dice, 1..=9) as f64 / 60.0, within(dice, 1..=9) as f64 / 60.0);
        let noise = dice.of(&[0, 0, 1, 8]);
        let one_value = within(dice, 0..=range as u64 - 1) as i64;
        let content = if is_heavy && number >= SHOWN {
            Content::OneValue
        } else {
            options.content
        };
        if content == Content::Dots {
            let mut dots = vec![middle; area.width() * area.height()];
            for _ in 0..dice.below(10) {
                let place = dice.below(dots.len());
                dots[place] = lowest + within(dice, 0..=range as u64 - 1) as i64;
            }
            all.push(dots);
            continue;
        }
        let sample = |(column, row): (u64, u64)| {
            let value = match content {
                Content::OneValue => one_value,
                Content::Noise => within(dice, 0..=range as u64 - 1) as i64,
                Content::Shapes | Content::Dots => {
                    let (x, y) = (
                        (column - area.columns.start) * component.step.0,
                        (row - area.rows.start) * component.step.1,
                    );
                    let slope = (x as f64 * wave.0 + number as f64).sin() * (y as f64 * wave.1).cos();
                    let grain = if noise > 0 {
                        within(dice, 0..=(range as u64 * noise / 16).max(1))
                    } else {
                        0
                    };
                    let edge = if (x / 13 + y / 11).is_multiple_of(5) { range / 3 } else { 0 };
                    let value = ((slope * 0.6 + 0.5) * range as f64) as i64 + grain as i64 + edge;
                    value.clamp(0, range - 1)
                }
            };
            value + lowest
        };
        all.push(area.places().map(sample).collect());
    }
    all
}
