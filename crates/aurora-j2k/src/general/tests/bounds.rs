//! Small files that ask for as much as the format lets them. Memory and time follow the bytes of the file and the pixels asked, never what
//! the headers announce, and little of it stays afterwards.

use super::counting::cost;
use super::maker::bits::BitWriter;
use super::maker::by_hand::{Header, full_blocks, hollow_blocks, part};
use super::maker::codestream::{EOC, segment};
use super::{ALL, PROOF, Reader};
use crate::general::{Made, Want};
use crate::one_picture;
use crate::picture::{Error, Limits};
use std::collections::HashSet;

const MEGABYTE: isize = 1 << 20;

/// How many times slower than in a release the code may be here, and the threads that share a core with others.
const SLOWER: u64 = if cfg!(debug_assertions) { 60 } else { 12 };

/// The cycles that a file may take, by what [`crate::general`] promises: 5 ms, 1 s for a million bytes, 50 ms for a million pixels.
fn promised(file: &[u8], pixels: usize) -> u64 {
    5 * (5_000_000 + 1000 * file.len() as u64 + 50 * pixels as u64)
}

/// Reads a file, and holds what it takes to the promise for the time, and to `most` megabytes besides its pixels.
#[track_caller]
fn check(name: &str, file: &[u8], discard: u32, most: isize) -> Result<Made, Error> {
    let mut reader = Reader::default();
    let mut read = |limits: &Limits, want: Want| cost(|| reader.read_within(limits, file, discard, want));
    let (result, taken) = read(&Limits::default(), ALL);
    assert!(!matches!(result, Err(Error::NotPart1(_))), "{name}: refused");
    let size = result.as_ref().map_or(0, |(_, pixels)| pixels.len());
    let result = result.map(|(made, _)| made);
    let pixels = result.as_ref().map_or(0, |made| made.levels[0].width * made.levels[0].height);
    let promise = promised(file, pixels);
    println!(
        "{name}: {} bytes, {:?}, {:.1} MB besides {:.1}, {:.1} kept, {:.3} of the promise",
        file.len(),
        result
            .as_ref()
            .map(|made| (made.levels[0].width, made.levels[0].height, made.has_enough, made.is_complete)),
        (taken.bytes - size as isize) as f64 / 1e6,
        size as f64 / 1e6,
        (taken.kept - size as isize) as f64 / 1e6,
        taken.cycles as f64 / promise as f64
    );
    let besides = taken.bytes - size as isize;
    assert!(
        besides < most * MEGABYTE + 300 * file.len() as isize,
        "{name}: {besides} bytes besides the pixels"
    );
    assert!(taken.cycles < SLOWER * promise, "{name}: {} cycles for {promise}", taken.cycles);
    // with a budget that the pixels take whole, the rest makes do with what there always is
    let limits = Limits {
        bytes: size as u64,
        ..Limits::default()
    };
    let (result, taken) = read(&limits, Want::default());
    let size = result.map_or(0, |(_, pixels)| pixels.len());
    let besides = taken.bytes - size as isize;
    println!("    {:.1} MB besides in a small budget", besides as f64 / 1e6);
    assert!(
        besides < 48 * MEGABYTE,
        "{name}: {besides} bytes besides the pixels in a small budget"
    );
    reader.read(file, discard, PROOF).map(|(made, _)| made)
}

#[test]
fn precincts_and_blocks_that_are_only_announced_cost_nothing() {
    let large = Header {
        size: (1 << 16, 1 << 16),
        tile: (1 << 14, 1 << 14),
        block: (2, 2),
        ..Header::default()
    };
    // sixty-seven million precincts in each component of a tile, whose packets are empty, or say that there is something and what not
    let header = Header {
        precinct: Some(1),
        ..large.clone()
    };
    for packets in [[0; 5], [0x80; 5]] {
        let _ = check("tiles of tiny precincts", &header.file(&packets), 7, 48);
    }
    // one precinct for sixteen million blocks, and a "no" at the root of each tree
    for order in 0..5 {
        let header = Header {
            order,
            layers: 40,
            ..large.clone()
        };
        let _ = check(&format!("tiles of tiny blocks, order {order}"), &header.file(&[0x80; 720]), 7, 48);
    }
}

/// A picture of a million blocks takes the same memory as one of a few thousand when its packets tell of none, or of a few.
#[test]
fn a_block_that_no_packet_tells_of_takes_no_memory() {
    let taken = |block: (u8, u8), packets: &[u8]| {
        let header = Header {
            components: 4,
            block,
            ..Header::of_one_tile(2048, 2048)
        };
        let file = header.file(packets);
        let (made, taken) = cost(|| Reader::default().read(&file, 0, ALL).map(|(made, _)| made.levels[0].bytes()));
        assert_eq!(made, Ok(2048 * 2048 * 4), "blocks of {block:?}");
        taken.bytes
    };
    // each packet says that there is nothing; or that there may be something, and then a "no" for all the blocks of each band
    for packets in [[0; 24], [0x80; 24]] {
        let (few, many) = (taken((6, 6), &packets), taken((2, 2), &packets));
        println!("{few} bytes with blocks of 64 a side, {many} with blocks of 4");
        assert!(many - few < 1 << 16, "{many} bytes, and {few} with larger blocks");
    }
}

#[test]
fn components_and_changes_of_the_order_cost_what_their_bytes_do() {
    let header = Header {
        size: (512, 512),
        tile: (64, 64),
        components: 16_384,
        levels: 32,
        ..Header::default()
    };
    let _ = check("every component there can be", &header.file(&[0; 9]), 2, 160);
    let mut file = header.start();
    let change = [&[0, 0, 0, 0, 1, 33][..], &16_384u16.to_be_bytes(), &[2]].concat();
    (0..4).for_each(|_| segment(&mut file, 0xFF5F, &change.repeat(7000)));
    part(&mut file, 0, 0, &[], &[0; 9]);
    let _ = check("28000 changes of their order", &file, 2, 160);
    for order in 0..5 {
        let header = Header {
            size: (308, 308),
            tile: (44, 44),
            components: 2,
            levels: 0,
            precinct: Some(0),
            block: (2, 2),
            ..Header::default()
        };
        let mut file = header.start();
        segment(&mut file, 0xFF5F, &[0, 0, 0, 1, 1, 2, order].repeat(9000));
        (0..header.tile_count()).for_each(|tile| part(&mut file, tile, 0, &[], &[0; 44 * 44]));
        file.extend(EOC);
        let _ = check(&format!("9000 changes to order {order} in 49 tiles"), &file, 0, 64);
    }
}

/// What the main header costs, and the packets that never come, are not paid again by each tile.
#[test]
fn thousands_of_tiles_without_a_byte_cost_nothing() {
    let header = Header {
        size: (1 << 17, 1 << 17),
        tile: (2056, 2056),
        components: 1,
        levels: 7,
        precinct: Some(1),
        block: (2, 2),
        ..Header::default()
    };
    let _ = check("tiles of a million precincts", &header.file(&[]), 7, 64);
    let header = Header {
        size: (512, 512),
        tile: (64, 64),
        components: 16_384,
        levels: 32,
        ..Header::default()
    };
    let _ = check("tiles of 16384 components", &header.file(&[]), 0, 64);
    let header = Header {
        size: (100, 100),
        tile: (1, 1),
        components: 4,
        levels: 32,
        ..Header::default()
    };
    let _ = check("tiles of 33 resolutions", &header.file(&[]), 0, 64);
}

/// What a reader has to look for, in a file whose parts all have something wrong: each search goes on from the last one.
#[test]
fn parts_that_send_the_reader_searching_cost_what_their_bytes_do() {
    const COUNT: usize = 20_000;
    let header = Header {
        size: (100, 100),
        tile: (1, 1),
        levels: 0,
        ..Header::default()
    };
    // a SOT segment by hand: how long it says it is, the tile, the length of the part, its number
    let odd = |says: u8, tile: u16, length: u32, number: u8, rest: &[u8]| {
        let [high, low] = tile.to_be_bytes();
        let [a, b, c, d] = length.to_be_bytes();
        [&[0xFF, 0x90, 0, says, high, low, a, b, c, d, number, 0], rest].concat()
    };
    let strange = [
        ("no tile of that number", odd(10, 65535, 15, 0, &[0xFF, 0x93, 0])),
        ("no SOD, and no part that is sure", odd(11, 0, 16, 0, &[1, 2, 3, 4])),
        ("no SOD, lengths that lead nowhere", odd(11, 0, 9, 0, &[1, 2, 3, 4])),
        (
            "a segment that ends in the packets",
            odd(10, 0, 0, 1, &[0xFF, 0x64, 0xFF, 0, 0xFF, 0x93]),
        ),
        ("lengths past the end", odd(10, 7, u32::MAX, 3, &[0xFF, 0x93, 0, 0])),
        ("SOD far away", odd(11, 1, 16, 0, &[1, 2, 3, 4])),
    ];
    for (name, one) in &strange {
        for last in [&EOC[..], &[0xFF, 0x93, 0, 0, 0, 0], &[]] {
            let file = [&header.start(), &one.repeat(COUNT)[..], last].concat();
            let _ = check(name, &file, 0, 64);
        }
    }
    // the same in the main header: segments that are too long, one after the other
    let mut file = header.start();
    file.extend([0xFF, 0x64, 0xFF, 0xFF].repeat(COUNT));
    part(&mut file, 0, 0, &[], &[0; 9]);
    let _ = check("lengths of the main header past its end", &file, 0, 64);
    // each part of a tile may have settings: those of all the components are there once
    let header = Header {
        components: 16_384,
        ..Header::default()
    };
    let mut own = vec![];
    for component in 0..16_384u16 {
        segment(&mut own, 0xFF53, &[&component.to_be_bytes()[..], &[0], &header.style()].concat());
    }
    let mut file = header.start();
    part(&mut file, 0, 0, &own, &[]);
    let mut notes = vec![];
    segment(&mut notes, 0xFF5E, &[0, 1, 0, 3]);
    for number in 0..COUNT {
        part(&mut file, 0, number as u8, if number % 2 == 0 { &[] } else { &notes }, &[]);
    }
    let _ = check("20000 parts of a tile with 16384 styles", &file, 0, 64);
}

/// The guesses at a damaged header are paid once for the whole picture, whatever has to be put together again for each.
#[test]
fn a_search_among_many_parts_or_tiles_is_bounded() {
    let noise = |count: usize| (0..count).map(|index| (index * 131 % 251) as u8).collect::<Vec<u8>>();
    let header = Header {
        components: 1,
        ..Header::of_one_tile(512, 512)
    };
    let mut file = header.start();
    (0..255).for_each(|number| part(&mut file, 0, number, &[], &noise(400)));
    file.extend(EOC);
    let _ = check("a tile in 255 parts that make no sense", &file, 0, 64);
    let header = Header {
        size: (512, 512),
        tile: (32, 32),
        ..Header::default()
    };
    let _ = check("256 tiles that make no sense", &header.file(&noise(300)), 0, 64);
    // each of them says no at once, in 262144 parts of a tile
    let header = Header {
        size: (1 << 18, 1 << 13),
        tile: (1 << 18, 8),
        components: 4,
        precinct: Some(1),
        block: (2, 2),
        levels: 8,
        ..Header::default()
    };
    let mut file = header.start();
    segment(&mut file, 0xFF5F, &[0, 0, 0, 1, 9, 4, 1]);
    (0..header.tile_count()).for_each(|tile| part(&mut file, tile, 0, &[], &noise(12)));
    let _ = check("1024 tiles as wide as the picture", &file, 8, 64);
}

/// The packets of `layers` layers for `across` x `down` blocks, of which 32 are in use, on the diagonal: the first layer tells them, and
/// those after it that nothing comes for any block.
fn diagonal(across: u32, down: u32, layers: u16) -> Vec<u8> {
    let top = across.max(down).ilog2();
    let mut packets = vec![];
    // nodes of the empty planes that were told: level, column and row
    let mut told_planes = HashSet::new();
    for layer in 0..layers {
        let mut bits = BitWriter::default();
        bits.put(1);
        // those of the first layer of each block, that each layer has to say again as long as there is no such layer
        let mut told = HashSet::new();
        let mut row = 0;
        while row < down {
            // (a node has something to say in its first row: after this one come those that no empty node of it covers)
            let mut lowest = top;
            let mut column = 0;
            while column < across {
                let node = |level: u32| (level, column >> level, row >> level);
                let is_in_use = |level: u32| column >> level == row >> level && column >> level <= 31 >> level;
                let empty = (0..=top).rev().find(|&level| !is_in_use(level));
                lowest = lowest.min(empty.unwrap_or(0));
                if empty.is_none() && layer > 0 {
                    bits.put(0);
                    column += 1;
                    continue;
                }
                // `empty`: the highest node over this block that has none in use
                for level in (empty.unwrap_or(0)..=top).rev() {
                    if (layer == 0 || !is_in_use(level)) && told.insert(node(level)) {
                        bits.put(is_in_use(level).into());
                    }
                }
                match empty {
                    Some(level) => column = ((column >> level) + 1) << level,
                    None => {
                        (0..=top)
                            .rev()
                            .filter(|&level| told_planes.insert(node(level)))
                            .for_each(|_| bits.put(1));
                        // one pass, lengths of three bits, one byte
                        bits.number(0b00001, 5);
                        column += 1;
                    }
                }
            }
            row = ((row >> lowest) + 1) << lowest;
        }
        // nothing in the two other bands
        bits.number(0, 2);
        // the lower resolutions come first
        packets.extend([0; 5]);
        packets.extend(bits.end_header());
        packets.resize(packets.len() + if layer == 0 { 32 } else { 0 }, 0x5A);
    }
    packets
}

/// 32 blocks in use, among 2048 or among 65536, in 32 rows or in 32 columns.
#[test]
fn a_layer_costs_the_blocks_that_it_names_and_not_the_others() {
    let [few, wide, tall] = [(64, 32), (2048, 32), (32, 2048)].map(|(across, down)| {
        let header = Header {
            components: 1,
            block: (2, 2),
            layers: 1000,
            ..Header::of_one_tile(8 * across, 8 * down)
        };
        let file = header.file(&diagonal(across, down, 1000));
        let made = check(&format!("32 blocks in use of {across} x {down}"), &file, 5, 64).expect("a sound file");
        assert!(made.has_enough && made.is_complete);
        cost(|| Reader::default().read(&file, 5, PROOF)).1.cycles
    });
    println!("{few}, {wide} and {tall} cycles");
    assert!(
        wide.max(tall) <= 4 * few,
        "{wide} and {tall} cycles among many blocks, {few} among few"
    );
}

#[test]
fn small_blocks_in_a_wide_picture_take_little_memory() {
    for side in 2..=6 {
        for depth in [8, 16] {
            let header = Header {
                components: 4,
                levels: 1,
                block: (side, side),
                depth,
                ..Header::of_one_tile(8192, 64)
            };
            let (across, down) = (4096 >> side, 32u32.div_ceil(1 << side));
            let packets = [1, 3].map(|bands| full_blocks(across, down, bands).repeat(4)).concat();
            let name = format!("8192 x 64, 4 components of {depth} bits, blocks of {}", 1 << side);
            let made = check(&name, &header.file(&packets), 0, 64).expect("a sound file");
            assert!(made.has_enough && made.is_complete, "{name}");
        }
    }
}

#[test]
fn as_many_tiles_as_there_can_be_are_read_in_little_time() {
    let header = Header {
        size: (255, 257),
        tile: (1, 1),
        levels: 0,
        ..Header::default()
    };
    let file = header.file(&full_blocks(1, 1, 1).repeat(3));
    let made = check("65535 tiles of one sample", &file, 0, 64).expect("a sound file");
    assert!(made.has_enough && made.is_complete);
}

#[test]
fn pictures_of_any_shape_and_far_halvings_take_little() {
    for (width, height) in [(16_384, 1), (1, 16_384), (16_384, 128), (128, 16_384)] {
        let header = Header {
            components: 4,
            depth: 12,
            ..Header::of_one_tile(width, height)
        };
        let _ = check(
            &format!("{width} x {height} of 12 bits, nothing in it"),
            &header.file(&[0; 24]),
            0,
            64,
        );
    }
    // the largest picture there can be
    for (precinct, discard) in [(None, 32), (None, 22), (Some(1), 32), (Some(1), 22)] {
        for order in 0..5 {
            let header = Header {
                levels: 32,
                precinct,
                order,
                ..Header::of_one_tile(u32::MAX, u32::MAX)
            };
            let name = format!("2^32 - 1 a side, precincts {precinct:?}, order {order}, {discard} times halved");
            let _ = check(&name, &header.file(&[0x80; 200]), discard, 64);
        }
    }
}

/// A hundred passes over 64 x 64 samples, in three bits each: the work of a block follows its bytes, not what they announce.
#[test]
fn deep_blocks_without_a_byte_cost_little() {
    // each pass with its own end, alone and with the other things that a style may ask for
    for block_style in [0x04, 0x05, 0x0C, 0x26, 0x3F] {
        let header = Header {
            components: 1,
            levels: 0,
            block_style,
            guard_bits: 7,
            depth: 28,
            ..Header::of_one_tile(512, 512)
        };
        let file = header.file(&hollow_blocks(8, 8, 1, 100));
        let _ = check(&format!("64 blocks of 100 passes, style {block_style:#x}"), &file, 0, 32);
    }
}

/// A file of 40000 tiles, each of which has settings of its own.
fn settings_of_many_tiles() -> Vec<u8> {
    let header = Header {
        size: (4000, 4000),
        tile: (20, 20),
        components: 1,
        levels: 0,
        ..Header::default()
    };
    let own = [
        &[0xFF, 0x53, 0, 9, 0, 0, 0, 4, 4, 0, 1][..],
        &[0xFF, 0x5D, 0, 5, 0, 0x40, 9 << 3],
        &[0xFF, 0x5E, 0, 5, 0, 0, 0],
    ]
    .concat();
    let mut file = header.start();
    (0..header.tile_count()).for_each(|tile| part(&mut file, tile, 0, &own, &[]));
    file.extend(EOC);
    file
}

/// The headers and the pixels share one budget: what the former hold is no longer there for the latter.
#[test]
fn settings_of_many_tiles_leave_less_room_for_the_pixels() {
    let file = settings_of_many_tiles();
    let limits = Limits {
        bytes: 64 << 20,
        ..Limits::default()
    };
    let (result, taken) = cost(|| Reader::default().read_within(&limits, &file, 0, PROOF).map(|_| ()));
    println!("{} bytes, {:.1} MB taken, {result:?}", file.len(), taken.bytes as f64 / 1e6);
    assert!(taken.bytes < 80 * MEGABYTE, "{} bytes for a budget of 64 MB", taken.bytes);
}

/// The path of the textures looks at the headers of every file before it leaves some to the other one: within the limits as well.
#[test]
fn a_look_at_the_headers_takes_no_more_than_the_limits_allow() {
    let file = settings_of_many_tiles();
    let limits = Limits {
        bytes: 16 << 20,
        ..Limits::default()
    };
    let mut decoder = one_picture::Decoder::default();
    let (result, taken) = cost(|| decoder.picture(&file, 0, &limits).map(|_| ()));
    println!("{} bytes, {:.1} MB taken, {result:?}", file.len(), taken.bytes as f64 / 1e6);
    assert_eq!(result, Err(Error::TooLarge));
    assert!(taken.bytes < 16 * MEGABYTE, "{} bytes for a budget of 16 MB", taken.bytes);
}

/// What the first reading kept goes back before the search in a main header, which has all the memory.
#[test]
fn a_search_takes_the_place_of_what_was_kept() {
    let header = Header {
        components: 1,
        levels: 0,
        ..Header::of_one_tile(64, 64)
    };
    // a packet that makes no sense, and a tile that goes on for long
    let file = header.file(&[&[0xEF][..], &[0xFF, 0x7F].repeat(1000), &vec![0; 14_000_000]].concat());
    let limits = Limits {
        bytes: 16 << 20,
        ..Limits::default()
    };
    let (is_ok, taken) = cost(|| Reader::default().read_within(&limits, &file, 0, PROOF).is_ok());
    println!("{:.1} MB taken", taken.bytes as f64 / 1e6);
    assert!(is_ok && taken.bytes < 20 * MEGABYTE, "{} bytes for a budget of 16 MB", taken.bytes);
}

/// And what the search kept goes back before the pixels.
#[test]
fn a_picture_takes_the_place_of_a_search() {
    let header = Header {
        components: 4,
        levels: 0,
        layers: 2,
        block: (2, 6),
        ..Header::of_one_tile(4000, 4000)
    };
    // the fifth packet makes no sense; and for one of the guesses, the four before it have sixteen times as many blocks
    let file = header.file(&[&[0x80; 4][..], &[0xEF], &[0xFF, 0x7F].repeat(1000), &vec![0; 1_000_000]].concat());
    let limits = Limits {
        bytes: 64 << 20,
        ..Limits::default()
    };
    let (is_ok, taken) = cost(|| Reader::default().read_within(&limits, &file, 0, PROOF).is_ok());
    println!("{:.1} MB taken", taken.bytes as f64 / 1e6);
    assert!(is_ok && taken.bytes < 80 * MEGABYTE, "{} bytes for a budget of 64 MB", taken.bytes);
}
