//! Linux and macOS: the standard library alone, through the system's cache.

use super::Way;
use crate::pages::Pages;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub fn open(options: OpenOptions, path: &Path, way: Way, _direct: bool) -> io::Result<File> {
    let file = options.open(path)?;
    if matches!(way, Way::Alone | Way::New) {
        // (`flock`: it holds back those who ask for it, not the readers, and
        // goes with the file, closed or its process dead)
        if file.try_lock().is_err() {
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
