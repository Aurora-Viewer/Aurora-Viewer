//! Files that are cut, damaged or made up. What comes out of a file comes from that file alone, whichever machine decodes its blocks, on
//! every kind of processor and whatever the decoder made before: every byte of the picture is written, and nothing stays of the last one.

use super::maker::by_hand::{Header, full_blocks, part};
use super::maker::codestream::segment;
use super::maker::{Example, random, within};
use super::{Reader, check_all};
use crate::block::Blocks;
use crate::general::{Decoder, Made, Want};
use crate::lanes::Lanes;
use crate::picture::{Error, Limits};
use crate::processor::Processor;
use crate::single;
use crate::witness::blocks::Dice;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Changes some bytes of a file, or cuts it.
fn damage(file: &mut Vec<u8>, dice: &mut Dice) {
    // the headers are where a byte does the most
    let headers = file.windows(2).position(|two| two == [0xFF, 0x93]).unwrap_or(file.len());
    for _ in 0..1 + dice.below(4) {
        let mut place = || {
            let among = if dice.one_in(2) { headers } else { file.len() };
            dice.below(among.max(1))
        };
        let (at, other) = (place(), place());
        match dice.below(10) {
            0..5 => file[at] ^= 1 << dice.below(8),
            5 | 6 => file[at] = dice.bits() as u8,
            // what follows a 0xFF: a carry that comes late, or a marker where none can be
            7 => file[at..]
                .iter_mut()
                .zip([0xFF, 0x70 + dice.below(0x90) as u8])
                .for_each(|(byte, new)| *byte = new),
            // a piece moved over another
            8 => {
                let length = (1 + dice.below(40)).min(file.len() - at.max(other));
                file.copy_within(at..at + length, other);
            }
            _ => {
                file.truncate(1 + dice.below(file.len()));
                return;
            }
        }
    }
}

/// A picture made by `decoder` in a buffer that holds something else, and `blocks` for its blocks.
fn read(
    decoder: &mut Decoder,
    blocks: &mut dyn Blocks,
    (file, discard, want): (&[u8], u32, Want),
    limits: &Limits,
) -> Result<(Made, Vec<u8>), Error> {
    // other bytes for each decoder: what is not written differs
    let fill = std::ptr::from_ref(decoder).addr().to_le_bytes()[1] | 1;
    let mut pixels = vec![fill; 1 << 18];
    let made = decoder.decode(file, discard, want, limits, blocks, &mut pixels)?;
    Ok((made, pixels))
}

#[test]
fn a_damaged_file_gives_the_same_picture_whatever_reads_it() {
    let refused = AtomicU32::new(0);
    // each thread has a decoder that has seen all the files before, with the other machine
    thread_local!(static KEPT: std::cell::RefCell<Decoder> = std::cell::RefCell::default());
    check_all(50, |_, number| {
        let whole = Example::new(random::often_common(1_000_000 + number as u64)).file;
        let mut dice = Dice::new(number as u64);
        for _ in 0..7 {
            let mut file = whole.clone();
            damage(&mut file, &mut dice);
            let (mips, proof) = (dice.one_in(2), dice.one_in(2));
            let order = (&file[..], dice.below(6) as u32, Want { mips, proof });
            let limits = Limits::default();
            let mut first = None;
            let mut is_same = true;
            Processor::each(|_| {
                let found = read(&mut Decoder::default(), &mut single::Decoder::new(), order, &limits);
                is_same &= *first.get_or_insert_with(|| found.clone()) == found;
            });
            let first = first.expect("a processor at least");
            if let Some(mut lanes) = Lanes::new() {
                is_same &= first == KEPT.with_borrow_mut(|decoder| read(decoder, &mut lanes, order, &limits));
            }
            if !is_same {
                return Some(format!("file {number}, {} bytes, {:?}", file.len(), first.map(|(made, _)| made)));
            }
            refused.fetch_add(u32::from(first.is_err()), Relaxed);
        }
        None
    });
    let refused = refused.into_inner();
    assert!((4..150).contains(&refused), "{refused} refused of 350");
}

/// Files that end the reading half-way, each for a reason of its own.
fn traps() -> Vec<Vec<u8>> {
    let mut files = vec![];
    let tiny_precincts = Header {
        levels: 0,
        precinct: Some(0),
        block: (2, 2),
        ..Header::default()
    };
    // The first tiles take all the work that the file may ask for. The hundreds that follow are refused one by one, and what the memory of
    // a tile holds then is that of a tile before. Here thousands of changes of the order go through the packets of one component, while
    // those of the other never come
    for (side, order) in [(104, 4), (152, 0), (200, 2)] {
        let header = Header {
            size: (side, side),
            tile: (8, 8),
            components: 2,
            ..tiny_precincts
        };
        let mut file = header.start();
        segment(&mut file, 0xFF5F, &[0, 0, 0, 1, 1, 1, order].repeat(4000));
        for tile in 0..header.tile_count() {
            part(&mut file, tile, 0, &[], &[0; 64][..if tile % 3 == 0 { 1 } else { 64 }]);
        }
        files.push(file);
    }
    // and here a thousand components, one of which has steps of its own in each tile
    for (side, levels) in [(26, 0), (24, 32)] {
        let header = Header {
            size: (side, side),
            tile: (1, 1),
            components: 1000,
            levels,
            ..Header::default()
        };
        let steps = vec![0x40; 3 * usize::from(levels) + 1];
        let mut file = header.start();
        for tile in 0..header.tile_count() {
            let component = (tile as u16 * 7 % 1000).to_be_bytes();
            let mut own = vec![];
            segment(&mut own, 0xFF5D, &[&component[..], &[0x40], &steps].concat());
            part(&mut file, tile, 0, &own, &[]);
        }
        files.push(file);
    }
    // tiles that say nothing, or nothing that makes sense
    let header = Header {
        tile: (16, 16),
        ..Header::default()
    };
    let mut file = header.start();
    segment(&mut file, 0xFF5F, &[0, 0, 0, 1, 33, 4, 2].repeat(9000));
    for tile in 0..header.tile_count() {
        let noise: Vec<u8> = (0..60).map(|index| (index * 131 + tile * 7) as u8).collect();
        part(&mut file, tile, 0, &[], [&[][..], &[0xFF; 40], &noise][tile as usize % 3]);
    }
    files.push(file);
    // settings of a tile that make no sense
    let header = Header {
        size: (128, 128),
        tile: (32, 32),
        components: 1,
        ..Header::default()
    };
    let mut file = header.start();
    for tile in 0..header.tile_count() {
        let mut own = vec![];
        if tile % 2 == 1 {
            segment(&mut own, 0xFF52, &[0, 9, 0, 0, 7, 99, 9, 9, 0, 7]);
        }
        part(&mut file, tile, 0, &own, &full_blocks(1, 1, 1));
    }
    files.push(file);
    // a tile that keeps much for those after it
    let header = Header {
        levels: 0,
        block: (2, 2),
        components: 1,
        ..Header::of_one_tile(256, 256)
    };
    files.push(header.file(&full_blocks(64, 64, 1)));
    files
}

#[test]
fn every_byte_is_written_and_nothing_stays_of_the_file_before() {
    let (mut dice, mut files) = (Dice::new(5), traps());
    for seed in 0..40 {
        let whole = Example::new(random::often_common(7_000_000 + seed)).file;
        let mut damaged = whole.clone();
        damage(&mut damaged, &mut dice);
        let length = within(&mut dice, whole.len() as u64 / 4..=whole.len() as u64) as usize;
        files.extend([damaged, whole[..length].to_vec(), whole]);
    }
    // two things wrong from the first packet on: the number before it, and some bit after it
    for seed in 0..20 {
        let mut file = Example::named("SOP", seed, seed % 2 == 0).file;
        let first = file.windows(4).position(|four| four == [0xFF, 0x91, 0, 4]).expect("a SOP segment");
        file[first + 5] ^= 1;
        file[first + 6 + dice.below(54)] ^= 1 << dice.below(8);
        files.push(file);
    }
    let mut kept = Reader::default();
    let mut refused = 0;
    let count = files.len() * 2;
    for turn in 0..count {
        let file = &files[dice.below(files.len())];
        let (mips, proof) = (dice.one_in(2), dice.one_in(2));
        let order = (&file[..], dice.below(4) as u32, Want { mips, proof });
        // some are refused for their size, once their packets were looked at
        let side = if dice.one_in(3) { 8 } else { 16_384 };
        let limits = Limits { side, ..Limits::default() };
        let [one, two] = [0, 1].map(|_| read(&mut Box::default(), &mut kept.blocks, order, &limits));
        let after_others = read(&mut kept.general, &mut single::Decoder::new(), order, &limits);
        assert!(one == two, "turn {turn}: some byte is not written, {:?}", one.map(|(made, _)| made));
        assert!(one == after_others, "turn {turn}: another picture, {:?}", one.map(|(made, _)| made));
        refused += usize::from(one.is_err());
    }
    assert!(refused * 10 > count && refused * 2 < count, "{refused} refused of {count}");
}
