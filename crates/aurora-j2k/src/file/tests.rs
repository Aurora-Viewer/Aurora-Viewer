//! The reader against a writer that knows what is in each file.

mod bits;
mod refusals;
pub mod writer;

use super::*;
use crate::block::PLANES;
use crate::witness::blocks::Dice;
use writer::{Band, File, Header as Written, write};

/// The headers, then the packets, as the fast path does it.
pub fn read_in(texture: &mut Texture, bytes: &[u8], discard: usize) -> Result<(), Refusal> {
    match Codestream::read(bytes) {
        Ok(stream) => texture.read(bytes, &stream, discard),
        // (what was read before is not there any more)
        Err(_) => {
            *texture = Texture::default();
            Err(NO_HEADERS)
        }
    }
}
const NO_HEADERS: Refusal = Refusal("no headers");
const DAMAGED: Refusal = Refusal("damaged headers");

/// Headers of any kind that the reader takes, of pictures up to `most` pixels a side.
fn any_header(dice: &mut Dice, most: usize) -> Written {
    let side = |dice: &mut Dice| match dice.below(5) {
        0 => 1 + dice.below(9),
        1 => 64 * (1 + dice.below(most / 64)),
        _ => 1 + dice.below(most),
    };
    let (components, lossless) = (1 + dice.below(5), dice.one_in(2));
    let levels = if dice.one_in(6) { dice.below(17) } else { dice.below(6) };
    let is_derived = !lossless && dice.one_in(4);
    let mut step = || {
        let exponent = if is_derived { 18 + dice.below(14) } else { 3 + dice.below(14) };
        (exponent, if lossless { 0 } else { dice.below(2048) })
    };
    let steps = (0..if is_derived { 1 } else { 3 * levels + 1 }).map(|_| step()).collect();
    Written {
        width: side(dice),
        height: side(dice),
        components,
        levels,
        layers: if dice.one_in(20) { 254 } else { 1 + dice.below(7) },
        is_by_resolution: dice.one_in(2),
        lossless,
        has_colour_transform: components >= 3 && dice.one_in(2),
        guard_bits: 1 + dice.below(7),
        steps,
        is_derived,
        is_terse: dice.one_in(4),
    }
}

/// The most planes that a block of a band may have for this reader.
fn most_planes(header: &Written, number: usize) -> usize {
    let (exponent, _) = header.step(number);
    let gain = [0, 1, 1, 2][header.bands()[number].kind];
    let in_range = if header.lossless { usize::MAX } else { exponent + 1 - gain };
    header.most_planes(number).min(PLANES as usize).min(in_range)
}

/// Blocks with passes and bytes in any of the layers, or none at all.
pub fn any_blocks(header: &Written, dice: &mut Dice) -> Vec<writer::Block> {
    let mut blocks = header.blocks();
    let bands = header.bands();
    let is_missing = 2 + dice.below(6);
    for block in &mut blocks {
        let number = bands.iter().position(|band| *band == block.band).expect("a band of the header");
        block.planes = 1 + dice.below(most_planes(header, number));
        if dice.one_in(is_missing) {
            continue;
        }
        let mut left = if dice.one_in(2) {
            3 * block.planes - 2
        } else {
            1 + dice.below(3 * block.planes - 2)
        };
        while left > 0 {
            // several times in the same layer: they add up
            let (passes, bytes) = &mut block.layers[dice.below(header.layers)];
            let more = if dice.one_in(2) { left } else { 1 + dice.below(left) };
            let length = match dice.below(6) {
                0 => 0,
                1 => (1 << dice.below(12)) - 1,
                _ => dice.below(40),
            };
            *passes += more;
            bytes.extend((0..length).map(|_| dice.bits() as u8));
            left -= more;
        }
    }
    blocks
}

pub fn any_file(dice: &mut Dice, most: usize) -> (Written, Vec<writer::Block>, File) {
    let header = any_header(dice, most);
    let blocks = any_blocks(&header, dice);
    let file = write(&header, &blocks, dice);
    (header, blocks, file)
}

/// The blocks that the reader lists, as the writer tells them.
fn listed(texture: &Texture, bytes: &[u8]) -> Vec<writer::Block> {
    let as_written = |(number, block): (usize, &Block)| writer::Block {
        component: block.component.into(),
        band: Band {
            resolution: block.resolution.into(),
            kind: block.band.into(),
        },
        row: block.row.into(),
        column: block.column.into(),
        width: block.width.into(),
        height: block.height.into(),
        planes: block.planes.into(),
        layers: vec![(block.passes.into(), texture.data(bytes, number).to_vec())],
    };
    let mut all: Vec<_> = texture.blocks().iter().enumerate().map(as_written).collect();
    all.sort();
    all
}

/// The quantiser steps of the bands of the first `kept` levels, in grey levels: equation E-3, for samples of 8 bits.
fn steps(header: &Written, kept: usize) -> Vec<f64> {
    let step = |(number, band): (usize, Band)| {
        let (exponent, mantissa) = header.step(number);
        let range = 8 + [0, 1, 1, 2][band.kind];
        (1.0 + mantissa as f64 / 2048.0) * 2f64.powi(range - exponent as i32)
    };
    let kept = header.bands().into_iter().enumerate().filter(|(_, band)| band.resolution <= kept);
    kept.map(|band| if header.lossless { 1.0 } else { step(band) }).collect()
}

/// The blocks of a strip come together, the longest first, and none is missing.
fn check_order(texture: &Texture) {
    let mut from = 0;
    for (number, strip) in texture.strips().iter().enumerate() {
        let blocks = &texture.blocks()[from..strip.needs];
        assert!(blocks.iter().all(|block| usize::from(block.readers.in_order[0]) == number));
        assert!(blocks.is_sorted_by(|block, next| block.length >= next.length));
        from = strip.needs;
    }
    assert_eq!(from, texture.blocks().len());
    for ahead in 0..3 {
        let in_use = |strip: usize| {
            let first_and_last = texture.blocks().iter().map(|block| block.readers.in_order.map(usize::from));
            first_and_last
                .filter(|[first, last]| *first <= strip + ahead && strip <= *last)
                .count()
        };
        assert_eq!(
            texture.most_cells(ahead),
            (0..texture.strips().len()).map(in_use).max().unwrap_or(0)
        );
    }
}

#[test]
fn what_is_written_is_read_at_every_reduction() {
    // (the reader has seen other files before)
    let (mut dice, mut texture) = (Dice::new(1), Texture::default());
    for n in 0..300 {
        let (header, blocks, file) = if n % 10 == 0 {
            // bands of many blocks one way, and of one or none at all the other way
            let mut header = any_header(&mut dice, 400);
            let sides = [1 + dice.below(3), 1 + dice.below(2000)];
            [header.width, header.height] = if dice.one_in(2) { sides } else { [sides[1], sides[0]] };
            let blocks = any_blocks(&header, &mut dice);
            let file = write(&header, &blocks, &mut dice);
            (header, blocks, file)
        } else {
            any_file(&mut dice, if n % 10 == 1 { 1800 } else { 400 })
        };
        for asked in 0..=header.levels + 1 {
            read_in(&mut texture, &file.bytes, asked).unwrap_or_else(|refusal| panic!("{refusal:?}, {header:?}"));
            let discard = asked.min(header.levels);
            assert_eq!(texture.discard(), discard);
            let size = [header.width, header.height].map(|side| side.div_ceil(1 << discard));
            assert_eq!([texture.width(), texture.height()], size);
            assert_eq!(texture.components(), header.components.min(4));
            assert_eq!(texture.is_lossless(), header.lossless);
            assert_eq!(texture.layout.shape.steps, steps(&header, header.levels - discard));
            assert!(texture.is_complete() && texture.is_full(), "{discard} times halved, {header:?}");
            let (right, is_complete) = file.held(&blocks, file.bytes.len(), header.levels - discard);
            assert!(
                is_complete && listed(&texture, &file.bytes) == right,
                "{discard} times halved, {header:?}"
            );
            check_order(&texture);
        }
    }
}

#[test]
fn a_cut_file_gives_the_passes_that_its_bytes_hold() {
    let (mut dice, mut texture, mut whole) = (Dice::new(2), Texture::default(), 0);
    for n in 0..500 {
        let (header, blocks, file) = any_file(&mut dice, if n % 10 == 0 { 200 } else { 70 });
        let discard = dice.below(header.levels + 1).min(dice.below(4));
        // where packet headers end, a little before that, and anywhere
        let mut cuts: Vec<usize> = file
            .packets
            .iter()
            .flat_map(|packet| [2, 1, 0].map(|less| packet.header_end - less))
            .take(450)
            .collect();
        cuts.extend((0..100).map(|_| dice.below(file.bytes.len() + 1)));
        for length in cuts {
            let bytes = &file.bytes[..length];
            let read = read_in(&mut texture, bytes, discard);
            if length < file.start {
                assert!(read.is_err(), "{length} bytes of {}", file.start);
                assert!(texture.blocks().is_empty() && texture.strips().is_empty() && texture.size() == 0);
                continue;
            }
            assert_eq!(read, Ok(()));
            let (right, is_complete) = file.held(&blocks, length, header.levels - discard);
            assert_eq!(
                texture.is_complete(),
                is_complete,
                "{length} bytes of {}, {header:?}",
                file.bytes.len()
            );
            assert!(
                listed(&texture, bytes) == right,
                "{length} bytes of {}, {header:?}",
                file.bytes.len()
            );
            check_order(&texture);
            whole += usize::from(is_complete);
        }
    }
    assert!(whole > 1000);
}

/// When the packets come in several parts, the bytes of every block are put together. A cut may leave more blocks with nothing than there
/// are bytes in all.
#[test]
fn blocks_that_a_cut_leaves_with_nothing_are_not_put_together() {
    let mut header = plain_file(true).0;
    (header.width, header.height, header.components) = (1000, 1000, 1);
    header.has_colour_transform = false;
    let mut blocks = header.blocks();
    for block in blocks.iter_mut().filter(|block| block.band.resolution == header.levels) {
        block.layers[0] = (1, vec![0x55]);
    }
    let mut dice = Dice::new(10);
    let parts = |file: &File| file.bytes.windows(2).filter(|two| *two == [0xFF, SOT]).count();
    let mut files = std::iter::repeat_with(|| write(&header, &blocks, &mut dice));
    let file = files.find(|file| parts(file) > 1).expect("some are so");
    let pieces = &file.packets.last().expect("a packet").pieces;
    assert_eq!(pieces.len(), 192);
    for length in [0, 1, 3, 20, 191, 192].map(|count| pieces[0].at.start + count) {
        let (mut texture, bytes) = (Texture::default(), &file.bytes[..length]);
        assert_eq!(read_in(&mut texture, bytes, 0), Ok(()));
        assert!(
            listed(&texture, bytes) == file.held(&blocks, length, header.levels).0,
            "{length} bytes"
        );
    }
}

/// Whatever the bytes, the block machines and the strips get what they can take.
#[test]
fn a_damaged_file_gives_blocks_that_make_sense_or_a_refusal() {
    let (mut dice, mut texture, mut taken) = (Dice::new(3), Texture::default(), [0; 2]);
    for n in 0..4000 {
        let (_, _, file) = any_file(&mut dice, 100);
        let mut bytes = file.bytes;
        for _ in 0..1 + dice.below(3) {
            // most of the damage in the headers
            let reach = if dice.one_in(3) {
                bytes.len()
            } else {
                bytes.len().min(file.start + 30)
            };
            let at = dice.below(reach);
            match dice.below(4) {
                0 => bytes[at] = 0xFF,
                1 => bytes[at] = dice.bits() as u8,
                2 => bytes[at] ^= 1 << dice.below(8),
                _ if n % 4 == 0 => bytes.truncate(at + 1),
                _ => {
                    bytes.remove(at);
                }
            }
        }
        let read = read_in(&mut texture, &bytes, dice.below(7));
        taken[usize::from(read.is_ok())] += 1;
        assert!(read.is_ok() || texture.blocks().is_empty());
        for block in 0..texture.blocks().len() {
            assert!(texture.job(&bytes, block, std::ptr::null_mut()).in_bounds());
        }
        check_order(&texture);
    }
    assert!(taken.iter().all(|&count| count > 500), "refused and taken: {taken:?}");
}

/// A file as plain as can be, with no more in its headers than they need.
pub fn plain_file(lossless: bool) -> (Written, File) {
    let header = Written {
        width: 100,
        height: 90,
        components: 3,
        levels: 2,
        layers: 1,
        is_by_resolution: false,
        lossless,
        has_colour_transform: true,
        guard_bits: 2,
        steps: vec![(9, 0); 7],
        is_derived: false,
        is_terse: false,
    };
    let mut dice = Dice::new(4);
    loop {
        let blocks = any_blocks(&header, &mut dice);
        let file = write(&header, &blocks, &mut dice);
        // SIZ, COD, QCD, SOT, SOD
        let least = 2 + 49 + 14 + 5 + if lossless { 7 } else { 14 } + 12 + 2;
        if file.is_plain && file.start == least {
            return (header, file);
        }
    }
}

/// Where a segment of the main header or of the first tile-part holds its first byte.
pub fn segment_at(bytes: &[u8], marker: u8) -> usize {
    let mut at = 2;
    while bytes[at + 1] != marker {
        at += 2 + usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
    }
    at + 4
}

const SOT: u8 = 0x90;

/// After many layers without a word of it, the first bits of a block are more zeros than a word holds.
#[test]
fn a_block_may_come_after_any_number_of_layers() {
    let (mut dice, mut texture) = (Dice::new(7), Texture::default());
    let mut header = plain_file(false).0;
    (header.layers, header.is_terse) = (90, true);
    // bands of one block each, then of several
    for side in [100, 400] {
        (header.width, header.height) = (side, side);
        for first in 40..70 {
            let mut blocks = header.blocks();
            for block in &mut blocks {
                block.planes = 1 + dice.below(6);
                let layer = first + 5 * dice.below(5);
                if !dice.one_in(4) {
                    block.layers[layer] = (1 + dice.below(3 * block.planes - 2), vec![dice.bits() as u8; dice.below(100)]);
                }
            }
            let file = write(&header, &blocks, &mut dice);
            assert_eq!(read_in(&mut texture, &file.bytes, 0), Ok(()), "from layer {first} on");
            let (right, _) = file.held(&blocks, file.bytes.len(), header.levels);
            assert!(listed(&texture, &file.bytes) == right, "from layer {first} on");
        }
    }
}

#[test]
fn packets_that_do_not_end_with_their_tile_are_told() {
    let (header, File { bytes, .. }) = plain_file(false);
    let mut texture = Texture::default();
    read_in(&mut texture, &bytes, 0).expect("a file that is taken");
    let blocks = texture.blocks().to_vec();
    // a byte more before the end marker, that the length of the tile-part counts
    let mut longer = bytes.clone();
    longer.insert(bytes.len() - 2, 0x55);
    let at = segment_at(&longer, SOT) + 2;
    let length = u32::from_be_bytes(longer[at..at + 4].try_into().expect("four bytes"));
    longer[at..at + 4].copy_from_slice(&(length + 1).to_be_bytes());
    for discard in 0..=header.levels {
        assert_eq!(read_in(&mut texture, &longer, discard), Ok(()));
        assert!(texture.is_complete());
        // the packets of the resolutions that are left out are not read
        assert_eq!(texture.is_full(), discard > 0);
        assert!(discard > 0 || texture.blocks() == blocks);
    }
    assert_eq!(read_in(&mut texture, &bytes[..bytes.len() - 3], 0), Ok(()));
    assert!(!texture.is_complete() && !texture.is_full());
}
