//! Nobody counts what the first look writes: it has to know by itself that none of it is off.

use super::*;
/// (any set of instructions would do that every PC has: they all give the same blocks)
#[cfg(target_arch = "aarch64")]
use crate::wide::Neon as Usual;
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
use crate::wide::Portable as Usual;
#[cfg(target_arch = "x86_64")]
use crate::wide::Sse2 as Usual;
use crate::{
    Keep, Level, decode_level,
    encode::ORDER,
    processor::Processor,
    tests::{
        pictures::{Dice, image},
        reference::read,
    },
};

type Colours = [[u8; 3]; 16];

/// What the kernel makes of a block and what it says of it.
struct Looked {
    shown: Colours,
    is_done: bool,
    is_one_colour: bool,
}

/// The kernel on 64 blocks.
fn look_at(blocks: &[Colours]) -> Vec<Looked> {
    let mut texels = [[255u8; 16 * BATCH]; 4];
    for (i, colours) in blocks.iter().enumerate() {
        for (j, colour) in colours.iter().enumerate() {
            texels[j / 4][16 * i + 4 * (j % 4)..][..3].copy_from_slice(colour);
        }
    }
    let mut out = [[[0u8; 16]; LANES]; GROUPS];
    let mut seen = Seen::NOTHING;
    let from: [*const u8; GROUPS] = std::array::from_fn(|n| texels.as_flattened()[16 * LANES * n..].as_ptr());
    let to: [*mut u8; GROUPS] = out.each_mut().map(|group| group.as_mut_ptr().cast());
    // SAFETY: every PC of this kind has these instructions; four rows of 64 blocks, and room for them.
    unsafe { look::<Usual, false>(&from, 16 * BATCH, &to, GROUPS, &mut seen) };
    let of_block = |(i, block): (usize, &[u8; 16])| {
        let lane = ORDER.iter().position(|block| *block == i % LANES).unwrap();
        Looked {
            shown: read(block).map(|[red, green, blue, _]| [red, green, blue]),
            is_done: seen.is_done[i / LANES] >> lane & 1 == 1,
            is_one_colour: seen.one_colour[i / LANES] >> lane & 1 == 1,
        }
    };
    out.as_flattened().iter().enumerate().map(of_block).collect()
}

/// The largest error of a value.
fn off(colours: &Colours, shown: &Colours) -> u8 {
    let values = colours.as_flattened().iter().zip(shown.as_flattened());
    values.map(|(value, shown)| value.abs_diff(*shown)).max().unwrap()
}

/// How far off a value of this block can be, before the card rounds it, by what the comments of `look` say and without its short
/// cuts. The line is the one that it makes.
fn can_be_off(colours: &Colours) -> f64 {
    let mean = |values: [f64; 16]| values.iter().sum::<f64>() / 16.;
    let channels: [[f64; 16]; 3] = std::array::from_fn(|channel| colours.map(|colour| f64::from(colour[channel])));
    let brightness = colours.map(|colour| colour.iter().map(|value| f64::from(*value)).sum::<f64>());
    let least = brightness.iter().copied().fold(f64::MAX, f64::min);
    let range = brightness.iter().copied().fold(0., f64::max) - least;
    let by = (61_440. / range).round_ties_even().min(32_767.);
    let index = brightness.map(|value| (8. * (value - least) * by / 32_768. + 0.5).floor());
    let middle = mean(index);
    let squares = index.iter().map(|index| (index - middle).powi(2)).sum::<f64>().max(1. / 16.);
    let slope = |values: [f64; 16]| values.iter().zip(index).map(|(value, index)| value * (index - middle)).sum::<f64>() / squares;

    let slopes = channels.map(slope);
    let all: f64 = slopes.iter().sum();
    // the brightness of a texel, in steps, from the line
    let from_line = |i: usize| (brightness[i] - mean(brightness)) - all * (index[i] - middle);
    assert!((0..16).all(|i| from_line(i).abs() <= 1.2 * all), "{colours:?}");

    let left: f64 = [0, 2]
        .map(|channel| {
            let differences = std::array::from_fn(|i| channels[channel][i] - channels[1][i]);
            let around = differences.iter().map(|value| (value - mean(differences)).powi(2)).sum::<f64>();
            around - slope(differences).powi(2) * squares
        })
        .iter()
        .sum();
    let ends = [0, 1, 2].map(|channel| {
        let first = mean(channels[channel]) - slopes[channel] * middle;
        let outwards = 0.1f64.copysign(slopes[channel]);
        [(first - 1.) / 2. - outwards, (first + 15. * slopes[channel] - 1.) / 2. + outwards].map(f64::round_ties_even)
    });
    let is_ordered = ends
        .iter()
        .map(|[first, last]| last.clamp(0., 127.) - first.clamp(0., 127.))
        .sum::<f64>()
        > 0.;
    let cut = ends.map(|ends| ends.map(|end| 2. * (end - end.clamp(0., 127.)).abs()));
    let cuts = [0, 1].map(|end| cut.iter().map(|channel| channel[end]).sum::<f64>());

    let worst = [0, 1, 2].map(|channel| {
        let (slope, share) = (slopes[channel].abs(), slopes[channel] / all);
        let of_ends = |cut: f64| 2.4 * share.abs() + 1.2 * (1. - share).abs() + cut * share.abs().max((1. - share).abs());
        let inside = |end: usize| (share - 1. / 3.).abs() * 1.2 * all + 0.0936 * 7.5 * (slope + 0.16) + of_ends(cuts[end]);
        let beyond = |end: usize| 0.4 * all + 1.2 + cuts[end];
        let of_a_place = inside(0).max(inside(1)).max(beyond(0)).max(beyond(1));
        let with_any_index = 0.4 * all + 15. * slope + 1.2 + cut[channel][0].max(cut[channel][1]);
        if is_ordered {
            of_a_place.min(with_any_index)
        } else {
            with_any_index
        }
    });
    (15. / 16. * 5. / 9. * left.max(0.)).sqrt() + worst.into_iter().fold(0., f64::max)
}

/// Blocks of colours along a line, more or less, near the limit for many of them.
fn some_blocks(dice: &mut Dice) -> Vec<Colours> {
    (0..BATCH)
        .map(|_| {
            let first: [i32; 3] = std::array::from_fn(|_| match dice.below(4) {
                0 => dice.below(6) as i32,
                1 => 255 - dice.below(6) as i32,
                _ => dice.below(256) as i32,
            });
            let most = [3, 40, 120, 255][dice.below(4) as usize];
            let (all, apart) = (dice.around(most), [0, 9, 60, 255][dice.below(4) as usize]);
            let gain: [i32; 3] = std::array::from_fn(|_| all + dice.around(apart));
            let grain = [0, 1, 4, 12][dice.below(4) as usize];
            // sixteen places, a few, or two; halfway between two steps for some, where an index is the furthest from its texel
            let places = [30, 3, 1][dice.below(3) as usize];
            let few: [i32; 4] = std::array::from_fn(|_| dice.below(31) as i32);
            std::array::from_fn(|_| {
                let place = match places {
                    30 => dice.below(31) as i32,
                    3 => few[dice.below(4) as usize],
                    _ => 30 * dice.below(2) as i32,
                };
                std::array::from_fn(|channel| (first[channel] + gain[channel] * place / 30 + dice.around(grain)).clamp(0, 255) as u8)
            })
        })
        .collect()
}

/// Blocks whose colours turn while they hardly get lighter: the endpoints of many of them have the same brightness once they are
/// rounded.
fn turning_blocks(dice: &mut Dice) -> Vec<Colours> {
    (0..BATCH)
        .map(|_| {
            let first: [i32; 3] = std::array::from_fn(|_| 40 + dice.below(170) as i32);
            // from one endpoint to the other, in levels: the brightness of all, the red and the green
            let (all, turn) = (1 + dice.below(8) as i32, dice.around(16));
            let gain = [turn, all - turn, 0];
            let grain = dice.below(5) as i32;
            let turned = dice.below(3) as usize;
            std::array::from_fn(|_| {
                let place = dice.below(31) as i32;
                // (the brightness does not see it)
                let astray = dice.around(grain);
                let colour: [i32; 3] = std::array::from_fn(|channel| {
                    first[channel] + (gain[channel] * place + 15).div_euclid(30) + [astray, -astray, 0][channel]
                });
                std::array::from_fn(|channel| colour[(channel + turned) % 3] as u8)
            })
        })
        .collect()
}

#[test]
fn no_block_that_nobody_counts_is_off() {
    let mut dice = Dice(181);
    let (mut written, mut most, mut near) = (0, 0f64, 0);
    for round in 0..1200 {
        let blocks = if round % 3 < 2 {
            some_blocks(&mut dice)
        } else {
            turning_blocks(&mut dice)
        };
        for (colours, looked) in blocks.iter().zip(look_at(&blocks)) {
            let can_be = can_be_off(colours);
            // (true of every line, those that are not worth writing too)
            assert!(f64::from(off(colours, &looked.shown)) <= can_be + 0.5, "{colours:?}, {can_be}");
            assert_eq!(
                looked.is_one_colour,
                colours.iter().all(|colour| *colour == colours[0]),
                "{colours:?}"
            );
            if looked.is_done {
                assert!(can_be <= 16.5, "{colours:?}, {can_be}");
                (written, most) = (written + 1, most.max(can_be));
                near += u32::from(can_be > 15.);
            }
        }
    }
    assert!(
        written > 15_000 && near > 50 && most > 16.,
        "{written} written, {near} near the limit, the nearest at {most}: the blocks do not try it"
    );
}

#[test]
fn a_block_that_hardly_moves_is_written_at_the_first_look() {
    let mut dice = Dice(191);
    for _ in 0..100 {
        let blocks: Vec<Colours> = (0..BATCH)
            .map(|_| {
                let first: [u8; 3] = std::array::from_fn(|_| dice.below(255) as u8);
                std::array::from_fn(|_| first.map(|value| value + dice.below(2) as u8))
            })
            .collect();
        for (colours, looked) in blocks.iter().zip(look_at(&blocks)) {
            assert!(looked.is_done || looked.is_one_colour, "{colours:?}");
            assert!(looked.is_one_colour || off(colours, &looked.shown) <= 2, "{colours:?}");
        }
    }
}

/// Colours that turn and hardly get lighter: they are near their line, but the brightness does not say where. The endpoints of the
/// first two blocks have the same one, once they are rounded; the colours of the others move by three levels, and more than any
/// place on the line would do for.
#[test]
fn what_the_brightness_cannot_place_is_left_to_the_next_kernel() {
    let blocks: [(&[[u8; 3]], [usize; 16]); 4] = [
        (
            &[[46, 211, 108], [47, 208, 109], [48, 205, 110], [49, 202, 111], [51, 198, 112]],
            [4, 0, 3, 2, 1, 2, 2, 2, 1, 3, 1, 1, 2, 3, 2, 2],
        ),
        (
            &[[192, 106, 62], [199, 104, 59], [202, 104, 58], [206, 103, 56]],
            [0, 3, 2, 1, 0, 3, 1, 0, 1, 3, 2, 0, 3, 0, 3, 2],
        ),
        (
            &[[167, 197, 178], [168, 197, 177], [168, 197, 178], [169, 197, 176], [170, 197, 175]],
            [0, 0, 2, 1, 0, 1, 1, 1, 1, 3, 2, 3, 3, 3, 3, 4],
        ),
        (
            &[
                [85, 155, 30],
                [86, 155, 30],
                [86, 156, 29],
                [86, 157, 28],
                [87, 157, 28],
                [87, 158, 27],
            ],
            [5, 4, 4, 1, 2, 5, 1, 3, 0, 4, 4, 2, 4, 3, 3, 0],
        ),
    ];
    let blocks = blocks.map(|(colours, which)| which.map(|i| colours[i]));
    for (colours, looked) in blocks.iter().zip(look_at(&blocks)) {
        assert!(!looked.is_done, "{colours:?} is shown as {:?}", looked.shown);
    }
}

/// Eight blocks that have the same texel everywhere are written at once: one that is astray is missed nowhere, in no channel, and
/// each has the texel of its own place.
#[test]
fn eight_blocks_of_one_texel_are_told_from_all_others() {
    // groups of 32 by 4 texels, one in two with a texel astray: every place, every channel
    let (width, height) = (256, 512);
    for keep_alpha in [false, true] {
        let texel = |x: u32, y: u32| {
            let group = y / 4 * 8 + x / 32;
            let mut texel = [90, 70, 200, 140];
            // (another one than two groups before, by one channel or two)
            texel[(group / 2 % 4) as usize] += (group / 8 % 50) as u8;
            let (place, channel) = (group / 2 % 128, group / 256);
            if group % 2 == 1 && (y % 4) * 32 + x % 32 == place {
                texel[channel as usize] -= 60;
            }
            texel
        };
        let texels = image(width, height, texel);
        let level = Level::new(width, height, keep_alpha).unwrap().always();
        for processor in Processor::all() {
            let mut blocks = vec![0; height as usize / 4 * level.row_size()];
            level.band_on(processor, 0, &texels, &mut blocks, &mut Keep::default());
            let shown = decode_level(&blocks, width, height).unwrap();
            for (i, (shown, texel)) in shown.as_chunks::<4>().0.iter().zip(texels.as_chunks::<4>().0).enumerate() {
                let is_even = i % 256 / 32 % 2 == 0;
                let alpha = if keep_alpha { texel[3] } else { 255 };
                let wanted = [texel[0], texel[1], texel[2], alpha];
                let off = (0..4).map(|channel| wanted[channel].abs_diff(shown[channel])).max();
                let most = if is_even { 0 } else { 3 };
                assert!(off <= Some(most), "{processor:?}, texel {i}: {wanted:?} is {shown:?}");
            }
        }
    }
}
