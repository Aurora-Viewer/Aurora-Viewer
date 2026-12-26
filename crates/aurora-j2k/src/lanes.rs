//! Many blocks side by side on one thread, for the processors that have registers of 16 bytes at least.
//!
//! ```text
//! let lanes = Lanes::new();                          // `None` on a processor without them; one a thread
//! unsafe { lanes.run(&jobs, &mut |i, map| ...) };    // `Blocks`
//! unsafe { lanes.feed(&mut queue) };                 // or a `Feed`: as many blocks as come
//! ```
//!
//! It takes every job that is in its bounds ([`Job::in_bounds`]), whole, cut or damaged, and gives the samples that `single` gives.
//!
//! # How it works
//! A block is one chain of decisions, each of which waits for the one before; but the blocks of a texture know nothing of each other. So
//! as many of them as a register has bytes, thirty-two or sixteen, go on together, a LANE each, and a STEP takes one decision in every
//! lane, whatever it is about.
//!
//! - Two UNITS of lanes work in turn, one for the significance passes and one for the clean-ups (`unit`, `step`): these passes look for the
//!   next sample of their own in different ways. The refinement passes, whose decisions are all known beforehand, have lanes of their own,
//!   narrower and faster (`refinement`).
//! - A lane does not follow the scan of the others, nor that of its own block: it goes from one TILE of 8 by 4 samples that has something
//!   to decide to the next one that has (`visit`). These changes, a fifth of the time, are done lane by lane, and woven into the steps
//!   (`round`).
//! - A block whose pass is over leaves its lane to another one that waits for the same kind of pass. Some 110 blocks are in flight for
//!   32 lanes to be always full (`schedule`), in memory that is theirs (`in_flight`).
//!
//! So a list is fast when it is long. When nothing is left to start, the last blocks end in `single` (`begun`), unless other threads have
//! nothing to do: the feed may then ask for all blocks in flight, that go on elsewhere from where they are ([`Feed::share`]).
//!
//! All this is one text, compiled once for each kind of processor: what they have of their own is in `registers`.

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod begun;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod close;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod coder;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod in_flight;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod look;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod machine;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod refinement;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod registers;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod round;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod schedule;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod segment;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod step;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod stripe;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod tables;
#[cfg(all(test, any(target_arch = "x86_64", target_arch = "aarch64")))]
mod tests;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod unit;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod visit;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod way;

use crate::block::{Blocks, Feed, Job, List};
use crate::single::Decoder;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub use begun::Begun;
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
use elsewhere as machine;
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
pub use elsewhere::Begun;

/// A list shorter than that goes to `single`, which has sixteen blocks open at a time: the lanes would run half empty. Measured in December
/// 2026 on textures decoded at full size, at 1/8 and at 1/32 of it: with 32 lanes, the same time for 48 to 64 blocks, and x0.63 to x0.75
/// from 256 on; with 16, x0.85 to x0.95 for 64, and x0.61 to x0.83 from 256 on.
const MANY: usize = 64;

/// Decodes blocks. It keeps the memory of all those that it has had in flight at a time: up to 2.4 MB with 32 lanes, 1.4 MB with 16, and
/// their segments, some 3 MB and 2 MB in all.
pub struct Lanes {
    machine: Box<dyn Machine>,
    /// For the short lists, the end of the long ones, and the few blocks that the lanes do not take.
    single: Decoder,
}

/// The lanes of a kind of processor.
trait Machine: Send {
    /// What [`Lanes::feed`] does. `single` has the last blocks.
    ///
    /// # Safety
    /// That of [`Lanes::feed`].
    unsafe fn feed<'a>(&mut self, feed: &mut dyn Feed<'a>, single: &mut Decoder);
}

impl Lanes {
    /// `None` where the processor has not the registers that they are made of.
    pub fn new() -> Option<Lanes> {
        Some(Lanes {
            machine: machine::best()?,
            single: Decoder::new(),
        })
    }

    /// Decodes what the feed gives, until it gives nothing more and all is over. Blocks end in any order.
    ///
    /// # Safety
    /// Every `Job::out`, or what `Feed::cell` gives for it, points to a cell that is valid for writes and that nothing else touches until
    /// its `done`.
    pub unsafe fn feed<'a>(&mut self, feed: &mut dyn Feed<'a>) {
        // SAFETY: asked of the caller.
        unsafe { self.machine.feed(feed, &mut self.single) }
    }
}

impl Blocks for Lanes {
    unsafe fn run(&mut self, jobs: &[Job], done: &mut dyn FnMut(usize, u64)) {
        // SAFETY: asked of the caller.
        unsafe {
            if jobs.len() < MANY {
                self.single.run(jobs, done)
            } else {
                self.feed(&mut List { jobs, given: 0, done })
            }
        }
    }
}

/// No other processor has registers in `registers` yet: there are no lanes, and no block leaves them.
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
mod elsewhere {
    use crate::single::OpenBlock;

    pub fn best() -> Option<Box<dyn super::Machine>> {
        None
    }

    /// A block that has left the lanes. There are none here.
    pub struct Begun(std::convert::Infallible);

    impl Begun {
        /// See the one of the processors that have lanes.
        pub fn open(self, _to: &mut OpenBlock) -> usize {
            match self.0 {}
        }
    }
}
