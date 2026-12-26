//! Bytes that look damaged and are not: what is right as it stands is read as it stands, before any repair is thought of.

use super::maker::Example;
use super::maker::bits::{BitWriter, TagTree};
use super::maker::codestream::{EOC, SOC, segment};
use super::{PROOF, Reader};
use crate::general::Made;
use crate::witness::blocks::Dice;

fn read(file: &[u8]) -> (Made, Vec<u8>) {
    let read = Reader::default().read(file, 0, PROOF).expect("a sound file");
    assert!(read.0.has_enough && read.0.is_complete);
    read
}

/// 32 x 32 samples in 64 blocks and two layers. The header of the second packet is `80 00 00 04 00 01`: without a SOP segment before it,
/// its last four bytes are those of the segment of packet 1.
#[test]
fn a_packet_header_may_end_like_a_sop_segment() {
    // every block has two empty planes, then a pass and four bytes
    let mut bits = BitWriter::default();
    bits.put(1);
    let (mut inclusion, mut empty_planes) = (TagTree::new(8, &[0; 64]), TagTree::new(8, &[2; 64]));
    for place in (0..64).map(|block| (block % 8, block / 8)) {
        inclusion.tell(&mut bits, place, 1);
        empty_planes.tell(&mut bits, place, u32::MAX);
        // one pass, lengths of three bits, four bytes
        bits.number(0b00100, 5);
    }
    let first = bits.end_header();
    // a pass without a byte for block 28, a pass and three bytes for block 41
    let mut bits = BitWriter::default();
    bits.put(1);
    for block in 0..64 {
        match block {
            28 => bits.number(0b100_000, 6),
            41 => bits.number(0b100_011, 6),
            _ => bits.put(0),
        }
    }
    let second = bits.end_header();
    assert_eq!(second[..6], [0x80, 0, 0, 4, 0, 1]);
    let mut dice = Dice::new(5);
    let mut bytes = |count: usize| (0..count).map(|_| dice.below(255) as u8).collect::<Vec<u8>>();
    let bodies = [bytes(4 * 64), bytes(3)];
    let file = |is_announced: bool, are_there: [bool; 2]| {
        let mut packets = vec![];
        for (number, header) in [&first, &second].into_iter().enumerate() {
            if are_there[number] {
                packets.extend([0xFF, 0x91, 0, 4, 0, number as u8]);
            }
            packets.extend(header);
            packets.extend(&bodies[number]);
        }
        let mut file = SOC.to_vec();
        let side = 32u32.to_be_bytes();
        let size = [&[0, 0][..], &side, &side, &[0; 8], &side, &side, &[0; 8], &[0, 1, 7, 1, 1]].concat();
        segment(&mut file, 0xFF51, &size);
        // two layers, no level, blocks of 4 x 4, the 5/3 wavelet
        segment(&mut file, 0xFF52, &[2 * u8::from(is_announced), 0, 0, 2, 0, 0, 0, 0, 0, 1]);
        segment(&mut file, 0xFF5C, &[2 << 5, 8 << 3]);
        super::maker::by_hand::part(&mut file, 0, 0, &[], &packets);
        file.extend(EOC);
        file
    };
    let expected = read(&file(false, [false; 2]));
    assert!(
        expected.1.iter().any(|byte| *byte != expected.1[0] && *byte != 255),
        "something to see"
    );
    for are_there in [[true; 2], [true, false], [false, true], [false; 2]] {
        assert!(read(&file(true, are_there)) == expected, "SOP before the packets: {are_there:?}");
    }
    // and when the end of its bytes is missing, which speaks for no other reading
    for missing in 1..=3 {
        let [found, expected] = [true, false].map(|is_announced| {
            let mut cut = file(is_announced, [false; 2]);
            cut.truncate(cut.len() - EOC.len() - missing);
            let (made, pixels) = Reader::default().read(&cut, 0, PROOF).expect("a file with something to show");
            assert!(!made.has_enough);
            pixels
        });
        assert!(found == expected, "{missing} bytes missing");
    }
}

/// A marker segment that this decoder does not know, as long as a SOT one or not, anywhere in the headers.
#[test]
fn a_segment_that_nobody_knows_changes_nothing() {
    for (seed, name) in (20..).zip(["LRCP", "4 tiles", "PPM", "tile-parts in turn", "9 components"]) {
        let file = Example::named(name, seed, seed % 2 == 0).file;
        let expected = read(&file);
        let number = |at: usize| u16::from_be_bytes([file[at], file[at + 1]]);
        for (marker, length) in [(0xFF6F, 8), (0xFF70, 8), (0xFFF0, 8), (0xFF6F, 0), (0xFF6F, 1), (0xFF6F, 300)] {
            let mut more = vec![];
            segment(&mut more, marker, &vec![0x90; length]);
            // before each segment behind SIZ, those of the first tile-part included
            let (mut at, mut part) = (4 + usize::from(number(4)), None);
            while number(at) != 0xFF93 {
                if number(at) == 0xFF90 {
                    part = Some(at);
                }
                at += 2 + usize::from(number(at + 2));
                let mut longer = [&file[..at], &more, &file[at..]].concat();
                if let Some(part) = part {
                    let field = longer[part + 6..].first_chunk_mut::<4>().expect("a SOT segment");
                    *field = (u32::from_be_bytes(*field) + more.len() as u32).to_be_bytes();
                }
                assert!(read(&longer) == expected, "{name}, {marker:x} with {length} bytes at {at}");
            }
        }
    }
}
