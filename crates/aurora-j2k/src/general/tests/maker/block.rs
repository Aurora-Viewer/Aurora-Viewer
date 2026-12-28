//! The coding passes of a block, annex D, in every style and both ways: one sample at a time, one array a notion, plain enough to be held
//! against the text of the standard. What writes a block and what reads one are the same passes, that ask for each decision: one who writes
//! knows the answer, one who reads finds it in the bytes.

use super::arithmetic::{Coder, Contexts, RUN_LENGTH, UNIFORM, first_contexts};
use super::bits::BitWriter;
use crate::witness::arithmetic;
use std::ops::Range;

/// The bits of a style, as the file has them. Some passes go around the arithmetic coder.
pub const BYPASS: u8 = 1;
/// The contexts start again with each pass.
pub const RESET: u8 = 2;
/// Each pass has a segment of its own.
pub const TERMINATE: u8 = 4;
/// Nothing counts of the stripe below.
pub const CAUSAL: u8 = 8;
pub const PREDICTABLE: u8 = 16;
/// Four symbols end each clean-up pass, always the same.
pub const SYMBOLS: u8 = 32;

/// Whether a pass is of bare bits. Passes are numbered from 0, the clean-up of the highest plane, which has no other one.
fn is_bare(style: u8, pass: u32) -> bool {
    style & BYPASS != 0 && pass >= 10 && !pass.is_multiple_of(3)
}

/// Whether a segment ends with a pass, that is not the last one.
fn ends_segment(style: u8, pass: u32) -> bool {
    style & TERMINATE != 0 || is_bare(style, pass) != is_bare(style, pass + 1)
}

/// What a block is, but for its samples.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub width: usize,
    pub height: usize,
    /// 0 the low one, 1 high across, 2 high down, 3 both.
    pub band: u32,
    pub style: u8,
}

/// The decisions of the passes: where they go, or where they come from.
trait Decisions {
    /// One of them. `right`: what it is, for one who writes. Gives what it is.
    fn next(&mut self, context: usize, right: u32) -> u32;
    fn are_bare(&self) -> bool;
}

/// A sample of a block. What is read has 128 planes at most.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Sample {
    /// A bit for each plane, the lowest one first. Those that are not known are zeros.
    pub magnitude: u128,
    /// Planes that it is moved up by, for a region of interest: 0 in what is read.
    pub shift: u32,
    pub is_negative: bool,
    /// The lowest plane that is known, in what is read.
    pub known: u32,
}

/// A bit of a magnitude; that of a plane too high to be read is of no use.
fn bit_at(plane: u32, bit: u32) -> u128 {
    u128::from(bit).checked_shl(plane).unwrap_or(0)
}

/// A block between two decisions. The arrays have a border of one sample, where nothing is ever significant.
struct Passes<'a> {
    shape: Shape,
    /// Samples in a row of the arrays.
    stride: usize,
    /// The samples of the block for one who writes it; else nothing.
    right: Option<&'a [Sample]>,
    /// What was told of them, row after row.
    told: Vec<Sample>,
    /// The sign of each sample that is significant, 1 or -1; 0 for the others.
    signs: Vec<i8>,
    /// Coded in the propagation pass of the plane.
    is_visited: Vec<bool>,
    is_refined: Vec<bool>,
}

/// A sample: its place in the arrays, its number in the block, and whether what is below it counts.
#[derive(Clone, Copy)]
struct Place {
    at: usize,
    number: usize,
    sees_below: bool,
}

impl<'a> Passes<'a> {
    fn new(shape: Shape, right: Option<&'a [Sample]>) -> Passes<'a> {
        let stride = shape.width + 2;
        let places = stride * (shape.height + 2);
        Passes {
            shape,
            stride,
            right,
            told: vec![Sample::default(); shape.width * shape.height],
            signs: vec![0; places],
            is_visited: vec![false; places],
            is_refined: vec![false; places],
        }
    }

    fn place(&self, column: usize, row: usize) -> Place {
        Place {
            at: (row + 1) * self.stride + column + 1,
            number: row * self.shape.width + column,
            sees_below: self.shape.style & CAUSAL == 0 || row % 4 != 3,
        }
    }

    /// The columns of each stripe of four rows, in the order of every pass.
    fn columns(&self) -> impl Iterator<Item = (usize, Range<usize>)> + use<> {
        let Shape { width, height, .. } = self.shape;
        (0..height)
            .step_by(4)
            .flat_map(move |top| (0..width).map(move |column| (column, top..height.min(top + 4))))
    }

    /// The bit of a sample in a plane, as far as it is known here.
    fn right(&self, place: Place, plane: u32) -> u32 {
        let sample = self.right.map(|right| right[place.number]).unwrap_or_default();
        let own = plane
            .checked_sub(sample.shift)
            .and_then(|plane| sample.magnitude.checked_shr(plane));
        own.map_or(0, |bits| (bits & 1) as u32)
    }

    /// How many of its neighbours are significant: across, up and down, at the corners.
    fn neighbours(&self, Place { at, sees_below, .. }: Place) -> (u32, u32, u32) {
        let is = |at: usize| u32::from(self.signs[at] != 0);
        let is_below = |at: usize| if sees_below { is(at) } else { 0 };
        let (above, below) = (at - self.stride, at + self.stride);
        (
            is(at - 1) + is(at + 1),
            is(above) + is_below(below),
            is(above - 1) + is(above + 1) + is_below(below - 1) + is_below(below + 1),
        )
    }

    /// Table D.1: the context that tells whether a sample becomes significant.
    fn zero_context(&self, place: Place) -> usize {
        let (across, down, corners) = self.neighbours(place);
        let sides = (across + down).min(2) as usize;
        match (self.shape.band, corners) {
            (3, 0) => sides,
            (3, 1) => 3 + sides,
            (3, 2) => 6 + sides.min(1),
            (3, _) => 8,
            _ => {
                // the band that is high across has its axes exchanged
                let (first, second) = if self.shape.band == 1 { (down, across) } else { (across, down) };
                match (first, second) {
                    (2, _) => 8,
                    (1, 1..) => 7,
                    (1, 0) => 5 + corners.min(1) as usize,
                    (_, 0) => corners.min(2) as usize,
                    (_, second) => 2 + second as usize,
                }
            }
        }
    }

    /// Tables D.2 and D.3: the context of a sign, and the bit that turns it over.
    fn sign_context(&self, Place { at, sees_below, .. }: Place) -> (usize, u32) {
        let sign = |at: usize| i32::from(self.signs[at]);
        let below = if sees_below { sign(at + self.stride) } else { 0 };
        let across = (sign(at - 1) + sign(at + 1)).signum();
        let down = (sign(at - self.stride) + below).signum();
        // two signs that are opposite make the same context turned over
        let is_turned = across < 0 || (across == 0 && down < 0);
        let context = match (across.abs(), if is_turned { -down } else { down }) {
            (0, down) => 9 + down,
            (_, down) => 12 + down,
        };
        (context as usize, is_turned.into())
    }

    /// A sample that becomes significant in a plane tells its sign.
    fn sign(&mut self, place: Place, plane: u32, decisions: &mut dyn Decisions) {
        let right = self.right.is_some_and(|right| right[place.number].is_negative);
        let (context, turn) = self.sign_context(place);
        // (the sign is as it is without the coder)
        let turn = if decisions.are_bare() { 0 } else { turn };
        let is_negative = decisions.next(context, u32::from(right) ^ turn) ^ turn == 1;
        self.signs[place.at] = if is_negative { -1 } else { 1 };
        self.told[place.number] = Sample {
            magnitude: bit_at(plane, 1),
            shift: 0,
            is_negative,
            known: plane,
        };
    }

    fn significance(&mut self, place: Place, plane: u32, decisions: &mut dyn Decisions) {
        if decisions.next(self.zero_context(place), self.right(place, plane)) == 1 {
            self.sign(place, plane, decisions);
        }
    }

    /// The first pass of a plane: the samples that have a significant neighbour.
    fn propagation(&mut self, plane: u32, decisions: &mut dyn Decisions) {
        self.is_visited.fill(false);
        for (column, rows) in self.columns() {
            for row in rows {
                let place = self.place(column, row);
                if self.signs[place.at] == 0 && self.neighbours(place) != (0, 0, 0) {
                    self.is_visited[place.at] = true;
                    self.significance(place, plane, decisions);
                }
            }
        }
    }

    /// The second one: those that were significant before this plane.
    fn refinement(&mut self, plane: u32, decisions: &mut dyn Decisions) {
        for (column, rows) in self.columns() {
            for row in rows {
                let place = self.place(column, row);
                if self.signs[place.at] != 0 && !self.is_visited[place.at] {
                    let is_first = !std::mem::replace(&mut self.is_refined[place.at], true);
                    let context = match self.neighbours(place) {
                        _ if !is_first => 16,
                        (0, 0, 0) => 14,
                        _ => 15,
                    };
                    let bit = decisions.next(context, self.right(place, plane));
                    let sample = &mut self.told[place.number];
                    (sample.magnitude, sample.known) = (sample.magnitude | bit_at(plane, bit), plane);
                }
            }
        }
    }

    /// The last one: all the others.
    fn clean_up(&mut self, plane: u32, decisions: &mut dyn Decisions) {
        let is_left = |passes: &Self, place: Place| passes.signs[place.at] == 0 && !passes.is_visited[place.at];
        for (column, mut rows) in self.columns() {
            let is_quiet = |row: usize| {
                let place = self.place(column, row);
                is_left(self, place) && self.neighbours(place) == (0, 0, 0)
            };
            if rows.len() == 4 && rows.clone().all(is_quiet) {
                // one decision for the four of them, then which one is the first to become significant
                let first = rows.clone().position(|row| self.right(self.place(column, row), plane) == 1);
                if decisions.next(RUN_LENGTH, first.is_some().into()) == 0 {
                    continue;
                }
                let first = first.unwrap_or(0) as u32;
                let first = decisions.next(UNIFORM, first >> 1) << 1 | decisions.next(UNIFORM, first & 1);
                self.sign(self.place(column, rows.start + first as usize), plane, decisions);
                rows.start += first as usize + 1;
            }
            for row in rows {
                let place = self.place(column, row);
                if is_left(self, place) {
                    self.significance(place, plane, decisions);
                }
            }
        }
        // (they were left for the next plane as well, which has no visit yet)
        self.is_visited.fill(false);
    }

    /// Pass `number` of a block of `planes` planes; false when the symbols at its end are not what they must be.
    fn pass(&mut self, number: u32, planes: u32, decisions: &mut dyn Decisions) -> bool {
        let plane = planes - 1 - number.div_ceil(3);
        match number % 3 {
            0 => self.clean_up(plane, decisions),
            1 => self.propagation(plane, decisions),
            _ => self.refinement(plane, decisions),
        }
        if self.shape.style & SYMBOLS == 0 || !number.is_multiple_of(3) {
            return true;
        }
        let symbols = [1, 0, 1, 0];
        symbols.map(|symbol| decisions.next(UNIFORM, symbol)) == symbols
    }
}

/// A codeword segment.
#[derive(Clone, Debug)]
pub struct Segment {
    pub bytes: Vec<u8>,
    /// How many of them its first 1, 2, .. passes need.
    pub needed: Vec<usize>,
}

/// A segment while it is written.
enum Writer {
    Coder(Coder),
    Bits(BitWriter),
}

struct Writing {
    writer: Writer,
    contexts: Contexts,
}

impl Decisions for Writing {
    fn next(&mut self, context: usize, right: u32) -> u32 {
        match &mut self.writer {
            Writer::Coder(coder) => coder.decision(&mut self.contexts[context], right),
            Writer::Bits(bits) => bits.put(right),
        }
        right
    }

    fn are_bare(&self) -> bool {
        matches!(self.writer, Writer::Bits(_))
    }
}

impl Writer {
    fn for_pass(style: u8, pass: u32) -> Writer {
        if is_bare(style, pass) {
            Writer::Bits(BitWriter::default())
        } else {
            Writer::Coder(Coder::new())
        }
    }

    fn bytes_needed(&self) -> usize {
        match self {
            Writer::Coder(coder) => coder.bytes_needed(),
            Writer::Bits(bits) => bits.bytes_used(),
        }
    }

    fn end(self, is_predictable: bool) -> Vec<u8> {
        match self {
            Writer::Coder(coder) => coder.end(is_predictable),
            Writer::Bits(bits) => bits.end_segment(),
        }
    }
}

/// The planes of a block, and its segments: all its passes.
pub fn write(shape: Shape, samples: &[Sample]) -> (u32, Vec<Segment>) {
    let has_bits = samples.iter().filter(|sample| sample.magnitude != 0);
    let planes = has_bits
        .map(|sample| u128::BITS - sample.magnitude.leading_zeros() + sample.shift)
        .max();
    let planes = planes.unwrap_or(0);
    let mut passes = Passes::new(shape, Some(samples));
    let mut writing = Writing {
        writer: Writer::for_pass(shape.style, 0),
        contexts: first_contexts(),
    };
    let (mut segments, mut needed) = (vec![], vec![]);
    let count = (3 * planes).saturating_sub(2);
    for number in 0..count {
        passes.pass(number, planes, &mut writing);
        needed.push(writing.writer.bytes_needed());
        if shape.style & RESET != 0 {
            writing.contexts = first_contexts();
        }
        if number + 1 == count || ends_segment(shape.style, number) {
            let writer = std::mem::replace(&mut writing.writer, Writer::for_pass(shape.style, number + 1));
            let bytes = writer.end(shape.style & PREDICTABLE != 0);
            let mut needed = std::mem::take(&mut needed);
            needed.iter_mut().for_each(|needed| *needed = bytes.len().min(*needed));
            if let Some(last) = needed.last_mut() {
                *last = bytes.len();
            }
            segments.push(Segment { bytes, needed });
        }
    }
    (planes, segments)
}

/// A segment while it is read. Past its end there are only ones.
enum Reading<'a> {
    Coder(arithmetic::Decoder<'a>),
    Bits(std::vec::IntoIter<u32>),
}

/// The bits of a segment that goes around the coder: the high one of a byte is not one of them after eight ones.
fn bare_bits(bytes: &[u8]) -> Vec<u32> {
    let after_ones = |at: usize| at > 0 && bytes[at - 1] == 0xFF;
    let of_byte = |(at, &byte): (usize, &u8)| (u32::from(after_ones(at))..8).map(move |place| u32::from(byte) >> (7 - place) & 1);
    bytes.iter().enumerate().flat_map(of_byte).collect()
}

impl Decisions for Reading<'_> {
    fn next(&mut self, context: usize, _: u32) -> u32 {
        match self {
            Reading::Coder(coder) => coder.decision(context),
            Reading::Bits(bits) => bits.next().unwrap_or(1),
        }
    }

    fn are_bare(&self) -> bool {
        matches!(self, Reading::Bits(_))
    }
}

/// The samples that segments tell, each given with its number of passes; and whether they make sense. The first plane whose symbols are
/// wrong ends the block, and is not told; so does a pass more than the block has planes for.
pub fn read(shape: Shape, planes: u32, segments: &[(&[u8], u32)]) -> (Vec<Sample>, bool) {
    let mut passes = Passes::new(shape, None);
    let first_contexts = arithmetic::Decoder::new(&[]).contexts;
    let mut contexts = first_contexts;
    let mut before_plane = passes.told.clone();
    let mut number = 0;
    for &(bytes, count) in segments {
        let mut reading = if is_bare(shape.style, number) {
            Reading::Bits(bare_bits(bytes).into_iter())
        } else {
            let mut coder = arithmetic::Decoder::new(bytes);
            coder.contexts = contexts;
            Reading::Coder(coder)
        };
        for _ in 0..count {
            if number >= (3 * planes).saturating_sub(2) {
                return (passes.told, false);
            }
            if number % 3 == 1 {
                before_plane.clone_from(&passes.told);
            }
            if !passes.pass(number, planes, &mut reading) {
                return (before_plane, false);
            }
            if let (Reading::Coder(coder), true) = (&mut reading, shape.style & RESET != 0) {
                coder.contexts = first_contexts;
            }
            number += 1;
        }
        if let Reading::Coder(coder) = reading {
            contexts = coder.contexts;
        }
    }
    (passes.told, true)
}
