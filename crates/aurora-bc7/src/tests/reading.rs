//! The reader, against one that follows the format field after field: any sixteen
//! bytes, any size.

use super::{
    pictures::Dice,
    reference::{Texel, block, read},
};
use crate::{decode::decode_on, processor::Processor, *};

/// Blocks of random bits, of each mode in turn and of none; now and then the endpoints or the indices all alike.
fn random_blocks(dice: &mut Dice, count: usize) -> Vec<u8> {
    let mut blocks = vec![];
    for i in 0..count {
        let bits = u128::from(dice.roll()) << 64 | u128::from(dice.roll());
        let mode = i % 9;
        let mut block = if mode == 8 { bits & !255 } else { (bits | 1) << mode }.to_le_bytes();
        match dice.below(16) {
            0 => block[8..].fill(0),
            1 => block[8..].fill(255),
            2 => block[1..8].fill(0),
            3 => block[1..8].fill(255),
            _ => {}
        }
        blocks.extend(block);
    }
    blocks
}

#[test]
fn every_mode_is_read_as_the_format_says() {
    let mut dice = Dice(7);
    for _ in 0..20 {
        let blocks = random_blocks(&mut dice, 24 * 24);
        let expected: Vec<[Texel; 16]> = blocks.as_chunks().0.iter().map(read).collect();
        for processor in Processor::all() {
            let shown = decode_on(processor, &blocks, 96, 96).unwrap();
            for (i, expected) in expected.iter().enumerate() {
                let shown = block(&shown, 96, 96, i as u32 % 24, i as u32 / 24);
                assert_eq!(shown, *expected, "{processor:?}, mode {}", blocks[16 * i].trailing_zeros());
            }
        }
    }
}

/// The partitions are the only thing that the reader and the one that it is held against have in common: this is what another
/// one shows of the same blocks (`bcdec` 0.2.1).
#[test]
fn random_blocks_are_read_as_by_others() {
    let blocks = random_blocks(&mut Dice(41), 128 * 128);
    let shown = decode_level(&blocks, 512, 512).unwrap();
    let hash = shown.iter().fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
    });
    assert_eq!(hash, 0xc7e8_e666_d9f5_cb21, "{hash:#x}");
}

#[test]
fn a_block_without_a_mode_is_black_and_transparent() {
    let blocks: [u8; 16] = std::array::from_fn(|i| i as u8);
    for processor in Processor::all() {
        assert_eq!(decode_on(processor, &blocks, 4, 4), Some(vec![0; 64]));
    }
}

#[test]
fn what_pads_the_blocks_of_the_edge_is_left_out() {
    let mut dice = Dice(11);
    let sizes = (1u32..14).flat_map(|height| (1u32..14).map(move |width| (width, height)));
    for (width, height) in sizes {
        let columns = width.div_ceil(4);
        let blocks = random_blocks(&mut dice, (columns * height.div_ceil(4)) as usize);
        for processor in Processor::all() {
            let shown = decode_on(processor, &blocks, width, height).unwrap();
            assert_eq!(shown.len() as u32, 4 * width * height);
            for (i, texel) in shown.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (i as u32 % width, i as u32 / width);
                let block = read(&blocks.as_chunks().0[(y / 4 * columns + x / 4) as usize]);
                assert_eq!(*texel, block[(y % 4 * 4 + x % 4) as usize], "{width} x {height}, texel {x}, {y}");
            }
        }
    }
}

#[test]
fn blocks_that_are_not_as_long_as_the_level_asks_are_refused() {
    for (length, width, height) in [
        (15, 4, 4),
        (17, 4, 4),
        (32, 4, 4),
        (16, 5, 4),
        (0, 0, 0),
        (0, 0, 4),
        (0, 4, 0),
        (16 * 4097, 16385, 4),
        (16 * 4097, 4, 16385),
        (0, u32::MAX, u32::MAX),
        (0, 1 << 31, 1 << 31),
        (16, u32::MAX, 1),
    ] {
        assert!(
            decode_level(&vec![0x40; length], width, height).is_none(),
            "{length} bytes, {width} x {height}"
        );
    }
    assert!(decode_level(&[0x40; 16 * 4096], 16384, 4).is_some());
    assert!(decode_level(&[0x40; 16 * 4096], 4, 16384).is_some());
}
