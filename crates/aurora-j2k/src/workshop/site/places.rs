//! Where the samples of the blocks of a texture are, from the decoder that writes them to the last strip that reads them.
//!
//! A cell belongs to the block that is being decoded, then to the strips that wait for it, which only read, then to the last of them, which
//! gives it back. The counters pass it on.

use super::super::stock::Cells;
use crate::bands::Decoded;
use crate::block::Cell;
use crate::file::Block;
use crate::memory::{List, Plain};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, AtomicU8, AtomicU32, AtomicU64, Ordering::*};

/// Where the samples of a block are, and which of its tiles hold some (`Blocks::run`).
struct Place {
    cell: AtomicPtr<Cell>,
    map: AtomicU64,
    /// Strips that have not read it yet.
    readers: AtomicU8,
}

// SAFETY: numbers, and a pointer that is null when they are all 0.
unsafe impl Plain for Place {}

#[derive(Default)]
pub struct Places {
    all: List<Place>,
    /// Blocks that each strip still waits for.
    awaited: Vec<AtomicU32>,
}

impl Places {
    /// None of these blocks is over. Nobody else knows the texture yet.
    pub fn set(&mut self, blocks: &[Block], strips: usize) {
        self.all.fit(blocks.len());
        self.awaited.clear();
        self.awaited.resize_with(strips, AtomicU32::default);
        for (block, place) in blocks.iter().zip(self.all.iter_mut()) {
            let [first, last] = block.readers.alone;
            (*place.map.get_mut(), *place.readers.get_mut()) = (0, (last - first + 1) as u8);
            for awaited in &mut self.awaited[usize::from(first)..=usize::from(last)] {
                *awaited.get_mut() += 1;
            }
        }
    }

    /// What a texture that was given up has left goes back. Nobody else is here.
    pub fn clear(&mut self, cells: &mut Cells) {
        for place in self.all.iter_mut() {
            let cell = std::mem::replace(place.cell.get_mut(), null_mut());
            if !cell.is_null() {
                // SAFETY: it comes from `take`, and has not been given back: that empties its place.
                unsafe { cells.give(cell) }
            }
        }
    }

    /// No block has a cell.
    pub fn are_empty(&mut self) -> bool {
        self.all.iter_mut().all(|place| place.cell.get_mut().is_null())
    }

    pub fn awaits_nothing(&self, strip: usize) -> bool {
        self.awaited[strip].load(Relaxed) == 0
    }

    /// The cell of a block that is about to be decoded.
    pub fn open(&self, block: u32, cells: &mut Cells) -> *mut Cell {
        let cell = cells.take();
        self.all[block as usize].cell.store(cell, Relaxed);
        cell
    }

    /// Nobody needs that cell any more.
    pub fn close(&self, block: usize, cells: &mut Cells) {
        let cell = self.all[block].cell.swap(null_mut(), Relaxed);
        if !cell.is_null() {
            // SAFETY: it comes from `take`, and the caller is the last one that knows it.
            unsafe { cells.give(cell) }
        }
    }

    pub fn cell(&self, block: u32) -> *const Cell {
        self.all[block as usize].cell.load(Relaxed)
    }

    /// The samples of a block are there. `ready` hears of each strip that has waited for this one last.
    pub fn end(&self, block: u32, of: &Block, map: u64, cells: &mut Cells, mut ready: impl FnMut(usize)) {
        self.all[block as usize].map.store(map, Relaxed);
        if map == 0 {
            // (nobody will look)
            self.close(block as usize, cells)
        }
        let [first, last] = of.readers.alone;
        let (first, last) = (usize::from(first), usize::from(last));
        for (strip, awaited) in (first..).zip(&self.awaited[first..=last]) {
            if awaited.fetch_sub(1, AcqRel) == 1 {
                ready(strip)
            }
        }
    }

    /// What a strip reads of this block, once it is ready.
    pub fn decoded(&self, block: usize) -> Decoded {
        let place = &self.all[block];
        Decoded {
            cell: place.cell.load(Relaxed),
            map: place.map.load(Relaxed),
        }
    }

    /// A strip has read it: the last one closes it.
    pub fn was_read(&self, block: usize, cells: &mut Cells) {
        if self.all[block].readers.fetch_sub(1, AcqRel) == 1 {
            self.close(block, cells)
        }
    }
}
