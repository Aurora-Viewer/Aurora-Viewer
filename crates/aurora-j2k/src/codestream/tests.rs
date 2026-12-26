//! What the reader says of files that agree with themselves, of files that are cut, and of those that say two things.

mod cost;
mod headers;
mod tile_parts;

use super::markers::SOT;
use super::settings::Coding;
use super::*;
use crate::file::tests::writer::{File, Header, write};
use crate::file::tests::{any_file, plain_file, segment_at};
use crate::picture::Error::TooLarge;
use crate::witness::blocks::Dice;

/// The first box of a JP2 file.
const SIGNATURE: &[u8] = b"\0\0\0\x0CjP  \r\n\x87\n";

/// What a reader may count on: sound, whole, exact.
fn verdict(file: &[u8]) -> [bool; 3] {
    match Codestream::read(file) {
        Ok(stream) => [stream.is_sound, stream.is_whole, stream.is_exact],
        Err(_) => [false; 3],
    }
}
const EXACT: [bool; 3] = [true; 3];
const CUT: [bool; 3] = [true, false, false];

#[test]
fn a_file_is_exact_and_sound_wherever_it_is_cut() {
    let mut dice = Dice::new(1);
    for n in 0..300 {
        let (header, _, file) = any_file(&mut dice, if n % 10 == 0 { 400 } else { 70 });
        assert_eq!(verdict(&file.bytes), EXACT, "{header:?}");
        let whole = Codestream::read(&file.bytes).expect("a file that is right");
        assert_eq!(whole.grid.picture, (0..header.width as u64, 0..header.height as u64));
        // the header of the first tile-part, whole or not, then packets, those of a later part, the end marker
        let cuts = (0..60).map(|_| file.start + dice.below(file.bytes.len() - file.start));
        for length in cuts.chain([file.start, file.bytes.len() - 2, file.bytes.len() - 1]) {
            assert_eq!(
                verdict(&file.bytes[..length]),
                CUT,
                "{length} bytes of {}, {header:?}",
                file.bytes.len()
            );
            let stream = Codestream::read(&file.bytes[..length]).expect("the same headers");
            let (tile, of_whole) = (&stream.tiles[&0], &whole.tiles[&0]);
            // every packet that is there, and no byte more; a part that is cut in its header has none
            for (part, right) in tile.parts.iter().zip(&of_whole.parts) {
                let right = right.body.start.min(length)..right.body.end.min(length);
                // (a part that does not say how long it is: half an end marker passes for a byte of its packets)
                assert!(part.body == right || (part.body.start, part.body.end) == (right.start, length));
            }
            let has_come = |part: &&TilePart| part.body.start < length;
            assert!(tile.parts.len() >= of_whole.parts.iter().filter(has_come).count());
        }
    }
}

/// Bytes after the end marker change nothing, but that the file is no longer what an encoder wrote.
#[test]
fn a_file_with_more_behind_it_is_sound_and_not_exact() {
    let (_, file) = plain_file(false);
    for more in [&[0][..], &[0xFF], &[0xFF, 0xD9], &[7; 100]] {
        assert_eq!(verdict(&[&file.bytes[..], more].concat()), [true, true, false], "{more:?}");
    }
}

/// A file whose tile is in three parts, and where these start.
fn in_three_parts() -> (Vec<u8>, Vec<usize>) {
    let (header, _) = plain_file(true);
    let mut dice = Dice::new(2);
    loop {
        let file = write(&header, &header.blocks(), &mut dice).bytes;
        let parts: Vec<usize> = (0..file.len()).filter(|&at| file[at..].starts_with(&[0xFF, 0x90, 0, 10])).collect();
        // (the last one with its length)
        if parts.len() == 3 && file[parts[2] + 9] > 0 {
            return (file, parts);
        }
    }
}

/// The last part says where it ends: what is there of the end marker is no byte of its packets.
#[test]
fn half_an_end_marker_is_not_taken_for_a_packet() {
    let (file, _) = in_three_parts();
    let bodies = |length: usize| {
        let stream = Codestream::read(&file[..length]).expect("the headers of the whole file");
        let parts = stream.tiles[&0].parts.iter();
        parts.map(|part| (part.body.start, part.body.end)).collect::<Vec<_>>()
    };
    let whole = bodies(file.len());
    assert_eq!(bodies(file.len() - 1), whole);
    assert_eq!(bodies(file.len() - 2), whole);
}

#[test]
fn what_the_headers_say_twice_must_agree() {
    let (whole, parts) = in_three_parts();
    assert_eq!(verdict(&whole), EXACT);
    let [first, second, third] = parts[..] else {
        unreachable!("three of them")
    };
    let at = |marker: u8| segment_at(&whole, marker);
    let (siz, cod, qcd) = (at(0x51), at(0x52), at(0x5C));
    // a byte, and what it holds instead
    let changes = [
        ("the length of SIZ", siz - 1, whole[siz - 1] ^ 1),
        ("the number of components", siz + 35, 2),
        ("a marker", cod - 3, 0x12),
        ("the first byte of a marker", cod - 4, 0xFE),
        ("a length, too short", qcd - 1, whole[qcd - 1] - 1),
        ("a length, too long", qcd - 1, whole[qcd - 1] + 1),
        ("the kind of the quantiser", qcd, whole[qcd] ^ 2),
        ("the first tile-part", first + 1, 0x91),
        ("its length field", first + 3, 11),
        ("the tile", second + 5, 1),
        ("the end of a part, too early", second + 9, whole[second + 9] - 1),
        ("the end of a part, too late", first + 9, whole[first + 9] + 1),
        ("the end of a part, past the file", first + 7, 1),
        ("the end of the last part, too early", third + 9, whole[third + 9] - 1),
        ("how many parts there are", second + 11, 4),
        ("the start of the packets", segment_at(&whole, 0x90) + 9, 0x13),
    ];
    for (what, place, value) in changes {
        let mut damaged = whole.clone();
        damaged[place] = value;
        assert!(
            !verdict(&damaged)[0],
            "{what}: byte {place} is {value:x}, it was {:x}",
            whole[place]
        );
    }
    // the parts agree, and they are not all there, or not in their order
    let out_of_order = [
        &whole[..second + 10],
        &[2],
        &whole[second + 11..third + 10],
        &[1],
        &whole[third + 11..],
    ]
    .concat();
    let without_the_last = [&whole[..third], &whole[whole.len() - 2..]].concat();
    for file in [out_of_order, without_the_last] {
        assert_eq!(verdict(&file), [true, true, false]);
    }
}

/// SIZ says three times how many components there are: with its length, with their number, and with the marker after them.
#[test]
fn a_wrong_number_of_components_is_outvoted() {
    let (_, file) = plain_file(false);
    let siz = segment_at(&file.bytes, 0x51);
    for (what, place) in [("the length of SIZ", siz - 1), ("the number of components", siz + 35)] {
        for bit in 0..8 {
            let mut damaged = file.bytes.clone();
            damaged[place] ^= 1 << bit;
            let stream = Codestream::read(&damaged).expect(what);
            assert_eq!((stream.grid.components.len(), stream.is_sound), (3, false), "{what}, bit {bit}");
        }
    }
    // even when a wrong number leads to a marker as well: five components have as many bytes as that comment
    let mut damaged = with_segments(&file.bytes, b"\xFF\x64\0\x0D\0\x01any words");
    damaged[siz + 35] = 3 + 5;
    let stream = Codestream::read(&damaged).expect("a wrong number");
    assert_eq!((stream.grid.components.len(), stream.is_sound), (3, false));
}

/// `file` with other segments before its COD.
fn with_segments(file: &[u8], segments: &[u8]) -> Vec<u8> {
    let cod = segment_at(file, 0x52) - 4;
    [&file[..cod], segments, &file[cod..]].concat()
}

/// What a file says of its first component, and where its packets are.
fn what_it_says(file: &[u8]) -> (Coding, Quantiser, u32, Range<usize>) {
    let stream = Codestream::read(file).expect("a main header");
    let tile = &stream.tiles[&0];
    let settings = stream.settings(tile);
    let read = (settings.coding(0), settings.quantiser(0), settings.packaging());
    let (Ok(coding), Ok(quantiser), Ok(packaging)) = read else {
        panic!("{read:?}")
    };
    (coding.clone(), quantiser.clone(), packaging.layers, tile.parts[0].body.clone())
}

/// A comment may hold anything, even what starts a tile-part or its packets.
const COMMENT: &[u8] = b"\xFF\x64\0\x19\0\0 \xFF\x90\0\x0A\0\0\0\0\0\x0E\0\0\xFF\x93 \xFF\xD9 \xFF\x93";

/// What looks like a marker, and has no segment that ends where another one starts, is none.
const VAGUE: &[u8] = b"\xFF\x64\0\x0F\0\0 \xFF\x90\0\x07 \xFF\x52\0\x05 ";

/// The first byte of a marker is always the same, and the segment of a wrong length ends where another one starts for certain.
#[test]
fn a_marker_or_a_length_that_is_damaged_is_put_right() {
    let (_, file) = plain_file(false);
    let file = with_segments(&file.bytes, &[COMMENT, VAGUE].concat());
    let expected = what_it_says(&file);
    let segments = [
        ("a comment", segment_at(&file, 0x64) - 4 + COMMENT.len()),
        ("COD", segment_at(&file, 0x52) - 4),
        ("QCD", segment_at(&file, 0x5C) - 4),
    ];
    for (name, at) in segments {
        // the first byte of the marker, and the two of the length
        for (byte, bit) in [0, 2, 3].into_iter().flat_map(|byte| (0..8).map(move |bit| (byte, bit))) {
            let mut damaged = file.clone();
            damaged[at + byte] ^= 1 << bit;
            assert!(what_it_says(&damaged) == expected, "{name}, bit {bit} of byte {byte}");
            assert!(!verdict(&damaged)[0], "{name}, bit {bit} of byte {byte}");
        }
    }
}

/// What stands between two tile-parts and in their headers, right or not, takes nothing from the packets that come after it.
#[test]
fn a_part_starts_where_it_says_whatever_comes_before() {
    let parts = |file: &[u8]| {
        let stream = Codestream::read(file).expect("a main header");
        let bodies = |tile: &Tile| tile.parts.iter().map(|part| file[part.body.clone()].to_vec()).collect::<Vec<_>>();
        let tiles: Vec<_> = stream.tiles.iter().map(|(&number, tile)| (number, bodies(tile))).collect();
        (stream.is_sound, tiles)
    };
    let main = four_tiles(&[]);
    let main = &main[..main.len() - 2];
    let part = |tile: u8, segments: &[u8]| {
        let length = 14 + segments.len() as u8 + 3;
        let start = [0xFF, 0x90, 0, 10, 0, tile, 0, 0, 0, length, 0, 0];
        [&start, segments, &[0xFF, 0x93, 0x21, 0x43, tile]].concat()
    };
    let end = [0xFF, 0xD9];
    let file = |between: &[u8], segments: &[u8]| [main, &part(0, &[]), between, &part(1, segments), &end].concat();
    let both = vec![(0, vec![vec![0x21, 0x43, 0]]), (1, vec![vec![0x21, 0x43, 1]])];
    assert_eq!(parts(&file(&[], &[])), (true, both.clone()));
    // an end marker between them says nothing; other bytes may be packets, of the part before them, whose length is then damaged
    assert_eq!(parts(&file(&end, &[])), (false, both.clone()));
    let more = [0xFF, 0x64, 0, 10, 0, 1, 1, 2, 3, 4, 5, 6];
    let longer = vec![(0, vec![[&[0x21, 0x43, 0][..], &more].concat()]), both[1].clone()];
    assert_eq!(parts(&file(&more, &[])), (false, longer));
    // comments, segments that nobody knows
    for segments in [COMMENT, &[0xFF, 0x6F, 0, 4, 1, 2], &[0xFF, 0x6F, 0, 10, 1, 2, 3, 4, 5, 6, 7, 8]] {
        assert_eq!(parts(&file(&[], segments)), (true, both.clone()), "{segments:x?} in a header");
    }
    // an unknown one with a wrong length, a comment with a wrong length, packed headers without their number, a COD that is cut
    let damaged = [
        &[0xFF, 0x6F, 0, 8, 1, 2][..],
        &[0xFF, 0x64, 0, 1, 1, 2],
        &[0xFF, 0x61, 0, 2],
        &[0xFF, 0x52, 0, 5, 0, 0, 0],
    ];
    for segments in damaged {
        assert_eq!(parts(&file(&[], segments)), (false, both.clone()), "{segments:x?} in a header");
    }
    // a header that is cut says nothing of a tile that has no packet
    let whole = file(&[], VAGUE);
    let second = main.len() + 17;
    for length in second + 12..second + 12 + VAGUE.len() {
        assert_eq!(parts(&whole[..length]), (true, both[..1].to_vec()), "{length} bytes");
    }
}

/// What a decoder has no room, no time or no meaning for is refused, and not read as something else.
#[test]
fn settings_that_the_standard_does_not_have_are_refused() {
    let (_, file) = plain_file(false);
    let (siz, cod) = (segment_at(&file.bytes, 0x51), segment_at(&file.bytes, 0x52));
    let with = |changes: &[(usize, u8)]| {
        let mut other = file.bytes.clone();
        changes.iter().for_each(|&(place, value)| other[place] = value);
        Codestream::read(&other).map(|stream| stream.is_sound)
    };
    // (log2 of the sides of a block, less two: 4096 samples at most)
    assert_eq!(with(&[(cod + 6, 8), (cod + 7, 0)]), Ok(true));
    let refused: [(&str, &[(usize, u8)]); 10] = [
        ("blocks of 1024 x 8", &[(cod + 6, 8), (cod + 7, 1)]),
        ("blocks of 2048 x 4", &[(cod + 6, 9), (cod + 7, 0)]),
        ("blocks of 4 x 2048", &[(cod + 6, 0), (cod + 7, 9)]),
        ("33 levels", &[(cod + 5, 33)]),
        ("another block coder", &[(cod + 8, 0x40)]),
        ("and another", &[(cod + 8, 0x80)]),
        ("another wavelet", &[(cod + 9, 2)]),
        ("no layer", &[(cod + 3, 0)]),
        ("another colour transform", &[(cod + 4, 2)]),
        ("another order", &[(cod + 1, 5)]),
    ];
    for (what, changes) in refused {
        assert!(matches!(with(changes), Err(Damaged(_))), "{what}");
    }
    // (300 x 300 samples, and tiles of one)
    let tiny_tiles = [
        (siz + 4, 1),
        (siz + 5, 44),
        (siz + 8, 1),
        (siz + 9, 44),
        (siz + 21, 1),
        (siz + 25, 1),
    ];
    assert!(matches!(with(&tiny_tiles), Err(Damaged(_))), "90000 tiles");
}

/// Below the highest resolutions, a precinct is as small as the standard lets it be; and higher up, where it is halved in each band, it has
/// two samples a side.
#[test]
fn a_precinct_of_one_sample_is_for_the_lowest_resolution_alone() {
    let (_, file) = plain_file(false);
    let (cod, after) = (segment_at(&file.bytes, 0x52), segment_at(&file.bytes, 0x5C) - 4);
    let read = |sizes: [u8; 3]| {
        let mut style = file.bytes[cod - 4..after].to_vec();
        style.extend(sizes);
        // (its length, and that it has the sizes of its precincts)
        (style[3], style[4]) = (style[3] + 3, 1);
        let file = [&file.bytes[..cod - 4], &style, &file.bytes[after..]].concat();
        let stream = Codestream::read(&file)?;
        let coding = stream.settings(&stream.tiles[&0]).coding(0)?;
        Ok([0, 1, 2, 3].map(|resolution| coding.precinct_size(resolution)))
    };
    assert_eq!(read([0x00, 0x11, 0x7F]), Ok([(0, 0), (1, 1), (15, 7), (15, 15)]));
    for sizes in [[0x00, 0x01, 0x11], [0x00, 0x10, 0x11], [0x00, 0x11, 0x20]] {
        assert!(matches!(read(sizes), Err(Damaged(_))), "{sizes:x?}");
    }
}

/// The components of a stretch end before the one that it gives. That is a byte where there are 256 of them: 0 then says all.
#[test]
fn a_stretch_that_ends_before_component_0_has_all_of_them() {
    let (_, file) = plain_file(false);
    // from resolution 0, component 1; 1 layer; to resolution 9, that component; by position
    let components = |last: u8| {
        let bytes = with_segments(&file.bytes, &[0xFF, 0x5F, 0, 9, 0, 1, 0, 1, 9, last, 3]);
        let stream = Codestream::read(&bytes).expect("a sound file");
        let stretch = stream.settings(&stream.tiles[&0]).stretches()[0].clone();
        assert_eq!(
            (stretch.resolutions, stretch.layers, stretch.progression),
            (0..9, 1, Progression::Pcrl)
        );
        stretch.components
    };
    assert_eq!([components(2), components(0)], [1..2, 1..u32::MAX]);
}

/// The settings of a tile come before those of the file, those of a component before those of all of them, and what a later part says
/// before what an earlier one did.
#[test]
fn the_closest_settings_count() {
    // a quantiser that has no step, but for its number of guard bits: that of a component, or of all of them
    let quantiser = |component: Option<u8>, guard_bits: u8| {
        let marker = if component.is_some() { 0x5D } else { 0x5C };
        let body: Vec<u8> = component.into_iter().chain([guard_bits << 5, 0x40]).collect();
        [&[0xFF, marker, 0, body.len() as u8 + 2], &body[..]].concat()
    };
    let part = |number: u8, segments: &[Vec<u8>]| {
        let segments = segments.concat();
        let start = [0xFF, 0x90, 0, 10, 0, 0, 0, 0, 0, 14 + segments.len() as u8, number, 0];
        [&start, &segments[..], &[0xFF, 0x93]].concat()
    };
    let guard_bits = |main: &[Vec<u8>], parts: [&[Vec<u8>]; 2]| {
        let (_, file) = plain_file(false);
        let quantiser = segment_at(&file.bytes, 0x5C) - 4;
        let parts = [part(0, parts[0]), part(1, parts[1]), vec![0xFF, 0xD9]].concat();
        let file = [&file.bytes[..quantiser], &main.concat(), &parts].concat();
        let stream = Codestream::read(&file).expect("a sound file");
        assert!(stream.is_exact);
        let settings = stream.settings(&stream.tiles[&0]);
        [0, 1].map(|component| settings.quantiser(component).expect("a quantiser").guard_bits)
    };
    let (all, one) = (|bits: u8| quantiser(None, bits), |bits: u8| quantiser(Some(1), bits));
    assert_eq!(guard_bits(&[all(1)], [&[], &[]]), [1, 1]);
    assert_eq!(guard_bits(&[one(2), all(1)], [&[], &[]]), [1, 2]);
    assert_eq!(guard_bits(&[one(2), all(1)], [&[all(3)], &[]]), [3, 3]);
    assert_eq!(guard_bits(&[one(2), all(1)], [&[all(3)], &[all(4)]]), [4, 4]);
    assert_eq!(guard_bits(&[one(2), all(1)], [&[one(5)], &[]]), [1, 5]);
    assert_eq!(guard_bits(&[one(2), all(1)], [&[one(5)], &[one(6)]]), [1, 6]);
    assert_eq!(guard_bits(&[one(2), all(1)], [&[one(5)], &[all(4)]]), [4, 5]);
}

/// What is not understood is damage, unless the file says that it follows another part of the standard: then it is not damaged.
#[test]
fn a_file_of_another_part_is_told_from_a_damaged_one() {
    let (_, file) = plain_file(false);
    let (siz, cod) = (segment_at(&file.bytes, 0x51), segment_at(&file.bytes, 0x52));
    let error = |bytes: &[u8]| Codestream::read(bytes).err();
    // a wavelet that Part 1 does not have
    let mut odd = file.bytes.clone();
    odd[cod + 9] = 7;
    assert!(matches!(error(&odd), Some(Damaged(_))));
    odd[siz] = 0x80;
    assert!(matches!(error(&odd), Some(NotPart1(_))));
    // the marker of its capabilities, before one that only other parts have
    let extended = [0xFF, 0x74, 0, 3, 0];
    assert_eq!(error(&with_segments(&file.bytes, &extended)), None);
    let capabilities = [0xFF, 0x50, 0, 6, 0, 0, 0, 0];
    let both = [&capabilities[..], &extended].concat();
    assert!(matches!(error(&with_segments(&file.bytes, &both)), Some(NotPart1(_))));
}

/// A picture of four tiles without a packet: the tile that each part says it is of, and its own number there.
fn four_tiles(parts: &[(u16, u8)]) -> Vec<u8> {
    let (_, file) = plain_file(false);
    let first = segment_at(&file.bytes, 0x90) - 4;
    let mut bytes = file.bytes[..first].to_vec();
    let tile_size = segment_at(&bytes, 0x51) + 18;
    bytes[tile_size..tile_size + 8].copy_from_slice(&[0, 0, 0, 50, 0, 0, 0, 45]);
    for &(tile, number) in parts {
        let [high, low] = tile.to_be_bytes();
        bytes.extend([0xFF, 0x90, 0, 10, high, low, 0, 0, 0, 14, number, 0, 0xFF, 0x93]);
    }
    bytes.extend([0xFF, 0xD9]);
    bytes
}

#[test]
fn a_file_without_one_of_its_tiles_is_sound_and_not_exact() {
    assert_eq!(verdict(&four_tiles(&[(0, 0), (2, 0), (1, 0), (3, 0)])), EXACT);
    assert_eq!(verdict(&four_tiles(&[(0, 0), (1, 0), (3, 0)])), [true, true, false]);
}

/// The first part of a tile that does not exist starts the first one that has none, and a later part goes on with the tile before it.
#[test]
fn a_part_with_an_impossible_tile_finds_its_place() {
    let places = |parts: &[(u16, u8)]| {
        let stream = Codestream::read(&four_tiles(parts)).expect("a main header");
        assert!(!stream.is_sound);
        let count = |(&number, tile): (&u64, &Tile)| (number, tile.parts.len());
        stream.tiles.iter().map(count).collect::<Vec<_>>()
    };
    let one_each = [(0, 1), (1, 1), (2, 1), (3, 1)];
    assert_eq!(places(&[(0, 0), (1, 0), (700, 0), (3, 0)]), one_each);
    assert_eq!(places(&[(4, 0), (900, 0), (2, 0), (5, 0)]), one_each);
    assert_eq!(
        places(&[(0, 0), (1, 0), (700, 1), (2, 0), (3, 0)]),
        [(0, 1), (1, 2), (2, 1), (3, 1)]
    );
    // none is without a part
    assert_eq!(places(&[(0, 0), (1, 0), (2, 0), (3, 0), (4, 0)]), [(0, 1), (1, 1), (2, 1), (3, 2)]);
}

/// `file` with other components, of three bytes each: the samples of one, and its steps.
fn with_components(file: &[u8], components: &[[u8; 3]]) -> Vec<u8> {
    let (siz, count) = (segment_at(file, 0x51), components.len() as u16);
    [
        &file[..siz - 2],
        &(38 + 3 * count).to_be_bytes(),
        &file[siz..siz + 34],
        &count.to_be_bytes(),
        components.as_flattened(),
        &file[siz + 45..],
    ]
    .concat()
}

/// The tile-parts mean the same with another main header, unless there are other tiles, or as many components as make their numbers longer.
#[test]
fn the_tile_parts_stay_where_another_main_header_leaves_them() {
    let file = four_tiles(&[(0, 0), (1, 0), (2, 0), (3, 0)]);
    let siz = segment_at(&file, 0x51);
    let with = |place: usize, value: u8| {
        let mut other = file.clone();
        other[place] = value;
        other
    };
    let with_components = |count: usize| with_components(&file, &vec![[7, 1, 1]; count]);
    let mut stream = Codestream::read(&file).expect("a sound file");
    let mut change = |other: &[u8]| {
        let is_changed = stream.change_main_header(other, usize::MAX);
        (
            is_changed,
            stream.grid.components.len(),
            stream.grid.components[0].depth,
            stream.tiles.len(),
        )
    };
    assert_eq!(change(&with(siz + 36, 11)), (Ok(true), 3, 12, 4));
    // tiles as wide as the picture: two of them
    assert_eq!(change(&with(siz + 21, 100)), (Ok(false), 3, 12, 4));
    assert_eq!(change(&with_components(256)), (Ok(true), 256, 8, 4));
    assert_eq!(change(&with_components(257)), (Ok(false), 256, 8, 4));

    // a quantiser that passed for packed packet headers: each tile-part has some of its bytes
    let marker = segment_at(&file, 0x5C) - 3;
    let mut stream = Codestream::read(&with(marker, 0x60)).expect("a main header without a quantiser");
    assert_eq!(stream.change_main_header(&file, usize::MAX), Ok(false));
}

/// With another main header a file says of itself what it would say if it were read again; but what was wrong before is not forgotten.
#[test]
fn a_file_is_as_sound_as_its_other_main_header() {
    let plain = four_tiles(&[(0, 0), (1, 0), (2, 0), (3, 0)]);
    let (siz, qcd) = (segment_at(&plain, 0x51), segment_at(&plain, 0x5C));
    let with = |place: usize, value: u8| {
        let mut other = plain.clone();
        other[place] = value;
        other
    };
    let boxed = |more: u32| {
        let length = plain.len() as u32 + 8 + more;
        [SIGNATURE, &length.to_be_bytes()[..], b"jp2c", &plain].concat()
    };
    let changes = [
        ("another depth", plain.clone(), with(siz + 36, 11), true),
        ("more components", plain.clone(), with_components(&plain, &[[7, 1, 1]; 200]), true),
        ("a quantiser of the wrong kind", plain.clone(), with(qcd, plain[qcd] ^ 2), false),
        ("a box of the wrong length", boxed(0), boxed(1), false),
    ];
    for (what, file, other, is_sound) in changes {
        let mut stream = Codestream::read(&file).expect("a sound file");
        assert!(stream.is_exact);
        for file in [&other, &file] {
            assert_eq!(stream.change_main_header(file, usize::MAX), Ok(true), "{what}");
            let says = [stream.is_sound, stream.is_whole, stream.is_exact];
            assert_eq!(says, [is_sound, true, is_sound], "{what}");
            assert_eq!(stream.held, Codestream::read(file).expect(what).held, "{what}");
        }
    }
}

/// Thousands of components, each with other steps than the one before: they count among what is held, before they are there.
#[test]
fn the_components_take_no_more_than_is_said() {
    let components: Vec<[u8; 3]> = (0..16_384).map(|number| [7, 1 + number as u8 % 2, 1]).collect();
    let file = with_components(&four_tiles(&[(0, 0)]), &components);
    let stream = Codestream::read(&file).expect("a sound file");
    let Grid { components, runs, .. } = &stream.grid;
    assert_eq!((components.len(), runs.len()), (16_384, 16_384));
    let taken = components.capacity() * size_of_val(&components[0]) + runs.capacity() * size_of_val(&runs[0]);
    assert!(taken <= stream.held, "{taken} bytes taken, {} said", stream.held);
    let less = Codestream::read_within(&file, taken - 1).map(|stream| stream.held);
    assert_eq!(less, Err(TooLarge));
}

/// A segment says with its length as well what it holds: one that has a byte more, or that no quantiser may have, is not sound.
#[test]
fn a_segment_is_as_long_as_what_it_says() {
    let (_, file) = plain_file(false);
    let segments: [(&str, u8, &[u8]); 7] = [
        ("COD", 0x52, &[0, 0, 0, 1, 0, 1, 4, 4, 0, 1]),
        ("COD with precincts", 0x52, &[1, 0, 0, 1, 0, 1, 4, 4, 0, 1, 0x88, 0x88]),
        ("COC", 0x53, &[1, 0, 1, 4, 4, 0, 1]),
        ("QCC, lossless", 0x5D, &[1, 0x40, 0x48, 0x48, 0x48, 0x48]),
        ("QCC, one step", 0x5D, &[1, 0x41, 0x48, 1]),
        ("RGN", 0x5E, &[1, 0, 7]),
        ("QCC, a step a band", 0x5D, &[1, 0x42, 0x48, 1, 0x48, 2, 0x48, 3, 0x48, 4]),
    ];
    for (name, marker, body) in segments {
        let with = |more: &[u8]| {
            let length = (2 + body.len() + more.len()) as u16;
            let segment = [&[0xFF, marker], &length.to_be_bytes()[..], body, more].concat();
            verdict(&with_segments(&file.bytes, &segment))
        };
        assert_eq!(with(&[]), EXACT, "{name}");
        assert_eq!(with(&[0]), [false, true, false], "{name}, and one byte more");
    }
}

/// A box that says that the file goes on after its end, and one that is right.
#[test]
fn a_file_in_a_box_is_as_exact_as_its_box() {
    let (_, file) = plain_file(false);
    for (more, expected) in [(0, EXACT), (1, [false, true, false])] {
        let length = (file.bytes.len() + 8 + more) as u32;
        let boxed = [SIGNATURE, &length.to_be_bytes()[..], b"jp2c", &file.bytes].concat();
        assert_eq!(verdict(&boxed), expected);
        let part = &Codestream::read(&boxed).expect("a file in a box").tiles[&0].parts[0];
        assert_eq!(part.body, file.start + 20..file.bytes.len() + 20 - 2);
    }
    // with its length in eight bytes, where it may be more than four can say
    for (more, expected) in [(0, EXACT), (1 << 32, [false, true, false])] {
        let length = (file.bytes.len() + 16) as u64 + more;
        let boxed = [SIGNATURE, &[0, 0, 0, 1], b"jp2c", &length.to_be_bytes(), &file.bytes].concat();
        assert_eq!(verdict(&boxed), expected);
    }
}

/// The time that a file takes is that of its bytes: no part of it is walked through twice, or a megabyte made on purpose takes seconds.
#[test]
fn many_parts_that_lead_to_the_same_segments_are_read_once() {
    let (_, file) = plain_file(false);
    let first = segment_at(&file.bytes, 0x90) - 4;
    // parts of sixteen bytes: each has the start of a comment that leads to the same long row of comments
    let (count, row) = (4000, 5000);
    let mut many = file.bytes[..first].to_vec();
    for n in 0..count {
        let to_row = (16 * (count - 1 - n) + 2) as u16;
        many.extend(
            [
                &SOT.to_be_bytes()[..],
                &[0, 10, 0, 0, 0, 0, 0, 16, 0, 0, 0xFF, 0x64],
                &to_row.to_be_bytes(),
            ]
            .concat(),
        );
    }
    many.extend([0xFF, 0x64, 0, 2].repeat(row));
    many.extend([0xFF, 0x93]);
    let stream = Codestream::read(&many).expect("a tile without a packet");
    assert_eq!((stream.is_sound, stream.tiles[&0].parts.len()), (false, 1));
}

/// Whatever the bytes: no panic, and packets that lie in the file, one part after the other.
#[test]
fn damaged_headers_never_lead_out_of_the_file() {
    let (mut dice, mut taken) = (Dice::new(3), 0);
    for _ in 0..20_000 {
        let (_, _, file) = any_file(&mut dice, 70);
        let mut bytes = file.bytes;
        for _ in 0..1 + dice.below(4) {
            let at = dice.below(bytes.len().min(file.start + 20));
            match dice.below(4) {
                0 => bytes[at] = 0xFF,
                1 => bytes[at] = dice.bits() as u8,
                2 => bytes[at] ^= 1 << dice.below(8),
                _ => drop(bytes.remove(at)),
            }
        }
        let Ok(stream) = Codestream::read(&bytes) else { continue };
        taken += 1;
        for tile in stream.tiles.values() {
            assert!(
                tile.parts
                    .iter()
                    .all(|part| part.body.start <= part.body.end && part.body.end <= bytes.len())
            );
            assert!(tile.parts.is_sorted_by(|part, next| part.body.end <= next.body.start));
        }
    }
    assert!(taken > 5_000, "{taken}");
}

/// Nothing but the headers is looked at: what comes after the first tile-part's may be anything.
#[test]
fn a_header_alone_says_the_settings() {
    let header = Header {
        layers: 7,
        ..plain_file(false).0
    };
    let file = write(&header, &header.blocks(), &mut Dice::new(5));
    for bytes in [&file.bytes[..file.start], &file.bytes] {
        let stream = Codestream::read(bytes).expect("headers");
        let settings = stream.settings(&stream.tiles[&0]);
        let packaging = settings.packaging().expect("a coding style");
        assert_eq!((packaging.layers, packaging.progression), (7, Progression::Lrcp));
        assert_eq!(settings.coding(2).expect("a coding style").levels as usize, header.levels);
        let step = settings.quantiser(0).expect("a quantiser").step(0, 0).expect("a step");
        assert_eq!((step.exponent as usize, step.mantissa as usize), header.steps[0]);
    }
}
