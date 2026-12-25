//! The strips against a model: any size, any number of levels, by the loops of every processor, in order and alone.

mod limits;
mod model;
mod neighbours;
mod smaller_sizes;
mod trial;

use super::colour::{Counts, Paint};
use super::layout::Shape;
use super::loops::Loops;
use super::*;
use crate::block::{Cell, SIDE};
use crate::processor::Processor;
use crate::witness::blocks::Dice;
use model::{LARGEST, Picture, UNIT, pixel};
use trial::{Trial, copy, makers};

#[test]
fn every_small_side_is_right() {
    let (mut dice, mut makers) = (Dice::new(1), makers());
    for (side, levels) in (1..=40).flat_map(|side| (0..=5).map(move |levels| (side, levels))) {
        for size in [[side, 1 + dice.below(30)], [1 + dice.below(30), side]] {
            Trial::new(&mut dice, size, levels, 200).check(&mut makers, &mut dice);
        }
    }
}

/// The mirror of a last tile of a few columns reaches back into the tile before. No picture of the grid has one: their sides are powers of
/// two.
#[test]
fn a_few_columns_or_rows_past_whole_tiles_are_right() {
    let (mut dice, mut makers) = (Dice::new(4), makers());
    // one tile and a bit in the finest level, then in the one above
    for (side, levels) in (126..=134)
        .chain(254..=266)
        .flat_map(|side| (1..=3).map(move |levels| (side, levels)))
    {
        for size in [[side, 1 + dice.below(12)], [1 + dice.below(12), side]] {
            Trial::new(&mut dice, size, levels, 200).check(&mut makers, &mut dice);
        }
    }
}

/// The smallest size that is asked for, 1/32: the coefficients go straight to the colours, and nothing else looks at how large they are.
#[test]
fn a_picture_without_wavelets_is_right_or_said_to_be_too_much() {
    let (mut dice, mut makers, mut told) = (Dice::new(6), makers(), [0; 2]);
    for _ in 0..150 {
        let size = [1 + dice.below(150), 1 + dice.below(150)];
        let most = dice.of(&[200, 3000, 9000, 32000]);
        let made = Trial::new(&mut dice, size, 0, most).check(&mut makers, &mut dice);
        told = [told[0] + made[0], told[1] + made[1]];
    }
    assert!(told.iter().all(|&count| count > 50 * makers.len()), "right and too much: {told:?}");
}

#[test]
fn any_picture_is_right_or_said_to_be_too_much() {
    let (mut dice, mut makers, mut told) = (Dice::new(2), makers(), [0; 2]);
    for n in 0..80 {
        let mut side = |most: usize| {
            let side = 1 + dice.below(most);
            if dice.one_in(3) { side.next_multiple_of(16) } else { side }
        };
        // many tiles, many strips, or some of both
        let size = match n % 4 {
            0 => [side(700), side(24)],
            1 => [side(24), side(900)],
            _ => [side(200), side(200)],
        };
        let levels = if dice.one_in(8) { dice.below(RESOLUTIONS) } else { dice.below(7) };
        let most = if n % 7 == 0 { 32000 } else { dice.of(&[3, 60, 700, 9000]) };
        let made = Trial::new(&mut dice, size, levels, most).check(&mut makers, &mut dice);
        told = [told[0] + made[0], told[1] + made[1]];
    }
    assert!(told.iter().all(|&count| count > 60 * makers.len()), "right and too much: {told:?}");
}

/// Samples near what 16 bits hold, on both sides, with the signs that make the most of them.
#[test]
fn sixteen_bits_are_left_where_they_end() {
    let (mut dice, mut makers, mut tiles) = (Dice::new(3), makers(), [0; 3]);
    for n in 0..120 {
        // some start in the middle, with many strips
        let size = if n % 4 == 0 {
            [1 + dice.below(20), 200 + dice.below(300)]
        } else {
            [1 + dice.below(200), 1 + dice.below(60)]
        };
        let (most, levels) = (100 << dice.below(9), 1 + dice.below(2) * dice.below(3));
        Trial::new(&mut dice, size, levels, most).check(&mut makers, &mut dice);
        tiles = std::array::from_fn(|n| tiles[n] + makers[0].tiles()[n]);
    }
    let [all, _, wide] = tiles;
    assert!(wide > all / 50 && wide < all / 2, "{wide} tiles of {all} in 32 bits");
}

/// The worst file for the time that it takes: no tile fits in 16 bits, across nor down, and its picture is right all the same.
#[test]
fn a_picture_whose_tiles_are_all_too_loud_for_16_bits_is_right() {
    let (mut dice, mut makers) = (Dice::new(17), makers());
    for (lossless, levels, signs) in [(false, 1, 1), (false, 1, -1), (false, 2, 1), (true, 1, 1), (true, 1, -1)] {
        let mut picture = Picture::new(&mut dice, [300, 200], levels, 0);
        (picture.shape.lossless, picture.shape.has_colour_transform) = (lossless, false);
        // two of these high samples do not fit; and low ones that make up for what they take away
        let sizes = if lossless { [16_383, -16_383] } else { [15_080, 17_000] };
        picture.fill(&[1.0; 7], |_, band, _, _| match band {
            0 => signs * sizes[0],
            1 | 4 => signs * sizes[1],
            _ => 0,
        });
        Trial::of(&picture, "all too loud", &mut dice).check(&mut makers, &mut dice);
        let [all, _, wide] = makers[0].tiles();
        assert!(
            wide == all,
            "lossless {lossless}, {levels} levels: {wide} tiles of {all} in 32 bits"
        );
    }
}

/// Like the textures that an avatar wears, at 4 bits a pixel: by what their bit-planes say most tiles might not fit in 16 bits, and all of
/// them do. They went to 32 bits until December 2026, in plain Rust: six times the time of the whole picture.
#[test]
fn tiles_that_only_might_be_too_loud_stay_in_16_bits() {
    let (mut dice, mut makers) = (Dice::new(18), makers());
    for _ in 0..4 {
        let mut picture = Picture::new(&mut dice, [500, 300], 2, 0);
        // (with colours, the same coefficients are worth more in two of the components)
        (picture.shape.lossless, picture.shape.has_colour_transform) = (false, false);
        let places: Vec<u64> = (0..256).map(|_| dice.bits()).collect();
        picture.fill(&[1.0; 7], |component, band, column, row| {
            let bits = places[(97 * component + 41 * band + 13 * column + row * 7) % 256];
            let sign = if bits & 1 == 0 { 1 } else { -1 };
            // a few loud ones in each block of the finest level, that are far apart, from one band to another too
            let is_loud = band > 3 && (column + 7 * band) % 23 == 5 && (row + 3 * band) % 8 == 2;
            match band {
                0 => sign * (bits >> 8) as i64 % 3000,
                _ if is_loud => sign * if band == 6 { 14_000 } else { 11_000 },
                _ => sign * (bits >> 8) as i64 % 60,
            }
        });
        Trial::of(&picture, "loud here and there", &mut dice).check(&mut makers, &mut dice);
        let [all, checked, wide] = makers[0].tiles();
        assert!(
            checked > all && wide == 0,
            "{checked} passes checked for {all} tiles, {wide} in 32 bits"
        );
    }
}

/// A few loud samples anywhere: the mirrors past the four sides have sums of their own, and a tile takes over what the ones before it have
/// left.
#[test]
fn loud_spots_are_right_wherever_they_are() {
    let (mut dice, mut makers, mut tiles) = (Dice::new(19), makers(), [0; 3]);
    for n in 0..400 {
        let size = match n % 4 {
            0 => [1 + dice.below(300), 1 + dice.below(4)],
            1 => [1 + dice.below(4), 1 + dice.below(80)],
            _ => [1 + dice.below(150), 1 + dice.below(40)],
        };
        let mut picture = Picture::new(&mut dice, size, 1, 0);
        picture.shape.has_colour_transform = false;
        // one spot, at a side or a corner most of the time
        let mut place = |side: usize| match dice.below(4) {
            0 => 0,
            1 | 2 => (side / 2).saturating_sub(1 + dice.below(3)),
            _ => dice.below(side),
        };
        let (left, top) = (place(size[0]), place(size[1]));
        let most = dice.of(&[9000, 14_000, 20_000, 32_000]);
        let loud: Vec<i64> = (0..4 * 36)
            .map(|_| {
                let any = dice.below(most + 1);
                let size = dice.of(&[0, most / 2, most, any]) as i64;
                if dice.one_in(2) { size } else { -size }
            })
            .collect();
        let (wide, high) = (1 + dice.below(3), 1 + dice.below(3));
        picture.fill(&[1.0; 4], |component, band, column, row| {
            let (column, row) = (column.wrapping_sub(left), row.wrapping_sub(top));
            if column < wide && row < high {
                loud[36 * component + 9 * band + 3 * row + column]
            } else {
                0
            }
        });
        Trial::of(&picture, &format!("a spot at {left}, {top}"), &mut dice).check(&mut makers, &mut dice);
        tiles = std::array::from_fn(|n| tiles[n] + makers[0].tiles()[n]);
    }
    let [all, checked, wide] = tiles;
    assert!(
        checked > all / 2 && wide > all / 10 && wide < checked / 2,
        "{all} tiles, {checked} passes checked, {wide} in 32 bits"
    );
}

/// Every mix of samples at the ends of what the colours take, around the ends of the grey levels, and in between.
#[test]
fn colours_are_right_up_to_their_limits() {
    for (lossless, has_colours) in [(false, true), (true, true), (false, false), (true, false)] {
        let limits = if has_colours { LARGEST[usize::from(lossless)] } else { [32767; 4] };
        let values = limits.map(|limit| [-limit, -limit + 1, -6035, -129, -128, 0, 127, 128, 5987, 6035, limit / 2, limit]);
        let count = values[0].len();
        let samples: [Vec<i16>; 4] = std::array::from_fn(|component| {
            let of_mix = |mix: usize| values[component][mix / count.pow(component as u32) % count] as i16;
            (0..count.pow(4)).map(of_mix).collect()
        });
        let mut all = vec![];
        Processor::each(|processor| all.push((processor, Loops::best())));
        for ((processor, loops), has_alpha) in all.into_iter().flat_map(|loops| [(loops, false), (loops, true)]) {
            for at in (0..samples[0].len()).step_by(32) {
                let mut out = [0; 4 * 32];
                let work = Paint {
                    planes: samples.each_ref().map(|samples| samples[at..at + 32].as_ptr()),
                    stride: 16,
                    groups: 1,
                    pairs: 1,
                    out: out.as_mut_ptr(),
                    out_stride: 64,
                };
                // SAFETY: two rows of sixteen samples, and as many pixels.
                unsafe { loops.paint(lossless, has_colours, has_alpha)(&work, &mut Counts::NONE.clone()) }
                for (n, made) in out.as_chunks::<4>().0.iter().enumerate() {
                    let of_pixel: Vec<i64> = samples[..if has_alpha { 4 } else { 3 }]
                        .iter()
                        .map(|samples| samples[at + n].into())
                        .collect();
                    let right = pixel(&of_pixel, has_colours, lossless);
                    assert_eq!(
                        *made, right,
                        "{of_pixel:?}, lossless {lossless}, colours {has_colours}, {processor:?}"
                    );
                }
            }
        }
    }
}

/// Up to the last level that the colours take, and in whatever order the strips are made.
#[test]
fn a_flat_picture_is_right_up_to_the_limit_and_said_to_be_too_much_past_it() {
    for level in [2000, 20000, 25000, 26700, 26800, 27400, 30000, 60000] {
        let mut layout = Layout::default();
        layout.shape = Shape {
            width: 40,
            height: 700,
            components: 3,
            has_colour_transform: true,
            lossless: false,
            levels: 2,
            steps: vec![f64::from(level) / (500.0 * UNIT); 7],
        };
        layout.arrange();
        let mut cell = Cell([1000; SIDE * SIDE]);
        let blocks = [Decoded { cell: &mut cell, map: !0 }];
        for row in 0..layout.bands[0].down {
            layout.set_content(layout.place_of(0, 0, row, 0), Content::new(0, 10));
        }
        for mut maker in makers() {
            for order in [[0, 1, 2, 3, 4], [4, 3, 2, 1, 0], [2, 3, 4, 0, 1]] {
                let mut out = vec![0; layout.size()];
                maker.start(&layout);
                for strip in order {
                    // SAFETY: a cell that nobody writes, and a buffer of `size` bytes.
                    unsafe { maker.alone(&layout, strip, &blocks, out.as_mut_ptr()) }
                }
                assert_eq!(maker.is_beyond(), i64::from(level) > LARGEST[0][0], "{level}, {order:?}");
                let picture = &out[..4 * 40 * 700];
                assert!(
                    maker.is_beyond() || picture.chunks(4).all(|pixel| *pixel == out[..4]),
                    "{level}, {order:?}"
                );
            }
        }
    }
}

#[test]
fn coefficients_that_no_picture_has_are_told_even_when_they_are_all_zeros() {
    for (step, is_too_much) in [(100.0, false), (2000.0, true)] {
        let mut layout = Layout::default();
        layout.shape = Shape {
            width: 64,
            height: 64,
            components: 1,
            levels: 1,
            steps: vec![step; 4],
            ..Shape::default()
        };
        layout.arrange();
        layout.set_content(0, Content::new(0, 3));
        let mut zeros = Cell::default();
        let blocks = [Decoded { cell: &mut zeros, map: !0 }];
        let (mut out, mut maker) = (vec![0; layout.size()], StripMaker::default());
        maker.start(&layout);
        // SAFETY: a cell that nobody writes, and a buffer of `size` bytes.
        unsafe { maker.alone(&layout, 0, &blocks, out.as_mut_ptr()) }
        assert_eq!(maker.is_beyond(), is_too_much, "a step of {step}");
        // when the block is told to be silent, there is no coefficient at all
        maker.start(&layout);
        let silent = [Decoded { map: 0, ..blocks[0] }];
        // SAFETY: as above.
        unsafe { maker.alone(&layout, 0, &silent, out.as_mut_ptr()) }
        assert!(!maker.is_beyond(), "a step of {step}, and nothing in the block");
        // SAFETY: as above.
        unsafe { maker.alone(&layout, 0, &blocks, out.as_mut_ptr()) }
        maker.start(&layout);
        assert!(!maker.is_beyond(), "`start` forgets the picture before");
    }
}

/// Steps from a damaged file: the sums of 32 bits hold whatever comes out of them.
#[test]
fn coefficients_of_any_size_are_told() {
    for (n, step) in [1e4, 1e6, 1e9, 1e15].into_iter().enumerate() {
        let mut picture = Picture::new(&mut Dice::new(14), [150, 90], 1 + n % 3, 32767);
        picture.shape.lossless = false;
        picture.shape.steps.fill(step);
        let mut layout = Layout::default();
        let (mut cells, maps) = picture.blocks(&mut layout, &mut Dice::new(15));
        let decoded = |(cell, &map): (&mut Cell, &u64)| Decoded { cell, map };
        let blocks: Vec<Decoded> = cells.iter_mut().zip(&maps).map(decoded).collect();
        for mut maker in makers() {
            let mut out = vec![0; layout.size()];
            maker.start(&layout);
            // SAFETY: the blocks, and a buffer of `size` bytes.
            unsafe { maker.next(&layout, 0, &blocks, out.as_mut_ptr()) }
            assert!(maker.is_beyond(), "a step of {step}");
        }
    }
}

/// So that a cell is free as soon as it can be, and no strip waits for a block that it does not read.
#[test]
fn the_readers_of_a_block_are_the_strips_that_read_it_and_no_other() {
    let mut layout = Layout::default();
    for height in (1..1200).step_by(7).chain([2048, 4096]) {
        for levels in 0..=6 {
            layout.shape = Shape {
                width: 100,
                height,
                components: 1,
                levels,
                steps: vec![1.0; 3 * levels + 1],
                ..Shape::default()
            };
            layout.arrange();
            for (number, band) in layout.bands.iter().enumerate() {
                let resolution = band_of(number).0;
                for row in 0..band.down {
                    let readers = |is_alone: bool| {
                        let reads = |strip: &usize| layout.reads(*strip, is_alone)[resolution].clone().any(|pair| pair / SIDE == row);
                        let mut strips = (0..layout.strips().len()).filter(reads);
                        let first = strips.next().expect("a row of blocks that nobody reads") as u16;
                        [first, strips.next_back().map_or(first, |last| last as u16)]
                    };
                    let right = Readers {
                        in_order: readers(false),
                        alone: readers(true),
                    };
                    let told = layout.readers_of_row(resolution, row);
                    assert_eq!(told, right, "{height} rows, {levels} levels, band {number}, row {row}");
                }
            }
        }
    }
}

#[test]
fn a_texture_is_opaque_a_mask_or_a_blend_by_its_alphas() {
    let class = |clear, partial, full| {
        let texels = 1000;
        Alpha {
            clear,
            partial,
            texels,
            full,
        }
        .class()
    };
    assert_eq!(class(0, 0, true), (Class::Opaque, false));
    // nothing to see through, but some at 250 to 254: the alpha is kept
    assert_eq!(class(0, 0, false), (Class::Opaque, true));
    // a few on the edges of what is there and what is not
    assert_eq!(class(500, 0, false), (Class::Mask, true));
    assert_eq!(class(500, 19, false), (Class::Mask, true));
    // one texel in fifty in between, or one in twenty of the clear ones
    assert_eq!(class(500, 20, false), (Class::Blend, true));
    assert_eq!(class(100, 5, false), (Class::Blend, true));
    assert_eq!(class(100, 4, false), (Class::Mask, true));
}

#[test]
fn the_alphas_of_two_parts_add_up() {
    let of = |alphas: &[u8]| {
        let each = alphas.iter().map(|&alpha| Alpha::of_one(alpha, 1));
        each.reduce(|sum, alpha| sum + alpha).expect("an alpha")
    };
    let right = Alpha {
        clear: 4,
        partial: 2,
        texels: 6,
        full: false,
    };
    assert_eq!(of(&[255, 0, 13, 242, 249, 250]), right);
    assert_eq!([[255, 255], [255, 254], [254, 255]].map(|two| of(&two).full), [true, false, false]);
}

/// A strip only goes on from the one before it when that one was made alone too, of the same picture; and it reads its cells anew.
#[test]
fn a_strip_made_alone_depends_on_nothing_else() {
    let mut dice = Dice::new(10);
    for mut maker in makers() {
        let size = [1 + dice.below(300), 400];
        let [other, trial] = [0; 2].map(|_| Trial::new(&mut dice, size, 2, 200));
        let layout = &trial.layout;
        for before in ["another picture", "a strip made in order", "cells that were elsewhere"] {
            let (mut out, mut elsewhere) = (vec![0; layout.size()], trial.cells.clone());
            // SAFETY: the blocks that `readers` tells, and a buffer of `size` bytes: the two pictures have the same sides.
            unsafe {
                maker.start(if before == "another picture" { &other.layout } else { layout });
                match before {
                    "another picture" => {
                        maker.alone(&other.layout, 0, &other.blocks_of(0, true), out.as_mut_ptr());
                        maker.start(layout);
                    }
                    "a strip made in order" => maker.next(layout, 0, &trial.blocks_of(0, false), out.as_mut_ptr()),
                    _ => {
                        let mut blocks = trial.blocks_of(0, true);
                        for (block, cell) in blocks.iter_mut().zip(&mut elsewhere) {
                            block.cell = cell;
                        }
                        maker.alone(layout, 0, &blocks, out.as_mut_ptr());
                        elsewhere.iter_mut().for_each(|cell| cell.0.fill(0x7A7A));
                    }
                }
                maker.alone(layout, 1, &trial.blocks_of(1, true), out.as_mut_ptr());
            }
            let rows = layout.rows(1, 0);
            let bytes = 4 * size[0] * rows.start..4 * size[0] * rows.end;
            assert!(out[bytes.clone()] == trial.pixels[bytes], "{}, after {before}", trial.name);
        }
    }
}

/// Strips that read their blocks themselves: each block once, when they are made one after the other; and one that cannot be read is told.
#[test]
fn strips_read_their_blocks_once() {
    let mut dice = Dice::new(19);
    for levels in [0, 1, 3] {
        let trial = Trial::new(&mut dice, [300, 500], levels, 200);
        let (layout, mut out, mut maker) = (&trial.layout, vec![0; trial.layout.size()], StripMaker::default());
        for lost in [None, Some(dice.below(trial.cells.len()))] {
            maker.start(layout);
            let mut times = vec![0; trial.cells.len()];
            for strip in 0..layout.strips().len() {
                let blocks = trial.blocks_of(strip, true);
                let mut read = |block: usize, cell: &mut Cell| {
                    times[block] += 1;
                    if lost == Some(block) { None } else { copy(&blocks[block], cell) }
                };
                // SAFETY: a buffer of `size` bytes.
                unsafe { maker.alone_reading(layout, strip, &mut read, out.as_mut_ptr()) }
            }
            // (silent ones may be missing from the layout)
            let is_told = |block: usize| layout.content(block).get().is_some();
            for (block, &times) in times.iter().enumerate() {
                assert_eq!(times, usize::from(is_told(block)), "{}: block {block}", trial.name);
            }
            assert_eq!(maker.is_beyond(), lost.is_some_and(is_told), "{}", trial.name);
        }
    }
}

#[test]
#[should_panic(expected = "strips are made in order")]
fn a_strip_in_order_does_not_come_after_one_made_alone() {
    let trial = Trial::new(&mut Dice::new(11), [20, 400], 2, 200);
    let (layout, mut out, mut maker) = (&trial.layout, vec![0; trial.layout.size()], StripMaker::default());
    maker.start(layout);
    // SAFETY: the blocks that `readers` tells, and a buffer of `size` bytes.
    unsafe {
        maker.next(layout, 0, &trial.blocks_of(0, false), out.as_mut_ptr());
        maker.alone(layout, 1, &trial.blocks_of(1, true), out.as_mut_ptr());
        maker.next(layout, 1, &trial.blocks_of(1, false), out.as_mut_ptr());
    }
}
