//! Files of every kind, whole, cut and damaged: whoever makes them, and however, gives the same bytes. The pixels are those of the general
//! decoder, that shares nothing with the fast path but the blocks, and the BC7 blocks those of the encoder when it gets the whole picture.

use super::crew::Crew;
use super::*;
use crate::general;
use crate::picture::Limits;
use crate::single;
use aurora_bc7::{Keep, Level, encode_into, level_size};

/// Every way to make these gives the same. The pixels are `apart` from those of the general decoder at most.
fn all_the_same(orders: &[Order], apart: u8) -> Vec<Option<Shown>> {
    let expected: Vec<Option<Shown>> = orders.iter().map(alone).collect();
    let mut decoder = general::Decoder::default();
    let mut blocks = single::Decoder::new();
    for (number, (order, shown)) in orders.iter().zip(&expected).enumerate() {
        let (mut pixels, limits, want) = (vec![], Limits::default(), general::Want::default());
        let made = decoder.decode((*order.bytes).as_ref(), order.discard, want, &limits, &mut blocks, &mut pixels);
        assert_eq!(made.is_ok(), shown.is_some(), "texture {number}: refused by one only");
        let (Ok(made), Some(shown)) = (made, shown) else { continue };
        assert_eq!(
            (made.alpha.is_some(), made.discard, made.has_enough),
            (shown.has_alpha_channel, shown.discard, shown.is_complete)
        );
        assert_eq!(made.levels, shown.levels);
        let mut usual = shown.pixels.clone();
        if let (Class::Mask, Some(cutoff)) = (shown.alpha, order.want.cutoff) {
            let mut order = order.clone();
            order.want.cutoff = None;
            usual = alone(&order).expect("the same picture").pixels;
            let kept = with_coverage(&shown.levels, usual.clone(), cutoff.into());
            assert!(kept == shown.pixels, "texture {number}: another share of its texels");
        }
        let farthest = pixels.iter().zip(&usual).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(farthest <= Some(apart), "texture {number}: {farthest:?} levels away");
        if let Some(colour) = shown.one_colour {
            assert!(
                shown.pixels.as_chunks::<4>().0.iter().all(|texel| *texel == colour),
                "texture {number}"
            );
        }
        check_packed(shown);
    }

    // each by the one who asks, with others who help
    let shop = Workshop::new();
    Crew::around(
        4,
        |crew| shop.work(&Nobody, crew),
        |crew| {
            for (number, (order, expected)) in orders.iter().zip(&expected).enumerate() {
                let made = shop.one(order.clone(), crew).ok().map(Shown::of);
                assert!(made == *expected, "texture {number} with helpers: {made:?} instead of {expected:?}");
            }
        },
    );
    shop.check_at_rest();
    Arrival::new(orders).check(&Workshop::new(), 1, &expected, "from one worker");
    Arrival::new(orders).check(&Workshop::new(), 5, &expected, "from several");
    Arrival::moody(orders).check(&Workshop::new(), 3, &expected, "from a moody source");
    // blocks change hands whenever they may, and whatever may wait for its turn does
    Arrival::new(orders).check(&Workshop::restless(), 1, &expected, "in a restless workshop");
    Arrival::new(orders).check(&Workshop::restless(), 4, &expected, "from several in a restless workshop");
    expected
}

/// The same picture, but that an alpha test at `cutoff` draws the same share of the texels of every level, or the nearest to it that there
/// is if all the alphas of a level are raised by the same factor: the rule of the viewer.
fn with_coverage(levels: &[Mip], mut pixels: Vec<u8>, cutoff: usize) -> Vec<u8> {
    let mut wanted = None;
    for level in levels {
        let texels = pixels[level.start..][..level.bytes()].as_chunks_mut::<4>().0;
        let count = |from: usize| texels.iter().filter(|texel| usize::from(texel[3]) >= from).count() as f32;
        let share = *wanted.get_or_insert(count(cutoff) / texels.len() as f32);
        let far = |from: usize| (count(from) - share * texels.len() as f32).abs();
        if share == 0.0 || share == 1.0 || count(cutoff) >= share * texels.len() as f32 {
            continue;
        }
        let nearest = (2..=cutoff).fold(1, |nearest, from| if far(from) < far(nearest) { from } else { nearest });
        for texel in texels {
            texel[3] = (usize::from(texel[3]) * cutoff / nearest).min(255) as u8
        }
    }
    pixels
}

/// The blocks are those of the encoder when it gets the whole texture at once, and so is its verdict; but where a strip of a texture with
/// an alpha is opaque, it is encoded without one.
fn check_packed(shown: &Shown) {
    let level = |level: &Mip| {
        (
            level.width as u32,
            level.height as u32,
            &shown.pixels[level.start..][..level.bytes()],
        )
    };
    let levels: Vec<(u32, u32, &[u8])> = shown.levels.iter().map(level).collect();
    let has_alpha = levels[0].2.as_chunks::<4>().0.iter().any(|texel| texel[3] != 255);
    let size_of = |level: &(u32, u32, &[u8])| level_size(level.0, level.1).expect("a level has a size in blocks");
    let size = levels.iter().map(size_of).sum();
    let mut keep = Keep::default();
    let (mut with, mut without) = (vec![0; size], vec![0; size]);
    let is_good = encode_into(&levels, has_alpha, &mut with, &mut keep);
    assert_eq!(is_good, shown.packed.is_some(), "another verdict for {shown:?}");
    let Some(packed) = &shown.packed else { return };
    assert_eq!(packed.len(), size);
    let mut at = 0;
    for level in &levels {
        let place = at..at + size_of(level);
        at = place.end;
        let opaque = Level::new(level.0, level.1, false).expect("a level that has blocks").always();
        opaque.band(0, level.2, &mut without[place.clone()], &mut keep);
        let rows: Vec<&[[u8; 4]]> = level.2.as_chunks::<4>().0.chunks(level.0 as usize).collect();
        for (number, block) in packed[place.clone()].chunks(16).enumerate() {
            let (down, across) = (number / rows[0].len().div_ceil(4), number % rows[0].len().div_ceil(4));
            let mut texels = rows
                .iter()
                .skip(4 * down)
                .take(4)
                .flat_map(|row| row.iter().skip(4 * across).take(4));
            let is_same = |other: &[u8]| other[place.start + 16 * number..][..16] == *block;
            assert!(
                is_same(&with) || is_same(&without) && texels.all(|texel| texel[3] == 255),
                "another block at {across}, {down} of a level of {} x {} in {shown:?}",
                level.0,
                level.1
            );
        }
    }
}

/// A square picture of one colour, but for so many blocks of 4 x 4 texels, spread over all of it, that BC7 harms: noise, that adds up to
/// nothing in each of their quarters. So nothing is left of it once the picture is halved.
fn harmed_file(side: usize, count: usize) -> Vec<u8> {
    let mut dice = Dice::new(9);
    let mut pixels = vec![128; 3 * side * side];
    for block in 0..count {
        let row = block * (side / 4) / count;
        // (of more than 1,024 blocks, the encoder looks at one in four, slantwise)
        let column = 4 * (7 * block % (side / 16)) + 2 * row % 4;
        let [left, top] = [4 * column, 4 * row];
        for quarter in 0..4 {
            for component in 0..3 {
                let [direction, first] = [dice.below(3), dice.below(2)];
                for texel in 0..4 {
                    let [x, y] = [texel % 2, texel / 2];
                    let is_high = [x, y, x + y][direction] % 2 == first;
                    let place = (top + quarter / 2 * 2 + y) * side + left + quarter % 2 * 2 + x;
                    pixels[3 * place + component] = if is_high { 255 } else { 1 };
                }
            }
        }
    }
    let picture = encode::Picture {
        width: side,
        height: side,
        components: 3,
        pixels: &pixels,
    };
    encode(&picture, true, TextureContent::Colour).expect("a picture that the encoder takes")
}

/// Blocks may harm one in a hundred of the blocks of a level: of all of them, wherever they are, and whoever has made them.
#[test]
fn the_verdict_is_that_of_the_whole_picture() {
    // (the largest one is made in several packs)
    let orders = [(64, 2), (64, 3), (128, 10), (128, 11), (256, 10), (256, 11)].map(|(side, count)| wanted(&harmed_file(side, count), 0));
    let made = all_the_same(&orders, 0);
    let is_packed: Vec<bool> = made.iter().flatten().map(|shown| shown.packed.is_some()).collect();
    assert_eq!(is_packed, [true, false, true, false, true, false]);
}

/// Those that are pictures.
fn count(made: &[Option<Shown>]) -> usize {
    made.iter().flatten().count()
}

#[test]
fn large_ones() {
    let sizes = [[512, 300], [260, 517], [64, 640], [700, 33], [177, 193]];
    for is_lossless in [false, true] {
        let mut orders = vec![];
        for (seed, size) in sizes.into_iter().enumerate() {
            let file = file(seed as u64, size, 3 + seed % 2, is_lossless);
            orders.extend([0, 1, 3].map(|discard| wanted(&file, discard)));
        }
        let made = all_the_same(&orders, u8::from(!is_lossless));
        assert!(count(&made) == orders.len() && made.iter().flatten().all(|shown| shown.record.is_some()));
        assert!(made.iter().flatten().any(|shown| matches!(shown.alpha, Class::Mask)));
    }
}

/// Large ones with an alpha of every kind, that go in blocks.
#[test]
fn large_ones_with_an_alpha() {
    let kinds = [(6, [260, 516]), (3, [260, 516]), (4, [128, 340])];
    for is_lossless in [false, true] {
        let orders = kinds.map(|(seed, size)| wanted(&file(seed, size, 4, is_lossless), 0));
        let made = all_the_same(&orders, u8::from(!is_lossless));
        let found: Vec<_> = made.iter().flatten().map(|shown| (shown.alpha, shown.packed.is_some())).collect();
        assert_eq!(found, [(Class::Opaque, true), (Class::Blend, true), (Class::Mask, true)]);
    }
}

#[test]
fn small_ones() {
    let mut dice = Dice::new(3);
    let mut orders = vec![];
    for seed in 0..60 {
        let size = [1 + dice.below(90), 1 + dice.below(90)];
        let file = file(100 + seed, size, 1 + dice.below(5), dice.one_in(3));
        orders.push(wanted(&file, dice.below(4) as u32));
    }
    assert_eq!(count(&all_the_same(&orders, 1)), orders.len());
}

/// What the fast path leaves to the general decoder, at once or in the middle, is made in the same way as the rest, and nobody sees a
/// difference, but that it leaves no record.
#[test]
fn those_for_the_general_decoder() {
    let mut orders = vec![];
    for (seed, size) in [[200, 168], [64, 64], [300, 90]].into_iter().enumerate() {
        let of = |is_lossless| file(seed as u64, size, 3 + seed % 2, is_lossless);
        let (one, other) = (rare(&of(seed == 1)), loud(of(false)));
        orders.extend([0, 1].map(|discard| wanted(&one, discard)));
        orders.push(wanted(&other, 0));
    }
    let made = all_the_same(&orders, 0);
    assert!(count(&made) == orders.len() && made.iter().flatten().all(|shown| shown.record.is_none()));
}

/// Another file behind the end of a file, whole or not, is not its own.
#[test]
fn what_follows_a_file_does_not_count() {
    for seed in 0..6 {
        let of = |seed| file(seed, [100 + 30 * (seed as usize % 7), 150], 3, seed % 3 == 0);
        let (file, other) = (of(seed), of(seed + 6));
        let usual = alone(&wanted(&file, 0));
        for rest in [&other[..], &other[..other.len() / 2], &other[70..], &[0; 9]] {
            assert_eq!(
                alone(&wanted(&[&file[..], rest].concat(), 0)),
                usual,
                "file {seed}, {} bytes behind it",
                rest.len()
            );
        }
    }
}

/// Cut, damaged, empty: no panic, and the same answer from all.
#[test]
fn hostile_ones() {
    let mut dice = Dice::new(77);
    let files: Vec<Vec<u8>> = (0..6)
        .map(|seed| {
            file(
                seed,
                [100 + 47 * seed as usize, 340 - 31 * seed as usize],
                3 + seed as usize % 2,
                seed % 3 == 0,
            )
        })
        .collect();
    let mut orders = [&[][..], &[0xFF], b"not a picture at all, by any means", &files[0][..60]]
        .map(|bytes| wanted(bytes, 0))
        .to_vec();
    for number in 0..60 {
        let mut bytes = files[number % files.len()].clone();
        if number % 3 == 0 {
            bytes.truncate(dice.below(bytes.len()));
        } else {
            // in the headers, or anywhere
            let end = if number % 3 == 1 { 250 } else { bytes.len() };
            for _ in 0..1 + dice.below(6) {
                bytes[4 + dice.below(end - 4)] ^= 1 << dice.below(8);
            }
        }
        orders.push(wanted(&bytes, dice.below(3) as u32));
    }
    let made = all_the_same(&orders, 1);
    assert!((20..60).contains(&count(&made)), "{} pictures", count(&made));
}

/// A cut file that says that it is complete at a size gives what the whole one does.
#[test]
fn a_part_that_is_enough_gives_the_whole_picture() {
    let (mut complete, mut others) = (0, 0);
    for seed in 0..5 {
        let file = file(seed, [150 + 60 * seed as usize, 200], 3, seed == 2);
        for discard in 0..4 {
            let whole = alone(&wanted(&file, discard)).expect("a good file").picture();
            assert!(whole.is_complete);
            for eighths in 1..8 {
                match alone(&wanted(&file[..file.len() * eighths / 8], discard)) {
                    Some(part) if part.is_complete => {
                        complete += 1;
                        assert!(
                            part.picture() == whole,
                            "file {seed}, {eighths} eighths of it, {discard} times halved"
                        );
                    }
                    _ => others += 1,
                }
            }
        }
    }
    assert!(complete > 10 && others > 10, "{complete} complete, {others} not");
}

/// A first row of one colour does not make a picture of one colour.
#[test]
fn not_of_one_colour() {
    let mut dice = Dice::new(8);
    let pixels: Vec<u8> = (0..3 * 16 * 16)
        .map(|place| if place < 3 * 16 { 90 } else { dice.bits() as u8 })
        .collect();
    let picture = encode::Picture {
        width: 16,
        height: 16,
        components: 3,
        pixels: &pixels,
    };
    let file = encode(&picture, true, TextureContent::Colour).expect("a picture that the encoder takes");
    let made = all_the_same(&[wanted(&file, 0)], 0);
    assert!(made.iter().flatten().all(|shown| shown.one_colour.is_none()));
}

/// A picture of one colour, in its size or as 4 x 4 texels.
#[test]
fn of_one_colour() {
    let colour = [200, 13, 77, 255];
    for is_lossless in [false, true] {
        let file = plain_file([256, 128], &colour, is_lossless);
        // (in the smallest size that a file has, the pixels alone say so; and an odd size has no blocks)
        let mut orders = [0, 2, 5].map(|discard| wanted(&file, discard)).to_vec();
        orders.push(wanted(&plain_file([30, 17], &colour, is_lossless), 0));
        let made = all_the_same(&orders, u8::from(!is_lossless));
        assert_eq!(count(&made), orders.len());
        let want = Want {
            small_flat: true,
            ..Want::default()
        };
        let small = alone(&Order { want, ..order(&file) }).expect("a good file");
        let found = small.one_colour.expect("one colour");
        assert!(
            found
                .iter()
                .zip(colour)
                .all(|(found, exact)| found.abs_diff(exact) <= u8::from(!is_lossless))
        );
        assert!(made.iter().flatten().all(|shown| shown.one_colour == Some(found)));
        let sizes: Vec<_> = small.levels.iter().map(|level| (level.width, level.height)).collect();
        assert_eq!(sizes, [(4, 4), (2, 2), (1, 1)]);
        assert_eq!(
            (small.pixels, small.packed.map(|packed| packed.len())),
            (found.repeat(16 + 4 + 1), Some(48))
        );
    }
}
