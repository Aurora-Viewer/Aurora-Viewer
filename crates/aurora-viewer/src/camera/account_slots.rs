// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Aperture Viewer sources (indra/):
//   [Aperture Viewer] newview/llagentcamera.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//
// Translated to Rust and modified by the Aurora Viewer contributors from
// November 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Account-scoped quick views, following Aperture Viewer's
//! LLAgentCamera::storeCameraPosition and its
//! gSavedPerAccountSettings (indra/newview/llagentcamera.cpp, originally LGPL 2.1).
//! New accounts start empty. One worker orders disk writes.

use super::{CameraShot, presets};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use uuid::Uuid;

pub const FILE: &str = "camera_quick_views.json";

#[derive(Clone, Serialize, Deserialize)]
struct Document {
    version: u32,
    slots: Vec<CameraShot>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum State {
    #[default]
    Inactive,
    Loading,
    Importing,
    Ready,
    Failed,
}

enum Request {
    Load(u64, PathBuf),
    Save(u64, PathBuf, Document),
    Flush(Sender<bool>),
    RetryAtExit(Sender<bool>),
    Import(PathBuf, Document, Document, Sender<bool>),
    Restore(Vec<(PathBuf, String)>, Sender<bool>),
}

enum Reply {
    Unsaved(u64, Document),
    Loaded(u64, Result<Option<Document>, String>),
    Saved(u64, Result<(), String>),
}

#[derive(Default)]
pub struct Store {
    pub account: Option<Uuid>,
    pub state: State,
    pub write_failed: bool,
    pub prompt_open: bool,
    pub slots: Vec<CameraShot>,
    demo_directory: Option<PathBuf>,
    path: PathBuf,
    generation: u64,
    worker: Option<(Sender<Request>, Receiver<Reply>)>,
}

fn quick_only(shots: &[CameraShot]) -> Vec<CameraShot> {
    let mut slots: Vec<_> = shots.iter().filter(|s| s.quick_slot.is_some()).cloned().collect();
    presets::sanitize(&mut slots);
    slots.retain(|s| s.quick_slot.is_some());
    slots
}

fn read(path: &Path) -> Result<Option<Document>, String> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
        Ok(meta) if meta.len() > 1024 * 1024 => return Err("quick views file exceeds 1 MiB".into()),
        Ok(_) => {}
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    decode(&bytes).map(Some)
}

fn decode(bytes: &[u8]) -> Result<Document, String> {
    if bytes.len() > 1024 * 1024 {
        return Err("quick views file exceeds 1 MiB".into());
    }
    let mut document: Document = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if document.version != 1 {
        return Err("unsupported quick views version".into());
    }
    let slots = quick_only(&document.slots);
    if slots.len() != document.slots.len() {
        return Err("invalid or duplicate quick view".into());
    }
    document.slots = slots;
    Ok(document)
}

fn write(path: &Path, document: &Document) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(document).map_err(|e| e.to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    crate::atomic_file::write(path, &bytes).map_err(|e| e.to_string())
}

/// Execute both writes on the account queue. A failed import leaves the
/// live slots and their original file alone.
fn import(path: &Path, before: &Document, after: &Document) -> Result<(), String> {
    let backup = path.with_file_name(format!("camera_quick_views.before-legacy-import-{}.json", Uuid::new_v4()));
    write(&backup, before)?;
    write(path, after)
}

impl Store {
    /// Own one unique directory for all synthetic accounts in this run.
    pub fn demo_path(&mut self, account: Uuid) -> std::io::Result<PathBuf> {
        if self.demo_directory.is_none() {
            let root = std::env::temp_dir().join(format!("aurora-camera-demo-{}", Uuid::new_v4()));
            std::fs::create_dir(&root)?;
            self.demo_directory = Some(root);
        }
        Ok(self
            .demo_directory
            .as_ref()
            .expect("demo directory created above")
            .join(account.to_string())
            .join(FILE))
    }

    pub fn import(&mut self, slots: Vec<CameraShot>) -> Receiver<bool> {
        let (done, wait) = mpsc::channel();
        // Until the UI consumes the result, the live slots still describe
        // the pre-import file. No window may queue that snapshot over it.
        self.state = State::Importing;
        let before = Document {
            version: 1,
            slots: self.slots.clone(),
        };
        let after = Document { version: 1, slots };
        self.send(Request::Import(self.path.clone(), before, after, done));
        wait
    }

    /// Only the UI thread calls this, immediately before updating the live slots.
    pub fn poll_import(&mut self, wait: &Receiver<bool>) -> Option<bool> {
        let success = match wait.try_recv() {
            Ok(success) => success,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => false,
        };
        self.state = State::Ready;
        Some(success)
    }

    pub fn restore(&mut self, files: Vec<(PathBuf, String)>) -> Receiver<bool> {
        let (done, wait) = mpsc::channel();
        self.send(Request::Restore(files, done));
        wait
    }

    fn send(&mut self, request: Request) -> bool {
        if self.worker.is_none() {
            let (tx, requests) = mpsc::channel();
            let (replies, rx) = mpsc::channel();
            let spawned = std::thread::Builder::new().name("aurora-camera-slots".into()).spawn(move || {
                // Keep only the newest failed snapshot per account, even across logout.
                let mut unsaved = std::collections::HashMap::<PathBuf, Document>::new();
                while let Ok(request) = requests.recv() {
                    match request {
                        Request::Load(generation, path) => {
                            let reply = match unsaved.get(&path) {
                                Some(doc) => Reply::Unsaved(generation, doc.clone()),
                                None => Reply::Loaded(generation, read(&path)),
                            };
                            let _ = replies.send(reply);
                        }
                        Request::Save(generation, path, document) => {
                            let result = write(&path, &document);
                            if result.is_err() {
                                unsaved.insert(path, document);
                            } else {
                                unsaved.remove(&path);
                            }
                            let _ = replies.send(Reply::Saved(generation, result));
                        }
                        Request::Import(path, before, after, done) => {
                            let ok = !unsaved.contains_key(&path) && import(&path, &before, &after).is_ok();
                            let _ = done.send(ok);
                        }
                        Request::Restore(files, done) => {
                            let valid = files
                                .iter()
                                .all(|(path, text)| !unsaved.contains_key(path) && decode(text.as_bytes()).is_ok());
                            let ok = valid
                                && files.iter().all(|(path, text)| {
                                    path.parent().is_some_and(|dir| std::fs::create_dir_all(dir).is_ok())
                                        && crate::atomic_file::write(path, text.as_bytes()).is_ok()
                                });
                            let _ = done.send(ok);
                        }
                        Request::RetryAtExit(done) => {
                            unsaved.retain(|path, document| write(path, document).is_err());
                            let _ = done.send(unsaved.is_empty());
                        }
                        Request::Flush(done) => {
                            let _ = done.send(unsaved.is_empty());
                        }
                    }
                }
            });
            if let Err(e) = spawned {
                log::warn!("cannot start camera slot storage: {e}");
                return false;
            }
            self.worker = Some((tx, rx));
        }
        let sent = self.worker.as_ref().is_some_and(|(tx, _)| tx.send(request).is_ok());
        if !sent {
            self.worker = None;
        }
        sent
    }

    pub fn select(&mut self, account: Option<Uuid>, path: PathBuf) {
        self.generation += 1;
        self.account = account.filter(|id| !id.is_nil());
        self.slots.clear();
        self.write_failed = false;
        self.prompt_open = true;
        self.path = path;
        self.state = State::Inactive;
        if self.account.is_some() {
            self.reload();
        }
    }

    pub fn reload(&mut self) {
        if self.account.is_none() {
            return;
        }
        self.state = State::Loading;
        if !self.send(Request::Load(self.generation, self.path.clone())) {
            self.state = State::Failed;
        }
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        loop {
            let reply = match self.worker.as_ref().map(|(_, rx)| rx.try_recv()) {
                Some(Ok(reply)) => reply,
                Some(Err(mpsc::TryRecvError::Disconnected)) => {
                    self.worker = None;
                    if self.state == State::Loading {
                        self.state = State::Failed;
                        changed = true;
                    } else if self.state == State::Ready {
                        self.write_failed = true;
                    }
                    self.prompt_open = true;
                    log::warn!("camera slot storage worker disconnected");
                    break;
                }
                _ => break,
            };
            match reply {
                Reply::Unsaved(generation, document) if generation == self.generation => {
                    self.slots = document.slots;
                    self.state = State::Ready;
                    self.write_failed = true;
                    self.prompt_open = true;
                    changed = true;
                }
                Reply::Loaded(generation, result) if generation == self.generation => {
                    changed = true;
                    match result {
                        Ok(Some(document)) => {
                            self.slots = document.slots;
                            self.state = State::Ready;
                        }
                        Ok(None) => {
                            self.state = State::Ready;
                            self.save();
                        }
                        Err(e) => {
                            log::warn!("cannot load account camera slots: {e}");
                            self.state = State::Failed;
                        }
                    }
                }
                Reply::Saved(generation, result) => {
                    if let Err(e) = &result {
                        log::warn!("cannot save account camera slots: {e}");
                    }
                    if generation == self.generation {
                        self.write_failed = result.is_err();
                        if self.write_failed {
                            self.prompt_open = true;
                        }
                    }
                }
                _ => {}
            }
        }
        changed
    }

    pub fn save(&mut self) {
        if self.state != State::Ready {
            return;
        }
        let document = Document {
            version: 1,
            slots: quick_only(&self.slots),
        };
        if !self.send(Request::Save(self.generation, self.path.clone(), document)) {
            self.write_failed = true;
            self.prompt_open = true;
        }
    }

    /// A backup worker can wait without blocking the frame thread.
    pub fn barrier(&mut self) -> Receiver<bool> {
        let (done, wait) = mpsc::channel();
        self.send(Request::Flush(done));
        wait
    }

    /// Retry the latest failed write for each account once, including
    /// accounts we logged out of. A backup barrier must never do this.
    pub fn queue_exit_retry(&mut self) -> Receiver<bool> {
        let (done, wait) = mpsc::channel();
        if self.worker.is_none() {
            let _ = done.send(true);
        } else {
            // A failed send disconnects the receiver, reported as a failed retry.
            self.send(Request::RetryAtExit(done));
        }
        wait
    }

    pub fn flush(&mut self) -> bool {
        if self.worker.is_none() {
            return true;
        }
        matches!(self.barrier().recv_timeout(std::time::Duration::from_secs(5)), Ok(true))
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if self.demo_directory.is_some()
            && self.flush()
            && let Some(root) = self.demo_directory.take()
            && let Err(error) = std::fs::remove_dir_all(root)
        {
            log::warn!("cannot remove camera demo directory: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory() -> PathBuf {
        std::env::temp_dir().join(format!("aurora-account-slots-{}", Uuid::new_v4()))
    }

    fn shot(name: &str, slot: u8) -> CameraShot {
        let mut shot = CameraShot::at_avatar(name.into(), [1.0, 2.0, 3.0], [4.0, 5.0, 6.0]);
        shot.quick_slot = Some(slot);
        shot.roll = Some(0.4);
        shot.quick_fov = Some(0.7);
        shot.quick_focus_object = Some(Uuid::from_u128(9));
        shot.anchor = Some(presets::Anchor::World {
            camera: [1000.0, 2000.0, 30.0],
            focus: [1001.0, 2002.0, 31.0],
        });
        shot
    }

    fn settle(store: &mut Store) {
        assert!(store.flush());
        store.poll();
        assert!(store.flush());
        store.poll();
    }

    #[test]
    fn account_slots_start_empty_and_persist_independently_after_restart() {
        let root = directory();
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let path = |id: Uuid| root.join(id.to_string()).join(FILE);
        let mut store = Store::default();
        store.select(Some(a), path(a));
        settle(&mut store);
        assert!(store.state == State::Ready && store.slots.is_empty());
        store.slots.push(shot("A", 0));
        store.save();
        store.select(Some(b), path(b));
        settle(&mut store);
        assert!(store.state == State::Ready && store.slots.is_empty());
        store.slots.push(shot("B", 0));
        store.save();
        store.select(Some(a), path(a));
        settle(&mut store);
        assert_eq!(store.slots[0].name, "A");
        store.slots.clear();
        store.save();
        settle(&mut store);
        let mut restarted = Store::default();
        restarted.select(Some(a), path(a));
        settle(&mut restarted);
        assert!(restarted.state == State::Ready && restarted.slots.is_empty());
        restarted.select(Some(b), path(b));
        settle(&mut restarted);
        assert_eq!(restarted.slots, quick_only(&[shot("B", 0)]));
        restarted.select(None, PathBuf::new());
        assert!(restarted.slots.is_empty() && restarted.state == State::Inactive);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn demo_accounts_share_an_owned_directory_removed_after_writes_finish() {
        let mut store = Store::default();
        let a = Uuid::from_u128(1);
        let path = store.demo_path(a).unwrap();
        let root = store.demo_directory.clone().unwrap();
        assert!(store.demo_path(Uuid::from_u128(2)).unwrap().starts_with(&root));
        store.select(Some(a), path);
        settle(&mut store);
        store.slots.push(shot("A", 0));
        store.save();
        drop(store);
        assert!(!root.exists());
    }

    #[test]
    fn account_slots_ignore_late_loads_and_do_not_overwrite_unreadable_files() {
        let root = directory();
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let (pa, pb) = (root.join("a.json"), root.join("b.json"));
        write(
            &pa,
            &Document {
                version: 1,
                slots: vec![shot("A", 0)],
            },
        )
        .unwrap();
        write(
            &pb,
            &Document {
                version: 1,
                slots: vec![shot("B", 0)],
            },
        )
        .unwrap();
        let mut store = Store::default();
        store.select(Some(a), pa.clone());
        store.select(Some(b), pb.clone());
        settle(&mut store);
        assert_eq!(store.slots[0].name, "B");
        for bytes in [b"broken".as_slice(), b"{}", b"{\"version\":2,\"slots\":[]}"] {
            std::fs::write(&pa, bytes).unwrap();
            store.select(Some(a), pa.clone());
            settle(&mut store);
            assert!(store.state == State::Failed && store.slots.is_empty());
            store.save();
            settle(&mut store);
            assert_eq!(std::fs::read(&pa).unwrap(), bytes);
        }
        write(
            &pa,
            &Document {
                version: 1,
                slots: vec![shot("Recovered", 0)],
            },
        )
        .unwrap();
        store.reload();
        settle(&mut store);
        assert_eq!(store.slots[0].name, "Recovered");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn account_slots_restore_validates_before_replacement_and_orders_login() {
        let root = directory();
        let path = root.join(FILE);
        let mut store = Store::default();
        let original = Document {
            version: 1,
            slots: vec![shot("Original", 0)],
        };
        write(&path, &original).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        for bad in ["{".into(), r#"{"version":2,"slots":[]}"#.into(), " ".repeat(1024 * 1024 + 1)] {
            assert!(!store.restore(vec![(path.clone(), bad)]).recv().unwrap());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
        let restored = Document {
            version: 1,
            slots: vec![shot("Restored", 0)],
        };
        let done = store.restore(vec![(path.clone(), serde_json::to_string(&restored).unwrap())]);
        store.select(Some(Uuid::from_u128(1)), path.clone());
        settle(&mut store);
        assert!(done.recv().unwrap());
        assert_eq!(store.slots[0].name, "Restored");
        let imported = store.import(vec![shot("Imported", 0)]);
        assert!(store.state == State::Importing);
        store.save(); // a stale save before the UI polls must not undo the import
        assert!(store.flush());
        store.save();
        assert!(store.flush());
        assert_eq!(store.poll_import(&imported), Some(true));
        assert!(store.state == State::Ready);
        assert_eq!(read(&path).unwrap().unwrap().slots[0].name, "Imported");
        let backup = std::fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| *p != path)
            .unwrap();
        assert_eq!(read(&backup).unwrap().unwrap().slots[0].name, "Restored");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn exit_retries_the_newest_unsaved_views_even_after_logout() {
        let root = directory();
        let path = root.join("account").join(FILE);
        let mut store = Store::default();
        store.select(Some(Uuid::from_u128(1)), path.clone());
        settle(&mut store);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
        std::fs::write(path.parent().unwrap(), b"blocks directory").unwrap();
        for name in ["Older", "Newest"] {
            store.slots = vec![shot(name, 0)];
            store.save();
        }
        store.select(None, PathBuf::new());
        assert_eq!(store.queue_exit_retry().recv_timeout(std::time::Duration::from_secs(5)), Ok(false));
        std::fs::remove_file(path.parent().unwrap()).unwrap();
        assert!(!store.flush());
        assert!(!path.exists());
        // The retry must run while shutdown is still waiting on other work.
        let retry = store.queue_exit_retry();
        assert!(store.flush());
        assert_eq!(retry.try_recv(), Ok(true));
        assert_eq!(read(&path).unwrap().unwrap().slots[0].name, "Newest");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn account_slots_failed_writes_retain_edits_and_can_be_retried() {
        let root = directory();
        let path = root.join("account").join(FILE);
        let mut store = Store::default();
        store.select(Some(Uuid::from_u128(1)), path.clone());
        settle(&mut store);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
        std::fs::write(path.parent().unwrap(), b"blocks directory").unwrap();
        store.slots.push(shot("Unsaved", 0));
        store.save();
        assert!(!store.flush());
        store.poll();
        assert!(store.write_failed && store.prompt_open);
        assert_eq!(store.slots[0].name, "Unsaved");
        store.select(None, PathBuf::new());
        store.select(Some(Uuid::from_u128(1)), path.clone());
        assert!(!store.flush());
        store.poll();
        assert!(store.write_failed);
        assert_eq!(store.slots[0].name, "Unsaved");
        std::fs::remove_file(path.parent().unwrap()).unwrap();
        let imported = store.import(vec![shot("Import", 0)]);
        assert!(!store.flush());
        assert_eq!(store.poll_import(&imported), Some(false));
        assert!(store.state == State::Ready);
        assert!(!path.exists());
        store.save();
        settle(&mut store);
        assert!(!store.write_failed);
        assert_eq!(read(&path).unwrap().unwrap().slots[0].name, "Unsaved");
        let _ = std::fs::remove_dir_all(root);
    }
}
