//! The encoder says what a reader of its blocks would find, and leaves the alpha as it
//! has to be.

use super::{
    pictures::{Dice, PICTURES, hair, halves, image, just_under_opaque},
    reference::{block, judge, read},
    size_of, views,
};
use crate::{
    chain::{How, encode_on},
    processor::Processor,
    rule::Looked,
    *,
};

#[test]
fn the_count_and_the_verdict_are_those_of_a_reader() {
    let mut keep = Keep::default();
    let (mut kept, mut refused, mut off) = (0, 0, 0);
    for picture in PICTURES.iter() {
        let (name, keep_alpha) = (picture.name, picture.keep_alpha);
        let levels = picture.levels();
        let mut is_harmed = false;
        for (width, height, texels) in &levels {
            let level = Level::new(*width, *height, keep_alpha).unwrap();
            let mut blocks = vec![0; level_size(*width, *height).unwrap()];
            let found = level.always().band(0, texels, &mut blocks, &mut keep);
            let judged = judge(texels, *width, *height, &blocks, keep_alpha);
            assert_eq!((found, 0), (judged.off, judged.wrong_alpha), "{name}, {width} x {height}");
            assert_eq!(level.may(), judged.looked / 100, "{name}, {width} x {height}");
            assert_eq!(level.always().may(), u32::MAX);
            is_harmed |= judged.is_harmed();
            off += found;
        }
        let is_kept = !is_harmed && picture.width.is_multiple_of(4) && picture.height.is_multiple_of(4);
        assert_eq!(encode_chain(&levels, keep_alpha).is_some(), is_kept, "{name}");
        for processor in Processor::all() {
            let how = How {
                processor,
                keep_alpha,
                may_refuse: true,
            };
            let done = encode_on(how, &views(&levels), &mut vec![0; size_of(&levels)], &mut keep);
            assert_eq!(done, !is_harmed, "{name}, {processor:?}");
        }
        kept += u32::from(is_kept);
        refused += u32::from(is_harmed);
    }
    assert!(
        kept >= 12 && refused >= 6 && off > 400,
        "{kept} kept, {refused} refused, {off} blocks off: the pictures do not try the rule"
    );
}

#[test]
fn the_rule_looks_at_every_block_of_a_small_level_and_at_one_in_four_of_a_large_one() {
    for (width, height, expected) in [
        (28, 36, 0),
        (32, 32, 64),
        (36, 44, 99),
        (40, 40, 100),
        (31, 584, 7 * 146),
        (31, 1000, 500),
        (128, 128, 1024),
        (132, 132, 281),
        (131, 146, 288),
        (508, 256, 2048),
        (1024, 8, 512),
        (3, 4096, 0),
    ] {
        let looked = Looked::at(width, height);
        let blocks = (0..height.div_ceil(4)).flat_map(|row| (0..width.div_ceil(4)).map(move |column| (column, row)));
        let these: Vec<_> = blocks.filter(|(column, row)| looked.has(*column, *row)).collect();
        assert_eq!(these.len(), expected, "{width} x {height}");
        assert_eq!(looked.may_be_off() as usize, expected / 100, "{width} x {height}");
        assert!(these.iter().all(|(column, row)| 4 * column + 4 <= width && 4 * row + 4 <= height));
    }
}

/// Blocks that no form holds, among others that are exact.
fn with_bad_blocks(count: usize) -> Vec<u8> {
    let mut dice = Dice(23);
    let mut texels = image(256, 256, |x, y| [(x / 4) as u8, (y / 4) as u8, 90, 255]);
    let looked = Looked::at(256, 256);
    let blocks = (0..64).flat_map(|row| (0..64).map(move |column| (column, row)));
    for (column, row) in blocks.filter(|(column, row)| looked.has(*column, *row)).step_by(17).take(count) {
        for i in 0..16 {
            let at = ((4 * row + i / 4) * 256 + 4 * column + i % 4) as usize;
            let [red, green, blue, _] = dice.texel().map(|value| if value < 128 { 0 } else { 255 });
            texels.as_chunks_mut::<4>().0[at] = [red, green, blue, 255];
        }
    }
    texels
}
#[test]
fn one_block_in_a_hundred_may_be_off_and_not_one_more() {
    let may = Looked::at(256, 256).may_be_off() as usize;
    assert_eq!(may, 10);
    for (count, is_kept) in [(may, true), (may + 1, false)] {
        let texels = with_bad_blocks(count);
        let blocks = &encode_opaque(&[(256, 256, texels.clone())])[0].2;
        assert_eq!(judge(&texels, 256, 256, blocks, false).off as usize, count);
        assert_eq!(encode_chain(&[(256, 256, texels)], false).is_some(), is_kept, "{count} blocks off");
    }
}

/// None of these 99 blocks may be off. The bad one is read where it is, or gathered with others, or the last to be made.
#[test]
fn one_bad_block_anywhere_refuses_the_level() {
    let mut dice = Dice(41);
    for keep_alpha in [false, true] {
        for bad in 0..=99 {
            let texels = image(36, 44, |x, y| {
                if y / 4 * 9 + x / 4 == bad {
                    dice.texel().map(|value| if value < 128 { 1 } else { 254 })
                } else {
                    [2 * x as u8, 2 * y as u8, 90, (200 + x + y / 2) as u8]
                }
            });
            assert_eq!(encode_chain(&[(36, 44, texels)], keep_alpha).is_some(), bad == 99, "block {bad}");
        }
    }
}

#[test]
fn one_bad_level_anywhere_refuses_the_chain() {
    let mut dice = Dice(29);
    let mut levels = halves(128, 128, image(128, 128, |_, _| [80, 90, 100, 255]));
    assert!(encode_chain(&levels, false).is_some());
    for i in 0..levels.len() {
        let (width, height, texels) = &mut levels[i];
        let noise = image(*width, *height, |_, _| dice.texel());
        let before = std::mem::replace(texels, noise);
        // (below 32 by 32 a level is not looked at)
        assert_eq!(encode_chain(&levels, false).is_none(), i < 3, "level {i}");
        levels[i].2 = before;
    }
}

/// The colour is never more than a level off, and the whole block exact as far as `one_colour` says that the format goes.
#[test]
fn one_colour_under_a_soft_alpha_comes_out_exact() {
    let mut dice = Dice(3);
    let mut keep = Keep::default();
    let mut seen = [0; 2];
    for round in 0..1500 {
        // (0 and 255 leave less room to the endpoints)
        let colour: [u8; 3] = std::array::from_fn(|_| {
            let any = dice.byte();
            [0, 255, any, any, any][dice.below(5) as usize]
        });
        let range = if round % 4 < 3 { dice.below(15) } else { dice.below(256) };
        // (so do they in the alpha: they may not move)
        let least = match dice.below(4) {
            0 => 0,
            1 => 255 - range,
            _ => dice.below(256 - range),
        };
        let most = least + range;
        let few: [u32; 4] = std::array::from_fn(|_| least + dice.below(range + 1));
        let is_one_of_few = dice.below(2) == 0;
        let texels = image(32, 4, |_, _| {
            let [red, green, blue] = colour;
            let any = least + dice.below(range + 1);
            [red, green, blue, if is_one_of_few { few[any as usize % 4] } else { any } as u8]
        });
        let mut blocks = [0; 8 * 16];
        let level = Level::new(32, 4, true).unwrap().always();
        level.band(0, &texels, &mut blocks, &mut keep);
        assert_eq!(judge(&texels, 32, 4, &blocks, true).wrong_alpha, 0);

        let same_low_bit = colour.iter().all(|value| value % 2 == colour[0] % 2);
        let ends = u32::from(colour.contains(&0)) + u32::from(colour.contains(&255));
        let is_exact = range <= 3
            || same_low_bit && range <= 13 && least >= 1 && most <= 254
            || ends < 2 && range <= 6 - ends && least >= 4 + ends && most <= 251 - ends;
        seen[usize::from(is_exact)] += 1;
        for (column, blocks) in blocks.as_chunks().0.iter().enumerate() {
            let (source, shown) = (block(&texels, 32, 4, column as u32, 0), read(blocks));
            assert!(!is_exact || source == shown, "{colour:?}, alpha from {least} to {most}");
            for (source, shown) in source.iter().zip(&shown) {
                let off: [u8; 4] = std::array::from_fn(|channel| source[channel].abs_diff(shown[channel]));
                let alpha_off = if range <= 6 { 1 } else { 9 };
                assert!(off[..3].iter().all(|off| *off <= 1) && off[3] <= alpha_off, "{source:?}, {shown:?}");
            }
        }
    }
    assert!(seen.iter().all(|count| *count > 300), "{seen:?}");
}

#[test]
fn alpha_just_under_opaque_never_comes_out_opaque() {
    for alpha in 250..255 {
        let levels = halves(64, 64, image(64, 64, |x, y| [4 * x as u8, 4 * y as u8, 90, alpha]));
        for (width, height, blocks) in encode_chain(&levels, true).expect("smooth") {
            let shown = decode_level(&blocks, width, height).unwrap();
            let most = shown.as_chunks::<4>().0.iter().map(|texel| texel[3]).max();
            assert!(most < Some(255), "alpha {alpha}, {width} x {height}: {most:?}");
        }
    }
    // the same when it varies from one texel to the next, under one colour
    let texels = just_under_opaque();
    let blocks = encode_chain(&[(128, 64, texels)], true).expect("nearly one texel for each block");
    let shown = decode_level(&blocks[0].2, 128, 64).unwrap();
    assert!(shown.as_chunks::<4>().0.iter().all(|texel| (249..255).contains(&texel[3])));
}

#[test]
fn an_alpha_of_0_or_255_stays_whatever_the_colours() {
    let mut dice = Dice(31);
    // opaque but for one corner, over colours that need two lines
    let corner = image(64, 64, |x, y| {
        let [red, ..] = dice.texel();
        [red / 4 + 3 * x as u8, 3 * y as u8, 90, if x + y < 4 { 0 } else { 255 }]
    });
    for texels in [image(64, 64, hair), corner] {
        let levels = halves(64, 64, texels);
        let chain = encode_chain(&levels, true).expect("soft enough");
        for ((width, height, texels), (_, _, blocks)) in levels.iter().zip(&chain) {
            assert_eq!(judge(texels, *width, *height, blocks, true).wrong_alpha, 0, "{width} x {height}");
        }
    }
}

#[test]
fn colours_that_nobody_sees_harm_nothing() {
    let mut dice = Dice(37);
    let texels = image(64, 64, |x, y| {
        let [red, green, blue, _] = dice.texel();
        if x < 32 { [red, green, blue, 0] } else { [200, y as u8, 50, 255] }
    });
    let chain = vec![(64, 64, texels)];
    assert!(encode_chain(&chain, true).is_some());
    // the same ones are seen when the alpha does not count
    assert!(encode_chain(&chain, false).is_none());
}
