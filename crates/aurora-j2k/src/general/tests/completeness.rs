//! [`Made::is_complete`](crate::general::Made::is_complete) is a proof: one test for each way that a file has to lie about being whole. And
//! `has_enough` is a promise: more of the file would not change the picture.

use super::maker::by_hand::{Header, RowOfBlocks, blocks_of, part};
use super::maker::codestream::{EOC, segment};
use super::maker::{Example, choices, random, within};
use super::{PROOF, Reader, parts};
use crate::codestream::Codestream;
use crate::general::Want;
use crate::picture::{Error, Limits};
use crate::witness::blocks::Dice;
use std::ops::Range;

/// Whether a file is proved whole: with its picture, with a quarter of its sides, for which other packets are needed, and by its packets
/// alone. They say the same, unless the blocks that are decoded have something to say.
fn proofs(reader: &mut Reader, file: &[u8]) -> [bool; 3] {
    let [whole, small] = [0, 2].map(|discard| reader.read(file, discard, PROOF).is_ok_and(|(made, _)| made.is_complete));
    let alone = Codestream::read(file).is_ok_and(|stream| reader.general.is_whole(file, &stream, usize::MAX));
    assert!(
        small >= whole && alone >= small,
        "less is proved with fewer blocks: {:?}",
        [whole, small, alone]
    );
    [whole, small, alone]
}

/// Two files of each of these choices.
fn files(names: &[&str]) -> Vec<(String, Vec<u8>)> {
    let mut files = vec![];
    for name in names {
        for (seed, is_reversible) in [(0, true), (1, false)] {
            files.push((format!("{name}, {seed}"), Example::named(name, seed, is_reversible).file));
        }
    }
    files
}

const SOME: [&str; 14] = [
    "LRCP",
    "RLCP",
    "CPRL",
    "4 tiles",
    "SOP",
    "EPH",
    "PPM",
    "PPT",
    "tile-parts in a row",
    "tile-parts in turn",
    "a last tile-part without a length",
    "JP2",
    "9 components",
    "symbols at the end of the planes",
];

/// Fails when a file made from one of `names` by `change` is proved whole.
#[track_caller]
fn none_is_proved<Changed: IntoIterator<Item = (String, Vec<u8>)>>(names: &[&str], change: impl Fn(&[u8]) -> Changed) {
    let mut reader = Reader::default();
    for (name, file) in files(names) {
        for (what, changed) in change(&file) {
            assert!(
                proofs(&mut reader, &changed) == [false; 3],
                "{name}, of {} bytes: {what}",
                file.len()
            );
        }
    }
}

/// Adds to the length that the tile-part at `at` says, if it says one.
fn lengthen(file: &mut [u8], at: usize, by: i64) {
    let field = file[at + 6..].first_chunk_mut::<4>().expect("a SOT segment");
    let length = i64::from(u32::from_be_bytes(*field));
    if length > 0 {
        *field = ((length + by) as u32).to_be_bytes();
    }
}

#[test]
fn a_file_that_is_whole_is_proved() {
    let mut reader = Reader::default();
    for (name, file) in files(&SOME) {
        assert!(proofs(&mut reader, &file) == [true; 3], "{name}");
    }
}

#[test]
fn a_file_that_is_cut_is_not_proved() {
    none_is_proved(&SOME, |file| {
        let all = file.len();
        let lengths = (0..25).map(|part| all * part / 25).chain(all - 12..all);
        let cut = |length: usize| {
            [
                (format!("{length} bytes"), file[..length].to_vec()),
                (format!("{length} bytes, then an end mark"), [&file[..length], &EOC].concat()),
            ]
        };
        // (the end mark behind all but itself is the whole file)
        lengths.flat_map(cut).filter(|(_, cut)| cut != file).collect::<Vec<_>>()
    });
}

/// The same, and the length of the tile-part agrees: only its packets can tell.
#[test]
fn packets_that_are_missing_without_a_trace_are_noticed() {
    none_is_proved(&SOME, |file| {
        let last = parts(file).pop().expect("a tile-part");
        let missing = (1..30).map(|part| (last.len() - 14) * part / 30).filter(|&missing| missing > 0);
        let without = |missing: usize| {
            let mut cut = [&file[..last.end - missing], &file[last.end..]].concat();
            lengthen(&mut cut, last.start, -(missing as i64));
            (format!("without {missing} bytes"), cut)
        };
        missing.map(without).collect::<Vec<_>>()
    });
}

/// A tile without a byte, whose packets are those of a fifth component: they change nothing to the picture, but they should be there.
#[test]
fn a_component_that_nobody_sees_is_missing_all_the_same() {
    let header = Header {
        size: (32, 8),
        tile: (16, 8),
        components: 5,
        levels: 0,
        ..Header::default()
    };
    let mut start = header.start();
    // SOC, the marker and the length of SIZ, 36 bytes, then three for each component: the first four have a column in 32
    (0..4).for_each(|component| start[2 + 4 + 36 + 3 * component + 1] = 32);
    let file = |second_tile: &[u8]| {
        let mut file = start.clone();
        part(&mut file, 0, 0, &[], &[0; 5]);
        part(&mut file, 1, 0, &[], second_tile);
        file.extend(EOC);
        file
    };
    let mut reader = Reader::default();
    assert_eq!(proofs(&mut reader, &file(&[0])), [true; 3]);
    assert_eq!(proofs(&mut reader, &file(&[])), [false; 3]);
    let (made, _) = reader.read(&file(&[]), 0, PROOF).expect("a picture");
    assert!(made.has_enough);
}

/// Settings of a tile that make no sense, and those of the main header when no tile has a byte: the picture is not said to be there.
#[test]
fn a_tile_whose_settings_make_no_sense_is_missing() {
    let header = Header {
        size: (32, 16),
        tile: (16, 16),
        components: 1,
        ..Header::default()
    };
    // a step for the lowest band alone
    let mut too_few_steps = vec![];
    segment(&mut too_few_steps, 0xFF5C, &[0x40, 0x48]);
    let mut file = header.start();
    part(&mut file, 0, 0, &[], &[0; 6]);
    part(&mut file, 1, 0, &too_few_steps, &[0; 6]);
    file.extend(EOC);
    let mut reader = Reader::default();
    assert_eq!(proofs(&mut reader, &file), [false; 3]);
    for want in [PROOF, Want::default()] {
        let (made, _) = reader.read(&file, 0, want).expect("the first tile");
        assert!(!made.has_enough && !made.is_complete);
    }
    let mut file = header.start();
    file.extend(&too_few_steps);
    (0..2).for_each(|tile| part(&mut file, tile, 0, &[], &[]));
    for want in [PROOF, Want::default()] {
        let refused = reader.read(&file, 0, want).err();
        assert_eq!(refused, Some(Error::Damaged("too few quantiser steps")));
    }
}

#[test]
fn what_no_packet_explains_is_no_proof() {
    none_is_proved(&["LRCP", "4 tiles", "tile-parts in turn", "PPM"], |file| {
        let last = parts(file).pop().expect("a tile-part");
        [&[0u8][..], &[0, 0, 0], &[0x12, 0x34]].map(|more| {
            let mut longer = [&file[..last.end], more, &file[last.end..]].concat();
            lengthen(&mut longer, last.start, more.len() as i64);
            (format!("{more:?} after the packets"), longer)
        })
    });
    none_is_proved(&["LRCP", "4 tiles", "a last tile-part without a length"], |file| {
        let changed = [
            ("no end mark", file[..file.len() - 2].to_vec()),
            ("a byte after it", [file, &[0]].concat()),
            ("two of them", [file, &EOC].concat()),
        ];
        changed.map(|(what, file)| (what.to_owned(), file))
    });
}

#[test]
fn a_length_or_a_number_that_lies_is_no_proof() {
    none_is_proved(&["LRCP", "4 tiles", "tile-parts in a row"], |file| {
        let changes = parts(file)
            .into_iter()
            .flat_map(|part| [-3, -1, 1, 2, 1000].map(|by| (part.start, by)));
        let change = |(at, by)| {
            let mut changed = file.to_vec();
            lengthen(&mut changed, at, by);
            (format!("{by} in the length of the part at {at}"), changed)
        };
        changes.map(change).collect::<Vec<_>>()
    });
    none_is_proved(&["LRCP", "tile-parts in a row"], |file| {
        let count = parts(file).len() as u8;
        let changes = parts(file).into_iter().flat_map(|part| {
            // one part more than there are, or a part with the number of the next one
            [(part.start + 11, count + 1), (part.start + 10, file[part.start + 10] + 1)]
        });
        let change = |(at, value): (usize, u8)| {
            let mut changed = file.to_vec();
            changed[at] = value;
            (format!("{value} at {at}"), changed)
        };
        changes.map(change).collect::<Vec<_>>()
    });
    // the number of layers is the third field of the COD segment
    none_is_proved(&["3 layers", "20 layers"], |file| {
        let coding = file.windows(2).position(|two| two == [0xFF, 0x52]).expect("a coding style");
        [1, u8::MAX].map(|by| {
            let mut changed = file.to_vec();
            changed[coding + 7] = changed[coding + 7].wrapping_add(by);
            (format!("{} layers", changed[coding + 7]), changed)
        })
    });
}

#[test]
fn a_part_that_is_missing_or_twice_or_out_of_order_is_noticed() {
    none_is_proved(&["4 tiles", "tile-parts in a row", "tile-parts in turn"], |file| {
        let parts = parts(file);
        assert!(parts.len() > 1);
        let mut changed = vec![];
        for (number, part) in parts.iter().enumerate() {
            changed.push((format!("without part {number}"), [&file[..part.start], &file[part.end..]].concat()));
            changed.push((format!("part {number} twice"), [&file[..part.end], &file[part.start..]].concat()));
        }
        // two parts of a tile, exchanged
        let tile = |part: &Range<usize>| [file[part.start + 4], file[part.start + 5]];
        for pair in parts.windows(2).filter(|pair| tile(&pair[0]) == tile(&pair[1])) {
            let (one, two) = (pair[0].clone(), pair[1].clone());
            let exchanged = [&file[..one.start], &file[two.clone()], &file[one], &file[two.end..]].concat();
            changed.push((format!("the parts at {pair:?} exchanged"), exchanged));
        }
        changed
    });
}

#[test]
fn a_marker_that_is_wrong_or_missing_around_a_packet_is_noticed() {
    none_is_proved(&["SOP"], |file| {
        let starts = file.windows(4).enumerate().filter(|(_, four)| *four == [0xFF, 0x91, 0, 4]);
        let places: Vec<usize> = starts.map(|(at, _)| at).step_by(3).collect();
        assert!(places.len() > 1);
        let change = |at: usize| {
            let mut changed = file.to_vec();
            changed[at + 5] ^= 1;
            (format!("another number at {at}"), changed)
        };
        places.into_iter().map(change).collect::<Vec<_>>()
    });
    none_is_proved(&["EPH"], |file| {
        let part = parts(file)[0].start;
        let mark = part + file[part..].windows(2).position(|two| two == [0xFF, 0x92]).expect("an EPH marker");
        let mut changed = [&file[..mark], &file[mark + 2..]].concat();
        lengthen(&mut changed, part, -2);
        [("without its first EPH".to_owned(), changed)]
    });
}

#[test]
fn a_marker_in_the_bytes_of_a_block_is_noticed() {
    let changed_files = |file: &[u8]| {
        let part = parts(file)[0].clone();
        let after_ones = (part.start + 20..part.end - 1).filter(|&at| file[at] == 0xFF && file[at + 1] < 0x90);
        let change = |at: usize| {
            let mut changed = file.to_vec();
            changed[at + 1] = 0x90;
            (format!("a marker at {at}"), changed)
        };
        after_ones.step_by(9).map(change).collect::<Vec<_>>()
    };
    none_is_proved(&["LRCP", "noise", "256 x 256"], changed_files);
    let count: usize = files(&["LRCP", "noise", "256 x 256"])
        .iter()
        .map(|(_, file)| changed_files(file).len())
        .sum();
    assert!(count > 20, "{count}");
    // the last pair that is none, and the first one that is
    let header = Header {
        levels: 0,
        ..Header::of_one_tile(64, 64)
    };
    let file = |second: u8| header.file(&blocks_of(&[0x21, 0xFF, second, 0x43], 1, 1, 1, 1).repeat(3));
    let one = |second: u8| proofs(&mut Reader::default(), &file(second));
    assert_eq!([one(0x8F), one(0x90)], [[true; 3], [false; 3]]);
}

/// The bit after 0xFF in a packet header is zero, for nothing to look like a marker there.
#[test]
fn a_marker_in_a_packet_header_is_noticed() {
    let mut reader = Reader::default();
    let mut count = 0;
    for seed in 0..4 {
        let mut options = choices::named("PPT", seed, true);
        // (more headers)
        options.style.block = (2, 2);
        let file = Example::new(options).file;
        assert!(proofs(&mut reader, &file) == [true; 3]);
        let part = parts(&file)[0].clone();
        let packets = part.start
            + file[part.clone()]
                .windows(2)
                .position(|two| two == [0xFF, 0x93])
                .expect("a SOD marker");
        // behind the SOT segment, and the marker, the length and the number of a PPT segment
        let places = (part.start + 17..packets - 1).filter(|&at| file[at] == 0xFF && file[at + 1] < 0x80);
        for at in places.take(8) {
            let mut changed = file.clone();
            changed[at + 1] |= 0x80;
            assert!(proofs(&mut reader, &changed) == [false; 3], "seed {seed}, at {at}");
            count += 1;
        }
    }
    assert!(count > 5, "{count}");
}

#[test]
fn a_box_longer_than_the_file_is_no_proof() {
    none_is_proved(&["JP2"], |file| {
        let length = file.windows(4).position(|four| four == b"jp2c").expect("a box") - 4;
        let mut changed = file.to_vec();
        changed[length + 3] ^= 0x10;
        [("another length".to_owned(), changed)]
    });
}

/// The symbols that an encoder puts in its blocks tell of most of what changes there.
#[test]
fn a_block_with_symbols_tells_that_it_is_damaged() {
    let (mut reader, mut dice) = (Reader::default(), Dice::new(5));
    let (mut told, mut all) = (0, 0);
    for (_, file) in files(&["symbols at the end of the planes"]) {
        let part = parts(&file)[0].clone();
        for _ in 0..200 {
            let mut changed = file.clone();
            changed[part.start + 40 + dice.below(part.len() - 40)] ^= 1 << dice.below(8);
            all += 1;
            told += u32::from(!proofs(&mut reader, &changed)[0]);
        }
    }
    assert!(told * 10 > all * 9, "{told} of {all}");
}

#[test]
fn what_is_said_to_be_enough_gives_the_picture_of_the_whole_file() {
    let (mut reader, mut early) = (Reader::default(), 0);
    let no_proof = Want::default();
    for seed in 0..150 {
        let file = Example::new(random::often_common(seed)).file;
        let mut dice = Dice::new(seed);
        for discard in [0, 1, 3] {
            let (whole, pixels) = reader.read(&file, discard, no_proof).expect("a sound file");
            assert!(whole.has_enough && !whole.is_complete, "seed {seed}: a proof that nobody asked for");
            for _ in 0..6 {
                let length = within(&mut dice, 1..=file.len() as u64 - 1) as usize;
                let Ok((made, found)) = reader.read(&file[..length], discard, no_proof) else {
                    continue;
                };
                // (a file that is cut may say nothing of some tile, that has fewer levels than the others)
                if made.has_enough && made.discard == whole.discard {
                    early += 1;
                    let all = file.len();
                    assert!(found == pixels, "seed {seed}, {discard} times halved, {length} bytes of {all}");
                }
            }
        }
    }
    assert!(early > 60, "{early}");
}

/// The packed headers of a part come in numbered pieces, in any order. When the bytes stop before all of them are there, one that comes
/// after a missing one would be read in its place.
#[test]
fn packed_headers_that_are_cut_are_never_enough() {
    let (mut reader, mut cuts) = (Reader::default(), 0);
    for seed in 0..12 {
        let mut options = choices::named("PPT", seed, seed % 2 == 0);
        (options.parts, options.style.block) = (3, (2, 2));
        let file = Example::new(options).file;
        let (_, whole) = reader.read(&file, 0, PROOF).expect("a sound file");
        for part in parts(&file) {
            let packets = file[part.clone()]
                .windows(2)
                .position(|two| two == [0xFF, 0x93])
                .expect("a SOD marker");
            for end in (part.start + 12..=part.start + packets).step_by(11) {
                let Ok((made, pixels)) = reader.read(&file[..end], 0, PROOF) else {
                    continue;
                };
                assert!(!made.has_enough || pixels == whole, "seed {seed}, {end} bytes of {}", file.len());
                cuts += 1;
            }
        }
    }
    assert!(cuts > 1000, "{cuts}");
}

/// With packed headers, the last byte of a cut file may be the first one of a SOP marker: it is not what the packet behind it brings. In a
/// file that is whole, such a byte is what a packet brings.
#[test]
fn a_sop_marker_that_is_cut_is_not_the_byte_of_a_block() {
    let header = Header {
        components: 1,
        levels: 0,
        layers: 2,
        ..Header::of_one_tile(16, 16)
    };
    let file = |last: &[u8], has_last_sop: bool| {
        let mut blocks = RowOfBlocks::new(&[(0, 1)]);
        let packets = [blocks.packet(&[vec![(4, &[0x5A, 0x21, 0x3C])]]), blocks.packet(&[vec![(3, last)]])];
        let (mut headers, mut bodies) = (vec![0], vec![]);
        for (number, (header, body)) in packets.iter().enumerate() {
            headers.extend(header);
            if number == 0 || has_last_sop {
                segment(&mut bodies, 0xFF91, &[0, number as u8]);
            }
            bodies.extend(body);
        }
        let (mut file, mut packed) = (header.start(), vec![]);
        // the bit of the coding style that announces the segments
        let coding = file.windows(2).position(|two| two == [0xFF, 0x52]).expect("a coding style");
        file[coding + 4] |= 2;
        segment(&mut packed, 0xFF61, &headers);
        part(&mut file, 0, 0, &packed, &bodies);
        file.extend(EOC);
        file
    };
    let mut reader = Reader::default();
    let whole = file(&[0x47], true);
    assert_eq!(proofs(&mut reader, &whole), [true; 3]);
    // behind the marker of the last packet, its length, its number, the byte of the block, and the end mark
    let end = whole.len() - 2 - 1 - 4 - 1;
    assert_eq!(whole[end - 1..end + 1], [0xFF, 0x91]);
    for length in end - 1..whole.len() - 2 {
        let (made, _) = reader.read(&whole[..length], 0, PROOF).expect("a picture");
        assert!(!made.has_enough, "{length} bytes of {}", whole.len());
    }
    assert_eq!(proofs(&mut reader, &file(&[0xFF], false)), [true; 3]);
}

/// The limits are on what comes out: a picture of 30 000 a side opens once halved, whatever it weighs.
#[test]
fn a_file_larger_than_the_limits_opens_halved() {
    let mut reader = Reader::default();
    let header = Header::of_one_tile(30_000, 20_000);
    // six resolutions of three components: packets that all say that there is nothing
    let file = header.file(&[0; 18]);
    let mut read = |limits: Limits, discard| reader.read_within(&limits, &file, discard, PROOF);
    let limits = Limits::default();
    for discard in [0, 1] {
        assert_eq!(read(limits, discard).err(), Some(Error::TooLarge));
    }
    let (made, pixels) = read(limits, 3).expect("a picture within the limits");
    let picture = made.levels[0];
    assert_eq!(
        (picture.width, picture.height, made.discard, made.is_complete),
        (3750, 2500, 3, true)
    );
    assert_eq!(pixels, [128, 128, 128, 255].repeat(3750 * 2500));
    let all = 3750 * 2500;
    let exact = Limits {
        side: 3750,
        pixels: all,
        bytes: 4 * all,
    };
    assert!(read(exact, 3).is_ok());
    let short = [
        Limits { side: 3749, ..exact },
        Limits { pixels: all - 1, ..exact },
        Limits {
            bytes: 4 * all - 1,
            ..exact
        },
    ];
    for limits in short {
        assert_eq!(read(limits, 3).err(), Some(Error::TooLarge), "{limits:?}");
    }
}
