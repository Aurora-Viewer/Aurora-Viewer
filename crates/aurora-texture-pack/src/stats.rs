//! Figures for a log or a panel, and why a record was not taken.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicU64, AtomicUsize};

/// Figures for a log or a panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub textures: usize,
    pub segments: usize,
    /// On the disk.
    pub bytes: u64,
    /// In memory, on their way to the disk.
    pub waiting: usize,
    /// Records written by this viewer since it opened the pack...
    pub written: u64,
    /// ... and those of them that are copies of old ones still in use.
    pub copied: u64,
    /// Not taken, in all, for one of the four reasons that follow.
    pub refused: u64,
    /// Too much was waiting for the disk...
    pub slow: u64,
    /// ... or for a thread that had lost its processor while it looked in the
    /// table: nothing is written until it comes back.
    pub held: u64,
    /// Too many had been given in a moment.
    pub crowded: u64,
    /// The disk had just refused a write.
    pub failing: u64,
    /// Taken, and lost with a write that failed, or that came minutes after them.
    pub lost: u64,
    /// Files whose place records took, left to be removed at a quiet moment...
    pub replaced: usize,
    /// ... and the bytes of those that this viewer has removed.
    pub freed: u64,
    /// Files that the last [`crate::Pack::clear`] could not remove: some other
    /// program holds them.
    pub left: usize,
    /// Read, and found damaged.
    pub damaged: u64,
    /// Not read: the disk did not answer.
    pub late: u64,
}

/// Why a record is not taken, as [`Stats`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Slow,
    Held,
    Crowded,
    Failing,
}

/// What [`Stats`] tells.
#[derive(Default)]
pub struct Counts {
    /// As many as there were the last time that somebody could see.
    pub textures: AtomicUsize,
    pub waiting: AtomicUsize,
    pub segments: AtomicUsize,
    pub bytes: AtomicU64,
    pub written: AtomicU64,
    pub copied: AtomicU64,
    /// By [`Refusal`].
    refused: [AtomicU64; 4],
    pub lost: AtomicU64,
    pub replaced: AtomicUsize,
    pub freed: AtomicU64,
    pub left: AtomicUsize,
    pub damaged: AtomicU64,
    pub late: AtomicU64,
}

impl Counts {
    pub fn refuse(&self, why: Refusal) {
        self.refused[why as usize].fetch_add(1, Relaxed);
    }

    pub fn stats(&self) -> Stats {
        let refused = |why: Refusal| self.refused[why as usize].load(Relaxed);
        let [slow, held, crowded, failing] = [Refusal::Slow, Refusal::Held, Refusal::Crowded, Refusal::Failing].map(refused);
        Stats {
            textures: self.textures.load(Relaxed),
            segments: self.segments.load(Relaxed),
            bytes: self.bytes.load(Relaxed),
            waiting: self.waiting.load(Relaxed),
            written: self.written.load(Relaxed),
            copied: self.copied.load(Relaxed),
            refused: slow + held + crowded + failing,
            slow,
            held,
            crowded,
            failing,
            lost: self.lost.load(Relaxed),
            replaced: self.replaced.load(Relaxed),
            freed: self.freed.load(Relaxed),
            left: self.left.load(Relaxed),
            damaged: self.damaged.load(Relaxed),
            late: self.late.load(Relaxed),
        }
    }
}
