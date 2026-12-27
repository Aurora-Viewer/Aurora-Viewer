//! A made-up picture, and every way to make it: by the loops of each processor, in every order of the strips.

use super::model::{LARGEST, LAST, Picture, Samples};
use crate::bands::layout::Shape;
use crate::bands::lifting::lag;
use crate::bands::strips::LEAD;
use crate::bands::{Alpha, Decoded, LEVELS_BY_STRIP, Layout, Mip, Readers, StripMaker, band_of, finish};
use crate::block::{Cell, SIDE};
use crate::processor::Processor;
use crate::witness::blocks::Dice;

/// Two makers for each kind of processor that this one is too: as it is, and with 32 bits everywhere. The best one first.
pub fn makers() -> Vec<StripMaker> {
    let mut makers = vec![];
    Processor::each(|_| makers.extend([StripMaker::always_wide(), StripMaker::default()]));
    makers.reverse();
    makers
}

/// The orders that strips are made in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// With [`StripMaker::next`]; the others with [`StripMaker::alone`].
    Next,
    FromTheLastOne,
    FromTheFirstOne,
    /// From one in the middle, then from the first one on; the alphas taken strip by strip.
    InTwoRuns,
    /// The same, but most strips read their blocks themselves.
    Reading,
}

const ORDERS: [Order; 5] = [
    Order::Next,
    Order::FromTheLastOne,
    Order::FromTheFirstOne,
    Order::InTwoRuns,
    Order::Reading,
];

/// What a strip gets for a block that it is not told to read.
const TRAP: Decoded = Decoded {
    cell: std::ptr::null_mut(),
    map: !0,
};

/// A picture, as every maker is to make it.
pub struct Trial {
    pub name: String,
    pub pixels: Vec<u8>,
    pub layout: Layout,
    pub cells: Vec<Cell>,
    maps: Vec<u64>,
    /// Some samples are too large for the loops. That is what the maker says, and nothing else.
    is_past: bool,
    /// No coefficient is near what the loops take: one is judged by its bit-planes, and the maker may then say that the picture is too much
    /// when it is not.
    is_within: bool,
    /// The same picture at a smaller size, from the same blocks, may be too much though it is not.
    is_past_when_halved: bool,
}

impl Trial {
    /// Of a picture of any kind, with coefficients up to `most`.
    pub fn new(dice: &mut Dice, size: [usize; 2], levels: usize, most: i64) -> Trial {
        let picture = Picture::new(dice, size, levels, most);
        Trial::of(&picture, &format!("up to {most}"), dice)
    }

    pub fn of(picture: &Picture, kind: &str, dice: &mut Dice) -> Trial {
        let Shape {
            width,
            height,
            levels,
            components,
            has_colour_transform,
            lossless,
            ..
        } = picture.shape;
        let samples: Vec<Samples> = (0..components).map(|component| picture.samples(component)).collect();
        let limits = if has_colour_transform {
            LARGEST[usize::from(lossless)]
        } else {
            [LAST; 4]
        };
        let is_past = samples
            .iter()
            .zip(limits)
            .any(|(samples, limit)| samples.largest_between > LAST || samples.largest() > limit);
        // the bit-planes of a coefficient may say twice what it is
        let is_within = samples.iter().all(|samples| 2 * samples.largest_coefficient + 1000 < 1 << 17);
        let mut layout = Layout::default();
        let (cells, maps) = picture.blocks(&mut layout, dice);
        // the colours get what is between two levels here, or the coarsest band alone, whose blocks are judged by their bit-planes
        let is_past_when_halved = (0..components).filter(|_| levels > 0).any(|component| {
            let (scale, limit) = (picture.scale(component, 0, 1.0), limits[component]);
            let coarsest = layout.place_of(component, 0, 0, 0)..layout.place_of(component, 1, 0, 0);
            let mut blocks = coarsest.filter_map(|place| layout.content(place).get());
            samples[component].largest_between > limit || blocks.any(|(_, planes)| i64::from(scale.most(planes)) > limit)
        });
        Trial {
            name: format!(
                "{width} x {height}, {levels} levels, {components} components, colours {has_colour_transform}, lossless {lossless}, {kind}"
            ),
            pixels: picture.pixels(&samples),
            is_past,
            is_within,
            is_past_when_halved,
            layout,
            cells,
            maps,
        }
    }

    /// Tells of every silent square that it is one: some of them were said to hold something, as a decoder may.
    pub fn tell_all_silence(&mut self) {
        for (cell, map) in self.cells.iter_mut().zip(&mut self.maps) {
            for square in 0..64 {
                let first = square / 8 * 8 * SIDE + square % 8 * 8;
                let rows = (0..8).map(|row| first + row * SIDE);
                if rows.clone().all(|at| cell.0[at..][..8] == [0; 8]) {
                    *map &= !(1 << square);
                    rows.for_each(|at| cell.0[at..][..8].fill(0x7A7A));
                }
            }
        }
    }

    /// The blocks that a strip reads, and traps in the place of the others.
    pub fn blocks_of(&self, strip: usize, is_alone: bool) -> Vec<Decoded> {
        let mut blocks = vec![TRAP; self.cells.len()];
        for (place, block) in blocks.iter_mut().enumerate() {
            let readers = readers_of_place(&self.layout, place);
            let [first, last] = if is_alone { readers.alone } else { readers.in_order };
            if (first..=last).contains(&(strip as u16)) {
                *block = Decoded {
                    cell: std::ptr::from_ref(&self.cells[place]).cast_mut(),
                    map: self.maps[place],
                };
            }
        }
        blocks
    }

    /// Makes the picture, with what is said of its alphas.
    fn make(&self, maker: &mut StripMaker, order: Order, dice: &mut Dice) -> (Vec<u8>, Option<Alpha>) {
        let layout = &self.layout;
        let strips = layout.strips().len();
        // (all the same, they would be the mips of each other: rows made again from what is not there yet would not show)
        let mut out: Vec<u8> = (0..layout.size()).map(|at| (at % 251) as u8).collect();
        let mut alphas: Option<Alpha> = None;
        let is_in_two_runs = matches!(order, Order::InTwoRuns | Order::Reading);
        let first = if is_in_two_runs { dice.below(strips) } else { 0 };
        // cells that are only lent: they hold something else after the call
        let mut lent = vec![Cell::default(); if order == Order::Reading { self.cells.len() } else { 0 }];
        maker.start(layout);
        for n in 0..strips {
            let strip = if order == Order::FromTheLastOne {
                strips - 1 - n
            } else {
                (first + n) % strips
            };
            let mut blocks = self.blocks_of(strip, order != Order::Next);
            let before = out.clone();
            if order == Order::Next {
                // SAFETY: the blocks that `readers` tells, and a buffer of `size` bytes.
                unsafe { maker.next(layout, strip, &blocks, out.as_mut_ptr()) }
            } else if order == Order::Reading && !dice.one_in(4) {
                // SAFETY: as above.
                unsafe { maker.alone_reading(layout, strip, &mut |block, cell| copy(&blocks[block], cell), out.as_mut_ptr()) }
            } else {
                for (block, cell) in blocks.iter_mut().zip(&mut lent).filter(|(block, _)| !block.cell.is_null()) {
                    copy(block, cell);
                    block.cell = cell;
                }
                // SAFETY: as above.
                unsafe { maker.alone(layout, strip, &blocks, out.as_mut_ptr()) }
                lent.iter_mut().for_each(|cell| cell.0.fill(0x7A7A));
            }
            // (in order it goes further: up to the last row that is known by then)
            let ahead = if order == Order::Next {
                LEAD - lag(layout.is_lossless())
            } else {
                0
            };
            let end = layout.rows(strip, 0).end + ahead;
            for (number, level) in layout.levels().iter().enumerate() {
                let mut rows = layout.rows(strip, number);
                if number < LEVELS_BY_STRIP {
                    rows.end = rows.end.max((end >> number).min(level.height));
                }
                let row = |row: usize| level.start + 4 * level.width * row;
                let around = [level.start..row(rows.start), row(rows.end)..level.start + level.bytes()];
                assert!(
                    around.iter().all(|around| before[around.clone()] == out[around.clone()]),
                    "{}: strip {strip} writes elsewhere than in its rows of level {number}",
                    self.name
                );
            }
            if is_in_two_runs {
                alphas = maker.take_alpha().map(|alpha| alphas.map_or(alpha, |sum| sum + alpha));
            }
        }
        // SAFETY: as above.
        unsafe { finish(layout, out.as_mut_ptr()) }
        (out, if is_in_two_runs { alphas } else { maker.alpha() })
    }

    /// By every maker, in every order. Gives how many times the picture was made, and how many times it was said to be too much.
    pub fn check(&self, makers: &mut [StripMaker], dice: &mut Dice) -> [usize; 2] {
        let Trial { name, pixels, layout, .. } = self;
        let alphas = || pixels.iter().skip(3).step_by(4);
        let right_alpha = layout.has_alpha().then(|| Alpha {
            clear: alphas().filter(|&&alpha| alpha < 250).count(),
            partial: alphas().filter(|&&alpha| (13..=242).contains(&alpha)).count(),
            texels: pixels.len() / 4,
            full: alphas().all(|&alpha| alpha == 255),
        });
        let (mut told, mut first): ([usize; 2], Option<Vec<u8>>) = ([0; 2], None);
        for (n, maker) in makers.iter_mut().enumerate() {
            for order in ORDERS {
                let (out, alpha) = self.make(maker, order, dice);
                let who = format!("{name}: maker {n}, {order:?}");
                assert!(!self.is_past || maker.is_beyond(), "{who}: wrong, and not told");
                assert!(self.is_past || !self.is_within || !maker.is_beyond(), "{who}: a false alarm");
                told[usize::from(maker.is_beyond())] += 1;
                if maker.is_beyond() {
                    continue;
                }
                assert_eq!(maker.is_beyond_when_halved(), self.is_past_when_halved, "{who}: at a smaller size");
                if let Some(wrong) = (0..pixels.len() / 4).find(|at| out[4 * at..][..4] != pixels[4 * at..][..4]) {
                    let (made, right) = (&out[4 * wrong..][..4], &pixels[4 * wrong..][..4]);
                    let width = layout.width();
                    panic!("{who}: {made:?} at ({}, {}), not {right:?}", wrong % width, wrong / width);
                }
                assert_eq!(alpha, right_alpha, "{who}");
                match &first {
                    None => {
                        check_mips(&who, layout.levels(), &out);
                        first = Some(out);
                    }
                    Some(first) => assert!(*first == out, "{who}: other mips"),
                }
            }
        }
        told
    }
}

/// Puts the samples of a block in another cell, but for the squares that are not in its map: there the cell keeps what it had.
pub fn copy(block: &Decoded, cell: &mut Cell) -> Option<u64> {
    assert!(!block.cell.is_null(), "a block that this strip does not read");
    for square in (0..64).filter(|square| block.map >> square & 1 == 1) {
        for row in 0..8 {
            let at = (square / 8 * 8 + row) * SIDE + square % 8 * 8;
            // SAFETY: a cell of the trial.
            cell.0[at..][..8].copy_from_slice(unsafe { &(&(*block.cell).0)[at..][..8] });
        }
    }
    Some(block.map)
}

/// The strips that read the block of a place.
fn readers_of_place(layout: &Layout, place: usize) -> Readers {
    let blocks = layout.place_of(1, 0, 0, 0);
    let is_there = |number: usize| {
        let first = layout.place_of(0, number, 0, 0);
        (first..first + layout.bands[number].across * layout.bands[number].down).contains(&(place % blocks))
    };
    let number = (0..layout.bands.len())
        .find(|&number| is_there(number))
        .expect("a place is in a band");
    let row = (place % blocks - layout.place_of(0, number, 0, 0)) / layout.bands[number].across;
    layout.readers_of_row(band_of(number).0, row)
}

/// Each level is made of means of the one before it.
fn check_mips(who: &str, levels: &[Mip], picture: &[u8]) {
    for two in levels.windows(2) {
        let [from, to] = [two[0], two[1]];
        for (row, column) in (0..to.height).flat_map(|row| (0..to.width).map(move |column| (row, column))) {
            for byte in 0..4 {
                let at = |column: usize, row: usize| {
                    let place = row.min(from.height - 1) * from.width + column.min(from.width - 1);
                    u32::from(picture[from.start + 4 * place + byte])
                };
                let (x, y) = (2 * column, 2 * row);
                let mean = (at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1) + 2) / 4;
                let made = picture[to.start + 4 * (row * to.width + column) + byte];
                assert_eq!(
                    u32::from(made),
                    mean,
                    "{who}: ({column}, {row}) of the mip of {} x {}",
                    to.width,
                    to.height
                );
            }
        }
    }
}
