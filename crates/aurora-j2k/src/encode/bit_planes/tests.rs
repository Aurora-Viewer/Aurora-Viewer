//! What a block says of its samples, against the samples themselves.

use super::*;
use crate::witness::blocks::Dice;

/// A block of these samples, the only one of its picture.
pub fn block_of(instructions: Instructions, width: usize, height: usize, sample: impl Fn(usize, usize) -> i16) -> Blocks {
    let mut blocks = Blocks::new(1, height.next_multiple_of(8));
    for top in (0..height).step_by(8) {
        let is_there = |x, y| x < width && y < height;
        let row = |y| std::array::from_fn(|x| if is_there(x, y) { sample(x, y) } else { 0 });
        let rows: [[i16; SIDE]; 8] = std::array::from_fn(|y| row(top + y));
        blocks.append(instructions, 0, top, rows.each_ref(), top + 8 >= height);
    }
    blocks
}

/// The samples that the sets of a block make, row by row.
pub fn samples_in(block: &Block) -> Vec<[i16; SIDE]> {
    // (all rows are written, whatever was there)
    let mut negative = [0x5555; SIDE];
    block.negative(&mut negative);
    let mut samples = vec![[0; SIDE]; SIDE];
    for plane in (0..PLANES).rev() {
        let mut set = [0x5555; SIDE];
        block.plane(plane, &mut set);
        for (samples, set) in samples.iter_mut().zip(set) {
            samples
                .iter_mut()
                .enumerate()
                .for_each(|(x, sample)| *sample = *sample << 1 | (set >> x & 1) as i16);
        }
    }
    for (samples, negative) in samples.iter_mut().zip(negative) {
        let below_zero = samples.iter_mut().enumerate().filter(|(x, _)| negative >> x & 1 == 1);
        below_zero.for_each(|(_, sample)| *sample = -*sample);
    }
    samples
}

/// Checks a block that should have these samples, and zeros around them.
pub fn check(block: &Block, width: usize, height: usize, sample: impl Fn(usize, usize) -> i16) {
    let found = samples_in(block);
    let size = |x: usize, y: usize| if x < width && y < height { sample(x, y).unsigned_abs() } else { 0 };
    let all = || (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y)));
    for (x, y) in all() {
        let wanted = if x < width && y < height { sample(x, y) } else { 0 };
        assert_eq!(found[y][x], wanted, "at {x}, {y} of {width} x {height}");
    }
    let most = all().map(|(x, y)| size(x, y)).max().unwrap_or(0);
    let planes = (u16::BITS - most.leading_zeros()) as usize;
    assert_eq!(block.planes(), planes);
    let at_or_above = |plane: usize| move |&(x, y): &(usize, usize)| size(x, y) >> plane > 0;
    let counts: Vec<u16> = (0..planes).map(|plane| all().filter(at_or_above(plane)).count() as u16).collect();
    assert_eq!(block.counts(), counts, "{width} x {height}");
    if planes > 0 {
        let is_top = at_or_above(planes - 1);
        let across = all().filter(|&(x, y)| is_top(&(x, y)) && x > 0 && is_top(&(x - 1, y))).count();
        let down = all().filter(|&(x, y)| is_top(&(x, y)) && y > 0 && is_top(&(x, y - 1))).count();
        assert_eq!(usize::from(block.pairs()), across.max(down), "{width} x {height}");
    }
}

/// From blocks where few samples hold something to full ones, with one plane to all of them.
#[test]
fn a_block_has_its_samples_and_their_counts() {
    let mut dice = Dice::new(7);
    for _ in 0..200 {
        let side = |dice: &mut Dice| [SIDE, SIDE / 2, dice.below(SIDE) + 1, dice.below(9) + 1][dice.below(4)];
        let (width, height) = (side(&mut dice), side(&mut dice));
        let (planes, rare) = (dice.below(PLANES) + 1, dice.of(&[1, 1, 3, 30, 1000]));
        // (large samples in a few rows alone, so that others have fewer planes)
        let loud = dice.below(height);
        let samples: Vec<i16> = (0..width * height)
            .map(|i| {
                let planes = if i / width == loud { planes } else { planes.min(4) };
                let size = if dice.one_in(rare) { dice.below(1 << planes) as i16 } else { 0 };
                if dice.one_in(2) { -size } else { size }
            })
            .collect();
        let sample = |x: usize, y: usize| samples[y * width + x];
        for instructions in Instructions::all() {
            check(&block_of(instructions, width, height, sample).of(0), width, height, sample);
        }
    }
}
