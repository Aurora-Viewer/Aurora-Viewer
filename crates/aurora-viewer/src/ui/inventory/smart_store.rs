//! The account's saved smart searches (advanced inventory search), shared by
//! every inventory window: the sidebar lists them, the chip bar and the rule
//! builder save into them. Aurora's own feature, no Legacy Viewer source.
//! Kept in `inventory-smart-searches-v2.json` in the account's folder, read
//! and written by a thread of its own like the favourites' order
//! (`world/favorites.rs`); the demo keeps them in memory.

use super::smart::SmartQuery;
use crossbeam_channel::{self as mpsc, Receiver, Sender};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const FILE: &str = "inventory-smart-searches-v2.json";
const LEGACY_FILE: &str = "inventory-smart-searches.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub id: u64,
    pub name: String,
    pub query: SmartQuery,
}

#[derive(Default)]
struct Store {
    saved: Vec<Saved>,
    /// Bumped by every change: lets a caller notice one cheaply.
    revision: u64,
    writer: Option<Sender<Vec<Saved>>>,
    saving_disabled: bool,
    /// Completion of the last worker for each file, across account changes.
    workers: HashMap<PathBuf, Receiver<()>>,
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Store) -> R) -> R {
    with_store(&STORE, f)
}

fn with_store<R>(storage: &Mutex<Option<Store>>, f: impl FnOnce(&mut Store) -> R) -> R {
    let mut guard = storage.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    f(guard.get_or_insert_with(Store::default))
}

/// Changes the list, then hands the new list to the writer, if any.
fn change(f: impl FnOnce(&mut Store)) {
    with(|store| {
        f(store);
        store.revision += 1;
        if let Some(writer) = &store.writer {
            let _ = writer.send(store.saved.clone());
        }
    });
}

fn read_saved(path: &Path) -> std::io::Result<Vec<Saved>> {
    // An older viewer rewrites the entire list and drops fields it doesn't
    // know. Import its list until the first v2 save, then keep the two files
    // separate so a downgrade cannot erase the new Name matching semantics.
    let read = |path: &Path| match crate::atomic_file::read_published(path) {
        crate::atomic_file::Published::Bytes(bytes) => Ok(bytes),
        crate::atomic_file::Published::Absent => Err(std::io::ErrorKind::NotFound.into()),
        crate::atomic_file::Published::Refused(error) => Err(error),
    };
    let bytes = match read(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => read(&path.with_file_name(LEGACY_FILE)),
        result => result,
    }?;
    serde_json::from_slice(&bytes).map_err(std::io::Error::other)
}

/// Opens the account's file at login: the searches are read off the frame
/// thread, then every change is written back atomically. Replaces the
/// searches of a previous account.
pub fn load(account_dir: PathBuf) {
    start_load(&STORE, account_dir.join(FILE), |job| {
        std::thread::Builder::new()
            .name("aurora-smart-searches".into())
            .spawn(move || job.run(&STORE))
            .map(|_| ())
    });
}

struct LoadJob {
    path: PathBuf,
    writer: Sender<Vec<Saved>>,
    writes: Receiver<Vec<Saved>>,
    predecessor: Option<Receiver<()>>,
    finished: Sender<()>,
}

impl LoadJob {
    fn run(self, storage: &Mutex<Option<Store>>) {
        let Self {
            path,
            writer,
            writes,
            predecessor,
            finished,
        } = self;
        // Wait outside the store lock and off the frame thread. A successor
        // must not read until its predecessor's final write attempt returns.
        if let Some(previous) = predecessor {
            let _ = previous.recv();
        }
        load_and_write(storage, path, writer, writes);
        // Closing this channel also releases a successor on an early return
        // or unwind. No message is ever sent on the completion channel.
        drop(finished);
    }
}

fn start_load(storage: &Mutex<Option<Store>>, path: PathBuf, spawn: impl FnOnce(LoadJob) -> std::io::Result<()>) {
    with_store(storage, |store| {
        let (writer, writes) = mpsc::unbounded::<Vec<Saved>>();
        store.saved.clear();
        store.revision += 1;
        store.saving_disabled = false;
        // Close the preceding session's write channel, even if it has not
        // finished its initial read yet.
        store.writer = Some(writer.clone());
        store.workers.retain(|_, done| done.try_recv() == Err(mpsc::TryRecvError::Empty));
        let predecessor = store.workers.get(&path).cloned();
        let (finished, completion) = mpsc::bounded(0);
        let job = LoadJob {
            path: path.clone(),
            writer: writer.clone(),
            writes,
            predecessor,
            finished,
        };
        // Register the successor under the same lock as the session switch.
        // On spawn failure retain the existing predecessor: a later login
        // must still wait for that worker rather than bypass its final write.
        match spawn(job) {
            Ok(()) => {
                store.workers.insert(path, completion);
            }
            Err(error) => {
                log::warn!("Cannot start the smart searches' storage: {error}");
                disable_saving(store, &writer);
            }
        }
    });
}

fn load_and_write(storage: &Mutex<Option<Store>>, path: PathBuf, writer: Sender<Vec<Saved>>, writes: Receiver<Vec<Saved>>) {
    let read = match read_saved(&path) {
        Ok(saved) => saved,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            log::warn!("Cannot read the saved smart searches; saving disabled for this session: {error}");
            with_store(storage, |store| disable_saving(store, &writer));
            // The early changes may already have queued writes. Drop the
            // receiver without running the writer so none can replace the file.
            return;
        }
    };
    with_store(storage, |store| finish_load(store, read, &writer, &writes));
    drop(writer);
    // a refused write is tried again, and once more when the account's
    // writer is dropped (save_retry)
    crate::save_retry::write_latest("smart searches", &writes, |saved| {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(saved).map_err(std::io::Error::other)?;
        crate::atomic_file::write(&path, &bytes)
    });
}

/// Close the active writer and give all account workers a final write attempt.
pub(crate) fn save_before_exit() {
    if !finish_workers(&STORE, std::time::Duration::from_secs(3)) {
        log::warn!("Timed out waiting for smart searches to finish saving");
    }
}

fn finish_workers(storage: &Mutex<Option<Store>>, timeout: std::time::Duration) -> bool {
    let workers = with_store(storage, |store| {
        store.writer = None;
        store.workers.values().cloned().collect::<Vec<_>>()
    });
    let started = std::time::Instant::now();
    workers
        .into_iter()
        .all(|worker| worker.recv_timeout(timeout.saturating_sub(started.elapsed())) == Err(mpsc::RecvTimeoutError::Disconnected))
}

fn disable_saving(store: &mut Store, writer: &Sender<Vec<Saved>>) {
    if store.writer.as_ref().is_some_and(|w| w.same_channel(writer)) {
        store.writer = None;
        store.saving_disabled = true;
        store.revision += 1;
    }
}

/// Reconcile the loaded list with the account's most recent early snapshot,
/// even if another account is already active. Called under the store lock:
/// a subsequent edit or account switch cannot race this queue replacement.
fn finish_load(store: &mut Store, mut read: Vec<Saved>, writer: &Sender<Vec<Saved>>, writes: &Receiver<Vec<Saved>>) {
    let queued = writes.try_iter().last();
    if store.writer.as_ref().is_some_and(|w| w.same_channel(writer)) {
        let early = std::mem::take(&mut store.saved);
        merge_early(&mut read, early);
        store.saved = read;
        store.revision += 1;
        // An empty snapshot is still an edit: an early search may have been
        // created and deleted while the read was pending.
        if queued.is_some() {
            let _ = writer.send(store.saved.clone());
        }
    } else if let Some(early) = queued {
        // The previous account's last edit is in the channel, not the
        // current store. Never write its early-only snapshot over the file.
        merge_early(&mut read, early);
        let _ = writer.send(read);
    }
}

fn merge_early(read: &mut Vec<Saved>, early: Vec<Saved>) {
    // Preserve early ids, which an inventory window may already hold.
    // A loaded search that collides gets a fresh id instead.
    let mut next = next_id(read).max(next_id(&early));
    for saved in read.iter_mut() {
        if early.iter().any(|s| s.id == saved.id) {
            saved.id = next;
            next += 1;
        }
    }
    read.extend(early);
}

/// True only when persistent storage failed to initialise for this account.
/// The demo's intentionally in-memory store is not a failure.
pub(super) fn saving_disabled() -> bool {
    with(|store| store.saving_disabled)
}

fn next_id(saved: &[Saved]) -> u64 {
    saved.iter().map(|s| s.id).max().map_or(1, |id| id + 1)
}

/// The saved searches, in the order they were saved.
pub fn list() -> Vec<Saved> {
    with(|store| store.saved.clone())
}

pub fn get(id: u64) -> Option<Saved> {
    with(|store| store.saved.iter().find(|s| s.id == id).cloned())
}

/// Saves a new search; returns its id.
pub fn add(name: &str, query: SmartQuery) -> u64 {
    let mut id = 0;
    change(|store| {
        id = next_id(&store.saved);
        store.saved.push(Saved {
            id,
            name: name.trim().to_owned(),
            query,
        });
    });
    id
}

pub fn rename(id: u64, name: &str) {
    change(|store| {
        if let Some(saved) = store.saved.iter_mut().find(|s| s.id == id) {
            saved.name = name.trim().to_owned();
        }
    });
}

/// Replaces the rules of a saved search.
pub fn update(id: u64, query: SmartQuery) {
    change(|store| {
        if let Some(saved) = store.saved.iter_mut().find(|s| s.id == id) {
            saved.query = query;
        }
    });
}

pub fn delete(id: u64) {
    change(|store| store.saved.retain(|s| s.id != id));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::inventory::view::SearchField;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> std::io::Result<Self> {
            let dir = Self(std::env::temp_dir().join(format!("aurora-smart-searches-{}", uuid::Uuid::new_v4())));
            std::fs::create_dir(&dir.0)?;
            Ok(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn early_search() -> Saved {
        Saved {
            id: 1,
            name: "Early search".into(),
            query: SmartQuery::from_quick("Teegle", SearchField::Name),
        }
    }

    // Close the last session before the scoped threads are joined, including
    // when an assertion fails while a worker is waiting for more writes.
    struct CloseWriter<'a>(&'a Mutex<Option<Store>>);

    impl Drop for CloseWriter<'_> {
        fn drop(&mut self) {
            with_store(self.0, |store| store.writer = None);
        }
    }

    fn queue_searches(storage: &Mutex<Option<Store>>, saved: Vec<Saved>) {
        with_store(storage, |store| {
            store.saved = saved;
            store.revision += 1;
            store.writer.as_ref().unwrap().send(store.saved.clone()).unwrap();
        });
    }

    fn wait_for_searches(storage: &Mutex<Option<Store>>, expected: &[Saved]) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !with_store(storage, |store| store.saved.as_slice() == expected) {
            assert!(std::time::Instant::now() < deadline, "saved searches did not load");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn wait_for_worker(completion: &Receiver<()>) {
        assert_eq!(
            completion.recv_timeout(std::time::Duration::from_secs(10)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn shutdown_flushes_early_searches_while_loading() -> std::io::Result<()> {
        let dir = TestDir::new()?;
        let path = dir.0.join(FILE);
        let early = early_search();
        let mut original = early.clone();
        original.name = "Existing search".into();
        std::fs::write(&path, serde_json::to_vec(&[original.clone()])?)?;
        let storage = Mutex::new(None);
        let storage = &storage;

        std::thread::scope(|scope| {
            let _close = CloseWriter(storage);
            start_load(storage, path.clone(), |job| {
                scope.spawn(move || {
                    while with_store(storage, |store| store.writer.is_some()) {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    job.run(storage);
                });
                Ok(())
            });
            queue_searches(storage, vec![early.clone()]);
            assert!(finish_workers(storage, std::time::Duration::from_secs(3)));
            original.id = 2;
            assert_eq!(read_saved(&path).unwrap(), [original, early]);
        });
        Ok(())
    }

    #[test]
    fn shutdown_wait_is_bounded() {
        let (writer, writes) = mpsc::unbounded();
        let (_finished, completion) = mpsc::bounded(0);
        let storage = Mutex::new(Some(Store {
            writer: Some(writer),
            workers: HashMap::from([(PathBuf::from(FILE), completion)]),
            ..Store::default()
        }));
        assert!(!finish_workers(&storage, std::time::Duration::ZERO));
        assert_eq!(writes.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }

    #[test]
    fn returning_to_an_account_waits_for_its_previous_writer_before_loading() -> std::io::Result<()> {
        let a = TestDir::new()?;
        let b = TestDir::new()?;
        let path_a = a.0.join(FILE);
        let path_b = b.0.join(FILE);
        let early = early_search();
        let mut original = early.clone();
        original.name = "Existing search".into();
        let mut other = early.clone();
        other.name = "Other account".into();
        std::fs::write(&path_a, serde_json::to_vec(&[original.clone()])?)?;
        std::fs::write(&path_b, serde_json::to_vec(&[other.clone()])?)?;
        let storage = Mutex::new(None);
        let storage = &storage;

        std::thread::scope(|scope| {
            let _close = CloseWriter(storage);
            let (release, gate) = mpsc::bounded::<()>(0);
            // The first login has queued edits but has not yet read A's file.
            start_load(storage, path_a.clone(), |job| {
                scope.spawn(move || {
                    let _ = gate.recv();
                    job.run(storage);
                });
                Ok(())
            });
            queue_searches(storage, vec![early.clone()]);
            let first = with_store(storage, |store| store.workers[&path_a].clone());

            // B loads without waiting for A, even while A's gate is closed.
            start_load(storage, path_b.clone(), |job| {
                assert!(job.predecessor.is_none());
                scope.spawn(move || job.run(storage));
                Ok(())
            });
            wait_for_searches(storage, std::slice::from_ref(&other));

            // A's second login cannot read or write ahead of its first.
            start_load(storage, path_a.clone(), |job| {
                let previous = job.predecessor.as_ref().unwrap();
                assert!(previous.same_channel(&first));
                assert_eq!(previous.try_recv(), Err(mpsc::TryRecvError::Empty));
                scope.spawn(move || job.run(storage));
                Ok(())
            });
            drop(release);
            original.id = 2;
            wait_for_searches(storage, &[original.clone(), early.clone()]);
            assert_eq!(first.try_recv(), Err(mpsc::TryRecvError::Disconnected));

            // Delete the formerly loaded search in the newer session.
            queue_searches(storage, vec![early.clone()]);
            let second = with_store(storage, |store| {
                store.writer = None;
                store.workers[&path_a].clone()
            });
            wait_for_worker(&second);
            assert_eq!(read_saved(&path_a).unwrap().as_slice(), std::slice::from_ref(&early));
            assert_eq!(read_saved(&path_b).unwrap(), [other.clone()]);

            // A third login must not resurrect the deleted search.
            start_load(storage, path_a.clone(), |job| {
                assert!(job.predecessor.is_none());
                scope.spawn(move || job.run(storage));
                Ok(())
            });
            wait_for_searches(storage, std::slice::from_ref(&early));
        });
        Ok(())
    }

    #[test]
    fn a_failed_spawn_cannot_bypass_a_previous_accounts_pending_write() -> std::io::Result<()> {
        let dir = TestDir::new()?;
        let path = dir.0.join(FILE);
        let early = early_search();
        let mut original = early.clone();
        original.name = "Existing search".into();
        std::fs::write(&path, serde_json::to_vec(&[original.clone()])?)?;
        let storage = Mutex::new(None);
        let storage = &storage;

        std::thread::scope(|scope| {
            let _close = CloseWriter(storage);
            let (release, gate) = mpsc::bounded::<()>(0);
            start_load(storage, path.clone(), |job| {
                scope.spawn(move || {
                    let _ = gate.recv();
                    job.run(storage);
                });
                Ok(())
            });
            queue_searches(storage, vec![early.clone()]);
            let first = with_store(storage, |store| store.workers[&path].clone());

            start_load(storage, path.clone(), |_| Err(std::io::Error::other("test spawn failure")));
            with_store(storage, |store| {
                assert!(store.saving_disabled);
                assert!(store.writer.is_none());
                assert!(store.workers[&path].same_channel(&first));
            });
            start_load(storage, path.clone(), |job| {
                assert!(job.predecessor.as_ref().unwrap().same_channel(&first));
                scope.spawn(move || job.run(storage));
                Ok(())
            });
            drop(release);
            original.id = 2;
            wait_for_searches(storage, &[original.clone(), early.clone()]);
            with_store(storage, |store| assert!(!store.saving_disabled));
            assert_eq!(read_saved(&path).unwrap(), [original.clone(), early.clone()]);
        });
        Ok(())
    }

    #[test]
    fn a_failed_read_releases_the_next_login_without_writing_queued_edits() -> std::io::Result<()> {
        let dir = TestDir::new()?;
        let path = dir.0.join(FILE);
        let invalid = b"not valid json";
        std::fs::write(&path, invalid)?;
        let storage = Mutex::new(None);
        let storage = &storage;

        std::thread::scope(|scope| {
            let _close = CloseWriter(storage);
            let (release, gate) = mpsc::bounded::<()>(0);
            start_load(storage, path.clone(), |job| {
                scope.spawn(move || {
                    let _ = gate.recv();
                    job.run(storage);
                });
                Ok(())
            });
            queue_searches(storage, vec![early_search()]);
            let first = with_store(storage, |store| store.workers[&path].clone());

            start_load(storage, path.clone(), |job| {
                assert!(job.predecessor.as_ref().unwrap().same_channel(&first));
                scope.spawn(move || job.run(storage));
                Ok(())
            });
            let mut later = early_search();
            later.name = "Second login's temporary search".into();
            queue_searches(storage, vec![later.clone()]);
            let second = with_store(storage, |store| store.workers[&path].clone());
            drop(release);
            wait_for_worker(&second);
            assert_eq!(first.try_recv(), Err(mpsc::TryRecvError::Disconnected));
            with_store(storage, |store| {
                assert!(store.saving_disabled);
                assert!(store.writer.is_none());
                assert_eq!(store.saved, [later]);
            });
            assert_eq!(std::fs::read(&path).unwrap().as_slice(), invalid);
        });
        Ok(())
    }

    #[test]
    fn unreadable_saved_searches_discard_queued_writes() -> std::io::Result<()> {
        for filename in [FILE, LEGACY_FILE] {
            let dir = TestDir::new()?;
            let path = dir.0.join(FILE);
            let unreadable = dir.0.join(filename);
            let original = b"not valid json";
            std::fs::write(&unreadable, original)?;
            let (writer, writes) = mpsc::unbounded();
            let saved = vec![early_search()];
            let storage = Mutex::new(Some(Store {
                saved: saved.clone(),
                writer: Some(writer.clone()),
                ..Store::default()
            }));
            writer.send(saved.clone()).unwrap();
            load_and_write(&storage, path.clone(), writer, writes);
            with_store(&storage, |store| {
                assert!(store.writer.is_none());
                assert!(store.saving_disabled);
                assert_eq!(store.saved, saved);
            });
            assert_eq!(std::fs::read(unreadable)?, original.as_slice());
            if filename == LEGACY_FILE {
                assert!(!path.exists());
            }
        }
        Ok(())
    }

    #[test]
    fn missing_saved_searches_allow_queued_writes() -> std::io::Result<()> {
        let dir = TestDir::new()?;
        let path = dir.0.join(FILE);
        let (writer, writes) = mpsc::unbounded();
        let saved = vec![early_search()];
        writer.send(saved.clone()).unwrap();
        // The account was switched while the first read was pending.
        let storage = Mutex::new(Some(Store::default()));
        load_and_write(&storage, path.clone(), writer, writes);
        assert_eq!(read_saved(&path)?, saved);
        Ok(())
    }

    #[test]
    fn switching_accounts_before_load_finishes_merges_the_latest_early_snapshot() -> std::io::Result<()> {
        for filename in [FILE, LEGACY_FILE] {
            let dir = TestDir::new()?;
            let path = dir.0.join(FILE);
            let mut original = early_search();
            original.name = "Existing search".into();
            std::fs::write(dir.0.join(filename), serde_json::to_vec(&[original.clone()])?)?;
            let (writer, writes) = mpsc::unbounded();
            let early = early_search();
            writer.send(vec![early.clone()]).unwrap();
            let mut renamed = early;
            renamed.name = "Renamed before loading".into();
            writer.send(vec![renamed.clone()]).unwrap();
            let (new_writer, new_writes) = mpsc::unbounded();
            let mut new_search = early_search();
            new_search.name = "Other account".into();
            let storage = Mutex::new(Some(Store {
                saved: vec![new_search.clone()],
                writer: Some(new_writer.clone()),
                ..Store::default()
            }));
            load_and_write(&storage, path.clone(), writer, writes);
            original.id = 2;
            assert_eq!(read_saved(&path)?, [original, renamed]);
            with_store(&storage, |store| {
                assert_eq!(store.saved, [new_search]);
                assert!(store.writer.as_ref().is_some_and(|w| w.same_channel(&new_writer)));
                assert!(!store.saving_disabled);
            });
            assert!(new_writes.is_empty());
        }
        Ok(())
    }

    #[test]
    fn an_empty_early_snapshot_preserves_loaded_searches_for_active_and_switched_accounts() {
        for still_active in [true, false] {
            let (writer, writes) = mpsc::unbounded();
            writer.send(vec![early_search()]).unwrap();
            writer.send(Vec::new()).unwrap();
            let mut store = Store {
                writer: still_active.then(|| writer.clone()),
                ..Store::default()
            };
            let mut original = early_search();
            original.name = "Existing search".into();
            finish_load(&mut store, vec![original.clone()], &writer, &writes);
            assert_eq!(writes.try_recv().unwrap(), [original.clone()]);
            assert!(writes.is_empty());
            if still_active {
                assert_eq!(store.saved, [original]);
            } else {
                assert!(store.saved.is_empty());
            }
        }
    }

    #[test]
    fn a_failed_read_from_a_previous_account_does_not_disable_the_current_writer() -> std::io::Result<()> {
        let dir = TestDir::new()?;
        let path = dir.0.join(FILE);
        // A directory where the file should be produces an I/O error rather
        // than a JSON parse error or NotFound, on all supported platforms.
        std::fs::create_dir(&path)?;
        let (writer, writes) = mpsc::unbounded();
        writer.send(vec![early_search()]).unwrap();
        let (new_writer, new_writes) = mpsc::unbounded();
        let storage = Mutex::new(Some(Store {
            writer: Some(new_writer.clone()),
            ..Store::default()
        }));
        load_and_write(&storage, path.clone(), writer, writes);
        with_store(&storage, |store| {
            assert!(!store.saving_disabled);
            assert!(store.writer.as_ref().is_some_and(|w| w.same_channel(&new_writer)));
        });
        assert!(path.is_dir());
        assert!(new_writes.is_empty());
        Ok(())
    }

    #[test]
    fn an_active_account_load_uses_the_merged_snapshot_not_queued_partial_edits() {
        let (writer, writes) = mpsc::unbounded();
        let early = early_search();
        let mut original = early.clone();
        original.name = "Existing search".into();
        let mut store = Store {
            saved: vec![early.clone()],
            writer: Some(writer.clone()),
            ..Store::default()
        };
        writer.send(store.saved.clone()).unwrap();
        finish_load(&mut store, vec![original.clone()], &writer, &writes);
        original.id = 2;
        assert_eq!(store.saved, [original, early]);
        assert_eq!(writes.try_recv().unwrap(), store.saved);
        assert!(writes.is_empty());
    }

    #[test]
    fn a_downgrade_save_cannot_replace_the_upgraded_searches() -> std::io::Result<()> {
        let dir = TestDir::new()?;
        let legacy_path = dir.0.join(LEGACY_FILE);
        let path = dir.0.join(FILE);
        let mut legacy = Saved {
            id: 1,
            name: "Horses".into(),
            query: SmartQuery::from_quick("Teegle", SearchField::Name),
        };
        std::fs::write(&legacy_path, serde_json::to_vec(&[legacy.clone()])?)?;
        assert_eq!(read_saved(&path)?, [legacy.clone()]);

        let significant_spaces = Saved {
            id: 2,
            name: "Exact prefix".into(),
            query: SmartQuery::from_quick("Teegle ", SearchField::Name),
        };
        let upgraded = [legacy.clone(), significant_spaces];
        std::fs::write(&path, serde_json::to_vec(&upgraded)?)?;
        legacy.name = "Renamed in the older viewer".into();
        std::fs::write(&legacy_path, serde_json::to_vec(&[legacy])?)?;
        assert_eq!(read_saved(&path)?, upgraded);

        // An intentionally emptied list must not resurrect the legacy copy.
        std::fs::write(&path, b"[]")?;
        assert!(read_saved(&path)?.is_empty());
        Ok(())
    }
}
