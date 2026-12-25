//! What each segment may say, which one counts where two say it, and what is made of a damaged one.

use super::*;
use crate::codestream::boxes::codestream;
use crate::codestream::fields::Fields;
use crate::codestream::markers::segment;
use crate::general::tests::counting::cost;
use std::iter::once;

/// A JP2 file: the signature, two boxes of which the first has its length in eight bytes, then the codestream, to the end of the file.
fn in_boxes(file: &[u8]) -> Vec<u8> {
    let first = [&[0, 0, 0, 1][..], b"free", &20u64.to_be_bytes(), b"\xFF\x4F\xFF\x52"].concat();
    [SIGNATURE, &first, b"\0\0\0\x0Ejp2h123456", b"\0\0\0\0jp2c", file].concat()
}

/// Where the codestream starts, and whether nothing before it is damaged.
fn start(file: &[u8]) -> Option<(usize, bool)> {
    codestream(file).ok().map(|(place, is_right)| (place.start, is_right))
}

#[test]
fn a_codestream_is_found_behind_a_damaged_box() {
    let (_, file) = plain_file(false);
    let boxed = in_boxes(&file.bytes);
    let before = boxed.len() - file.bytes.len();
    assert_eq!((start(&file.bytes), start(&boxed)), (Some((0, true)), Some((before, true))));
    for (at, bit) in (0..before).flat_map(|at| (0..8).map(move |bit| (at, bit))) {
        let mut damaged = boxed.clone();
        damaged[at] ^= 1 << bit;
        let (found, is_right) = start(&damaged).expect("there is still one");
        assert_eq!(found, before, "bit {bit} of byte {at}");
        // (the kind of a box that is passed over, and what it holds, are not looked at; and the last one may end before the file does)
        let is_free = (16..20).contains(&at) || (28..32).contains(&at) || (36..46).contains(&at);
        assert!(is_right == is_free || (46..50).contains(&at), "bit {bit} of byte {at}");
    }
    // a box that ends past the end of any file, one that ends in its own header, one that takes all the rest: none has a codestream
    for length in [u64::MAX, u64::MAX - 20, 1 << 40, 15, 2, 0] {
        let mut damaged = boxed.clone();
        damaged[20..28].copy_from_slice(&length.to_be_bytes());
        assert_eq!(start(&damaged), Some((before, false)), "{length}");
    }
    assert_eq!([&boxed[..before], &boxed[..30], &[], &[0; 100]].map(start), [None; 4]);
}

/// The two markers that start it are always the same: they are known by three of their bytes, in a box or not.
#[test]
fn a_codestream_may_start_with_a_damaged_byte() {
    let (_, file) = plain_file(false);
    let (_, _, _, body) = what_it_says(&file.bytes);
    for (at, bit) in (0..4).flat_map(|at| (0..8).map(move |bit| (at, bit))) {
        let mut damaged = file.bytes.clone();
        damaged[at] ^= 1 << bit;
        assert_eq!(
            (what_it_says(&damaged).3, verdict(&damaged)),
            (body.clone(), [false, true, false]),
            "bit {bit} of byte {at}"
        );
        let boxed = in_boxes(&damaged);
        assert_eq!(start(&boxed), Some((boxed.len() - damaged.len(), false)), "bit {bit} of byte {at}");
        // (nor does it need the end of its box, in a file that is cut)
        let length = (8 + damaged.len() + 1) as u32;
        let cut = [SIGNATURE, &length.to_be_bytes()[..], b"jp2c", &damaged].concat();
        assert_eq!(start(&cut), Some((20, false)), "bit {bit} of byte {at}");
        // but not by two
        damaged[(at + 1) % 4] ^= 1;
        assert!(matches!(Codestream::read(&damaged), Err(Damaged(_))));
    }
}

/// Where a length is wrong, the segment ends at the next bytes that can be nothing but a marker.
#[test]
fn a_wrong_length_leads_to_the_next_certain_marker() {
    // a comment, that holds two bytes that no marker has, then an unknown marker with a right length; a QCD; the start of a tile-part
    let bytes = b"\xFF\x64\0\x0F\x07\x07\xFF\x05\x07\x07\xFF\x45\0\x05\x01\x02\x03\xFF\x5C\0\x03\x40\xFF\x90\0\x0A";
    for length in 0..30 {
        let mut bytes = bytes.to_vec();
        bytes[3] = length;
        let found = segment(&bytes, 0).expect("there is a marker after it");
        // (one that leads to a marker is believed, whichever it is)
        let expected = match length {
            8 | 15 | 20 => (usize::from(length) + 2, true),
            _ => (17, false),
        };
        assert_eq!((found.next, found.has_right_length), expected, "{length}");
    }
}

/// A damaged byte does not hide the start of the first tile-part.
#[test]
fn the_first_tile_part_ends_the_main_header() {
    let (_, file) = plain_file(false);
    let expected = what_it_says(&file.bytes);
    let first = segment_at(&file.bytes, 0x90) - 4;
    for bit in 0..32 {
        let mut damaged = file.bytes.clone();
        damaged[first + bit / 8] ^= 1 << (bit % 8);
        assert!(what_it_says(&damaged) == expected, "bit {bit}");
        assert_eq!(verdict(&damaged), [false, true, false], "bit {bit}");
    }
}

/// A segment that nobody knows, as long as the start of a tile-part.
const UNKNOWN: &[u8] = &[0xFF, 0x6F, 0, 10, 1, 2, 3, 4, 5, 6, 7, 8];

/// Each of them may be the damaged start of a tile-part, until its packets are not found: a look at all of the header, once.
#[test]
fn a_long_main_header_is_gone_through_once() {
    let (_, file) = plain_file(false);
    let longer = with_segments(&file.bytes, &UNKNOWN.repeat(4000));
    let (made, cost) = cost(|| verdict(&longer));
    assert_eq!(made, EXACT);
    assert!(cost.cycles < 100_000_000, "{cost:?}");
}

/// Nothing but a tile-part ends a main header: other markers that end one are damaged there.
#[test]
fn a_main_header_goes_on_after_the_marker_of_an_end() {
    let (_, file) = plain_file(false);
    let file = with_segments(&file.bytes, b"\xFF\x64\0\x08\0\x01made");
    let (coding, quantiser, layers, body) = what_it_says(&file);
    let comment = segment_at(&file, 0x64) - 4;
    for marker in [0x93, 0xD9] {
        // that of the comment, or one more of two bytes
        let mut damaged = file.clone();
        damaged[comment + 1] = marker;
        let longer = with_segments(&file, &[0xFF, marker]);
        for (file, more) in [(damaged, 0), (longer, 2)] {
            let expected = (coding.clone(), quantiser.clone(), layers, body.start + more..body.end + more);
            assert!(what_it_says(&file) == expected, "{marker:x}, {more} bytes more");
            assert_eq!(verdict(&file), [false, true, false], "{marker:x}, {more} bytes more");
        }
    }
}

#[test]
fn a_file_that_does_not_say_how_it_is_coded_is_none() {
    let (_, file) = plain_file(false);
    let (coding, quantiser) = (segment_at(&file.bytes, 0x52) - 4, segment_at(&file.bytes, 0x5C) - 4);
    let without = [&file.bytes[..coding], &file.bytes[quantiser..]].concat();
    assert!(matches!(Codestream::read(&without), Err(Damaged(_))));
}

/// `file`, of one tile in one part, with other segments in the header of that part, and where its SOD is.
fn with_part_segments(file: &File, segments: &[u8]) -> (Vec<u8>, usize) {
    let (start, sod) = (segment_at(&file.bytes, 0x90) - 4, file.start - 2);
    let mut longer = [&file.bytes[..sod], segments, &file.bytes[sod..]].concat();
    let length = (longer.len() - 2 - start) as u32;
    longer[start + 6..start + 10].copy_from_slice(&length.to_be_bytes());
    (longer, sod + segments.len())
}

/// When no SOD comes any more, the bytes that make no sense were one: the packets start there.
#[test]
fn the_packets_start_after_a_damaged_sod() {
    let (_, file) = plain_file(false);
    // SODs in a comment, that have gone by when the damaged one comes; and before it, what asks whether there are some
    let comment = b"\xFF\x64\0\x0A\0\0 \xFF\x93 \xFF\x93";
    let nonsense = [0xFF, 0x6F, 0, 8, 1, 2];
    for segments in [&[][..], comment, &[&nonsense, &comment[..]].concat()] {
        let (whole, sod) = with_part_segments(&file, segments);
        let bodies = |bytes: &[u8]| Codestream::read(bytes).expect("a main header").tiles[&0].parts[0].body.clone();
        assert_eq!(bodies(&whole), sod + 2..whole.len() - 2);
        // (below FF30 it does not look like a marker, and nothing says that the comment before it is as long as it says)
        for bit in if segments.is_empty() { 0..16 } else { 8..15 } {
            let mut damaged = whole.clone();
            damaged[sod + bit / 8] ^= 1 << (bit % 8);
            assert_eq!(bodies(&damaged), bodies(&whole), "bit {bit} after {segments:x?}");
            assert_eq!(verdict(&damaged), [false, true, false], "bit {bit} after {segments:x?}");
        }
    }
}

/// Each segment that makes no sense asks whether a SOD still comes.
#[test]
fn the_packets_of_a_part_are_searched_once() {
    let (_, file) = plain_file(false);
    let (longer, _) = with_part_segments(&file, &[0xFF, 0x6F, 0, 9, 1, 2, 0xFF, 0x64, 0, 2].repeat(500));
    let stream = Codestream::read(&longer).expect("a main header");
    assert!(
        stream.searched_bytes < 4 * longer.len(),
        "{} of {}",
        stream.searched_bytes,
        longer.len()
    );
}

#[test]
fn the_number_of_a_component_has_two_bytes_from_257_components_on() {
    let number = |count: usize| Fields(&[1, 2, 3]).component(count);
    assert_eq!([3, 256, 257, 16384].map(number), [Ok(1), Ok(1), Ok(258), Ok(258)]);
}

/// A picture has columns, rows and components, 16384 of these at most; and its first tile holds its first sample.
#[test]
fn a_picture_without_a_sample_is_none() {
    // where the picture ends and where it starts, the size of a tile and where the first one starts
    let tiles = |numbers: [u32; 8], count: usize| {
        let components = [7, 1, 1].repeat(count);
        let numbers = numbers.map(u32::to_be_bytes).concat();
        let segment = [&[0, 0], &numbers[..], &(count as u16).to_be_bytes(), &components].concat();
        Grid::read(&segment, count).map(|grid| grid.tile_count())
    };
    let sound = [100, 90, 10, 20, 50, 30, 5, 10];
    assert_eq!((tiles(sound, 1), tiles(sound, 16384)), (Ok(6), Ok(6)));
    assert!(tiles(sound, 0).is_err() && tiles(sound, 16385).is_err());
    for (index, value) in [
        (0, 10),
        (1, 20),
        (2, 100),
        (3, 90),
        (4, 0),
        (4, 5),
        (5, 0),
        (5, 10),
        (6, 11),
        (7, 21),
    ] {
        let mut numbers = sound;
        numbers[index] = value;
        assert!(matches!(tiles(numbers, 1), Err(Damaged(_))), "number {index} is {value}");
    }
}

/// A quantiser has a step for the lowest band and for three more a level, of one byte or of two, or a single one of two: its length says
/// which kind it is as well as the segment does.
#[test]
fn a_quantiser_is_of_the_kind_that_its_length_allows() {
    // whether it is lossless, how many resolutions have their steps, and whether nothing had to be put right
    let read = |kind: u8, length: usize| {
        let body: Vec<u8> = once(0x40 | kind).chain(vec![0x48; length]).collect();
        let (quantiser, was_right) = Quantiser::read(&mut Fields(&body)).ok()?;
        let has_steps = |&resolution: &u32| quantiser.step(resolution, if resolution == 0 { 0 } else { 3 }).is_ok();
        Some((quantiser.is_lossless(), (0..33).take_while(has_steps).count(), was_right))
    };
    for (kind, length, expected) in [
        (0, 7, (true, 3, true)),
        (0, 8, (false, 2, false)),
        (0, 2, (false, 33, false)),
        (1, 2, (false, 33, true)),
        (1, 8, (false, 2, false)),
        (2, 14, (false, 3, true)),
        (2, 7, (true, 3, false)),
        (9, 7, (true, 3, false)),
        // no kind has that many bytes: the segment is cut, or has some more
        (0, 3, (true, 1, true)),
        (2, 3, (false, 1, true)),
    ] {
        assert_eq!(read(kind, length), Some(expected), "kind {kind}, {length} bytes");
    }
    assert_eq!([(9, 3), (0, 0), (1, 0), (2, 0)].map(|(kind, length)| read(kind, length)), [None; 4]);
}

/// A quantiser of one component that says that its samples are as they are, with steps of two bytes.
#[test]
fn a_quantiser_that_was_put_right_is_not_sound() {
    let (_, file) = plain_file(false);
    let with = |kind: u8| {
        with_segments(
            &file.bytes,
            &[0xFF, 0x5D, 0, 12, 1, 0x40 | kind, 0x48, 1, 0x48, 2, 0x48, 3, 0x48, 4],
        )
    };
    for (kind, expected) in [(2, EXACT), (0, [false, true, false])] {
        assert_eq!(verdict(&with(kind)), expected);
        let stream = Codestream::read(&with(kind)).expect("a main header");
        let quantiser = stream.settings(&stream.tiles[&0]).quantiser(1).expect("one of its own");
        assert_eq!(
            (quantiser.step(1, 3).map(|step| step.mantissa), quantiser.is_lossless()),
            (Ok(4), false)
        );
    }
}

#[test]
fn a_region_of_interest_is_of_one_kind() {
    let (_, file) = plain_file(false);
    let region = |kind: u8| with_segments(&file.bytes, &[0xFF, 0x5E, 0, 5, 1, kind, 7]);
    let stream = Codestream::read(&region(0)).expect("a sound file");
    let settings = stream.settings(&stream.tiles[&0]);
    assert_eq!([0, 1, 2].map(|component| settings.region_shift(component)), [0, 7, 0]);
    assert!(matches!(Codestream::read(&region(1)), Err(Damaged(_))));
}

/// Whatever the segment: what a tile says comes before what the file says, and what a later part of it says before what an earlier one did.
#[test]
fn the_last_part_that_says_something_is_believed() {
    let coding = |layers: u8, levels: u8| vec![0xFF, 0x52, 0, 12, 0, 0, 0, layers, 0, levels, 4, 4, 0, 1];
    let own_coding = |levels: u8| vec![0xFF, 0x53, 0, 9, 1, 0, levels, 4, 4, 0, 1];
    let region = |component: u8, planes: u8| vec![0xFF, 0x5E, 0, 5, component, 0, planes];
    let (_, file) = plain_file(false);
    let mut main = with_segments(&file.bytes, &region(1, 3));
    main.truncate(segment_at(&main, 0x90) - 4);
    // the layers, the levels of the first two components, the planes of the regions of all three
    let settings = |parts: [&[Vec<u8>]; 2]| {
        let mut file = main.clone();
        for (number, segments) in (0..).zip(parts) {
            let segments = segments.concat();
            file.extend([0xFF, 0x90, 0, 10, 0, 0, 0, 0, 0, 14 + segments.len() as u8, number, 0]);
            file.extend([&segments[..], &[0xFF, 0x93]].concat());
        }
        file.extend([0xFF, 0xD9]);
        assert_eq!(verdict(&file), EXACT);
        let stream = Codestream::read(&file).expect("a sound file");
        let settings = stream.settings(&stream.tiles[&0]);
        let layers = settings.packaging().expect("a coding style").layers;
        let levels = [0, 1].map(|component| settings.coding(component).expect("a coding style").levels);
        (layers, levels, [0, 1, 2].map(|component| settings.region_shift(component)))
    };
    let first = [coding(5, 1), own_coding(3), region(1, 7)];
    assert_eq!(settings([&[], &[]]), (1, [2, 2], [0, 3, 0]));
    assert_eq!(settings([&first, &[]]), (5, [1, 3], [0, 7, 0]));
    assert_eq!(settings([&first, &[coding(6, 4)]]), (6, [4, 3], [0, 7, 0]));
    assert_eq!(settings([&first, &[own_coding(5), region(2, 9)]]), (5, [1, 5], [0, 7, 9]));
    assert_eq!(settings([&first, &[region(1, 8)]]), (5, [1, 3], [0, 8, 0]));
}

/// The packets tell that an exponent is wrong, seldom which one, and never by how much it is too large: the search starts with what puts
/// the quantiser in line.
#[test]
fn the_exponent_that_is_out_of_line_is_searched_first() {
    // the same for all, those of a lossless file of 8 bits, those of one with losses
    let lossless: Vec<usize> = once(8).chain([9, 9, 10].repeat(5)).collect();
    let lossy = vec![14, 14, 14, 14, 13, 13, 13, 12, 12, 12, 10, 10, 10, 10, 10, 10];
    for (exponents, is_lossless) in [(vec![9; 16], true), (lossless, true), (lossy, false)] {
        let header = Header {
            levels: 5,
            lossless: is_lossless,
            steps: exponents.iter().map(|&exponent| (exponent, 0)).collect(),
            ..plain_file(is_lossless).0
        };
        let file = write(&header, &header.blocks(), &mut Dice::new(6)).bytes;
        let (first, mut ranks) = (segment_at(&file, 0x5C) + 1, vec![]);
        for (band, &own) in exponents.iter().enumerate() {
            let place = first + band * if is_lossless { 1 } else { 2 };
            for exponent in (0..32).filter(|&exponent| usize::from(exponent) != own) {
                let mut damaged = file.clone();
                damaged[place] = exponent << 3 | file[place] & 7;
                let in_line = Suspects::find(&damaged, 1 << 20).expect("a main header").in_line;
                let rank = in_line.iter().position(|&guess| guess == (place, file[place]));
                ranks.push(rank.unwrap_or(usize::MAX));
            }
        }
        // (those of a file with losses are not quite in line by themselves)
        ranks.sort_unstable();
        let count = ranks.len();
        assert_eq!(
            ranks[if is_lossless { count - 1 } else { count / 2 }],
            0,
            "{exponents:?}: {ranks:?}"
        );
        assert!(ranks[count * 9 / 10] < 6, "{exponents:?}: {ranks:?}");
    }
}
