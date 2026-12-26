//! Blocks decoded one sample after the other, on one thread: for the textures and the processors where a machine that decodes 16 or 32
//! blocks side by side starves or cannot run.
//!
//! ```text
//! let mut decoder = Decoder::new();                  // the fastest that this processor runs; one a thread
//! unsafe { decoder.run(&jobs, &mut |i, map| ...) };  // `Blocks`
//! unsafe { decoder.feed(&mut queue) };               // or a `Feed`: as many blocks as come, several open at a time
//! unsafe { decoder.block(&job) };                    // or one block, at once
//! ```
//!
//! It takes every job that is in its bounds ([`Job::in_bounds`]), whole, cut or damaged, and gives the same samples on every processor.
//!
//! # How it works
//! A block is 128 tiles of 8 columns by 4 rows, each a word of 64 bits with its border (`tile`), so that what is around a sample is a few
//! bits at a fixed distance. Its significance and clean-up passes are decoded one sample after the other (`passes`), by an arithmetic
//! decoder that never moves its registers (`coder`). So are its refinement passes when it is alone; when others are open at the same time,
//! they go through 16 lanes together (`several`, `lanes`). Every kind of processor runs the same passes on the same arithmetic, with its
//! own way of doing one decision (`functions`).
//!
//! It also goes on with a block that another machine has begun, from the pass and the tile where that one has left it (`Feed::resume`).

#[cfg(target_arch = "x86_64")]
mod avx2;
pub(crate) mod close;
pub(crate) mod coder;
mod functions;
#[cfg(target_arch = "x86_64")]
mod laid_out;
#[cfg(target_arch = "x86_64")]
pub(crate) mod lanes;
/// Those are for x86-64. The lanes of whole blocks have their tables too.
#[cfg(target_arch = "aarch64")]
pub(crate) mod lanes {
    pub(crate) mod tables;
}
mod open_block;
pub(crate) mod passes;
#[cfg(target_arch = "x86_64")]
mod pext;
mod portable;
#[cfg(target_arch = "x86_64")]
mod several;
#[cfg(target_arch = "x86_64")]
mod sse41;
mod standard;
pub(crate) mod stream;
pub(crate) mod tables;
#[cfg(test)]
mod tests;
pub(crate) mod tile;

use crate::block::{Blocks, Feed, Job, List};
use close::Depth;
use functions::Functions;
use open_block::Desk;
pub use open_block::OpenBlock;
use passes::FIRST_PASS;

/// A list shorter than that is decoded one block after the other: several open at a time would bring nothing (measured in December 2026 on
/// textures decoded at 1/32 of their size: the same time for 8 blocks, x0.97 for 12, x0.83 for 48).
const SEVERAL: usize = 12;

/// Decodes blocks. It keeps 70 KB and the longest segment seen; 0.6 MB and 16 such segments once it has had several blocks open.
pub struct Decoder {
    functions: Functions,
    desk: Box<Desk>,
    block: Box<OpenBlock>,
    #[cfg(target_arch = "x86_64")]
    several: Option<Box<several::Several>>,
}

// SAFETY: its pointers go to the streams of its own blocks, on the heap, or to a static. Nothing of it is anybody else's.
unsafe impl Send for Decoder {}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub fn new() -> Self {
        Decoder {
            functions: Functions::best(),
            desk: Desk::new(),
            block: OpenBlock::new(),
            #[cfg(target_arch = "x86_64")]
            several: None,
        }
    }

    /// Decodes one block; the map is that of [`Blocks::run`]. `None`, and nothing touched, for a job that is out of its bounds.
    ///
    /// # Safety
    /// `job.out` points to a cell that is valid for writes and that nothing else touches meanwhile.
    pub unsafe fn block(&mut self, job: &Job) -> Option<u64> {
        if !job.in_bounds() {
            return None;
        }
        self.block.open(job.data, job.w.into(), job.h.into());
        // SAFETY: asked of the caller.
        Some(unsafe { self.rest(job, FIRST_PASS) })
    }

    /// The passes that `block` still has to go through, from number `next` on, and its samples.
    ///
    /// # Safety
    /// That of [`Decoder::block`].
    unsafe fn rest(&mut self, job: &Job, next: usize) -> u64 {
        let Decoder {
            functions, desk, block, ..
        } = self;
        desk.take(block);
        for i in next..FIRST_PASS + usize::from(job.passes) {
            // SAFETY: `new` took functions that this processor runs.
            unsafe { pass(functions, desk, block, job.band, i) }
        }
        // SAFETY: the same; the cell is asked of the caller.
        unsafe { finish(functions, desk, block, job) }
    }

    /// Decodes what the feed gives, until it gives nothing more: up to 16 blocks are open at the same time, and end in any order.
    ///
    /// # Safety
    /// Every `Job::out`, or what `Feed::cell` gives for it, points to a cell that is valid for writes and that nothing else touches until
    /// its `done`.
    pub unsafe fn feed<'a>(&mut self, feed: &mut dyn Feed<'a>) {
        #[cfg(target_arch = "x86_64")]
        if let Some(steps) = self.functions.refinement {
            // SAFETY: asked of the caller; `new` took steps that this processor runs.
            return unsafe { self.feed_several(steps, feed) };
        }
        while let Some((tag, mut job, next)) = open_next(&mut self.block, feed) {
            if job.out.is_null() {
                job.out = feed.cell(tag);
            }
            // SAFETY: asked of the caller.
            let map = unsafe { self.rest(&job, next) };
            feed.done(tag, map);
        }
    }
}

impl Blocks for Decoder {
    unsafe fn run(&mut self, jobs: &[Job], done: &mut dyn FnMut(usize, u64)) {
        if jobs.len() >= SEVERAL {
            // SAFETY: asked of the caller.
            return unsafe { self.feed(&mut List { jobs, given: 0, done }) };
        }
        for (i, job) in jobs.iter().enumerate() {
            // SAFETY: asked of the caller.
            if let Some(map) = unsafe { self.block(job) } {
                done(i, map);
            }
        }
    }
}

/// Opens the next block of the feed: its number, its job, and its next pass.
fn open_next<'a>(block: &mut OpenBlock, feed: &mut dyn Feed<'a>) -> Option<(u32, Job<'a>, usize)> {
    if let Some((tag, job, next)) = feed.resume(block) {
        // (nothing here would go out of bounds with another job, but the samples would be those of no block)
        debug_assert!(
            job.in_bounds() && block.size() == (job.w, job.h),
            "block {tag} comes back with another job"
        );
        return Some((tag, job, next));
    }
    loop {
        let (tag, job) = feed.next()?;
        if job.in_bounds() {
            block.open(job.data, job.w.into(), job.h.into());
            return Some((tag, job, FIRST_PASS));
        }
        feed.refused(tag);
    }
}

/// Pass `i` of the block that has the desk.
///
/// # Safety
/// This processor runs the functions.
#[inline(always)]
unsafe fn pass(functions: &Functions, desk: &mut Desk, block: &mut OpenBlock, band: u8, i: usize) {
    block.begin_pass(i);
    // SAFETY: asked of the caller.
    unsafe { functions.passes[usize::from(band)][i % 3](desk, block, i / 3) }
}

/// The samples of a block whose passes are over, and their map.
///
/// # Safety
/// That of `pass`; `job.out` as for [`Decoder::block`].
unsafe fn finish(functions: &Functions, desk: &mut Desk, block: &mut OpenBlock, job: &Job) -> u64 {
    if block.broken {
        standard::decode(desk, block, job);
    }
    // SAFETY: asked of the caller.
    unsafe { (functions.close)(block, Depth::of(job), job.out) }
}
