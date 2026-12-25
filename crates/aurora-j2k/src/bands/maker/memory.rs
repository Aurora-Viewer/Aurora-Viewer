//! The memory of a strip maker: what waits between two levels, between two rows of tiles, and between two tiles.

use super::HOLD;
use crate::bands::across::{Aligned, GROUPS, ROW, ROWS, SHIFT};
use crate::bands::down::ROWS_OUT;
use crate::bands::lifting::Peaks;
use crate::block::SIDE;

/// What the levels share. Nothing in it is read before it is written: what it held for another picture does not matter.
pub struct Memory {
    /// The states of the pass down, and the rings of rows between two levels.
    numbers: Vec<Aligned<[i16; 32]>>,
    /// The states that did not fit in 16 bits, at the same places.
    pub wide_states: Vec<i32>,
    /// By level, component and tile.
    pub above: Vec<Above>,
    /// One. The works of the loops keep pointers to its parts from one tile to the next, and from one row to the next: they come from
    /// [`Memory::buffers`], and nothing else ever refers to the whole of it.
    buffers: Vec<Buffers>,
    pub wide: Box<WideBuffers>,
}

/// What the rows above a tile left in the states of its columns: the peaks of what they come from, and whether they are wide ones.
#[derive(Clone, Copy, Default)]
pub struct Above {
    pub peaks: Peaks,
    pub is_wide: bool,
}

impl Above {
    /// Nothing came before, or nothing but zeros: the states are not to be read.
    #[inline(always)]
    pub fn is_none(&self) -> bool {
        self.peaks.is_none()
    }
}

impl Memory {
    pub fn new() -> Memory {
        // (made where they stay: these buffers are too large for a stack that may be small)
        // SAFETY: arrays of numbers.
        let (buffers, wide) = unsafe { (Box::new_zeroed_slice(1).assume_init(), Box::new_zeroed().assume_init()) };
        Memory {
            numbers: Vec::new(),
            wide_states: Vec::new(),
            above: Vec::new(),
            buffers: buffers.into_vec(),
            wide,
        }
    }

    /// Room for so many numbers, and for so many tiles.
    pub fn reserve(&mut self, numbers: usize, tiles: usize) {
        let lines = numbers.div_ceil(32) + 1;
        if self.numbers.len() < lines {
            self.numbers = std::iter::repeat_with(|| Aligned([0; 32]))
                .take(lines.next_power_of_two())
                .collect();
        }
        if self.above.len() < tiles {
            self.above.resize(tiles, Above::default());
        }
    }

    /// The same place until [`Memory::reserve`] wants more of them.
    pub fn numbers(&mut self) -> *mut i16 {
        self.numbers.as_mut_ptr().cast()
    }

    /// Always the same place.
    pub fn buffers(&mut self) -> *mut Buffers {
        self.buffers.as_mut_ptr()
    }
}

/// The buffers of a tile.
#[repr(C, align(64))]
pub struct Buffers {
    /// The rows that went across, low ones then high ones.
    pub rows: [[i16; ROWS * ROW]; 2],
    /// Between the two stages of a pass.
    pub between: [i16; 32 * GROUPS * ROWS / 2],
    /// The samples of the finest level, for the colours.
    pub samples: [[i16; ROWS_OUT * ROW]; 4],
    /// The state of a pass that may have to be made again.
    pub trial: [i16; HOLD * GROUPS],
    /// By component.
    pub left: [Left; 4],
}

/// What a tile of a component leaves for the one to its right: for its low rows, then for its high ones.
#[repr(C, align(64))]
pub struct Left {
    /// The state of the pass across: one is enough, but for a pass that may have to be made again.
    pub states: [[[i16; HOLD * ROWS / 2]; 2]; 2],
    /// The last `SHIFT` columns.
    pub columns: [[i16; ROWS * SHIFT]; 2],
}

/// The same for a tile in 32 bits.
#[repr(C, align(64))]
pub struct WideBuffers {
    pub rows: [[i32; ROWS * ROW]; 2],
    pub between: [i32; 32 * GROUPS * ROWS / 2],
    pub left: [WideLeft; 4],
}

#[repr(C, align(64))]
pub struct WideLeft {
    pub states: [[i32; HOLD * ROWS / 2]; 2],
    pub columns: [[i32; ROWS * SHIFT]; 2],
}

/// Leaves the last `SHIFT` columns of a whole tile for the next one. (Its own start at `SHIFT` less the lag, there are `2 * SIDE` of them.)
pub fn keep_columns<Number: Copy>(rows: &[Number; ROWS * ROW], kept: &mut [Number; ROWS * SHIFT]) {
    for (kept, row) in kept.as_chunks_mut::<SHIFT>().0.iter_mut().zip(rows.as_chunks::<ROW>().0) {
        kept.copy_from_slice(&row[2 * SIDE..][..SHIFT]);
    }
}
