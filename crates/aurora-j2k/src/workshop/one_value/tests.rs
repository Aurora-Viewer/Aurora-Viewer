//! What is said of a block without decoding it, against what the witness decodes.

use super::*;
use crate::witness::blocks::{Block, Dice};
use crate::witness::{Samples, Shape, decode, encode, place};

/// A block of the coarsest band as an encoder writes it, up to that pass; and with more planes than its samples use.
fn block(samples: &[i32], (width, height): (usize, usize), passes: usize, more_planes: usize) -> Block {
    let mut truth = Samples::none();
    for (at, &sample) in samples.iter().enumerate() {
        let i = place(at % width, at / width);
        (truth.magnitude[i], truth.negative[i]) = (sample.unsigned_abs(), u32::from(sample < 0));
    }
    let shape = Shape {
        w: width,
        h: height,
        band: 0,
        planes: planes(samples) as u32,
        passes: passes as u32,
    };
    Block {
        data: encode(shape, &truth),
        w: width as u8,
        h: height as u8,
        band: 0,
        planes: (planes(samples) + more_planes) as u8,
        passes: passes as u8,
        lossless: false,
    }
}
/// How many they use, and the passes of a whole block that has them.
fn planes(samples: &[i32]) -> usize {
    let most = samples.iter().map(|sample| sample.unsigned_abs()).max();
    most.map_or(0, |most| 32 - most.leading_zeros() as usize)
}
fn all_passes(samples: &[i32]) -> usize {
    3 * planes(samples) - 2
}

/// Whether this file says something of a block: then the witness says the same.
fn says(block: &Block) -> bool {
    // (what is not written shows)
    let mut cell = Box::new(Cell([0x5A5A; SIDE * SIDE]));
    let job = block.job(&mut *cell);
    let Some(value) = value(&job) else { return false };
    // SAFETY: a cell of our own.
    let map = unsafe { fill(&job, value) };
    let (expected, its_map) = decode(block);
    let what = format!("{} x {}, {} planes, {} passes", block.w, block.h, block.planes, block.passes);
    assert_eq!(map, its_map, "{what}");
    for at in 0..SIDE * SIDE {
        let is_there = map >> (at / SIDE / 8 * 8 + at % SIDE / 8) & 1 == 1;
        assert_eq!(cell.0[at], if is_there { expected.0[at] } else { 0x5A5A }, "{what}, sample {at}");
    }
    true
}

/// Every shape and every value, whole or up to any pass.
#[test]
fn a_block_of_one_value_is_known() {
    let mut dice = Dice::new(7);
    let small = (1..=6).flat_map(|width| (1..=9).map(move |height| (width, height)));
    for shape @ (width, height) in small.chain([(64, 64), (63, 64), (64, 63), (64, 1), (1, 64), (17, 30), (32, 5), (8, 8)]) {
        for bits in 1..=13 {
            let size = (1 << (bits - 1)) + dice.below(1 << (bits - 1)) as i32;
            let samples = vec![if dice.one_in(2) { -size } else { size }; width * height];
            for lossless in [false, true] {
                let whole = Block {
                    lossless,
                    ..block(&samples, shape, all_passes(&samples), 0)
                };
                assert!(says(&whole), "{width} x {height} of {size}");
                let cut = Block {
                    lossless,
                    ..block(&samples, shape, 1 + dice.below(all_passes(&samples)), dice.below(15 - bits))
                };
                assert!(says(&cut), "{width} x {height} of {size}, {} passes", cut.passes);
                // (the contexts are those of the coarsest band)
                let other = Block {
                    band: 1 + dice.below(3) as u8,
                    ..whole
                };
                assert_eq!(value(&other.job(std::ptr::null_mut())), None);
            }
        }
    }
}

/// One sample that differs, or bytes that are cut, changed or made up: nothing is said, or what the witness says.
#[test]
fn nothing_wrong_is_said_of_another_one() {
    let (mut dice, mut known) = (Dice::new(11), 0);
    for turn in 0..1500 {
        let side = |dice: &mut Dice| 1 + dice.below(if turn % 8 == 0 { 64 } else { 9 });
        let shape @ (width, height) = (side(&mut dice), side(&mut dice));
        let bits = 1 + dice.below(12);
        let value = 1 + dice.below(1 << bits) as i32;
        let mut samples = vec![value; width * height];
        let differs = turn % 3 == 0 && samples.len() > 1;
        if differs {
            let at = dice.below(samples.len());
            samples[at] += if dice.one_in(2) { -2 * value } else { 1 };
        }
        let mut block = block(&samples, shape, all_passes(&samples), 0);
        assert_eq!(says(&block), !differs, "{width} x {height} of {value}");
        for _ in 0..4 {
            let length = block.data.len();
            match dice.below(4) {
                0 => block.data.truncate(dice.below(length + 1)),
                1 if length > 0 => block.data[dice.below(length)] ^= 1 << dice.below(8),
                2 => block.data.extend((0..1 + dice.below(5)).map(|_| dice.bits() as u8)),
                _ => {
                    let any = |dice: &mut Dice| if dice.one_in(3) { 0xFF } else { dice.bits() as u8 };
                    block.data = (0..dice.below(40)).map(|_| any(&mut dice)).collect();
                }
            }
            block.passes = 1 + dice.below(all_passes(&samples)) as u8;
            block.lossless = dice.one_in(2);
            known += usize::from(says(&block));
        }
    }
    // (some of the damaged ones are of one value all the same)
    assert!(known > 100, "{known}");
}
