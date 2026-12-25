//! Blocks that are made up, and one thing changed at a time: each of them is enough for a picture to be of several colours. (Through whole
//! files nothing of this shows: the strips give the same picture to a level, whatever is asked of them by mistake.)

use super::*;
use crate::block::Cell;
use crate::file::tests::read_in;
use crate::file::tests::writer::{Block as Written, Header, write};
use crate::witness::blocks::Dice;

/// Four components, steps of one grey level, and a coarsest band of three blocks by two, the last ones smaller.
fn header() -> Header {
    Header {
        width: 300,
        height: 190,
        components: 4,
        levels: 1,
        layers: 1,
        is_by_resolution: false,
        lossless: false,
        has_colour_transform: false,
        guard_bits: 2,
        steps: vec![(8, 0), (9, 0), (9, 0), (10, 0)],
        is_derived: false,
        is_terse: false,
    }
}

/// The texture whose file has something in the blocks that `is_there` says.
fn texture(header: &Header, is_there: impl Fn(&Written) -> bool) -> Texture {
    let mut blocks = header.blocks();
    for block in blocks.iter_mut().filter(|block| is_there(block)) {
        (block.planes, block.layers[0]) = (4, (1, vec![0]));
    }
    let mut texture = Texture::default();
    let bytes = write(header, &blocks, &mut Dice::new(1)).bytes;
    read_in(&mut texture, &bytes, 0).expect("a file that is taken");
    texture
}

/// What a machine gives for the blocks of a texture.
struct Made {
    cells: Vec<Cell>,
    maps: Vec<u64>,
}

const RUBBISH: i16 = 0x7A7A;

impl Made {
    /// The value of its component all over each block, and rubbish past its edges.
    fn new(texture: &Texture, values: [i16; 4]) -> Made {
        let (mut cells, mut maps) = (Vec::new(), Vec::new());
        for block in texture.blocks() {
            let (width, height) = (usize::from(block.width), usize::from(block.height));
            let (mut cell, mut map) = (Cell([RUBBISH; SIDE * SIDE]), 0);
            for (y, x) in (0..height).flat_map(|y| (0..width).map(move |x| (y, x))) {
                cell.0[y * SIDE + x] = values[usize::from(block.component)];
                map |= 1 << (y / 8 * 8 + x / 8);
            }
            cells.push(cell);
            maps.push(map);
        }
        Made { cells, maps }
    }

    fn colour(&mut self, texture: &Texture) -> Option<[u8; 4]> {
        let decoded = |(cell, &map): (&mut Cell, &u64)| Decoded {
            // a block of zeros may have no cell
            cell: if map == 0 { std::ptr::null_mut() } else { cell },
            map,
        };
        let decoded: Vec<Decoded> = self.cells.iter_mut().zip(&self.maps).map(decoded).collect();
        // SAFETY: an entry for each block, and its cell where the map is not 0.
        unsafe { texture.one_colour(&decoded) }
    }
}

#[test]
fn whatever_differs_is_seen_wherever_it_is() {
    let header = header();
    let whole = texture(&header, |block| block.band.resolution == 0);
    assert!(whole.may_be_of_one_colour() && whole.blocks().len() == 4 * 6);
    // in halves of a grey level
    let (values, colour) = ([4, -2, 0, 6], Some([130, 127, 128, 131]));
    assert_eq!(Made::new(&whole, values).colour(&whole), colour);
    for (n, block) in whole.blocks().iter().enumerate() {
        let name = format!("component {}, row {}, column {}", block.component, block.row, block.column);
        let (last_row, last_column) = (usize::from(block.height) - 1, usize::from(block.width) - 1);

        // its last sample, or all of them, by as little as there is
        let last = last_row * SIDE + last_column;
        for samples in [last..last + 1, 0..SIDE * SIDE] {
            let mut made = Made::new(&whole, values);
            made.cells[n].0[samples].iter_mut().for_each(|sample| *sample += 1);
            assert_eq!(made.colour(&whole), None, "{name}: other samples");
        }

        // what is not there is zero: it only goes with a component that is
        let of_zeros = if values[usize::from(block.component)] == 0 { colour } else { None };
        for square in [0, last_row / 8 * 8 + last_column / 8] {
            let mut made = Made::new(&whole, values);
            made.maps[n] &= !(1 << square);
            for row in 0..8 {
                made.cells[n].0[(square / 8 * 8 + row) * SIDE + square % 8 * 8..][..8].fill(RUBBISH);
            }
            assert_eq!(made.colour(&whole), of_zeros, "{name}: square {square} was not written");
        }
        let mut made = Made::new(&whole, values);
        made.maps[n] = 0;
        assert_eq!(made.colour(&whole), of_zeros, "{name}: a block of zeros");
        let place = |block: &Written| (block.component, block.row, block.column);
        let own = (block.component.into(), block.row.into(), block.column.into());
        let without = texture(&header, |block| block.band.resolution == 0 && place(block) != own);
        assert!(without.may_be_of_one_colour());
        assert_eq!(Made::new(&without, values).colour(&without), of_zeros, "{name}: not in the file");
    }
    // a detail, in a block as short as the others
    let detailed = texture(&header, |block| {
        block.band.resolution == 0 || (block.component, block.row) == (3, 0)
    });
    assert!(!detailed.may_be_of_one_colour());
}

/// Halfway, to the even side: neither above nor below is favoured. The colours of the 5/3 are whole numbers, and its green is rounded down.
#[test]
fn a_colour_is_rounded_once() {
    let mut header = header();
    let colour = |header: &Header, values: [i16; 4]| {
        let texture = texture(header, |block| block.band.resolution == 0);
        Made::new(&texture, values).colour(&texture)
    };
    assert_eq!(colour(&header, [5, 7, -1, -3]), Some([130, 132, 128, 126]));
    assert_eq!(colour(&header, [254, 256, -256, -1000]), Some([255, 255, 0, 0]));
    (header.lossless, header.has_colour_transform) = (true, true);
    // samples of 10, 3 and 2, then of 10, -3 and -2: the green is 10 - 5 / 4, then 10 + 5 / 4
    assert_eq!(colour(&header, [20, 6, 4, 8]), Some([128 + 11, 128 + 9, 128 + 12, 128 + 4]));
    assert_eq!(colour(&header, [20, -6, -4, 8]), Some([128 + 10, 128 + 12, 128 + 9, 128 + 4]));
}
