//! Files read and written at a place, by several threads at once.
//!
//! On Windows the data go past the system's cache when the drive is fast
//! ([`speed`]). On an NVMe drive (990 PRO) a megabyte read that way costs
//! 0.03 ms of processor instead of 0.2, a megabyte written 0.03 instead of
//! 0.3, and nothing is left for the system to write later. Two traps:
//!
//! - A handle opened the plain way serves one thread at a time: 2.3 GB/s
//!   whatever the number of threads, against 7.1. So every handle is opened for
//!   overlapped calls.
//! - A file that somebody reads through the cache serves the direct readers one
//!   by one: 0.55 GB/s by 64 KB. So a folder is read in one way by all viewers.
//!
//! On the other systems the data go through the cache: nothing was measured
//! there that says better.
//!
//! A disk may also not answer at all, for a while (`silence`): on Windows a
//! thread can leave its read there and go on ([`Disk::read_within`]).

pub mod speed;
#[cfg(unix)]
#[path = "disk/unix.rs"]
mod system;
#[cfg(windows)]
#[path = "disk/windows.rs"]
mod system;

use crate::pages::Pages;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
pub use system::Adrift;

/// Whether this system has a way past its cache.
pub const DIRECT: bool = cfg!(windows);

/// An open file.
pub struct Disk(Arc<File>);

/// How a file is opened.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// To read, whoever else reads or writes.
    Read,
    /// To write, made if it is not there; others may read, write and delete.
    Write,
    /// To write a file that is there, as the only one that writes: refused
    /// (`ErrorKind::ResourceBusy`) while somebody else does.
    Alone,
    /// The same for a file that is not there yet.
    New,
}

impl Disk {
    /// `direct`: past the system's cache. Every place, length and buffer is
    /// then a multiple of [`crate::pages::PAGE`].
    pub fn open(path: &Path, way: Way, direct: bool) -> io::Result<Disk> {
        let mut options = OpenOptions::new();
        options
            .read(true)
            .write(way != Way::Read)
            .create(way == Way::Write)
            .create_new(way == Way::New);
        system::open(options, path, way, direct).map(|file| Disk(Arc::new(file)))
    }

    pub fn len(&self) -> io::Result<u64> {
        Ok(self.0.metadata()?.len())
    }

    pub fn cut(&self, len: u64) -> io::Result<()> {
        self.0.set_len(len)
    }

    /// Fills `out` from the place `at`, or fails; in `pieces` calls that are
    /// all under way at once, where the system can.
    pub fn read(&self, at: u64, out: &mut [u8], pieces: usize) -> io::Result<()> {
        system::read(&self.0, at, out, pieces)
    }

    /// The same for the first `len` bytes of `pages`, which come back, and for so
    /// long at most. None: the disk refuses; else it has not answered in that
    /// time, and what it may still write in is in [`Adrift`].
    pub fn read_within(&self, at: u64, pages: Pages, len: usize, pieces: usize, time: Duration) -> Result<Pages, Option<Adrift>> {
        system::read_within(&self.0, at, pages, len, pieces, time)
    }

    /// How many have the file: this, and the reads that were given up.
    #[cfg(all(test, windows))]
    pub fn holders(&self) -> usize {
        Arc::strong_count(&self.0)
    }

    pub fn write(&self, at: u64, data: &[u8]) -> io::Result<()> {
        #[cfg(test)]
        let data = &data[..full::room(data.len())];
        system::write(&self.0, at, data)?;
        #[cfg(test)]
        full::check()?;
        Ok(())
    }
}

/// A disk that gets full after so many bytes: the write that meets the end is
/// cut there.
#[cfg(test)]
pub mod full {
    use std::cell::RefCell;
    use std::io;

    #[derive(Default)]
    struct State {
        /// Bytes it still takes; None: as many as come.
        left: Option<usize>,
        met: bool,
        written: usize,
        ends: Vec<usize>,
    }

    thread_local! {
        static DISK: RefCell<State> = RefCell::default();
    }

    /// From now on, for the writes of this thread.
    pub fn after(bytes: Option<usize>) {
        DISK.set(State {
            left: bytes,
            ..State::default()
        });
    }

    /// After how many bytes each write of this thread ended since then.
    pub fn ends() -> Vec<usize> {
        DISK.take().ends
    }

    /// How much of `want` bytes there is room for.
    pub fn room(want: usize) -> usize {
        DISK.with_borrow_mut(|disk| {
            let got = disk.left.map_or(want, |left| left.min(want));
            disk.left = disk.left.map(|left| left - got);
            disk.met = got < want;
            disk.written += got;
            disk.ends.push(disk.written);
            got
        })
    }

    pub fn check() -> io::Result<()> {
        if DISK.with_borrow(|disk| disk.met) {
            Err(io::ErrorKind::StorageFull.into())
        } else {
            Ok(())
        }
    }
}
