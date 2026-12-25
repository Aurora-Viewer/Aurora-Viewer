//! What the passes of a block will take and give, before they are coded.
//!
//! The number of samples that have their first bit in each plane is known from the start, and says a lot: which samples they are is told in
//! as many bits as the choice of so many among the others, less what the contexts know. How much these know was measured, by how full the
//! planes are. Once the samples of a significance propagation pass are found, the pass is known within a tenth.

use super::super::bit_planes::SIDE;
use super::super::layers::A_BLOCK;
use super::super::passes::Found;

/// What a step takes and gives. The steps of a block are its first pass; then, for each plane, the significance propagation pass, and the
/// two others together.
#[derive(Clone, Copy, Default)]
pub struct Step {
    /// With those of the headers.
    pub bytes: f32,
    /// How much it takes off the squared error.
    pub gain: f32,
    /// Whether this was guessed from what its passes find, and not only from what planes of that kind have.
    pub seen: bool,
}

/// The passes of the first `steps` steps, and the steps of the first `passes` passes.
pub fn passes_of(steps: usize) -> usize {
    steps / 2 * 3 + steps % 2 * 2 - usize::from(steps > 0)
}

pub fn steps_of(passes: usize) -> usize {
    (2 * passes).div_ceil(3)
}

/// What is known of a bit-plane of a block from the start.
#[derive(Clone, Copy)]
pub struct Plane {
    /// The samples of the block; those of them that are significant before this plane, and those that are after it.
    pub samples: u32,
    pub before: u32,
    pub after: u32,
    /// What the square of its unit adds to the error of the picture.
    pub unit: f32,
}

/// `x` times its logarithm in base 2, for all numbers of samples.
pub static LOGARITHMS: [f32; SIDE * SIDE + 1] = {
    let mut table = [0.0; SIDE * SIDE + 1];
    let mut x = 2;
    while x < table.len() {
        // between 1 and 2, the logarithm has a bit more for each time that the square is above 2
        let whole = x.ilog2();
        let (mut left, mut logarithm, mut bit) = (x as f64 / (1_u32 << whole) as f64, whole as f64, 0.5);
        while bit > 1e-7 && left > 1.0 {
            left *= left;
            if left >= 2.0 {
                left /= 2.0;
                logarithm += bit;
            }
            bit /= 2.0;
        }
        table[x] = (x as f64 * logarithm) as f32;
        x += 1;
    }
    table
};

/// How many bits tell which `some` of `all` samples have something.
fn choice_of(some: u32, all: u32) -> f32 {
    let term = |count: u32| LOGARITHMS[count as usize];
    term(all) - term(some) - term(all - some)
}

fn logarithm(count: u32) -> f32 {
    LOGARITHMS[count.max(1) as usize] / count.max(1) as f32
}

fn part(some: u32, all: u32) -> f32 {
    some as f32 / all.max(1) as f32
}

/// The bytes of a plane, against the bits that tell which samples have their first bit in it, the signs of these, and one more bit of those
/// that had theirs before. By how rare these are, one sample in 1, 2, 4 and so on (the last row is for none); then by how rare the new ones
/// are among the others, in the same way. Measured on 61 pictures (2026-12-22).
const BYTES_OF_A_PLANE: [[f32; 7]; 8] = [
    [0.88, 1.05, 1.03, 1.01, 1.01, 1.00, 1.00],
    [1.01, 1.03, 0.94, 0.90, 0.90, 0.90, 0.90],
    [1.11, 1.05, 0.91, 0.82, 0.79, 0.79, 0.80],
    [1.14, 1.06, 0.96, 0.79, 0.71, 0.69, 0.70],
    [1.08, 1.05, 1.00, 0.85, 0.70, 0.63, 0.61],
    [0.93, 0.98, 1.00, 0.93, 0.75, 0.62, 0.57],
    [0.71, 0.85, 0.96, 0.98, 0.85, 0.69, 0.58],
    [0.44, 0.69, 0.88, 0.97, 0.94, 0.86, 0.81],
];

/// What the significance propagation pass has of a plane, by how rare the samples are that were significant before it: its part of the
/// bytes, and its slope against that of the whole plane; then the same for the slope of the two other passes.
const SHARES: [[f32; 3]; 12] = [
    [0.20, 2.00, 0.66],
    [0.50, 1.45, 0.70],
    [0.65, 1.18, 0.75],
    [0.62, 1.155, 0.79],
    [0.50, 1.18, 0.82],
    [0.36, 1.24, 0.86],
    [0.25, 1.30, 0.89],
    [0.165, 1.36, 0.93],
    [0.11, 1.38, 0.95],
    [0.05, 1.38, 0.975],
    [0.03, 1.38, 0.98],
    [0.03, 1.38, 0.98],
];

/// The row of a table that comes before `rarity`, and how far that is on the way to the next one.
fn between(rarity: f32, rows: usize) -> (usize, f32) {
    let rarity = rarity.clamp(0.0, (rows - 1) as f32);
    let row = (rarity as usize).min(rows - 2);
    (row, rarity - row as f32)
}

impl Plane {
    /// The first step, for the top plane: `pairs` of its samples are next to another one, which tells where they are. `a_pass`: what a pass
    /// costs in the headers.
    pub fn first_step(&self, pairs: u32, a_pass: f32) -> Step {
        let lone = self.after - pairs;
        let bytes =
            0.134 * (choice_of(lone, self.samples) + lone as f32) + 0.084 * choice_of(pairs, self.after) + 0.008 * pairs as f32 + 1.0;
        Step {
            bytes: bytes + A_BLOCK as f32 + a_pass,
            gain: self.unit * (1.4 * self.after as f32 + 0.26 * pairs as f32),
            seen: true,
        }
    }

    /// The two steps of another plane.
    pub fn steps(&self, a_pass: f32) -> [Step; 2] {
        let (count, others) = (self.after - self.before, self.samples - self.before);
        let (new, old) = (count as f32, self.before as f32);
        let rarity = logarithm(self.samples) - logarithm(self.before);
        let (row, down) = between(rarity, BYTES_OF_A_PLANE.len());
        let (column, across) = between(logarithm(others) - logarithm(count), BYTES_OF_A_PLANE[0].len());
        let in_row = |row: usize| {
            let row = &BYTES_OF_A_PLANE[row];
            (1.0 - across) * row[column] + across * row[column + 1]
        };
        let against_bits = (1.0 - down) * in_row(row) + down * in_row(row + 1);
        let bytes = against_bits * (choice_of(count, others) + new + old) / 8.0 + 0.5;
        let slope = self.unit * (2.25 * new + 0.25 * old) / bytes;
        let (row, down) = between(rarity, SHARES.len());
        let [share, first, second] = std::array::from_fn(|k| SHARES[row][k] + down * (SHARES[row + 1][k] - SHARES[row][k]));
        let step = |bytes: f32, better: f32, passes: f32| Step {
            bytes: bytes + passes * a_pass,
            gain: slope * better * bytes,
            seen: false,
        };
        [step(bytes * share, first, 1.0), step(bytes * (1.0 - share), second, 2.0)]
    }

    /// The same, now that the samples of the significance propagation pass are found. The closer to each other the new ones are, the larger
    /// they are, too, and the more they take off the error.
    pub fn steps_seen(&self, Found { members, new }: Found, a_pass: f32) -> [Step; 2] {
        let others = self.samples - self.before - members;
        let late = self.after - self.before - new;
        let first = Step {
            bytes: 0.129 * (choice_of(new, members) + new as f32) + 0.4 + a_pass,
            gain: self.unit * new as f32 * (1.95 + 0.6 * part(new, members)),
            seen: true,
        };
        let (old, full) = (self.before as f32, part(late, others));
        let cleanup = 0.125 * (0.94 + 0.5 * full.min(0.2)) * (choice_of(late, others) + late as f32);
        let second = Step {
            bytes: 0.129 * old + cleanup + 0.5 + 2.0 * a_pass,
            gain: self.unit * (0.25 * old + late as f32 * (1.65 + 0.9 * full.min(0.6))),
            seen: true,
        };
        [first, second]
    }
}
