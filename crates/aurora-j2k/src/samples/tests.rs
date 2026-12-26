//! Blocks made up from a fixed seed, in every form, with the instructions of every processor; and bytes that are not blocks.

mod witness;

use super::layout::{Members, row, row_mut, rows, rows_mut, start_of};
use super::tables::{CODES, FIRST_FOLLOWS, PLACE, SHAPES};
use super::*;
use crate::witness::blocks::Dice;

/// The map of a block that has something in every tile.
const ALL: u64 = u64::MAX;

/// The most bit-planes of a block.
const PLANES: u8 = crate::block::PLANES as u8;

/// Puts sample `k` of the groups of a shape in a tile, for every `k`.
fn fill(cell: &mut Cell, tile: usize, shape: usize, mut sample: impl FnMut(usize) -> i16) {
    let rows = rows_mut(cell, start_of(tile));
    for (k, place) in PLACE[shape].iter().enumerate() {
        row_mut(rows, usize::from(place / 8))[usize::from(place % 8)] = sample(k);
    }
}

/// A block as a decoder leaves it: its samples, its map and its bit-planes. `form`: as in the format, and 3 for one that holds any number.
pub(super) fn block(dice: &mut Dice, form: u8) -> (Cell, u64, u8) {
    let planes = 1 + dice.below(PLANES.into());
    let low = dice.below(planes + usize::from(form == AS_IS));
    let bits = match form {
        HALF_BITS => planes - low,
        FIRST_PASS | AS_IS => planes + 1 - low,
        _ => 15,
    };
    let map = match dice.below(4) {
        0 => ALL,
        1 => dice.bits() & dice.bits(),
        2 => dice.bits() | dice.bits() << 40,
        _ => 1 << dice.below(TILES),
    };
    let mut cell = Cell([7; SIDE * SIDE]);
    // a tile full of zeros, of small numbers, or of anything; or each group of some shape for itself
    for tile in Members(map) {
        let (most, rare, shape) = (1 + dice.below(bits), 1 + dice.below(9), dice.below(2 * SHAPES));
        let widths: [usize; 8] = std::array::from_fn(|_| if shape < SHAPES { dice.below(bits + 1) } else { most });
        fill(&mut cell, tile, shape % SHAPES, |k| {
            let number = if dice.one_in(rare) { dice.below(1 << widths[k / 8]) } else { 0 };
            // (the largest one of this form says 2^bits - 2)
            let number = if form == FIRST_PASS { number.min(1 << (bits - 2)) } else { number };
            let magnitude = witness::magnitude(form, number as u16);
            let sample = (magnitude << if form > AS_IS { 0 } else { low }) as i16;
            if dice.one_in(2) { -sample } else { sample }
        });
    }
    (cell, map, planes as u8)
}

/// Are the samples of the tiles of `map` the same in both, and all others of `back` what they were?
fn is_same(cell: &Cell, back: &Cell, map: u64, before: i16) -> bool {
    (0..TILES).all(|tile| {
        let (one, other) = (rows(cell, start_of(tile)), rows(back, start_of(tile)));
        (0..8).all(|number| {
            let expected = if map >> tile & 1 == 1 { *row(one, number) } else { [before; 8] };
            *row(other, number) == expected
        })
    })
}

#[test]
fn a_block_comes_back_as_it_was_whatever_the_processor() {
    let mut dice = Dice::new(0x1234_5678);
    for round in 0..4000 {
        let form = (round % 4) as u8;
        let (cell, map, planes) = block(&mut dice, form);
        let planes = if form > AS_IS { PLANES } else { planes };
        let mut expected = vec![9; 3];
        assert!(witness::write(&cell, map, &mut expected));
        assert!(expected.len() <= 3 + MOST);
        Processor::each(|processor| {
            let mut bytes = vec![9; 3];
            assert!(write(&cell, map, &mut bytes));
            assert!(bytes == expected, "round {round}, {processor:?}: other bytes than the witness");
            let mut back = Cell([-5; SIDE * SIDE]);
            let read = Reader::default().read(&bytes[3..], planes, &mut back);
            assert_eq!(read, Some(map), "round {round}, {processor:?}");
            assert!(is_same(&cell, &back, map, -5), "round {round}, {processor:?}: other samples");
        });
    }
}

/// The bytes of a few blocks, once and for all: with others the records on the disks would not be read.
#[test]
fn the_format_does_not_change() {
    let mut dice = Dice::new(2);
    let mut bytes = vec![];
    for round in 0..240 {
        let (cell, map, _) = block(&mut dice, round % 4);
        assert!(write(&cell, map, &mut bytes));
    }
    let print = bytes.iter().fold(0xCBF2_9CE4_8422_2325_u64, |print, byte| {
        (print ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01B3)
    });
    assert_eq!((bytes.len(), print), (184_748, 1_838_533_127_399_603_014));
}

#[test]
fn each_form_is_found() {
    let mut dice = Dice::new(77);
    let mut seen = [0; 3];
    for round in 0..600 {
        let form = (round % 3) as u8;
        let (cell, map, _) = block(&mut dice, form);
        let mut bytes = vec![];
        assert!(write(&cell, map, &mut bytes));
        // (one that says more may do too: numbers that are all 3 have half bits)
        let found = bytes[0] & 3;
        assert!(found <= form);
        seen[usize::from(found)] += 1;
    }
    assert!(seen.iter().all(|times| *times > 60), "{seen:?}");
}

#[test]
fn every_shape_is_for_the_tiles_that_it_suits() {
    let mut dice = Dice::new(5);
    for shape in 0..SHAPES {
        // the numbers of a group are alike, and those of no two groups beside each other
        let mut cell = Cell::default();
        for tile in 0..TILES {
            fill(&mut cell, tile, shape, |k| {
                let width = [1, 7, 3, 9, 8, 2, 10, 4][k / 8];
                let half = 1 << (width - 1);
                (2 * (half + dice.below(half)) + 1) as i16
            });
        }
        Processor::each(|processor| {
            let mut bytes = vec![];
            assert!(write(&cell, ALL, &mut bytes));
            let lists = Layout::of(&bytes, PLANES).expect("a block").lists;
            assert_eq!(lists[shape], ALL, "shape {shape}, {processor:?}: {lists:?}");
        });
    }
}

#[test]
fn a_sample_without_a_magnitude_is_refused_and_nothing_is_written() {
    // alone, and among others
    for others in [0, 1, 3, 1000] {
        let mut cell = Cell([others; SIDE * SIDE]);
        cell.0[SIDE * 9 + 17] = i16::MIN;
        Processor::each(|processor| {
            let mut bytes = vec![1, 2];
            assert!(!write(&cell, ALL, &mut bytes), "{processor:?}");
            assert_eq!(bytes, [1, 2]);
            // nobody looks at a tile that is not in the map
            assert!(write(&cell, 1, &mut bytes));
        });
    }
}

#[test]
fn a_block_of_no_tile_or_of_zeros_is_a_block() {
    Processor::each(|processor| {
        for map in [0, 1, ALL] {
            let (mut bytes, mut back) = (vec![], Cell([3; SIDE * SIDE]));
            assert!(write(&Cell::default(), map, &mut bytes));
            // its start, the shapes, and two bytes a tile at most: a code, and 8 groups that are not less wide than nothing
            assert!(bytes.len() <= START + 1 + 3 * map.count_ones() as usize);
            assert_eq!(Reader::default().read(&bytes, 1, &mut back), Some(map), "{processor:?}");
            assert!(is_same(&Cell::default(), &back, map, 3));
        }
    });
}

/// What the start of a block, or its length, cannot be: each alone.
#[test]
fn a_start_that_cannot_be_is_refused() {
    let (cell, map, _) = block(&mut Dice::new(9), AS_IS);
    let mut bytes = vec![];
    assert!(write(&cell, map, &mut bytes));
    let with = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut other = bytes.clone();
        change(&mut other);
        other
    };
    let groups = Layout::of(&bytes, PLANES).expect("a block").groups;
    // a form that is none, heads that end after the block, and more bytes than a block or a reader has room for
    let others = [
        with(&|bytes| bytes[0] |= 3),
        with(&|bytes| bytes.truncate(groups - 1)),
        with(&|bytes| bytes.resize(2 * MOST, 0)),
    ];
    // (seen before any tile is read)
    assert!(others.iter().all(|other| Layout::of(other, PLANES).is_none()));
    Processor::each(|processor| {
        let mut reader = Reader::default();
        let mut is_block = |bytes: &[u8], planes: u8| reader.read(bytes, planes, &mut Cell::default()).is_some();
        assert!(is_block(&bytes, PLANES), "{processor:?}");
        for planes in [PLANES + 1, 16, 17, 32, u8::MAX] {
            assert!(!is_block(&bytes, planes), "{planes} planes, {processor:?}");
        }
        for (which, other) in others.iter().enumerate() {
            assert!(!is_block(other, PLANES), "{which}, {processor:?}");
        }
    });
}

/// Reads bytes that may be a block with every processor: they all say what the witness does, and no more than so many bit-planes hold.
/// Whether it is one.
fn read_all(reader: &mut Reader, bytes: &[u8], planes: u8) -> bool {
    let mut expected = Cell([1; SIDE * SIDE]);
    let map = Layout::of(bytes, planes)
        .filter(|layout| witness::read(layout, bytes, &mut expected).is_some())
        .map(|layout| layout.map);
    let samples = Members(map.unwrap_or(0)).flat_map(|tile| (0..8).flat_map(move |number| [(tile, number)]));
    for (tile, number) in samples {
        let row = row(rows(&expected, start_of(tile)), number);
        let largest = row.iter().map(|sample| sample.unsigned_abs()).max();
        assert!(largest < Some(2 << planes), "a sample that no such block has");
    }
    Processor::each(|processor| {
        let mut cell = Cell([1; SIDE * SIDE]);
        assert_eq!(reader.read(bytes, planes, &mut cell), map, "{processor:?} says something else");
        assert!(map.is_none() || cell.0 == expected.0, "{processor:?} reads something else");
    });
    map.is_some()
}

/// A block of one tile full of zeros, whose head says how wide its widest group is and by how much each one is less wide: more than that
/// too, and all the rest is as if this could be. Every top plane is with its group.
fn one_tile(widest: usize, span: usize, less: [usize; 8]) -> Vec<u8> {
    let code = usize::from(CODES[FIRST_FOLLOWS][4 * widest + span - 1]);
    let (length, mut head) = (code >> 12, code as u128 & 0xFFF);
    for (g, less) in less.iter().enumerate() {
        head |= (*less as u128) << (length + span * g);
    }
    let filled = less.iter().filter(|less| **less != widest).count();
    let heads = (length + 8 * span + filled).div_ceil(8);
    let mut bytes = layout::first_bytes(HALF_BITS, 0, heads).to_vec();
    bytes.extend(1_u64.to_le_bytes());
    bytes.push(0);
    bytes.extend(&head.to_le_bytes()[..heads]);
    let numbers = less.iter().map(|less| widest.wrapping_sub(*less) % 16).sum::<usize>();
    bytes.resize(bytes.len() + numbers, 0);
    bytes
}

#[test]
fn a_group_less_wide_than_nothing_is_refused() {
    let mut dice = Dice::new(6);
    let mut reader = Reader::default();
    let mut tried = [0; 2];
    for round in 0..4000 {
        let (widest, span) = (round / 4 % PLANES as usize, 1 + round % 4);
        let mut less = std::array::from_fn(|_| dice.below(1 << span).min(widest));
        assert!(read_all(&mut reader, &one_tile(widest, span, less), PLANES), "{widest} {less:?}");
        // the same, but for one group
        less[dice.below(8)] = dice.below(1 << span);
        let can_be = less.iter().all(|less| *less <= widest);
        assert_eq!(
            read_all(&mut reader, &one_tile(widest, span, less), PLANES),
            can_be,
            "{widest} {less:?}"
        );
        tried[usize::from(can_be)] += 1;
    }
    assert!(tried.iter().all(|times| *times > 500), "{tried:?}");
}

#[test]
fn cut_long_and_damaged_blocks_say_the_same_whatever_the_processor() {
    let mut dice = Dice::new(31);
    let mut reader = Reader::default();
    let mut tried = [0; 2];
    let mut look = |bytes: &[u8], planes: u8| tried[usize::from(read_all(&mut reader, bytes, planes))] += 1;
    for round in 0..1500 {
        let (cell, map, planes) = block(&mut dice, (round % 4) as u8);
        let mut bytes = vec![];
        assert!(write(&cell, map, &mut bytes));
        look(&bytes[..dice.below(bytes.len())], planes);
        let mut other = bytes.clone();
        for _ in 0..1 + dice.below(3) {
            // (half of them in the start and in the heads)
            let most = if dice.one_in(2) { other.len().min(60) } else { other.len() };
            other[dice.below(most)] ^= 1 << dice.below(8);
        }
        look(&other, PLANES);
        look(&other, planes);
        look(&bytes, dice.below(planes.into()) as u8);
        other.push(0);
        look(&other, PLANES);
        // not a block at all, of any length
        let noise: Vec<u8> = (0..dice.below(MOST + 500)).map(|_| dice.bits() as u8).collect();
        look(&noise, PLANES);
    }
    look(&[], PLANES);
    // damaged samples that still make a block, and the others
    assert!(tried[1] > 500 && tried[0] > 5000, "{tried:?}");
}
