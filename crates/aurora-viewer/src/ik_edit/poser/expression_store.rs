//! The Face tab's expression slots on disk: one JSON file per account,
//! read once and written whole after each change by a thread of its own
//! (as `world::hover_height`), never on the frame thread.
//!
//!   frame thread                     storage thread
//!   Library::open(owner) ──spawn──►  read poser-expressions.json
//!   Library::poll()      ◄─slots───  (missing or unreadable: built-ins)
//!   add/rename/…/remove  ──slots──►  write_latest: atomic write, retried
//!
//! Aurora's own: Firestorm has no expression presets.
use super::expressions::{Joint, Slot, defaults};
use crate::atomic_file::{Published, read_published};
use crossbeam_channel::{self as mpsc, Receiver, Sender, TryRecvError};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use uuid::Uuid;

/// The file, in the account's folder.
const FILE: &str = "poser-expressions.json";
/// The format written; a newer one is read as far as it is understood.
const VERSION: u32 = 1;
/// The most slots kept: a file edited by hand cannot fill the panel.
pub(super) const MAX_SLOTS: usize = 64;

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    slots: Vec<Slot>,
}

/// The slots of a file's bytes; `None` when they are not ours.
fn parse(bytes: &[u8]) -> Option<Vec<Slot>> {
    let mut saved = serde_json::from_slice::<Saved>(bytes).ok()?;
    saved.slots.truncate(MAX_SLOTS);
    Some(saved.slots)
}

/// The slots of the file at `path`; `None` without one. A file that is not
/// ours is set aside, or the first edit would replace it (as
/// `credentials::read_journal`). An error: the file is there, not to be written.
fn load(path: &Path) -> std::io::Result<Option<Vec<Slot>>> {
    let bytes = match read_published(path) {
        Published::Bytes(bytes) => bytes,
        Published::Absent => return Ok(None),
        Published::Refused(error) => return Err(error),
    };
    if let Some(slots) = parse(&bytes) {
        return Ok(Some(slots));
    }

    let aside = path.with_extension("unreadable.json");
    std::fs::rename(path, &aside)?;
    log::warn!("poser expressions unreadable: set aside as {}", aside.display());
    Ok(None)
}

struct Storage {
    /// Where the file's slots come from; `None` once it is read.
    loaded: Option<Receiver<Vec<Slot>>>,
    writer: Option<Sender<Vec<Slot>>>,
    worker: Option<JoinHandle<()>>,
}

impl Storage {
    /// The thread that reads the file at `path`, then writes each list sent.
    fn start(path: PathBuf) -> std::io::Result<Self> {
        let (loaded_tx, loaded) = mpsc::unbounded();
        let (writer, writes) = mpsc::unbounded::<Vec<Slot>>();
        let worker = std::thread::Builder::new().name("aurora-poser-expressions".into()).spawn(move || {
            match load(&path) {
                Ok(Some(slots)) => {
                    let _ = loaded_tx.send(slots);
                }
                Ok(None) => {}
                Err(error) => {
                    log::warn!("Cannot read the poser's expressions, this session's changes are not saved: {error}");
                    return;
                }
            }
            drop(loaded_tx);
            crate::save_retry::write_latest("poser expressions", &writes, |slots| {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let saved = Saved {
                    version: VERSION,
                    slots: slots.clone(),
                };
                let json = serde_json::to_vec_pretty(&saved).map_err(std::io::Error::other)?;
                crate::atomic_file::write(&path, &json)
            });
        })?;
        Ok(Self {
            loaded: Some(loaded),
            writer: Some(writer),
            worker: Some(worker),
        })
    }
}

impl Drop for Storage {
    /// The last list still owed is written before the thread ends.
    fn drop(&mut self) {
        self.writer.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// The slots shown on the Face tab: the built-ins until the account's file
/// is read, then the file's. Without `open` (tests), in memory only.
pub(super) struct Library {
    slots: Vec<Slot>,
    owner: Option<Uuid>,
    storage: Option<Storage>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            slots: defaults(),
            owner: None,
            storage: None,
        }
    }
}

impl Library {
    /// The account's slots, read in the background; again for another
    /// account only.
    pub fn open(&mut self, owner: Uuid) {
        if self.owner == Some(owner) {
            return;
        }
        *self = Self {
            owner: Some(owner),
            ..Self::default()
        };
        // the offline demo keeps its slots in memory: a run leaves nothing
        // for the next one
        if std::env::var_os("AURORA_DEMO").is_some() {
            return;
        }
        let path = crate::settings::account_dir(&owner).join(FILE);
        match Storage::start(path) {
            Ok(storage) => self.storage = Some(storage),
            Err(error) => log::warn!("Cannot start the poser's expression storage: {error}"),
        }
    }

    /// The file is still being read: nothing is edited until then, or the
    /// built-ins would be written over its slots.
    pub fn loading(&self) -> bool {
        self.storage.as_ref().is_some_and(|s| s.loaded.is_some())
    }

    /// Take the file's slots once read. True when they replaced the list: an
    /// index into it is another slot's.
    pub fn poll(&mut self) -> bool {
        let Some(storage) = &mut self.storage else {
            return false;
        };
        let read = match storage.loaded.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => return false,
            Some(read) => read,
        };
        storage.loaded = None;
        let Ok(slots) = read else {
            return false;
        };
        self.slots = slots;
        true
    }

    /// No room for another slot.
    pub fn full(&self) -> bool {
        self.slots.len() >= MAX_SLOTS
    }

    pub fn slots(&self) -> &[Slot] {
        &self.slots
    }

    /// A new slot at the end; its index, or `None` when full or loading.
    pub fn add(&mut self, slot: Slot) -> Option<usize> {
        if self.full() || self.loading() {
            return None;
        }
        self.slots.push(slot);
        self.save();
        Some(self.slots.len() - 1)
    }

    /// The slot's joints replaced by `joints` (a face captured).
    pub fn replace(&mut self, index: usize, joints: Vec<Joint>) {
        if self.loading() {
            return;
        }
        let Some(slot) = self.slots.get_mut(index) else {
            return;
        };
        slot.joints = joints;
        // a captured face is the user's own: no longer one-sided
        slot.sided = false;
        self.save();
    }

    /// The slot named `name`; empty: a built-in's own name back.
    pub fn rename(&mut self, index: usize, name: &str) {
        if self.loading() {
            return;
        }
        let Some(slot) = self.slots.get_mut(index) else {
            return;
        };
        let name = name.trim();
        if slot.name == name {
            return;
        }
        slot.name = name.to_string();
        self.save();
    }

    pub fn remove(&mut self, index: usize) {
        if index >= self.slots.len() || self.loading() {
            return;
        }
        self.slots.remove(index);
        self.save();
    }

    /// The built-ins that were deleted, back at the end, as many as there
    /// is room for; the others and the user's slots stay as they are.
    pub fn restore(&mut self) {
        if self.loading() {
            return;
        }
        let room = MAX_SLOTS.saturating_sub(self.slots.len());
        let missing: Vec<_> = defaults()
            .into_iter()
            .filter(|d| !self.slots.iter().any(|s| s.builtin == d.builtin))
            .take(room)
            .collect();
        if missing.is_empty() {
            return;
        }
        self.slots.extend(missing);
        self.save();
    }

    fn save(&self) {
        if let Some(writer) = self.storage.as_ref().and_then(|s| s.writer.as_ref()) {
            let _ = writer.send(self.slots.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joint(name: &str) -> Joint {
        Joint {
            joint: name.into(),
            turn: [0.0, 5.0, 0.0],
            shift: [1.0, 0.0, 0.0],
        }
    }

    fn user(name: &str) -> Slot {
        Slot {
            builtin: None,
            name: name.into(),
            sided: false,
            joints: vec![joint("mFaceJaw")],
        }
    }

    #[test]
    fn a_saved_file_reads_back_and_a_foreign_one_does_not() {
        let mut slots = defaults();
        slots.push(user("Smirk"));
        let json = serde_json::to_vec(&Saved {
            version: VERSION,
            slots: slots.clone(),
        })
        .unwrap();
        assert_eq!(parse(&json), Some(slots));
        assert_eq!(parse(b"{\"anything\": 1}"), None);
        assert_eq!(parse(b"not json"), None);
    }

    #[test]
    fn a_hand_edited_file_keeps_at_most_the_limit() {
        let slots: Vec<_> = (0..MAX_SLOTS + 10).map(|i| user(&format!("e{i}"))).collect();
        let json = serde_json::to_vec(&Saved { version: VERSION, slots }).unwrap();
        assert_eq!(parse(&json).unwrap().len(), MAX_SLOTS);
    }

    #[test]
    fn slots_are_added_renamed_replaced_removed_and_restored() {
        let mut library = Library::default();
        let builtins = library.slots().len();

        let added = library.add(user("Smirk")).unwrap();
        assert_eq!(added, builtins);

        // a built-in renamed keeps what it is; an empty name gives its own back
        library.rename(0, "  Grin ");
        assert_eq!(library.slots()[0].name, "Grin");
        assert!(library.slots()[0].builtin.is_some());
        library.rename(0, "");
        assert!(library.slots()[0].name.is_empty());

        // a face captured over the Wink makes it two-sided
        let wink = library.slots().iter().position(|s| s.sided).unwrap();
        library.replace(wink, vec![joint("mFaceLipUpperCenter")]);
        assert!(!library.slots()[wink].sided);
        assert_eq!(library.slots()[wink].joints, vec![joint("mFaceLipUpperCenter")]);

        // restore brings back the deleted built-ins only, at the end
        library.remove(1);
        library.remove(0);
        library.restore();
        assert_eq!(library.slots().len(), builtins + 1);
        assert_eq!(library.slots()[builtins - 2].name, "Smirk");
        assert_eq!(library.slots()[wink - 2].joints, vec![joint("mFaceLipUpperCenter")], "edits stay");

        // full
        assert!(!library.full());
        while library.add(user("more")).is_some() {}
        assert_eq!(library.slots().len(), MAX_SLOTS);
        assert!(library.full());

        // no room: a deleted built-in waits, and nothing is dropped for it
        library.remove(0);
        library.add(user("last"));
        library.restore();
        assert_eq!(library.slots().len(), MAX_SLOTS);
        assert_eq!(library.slots().last().unwrap().name, "last");
    }

    /// A library whose file is still being read, and where its slots come from.
    fn being_read() -> (Sender<Vec<Slot>>, Library) {
        let (tx, loaded) = mpsc::unbounded();
        let library = Library {
            storage: Some(Storage {
                loaded: Some(loaded),
                writer: None,
                worker: None,
            }),
            ..Library::default()
        };
        (tx, library)
    }

    /// An edit of the built-ins would be written over the file's slots.
    #[test]
    fn nothing_is_edited_before_the_file_is_read() {
        let (tx, mut library) = being_read();
        assert_eq!(library.add(user("mine")), None);
        library.rename(0, "Grin");
        library.replace(0, Vec::new());
        library.remove(0);
        assert_eq!(library.slots(), defaults());

        tx.send(vec![user("from disk")]).unwrap();
        assert!(library.poll(), "a replaced list says so");
        assert_eq!(library.slots(), &[user("from disk")]);
        assert_eq!(library.add(user("mine")), Some(1));
    }

    #[test]
    fn without_a_file_the_built_ins_are_edited() {
        let (tx, mut library) = being_read();
        drop(tx);
        assert!(!library.poll(), "the list stays");
        assert_eq!(library.add(user("mine")), Some(defaults().len()));
    }

    /// The first edit would replace a file that could not be read.
    #[test]
    fn an_unreadable_file_is_set_aside_before_a_write() {
        const BROKEN: &[u8] = b"{ half a file";
        let root = std::env::temp_dir().join(format!("aurora-poser-expressions-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join(FILE);
        std::fs::write(&path, BROKEN).unwrap();

        let mut library = Library {
            storage: Some(Storage::start(path.clone()).unwrap()),
            ..Library::default()
        };
        let builtins = library.slots().len();
        let mut added = None;
        while added.is_none() {
            library.poll();
            added = library.add(user("mine"));
            std::thread::yield_now();
        }
        // waits for the write
        drop(library);

        let written = parse(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(written.len(), builtins + 1);
        let aside = std::fs::read(path.with_extension("unreadable.json"));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(aside.ok().as_deref(), Some(BROKEN));
    }
}
