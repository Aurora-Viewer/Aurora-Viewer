//! Blocks to try a decoder on: true ones, and what a file that was cut, damaged or made up may hold in their place. The same ones for the
//! same seed, on every PC.

use super::{Samples, Shape, encode, place};
use crate::block::{Cell, Job, PLANES, SIDE};

/// What a [`Job`] says of a block, with its segment.
#[derive(Clone, Debug)]
pub struct Block {
    pub data: Vec<u8>,
    pub w: u8,
    pub h: u8,
    pub band: u8,
    pub planes: u8,
    pub passes: u8,
    pub lossless: bool,
}

impl Block {
    pub fn job(&self, out: *mut Cell) -> Job<'_> {
        Job {
            data: &self.data,
            w: self.w,
            h: self.h,
            band: self.band,
            planes: self.planes,
            passes: self.passes,
            lossless: self.lossless,
            out,
        }
    }

    pub fn shape(&self) -> Shape {
        Shape {
            w: self.w.into(),
            h: self.h.into(),
            band: self.band,
            planes: self.planes.into(),
            passes: self.passes.into(),
        }
    }
}

/// Repeatable numbers (xorshift).
pub struct Dice(u64);

impl Dice {
    pub fn new(seed: u64) -> Self {
        // (zero would stay zero)
        Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn bits(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number below `n`.
    pub fn below(&mut self, n: usize) -> usize {
        (self.bits() >> 11) as usize % n
    }

    /// True once in `n` times.
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    /// One of them.
    pub fn of<T: Copy>(&mut self, choices: &[T]) -> T {
        choices[self.below(choices.len())]
    }
}

/// The kinds of segments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// What an encoder makes of samples that look like those of a picture: quiet places and busy ones.
    True,
    /// The beginning of a true one.
    Cut,
    /// A true one with some of its bytes changed.
    Damaged,
    /// A segment full of bytes 80 to 8F after an FF. An encoder leaves the first bit after an FF for a carry; a carry that is there
    /// comes late to a decoder that has already used the bits before it. True segments have some, one block in ten; and one that no
    /// encoder made can take the code out of the interval, where only the registers of the standard, overflowing as they do, say what
    /// follows.
    LateCarries,
    /// Bytes that no encoder made: random ones, long runs of one value, nothing at all.
    Noise,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::True, Kind::Cut, Kind::Damaged, Kind::LateCarries, Kind::Noise];
}

/// A block of that kind, of any size, band and number of planes and passes.
pub fn block(kind: Kind, dice: &mut Dice) -> Block {
    // whole blocks, the halves and quarters of small textures, and all that a cut on the edge of a band may leave
    let side = |dice: &mut Dice| match dice.below(4) {
        0 => SIDE,
        1 => SIDE / 2,
        2 => dice.below(SIDE) + 1,
        _ => dice.below(9) + 1,
    };
    let (w, h) = (side(dice), side(dice));
    let planes = if dice.one_in(6) {
        PLANES
    } else {
        dice.below(PLANES as usize) as u32 + 1
    };
    let all = 3 * planes - 2;
    let shape = Shape {
        w,
        h,
        band: dice.below(4) as u8,
        planes,
        passes: if dice.one_in(2) { all } else { dice.below(all as usize) as u32 + 1 },
    };
    let mut data = if kind == Kind::Noise {
        noise(dice)
    } else {
        encode(shape, &picture(shape, dice))
    };
    let some = data.len() / 20 + 1;
    match kind {
        Kind::True | Kind::Noise => {}
        Kind::Cut => data.truncate(dice.below(data.len() + 1)),
        Kind::Damaged => {
            for _ in 0..dice.below(some) + 1 {
                if !data.is_empty() {
                    let at = dice.below(data.len());
                    data[at] = if dice.one_in(3) { 0xFF } else { data[at] ^ 1 << dice.below(8) };
                }
            }
        }
        Kind::LateCarries => {
            for _ in 0..some {
                let at = dice.below(data.len() + 1);
                data.splice(at..at, [0xFF, 0x80 | dice.below(16) as u8]);
            }
        }
    }
    Block {
        data,
        w: w as u8,
        h: h as u8,
        band: shape.band,
        planes: planes as u8,
        passes: shape.passes as u8,
        lossless: dice.one_in(2),
    }
}

/// Samples whose magnitudes have a random number of bits, fewer of them in quiet places. One at least has all its planes.
pub fn picture(shape: Shape, dice: &mut Dice) -> Samples {
    let mut samples = Samples::none();
    let planes = shape.planes as usize;
    // by areas of 8 x 8, the planes that nothing there reaches: none in a block that is busy everywhere
    let most = if dice.one_in(3) { 1 } else { planes + 2 };
    let quiet: Vec<usize> = (0..64).map(|_| dice.below(most)).collect();
    let loud = place(dice.below(shape.w), dice.below(shape.h));
    for y in 0..shape.h {
        for x in 0..shape.w {
            let i = place(x, y);
            let empty = quiet[y / 8 * 8 + x / 8] + dice.bits().trailing_zeros() as usize;
            let bits = if i == loud { planes } else { planes.saturating_sub(empty) };
            samples.magnitude[i] = if bits > 0 {
                1 << (bits - 1) | dice.below(1 << (bits - 1)) as u32
            } else {
                0
            };
            samples.negative[i] = dice.below(2) as u32;
        }
    }
    samples
}

fn noise(dice: &mut Dice) -> Vec<u8> {
    let length = dice.of(&[0, 1, 2, 5, 40, 300, 2500]);
    let (rare, value) = (dice.below(12) + 1, dice.of(&[0x00, 0xFF, 0x7F, 0x80, 0x8F, 0x90]));
    (0..length)
        .map(|_| if dice.one_in(rare) { dice.bits() as u8 } else { value })
        .collect()
}
