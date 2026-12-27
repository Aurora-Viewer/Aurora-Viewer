//! The block decoder of the standard, step by step: slow, and plain enough to be held against the text of ISO/IEC 15444-1. The tests of
//! every block machine compare with it.
//!
//! One array a notion, one sample at a time: the arithmetic coder of annex C is in [`arithmetic`], the coding passes of annex D are below.
//! The same passes also run the other way round ([`encode`]), to make true blocks out of made-up samples. [`blocks`] has blocks of every
//! kind, true or not, and [`trials`] what every machine is asked to do with them. It can also stop anywhere in a block ([`begin`]), for a
//! machine to go on from there. Nothing here comes from the machines, not even a table: a mistake would have to be made twice to go unseen.
//!
//! It was held itself against the block decoder that Aurora used until then, on 220,251 blocks of real textures (December 2026).

pub mod arithmetic;
pub mod blocks;
mod tests;
pub mod trials;

use crate::block::{Cell, SIDE};
use arithmetic::{Decoder, Encoder, RUN_LENGTH, UNIFORM};
use blocks::Block;

/// The arrays have a border of one sample, where nothing is ever significant: the neighbours of a sample are always there.
const STRIDE: usize = SIDE + 2;
const PLACES: usize = STRIDE * STRIDE;

/// Where the sample of column `x` and row `y` is in the arrays.
pub fn place(x: usize, y: usize) -> usize {
    (y + 1) * STRIDE + x + 1
}

/// What decides which decisions a block has.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub w: usize,
    pub h: usize,
    /// 0 LL, 1 HL, 2 LH, 3 HH.
    pub band: u8,
    pub planes: u32,
    pub passes: u32,
}

/// The samples of a block as the passes have made them so far, and the state variables of D.3. An array starts at `place(0, 0)`.
#[derive(Clone)]
pub struct Samples {
    /// The bits of the magnitude that are known, in quantiser steps, and the plane of the last of them.
    pub magnitude: Vec<u32>,
    pub known: Vec<u32>,
    pub negative: Vec<u32>,
    pub significant: Vec<u32>,
    /// Coded in the significance propagation pass of the plane under way.
    pub visited: Vec<bool>,
    /// Has had a refinement.
    pub refined: Vec<bool>,
}

impl Samples {
    pub fn none() -> Self {
        Samples {
            magnitude: vec![0; PLACES],
            known: vec![0; PLACES],
            negative: vec![0; PLACES],
            significant: vec![0; PLACES],
            visited: vec![false; PLACES],
            refined: vec![false; PLACES],
        }
    }

    /// How many of its neighbours across, up and down, and at the corners are significant.
    fn neighbours(&self, i: usize) -> (u32, u32, u32) {
        let s = &self.significant;
        (
            s[i - 1] + s[i + 1],
            s[i - STRIDE] + s[i + STRIDE],
            s[i - STRIDE - 1] + s[i - STRIDE + 1] + s[i + STRIDE - 1] + s[i + STRIDE + 1],
        )
    }

    /// Table D.1: the context that tells whether a sample becomes significant.
    fn zero_context(&self, i: usize, band: u8) -> usize {
        let (h, v, d) = self.neighbours(i);
        match (band, h, v, d) {
            (3, _, _, 3..) => 8,
            (3, _, _, 2) => {
                if h + v > 0 {
                    7
                } else {
                    6
                }
            }
            (3, _, _, 1) => 3 + (h + v).min(2) as usize,
            (3, _, _, 0) => (h + v).min(2) as usize,
            // LL and LH as they are, HL with its axes exchanged
            _ => match (if band == 1 { (v, h) } else { (h, v) }, d) {
                ((2, _), _) => 8,
                ((1, 1..), _) => 7,
                ((1, 0), 1..) => 6,
                ((1, 0), 0) => 5,
                ((_, 2), _) => 4,
                ((_, 1), _) => 3,
                (_, d) => d.min(2) as usize,
            },
        }
    }

    /// Tables D.2 and D.3: the context of the sign of a sample, and the bit that it is exclusive-ored with.
    fn sign_context(&self, i: usize) -> (usize, u32) {
        let side = |j: usize| self.significant[j] as i32 * (1 - 2 * self.negative[j] as i32);
        let h = (side(i - 1) + side(i + 1)).clamp(-1, 1);
        let v = (side(i - STRIDE) + side(i + STRIDE)).clamp(-1, 1);
        match (h, v) {
            (1, 1) => (13, 0),
            (1, 0) => (12, 0),
            (1, _) => (11, 0),
            (0, 1) => (10, 0),
            (0, 0) => (9, 0),
            (0, _) => (10, 1),
            (_, 1) => (11, 1),
            (_, 0) => (12, 1),
            _ => (13, 1),
        }
    }

    /// Table D.4: the context of the next bit of a significant sample.
    fn refinement_context(&self, i: usize) -> usize {
        match (self.refined[i], self.neighbours(i)) {
            (true, _) => 16,
            (false, (0, 0, 0)) => 14,
            _ => 15,
        }
    }
}

/// A coding pass under way.
struct Passes<'a> {
    shape: Shape,
    plane: u32,
    /// How many columns, in the order of the scan, the pass goes through.
    limit: usize,
    /// What an encoder knows of the block. A decoder has zeros, and never looks at them.
    truth: &'a Samples,
    /// The arithmetic coder: takes a context and the true bit; gives the bit that was coded, which is what a decoder is after.
    coder: &'a mut dyn FnMut(usize, u32) -> u32,
    samples: Samples,
}

impl Passes<'_> {
    /// The columns of the block in the order of figure D.1, stripe after stripe: up to four samples each, from top to bottom.
    fn columns(&self) -> impl Iterator<Item = std::ops::Range<usize>> + use<> {
        let Shape { w, h, .. } = self.shape;
        (0..h)
            .step_by(4)
            .flat_map(move |top| (0..w).map(move |x| place(x, top)..place(x, (top + 4).min(h))))
            .take(self.limit)
    }

    fn true_bit(&self, i: usize) -> u32 {
        self.truth.magnitude[i] >> self.plane & 1
    }

    fn code(&mut self, context: usize, bit: u32) -> u32 {
        (self.coder)(context, bit)
    }

    /// A sample becomes significant: its first bit is a one, and its sign follows (D.3.2).
    fn becomes_significant(&mut self, i: usize) {
        let (context, flip) = self.samples.sign_context(i);
        self.samples.negative[i] = self.code(context, self.truth.negative[i] ^ flip) ^ flip;
        self.samples.significant[i] = 1;
        self.samples.magnitude[i] = 1 << self.plane;
        self.samples.known[i] = self.plane;
    }

    /// Whether a sample that is not significant becomes so (D.3.1).
    fn zero_coding(&mut self, i: usize) {
        if self.code(self.samples.zero_context(i, self.shape.band), self.true_bit(i)) == 1 {
            self.becomes_significant(i);
        }
    }

    /// D.3.1: the samples that have a significant neighbour.
    fn significance_propagation(&mut self) {
        for column in self.columns() {
            for i in column.step_by(STRIDE) {
                if self.samples.significant[i] == 0 && self.samples.neighbours(i) != (0, 0, 0) {
                    self.zero_coding(i);
                    self.samples.visited[i] = true;
                }
            }
        }
    }

    /// D.3.3: the samples that were significant before this plane.
    fn magnitude_refinement(&mut self) {
        for column in self.columns() {
            for i in column.step_by(STRIDE) {
                if self.samples.significant[i] == 1 && !self.samples.visited[i] {
                    let bit = self.code(self.samples.refinement_context(i), self.true_bit(i));
                    self.samples.magnitude[i] |= bit << self.plane;
                    self.samples.known[i] = self.plane;
                    self.samples.refined[i] = true;
                }
            }
        }
    }

    /// D.3.4: all the others. Four samples of a column that have nothing significant around are told together. What was visited is
    /// forgotten on the way: the next plane begins.
    fn cleanup(&mut self) {
        for column in self.columns() {
            let column: Vec<usize> = column.step_by(STRIDE).collect();
            let samples = &self.samples;
            let quiet = |i: &usize| samples.significant[*i] == 0 && !samples.visited[*i] && samples.neighbours(*i) == (0, 0, 0);
            let mut rest = &column[..];
            if column.len() == 4 && column.iter().all(quiet) {
                let first = column.iter().position(|i| self.true_bit(*i) == 1);
                if self.code(RUN_LENGTH, u32::from(first.is_some())) == 0 {
                    continue;
                }
                let first = first.unwrap_or(0) as u32;
                let first = 2 * self.code(UNIFORM, first >> 1) + self.code(UNIFORM, first & 1);
                self.becomes_significant(column[first as usize]);
                rest = &column[first as usize + 1..];
            }
            for &i in rest {
                let visited = std::mem::take(&mut self.samples.visited[i]);
                if self.samples.significant[i] == 0 && !visited {
                    self.zero_coding(i);
                }
            }
        }
    }

    /// The first columns of a pass, `limit` at most. The passes are in the order of D.3: the first plane has a clean-up only, the others
    /// all three.
    fn pass(&mut self, pass: u32, limit: usize) {
        self.plane = self.shape.planes - 1 - pass.div_ceil(3);
        self.limit = limit;
        match pass % 3 {
            0 => self.cleanup(),
            1 => self.significance_propagation(),
            _ => self.magnitude_refinement(),
        }
    }

    /// All the passes.
    fn run(mut self) -> Samples {
        for pass in 0..self.shape.passes {
            self.pass(pass, usize::MAX);
        }
        self.samples
    }
}

/// The segment that an encoder makes of `truth`: its passes, and the end of C.2.9.
pub fn encode(shape: Shape, truth: &Samples) -> Vec<u8> {
    let mut encoder = Encoder::start();
    let mut coder = |context, bit| {
        encoder.decision(context, bit);
        bit
    };
    Passes {
        shape,
        plane: 0,
        limit: 0,
        truth,
        coder: &mut coder,
        samples: Samples::none(),
    }
    .run();
    encoder.flush()
}

/// What the passes that a block has tell of its samples.
pub fn samples(block: &Block) -> Samples {
    begin(block, block.passes.into(), 0).0
}

/// A block as it is after so many whole passes, and so many columns of the next one if there is one: its samples, and its arithmetic
/// decoder.
pub fn begin(block: &Block, passes: u32, columns: usize) -> (Samples, Decoder<'_>) {
    let mut decoder = Decoder::new(&block.data);
    let mut under_way = Passes {
        shape: block.shape(),
        plane: 0,
        limit: 0,
        truth: &Samples::none(),
        coder: &mut |context, _| decoder.decision(context),
        samples: Samples::none(),
    };
    for pass in 0..passes {
        under_way.pass(pass, usize::MAX);
    }
    if columns > 0 {
        under_way.pass(passes, columns);
    }
    (under_way.samples, decoder)
}

/// The samples of a block as [`Cell`] states them, zeros past its edges, and the map of its 8 x 8 cells that hold something.
pub fn decode(block: &Block) -> (Box<Cell>, u64) {
    let (samples, mut cell, mut map) = (samples(block), Box::<Cell>::default(), 0);
    for y in 0..usize::from(block.h) {
        for x in 0..usize::from(block.w) {
            let i = place(x, y);
            if samples.significant[i] == 0 {
                continue;
            }
            let exact = block.lossless && samples.known[i] == 0;
            let magnitude = 2 * samples.magnitude[i] + if exact { 0 } else { 1 << samples.known[i] };
            let sample = magnitude as i32 * if samples.negative[i] == 1 { -1 } else { 1 };
            cell.0[y * SIDE + x] = i16::try_from(sample).expect("14 planes in half steps are 15 bits and a sign");
            map |= 1 << (y / 8 * 8 + x / 8);
        }
    }
    (cell, map)
}
