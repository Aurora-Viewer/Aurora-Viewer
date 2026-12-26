//! The memory that a picture takes, and what a caller is told when it allows less than that.

use super::counting::cost;
use super::maker::by_hand::{Brought, Header, RowOfBlocks, blocks_of, full_blocks, hollow_blocks, part};
use super::maker::codestream::{EOC, segment};
use super::maker::options::Options;
use super::maker::{Example, random};
use super::steps::many_components;
use super::{ALL, PROOF, Reader, check_all};
use crate::codestream::Codestream;
use crate::general::{Decoder, Want};
use crate::picture::{Error, Limits, begin, was_short};
use crate::witness::blocks::Dice;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const MEGABYTE: isize = 1 << 20;

/// Reads a file with its mips or without. Whether it is sound, and the most bytes that this took in all, pixels included.
fn weigh(name: &str, file: &[u8], limits: &Limits, mips: bool) -> (Result<bool, Error>, isize) {
    let (mut reader, want) = (Reader::default(), Want { mips, proof: true });
    let (read, taken) = cost(|| {
        reader
            .read_within(limits, file, 0, want)
            .map(|(made, _)| made.has_enough && made.is_complete)
    });
    println!(
        "{name}: {} bytes, {read:?}, {:.1} MB in all, {:.1} kept",
        file.len(),
        taken.bytes as f64 / 1e6,
        taken.kept as f64 / 1e6
    );
    // 16 for the packets, 16 for the samples, and some for the wavelets
    assert!(taken.kept < 36 * MEGABYTE, "{name}: {} bytes kept", taken.kept);
    (read, taken.bytes)
}

/// The textures of a viewer, 2048 a side, are far from the budget whatever their blocks. (A quarter of that side here, and a sixteenth of
/// the budget: the blocks, their passes and the pixels go with the surface, and the samples held with the side.)
#[test]
fn a_large_texture_is_never_too_large() {
    let limits = Limits {
        bytes: Limits::default().bytes / 16,
        ..Limits::default()
    };
    for (side, passes) in [(6, 100), (5, 100), (4, 43), (3, 1), (2, 43), (2, 100)] {
        let across = 512 >> side;
        let header = Header {
            components: 5,
            levels: 0,
            block: (side, side),
            block_style: 4,
            guard_bits: 7,
            depth: 28,
            ..Header::of_one_tile(512, 512)
        };
        let file = header.file(&hollow_blocks(across, across, 1, passes).repeat(5));
        let name = format!("5 components of 512 x 512, blocks of {} of {passes} passes", 1 << side);
        let (is_sound, bytes) = weigh(&name, &file, &limits, true);
        assert_eq!(is_sound, Ok(true), "{name}");
        assert!(bytes < 16 * MEGABYTE, "{name}: {bytes} bytes");
    }
}

/// `side` x `side` blocks of 4 x 4 samples, in all the bands of all the components.
fn tiny_blocks(side: u32, components: usize, levels: u8, packet: fn(u32, u32, u32) -> Vec<u8>) -> Vec<u8> {
    let header = Header {
        components,
        levels,
        block: (2, 2),
        ..Header::of_one_tile(side, side)
    };
    let of_level = |level: u8| match level {
        0 => packet((side >> levels) / 4, (side >> levels) / 4, 1),
        _ => packet((side >> (levels + 1 - level)) / 4, (side >> (levels + 1 - level)) / 4, 3),
    };
    let packets: Vec<u8> = (0..=levels).flat_map(|level| of_level(level).repeat(components)).collect();
    header.file(&packets)
}

#[test]
fn the_blocks_of_a_picture_are_not_all_there_at_once() {
    // 5.3 MB of pixels and mips, for a quarter of a million blocks
    let (is_sound, bytes) = weigh(
        "4 components of 1024 x 1024",
        &tiny_blocks(1024, 4, 5, full_blocks),
        &Limits::default(),
        true,
    );
    assert_eq!(is_sound, Ok(true));
    assert!(bytes < 20 * MEGABYTE, "{bytes} bytes");
}

/// Three million blocks: there is room for them with the pixels alone, and not with the mips.
#[test]
fn a_picture_past_the_budget_is_refused_before_the_memory_is_taken() {
    let file = tiny_blocks(4096, 3, 0, |across, down, bands| hollow_blocks(across, down, bands, 1));
    let limits = Limits {
        bytes: Limits::default().bytes / 4,
        ..Limits::default()
    };
    for (mips, expected) in [(true, Err(Error::TooLarge)), (false, Ok(true))] {
        let (read, bytes) = weigh("3 components of 4096 x 4096", &file, &limits, mips);
        assert_eq!(read, expected, "with mips: {mips}");
        assert!(bytes <= limits.bytes as isize, "{bytes} bytes with mips: {mips}");
    }
}

/// The samples of the blocks wait until the picture comes to their rows: in a wide picture of many planes they take more than its pixels.
#[test]
fn the_samples_that_wait_count_as_well() {
    let header = Header {
        components: 4,
        levels: 0,
        depth: 38,
        guard_bits: 7,
        ..Header::of_one_tile(16_384, 64)
    };
    let file = header.file(&hollow_blocks(256, 1, 1, 1).repeat(4));
    let pixels = 4 * 16_384 * 64;
    // eight bytes a sample
    let samples = 4 * 16_384 * 64 * 8;
    let (mut reader, mut held) = (Reader::default(), 0);
    let mut read = |bytes: usize| {
        let limits = Limits {
            bytes: bytes as u64,
            ..Limits::default()
        };
        let (read, taken) = cost(|| {
            let read = reader.read_within(&limits, &file, 0, Want { mips: false, proof: true });
            read.map(|(made, _)| made.is_complete)
        });
        println!("{read:?}: {} bytes", taken.bytes);
        assert!(held + taken.bytes <= bytes as isize, "{} bytes of {bytes}", held + taken.bytes);
        // (nothing of it stays, for it is far more than a usual picture asks for)
        held += taken.kept;
        assert!(held < 17 * MEGABYTE, "{held} bytes kept");
        read
    };
    let little = pixels + samples * 9 / 10;
    let enough = pixels + samples + samples / 2;
    for (bytes, expected) in [(little, Err(Error::TooLarge)), (enough, Ok(true)), (little, Err(Error::TooLarge))] {
        assert_eq!(read(bytes), expected, "{bytes} bytes");
    }
    // a picture that was given up leaves nothing to the next one, however small
    assert!(reader.read(&Header::of_one_tile(64, 64).file(&[0; 18]), 0, ALL).is_ok());
}

/// Tiles are read together as long as there is room for all of them, else one by one, and it is the same picture.
#[test]
fn tiles_that_have_no_room_together_are_read_one_by_one() {
    // Two blocks: one has nine million bytes for its only pass, and the tile is in two parts, that are put together. The other one has
    // a hundred passes in one byte, the last ones of which are paid by the pixels: of all the tiles, whatever was given back meanwhile.
    // (37 planes of 8 bits: what shows is in the last ones)
    let header = Header {
        size: (256, 64),
        tile: (128, 64),
        components: 1,
        levels: 0,
        guard_bits: 7,
        exponent: Some(31),
        ..Header::default()
    };
    let long = vec![0x35; 9_000_000];
    let (packet, body) = RowOfBlocks::new(&[(0, 3), (0, 0)]).packet(&[vec![(1, &long)], vec![(100, &[0xC4])]]);
    let mut file = header.start();
    for tile in 0..2 {
        part(&mut file, tile, 0, &[], &packet);
        part(&mut file, tile, 1, &[], &body);
    }
    file.extend(EOC);
    let mut reader = Reader::default();
    let mut read = |bytes: u64| {
        let limits = Limits {
            bytes,
            ..Limits::default()
        };
        let (read, taken) = cost(|| reader.read_within(&limits, &file, 0, ALL));
        let (made, pixels) = read.expect("a picture that fits");
        assert!(made.has_enough && made.is_complete, "{made:?}");
        (pixels, taken.bytes)
    };
    let (together, one_by_one) = (read(Limits::default().bytes), read(1 << 20));
    println!("{} bytes together, {} one by one", together.1, one_by_one.1);
    assert!(together.1 > 18_000_000 && one_by_one.1 < 17 * MEGABYTE);
    assert!(together.0 == one_by_one.0);
    let [left, right] = [0, 128].map(|column| together.0[4 * column..][..4 * 128].to_vec());
    assert!(left == right && left.iter().any(|&value| value != left[0] && value != 255));
}

/// What the memory must hold for a file is the same whatever the decoder keeps from others: a texture is not refused, nor accepted, for
/// what came before it.
#[test]
fn a_picture_asks_for_as_much_memory_whatever_came_before() {
    // samples of eight bytes, that wait for their rows
    let deep = |width: u32, components: usize| {
        let header = Header {
            components,
            levels: 0,
            depth: 38,
            guard_bits: 7,
            ..Header::of_one_tile(width, 64)
        };
        header.file(&hollow_blocks(width / 64, 1, 1, 1).repeat(components))
    };
    // a long list of resolutions, that grows
    let crowded = |components: usize| {
        let header = Header {
            components,
            levels: 32,
            order: 3,
            ..Header::of_one_tile(16, 16)
        };
        header.file(&[0; 300])
    };
    // a list as long, beside the bytes of a block that is in two parts
    let long = |bytes: usize| {
        let (_, mut file) = many_components(4000, 4, 2);
        let packet = blocks_of(&vec![0x5A; bytes], 1, 1, 1, 1);
        let (first, second) = packet.split_at(packet.len() / 2);
        part(&mut file, 0, 0, &[], first);
        part(&mut file, 0, 1, &[], second);
        file
    };
    let tiny = |components| tiny_blocks(1024, components, 0, full_blocks);
    // the megabytes that it asks for, between which two numbers of them, and what comes before
    let kinds = [
        (
            deep(8192, 4),
            18..40,
            vec![deep(4096, 4), deep(8192, 2), deep(1024, 4), tiny(1), tiny(4)],
        ),
        (
            crowded(12_000),
            18..40,
            vec![crowded(1000), crowded(1700), crowded(4000), crowded(7000), tiny(4)],
        ),
        (long(11 << 20), 16..40, vec![long(10), tiny(4)]),
    ];
    const STEP: u64 = 1 << 14;
    for (file, megabytes, mut others) in kinds {
        let read = |reader: &mut Reader, bytes: u64| {
            let limits = Limits {
                bytes,
                ..Limits::default()
            };
            let read = reader.read_within(&limits, &file, 0, Want { mips: false, proof: true });
            (read, was_short())
        };
        let (mut too_little, mut enough) = (megabytes.start << 20, megabytes.end << 20);
        while enough - too_little > STEP {
            let middle = (too_little + enough) / 2;
            let is_short = read(&mut Reader::default(), middle).1;
            (too_little, enough) = if is_short { (middle, enough) } else { (too_little, middle) };
        }
        println!("{enough} bytes");
        let expected = [enough, too_little].map(|bytes| read(&mut Reader::default(), bytes));
        assert!(expected[0].0.is_ok() && expected[1].0 == Err(Error::TooLarge));
        others.push(file.clone());
        for (index, other) in others.iter().enumerate() {
            let mut reader = Reader::default();
            for (bytes, expected) in [enough, too_little].into_iter().zip(&expected) {
                assert!(reader.read(other, 0, ALL).is_ok());
                assert!(read(&mut reader, bytes) == *expected, "{bytes} bytes after file {index}");
            }
        }
    }
}

/// And so is what its packets take, when only their proof is asked.
#[test]
fn a_proof_asks_for_as_much_memory_whatever_came_before() {
    let names = [
        "LRCP",
        "4 tiles",
        "PPT",
        "tile-parts in turn",
        "20 layers",
        "9 components",
        "blocks of 4 x 4",
    ];
    let mut files = names.map(|name| (name, Example::named(name, 5, true).file)).to_vec();
    // and one whose headers take more than its packets
    let header = Header {
        components: 1,
        ..Header::of_one_tile(16, 16)
    };
    let mut file = header.start();
    segment(&mut file, 0xFF5F, &[0, 0, 0, 1, 33, 1, 0].repeat(9000));
    part(&mut file, 0, 0, &[], &[0; 6]);
    file.extend(EOC);
    files.push(("9000 changes of the order", file));
    let is_whole = |decoder: &mut Decoder, file: &[u8], memory: usize| {
        let stream = Codestream::read(file).expect("a sound file");
        begin();
        (decoder.is_whole(file, &stream, memory), was_short())
    };
    for (name, file) in &files {
        let (mut too_little, mut enough) = (0, 1 << 26);
        while enough - too_little > 1 {
            let middle = (too_little + enough) / 2;
            match is_whole(&mut Decoder::default(), file, middle) {
                (true, false) => enough = middle,
                (false, true) => too_little = middle,
                other => panic!("{name}, {middle} bytes: {other:?}"),
            }
        }
        let headers = Codestream::read(file).expect("a sound file").held;
        println!("{name}: {enough} bytes, {headers} of them for the headers");
        assert!(enough > headers, "{name}");
        for (_, other) in &files {
            let mut decoder = Decoder::default();
            for (memory, expected) in [(enough, (true, false)), (too_little, (false, true)), (enough, (true, false))] {
                assert_eq!(is_whole(&mut decoder, other, 1 << 26), (true, false));
                assert_eq!(is_whole(&mut decoder, file, memory), expected, "{name}, {memory} bytes");
            }
        }
    }
}

/// What the blocks of a tile take is there for the packets of the next one, be it much or little.
#[test]
fn a_tile_has_the_memory_that_the_one_before_it_took() {
    // eight bytes a sample, then two; and the bytes of the second tile, in two parts that are put together
    for (depth, guard_bits, bytes) in [(38, 7, 12_000_000), (8, 2, 13_500_000)] {
        let header = Header {
            size: (16_384, 128),
            tile: (16_384, 64),
            components: 1,
            levels: 0,
            depth,
            guard_bits,
            ..Header::default()
        };
        let mut file = header.start();
        let mut tile = |number: u32, blocks: usize, bytes: &[u8]| {
            let told: Vec<(u32, u32)> = (0..256).map(|block| (u32::from(block >= blocks), 0)).collect();
            let brings: Vec<Brought> = (0..256)
                .map(|block| if block < blocks { vec![(1, bytes)] } else { vec![] })
                .collect();
            let (packet, body) = RowOfBlocks::new(&told).packet(&brings);
            part(&mut file, number, 0, &[], &packet);
            part(&mut file, number, 1, &[], &body);
        };
        tile(0, 100, &[0x35]);
        tile(1, 1, &vec![0x35; bytes]);
        file.extend(EOC);
        let limits = Limits {
            bytes: 4 * 16_384 * 128,
            ..Limits::default()
        };
        let (read, taken) = cost(|| Reader::default().read_within(&limits, &file, 0, PROOF));
        println!("{} bytes", taken.bytes);
        assert!(read.is_ok_and(|(made, _)| made.is_complete), "{depth} bits");
        assert!(taken.bytes <= limits.bytes as isize + 16 * MEGABYTE, "{} bytes", taken.bytes);
    }
}

/// A damaged tile whose bytes leave no room for a copy of them: nothing is put right in it, for a search changes them again and again. But
/// what they say as they are is drawn, and the caller is told that there may be more.
#[test]
fn a_damaged_tile_that_leaves_no_room_for_a_search_is_read_as_it_is() {
    let bytes = [0x12; 10];
    let mut row = RowOfBlocks::new(&[(0, 2), (1, 2)]);
    let (first, second) = (row.packet(&[vec![(4, &bytes)], vec![]]), row.packet(&[vec![], vec![(4, &bytes)]]));
    let header = Header {
        components: 1,
        levels: 0,
        layers: 2,
        ..Header::of_one_tile(128, 64)
    };
    let of_packets = |packets: &[&[u8]]| {
        let picture = Reader::default().read(&header.file(&packets.concat()), 0, PROOF);
        let (made, pixels) = picture.expect("something of the picture");
        (made.has_enough, pixels)
    };
    let (_, right) = of_packets(&[&first.0, &first.1, &second.0, &second.1]);
    let (_, half) = of_packets(&[&first.0, &first.1, &[0]]);
    assert!(right != half);
    // the second packet has nothing for the first block, and millions of empty planes for the other one
    let mut packets = [&first.0[..], &first.1, &[0xA0]].concat();
    packets.resize(20_000_000, 0);
    let file = header.file(&packets);
    let limits = Limits {
        bytes: 4 * 128 * 64,
        ..Limits::default()
    };
    let (read, taken) = cost(|| Reader::default().read_within(&limits, &file, 0, PROOF));
    let (made, pixels) = read.expect("the first packet");
    assert_eq!((was_short(), made.has_enough, pixels == half), (true, false, true));
    println!("{} bytes", taken.bytes);
    assert!(taken.bytes < 16 * MEGABYTE, "{} bytes", taken.bytes);
}

/// A block that no machine takes may have all the bytes of a file, brought by several packets: what its decoder asks for counts like the
/// rest, and goes back to the system.
#[test]
fn what_a_single_block_takes_counts_as_well() {
    let header = Header {
        components: 1,
        levels: 0,
        layers: 2,
        guard_bits: 7,
        exponent: Some(31),
        ..Header::of_one_tile(64, 64)
    };
    let (half, mut row) = (vec![0x35; 10_000_000], RowOfBlocks::new(&[(0, 0)]));
    let mut packets = vec![];
    for _ in 0..2 {
        let (packet, body) = row.packet(&[vec![(1, &half)]]);
        packets.extend([packet, body].concat());
    }
    let (file, small) = (header.file(&packets), Header::of_one_tile(64, 64).file(&[0; 18]));
    let mut reader = Reader::default();
    // (its bytes are put together in a list that doubles: three times as many)
    for (megabytes, expected) in [(40, Err(Error::TooLarge)), (70, Ok(true)), (40, Err(Error::TooLarge))] {
        let limits = Limits {
            bytes: megabytes << 20,
            ..Limits::default()
        };
        let (read, taken) = cost(|| reader.read_within(&limits, &file, 0, PROOF).map(|(made, _)| made.is_complete));
        println!("{megabytes} MB: {read:?}, {} bytes, {} kept", taken.bytes, taken.kept);
        assert_eq!(read, expected, "{megabytes} MB");
        assert!(taken.bytes <= limits.bytes as isize, "{} bytes", taken.bytes);
        assert!(taken.kept < MEGABYTE, "{} bytes kept", taken.kept);
        // a picture that was given up leaves nothing to the next one
        assert!(reader.read(&small, 0, ALL).is_ok(), "after {megabytes} MB");
    }
}

/// The same decoder has several of them, which want something else each: the first one here has the most pieces to put together, the other
/// one the most planes and the longest segment. Each of its lists stays as long as one of them needed it.
#[test]
fn what_blocks_of_two_kinds_take_adds_up() {
    let layers = 33;
    let header = Header {
        components: 1,
        levels: 0,
        layers,
        guard_bits: 7,
        exponent: Some(31),
        ..Header::of_one_tile(128, 64)
    };
    let mut file = header.start();
    // a region of interest, 255 planes above the rest
    segment(&mut file, 0xFF5E, &[0, 0, 255]);
    let (many, long) = (vec![0x35; 150_000], vec![0x35; 266_000]);
    let mut row = RowOfBlocks::new(&[(0, 272), (0, 0)]);
    let packets = (0..layers).flat_map(|layer| {
        let of_second = if layer < 6 { vec![(145, &long[..])] } else { vec![] };
        let (packet, body) = row.packet(&[vec![(1, &many)], of_second]);
        [packet, body].concat()
    });
    part(&mut file, 0, 0, &[], &packets.collect::<Vec<u8>>());
    file.extend(EOC);
    for (megabytes, expected) in [(16, Err(Error::TooLarge)), (20, Err(Error::TooLarge)), (32, Ok(true))] {
        let limits = Limits {
            bytes: (megabytes << 20) + 4 * 128 * 64,
            ..Limits::default()
        };
        let (read, taken) = cost(|| {
            Reader::default()
                .read_within(&limits, &file, 0, PROOF)
                .map(|(made, _)| made.has_enough)
        });
        println!("{megabytes} MB: {read:?}, {} bytes", taken.bytes);
        assert_eq!(read, expected, "{megabytes} MB");
        assert!(taken.bytes <= limits.bytes as isize, "{} bytes", taken.bytes);
    }
}

/// Nothing is kept from other files beside one that asks for all the memory, not even while its headers are in doubt.
#[test]
fn what_was_kept_goes_before_all_the_memory_is_asked_for() {
    let mut reader = Reader::default();
    let many_passes = Header {
        components: 5,
        levels: 0,
        block: (2, 2),
        block_style: 4,
        guard_bits: 7,
        depth: 28,
        ..Header::of_one_tile(512, 512)
    };
    let file = many_passes.file(&hollow_blocks(128, 128, 1, 100).repeat(5));
    let (_, before) = cost(|| reader.read(&file, 0, ALL).map(|_| ()));
    // a picture that is too wide, with a long list of resolutions
    let crowded = Header {
        components: 12_000,
        levels: 32,
        order: 3,
        ..Header::of_one_tile(20_000, 16)
    };
    let limits = Limits {
        bytes: 24 << 20,
        ..Limits::default()
    };
    let (read, taken) = cost(|| reader.read_within(&limits, &crowded.file(&[0; 300]), 0, ALL).map(|_| ()));
    println!("{} bytes kept, then {} more", before.kept, taken.bytes);
    assert_eq!((read, was_short()), (Err(Error::TooLarge), false));
    assert!(before.kept > 8 * MEGABYTE && taken.bytes > 0);
    assert!(before.kept + taken.bytes <= limits.bytes as isize);
}

/// The buffer of the caller may hold the picture before: it goes before the next one comes.
#[test]
fn two_pictures_are_never_there_at_a_time() {
    let mut reader = Reader::default();
    let mut pixels = vec![];
    let mut decode = |side: u32| {
        let file = Header::of_one_tile(side, side).file(&[0; 18]);
        let limits = Limits::default();
        let (made, taken) = cost(|| {
            let Reader { general, blocks } = &mut reader;
            general.decode(&file, 0, Want { mips: false, proof: false }, &limits, blocks, &mut pixels)
        });
        assert!(made.is_ok_and(|made| made.has_enough));
        taken.bytes
    };
    let first = decode(1024);
    let more = decode(1500) - (4 * (1500 * 1500 - 1024 * 1024));
    assert!(first >= 4 << 20 && more < MEGABYTE, "{more} bytes more than the second picture");
    // nor beside a file that is copied, for the search of what is wrong in its main header: two bytes, and it is not found
    let mut file = Header::of_one_tile(64, 64).file(&vec![0; 3 << 20]);
    let style = file.windows(2).position(|two| two == [0xFF, 0x52]).expect("a COD segment");
    (file[style + 5], file[style + 13]) = (9, 9);
    let (made, taken) = cost(|| {
        let Reader { general, blocks } = &mut reader;
        general.decode(&file, 0, ALL, &Limits::default(), blocks, &mut pixels)
    });
    println!("{made:?}, {} bytes", taken.bytes);
    assert!(matches!(made, Err(Error::Damaged(_))));
    assert!(taken.bytes < MEGABYTE, "{} bytes more than the last picture", taken.bytes);
}

/// The mips are bytes like the others; and a picture whose bytes cannot be numbered is refused, whatever the caller allows.
#[test]
fn the_bytes_of_the_mips_count() {
    let file = Header::of_one_tile(600, 400).file(&[0; 18]);
    let read = |file: &[u8], limits: Limits, mips: bool| {
        let read = Reader::default().read_within(&limits, file, 0, Want { mips, proof: false });
        read.map(|(made, pixels)| (made.levels.len(), pixels.len()))
    };
    let just = Limits {
        bytes: 600 * 400 * 4,
        ..Limits::default()
    };
    assert_eq!(read(&file, just, false), Ok((1, 600 * 400 * 4)));
    assert_eq!(read(&file, just, true), Err(Error::TooLarge));
    let all = Limits {
        side: u64::MAX,
        pixels: u64::MAX,
        bytes: u64::MAX,
    };
    let largest = Header {
        levels: 0,
        ..Header::of_one_tile(u32::MAX, u32::MAX)
    };
    assert_eq!(read(&largest.file(&[0; 3]), all, true), Err(Error::TooLarge));
}

/// A caller may give little room at first, and more to the few files that lacked some: it is told which ones, even when a picture came out,
/// for a header that asks for too much is taken for a damaged one.
#[test]
fn a_picture_that_more_room_would_change_is_told() {
    let little = Limits {
        pixels: 1500,
        ..Limits::default()
    };
    let (was_told, was_not) = (AtomicUsize::new(0), AtomicUsize::new(0));
    check_all(200, |reader, number| {
        let mut file = Example::new(random::often_common(number as u64)).file;
        let mut dice = Dice::new(number as u64);
        if number % 2 == 1 {
            let place = dice.below(file.len());
            file[place] ^= 1 << dice.below(8);
        }
        let some = reader.read_within(&little, &file, 0, ALL);
        if was_short() {
            was_told.fetch_add(1, Relaxed);
            return None;
        }
        was_not.fetch_add(1, Relaxed);
        let all = reader.read_within(&Limits::default(), &file, 0, ALL);
        (some != all).then(|| format!("seed {number}: another picture, and nothing told"))
    });
    let (was_told, was_not) = (was_told.into_inner(), was_not.into_inner());
    println!("{was_told} were told, {was_not} were not");
    assert!(was_told > 50 && was_not > 50);
}

/// The longest side is not a matter of room: a picture past it is refused whatever else is allowed.
#[test]
fn a_side_that_is_too_long_is_not_told_as_a_lack_of_room() {
    let file = Example::new(Options::default()).file;
    let read = |limits: Limits| {
        let read = Reader::default().read_within(&limits, &file, 0, ALL);
        (read.map(|(made, _)| made.levels[0].width), was_short())
    };
    let usual = Limits::default();
    assert_eq!(read(Limits { pixels: 1199, ..usual }), (Err(Error::TooLarge), true));
    // (nor does the one before count)
    assert_eq!(read(Limits { side: 39, ..usual }), (Err(Error::TooLarge), false));
    assert_eq!(read(usual), (Ok(40), false));
}
