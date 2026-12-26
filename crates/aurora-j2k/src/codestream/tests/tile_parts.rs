//! Which tile-parts are of the file: those that start where the one before them ends, and of those found elsewhere the ones that go on with
//! them. A memory that served before may hold the end of another file behind this one.

use super::*;

/// Four tiles, and what comes after the main header.
fn four_tiles(pieces: &[&[u8]]) -> Vec<u8> {
    let mut bytes = super::four_tiles(&[]);
    // (it ends with its end marker)
    bytes.truncate(bytes.len() - 2);
    bytes.extend(pieces.concat());
    bytes
}

/// Part `number` of a tile, of `announced` parts: 0 when it does not say. It has two bytes of packets.
fn part(tile: u8, number: u8, announced: u8) -> Vec<u8> {
    vec![0xFF, 0x90, 0, 10, 0, tile, 0, 0, 0, 16, number, announced, 0xFF, 0x93, 0x12, 0x34]
}
const END: &[u8] = &[0xFF, 0xD9];
/// Bytes where a tile-part should be, that are none.
const BREAK: &[u8] = &[1, 2, 3, 4, 5];

/// How many parts each of the four tiles has.
fn parts(file: &[u8]) -> [usize; 4] {
    let stream = Codestream::read(file).expect("a main header");
    std::array::from_fn(|tile| stream.tiles.get(&(tile as u64)).map_or(0, |tile| tile.parts.len()))
}

#[test]
fn the_end_marker_ends_a_file_whose_tiles_are_all_there() {
    let whole = [part(0, 0, 0), part(1, 0, 0), part(2, 0, 0), part(3, 0, 0)].concat();
    let next_ones = [part(0, 1, 0), part(1, 1, 0)].concat();
    for more in [
        &whole,
        &next_ones,
        &[&next_ones[..], END].concat(),
        &[&next_ones[..9], END].concat(),
    ] {
        let file = four_tiles(&[&whole, END, more]);
        assert_eq!((verdict(&file), parts(&file)), ([true, true, false], [1; 4]), "{more:?}");
    }
    // the same bytes before it are of the file
    let file = four_tiles(&[&whole, &next_ones, END]);
    assert_eq!((verdict(&file), parts(&file)), (EXACT, [2, 2, 1, 1]));
}

/// A damaged byte makes an end marker of the start of a tile-part.
#[test]
fn a_tile_that_is_missing_is_searched_behind_an_end_marker() {
    let mut third = part(2, 0, 0);
    third[1] = 0xD9;
    let file = four_tiles(&[&part(0, 0, 0), &part(1, 0, 0), &third, &part(3, 0, 0), END]);
    assert_eq!((verdict(&file), parts(&file)), ([false, false, false], [1, 1, 0, 1]));
}

/// The first part of a tile that has none, or the next one of another tile. A tile that got any other one has no more: either one of its
/// own is lost, and the packets of the next ones are out of step, or they are all of another file.
#[test]
fn a_part_that_is_found_elsewhere_must_go_on_with_the_others() {
    let start = [part(0, 0, 0), part(1, 0, 3), BREAK.to_vec()].concat();
    let cases: [(&str, &[Vec<u8>], [usize; 4]); 9] = [
        ("the next one", &[part(0, 1, 0)], [2, 1, 0, 0]),
        ("the first one of others", &[part(3, 0, 0), part(2, 0, 7)], [1, 1, 1, 1]),
        ("a first one again", &[part(0, 0, 0), part(0, 1, 0)], [1, 1, 0, 0]),
        ("one too far", &[part(0, 2, 0), part(0, 1, 0)], [1, 1, 0, 0]),
        (
            "another one than the first of a tile",
            &[part(2, 1, 0), part(2, 0, 0), part(2, 1, 0)],
            [1, 1, 2, 0],
        ),
        ("another number of parts", &[part(1, 1, 2), part(1, 1, 3)], [1, 1, 0, 0]),
        ("the same number, or none", &[part(1, 1, 3), part(1, 2, 0)], [1, 3, 0, 0]),
        (
            "one more than there are",
            &[part(1, 1, 3), part(1, 2, 3), part(1, 3, 0)],
            [1, 3, 0, 0],
        ),
        ("no such tile", &[part(4, 0, 0), part(200, 0, 0), part(3, 0, 0)], [1, 1, 0, 1]),
    ];
    for (what, found, expected) in cases {
        for between in [&[][..], BREAK] {
            let found: Vec<u8> = found.iter().flat_map(|part| [part, between].concat()).collect();
            let file = four_tiles(&[&start, &found, END]);
            assert_eq!(parts(&file), expected, "{what}");
            assert_eq!(verdict(&file), [false; 3], "{what}");
        }
    }
}

/// Where one should be, the start of a tile-part is one with a byte that is damaged. Elsewhere it may be a byte of anything.
#[test]
fn a_damaged_start_is_a_tile_part_where_one_should_be() {
    let whole = [part(0, 0, 0), part(1, 0, 0), part(2, 0, 0), part(3, 0, 0)];
    for bit in 0..32 {
        for number in 1..4 {
            let mut pieces = whole.clone();
            pieces[number][bit / 8] ^= 1 << (bit % 8);
            let file = four_tiles(&[&pieces.concat(), END]);
            assert_eq!(
                (verdict(&file), parts(&file)),
                ([false, true, false], [1; 4]),
                "bit {bit} of part {number}"
            );
            let mut expected = [1; 4];
            expected[number] = 0;
            pieces[number - 1].extend(BREAK);
            assert_eq!(
                parts(&four_tiles(&[&pieces.concat(), END])),
                expected,
                "bit {bit} of part {number}, after a break"
            );
        }
    }
    // with both bytes of its marker damaged, it is no start any more
    let mut pieces = whole.clone();
    pieces[2][..2].copy_from_slice(&[0xFE, 0x91]);
    assert_eq!(parts(&four_tiles(&[&pieces.concat(), END])), [1, 1, 0, 1]);
}

/// A segment that is known has its own reasons to be as long as the start of a tile-part.
#[test]
fn a_segment_that_is_known_is_no_damaged_start() {
    let whole = [part(0, 0, 0), part(1, 0, 0), part(2, 0, 0), part(3, 0, 0)];
    // a comment, lengths of packets, a region of interest, and what no standard has: that one may be a damaged start, of part 1 of tile 0
    for (marker, expected) in [(0x64, [1; 4]), (0x58, [1; 4]), (0x5E, [1; 4]), (0x6F, [2, 1, 1, 1])] {
        let segment = [0xFF, marker, 0, 10, 0, 0, 0, 0, 0, 0, 1, 0];
        let file = four_tiles(&[&whole[0], &whole[1], &segment, &whole[2], &whole[3], END]);
        assert_eq!((verdict(&file)[2], parts(&file)), (false, expected), "{marker:#x}");
    }
}

/// The next tile-part, or the end of the file, comes before the packets of that one.
#[test]
fn a_tile_whose_header_leads_to_no_packet_is_missing() {
    let whole = [part(0, 0, 0), part(1, 0, 0), part(2, 0, 0), part(3, 0, 0)];
    for number in 1..4 {
        let mut pieces = whole.clone();
        pieces[number].truncate(12);
        let mut expected = [1; 4];
        expected[number] = 0;
        let file = four_tiles(&[&pieces.concat(), END]);
        assert_eq!((verdict(&file), parts(&file)), ([false; 3], expected), "tile {number}");
    }
}

#[test]
fn the_first_tile_is_the_first_one_that_has_packets() {
    let without_packets = [0xFF, 0x90, 0, 10, 0, 0, 0, 0, 0, 14, 0, 0, 0xFF, 0x93];
    let stream = Codestream::read(&four_tiles(&[&without_packets, &part(1, 0, 0), &part(2, 0, 0), END])).expect("a main header");
    assert_eq!((stream.tiles.len(), stream.first_tile().map(|(number, _)| number)), (3, Some(1)));
}

/// How many parts a tile says that it has is believed when it comes from one whose own number is right.
#[test]
fn a_part_with_a_wrong_number_does_not_say_how_many_there_are() {
    let announced = |parts: &[Vec<u8>]| Codestream::read(&four_tiles(&[&parts.concat(), END])).expect("a main header").tiles[&0].announced;
    assert_eq!(announced(&[part(0, 0, 0), part(0, 1, 5)]), 5);
    assert_eq!(announced(&[part(0, 0, 4), part(0, 1, 5)]), 5);
    assert_eq!(announced(&[part(0, 0, 0), part(0, 2, 5)]), 0);
    assert_eq!(announced(&[part(0, 0, 0), part(0, 1, 1)]), 0);
    assert_eq!(announced(&[part(0, 9, 26), part(0, 1, 5)]), 5);
    // the most of what several say, and nothing when it is not even said of that tile
    assert_eq!(announced(&[part(0, 0, 5), part(0, 1, 3)]), 5);
    assert_eq!(announced(&[part(9, 0, 5)]), 0);
}

/// The pieces of a part are numbered, and come in any order. In a header that is cut, those before the first one that is missing count.
#[test]
fn the_packed_headers_of_a_cut_part_count_up_to_the_first_that_is_missing() {
    let piece = |number: u8| [0xFF, 0x61, 0, 5, number, number + 1, number + 1];
    for (numbers, expected) in [
        (&[0, 1, 2][..], &[1, 1, 2, 2, 3, 3][..]),
        (&[1, 0, 3], &[1, 1, 2, 2]),
        (&[1, 2], &[]),
        (&[0, 0, 1], &[1, 1]),
        (&[], &[]),
    ] {
        let pieces: Vec<u8> = numbers.iter().flat_map(|&number| piece(number)).collect();
        // the first part of the tile is whole, and the second one stops in its header, in a comment
        let file = four_tiles(&[&part(0, 0, 0), &part(0, 1, 0)[..12], &pieces, &[0xFF, 0x64]]);
        let stream = Codestream::read(&file).expect("a main header");
        assert_eq!(stream.tiles[&0].parts[1].headers.to_vec(), expected, "{numbers:?}");
    }
}

/// Those of the main header come after their length, part after part, cut anywhere into pieces that come in any order. A length that says
/// more than there is takes all that is left.
#[test]
fn packed_headers_go_to_the_parts_in_their_order() {
    let headers = |lengths: [u32; 4]| {
        let of_parts = (1u8..)
            .zip(lengths)
            .map(|(byte, length)| [&length.to_be_bytes()[..], &[byte; 3]].concat());
        let packed = of_parts.collect::<Vec<_>>().concat();
        let piece = |number: u8, bytes: &[u8]| [&[0xFF, 0x60, 0, bytes.len() as u8 + 3, number], bytes].concat();
        let pieces = [piece(1, &packed[9..]), piece(0, &packed[..9])].concat();
        let parts: Vec<u8> = (0..4).flat_map(|tile| part(tile, 0, 0)).collect();
        let stream = Codestream::read(&with_segments(&four_tiles(&[&parts, END]), &pieces)).expect("a main header");
        [0, 1, 2, 3].map(|tile| stream.tiles[&tile].parts[0].headers.to_vec())
    };
    assert_eq!(headers([3; 4]), [[1; 3], [2; 3], [3; 3], [4; 3]]);
    for length in [11, u32::MAX] {
        assert_eq!(
            headers([3, 3, length, 3]),
            [vec![1; 3], vec![2; 3], vec![3, 3, 3, 0, 0, 0, 3, 4, 4, 4], vec![]],
            "{length}"
        );
    }
}
