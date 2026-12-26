//! The general way on files of every kind: sound, damaged, cut, or made to cost much. All of them are made here, by an encoder that has
//! every option of the standard (`maker`).

mod block_machine;
mod bounds;
mod completeness;
pub mod counting;
mod damaged;
mod every_option;
mod foreign;
mod hollow;
mod lookalikes;
pub mod maker;
mod odd_packets;
mod repair;
mod room;
mod steps;
mod tile_memory;

use super::{Decoder, Made, Want};
use crate::block::{Blocks, Job};
use crate::picture::{Error, Limits};
use crate::single;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};

const PROOF: Want = Want { mips: false, proof: true };
const ALL: Want = Want { mips: true, proof: true };

/// A machine that leaves noise where it says that it wrote nothing: that is for nobody to read. It is given no job that it may refuse.
#[derive(Default)]
struct Untidy(single::Decoder);

impl Blocks for Untidy {
    unsafe fn run(&mut self, jobs: &[Job], done: &mut dyn FnMut(usize, u64)) {
        for job in jobs {
            assert!(
                job.in_bounds(),
                "{} x {}, {} passes in {} planes",
                job.w,
                job.h,
                job.passes,
                job.planes
            );
            // SAFETY: the cell is the machine's own until `done`, as the caller vouches
            unsafe { (*job.out).0.fill(0x5A5A) }
        }
        // SAFETY: as the caller vouches
        unsafe { self.0.run(jobs, done) }
    }
}

/// The decoder of a thread that has one picture to make, by the general way alone.
#[derive(Default)]
struct Reader {
    general: Decoder,
    blocks: Untidy,
}

impl Reader {
    fn read(&mut self, file: &[u8], discard: u32, want: Want) -> Result<(Made, Vec<u8>), Error> {
        self.read_within(&Limits::default(), file, discard, want)
    }

    fn read_within(&mut self, limits: &Limits, file: &[u8], discard: u32, want: Want) -> Result<(Made, Vec<u8>), Error> {
        let mut pixels = vec![];
        let made = self.general.decode(file, discard, want, limits, &mut self.blocks, &mut pixels)?;
        Ok((made, pixels))
    }
}

/// Where the tile-parts of a sound file are, by its markers.
fn parts(file: &[u8]) -> Vec<Range<usize>> {
    let number = |at: usize, size: usize| file[at..at + size].iter().fold(0, |number, &byte| number << 8 | usize::from(byte));
    let start = file.windows(4).position(|four| four == [0xFF, 0x4F, 0xFF, 0x51]);
    let mut at = start.expect("a codestream") + 2;
    while number(at, 2) != 0xFF90 {
        at += 2 + number(at + 2, 2);
    }
    let mut parts = vec![];
    while number(at, 2) == 0xFF90 {
        let length = number(at + 6, 4);
        let end = if length == 0 { file.len() - 2 } else { at + length };
        parts.push(at..end);
        at = end;
    }
    parts
}

/// Gives the numbers below `count` to `test`, on a few threads that have a reader each. Fails with what it complains of.
#[track_caller]
fn check_all(count: usize, test: impl Fn(&mut Reader, usize) -> Option<String> + Sync) {
    let (next, complaints) = (AtomicUsize::new(0), Mutex::new(vec![]));
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let mut reader = Reader::default();
                while let Some(number) = Some(next.fetch_add(1, Relaxed)).filter(|&number| number < count) {
                    let complaint = test(&mut reader, number);
                    complaints.lock().unwrap_or_else(PoisonError::into_inner).extend(complaint);
                }
            });
        }
    });
    let complaints = complaints.into_inner().unwrap_or_else(PoisonError::into_inner);
    let some = &complaints[..complaints.len().min(10)];
    assert!(complaints.is_empty(), "{} of {count}: {some:#?}", complaints.len());
}
