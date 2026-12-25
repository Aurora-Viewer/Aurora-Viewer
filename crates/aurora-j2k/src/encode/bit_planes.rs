//! The samples of code-blocks as sets: what the transform cuts them into, and what the coding passes read.

use super::instructions::Instructions;
use super::transform::Machine;

#[cfg(test)]
pub mod tests;

/// The most rows and columns of a block.
pub const SIDE: usize = 64;

/// The most bit-planes of a block: what the fast decoders take. No sample of any picture has more: see `bands`, where the steps of the
/// quantisers are.
pub const PLANES: usize = 14;

/// Eight rows of a block in a set of its samples: a word a row, bit `x` for column `x`.
pub type EightRows = [u64; 8];

/// The blocks of a picture. They are most of the memory that an encoder takes, so every eight rows of a block only have the bit-planes in
/// which they hold something: fewer than half of [`PLANES`] in most pictures.
pub struct Blocks {
    /// The samples below zero, then the bit-planes of the magnitudes, the lowest first; all that for eight rows of a block, then for
    /// others, in the order in which they have come.
    sets: Vec<EightRows>,
    /// By the number of the block.
    places: Vec<Place>,
}

/// Where a block is.
#[derive(Clone, Copy, Default)]
struct Place {
    /// By eight rows: their first set, and how many bit-planes they have.
    first: [u32; SIDE / 8],
    planes: [u8; SIDE / 8],
    counts: [u16; PLANES],
    pairs: u16,
}

impl Blocks {
    /// `count` blocks that hold nothing yet, and are to have `rows` rows all together.
    pub fn new(count: usize, rows: usize) -> Self {
        Blocks {
            // (room for as many planes as there may be: only what is written takes memory)
            sets: Vec::with_capacity((1 + PLANES) * rows / 8),
            places: vec![Place::default(); count],
        }
    }

    pub fn len(&self) -> usize {
        self.places.len()
    }

    pub fn of(&self, number: usize) -> Block<'_> {
        Block {
            sets: &self.sets,
            place: &self.places[number],
        }
    }

    /// Eight rows of a block have come, row `y` among them. Those past the last row of the block, and the samples past its last column, are
    /// zeros. `is_last`: nothing more of it is to come.
    pub fn append<const WIDTH: usize>(
        &mut self,
        instructions: Instructions,
        number: usize,
        y: usize,
        rows: [&[i16; WIDTH]; 8],
        is_last: bool,
    ) {
        match instructions {
            Instructions::Portable => self.append_with(super::instructions::Portable, number, y, rows, is_last),
            #[cfg(target_arch = "x86_64")]
            // SAFETY: the proof says that the processor has the instructions.
            Instructions::Avx2(proof) => unsafe { self.append_with_avx2(proof, number, y, rows, is_last) },
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    fn append_with_avx2<const WIDTH: usize>(
        &mut self,
        proof: super::instructions::Avx2,
        number: usize,
        y: usize,
        rows: [&[i16; WIDTH]; 8],
        is_last: bool,
    ) {
        self.append_with(proof, number, y, rows, is_last);
    }

    #[inline(always)]
    fn append_with<M: Machine, const WIDTH: usize>(
        &mut self,
        machine: M,
        number: usize,
        y: usize,
        rows: [&[i16; WIDTH]; 8],
        is_last: bool,
    ) {
        let first = self.sets.len();
        machine.cut(rows, &mut self.sets);
        let place = &mut self.places[number];
        place.first[y / 8] = first as u32;
        if let Some((_, planes)) = self.sets[first..].split_first() {
            place.planes[y / 8] = planes.len() as u8;
            let mut seen = [0; 8];
            for (count, plane) in place.counts[..planes.len()].iter_mut().zip(planes).rev() {
                for (seen, row) in seen.iter_mut().zip(plane) {
                    *seen |= row;
                }
                *count += seen.iter().map(|row| row.count_ones()).sum::<u32>() as u16;
            }
        }
        if is_last {
            let pairs = self.of(number).pairs_of_the_top(y / 8 + 1);
            self.places[number].pairs = pairs;
        }
    }
}

/// A block all of whose rows have come.
#[derive(Clone, Copy)]
pub struct Block<'a> {
    sets: &'a [EightRows],
    place: &'a Place,
}

impl<'a> Block<'a> {
    /// How many bit-planes the block has, up to the highest one that holds something.
    pub fn planes(&self) -> usize {
        self.place.planes.iter().fold(0, |most, &planes| most.max(planes)).into()
    }

    /// For each of them, how many samples have a bit there or above.
    pub fn counts(&self) -> &'a [u16] {
        &self.place.counts[..self.planes()]
    }

    /// Of the samples of the top plane, how many have another one on their left; or above them, if these are more.
    pub fn pairs(&self) -> u16 {
        self.place.pairs
    }

    /// The samples below zero, for the rows up to the end of `to`, a multiple of 8.
    pub fn negative(&self, to: &mut [u64]) {
        self.set(0, to);
    }

    /// Those that have a bit in a plane, the lowest one being number 0.
    pub fn plane(&self, plane: usize, to: &mut [u64]) {
        self.set(1 + plane, to);
    }

    #[inline(always)]
    fn set(&self, number: usize, to: &mut [u64]) {
        let eights = self.place.first.iter().zip(&self.place.planes);
        for (to, (&first, &planes)) in to.as_chunks_mut().0.iter_mut().zip(eights) {
            let is_there = planes > 0 && number <= planes.into();
            *to = if is_there { self.sets[first as usize + number] } else { [0; 8] };
        }
    }

    /// In so many times eight rows, which is all that the block has.
    #[inline(always)]
    fn pairs_of_the_top(&self, eights: usize) -> u16 {
        let mut top = [0; SIDE];
        let top = &mut top[..8 * eights];
        self.set(self.planes(), top);
        let across = top.iter().map(|row| (row & row << 1).count_ones()).sum::<u32>();
        let down = top.windows(2).map(|rows| (rows[0] & rows[1]).count_ones()).sum::<u32>();
        across.max(down) as u16
    }
}
