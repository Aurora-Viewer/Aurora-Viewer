//! What the callers count on: textures of the viewer, pictures of the far terrain,
//! levels read back from the cache.

use super::{
    pictures::{Dice, halves, image},
    reference::judge,
};
use crate::{chain::fit_a_card, *};

/// Every level as it has to be: its size, its verdict, its alpha.
fn assert_right(levels: &Chain, chain: &Chain, keep_alpha: bool) {
    assert_eq!(chain.len(), levels.len());
    for ((width, height, texels), (same_width, same_height, blocks)) in levels.iter().zip(chain) {
        assert_eq!((width, height), (same_width, same_height));
        assert_eq!(blocks.len() as u32, width.div_ceil(4) * height.div_ceil(4) * 16);
        let judged = judge(texels, *width, *height, blocks, keep_alpha);
        assert!(!judged.is_harmed() && judged.wrong_alpha == 0, "{width} x {height}: {judged:?}");
    }
}

#[test]
fn a_texture_comes_out_at_a_quarter_of_its_size() {
    let levels = halves(64, 32, image(64, 32, |x, y| [(4 * x) as u8, (8 * y) as u8, 128, 255]));
    let chain = encode_chain(&levels, false).expect("smooth");
    assert_right(&levels, &chain, false);
    assert_eq!(chain[0].2.len() * 4, levels[0].2.len());
    // the last level, one texel, is exact
    let ((width, height, texel), (.., block)) = (&levels[6], &chain[6]);
    assert_eq!(decode_level(block, *width, *height).as_ref(), Some(texel));
}

#[test]
fn noise_stays_as_it_is() {
    let mut dice = Dice(43);
    let noise = image(64, 64, |_, _| {
        let [red, green, blue, alpha] = dice.texel();
        [red, green, blue, alpha | 128]
    });
    for keep_alpha in [false, true] {
        assert!(encode_chain(&halves(64, 64, noise.clone()), keep_alpha).is_none());
    }
}

#[test]
fn a_soft_alpha_is_kept() {
    let levels = halves(32, 32, image(32, 32, |x, _| [200, 100, 50, (8 * x) as u8]));
    assert_right(&levels, &encode_chain(&levels, true).expect("smooth"), true);
}

#[test]
fn levels_that_are_not_of_whole_blocks_are_padded_with_their_edge() {
    // 12 by 20, then 6 by 10, 3 by 5, 1 by 2 and 1 by 1
    let levels = halves(12, 20, image(12, 20, |x, _| [(8 * x) as u8, (4 * x) as u8, 77, 255]));
    let chain = encode_chain(&levels, false).expect("smooth");
    assert_right(&levels, &chain, false);
    for ((width, height, texels), (.., blocks)) in levels.iter().zip(&chain) {
        let shown = decode_level(blocks, *width, *height).unwrap();
        assert!(
            texels.iter().zip(&shown).all(|(source, shown)| source.abs_diff(*shown) <= 8),
            "{width} x {height}"
        );
    }
}

#[test]
fn a_first_level_that_is_not_of_whole_blocks_or_is_short_is_refused() {
    let texels = image(32, 32, |_, _| [9, 9, 9, 255]);
    for (width, height) in [(30, 32), (32, 30), (0, 4), (4, 0), (1, 1)] {
        assert!(
            encode_chain(&[(width, height, texels.clone())], false).is_none(),
            "{width} x {height}"
        );
    }
    assert!(encode_chain(&[], false).is_none());
    assert!(encode_chain(&[(8, 8, vec![0; 255])], false).is_none());
    assert!(encode_chain(&[(8, 8, vec![0; 256]), (4, 4, vec![0; 63])], false).is_none());
    // one that is too long is taken for what it says
    let chain = encode_chain(&[(8, 8, vec![0; 300])], false).expect("one colour");
    assert_eq!(chain[0].2.len(), 64);
}

#[test]
fn a_picture_that_has_to_be_in_blocks_always_is() {
    let mut dice = Dice(47);
    for (width, height) in [(64, 64), (30, 32), (1, 1), (7, 300)] {
        let levels = halves(width, height, image(width, height, |_, _| dice.texel()));
        let chain = encode_opaque(&levels);
        assert_eq!(chain.len(), levels.len());
        for ((width, height, _), (same_width, same_height, blocks)) in levels.iter().zip(&chain) {
            assert_eq!((width, height), (same_width, same_height));
            let shown = decode_level(blocks, *width, *height).unwrap();
            assert!(shown.as_chunks::<4>().0.iter().all(|texel| texel[3] == 255), "{width} x {height}");
        }
    }
    assert!(encode_opaque(&[]).is_empty());
}

#[test]
fn the_texels_that_a_picture_is_short_of_are_black() {
    let chain = encode_opaque(&[(8, 8, vec![200; 128])]);
    let shown = decode_level(&chain[0].2, 8, 8).unwrap();
    let (there, missing) = shown.as_chunks::<4>().0.split_at(32);
    assert!(there.iter().all(|texel| *texel == [200, 200, 200, 255]));
    assert!(missing.iter().all(|texel| *texel == [0, 0, 0, 255]));
}

/// A size is only a promise: one alone, with next to nothing there, must not have the memory of the PC filled with black.
#[test]
fn a_picture_that_no_card_takes_is_no_picture() {
    let small = (4, 4, vec![9; 64]);
    for (width, height) in [(16385, 1), (1, 16385), (65536, 65536), (1 << 31, 1 << 31), (u32::MAX, u32::MAX)] {
        let large = (width, height, vec![9; 4]);
        assert!(encode_opaque(std::slice::from_ref(&large)).is_empty(), "{width} x {height}");
        assert!(encode_opaque(&[small.clone(), large]).is_empty(), "{width} x {height}");
    }
    // whole, it is none either
    assert!(encode_opaque(&[(16385, 1, vec![9; 4 * 16385])]).is_empty());
    // nor are many levels that would each be one, but are not the levels of one picture
    assert!(encode_opaque(&vec![(16384, 16384, vec![]); 1000]).is_empty());
    let mut largest: Vec<(u32, u32, ())> = (0..15).map(|level| (16384 >> level, 16384 >> level, ())).collect();
    assert!(fit_a_card(&largest));
    largest.push((1, 1, ()));
    assert!(!fit_a_card(&largest));
    let chain = encode_opaque(&[(16384, 2, vec![]), (1, 16384, vec![])]);
    let sizes: Vec<usize> = chain.iter().map(|(.., blocks)| blocks.len()).collect();
    assert_eq!(sizes, [16 * 4096; 2]);
}

#[test]
fn a_level_of_the_cache_is_read_back_with_its_edge() {
    let texels = image(5, 3, |_, _| [210, 120, 60, 255]);
    let chain = encode_opaque(&[(5, 3, texels.clone())]);
    assert_eq!(chain[0].2.len(), 32);
    assert_eq!(decode_level(&chain[0].2, 5, 3), Some(texels));
}
