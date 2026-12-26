//! Packets written bit by bit: what is cut, missing or impossible in them takes nothing from what came before, and what no encoder writes
//! makes no picture of its own. Each file has to give the picture of another one, that says the same without its fault.

use super::Reader;
use super::maker::Example;
use super::maker::bits::BitWriter;
use super::maker::by_hand::{Brought, Header, RowOfBlocks, part};
use super::maker::codestream::segment;
use super::steps::with_packets;
use crate::codestream::{BlockStyle, Codestream};
use crate::general::packets::{Packets, Request};
use crate::general::purse::Purse;
use crate::general::{Made, Want};
use crate::witness::blocks::Dice;

/// Blocks of 64 x 64 samples side by side, in one component of one resolution whose blocks have ten planes; and their packets, that are
/// all the file has.
struct Row {
    header: Header,
    packets: Vec<(Vec<u8>, Vec<u8>)>,
}

impl Row {
    /// `empty_planes`: of each block; `layers`: what each of them brings to each block.
    fn new(block_style: u8, empty_planes: &[u32], layers: &[&[Brought]]) -> Row {
        let first_layer = |block: usize| layers.iter().position(|brings| !brings[block].is_empty());
        let told: Vec<(u32, u32)> = empty_planes
            .iter()
            .enumerate()
            .map(|(block, &empty)| (first_layer(block).map_or(u32::MAX, |layer| layer as u32), empty))
            .collect();
        let mut row = RowOfBlocks::new(&told);
        Row {
            header: Header {
                components: 1,
                levels: 0,
                layers: layers.len() as u16,
                block_style,
                ..Header::of_one_tile(64 * empty_planes.len() as u32, 64)
            },
            packets: layers.iter().map(|brings| row.packet(brings)).collect(),
        }
    }

    /// The file, without its last `missing` bytes of packets: their length is still what it was. With the headers in a segment of their own
    /// when `is_packed`. A file that is cut is read as it is: nobody looks for a damage in its headers.
    fn cut(&self, missing: usize, is_packed: bool) -> Vec<u8> {
        let (mut segments, mut headers, mut packets) = (vec![], vec![0], vec![]);
        for (header, body) in &self.packets {
            if is_packed { &mut headers } else { &mut packets }.extend(header);
            packets.extend(body);
        }
        if is_packed {
            segment(&mut segments, 0xFF61, &headers);
        }
        // (one byte more than there is, that is always missing)
        packets.push(0);
        let mut file = self.header.start();
        part(&mut file, 0, 0, &segments, &packets);
        file.truncate(file.len() - 1 - missing);
        file
    }
}

#[track_caller]
fn read(file: &[u8]) -> (Made, Vec<u8>) {
    let want = Want { mips: false, proof: false };
    Reader::default().read(file, 0, want).expect("a file with something to show")
}

/// The picture of a file, that must not pass for a good one.
#[track_caller]
fn read_bad(file: &[u8]) -> Vec<u8> {
    let (made, pixels) = read(file);
    assert!(!made.has_enough);
    pixels
}

/// The picture of a file that is all there but for its last byte, which no packet needs.
#[track_caller]
fn read_good(row: &Row) -> Vec<u8> {
    let (made, pixels) = read(&row.cut(0, false));
    assert!(made.has_enough);
    pixels
}

/// How many things no encoder writes are in the packets of the only tile of a file.
#[track_caller]
fn faults(file: &[u8]) -> u32 {
    let stream = Codestream::read(file).expect("a sound main header");
    let (number, tile) = stream.first_tile().expect("a tile");
    let request = Request {
        file,
        stream: &stream,
        number,
        tile,
        discard: 0,
        proves: true,
        memory: 1 << 20,
    };
    let (mut packets, purse) = (Packets::default(), &mut Purse::with(1 << 20));
    packets.prepare(&request, purse).expect("a sound tile");
    packets.trace(&request, purse).faults
}

/// Bytes that a block may have. Low ones: a codeword that starts with ones says that there is nothing in the block.
fn some_bytes(seed: u64, count: usize) -> Vec<u8> {
    let mut dice = Dice::new(seed);
    (0..count).map(|_| dice.below(128) as u8).collect()
}

/// A block of eight planes has 22 passes at most: one that says more is damaged, or a header before it was.
#[test]
fn a_single_impossible_block_is_drawn_when_all_the_rest_makes_sense() {
    let bytes = some_bytes(1, 60);
    let row = |second: u32, brings_more: bool| {
        let first = vec![(4, &bytes[..8])];
        let last = if brings_more { vec![(2, &bytes[20..26])] } else { vec![] };
        Row::new(0, &[2], &[&[first], &[vec![(second, &bytes[8..20])]], &[last]])
    };
    // it has all the passes that it can have, and the packets after it count
    let expected = read_good(&row(16, true));
    assert!(read_bad(&row(40, true).cut(0, false)) == expected);
    // the same bytes, whose last ones are missing: the damage may be anywhere, and only what came before the odd block counts
    let before = read_bad(&row(16, true).cut(6 + 12 + row(16, true).packets[2].0.len(), false));
    assert!(before != expected);
    assert!(read_bad(&row(40, true).cut(3, false)) == before, "the last piece cut");
    let last_packet = row(40, true).packets[2].0.len() + 6;
    assert!(
        read_bad(&row(40, true).cut(last_packet, false)) == before,
        "the last packet missing"
    );
}

/// A block all of whose planes are empty has no pass: those that a packet announces make nothing.
#[test]
fn a_block_without_a_plane_holds_nothing() {
    let bytes = some_bytes(3, 40);
    let picture = |empty_planes: u32| read(&Row::new(0, &[empty_planes, 2], &[&[vec![(4, &bytes)], vec![(1, &[])]]]).cut(0, false)).1;
    let nothing = picture(10);
    assert!(nothing.iter().step_by(4).all(|&grey| grey == nothing[0]), "something in it");
    assert!(picture(9) != nothing);
}

/// Two of them are not one damaged block: the headers are, from the first one on.
#[test]
fn nothing_counts_after_the_first_of_two_impossible_blocks() {
    let bytes = some_bytes(2, 60);
    let one = |from: usize, passes: u32| vec![(passes, &bytes[from..from + 10])];
    let row = |second: u32, third: u32| {
        Row::new(
            0,
            &[2, 1, 3],
            &[
                &[one(0, 4), vec![], one(10, 7)],
                &[one(20, second), one(30, third), vec![]],
                &[vec![], one(40, 1), one(50, 1)],
            ],
        )
    };
    let sound = row(3, 5);
    let after_first: usize = sound.packets[1..].iter().map(|(header, body)| header.len() + body.len()).sum();
    let before = read_bad(&sound.cut(after_first, false));
    assert!(before != read_good(&sound));
    // blocks of 8, 9 and 7 planes
    assert!(read_bad(&row(30, 40).cut(0, false)) == before);
    assert!(read_bad(&row(3, 40).cut(0, false)) != before, "a single one");
}

/// The passes below the last plane of a block are read over, with their segments: these are not bytes of the others.
#[test]
fn passes_below_the_last_plane_say_nothing() {
    let bytes = some_bytes(3, 400);
    for block_style in [0x01, 0x04, 0x05, 0x06, 0x2C] {
        let style = BlockStyle::from_bits(block_style).expect("a style of Part 1");
        // the passes of a block, by codeword segment, of nine bytes each
        let segments = |passes: u32| {
            let (mut pieces, mut done) = (vec![], 0);
            while done < passes {
                let some = (passes - done).min(style.passes_left(done));
                let at = 9 * pieces.len();
                pieces.push((some, &bytes[at..at + 9]));
                done += some;
            }
            pieces
        };
        for planes in 1..=6 {
            let all = 3 * planes - 2;
            let row = |passes: u32| Row::new(block_style, &[10 - planes], &[&[segments(passes)]]);
            let expected = read_good(&row(all));
            for more in [1, 2, 3, 7, 12] {
                let found = read_bad(&row(all + more).cut(0, false));
                assert!(found == expected, "style {block_style:#x}, {planes} planes, {more} passes more");
            }
        }
    }
}

/// Where the bytes stop in the middle of a packet, a segment that is whole counts, and nothing of its block after one that is not.
#[test]
fn the_segments_that_are_whole_count_in_a_packet_that_is_cut() {
    let bytes = some_bytes(4, 60);
    let lengths = [3, 4, 5, 3, 6];
    let segments = |count: usize| {
        let mut at = 5;
        let piece = |length: &usize| {
            at += length;
            (1, &bytes[at - length..at])
        };
        lengths[..count].iter().map(piece).collect::<Brought>()
    };
    // (five planes: nothing is as bright as the picture can be, so that each pass shows)
    let row = |count: usize| Row::new(4, &[5], &[&[vec![(1, &bytes[..5])]], &[segments(count)]]);
    let whole = [0, 1, 2, 3, 4, 5].map(|count| read_good(&row(count)));
    assert!(whole.windows(2).all(|two| two[0] != two[1]));
    let all = lengths.iter().sum::<usize>();
    for missing in 1..all {
        let count = (0..lengths.len())
            .take_while(|&count| lengths[..=count].iter().sum::<usize>() <= all - missing)
            .count();
        for is_packed in [false, true] {
            let found = read_bad(&row(5).cut(missing, is_packed));
            assert!(found == whole[count], "{missing} bytes missing, packed headers: {is_packed}");
        }
    }
}

/// The headers of the packets that follow are there when they are packed. Passes without a byte are good for the block whose bytes are all
/// there, wherever they come; and not for one that lacks a piece.
#[test]
fn a_block_that_is_cut_ends_there_and_the_others_go_on() {
    let bytes = some_bytes(5, 60);
    let row = |cut_block: Brought<'static>, later: u32| {
        // blocks of 64 x 1 samples: thirty bytes are more than their first three passes need, and show in the next ones
        let first = |at: usize| vec![(3, &bytes[at..at + 30])];
        let passes = |count: u32| if count == 0 { vec![] } else { vec![(count, &[][..])] };
        let layers: [&[Brought]; 3] = [&[first(0), first(30)], &[cut_block, passes(2)], &[passes(later), passes(4)]];
        let mut row = Row::new(0, &[5, 4], &layers);
        (row.header.size.1, row.header.tile.1) = (1, 1);
        row
    };
    // the piece of the first block has six bytes, of which the last ones are missing; the second block has all that it needs
    const PIECE: [u8; 6] = [0x31, 0x92, 0x58, 0x07, 0xC6, 0x44];
    let expected = read_good(&row(vec![], 0));
    assert!(expected != read_good(&row(vec![], 3)), "the passes without a byte show");
    for missing in 1..=6 {
        for later in [0, 3] {
            let found = read_bad(&row(vec![(2, &PIECE)], later).cut(missing, true));
            assert!(found == expected, "{missing} bytes missing, {later} passes later");
        }
    }
}

/// No block has a thousand passes, nor a length of hundreds of bits: such a header is damaged, and says so without a panic.
#[test]
fn absurd_numbers_end_the_reading() {
    let bytes = some_bytes(6, 30);
    let first = || vec![(4, &bytes[..8])];
    let expected = read_good(&Row::new(0, &[2], &[&[first()]]));
    // 164 passes in each of a hundred layers, without a byte: one odd block, that has all the passes that it can have
    let many: Vec<[Brought; 1]> = (0..100)
        .map(|layer| [if layer == 0 { first() } else { vec![(164, &[][..])] }])
        .collect();
    let layers: Vec<&[Brought]> = many.iter().map(|brings| &brings[..]).collect();
    let all = read_good(&Row::new(0, &[2], &[&[first()], &[vec![(18, &[][..])]]]));
    assert!(read_bad(&Row::new(0, &[2], &layers).cut(0, false)) == all);
    // the block again, with one pass, and that many bits more for its length: 4, however it is written
    let mut row = Row::new(0, &[2], &[&[first()], &[vec![(1, &bytes[8..12])]]]);
    let second = read_good(&row);
    assert!(second != expected);
    for more in [0, 28, 29, 30, 60, 4_000, 5_000, 40_000] {
        let mut bits = BitWriter::default();
        // a packet with something, for that block, a single pass
        bits.number(0b110, 3);
        (0..more).for_each(|_| bits.put(1));
        bits.put(0);
        bits.number(4, 3 + more);
        row.packets[1].0 = bits.end_header();
        let is_absurd = more > 4_095;
        let found = if is_absurd { read_bad(&row.cut(0, false)) } else { read_good(&row) };
        assert!(found == if is_absurd { &expected } else { &second }[..], "{more} bits more");
        assert_eq!(faults(&row.cut(0, false)), is_absurd.into(), "{more} bits more");
    }
    // a length that has more than 31 of them
    let mut bits = BitWriter::default();
    bits.number(0b110, 3);
    (0..40).for_each(|_| bits.put(1));
    bits.number(0b01, 2);
    bits.number(0, 42);
    row.packets[1].0 = bits.end_header();
    assert!(read_bad(&row.cut(0, false)) == expected);
    assert_eq!(faults(&row.cut(0, false)), 1);
    // a million empty planes, and a good block in the next packet
    let row = Row::new(0, &[(1 << 20) + 1, 2], &[&[first(), vec![]], &[vec![], first()]]);
    let grey = read_bad(&row.cut(0, false));
    assert!(grey.chunks(4).all(|pixel| pixel == &grey[..4]));
    assert_eq!(faults(&row.cut(0, false)), 1);
}

/// A header that is cut says anything where it stops. That is no reason to doubt what it says before.
#[test]
fn only_what_was_read_to_its_end_is_a_fault() {
    let bytes = some_bytes(7, 60);
    let layers: [&[Brought]; 3] = [
        &[vec![(4, &bytes[..8])]],
        &[vec![(40, &bytes[8..20])]],
        &[vec![(2, &bytes[20..26])]],
    ];
    let row = Row::new(0, &[2], &layers);
    // the second packet has more passes than its block may have
    let last: usize = 6 + row.packets[2].0.len();
    let (header, body) = (row.packets[1].0.len(), row.packets[1].1.len());
    assert_eq!(faults(&row.cut(0, false)), 1);
    assert_eq!(faults(&row.cut(last + body, false)), 1);
    assert!(header > 2);
    for missing in 1..=header {
        assert_eq!(
            faults(&row.cut(last + body + missing, false)),
            0,
            "{missing} bytes of a header are missing"
        );
    }
    // The bits that fill a header: they are no fault of a tile that has all its packets, whose last one may be the noise after a cut
    let mut row = Row::new(0, &[2], &[&[vec![(4, &bytes[..8])]], &[vec![]], &[vec![(2, &bytes[20..26])]]]);
    row.packets[1] = (vec![0b0000_0001], vec![]);
    assert_eq!(faults(&row.cut(0, false)), 0);
    assert_eq!(faults(&row.cut(6 + row.packets[2].0.len(), false)), 1);
}

/// Bytes that look like the rest of a SOP segment are bytes like the others where the file announces none.
#[test]
fn a_packet_is_no_damaged_mark_where_none_is_announced() {
    // the header has two bytes, and the block what comes after the marker of the first packet; then as many empty packets as one may want
    let block = [&[0, 4, 0, 0][..], &[0; 20]].concat();
    let mut layers: Vec<[Brought; 1]> = vec![[vec![(4, &block)]]];
    layers.resize(9, [vec![]]);
    let layers: Vec<&[Brought]> = layers.iter().map(|brings| &brings[..]).collect();
    let row = Row::new(0, &[2], &layers);
    assert_eq!(row.packets[0].0.len(), 2);
    let others: usize = row.packets[1..].iter().map(|(header, body)| header.len() + body.len()).sum();
    let expected = read_good(&row);
    assert!(expected.iter().any(|&value| value != expected[0] && value != 255));
    assert!(read_bad(&row.cut(others, false)) == expected);
}

/// One wrong bit in a SOP segment or in an EPH marker: the packet is where it was.
#[test]
fn a_damaged_mark_around_a_packet_costs_nothing() {
    for (name, mark, size) in [("SOP", [0xFF, 0x91], 6), ("EPH", [0xFF, 0x92], 2)] {
        for seed in 0..2 {
            let file = Example::named(name, seed, seed == 0).file;
            let (_, expected) = read(&file);
            let marks: Vec<usize> = file
                .windows(2)
                .enumerate()
                .filter(|(_, two)| *two == mark)
                .map(|(at, _)| at)
                .collect();
            assert!(marks.len() > 10, "{name}: {} marks", marks.len());
            for at in marks.into_iter().step_by(3) {
                for bit in 0..8 * size {
                    let mut damaged = file.clone();
                    damaged[at + bit / 8] ^= 1 << (bit % 8);
                    let (made, found) = read(&damaged);
                    assert!(made.has_enough && found == expected, "{name}, {seed}: bit {bit} of the one at {at}");
                }
            }
        }
    }
}

/// What is there of a piece that is cut goes back to its block, for the judge of the headers: but not behind passes that do not count, as
/// those of a packet that no encoder writes, and all that come after it.
#[test]
fn a_cut_piece_goes_back_to_a_block_that_has_all_before_it() {
    let goes_back = |passes: u32| {
        let row = Row::new(0, &[0], &[&[vec![(passes, &[1; 10])]], &[vec![(1, &[1; 1000])]]]);
        with_packets(&row.cut(900, false), 0, |packets, request, purse| {
            packets.prepare(request, purse).expect("a sound tile");
            packets.trace(request, purse);
            packets.take_cut_piece().is_some()
        })
    };
    // (ten planes have 28 passes, and the second packet brings one)
    assert_eq!([27, 29].map(goes_back), [true, false]);
}
