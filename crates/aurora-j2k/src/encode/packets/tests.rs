//! What is written against what was added, read by a reader of its own.

use super::super::bands::Layout;
use super::super::tests::packet_reader::PacketReader;
use super::*;
use crate::witness::blocks::Dice;

/// What a block has been given.
#[derive(Clone, Default)]
struct Given {
    /// `None` for a block that never comes.
    lacking: Option<u8>,
    passes: u8,
    bytes: Vec<u8>,
}

/// Adds some passes to some blocks.
fn add(packets: &mut Packets, blocks: &mut [Given], dice: &mut Dice) {
    for _ in 0..dice.below(blocks.len() + 1) {
        let number = dice.below(blocks.len());
        let block = &mut blocks[number];
        let passes = block.passes + dice.of(&[1, 1, 2, 3, 5, 6, 30, 40]);
        let more = dice.of(&[0, 1, 5, 40, 300]);
        if block.lacking.is_none() || passes > 100 {
            continue;
        }
        let bytes = (block.bytes.len() + dice.below(more + 1)) as u32;
        assert!(!packets.add(number, passes, bytes, 0), "there is no room for anything in no byte");
        assert!(packets.add(number, passes, bytes, usize::MAX));
        block.passes = passes;
        block.bytes.resize_with(bytes as usize, || dice.bits() as u8);
    }
}

/// B.10.1: the bits are all there, no byte after an FF has its highest bit, and a header does not end with an FF.
#[test]
fn bits_never_make_a_marker() {
    let mut dice = Dice::new(20);
    let mut had_an_ff_to_end = false;
    for _ in 0..3000 {
        let mut told: Vec<u32> = vec![];
        let mut bytes = vec![];
        let mut bits = Bits::to(&mut bytes);
        for _ in 0..dice.below(6) {
            // mostly ones: with luck, an FF at the end of a byte
            let count = dice.below(33) as u32;
            let value = (dice.bits() | dice.bits() | dice.bits()) as u32 & ((1_u64 << count) - 1) as u32;
            bits.put(value, count);
            told.extend((0..count).rev().map(|bit| value >> bit & 1));
        }
        had_an_ff_to_end |= bits.count == 0 && bits.room == 7;
        bits.end();
        let mut read = vec![];
        for (i, byte) in bytes.iter().enumerate() {
            let after_an_ff = i > 0 && bytes[i - 1] == 0xFF;
            assert!(!after_an_ff || byte >> 7 == 0);
            read.extend((0..if after_an_ff { 7 } else { 8 }).rev().map(|bit| u32::from(byte >> bit & 1)));
        }
        assert_ne!(bytes.last(), Some(&0xFF));
        assert!(read.starts_with(&told) && read[told.len()..].iter().all(|&bit| bit == 0));
        assert!(read.len() < told.len() + 8);
    }
    assert!(had_an_ff_to_end, "this is the one that goes wrong");
}

#[test]
fn a_reader_finds_what_was_added_in_as_many_bytes_as_were_counted() {
    let mut dice = Dice::new(15);
    let mut had_an_ff = false;
    for i in 0..60 {
        let side = |dice: &mut Dice| dice.below([200, 900, 2048][i % 3]) + 1;
        let layout = Layout::of(side(&mut dice), side(&mut dice), dice.below(3) + 1, false, false);
        let never = dice.of(&[2, 10, 1000]);
        let lacking = |dice: &mut Dice| (!dice.one_in(never)).then(|| dice.below(14) as u8);
        let mut blocks: Vec<Given> = (0..layout.blocks)
            .map(|_| Given {
                lacking: lacking(&mut dice),
                ..Given::default()
            })
            .collect();
        let mut packets = Packets::new(&layout.bands, blocks.iter().map(|block| block.lacking.unwrap_or(u8::MAX)));
        let mut reader = PacketReader::new(&layout);
        for _ in 0..dice.of(&[1, 3, 6, 20]) {
            let mut file = vec![];
            if dice.one_in(3) {
                // a layer that is taken back leaves nothing
                let mut others = blocks.clone();
                add(&mut packets, &mut others, &mut dice);
                packets.write(&mut file, |block| &others[block].bytes);
                packets.undo();
                file.clear();
            }
            let before: usize = blocks.iter().map(|block| block.bytes.len()).sum();
            // (some layers have nothing)
            if !dice.one_in(4) {
                add(&mut packets, &mut blocks, &mut dice);
            }
            packets.write(&mut file, |block| &blocks[block].bytes);
            assert_eq!(reader.layer(&file), file.len());
            for (block, seen) in blocks.iter().zip(&reader.blocks) {
                assert_eq!(seen.passes, u32::from(block.passes));
                assert!(seen.bytes == block.bytes);
                assert!(seen.passes == 0 || Some(seen.lacking) == block.lacking.map(u32::from));
            }
            // each FF takes a bit more than was counted
            let headers = &reader.headers;
            let ffs = headers.iter().filter(|&&byte| byte == 0xFF).count();
            assert!((packets.header_bytes..=packets.header_bytes + ffs).contains(&headers.len()));
            let bodies = blocks.iter().map(|block| block.bytes.len()).sum::<usize>() - before;
            assert_eq!(headers.len() + bodies, file.len());
            assert_eq!(packets.header_bytes + bodies, packets.bytes);
            had_an_ff |= ffs > 0;
            packets.keep();
        }
    }
    assert!(had_an_ff, "these are the ones that go wrong");
}
