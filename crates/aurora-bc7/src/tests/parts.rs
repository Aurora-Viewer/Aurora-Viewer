//! Several bands in one call: what each of them gets alone.

use super::pictures::{Dice, PICTURES, blocks_of_all_kinds, halves};
use crate::*;

/// Some rows of a level, and what a call gives for them.
struct Piece<'a> {
    level: Level,
    first: u32,
    texels: &'a [u8],
    blocks: Vec<u8>,
    off: u32,
}

/// The levels cut into bands of any height, in any order.
fn cut<'a>(dice: &mut Dice, levels: &'a Chain, of: impl Fn(u32, u32) -> Level) -> Vec<(u64, Piece<'a>)> {
    let highest = [1, 3, 12][dice.below(3) as usize];
    let mut pieces = vec![];
    for (width, height, texels) in levels {
        let (level, rows, row) = (of(*width, *height), height.div_ceil(4), 16 * *width as usize);
        let mut first = 0;
        while first < rows {
            let count = (1 + dice.below(highest)).min(rows - first);
            let end = ((first + count) as usize * row).min(texels.len());
            let piece = Piece {
                level,
                first,
                texels: &texels[first as usize * row..end],
                blocks: vec![0; count as usize * level.row_size()],
                off: 0,
            };
            pieces.push((dice.roll(), piece));
            first += count;
        }
    }
    pieces.sort_unstable_by_key(|(place, _)| *place);
    pieces
}

#[test]
fn bands_that_go_together_come_out_as_each_of_them_alone() {
    let mut dice = Dice(157);
    let (mut keep, mut most) = (Keep::default(), 0);
    for picture in PICTURES.iter() {
        let levels = picture.levels();
        let of = |width, height| Level::new(width, height, picture.keep_alpha).unwrap().always();
        let mut pieces = cut(&mut dice, &levels, of);
        most = most.max(pieces.len());
        for (_, piece) in &mut pieces {
            piece.off = piece.level.band(piece.first, piece.texels, &mut piece.blocks, &mut keep);
        }
        let mut blocks: Vec<Vec<u8>> = pieces.iter().map(|(_, piece)| vec![0; piece.blocks.len()]).collect();
        let mut parts: Vec<Part> = pieces
            .iter()
            .zip(&mut blocks)
            .map(|((_, piece), blocks)| Part::new(piece.level, piece.first, piece.texels, blocks))
            .collect();
        assert!(encode_parts(&mut parts, &mut keep));
        for (part, (_, piece)) in parts.iter().zip(&pieces) {
            assert_eq!(part.off, piece.off, "{}", picture.name);
        }
        for (i, (blocks, (_, piece))) in blocks.iter().zip(&pieces).enumerate() {
            assert!(*blocks == piece.blocks, "{}, band {i}", picture.name);
        }
    }
    assert!(most > 32, "{most} bands: more than go in one turn of the encoder");
}

#[test]
fn one_level_that_is_refused_is_enough() {
    let mut dice = Dice(163);
    let mut keep = Keep::default();
    let smooth = halves(64, 64, PICTURES[0].texels[..64 * 64 * 4].to_vec());
    let noise: Vec<u8> = (0..64 * 64).flat_map(|_| dice.texel()).collect();
    for refused in 0..40 {
        let mut blocks = vec![vec![0; 64 * 64]; 40];
        let level = Level::new(64, 64, false).unwrap();
        let texels = |i: usize| if i == refused { &noise } else { &smooth[0].2 };
        let mut parts: Vec<Part> = blocks
            .iter_mut()
            .enumerate()
            .map(|(i, blocks)| Part::new(level, 0, texels(i), blocks))
            .collect();
        assert!(!encode_parts(&mut parts, &mut keep));
        for (i, part) in parts.iter().enumerate() {
            assert_eq!(part.off > level.may(), i == refused, "part {i}, when {refused} is refused");
        }
    }
}

/// A level of 32 by 32 is the smallest one that is looked at. When it is refused, nothing else has been encoded, neither a larger one nor
/// those that say nothing.
#[test]
fn the_level_that_says_the_most_for_the_least_work_goes_first() {
    let mut dice = Dice(173);
    let mut keep = Keep::default();
    let smooth = PICTURES[0].texels[..64 * 64 * 4].to_vec();
    let mut noise = |side: u32| (0..side * side).flat_map(|_| dice.texel()).collect::<Vec<u8>>();
    let levels = [(64, smooth), (16, noise(16)), (32, noise(32)), (8, noise(8)), (28, noise(28))];
    for first in 0..levels.len() {
        let mut blocks: Vec<Vec<u8>> = levels.iter().map(|(side, _)| vec![0; (side * side) as usize]).collect();
        let mut parts: Vec<Part> = levels
            .iter()
            .zip(&mut blocks)
            .map(|((side, texels), blocks)| Part::new(Level::new(*side, *side, false).unwrap(), 0, texels, blocks))
            .collect();
        parts.rotate_left(first);
        assert!(!encode_parts(&mut parts, &mut keep));
        for ((side, _), blocks) in levels.iter().zip(&blocks) {
            assert_eq!(
                blocks.iter().any(|byte| *byte != 0),
                *side == 32,
                "{side} by {side}, from the level {first} on"
            );
        }
    }
}

#[test]
fn no_band_at_all_is_fine() {
    assert!(encode_parts(&mut [], &mut Keep::default()));
    let level = Level::new(64, 64, true).unwrap();
    let mut parts = [Part::new(level, 3, &[], &mut [])];
    assert!(encode_parts(&mut parts, &mut Keep::default()) && parts[0].off == 0);
}

/// What the callers of one band are held to, those of several are, for each of them.
#[test]
fn bands_that_do_not_go_together_are_not_encoded() {
    let texels = blocks_of_all_kinds(&mut Dice(167), 16, 16, 12);
    let level = Level::new(16, 16, true).unwrap();
    let panics = |other: Level, texels: &[u8], room: usize| {
        let all = blocks_of_all_kinds(&mut Dice(167), 16, 16, 12);
        std::panic::catch_unwind(|| {
            let (mut first, mut second) = ([0; 256], vec![0; room]);
            let mut parts = [Part::new(level, 0, &all, &mut first), Part::new(other, 0, texels, &mut second)];
            encode_parts(&mut parts, &mut Keep::default())
        })
        .is_err()
    };
    assert!(!panics(level, &texels, 256));
    assert!(panics(Level::new(16, 16, false).unwrap(), &texels, 256), "one without its alpha");
    assert!(panics(level, &texels[..1000], 256), "a part of a row");
    assert!(panics(level, &texels, 255), "no room for the last block");
}
