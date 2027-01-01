// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfavoritesbar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! A save that a refused write does not lose: the change stays owed, it is
//! tried again a little later, then less and less often, and once more when
//! the viewer closes. The rule of the omnifilter's writer (`omnifilter.rs`,
//! `write_failed`), for the files written by a thread of their own.
//!
//! The Legacy Viewer writes such files once and keeps the change in memory:
//! LLFavoritesOrderStorage::saveFavoritesRecord leaves `mSaveOnExit` set when
//! `stored_favorites.xml` does not open, and destroyClass writes it again at
//! exit (indra/newview/llfavoritesbar.cpp). Here the change is also tried
//! again during the session, so a file held for a moment by another program
//! (an antivirus, the indexer) or a folder that refuses writes for a while
//! does not wait for the exit.

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The wait before the first try again: the omnifilter's 5 s.
const FIRST_WAIT: Duration = Duration::from_secs(5);
/// The longest wait between two tries of a save that keeps failing.
const LONGEST_WAIT: Duration = Duration::from_secs(300);

/// When a save that failed is tried again: after `first`, then twice as
/// long after each new failure, `longest` at most.
#[derive(Clone, Copy, Debug)]
pub struct Backoff {
    first: Duration,
    longest: Duration,
    wait: Duration,
    next: Option<Instant>,
}

impl Default for Backoff {
    fn default() -> Self {
        Backoff::new(FIRST_WAIT, LONGEST_WAIT)
    }
}

impl Backoff {
    pub fn new(first: Duration, longest: Duration) -> Self {
        Backoff {
            first,
            longest: longest.max(first),
            wait: Duration::ZERO,
            next: None,
        }
    }

    /// A write did not reach the disk: the next try waits longer.
    pub fn failed(&mut self, now: Instant) -> Duration {
        self.wait = (self.wait * 2).clamp(self.first, self.longest);
        self.next = Some(now + self.wait);
        self.wait
    }

    /// A write reached the disk: the next failure waits `first` again.
    pub fn succeeded(&mut self) {
        self.wait = Duration::ZERO;
        self.next = None;
    }

    /// A write may be made now: none failed, or the wait is over.
    pub fn due(&self, now: Instant) -> bool {
        self.next.is_none_or(|t| now >= t)
    }

    /// The time left before the next try (zero when it is due).
    pub fn left(&self, now: Instant) -> Duration {
        self.next.map_or(Duration::ZERO, |t| t.saturating_duration_since(now))
    }
}

/// A thread that runs a save each time it is asked to, and again, waiting
/// longer each time, as long as it fails. The save reads what it has to
/// write from its owner's state (a queue of changes, a snapshot): it is
/// asked once per change, and a run writes every change owed so far.
/// Dropped (the viewer closing, the account logging out), it runs the save
/// once more if something is still owed, and waits for that run.
pub struct Retrying {
    asks: Option<Sender<()>>,
    worker: Option<JoinHandle<()>>,
    /// Closed when the thread ends ([`Retrying::finish_within`]).
    ended: Receiver<()>,
}

impl Retrying {
    /// `what` names the file in the log.
    pub fn start(name: &str, what: &'static str, save: impl FnMut() -> std::io::Result<()> + Send + 'static) -> Option<Self> {
        Self::start_with(name, what, Backoff::default(), save)
    }

    fn start_with(
        name: &str,
        what: &'static str,
        mut backoff: Backoff,
        mut save: impl FnMut() -> std::io::Result<()> + Send + 'static,
    ) -> Option<Self> {
        let (asks, asked) = crossbeam_channel::unbounded::<()>();
        let (running, ended) = crossbeam_channel::bounded::<()>(0);
        let worker = std::thread::Builder::new().name(name.into()).spawn(move || {
            // dropped when the thread returns (or unwinds): `ended` closes
            let _running = running;
            let mut owed = false;
            loop {
                let got = if owed {
                    match asked.recv_timeout(backoff.left(Instant::now())) {
                        Ok(()) | Err(RecvTimeoutError::Timeout) => true,
                        Err(RecvTimeoutError::Disconnected) => false,
                    }
                } else {
                    asked.recv().is_ok()
                };
                if !got {
                    // the owner is gone: the last try, as at exit
                    if owed && let Err(error) = save() {
                        log::warn!("{what} not saved at exit: {error}");
                    }
                    return;
                }
                asked.try_iter().for_each(drop);
                owed = true;
                let now = Instant::now();
                if !backoff.due(now) {
                    continue;
                }
                match save() {
                    Ok(()) => {
                        owed = false;
                        backoff.succeeded();
                    }
                    Err(error) => {
                        // counted from here: a write can take longer to fail
                        // than the wait itself
                        let wait = backoff.failed(Instant::now());
                        log::warn!("{what} not saved ({error}); tried again in {} s", wait.as_secs());
                    }
                }
            }
        });
        match worker {
            Ok(worker) => Some(Retrying {
                asks: Some(asks),
                worker: Some(worker),
                ended,
            }),
            Err(error) => {
                log::warn!("cannot start the writer of the {what}: {error}");
                None
            }
        }
    }

    /// Something changed: save it now, or at the next try if the last
    /// one failed a moment ago.
    pub fn ask(&self) {
        if let Some(asks) = &self.asks {
            let _ = asks.send(());
        }
    }

    /// As when it is dropped (the last try of what is still owed), waiting
    /// `timeout` at most: true when the thread ended within it. Past it, the
    /// thread is left to end on its own, and the viewer closes without it: a
    /// write stalled on a disk that does not answer must not hold the exit,
    /// as `saves::wait` bounds the save threads' (#3466). A write the
    /// process ends in the middle of leaves the file as it was
    /// (`atomic_file`: a temporary file renamed over it).
    pub fn finish_within(mut self, timeout: Duration) -> bool {
        self.asks.take();
        let Some(worker) = self.worker.take() else {
            return true;
        };
        match self.ended.recv_timeout(timeout) {
            Err(RecvTimeoutError::Timeout) => false,
            // (nothing is ever sent: closed, the thread has returned)
            Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                let _ = worker.join();
                true
            }
        }
    }
}

impl Drop for Retrying {
    fn drop(&mut self) {
        self.asks.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// The loop of a writer thread that saves whole states (a list, a map):
/// the newest one received is written. A refused one stays owed and is
/// tried again, waiting longer each time ([`Backoff`]); a newer one that
/// comes meanwhile takes its place and waits for the same try. When the
/// channel closes (its owner dropped: a logout, the exit) the state still
/// owed is tried once more, then the loop returns.
pub fn write_latest<T>(what: &'static str, received: &crossbeam_channel::Receiver<T>, save: impl FnMut(&T) -> std::io::Result<()>) {
    write_latest_with(what, received, None, Backoff::default(), save);
}

/// The same, starting with a state already `owed`, if any.
pub fn write_owed_then_latest<T>(
    what: &'static str,
    owed: Option<T>,
    received: &crossbeam_channel::Receiver<T>,
    save: impl FnMut(&T) -> std::io::Result<()>,
) {
    write_latest_with(what, received, owed, Backoff::default(), save);
}

fn write_latest_with<T>(
    what: &'static str,
    received: &crossbeam_channel::Receiver<T>,
    mut owed: Option<T>,
    mut backoff: Backoff,
    mut save: impl FnMut(&T) -> std::io::Result<()>,
) {
    loop {
        let next = match &owed {
            None => match received.recv() {
                Ok(state) => Some(state),
                Err(_) => return,
            },
            Some(state) => match received.recv_timeout(backoff.left(Instant::now())) {
                Ok(newer) => Some(newer),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => {
                    if let Err(error) = save(state) {
                        log::warn!("{what} not saved at exit: {error}");
                    }
                    return;
                }
            },
        };
        if let Some(mut state) = next {
            while let Ok(newer) = received.try_recv() {
                state = newer;
            }
            owed = Some(state);
        }
        let now = Instant::now();
        let Some(state) = owed.as_ref().filter(|_| backoff.due(now)) else {
            continue;
        };
        match save(state) {
            Ok(()) => {
                owed = None;
                backoff.succeeded();
            }
            Err(error) => {
                // counted from here: a write can take longer to fail than
                // the wait itself
                let wait = backoff.failed(Instant::now());
                log::warn!("{what} not saved ({error}); tried again in {} s", wait.as_secs());
            }
        }
    }
}

/// How long the viewer closing waits for the last try of a refused write
/// ([`OnDemand::finish`]), as for the settings (`settings::save_before_exit`).
const EXIT_WAIT: Duration = Duration::from_secs(3);

/// The [`Retrying`] of a file whose owed changes a `static` keeps (the
/// account list, the word lists): started at the first refused write, and
/// ended with its last try by [`OnDemand::finish`] when the viewer closes
/// (a `static` is never dropped).
pub struct OnDemand {
    name: &'static str,
    what: &'static str,
    retrying: parking_lot::Mutex<Option<Retrying>>,
}

impl OnDemand {
    pub const fn new(name: &'static str, what: &'static str) -> Self {
        OnDemand {
            name,
            what,
            retrying: parking_lot::Mutex::new(None),
        }
    }

    /// A write was refused: `save` writes what is owed, now on its thread
    /// and again until it goes through (the first `save` given stays).
    pub fn ask(&self, save: impl FnMut() -> std::io::Result<()> + Send + 'static) {
        let mut retrying = self.retrying.lock();
        if retrying.is_none() {
            *retrying = Retrying::start(self.name, self.what, save);
        }
        if let Some(retrying) = retrying.as_ref() {
            retrying.ask();
        }
    }

    /// The viewer closing: what is still owed is tried once more, and
    /// waited for [`EXIT_WAIT`] at most: a disk that no longer answers does
    /// not keep the viewer from closing.
    pub fn finish(&self) {
        if !self.finish_within(EXIT_WAIT) {
            log::warn!(
                "{}: the last try of a refused write still runs after {EXIT_WAIT:?}; the viewer closes without it",
                self.what
            );
        }
    }

    /// [`OnDemand::finish`], waiting `timeout` at most
    /// ([`Retrying::finish_within`]): true when the last try ended within
    /// it, or none was needed.
    pub fn finish_within(&self, timeout: Duration) -> bool {
        let retrying = self.retrying.lock().take();
        retrying.is_none_or(|retrying| retrying.finish_within(timeout))
    }
}

/// Whole files written by the frame or a caller's thread, whose refused
/// write keeps its bytes, the latest per file: tried again by a thread
/// ([`OnDemand`]) and once more by [`OwedFiles::finish`] at exit. A later
/// write of the same file that goes through drops the older bytes owed.
/// A refused removal is owed the same way, without bytes.
pub struct OwedFiles {
    /// Held while they are written.
    files: parking_lot::Mutex<Vec<Owed>>,
    /// The same, to be read: never held while the disk is waited for (a
    /// login reads it on the frame thread).
    kept: parking_lot::Mutex<Vec<Owed>>,
    /// The file being written or removed, for the exit's warning: `files` is
    /// held as long as it lasts.
    writing: parking_lot::Mutex<Option<std::path::PathBuf>>,
    retry: OnDemand,
}

/// A file and what it is to hold; `None`: it goes.
type Owed = (std::path::PathBuf, Option<std::sync::Arc<Vec<u8>>>);

impl OwedFiles {
    pub const fn new(name: &'static str, what: &'static str) -> Self {
        OwedFiles {
            files: parking_lot::Mutex::new(Vec::new()),
            kept: parking_lot::Mutex::new(Vec::new()),
            writing: parking_lot::Mutex::new(None),
            retry: OnDemand::new(name, what),
        }
    }

    /// `bytes` written as `path` now (its folder made if needed), or kept
    /// to be written later: the error says it was refused, and kept.
    pub fn write(&'static self, path: &std::path::Path, bytes: Vec<u8>) -> std::io::Result<()> {
        self.settle(path, Some(bytes))
    }

    /// The file goes, now or later like a write, with what is still owed for
    /// it: no later try brings it back.
    pub fn remove(&'static self, path: &std::path::Path) -> std::io::Result<()> {
        self.settle(path, None)
    }

    /// The error is that of `path` alone: another file still refused is
    /// only tried again.
    fn settle(&'static self, path: &std::path::Path, bytes: Option<Vec<u8>>) -> std::io::Result<()> {
        let mut files = self.files.lock();
        files.retain(|(p, _)| p != path);
        files.push((path.to_owned(), bytes.map(std::sync::Arc::new)));
        self.kept.lock().clone_from(&files);
        let mut refused = self.write_all(&mut files);
        drop(files);
        if !refused.is_empty() {
            self.retry.ask(move || self.write_again());
        }
        match refused.iter().position(|(p, _)| p == path) {
            Some(own) => Err(refused.swap_remove(own).1),
            None => Ok(()),
        }
    }

    /// Whether `path` is still to be removed: a read of it should see none.
    pub fn removal_owed(&self, path: &std::path::Path) -> bool {
        self.kept.lock().iter().any(|(p, b)| p == path && b.is_none())
    }

    /// The bytes still owed for `path`: what a read of it should see.
    pub fn owed(&self, path: &std::path::Path) -> Option<Vec<u8>> {
        let kept = self.kept.lock().iter().find(|(p, _)| p == path).and_then(|(_, b)| b.clone());
        kept.map(|bytes| bytes.to_vec())
    }

    /// The viewer closing: what is still owed is tried once more
    /// ([`OnDemand::finish`]), and the warning names the file it stopped on.
    pub fn finish(&self) {
        if !self.finish_within(EXIT_WAIT) {
            log::warn!(
                "{}: the last try of a refused write still runs after {EXIT_WAIT:?}, on {:?}; the viewer closes without it",
                self.retry.what,
                self.writing()
            );
        }
    }

    /// The file being written or removed now, if any.
    fn writing(&self) -> Option<std::path::PathBuf> {
        self.writing.lock().clone()
    }

    /// [`OwedFiles::finish`], waiting `timeout` at most
    /// ([`Retrying::finish_within`]): true when the last try ended within
    /// it, or none was needed.
    pub fn finish_within(&self, timeout: Duration) -> bool {
        self.retry.finish_within(timeout)
    }

    /// Each owed file written or removed; the ones refused stay owed, and
    /// are given with their errors.
    fn write_all(&self, files: &mut Vec<Owed>) -> Vec<(std::path::PathBuf, std::io::Error)> {
        let mut refused = Vec::new();
        files.retain(|(path, bytes)| {
            *self.writing.lock() = Some(path.clone());
            let written = match bytes {
                Some(bytes) => path
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| crate::atomic_file::write(path, bytes)),
                None => match std::fs::remove_file(path) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    gone => gone,
                },
            };
            match written {
                Ok(()) => false,
                Err(error) => {
                    let error = std::io::Error::new(error.kind(), format!("{}: {error}", path.display()));
                    refused.push((path.clone(), error));
                    true
                }
            }
        });
        *self.writing.lock() = None;
        self.kept.lock().clone_from(files);
        refused
    }

    /// The retry's run: what is owed tried once more, the first refusal
    /// given.
    fn write_again(&self) -> std::io::Result<()> {
        let mut refused = self.write_all(&mut self.files.lock());
        if refused.is_empty() {
            Ok(())
        } else {
            Err(refused.swap_remove(0).1)
        }
    }

    /// The retry's run, at once (the tests).
    #[cfg(test)]
    pub fn retry_now(&self) {
        let _ = self.write_again();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn the_wait_doubles_up_to_the_longest_and_starts_again_after_a_success() {
        let mut b = Backoff::default();
        let t = Instant::now();
        assert!(b.due(t));
        assert_eq!(b.failed(t), Duration::from_secs(5));
        assert!(!b.due(t + Duration::from_secs(4)));
        assert!(b.due(t + Duration::from_secs(5)));
        assert_eq!(b.failed(t), Duration::from_secs(10));
        for _ in 0..10 {
            b.failed(t);
        }
        assert_eq!(b.failed(t), Duration::from_secs(300));
        assert_eq!(b.left(t), Duration::from_secs(300));
        b.succeeded();
        assert!(b.due(t));
        assert_eq!(b.failed(t), Duration::from_secs(5));
    }

    /// A save that is refused twice then goes through: tried again by
    /// itself, without another change asking for it.
    #[test]
    fn a_refused_save_is_tried_again_until_it_goes_through() {
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = runs.clone();
        let retrying = Retrying::start_with(
            "aurora-test-retry",
            "test file",
            Backoff::new(Duration::from_millis(5), Duration::from_millis(20)),
            move || match counted.fetch_add(1, Ordering::SeqCst) {
                0 | 1 => Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
                _ => Ok(()),
            },
        )
        .expect("thread");
        retrying.ask();
        let deadline = Instant::now() + Duration::from_secs(10);
        while runs.load(Ordering::SeqCst) < 3 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        // gone through: nothing owed, no try at exit
        drop(retrying);
        assert_eq!(runs.load(Ordering::SeqCst), 3);
    }

    /// A state refused twice then written, a newer state sent during the
    /// wait taking its place: the newest is what reaches the disk.
    #[test]
    fn the_latest_state_is_written_once_the_refusals_end() {
        let (send, received) = crossbeam_channel::unbounded::<u32>();
        let written = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let disk = written.clone();
        let tries = Arc::new(AtomicUsize::new(0));
        let counted = tries.clone();
        let worker = std::thread::spawn(move || {
            write_latest_with(
                "test state",
                &received,
                None,
                Backoff::new(Duration::from_millis(5), Duration::from_millis(20)),
                move |state| {
                    if counted.fetch_add(1, Ordering::SeqCst) < 2 {
                        return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
                    }
                    disk.lock().push(*state);
                    Ok(())
                },
            )
        });
        send.send(1).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while tries.load(Ordering::SeqCst) < 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        send.send(2).unwrap();
        while written.lock().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(send);
        worker.join().unwrap();
        assert_eq!(*written.lock(), [2]);
    }

    /// A state owed from the start, refused at first and with no change after
    /// it, is written all the same.
    #[test]
    fn a_state_owed_from_the_start_is_tried_until_it_is_written() {
        let (send, received) = crossbeam_channel::unbounded::<u32>();
        let (written, disk) = crossbeam_channel::unbounded();
        let worker = std::thread::spawn(move || {
            let mut tries = 0;
            let quick = Backoff::new(Duration::from_millis(5), Duration::from_millis(20));
            write_latest_with("test state", &received, Some(1), quick, move |state| {
                tries += 1;
                if tries < 3 {
                    return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
                }
                written.send((*state, tries)).map_err(std::io::Error::other)
            })
        });
        assert_eq!(disk.recv_timeout(Duration::from_secs(10)), Ok((1, 3)));
        drop(send);
        worker.join().unwrap();
        assert!(disk.try_recv().is_err(), "once");
    }

    /// A write that takes longer to fail than the wait is not tried again at
    /// once: the wait starts when it fails.
    #[test]
    fn the_wait_starts_when_the_write_fails() {
        const WAIT: Duration = Duration::from_millis(30);
        let (send, received) = crossbeam_channel::unbounded::<u32>();
        let (waited, gap) = crossbeam_channel::bounded(1);
        let worker = std::thread::spawn(move || {
            let mut failed: Option<Instant> = None;
            write_latest_with("test state", &received, None, Backoff::new(WAIT, WAIT), move |_| match failed {
                None => {
                    std::thread::sleep(WAIT * 2);
                    failed = Some(Instant::now());
                    Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
                }
                Some(failed) => {
                    let _ = waited.send(failed.elapsed());
                    Ok(())
                }
            })
        });
        send.send(1).unwrap();
        assert!(gap.recv_timeout(Duration::from_secs(60)).expect("tried again") >= WAIT);
        drop(send);
        worker.join().unwrap();
    }

    /// A state still refused when the channel closes is tried once more.
    #[test]
    fn a_state_still_owed_is_tried_once_more_when_the_channel_closes() {
        let (send, received) = crossbeam_channel::unbounded::<u32>();
        let tries = Arc::new(AtomicUsize::new(0));
        let counted = tries.clone();
        let worker = std::thread::spawn(move || {
            write_latest_with(
                "test state",
                &received,
                None,
                Backoff::new(Duration::from_secs(60), Duration::from_secs(60)),
                move |_| {
                    counted.fetch_add(1, Ordering::SeqCst);
                    Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
                },
            )
        });
        send.send(1).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while tries.load(Ordering::SeqCst) < 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(send);
        worker.join().unwrap();
        assert_eq!(tries.load(Ordering::SeqCst), 2);
    }

    /// A file whose folder refuses writes (a file stands in its place): its
    /// bytes are kept and read back, a retry writes them once the folder
    /// is free, nothing owed then.
    #[test]
    fn an_owed_file_is_kept_read_back_and_written_later() {
        static FILES: OwedFiles = OwedFiles::new("aurora-test-owed", "test file");
        let root = std::env::temp_dir().join(format!("aurora-owed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let folder = root.join("account");
        std::fs::write(&folder, b"in the way").unwrap();
        let path = folder.join("state.json");
        assert!(FILES.write(&path, b"old".to_vec()).is_err());
        assert!(FILES.write(&path, b"new".to_vec()).is_err());
        assert_eq!(FILES.owed(&path).as_deref(), Some(&b"new"[..]), "the latest only");
        std::fs::remove_file(&folder).unwrap();
        FILES.retry_now();
        assert_eq!(FILES.owed(&path), None);
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        // one file refused is not the failure of another, and what is owed is
        // read while the files are being written
        let blocked = root.join("in the way").join("state.json");
        std::fs::write(root.join("in the way"), b"").unwrap();
        assert!(FILES.write(&blocked, b"blocked".to_vec()).is_err());
        assert!(FILES.write(&path, b"newest".to_vec()).is_ok());
        {
            let _writing = FILES.files.lock();
            assert_eq!(FILES.owed(&blocked).as_deref(), Some(&b"blocked"[..]));
            assert!(FILES.owed(&path).is_none() && !FILES.removal_owed(&blocked));
        }
        std::fs::remove_file(root.join("in the way")).unwrap();
        FILES.retry_now();
        assert_eq!(std::fs::read(&blocked).unwrap(), b"blocked");
        // a removal the system refuses (a folder of that name) is owed too
        let held = root.join("held");
        std::fs::create_dir(&held).unwrap();
        assert!(FILES.remove(&held).is_err());
        assert!(FILES.removal_owed(&held) && FILES.owed(&held).is_none());
        {
            // (the retry's thread must not find it gone in between)
            let _files = FILES.files.lock();
            std::fs::remove_dir(&held).unwrap();
            std::fs::write(&held, b"old").unwrap();
        }
        FILES.retry_now();
        assert!(!held.exists() && !FILES.removal_owed(&held));
        // a newer write takes its place
        std::fs::create_dir(&held).unwrap();
        assert!(FILES.remove(&held).is_err());
        std::fs::remove_dir(&held).unwrap();
        FILES.write(&held, b"newer".to_vec()).unwrap();
        FILES.retry_now();
        assert_eq!(std::fs::read(&held).unwrap(), b"newer");
        assert_eq!(FILES.writing(), None, "no write under way");
        FILES.finish();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The exit's last try waited for with a bound: one that ends in time
    /// is waited for and reported done; one stalled on a disk that does not
    /// answer is left behind once the bound is over, and the exit goes on.
    #[test]
    fn the_last_try_at_exit_is_waited_for_within_a_bound() {
        // a refused save, then a last try that goes through at once
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = runs.clone();
        let retrying = Retrying::start_with(
            "aurora-test-retry-bound",
            "test file",
            Backoff::new(Duration::from_secs(60), Duration::from_secs(60)),
            move || match counted.fetch_add(1, Ordering::SeqCst) {
                0 => Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
                _ => Ok(()),
            },
        )
        .expect("thread");
        retrying.ask();
        let deadline = Instant::now() + Duration::from_secs(10);
        while runs.load(Ordering::SeqCst) < 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(retrying.finish_within(Duration::from_secs(10)), "ended in time");
        assert_eq!(runs.load(Ordering::SeqCst), 2, "the last try was made");

        // a refused save, then a last try that hangs until released
        let (release, hold) = crossbeam_channel::bounded::<()>(1);
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = runs.clone();
        let retrying = Retrying::start_with(
            "aurora-test-retry-stalled",
            "test file",
            Backoff::new(Duration::from_secs(60), Duration::from_secs(60)),
            move || {
                if counted.fetch_add(1, Ordering::SeqCst) > 0 {
                    let _ = hold.recv_timeout(Duration::from_secs(10));
                }
                Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
            },
        )
        .expect("thread");
        retrying.ask();
        let deadline = Instant::now() + Duration::from_secs(10);
        while runs.load(Ordering::SeqCst) < 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let asked = Instant::now();
        assert!(!retrying.finish_within(Duration::from_millis(50)), "still running");
        assert!(asked.elapsed() < Duration::from_secs(5), "not waited for past the bound");
        // (the thread left behind ends once its write does)
        release.send(()).expect("release");
        while runs.load(Ordering::SeqCst) < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(runs.load(Ordering::SeqCst), 2, "the last try was started");

        // nothing to finish: done at once
        static NONE: OnDemand = OnDemand::new("aurora-test-retry-none", "test file");
        assert!(NONE.finish_within(Duration::ZERO));
    }

    /// A save still refused when the owner goes is tried once more then.
    #[test]
    fn what_is_still_owed_is_tried_once_more_at_exit() {
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = runs.clone();
        let retrying = Retrying::start_with(
            "aurora-test-retry-exit",
            "test file",
            Backoff::new(Duration::from_secs(60), Duration::from_secs(60)),
            move || {
                counted.fetch_add(1, Ordering::SeqCst);
                Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
            },
        )
        .expect("thread");
        retrying.ask();
        let deadline = Instant::now() + Duration::from_secs(10);
        while runs.load(Ordering::SeqCst) < 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        // a change during the wait waits for it too
        retrying.ask();
        drop(retrying);
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }
}
