//! Linux and macOS: the standard library alone, through the system's cache.

use super::{Disk, Way};
use crate::pages::Pages;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub fn open(options: OpenOptions, path: &Path, way: Way, _direct: bool) -> io::Result<File> {
    let file = options.open(path)?;
    if matches!(way, Way::Alone | Way::New) {
        // (`flock`: it holds back those who ask for it, not the readers, and
        // goes with the last copy of the file, closed or its process dead)
        if let Err(e) = file.try_lock() {
            // (on a drive where files cannot be held, nobody could remove it later)
            if way == Way::New && matches!(e, TryLockError::Error(_)) {
                let _ = std::fs::remove_file(path);
            }
            return Err(io::ErrorKind::ResourceBusy.into());
        }
        // removed by another viewer between the two calls, it is no longer the
        // file of this name
        if std::fs::metadata(path)?.ino() != file.metadata()?.ino() {
            return Err(io::ErrorKind::NotFound.into());
        }
    }
    Ok(file)
}

/// What this viewer leaves can be taken at once: a process that it is starting has a
/// copy of each open file until its own program begins.
impl Drop for Disk {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub fn read(file: &File, at: u64, out: &mut [u8], _pieces: usize) -> io::Result<()> {
    file.read_exact_at(out, at)
}

pub fn write(file: &File, at: u64, data: &[u8]) -> io::Result<()> {
    file.write_all_at(data, at)
}

/// Nothing here gives up a read that the system has begun: this one is waited
/// for, whatever it takes.
pub fn read_within(
    file: &Arc<File>,
    at: u64,
    mut pages: Pages,
    len: usize,
    pieces: usize,
    _time: Duration,
) -> Result<Pages, Option<Adrift>> {
    let read = read(file, at, &mut pages[..len], pieces);
    read.map(|()| pages).map_err(|_| None)
}

/// A read that was given up: there is none.
pub enum Adrift {}

impl Adrift {
    pub fn is_over(&self) -> bool {
        match *self {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Folder;

    #[test]
    fn a_copy_does_not_hold_what_is_closed() {
        let folder = Folder::new("copy");
        let path = folder.path().join("file");
        let held = Disk::open(&path, Way::New, false).unwrap();
        let _copy = held.0.try_clone().unwrap();
        assert!(Disk::open(&path, Way::Alone, false).is_err());
        drop(held);
        assert!(Disk::open(&path, Way::Alone, false).is_ok());
    }
}
