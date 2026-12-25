//! Sound files that announce far more than they hold: blocks that no packet includes, packets that are all empty, and passes that need no
//! byte. They are read to their end like any other.

use super::every_option::check;
use super::maker::by_hand::{Header, blocks_of, part};
use super::maker::codestream::{EOC, segment};
use super::maker::options::{Component, Content, Options, Style};
use super::maker::rect::Rect;
use super::maker::{Example, random};
use super::{PROOF, Reader, check_all};

/// Files of one precinct, with next to nothing in it: the picture, the levels, the sides of the blocks, and how many blocks its finest
/// resolution has, in one band or in three.
const PRECINCTS: [((u64, u64), u32, u64, u64); 12] = [
    ((360, 364), 0, 4, 8190),
    ((512, 256), 0, 4, 8192),
    ((10_924, 12), 0, 4, 8193),
    ((57, 2977), 1, 4, 8191),
    ((1024, 169), 1, 4, 8192),
    ((25, 6553), 1, 4, 8193),
    ((720, 728), 0, 8, 8190),
    ((1024, 512), 0, 8, 8192),
    ((272, 1928), 0, 8, 8194),
    ((113, 5953), 1, 8, 8191),
    ((2048, 337), 1, 8, 8192),
    ((49, 13_105), 1, 8, 8193),
];

/// Blocks of that side in the finest resolution of a picture.
fn finest_blocks((width, height): (u64, u64), levels: u32, side: u64) -> u64 {
    let blocks = |samples: u64| samples.div_ceil(side);
    if levels == 0 {
        return blocks(width) * blocks(height);
    }
    let (low, high) = (|samples: u64| blocks(samples.div_ceil(2)), |samples: u64| blocks(samples / 2));
    high(width) * low(height) + low(width) * high(height) + high(width) * high(height)
}

/// Going through all the blocks for each layer would cost more than the bytes of such a file are worth, from about 8000 blocks on.
#[test]
fn a_precinct_is_read_to_its_end_however_many_blocks_are_empty() {
    check_all(2 * PRECINCTS.len(), |reader, number| {
        let (size, levels, side, count) = PRECINCTS[number / 2];
        assert_eq!(finest_blocks(size, levels, side), count);
        let example = Example::new(Options {
            place: Rect::new(0..size.0, 0..size.1),
            tile_size: size,
            components: vec![
                Component {
                    depth: 8,
                    is_signed: false,
                    step: (1, 1),
                };
                1
            ],
            style: Style {
                levels,
                block: (side.ilog2(), side.ilog2()),
                block_style: 0,
                is_reversible: true,
                precincts: vec![],
            },
            order: number as u8 % 2,
            layers: 100,
            content: Content::Dots,
            seed: number as u64,
            ..Options::default()
        });
        let complaint = check(reader, &example, 0)?;
        Some(format!("{count} blocks of {side} x {side}: {complaint}"))
    });
}

#[test]
fn nearly_empty_files_give_the_picture_that_was_encoded() {
    check_all(50, |reader, number| {
        let example = Example::new(random::hollow(number as u64));
        let complaint = check(reader, &example, number as u32 % 3)?;
        Some(format!("seed {number}: {complaint}"))
    });
}

/// The picture of a file at its full size, that must be proved whole.
#[track_caller]
fn read_whole(name: &str, file: &[u8]) -> Vec<u8> {
    let (made, pixels) = Reader::default().read(file, 0, PROOF).expect("a sound file");
    assert!(made.has_enough && made.is_complete, "{name}: {made:?}");
    pixels
}

/// Each tile has one sample of the first component. The others have one in a few tiles only, and all have 33 resolutions, of which most
/// tiles fill one: looking for the packets of those that are empty would cost more than the bytes of the others are worth.
#[test]
fn tiles_that_hold_next_to_nothing_are_all_read() {
    let header = Header {
        size: (100, 60),
        tile: (1, 1),
        components: 4,
        step: (255, 255),
        levels: 32,
        ..Header::default()
    };
    let mut file = header.start();
    for tile in 0..header.tile_count() {
        let place = (tile % 100, tile / 100);
        // the resolutions that have a sample there, of a component whose samples are `step` apart
        let filled = |step: u32| {
            let is_multiple = |unit: u64| u64::from(place.0).is_multiple_of(unit) && u64::from(place.1).is_multiple_of(unit);
            (0..=32).take_while(|halvings| is_multiple(u64::from(step) << halvings)).count()
        };
        part(&mut file, tile, 0, &[], &vec![0; filled(1) + 3 * filled(255)]);
    }
    file.extend(EOC);
    read_whole("6000 tiles of a sample", &file);
}

/// The order of the packets changes a thousand times, each time for some of the components: going through all of them each time would cost
/// more than such a file is worth.
#[test]
fn packets_are_all_read_however_often_their_order_changes() {
    const COMPONENTS: u16 = 2000;
    const LAYERS: u16 = 4;
    let header = Header {
        size: (64, 64),
        tile: (64, 64),
        components: COMPONENTS.into(),
        levels: 0,
        layers: LAYERS,
        ..Header::default()
    };
    for order in 0..5 {
        let mut file = header.start();
        let mut changes = vec![];
        let mut change = |first: u16, layers: u16, end: u16| {
            let numbers = [first, layers, end].map(u16::to_be_bytes);
            changes.extend([&[0][..], &numbers[0], &numbers[1], &[1], &numbers[2], &[order]].concat());
        };
        (0..1000).for_each(|number| change(number, 1 + number % 3, number + 1 + number % 900));
        change(0, LAYERS, COMPONENTS);
        segment(&mut file, 0xFF5F, &changes);
        part(&mut file, 0, 0, &[], &vec![0; usize::from(COMPONENTS * LAYERS)]);
        file.extend(EOC);
        read_whole(&format!("1001 changes to order {order}"), &file);
    }
}

/// A byte for the 52 to 103 passes of a block: a decoder goes on with ones, and what these say is noise, to the last plane. No encoder
/// writes that, but the standard says what it means: the same as if the ones were there.
#[test]
fn deep_blocks_are_decoded_to_the_end_with_a_single_byte() {
    for (depth, guard_bits, passes) in [(16, 2, 52), (28, 2, 88), (28, 7, 103)] {
        let header = Header {
            components: 4,
            levels: 0,
            guard_bits,
            depth,
            ..Header::of_one_tile(128, 128)
        };
        let picture = |bytes: &[u8]| {
            let file = header.file(&blocks_of(bytes, 2, 2, 1, passes).repeat(4));
            read_whole(&format!("16 blocks of {passes} passes in {} bytes", bytes.len()), &file)
        };
        for first in [0x5A, 0xC4] {
            // (seven of them after 0xFF)
            let with_ones = [&[first][..], &[0xFF, 0x7F].repeat(20_000)].concat();
            assert!(picture(&[first]) == picture(&with_ones), "{passes} passes after {first:#x}");
        }
    }
}
