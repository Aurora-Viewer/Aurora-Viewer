//! A file kept on the PC from one start to the next (the planet's land, the
//! guide's regions): read and written on its save thread (`saves`), never on
//! the frame.

use crossbeam_channel::{Receiver, TryRecvError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A file is written at most this often while what it holds grows.
const EVERY: Duration = Duration::from_secs(5);
/// What a write could not keep (a full disk) is written again after this.
const RETRY: Duration = Duration::from_secs(60);

/// What the log calls a file: its name, not the user's folders.
fn name(file: &Path) -> impl std::fmt::Display + '_ {
    file.file_name().unwrap_or_default().display()
}

/// Reads a file, after its saves under way: what `parse` makes of its bytes
/// (none without the file) comes in later (`answer`).
pub fn read<T: Default + Send + 'static>(file: PathBuf, parse: impl FnOnce(&[u8]) -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    crate::saves::in_turn(file.clone(), move || {
        let bytes = std::fs::read(&file).unwrap_or_else(|e| {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("planet: {} could not be read: {e}", name(&file));
            }
            Vec::new()
        });
        let _ = tx.send(parse(&bytes));
    });
    rx
}

/// What the file held, once it is read.
pub fn answer<T: Default>(reading: &Receiver<T>) -> Option<T> {
    match reading.try_recv() {
        Ok(kept) => Some(kept),
        Err(TryRecvError::Empty) => None,
        // its thread is gone: as without the file
        Err(TryRecvError::Disconnected) => Some(T::default()),
    }
}

/// The writes of a file: how often, and whether they went through.
#[derive(Debug, Default)]
pub struct Writes {
    /// Not written again before this.
    next: Option<Instant>,
    /// Raised by the save thread when a write failed.
    failed: Arc<AtomicBool>,
}

impl Writes {
    /// Whether what is new may be written now.
    pub fn due(&self, now: Instant) -> bool {
        self.next.is_none_or(|t| now >= t)
    }

    /// Whether a write failed since this was last asked: what it held is
    /// still to be written, after a while.
    pub fn failed(&mut self, now: Instant) -> bool {
        let failed = self.failed.swap(false, Ordering::Relaxed);
        if failed {
            self.next = Some(now + RETRY);
        }
        failed
    }

    /// Writes the whole file, off the frame.
    pub fn write(&mut self, file: PathBuf, bytes: Vec<u8>, now: Instant) {
        self.next = Some(now + EVERY);
        let failed = self.failed.clone();
        crate::saves::replace(file.clone(), move || {
            let folder = file.parent().map_or(Ok(()), std::fs::create_dir_all);
            if let Err(e) = folder.and_then(|()| crate::atomic_file::write(&file, &bytes)) {
                log::warn!("planet: {} could not be kept: {e}", name(&file));
                failed.store(true, Ordering::Relaxed);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_that_failed_is_made_again_later() {
        let folder = crate::settings::cache_dir().join("kept-file-test");
        let _ = std::fs::remove_dir_all(&folder);
        let _ = std::fs::remove_file(&folder);
        std::fs::create_dir_all(folder.parent().expect("a folder")).expect("the tests' folder");
        // a file where its folder should be: nothing can be written there
        std::fs::write(&folder, b"").expect("written");
        let file = folder.join("land.bin");
        let done = || assert!(crate::saves::wait_for(&file, crate::saves::BEFORE_READ));
        let t0 = Instant::now();
        let mut writes = Writes::default();
        assert!(writes.due(t0) && !writes.failed(t0));
        writes.write(file.clone(), vec![1, 2], t0);
        done();
        assert!(!writes.due(t0) && writes.due(t0 + EVERY));
        // told once, and tried again a minute later rather than every time
        let t1 = t0 + EVERY;
        assert!(writes.failed(t1) && !writes.failed(t1));
        assert!(!writes.due(t1 + EVERY) && writes.due(t1 + RETRY));
        std::fs::remove_file(&folder).expect("removed");
        writes.write(file.clone(), vec![1, 2], t1 + RETRY);
        done();
        assert!(!writes.failed(t1 + RETRY));
        assert_eq!(std::fs::read(&file).expect("kept"), [1, 2]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_is_read_after_its_writes_and_a_missing_one_is_empty() {
        let file = crate::settings::cache_dir().join("kept-file-read-test.txt");
        let _ = std::fs::remove_file(&file);
        let wait = |reading: Receiver<Vec<u8>>| {
            assert!(crate::saves::wait_for(&file, crate::saves::BEFORE_READ));
            answer(&reading).expect("read")
        };
        assert!(wait(read(file.clone(), <[u8]>::to_vec)).is_empty());
        Writes::default().write(file.clone(), vec![7], Instant::now());
        assert_eq!(wait(read(file.clone(), <[u8]>::to_vec)), [7]);
        let _ = std::fs::remove_file(&file);
        // the thread that read it died
        let (tx, rx) = crossbeam_channel::bounded::<Vec<u8>>(1);
        assert_eq!(answer(&rx), None);
        drop(tx);
        assert_eq!(answer(&rx), Some(Vec::new()));
    }
}
