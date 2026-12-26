//! What the workers look at between two blocks, about the textures on the board: a few numbers, so that nobody has to walk through it.

use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering::Relaxed};

#[derive(Default)]
pub struct Signals {
    /// Pieces that are ready and that nobody has taken: of files, and of textures that come from their records.
    of_files: AtomicUsize,
    of_records: AtomicUsize,
    /// Textures that go before everything and have blocks to start.
    pub rush: AtomicUsize,
    /// Bytes of the blocks of all the textures that have been on the board.
    pub clock: AtomicI64,
}

impl Signals {
    /// Where the pieces of a texture are counted.
    pub fn pieces(&self, of_record: bool) -> &AtomicUsize {
        if of_record { &self.of_records } else { &self.of_files }
    }

    /// Those of files alone.
    pub fn ready_of_files(&self) -> usize {
        self.of_files.load(Relaxed)
    }

    pub fn ready(&self) -> usize {
        self.of_files.load(Relaxed) + self.of_records.load(Relaxed)
    }
}
