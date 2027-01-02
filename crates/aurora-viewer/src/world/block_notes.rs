//! Local notes and dates of the block list (People › Blocked), an Aurora
//! addition behind the `block_notes` setting (off by default, #6782).
//!
//! The server's block list keeps only `type id name|flags` per entry, so
//! the note ("why") and the date are kept by the viewer alone, in the
//! account's settings folder (`accounts/<agent>/block_notes.txt`), with the
//! account's other preference files: the settings backup carries it to
//! another PC (`settings/backup.rs`). Nothing of it is ever sent to the server nor
//! written into an entry's name (AGENTS.md section 2, "No data of our own
//! in shared places"). None of the Second Life viewer, Firestorm or Alchemy
//! has block notes; the nearest precedent is the Second Life viewer's
//! LLRenderMuteList, which keeps the date of each "do not render" avatar
//! in a local file the same way.
//!
//! A note is a reason from a short list (spam, harassment…), stored as a
//! code so that it reads in the interface's language, and an optional text.
//!
//! An entry blocked from Aurora while the setting is on gets its real
//! date; one Aurora first finds on the list (blocked before, or in another
//! viewer) gets the day it was first seen, marked as such. An entry
//! unblocked here loses its note at once, one that leaves the list another
//! way at the next sync. What was noted before the setting is turned off is
//! written as it turns off (a write that fails is tried again as the viewer
//! ends); nothing else is read or written while it is off, and an unblock
//! made meanwhile is remembered for the session.

use super::mutes::{Mute, MuteList, MuteType};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use uuid::Uuid;

/// The notes' file in an account's settings folder; the settings backup
/// carries it (`settings::backup::ACCOUNT_FILES`).
pub const FILE: &str = "block_notes.txt";

/// Longest note kept, in characters.
pub const NOTE_MAX: usize = 500;

/// First line of the file.
const HEADER: &str = "# Aurora block notes v1";

/// A block list entry: its id, or its name for a by-name entry.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Id(Uuid),
    Name(String),
}

impl Key {
    pub fn of(id: &Uuid, name: &str) -> Key {
        if id.is_nil() { Key::Name(name.to_owned()) } else { Key::Id(*id) }
    }

    pub fn of_mute(m: &Mute) -> Key {
        if m.kind == MuteType::ByName {
            Key::Name(m.name.clone())
        } else {
            Key::Id(m.id)
        }
    }
}

/// Why an entry was blocked, from the "Why?" dialog's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Spam,
    Harassment,
    Griefing,
    Scam,
    Noisy,
    Personal,
    /// The text says why.
    Other,
}

impl Reason {
    pub const ALL: [Reason; 7] = [
        Reason::Spam,
        Reason::Harassment,
        Reason::Griefing,
        Reason::Scam,
        Reason::Noisy,
        Reason::Personal,
        Reason::Other,
    ];

    /// The list offered for an entry: an object's starts with Noisy, and
    /// harassment (a person's doing) is not offered for it.
    pub fn choices(object: bool) -> Vec<Reason> {
        if object {
            let mut list = vec![Reason::Noisy];
            list.extend(Reason::ALL.into_iter().filter(|r| !matches!(r, Reason::Noisy | Reason::Harassment)));
            list
        } else {
            Reason::ALL.to_vec()
        }
    }

    /// The code kept in the file.
    pub fn code(self) -> &'static str {
        match self {
            Reason::Spam => "spam",
            Reason::Harassment => "harassment",
            Reason::Griefing => "griefing",
            Reason::Scam => "scam",
            Reason::Noisy => "noisy",
            Reason::Personal => "personal",
            Reason::Other => "other",
        }
    }

    pub fn from_code(code: &str) -> Option<Reason> {
        Reason::ALL.into_iter().find(|r| r.code() == code)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// Seconds since the epoch.
    pub date: i64,
    /// `date` is the day Aurora first saw the entry, not when it was blocked.
    pub first_seen: bool,
    pub reason: Option<Reason>,
    pub text: String,
}

impl Note {
    fn dated(date: i64, first_seen: bool) -> Note {
        Note {
            date,
            first_seen,
            reason: None,
            text: String::new(),
        }
    }

    /// The user wrote something in it: a reason or a text.
    fn written(&self) -> bool {
        self.reason.is_some() || !self.text.is_empty()
    }
}

/// Seconds before a write that failed is tried again.
const RETRY: i64 = 30;

/// Notes on their way to an account's file.
#[derive(Debug, Clone, Default)]
struct Unwritten {
    notes: BTreeMap<Key, Note>,
    /// None: `notes` is the whole file. For notes made before the file was
    /// read, the entries unblocked meanwhile: they are joined to it (`join`).
    gone: Option<BTreeSet<Key>>,
    /// The entries whose text was taken out before the file was read.
    cleared: BTreeSet<Key>,
}

impl Unwritten {
    /// The file's notes once these are written over `file`, as it reads.
    fn over(self, mut file: BTreeMap<Key, Note>) -> BTreeMap<Key, Note> {
        match self.gone {
            None => self.notes,
            Some(gone) => {
                join(&mut file, self.notes, &gone, &self.cleared);
                file
            }
        }
    }

    /// These, then the `newer` ones, as one write.
    fn then(mut self, newer: Unwritten) -> Unwritten {
        let Some(gone) = newer.gone else {
            return newer;
        };
        join(&mut self.notes, newer.notes, &gone, &newer.cleared);
        if let Some(all) = &mut self.gone {
            all.extend(gone);
            self.cleared.extend(newer.cleared);
        }
        self
    }

    fn is_empty(&self) -> bool {
        self.notes.is_empty() && self.gone.as_ref().is_some_and(BTreeSet::is_empty)
    }
}

/// The notes whose last write failed, by account: nothing else holds them.
/// Shared with the writes on the save threads, and kept from one session to
/// the next (`BlockNotes::next_session`).
type Owed = Arc<Mutex<BTreeMap<Uuid, Unwritten>>>;

fn lock(owed: &Owed) -> MutexGuard<'_, BTreeMap<Uuid, Unwritten>> {
    owed.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A block just made from Aurora: the "Why?" dialog asks for its note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub key: Key,
    pub name: String,
    /// An object (or a by-name entry): its own list of reasons.
    pub object: bool,
}

#[derive(Debug, Default)]
pub struct BlockNotes {
    /// The `block_notes` setting, copied every frame (`set_enabled`).
    pub enabled: bool,
    notes: BTreeMap<Key, Note>,
    /// Whose file `notes` holds (nil: none read yet).
    agent: Uuid,
    /// The block list last followed: its version, and whether it was the
    /// server's (the server's answer may confirm a list without changing it).
    synced: Option<(u64, bool)>,
    dirty: bool,
    /// The writes that failed: this account's is tried again (`RETRY`), a
    /// session that ended's when its account comes back, or as the viewer
    /// ends.
    owed: Owed,
    /// The accounts whose file this run wrote or tried to: a write still
    /// under way as the viewer ends may yet fail, and be owed.
    wrote: BTreeSet<Uuid>,
    /// When a failed write was last tried again.
    retried: i64,
    /// The entries of the block list last looked at: one that leaves it
    /// here loses its note, whatever the list's source.
    listed: BTreeSet<Key>,
    /// The entries unblocked before the account's file was read: what it
    /// says of them is of a block that ended.
    gone: BTreeSet<Key>,
    /// The entries whose text was taken out before the account's file was
    /// read: an empty text there says no more than "not typed" (`join`).
    cleared: BTreeSet<Key>,
    /// The account whose file could not be read, said once in the log.
    unread: Uuid,
    /// When a file was last read: one that did not read waits for `RETRY`.
    read_at: i64,
    /// The demo's notes: kept in memory, never written.
    memory_only: bool,
    /// Bumped on every change.
    pub version: u64,
    /// The "Why?" dialog to open, taken by the interface.
    pub prompt: Option<Prompt>,
}

impl BlockNotes {
    /// The notes' file of `agent`, under the folder of the accounts
    /// (`settings::accounts_dir`).
    pub fn file(accounts: &Path, agent: &Uuid) -> PathBuf {
        accounts.join(agent.to_string()).join(FILE)
    }

    /// The next `tick` reads or writes the file: it needs the accounts'
    /// folder, which is not looked up on the other frames.
    pub fn wants_files(&self, agent: Uuid) -> bool {
        self.enabled && !agent.is_nil() && (self.agent != agent || self.dirty)
    }

    pub fn get(&self, key: &Key) -> Option<&Note> {
        self.notes.get(key)
    }

    /// The setting's value. Turned off, what was noted until then is
    /// written now, the account's file read yet or not: nothing noted later
    /// is, and a question not asked yet is not asked.
    pub fn set_enabled(&mut self, on: bool, agent: Uuid, accounts: impl FnOnce() -> Option<PathBuf>) {
        if self.enabled && !on {
            self.finish(agent, accounts().as_deref());
            self.prompt = None;
        }
        self.enabled = on;
    }

    /// The notes of the next session: nobody's yet, with the writes of this
    /// one that fail.
    pub fn next_session(&self) -> BlockNotes {
        BlockNotes {
            enabled: self.enabled,
            owed: self.owed.clone(),
            wrote: self.wrote.clone(),
            ..Default::default()
        }
    }

    fn owes(&self, agent: Uuid) -> bool {
        lock(&self.owed).contains_key(&agent)
    }

    /// Per frame: read the account's file once, date the entries first
    /// seen, drop the notes of entries no longer blocked, save a change.
    pub fn tick(&mut self, mutes: &MuteList, agent: Uuid, accounts: Option<&Path>, now: i64) {
        if !self.enabled || agent.is_nil() {
            return;
        }
        if self.agent != agent {
            // a file that did not read is not opened again at every tick
            if self.unread == agent && now.abs_diff(self.read_at) < RETRY as u64 {
                return;
            }
            self.read_at = now;
            if !self.load(accounts, agent) {
                // the file is there and did not read: nothing is matched or
                // written over it, and it is read again later
                return;
            }
        }
        let seen = (mutes.version, mutes.is_loaded_from_server());
        if mutes.is_loaded() && self.synced != Some(seen) {
            self.synced = Some(seen);
            self.follow(&mutes.entries(), seen.1, now);
        }
        if now.abs_diff(self.retried) >= RETRY as u64 && self.owes(agent) {
            self.retried = now;
            self.dirty = true;
        }
        self.flush(accounts);
    }

    /// Follow a change of the block list. Only the server's list (or the
    /// cache it said to use) is the truth, matched in full by `sync`. A list
    /// that a local block made "loaded" while the server's is awaited holds
    /// only what was blocked here, and the cached copy used when the server
    /// stays silent may be an old one: matching either would drop the note
    /// of every entry it lacks. There, only an entry that was on the list
    /// and left it (an unblock made here) loses its note.
    fn follow(&mut self, entries: &[Mute], from_server: bool, now: i64) {
        if from_server {
            self.sync(entries, now);
        } else {
            let keys: BTreeSet<Key> = entries.iter().map(Key::of_mute).collect();
            let before = self.notes.len();
            let listed = &self.listed;
            self.notes.retain(|k, _| keys.contains(k) || !listed.contains(k));
            if self.notes.len() != before {
                self.changed();
            }
            self.listed = keys;
        }
    }

    /// Before the session or the viewer ends, or the setting turns off:
    /// write a note saved since the last tick, unless the setting is off
    /// already. One made before the account's notes were first read (the
    /// tick runs with the social poll, the setting takes effect at once)
    /// is joined to them on the file's save thread, after the saves still
    /// under way (an earlier session's, a settings backup being restored:
    /// `after_restore`), so that it is not lost with the
    /// session and nothing is waited for here; a file that does not read is
    /// still left as it is.
    pub fn finish(&mut self, agent: Uuid, accounts: Option<&Path>) {
        if !self.enabled {
            return;
        }
        // a write that failed is tried again with it
        self.dirty |= self.owes(agent);
        if let (true, true, Some(dir)) = (self.agent.is_nil(), self.dirty && !agent.is_nil(), accounts) {
            self.dirty = false;
            let early = Unwritten {
                notes: self.notes.clone(),
                gone: Some(self.gone.clone()),
                cleared: self.cleared.clone(),
            };
            let path = Self::file(dir, &agent);
            after_restore(dir, path.clone(), self.write(path, agent, early));
        }
        self.flush(accounts);
    }

    /// As the viewer ends, after the saves' wait: the writes that failed,
    /// those of the sessions before included, are tried a last time. On the
    /// save threads, after the saves still under way (one that fails only
    /// then is tried again too): `main` waits for them, with its bound. The
    /// setting may be off by now: what is owed was noted while it was on.
    pub fn save_before_exit(&mut self, accounts: Option<&Path>) {
        let Some(dir) = accounts.filter(|_| !self.memory_only) else {
            return;
        };
        for agent in self.wrote.clone() {
            let path = Self::file(dir, &agent);
            // nothing of its own: what is still owed when its turn comes
            let nothing = Unwritten {
                gone: Some(BTreeSet::new()),
                ..Default::default()
            };
            after_restore(dir, path.clone(), self.write(path, agent, nothing));
        }
    }

    /// Write a change not written yet, each tick.
    pub fn flush(&mut self, accounts: Option<&Path>) {
        // without the folder (a frame that did not ask for it) the change
        // waits for the next tick
        if self.dirty && !self.agent.is_nil() && (accounts.is_some() || self.memory_only) {
            self.dirty = false;
            self.save(accounts);
        }
    }

    /// Read `agent`'s notes. False when its file is there and could not be
    /// read, or still has a write under way (a session that just ended, a
    /// settings backup being restored):
    /// the notes stay as they are (nobody's yet), so that neither a passing
    /// failure nor an older file ever replaces the saved notes. The next
    /// tick tries again; nothing waits on the frame thread.
    fn load(&mut self, accounts: Option<&Path>, agent: Uuid) -> bool {
        let path = accounts.map(|dir| Self::file(dir, &agent));
        let restore = accounts.and_then(restore_of);
        if under_way(restore.as_deref(), path.as_deref(), crate::saves::waiting) {
            // (its thread, had the system refused it one)
            crate::saves::retry();
            return false;
        }
        let mut notes = match path.map(|path| read(&path)) {
            None => BTreeMap::new(),
            Some(Ok(notes)) => notes,
            Some(Err(e)) => {
                if self.unread != agent {
                    self.unread = agent;
                    log::warn!("block notes: the file could not be read, kept as it is: {e}");
                }
                return false;
            }
        };
        // what an earlier session of this account could not write: written
        // again with this one's
        if let Some(owed) = lock(&self.owed).get(&agent) {
            notes = owed.clone().over(notes);
            self.dirty = true;
        }
        // what was done before this first reading (still nobody's notes);
        // another account's never mix in
        let gone = std::mem::take(&mut self.gone);
        let cleared = std::mem::take(&mut self.cleared);
        if self.agent.is_nil() {
            self.dirty |= !self.notes.is_empty() || !gone.is_empty();
            join(&mut notes, std::mem::take(&mut self.notes), &gone, &cleared);
        }
        self.notes = notes;
        self.agent = agent;
        self.synced = None;
        self.listed.clear();
        self.version += 1;
        true
    }

    /// The demo's notes for `agent`, for the run: no file is read or written.
    pub fn seed(&mut self, agent: Uuid, notes: Vec<(Key, Note)>) {
        self.agent = agent;
        self.synced = None;
        self.memory_only = true;
        self.notes = notes.into_iter().collect();
        self.version += 1;
    }

    fn save(&mut self, accounts: Option<&Path>) {
        let Some(dir) = accounts.filter(|_| !self.memory_only) else {
            return;
        };
        let path = Self::file(dir, &self.agent);
        let whole = Unwritten {
            notes: self.notes.clone(),
            gone: None,
            cleared: BTreeSet::new(),
        };
        let job = self.write(path.clone(), self.agent, whole);
        crate::saves::replace(path, job);
    }

    /// The write of `new` at `path`, `agent`'s file, with what is owed to it
    /// when it runs. On the disk before what is owed is let go of, like the
    /// restore of a settings backup (`atomic_file::write`). One that fails is
    /// owed in its turn.
    fn write(&mut self, path: PathBuf, agent: Uuid, new: Unwritten) -> impl FnOnce() + Send + use<> {
        self.wrote.insert(agent);
        let owed = self.owed.clone();
        move || {
            let before = lock(&owed).get(&agent).cloned();
            let new = match before {
                Some(before) => before.then(new),
                None => new,
            };
            if new.is_empty() {
                return;
            }
            let publish = || {
                let file = if new.gone.is_some() { read(&path)? } else { BTreeMap::new() };
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                crate::atomic_file::write(&path, to_text(&new.clone().over(file)).as_bytes())
            };
            match publish() {
                Ok(()) => {
                    lock(&owed).remove(&agent);
                }
                Err(e) => {
                    log::warn!("block notes: not written, kept to be tried again: {e}");
                    lock(&owed).insert(agent, new);
                }
            }
        }
    }

    /// An entry unblocked here, whole: its note goes with it at once, the
    /// setting off too, so that a new block of the same one starts without
    /// it, however soon it comes.
    pub fn unblocked(&mut self, key: Key) {
        let noted = self.notes.remove(&key).is_some();
        self.listed.remove(&key);
        let unread = self.agent.is_nil();
        if unread {
            self.gone.insert(key);
        }
        if noted || unread {
            self.changed();
        }
    }

    /// Match the notes to the block list: a date for each entry not seen
    /// yet, no note for an entry that left it.
    pub fn sync(&mut self, entries: &[Mute], now: i64) {
        let keys: BTreeSet<Key> = entries.iter().map(Key::of_mute).collect();
        let before = self.notes.len();
        self.notes.retain(|k, _| keys.contains(k));
        let mut changed = self.notes.len() != before;
        for key in &keys {
            self.notes.entry(key.clone()).or_insert_with(|| {
                changed = true;
                Note::dated(now, true)
            });
        }
        self.listed = keys;
        if changed {
            self.changed();
        }
    }

    /// A new entry blocked from Aurora: its real date, and the "Why?"
    /// dialog when `ask`. A note already written for it stays: an unblock
    /// takes its note, so the entry was still blocked, and looked new only
    /// because the server's list had not come yet.
    pub fn blocked(&mut self, key: Key, name: &str, object: bool, now: i64, ask: bool) {
        if !self.enabled {
            return;
        }
        if !self.notes.get(&key).is_some_and(Note::written) {
            self.notes.insert(key.clone(), Note::dated(now, false));
            self.changed();
        }
        if ask {
            self.prompt = Some(Prompt {
                key,
                name: name.to_owned(),
                object,
            });
        }
    }

    /// Set an entry's reason and text (trimmed, at most NOTE_MAX
    /// characters). An entry the notes do not know yet is dated now, as
    /// first seen.
    pub fn set_note(&mut self, key: Key, reason: Option<Reason>, text: &str, now: i64) {
        let text = clean(text);
        let note = self.notes.entry(key).or_insert_with(|| Note::dated(now, true));
        if note.text != text || note.reason != reason {
            note.text = text;
            note.reason = reason;
            self.changed();
        }
    }

    /// Set what the dialog changed (`ui::block_note::Outcome::Save`): a part
    /// left as it was shown (None) keeps what the note says now, which the
    /// account's file, read meanwhile, may have brought. Nothing is set once
    /// the notes are off, nor for an entry that was unblocked while the
    /// dialog was open: the next block of the same one would start with it.
    /// `mutes` is the block list as it is now, which the notes may not have
    /// followed yet (`tick`).
    pub fn change_note(&mut self, key: Key, reason: Option<Reason>, text: Option<&str>, mutes: &MuteList, now: i64) {
        if !self.enabled || self.left(&key, mutes) {
            return;
        }
        let (was, words) = self.get(&key).map(|n| (n.reason, n.text.clone())).unwrap_or_default();
        let unread = self.agent.is_nil();
        if unread && text.is_some_and(|text| clean(text).is_empty()) && self.cleared.insert(key.clone()) {
            self.changed();
        }
        self.set_note(key, reason.or(was), text.unwrap_or(&words), now);
    }

    /// `key` is no longer blocked, as far as is known: it has no note, and
    /// it is not on the block list, or was unblocked here while there is no
    /// list yet. An entry on the list without a note yet (not followed yet,
    /// or the list the viewer falls back on, which dates none) is not taken
    /// for one that left.
    fn left(&self, key: &Key, mutes: &MuteList) -> bool {
        if self.notes.contains_key(key) {
            false
        } else if mutes.is_loaded() {
            !mutes.entries().iter().any(|m| Key::of_mute(m) == *key)
        } else {
            self.gone.contains(key)
        }
    }

    /// What a settings backup needs besides the files: see [`ForBackup`]. A
    /// note saved since the last tick is written first, one made before the
    /// account's file was read included (`finish`).
    pub fn for_backup(&mut self, agent: Uuid, accounts: Option<&Path>) -> ForBackup {
        self.finish(agent, accounts);
        ForBackup {
            owed: self.owed.clone(),
            wrote: self.wrote.clone(),
        }
    }

    /// For a settings backup about to be restored: see [`ForRestore`].
    pub fn for_restore(&self) -> ForRestore {
        ForRestore { owed: self.owed.clone() }
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.version += 1;
    }
}

/// The notes a settings backup would miss in the accounts' files: those of a
/// write still under way, and those of a write that failed, which only the
/// memory holds.
pub struct ForBackup {
    owed: Owed,
    wrote: BTreeSet<Uuid>,
}

/// What [`ForBackup::settle`] found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Settled {
    /// The text of the notes' file of each account that is owed a write, as
    /// that write would leave it.
    pub texts: BTreeMap<Uuid, String>,
    /// Some notes are in neither these texts nor the files.
    pub missing: bool,
}

impl Settled {
    /// The backup lacks notes, given what it could not read (`unread`,
    /// `settings::backup::Backup::read_files`): a notes' file whose text is
    /// not given here, or the folder of the `accounts`.
    pub fn lacks(&self, accounts: &Path, unread: &[PathBuf]) -> bool {
        self.missing
            || unread.iter().any(|path| {
                // an account's folder that did not list holds its notes too
                let notes = if path.parent() == Some(accounts) {
                    path.join(FILE)
                } else {
                    path.clone()
                };
                path == accounts || notes.ends_with(FILE) && !self.texts.keys().any(|id| BlockNotes::file(accounts, id) == notes)
            })
    }
}

/// How long a restore waits for its turn among the writes of an account's
/// notes, off the frame thread: past it, it says that it did not write them
/// all, and they are still written when their turn comes.
const RESTORE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The notes a settings backup being restored puts back: they take the
/// place of what the viewer still had to write to the same file.
pub struct ForRestore {
    owed: Owed,
}

impl ForRestore {
    /// Write the backup's notes (`text`) at `path`, `agent`'s file, from the
    /// restore's save thread. In the file's own queue: after the writes of a
    /// session that ended just before, which would replace them. What such a
    /// write could not put on the disk is of before the restore too: it is no
    /// longer owed, once the backup's notes are there. (A note made since the
    /// restore was asked waits for its end: `after_restore`.)
    pub fn write(&self, path: PathBuf, agent: Uuid, text: &str) -> std::io::Result<()> {
        let (done, answer) = std::sync::mpsc::channel();
        let (owed, file, text) = (self.owed.clone(), path.clone(), text.to_owned());
        crate::saves::in_turn(path.clone(), move || {
            let written = crate::atomic_file::write(&file, text.as_bytes());
            if written.is_ok() {
                lock(&owed).remove(&agent);
            }
            let _ = done.send(written);
        });
        crate::saves::wait_for(&path, RESTORE_WAIT);
        answer
            .try_recv()
            .unwrap_or_else(|_| Err(std::io::Error::from(std::io::ErrorKind::TimedOut)))
    }
}

impl ForBackup {
    /// Wait for the writes under way, each `timeout` at most, before the
    /// backup reads the files, and give what is still owed to them. Off the
    /// frame thread.
    pub fn settle(&self, accounts: &Path, timeout: std::time::Duration) -> Settled {
        let mut settled = Settled::default();
        // a write that waits for a restore is in its queue first (`after_restore`)
        let restored = restore_of(accounts).is_none_or(|restore| crate::saves::wait_for(&restore, timeout));
        for agent in &self.wrote {
            let path = BlockNotes::file(accounts, agent);
            settled.missing |= !(crate::saves::wait_for(&path, timeout) && restored);
            let Some(owed) = lock(&self.owed).get(agent).cloned() else {
                continue;
            };
            let file = if owed.gone.is_some() { read(&path) } else { Ok(BTreeMap::new()) };
            match file {
                Ok(file) => {
                    settled.texts.insert(*agent, to_text(&owed.over(file)));
                }
                Err(e) => {
                    log::warn!("block notes: left out of the settings backup, the file could not be read: {e}");
                    settled.missing = true;
                }
            }
        }
        settled
    }
}

/// A write of the notes' `file` is still to come: a settings backup being
/// restored (`restore`) or a save of the file. The restore is asked first: a
/// job that waited for it enters the file's queue before the restore leaves
/// its own (`after_restore`), so it is seen in one or the other. The other
/// way round it could go from the one not asked yet to the one just asked.
fn under_way(restore: Option<&Path>, file: Option<&Path>, waiting: impl FnMut(&Path) -> bool) -> bool {
    [restore, file].into_iter().flatten().any(waiting)
}

/// The name a settings backup is restored under in the saves' queues
/// (`app/settings_backup.rs`): it writes the files of every account in the
/// `accounts` folder.
fn restore_of(accounts: &Path) -> Option<PathBuf> {
    accounts.parent().map(|config| config.join(crate::settings::backup::RESTORE))
}

/// Run `job`, a write of the notes' file at `path`, after the file's saves
/// and after a settings backup still being restored: it writes this file too,
/// in a queue of its own, so that a write that did not wait for it would be
/// replaced by the backup's file, or put back what it read before. Nothing is
/// waited for here. The restore stays listed until `job` is in the file's
/// queue: whoever waits for both (`load`, the exit) sees one or the other.
fn after_restore(accounts: &Path, path: PathBuf, job: impl FnOnce() + Send + 'static) {
    match restore_of(accounts).filter(|restore| crate::saves::waiting(restore)) {
        Some(restore) => crate::saves::in_turn(restore, move || crate::saves::in_turn(path, job)),
        None => crate::saves::in_turn(path, job),
    }
}

/// Join to the `file`'s notes what was done before it was read: the entries
/// `gone` (unblocked) lose what it says of them, and the `early` notes are
/// joined as if made after the reading: an entry the file has words of was
/// still blocked, so it keeps its date, and the words the early note lacks,
/// unless they were taken out (`cleared`).
fn join(file: &mut BTreeMap<Key, Note>, early: BTreeMap<Key, Note>, gone: &BTreeSet<Key>, cleared: &BTreeSet<Key>) {
    file.retain(|key, _| !gone.contains(key));
    for (key, early) in early {
        match file.get_mut(&key) {
            // (`first_seen`: written of an entry on the list, not a new block)
            Some(saved) if saved.written() || early.first_seen => {
                saved.reason = early.reason.or(saved.reason);
                if !early.text.is_empty() || cleared.contains(&key) {
                    saved.text = early.text;
                }
            }
            _ => {
                file.insert(key, early);
            }
        }
    }
}

/// The notes of the file: none when there is no file yet. Any other
/// failure is an error, not an empty file. Bytes that are not UTF-8 are
/// read as far as they go (`parse` skips the lines that do not read).
fn read(path: &Path) -> std::io::Result<BTreeMap<Key, Note>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(parse(&String::from_utf8_lossy(&bytes))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e),
    }
}

/// Seconds since the epoch, now.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// A note as kept: trimmed, at most NOTE_MAX characters.
pub fn clean(text: &str) -> String {
    text.trim().chars().take(NOTE_MAX).collect()
}

/// One entry per line, tab-separated: `i` and an id, or `n` and a name;
/// the date; `b` (blocked) or `s` (first seen); the reason's code (empty:
/// none); the note's text. Tabs, line breaks and backslashes in a name or
/// a note are escaped.
fn to_text(notes: &BTreeMap<Key, Note>) -> String {
    let mut s = String::from(HEADER);
    s.push('\n');
    for (key, note) in notes {
        let (kind, key) = match key {
            Key::Id(id) => ('i', id.to_string()),
            Key::Name(name) => ('n', escape(name)),
        };
        let seen = if note.first_seen { 's' } else { 'b' };
        let reason = note.reason.map_or("", Reason::code);
        s.push_str(&format!("{kind}\t{key}\t{}\t{seen}\t{reason}\t{}\n", note.date, escape(&note.text)));
    }
    s
}

/// The file's lines; a line that does not read is skipped.
fn parse(text: &str) -> BTreeMap<Key, Note> {
    let mut notes = BTreeMap::new();
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let mut f = line.split('\t');
        let (Some(kind), Some(key), Some(date), Some(seen)) = (f.next(), f.next(), f.next(), f.next()) else {
            continue;
        };
        let key = match kind {
            "i" => match Uuid::parse_str(key) {
                Ok(id) if !id.is_nil() => Key::Id(id),
                _ => continue,
            },
            "n" if !key.is_empty() => Key::Name(unescape(key)),
            _ => continue,
        };
        let Ok(date) = date.parse::<i64>() else {
            continue;
        };
        notes.insert(
            key,
            Note {
                date,
                first_seen: seen != "b",
                // a code this version does not know reads as no reason
                reason: f.next().and_then(Reason::from_code),
                text: clean(&unescape(f.next().unwrap_or(""))),
            },
        );
    }
    notes
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: u128, name: &str) -> Mute {
        Mute {
            id: Uuid::from_u128(id),
            name: name.into(),
            kind: MuteType::Agent,
            flags: 0,
        }
    }

    fn by_name(name: &str) -> Mute {
        Mute {
            id: Uuid::nil(),
            name: name.into(),
            kind: MuteType::ByName,
            flags: 0,
        }
    }

    fn on() -> BlockNotes {
        BlockNotes {
            enabled: true,
            ..Default::default()
        }
    }

    fn cache_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-block-notes-{tag}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("test cache dir");
        dir
    }

    /// A list that only a local block made "loaded" (the server's file is
    /// still awaited) holds what was blocked here, not the account's list:
    /// the saved notes of the entries it lacks stay. Only an entry that was
    /// on it and left it loses its note; the server's list is matched in
    /// full.
    #[test]
    fn a_local_list_never_drops_the_notes_of_entries_it_lacks() {
        let (ann, bob, cy) = (
            Key::Id(Uuid::from_u128(1)),
            Key::Id(Uuid::from_u128(2)),
            Key::Id(Uuid::from_u128(3)),
        );
        let mut n = on();
        n.set_note(ann.clone(), Some(Reason::Spam), "saved before", 100);
        n.set_note(bob.clone(), None, "saved too", 100);
        n.blocked(cy.clone(), "Cy", false, 200, false);
        // the local list holds only the block just made
        n.follow(&[agent(3, "Cy")], false, 300);
        assert_eq!(n.get(&ann).map(|x| x.text.as_str()), Some("saved before"));
        assert!(n.get(&bob).is_some() && n.get(&cy).is_some());
        // no first-seen date from a list that is not the server's
        assert_eq!(n.notes.len(), 3);
        // unblocked here: that note goes, the others stay
        n.follow(&[], false, 400);
        assert!(n.get(&cy).is_none());
        assert!(n.get(&ann).is_some() && n.get(&bob).is_some());
        // the server's list: Bob is no longer on it
        n.follow(&[agent(1, "Ann")], true, 500);
        assert!(n.get(&ann).is_some() && n.get(&bob).is_none());
    }

    /// The tick takes the list's source from the block list itself.
    #[test]
    fn the_tick_waits_for_the_servers_list_before_dropping_notes() {
        let me = Uuid::from_u128(99);
        let mut mutes = MuteList::default();
        mutes.reset(me);
        mutes.request(None);
        assert!(mutes.add(agent(3, "Cy"), 0).is_ok());
        assert!(mutes.is_loaded() && !mutes.is_loaded_from_server());
        let mut n = on();
        n.memory_only = true;
        n.tick(&mutes, me, None, 100);
        n.set_note(Key::Id(Uuid::from_u128(1)), None, "from the file", 100);
        mutes.remove(&Uuid::from_u128(3), "Cy", 0).expect("unblocked");
        assert!(mutes.add(agent(4, "Di"), 0).is_ok());
        n.tick(&mutes, me, None, 200);
        assert!(n.get(&Key::Id(Uuid::from_u128(1))).is_some(), "not on the local list, kept");
        mutes.on_server(aurora_net::MuteListSource::ServerEmpty, None);
        assert!(mutes.is_loaded_from_server());
        n.tick(&mutes, me, None, 300);
        assert!(n.get(&Key::Id(Uuid::from_u128(1))).is_none(), "the server's list has no such entry");
    }

    /// A file that is there and does not read is not an empty one: nothing
    /// is loaded, dated or written over it, and it is read again later. No
    /// file at all is an empty set of notes.
    #[test]
    fn a_file_that_does_not_read_is_kept_and_read_again() {
        let dir = cache_dir("unread");
        let me = Uuid::from_u128(99);
        let path = BlockNotes::file(&dir, &me);
        // a folder in the file's place: reading it fails, and not as "not found"
        std::fs::create_dir_all(&path).expect("folder");
        assert!(read(&path).is_err());
        let mut mutes = MuteList::default();
        mutes.reset(me);
        mutes.on_server(aurora_net::MuteListSource::ServerEmpty, Some(&dir));
        assert!(mutes.add(agent(1, "Ann"), 0).is_ok());
        let mut n = on();
        n.tick(&mutes, me, Some(&dir), 100);
        assert!(
            n.agent.is_nil() && n.notes.is_empty() && !n.dirty,
            "nothing loaded, nothing to write"
        );
        assert!(path.is_dir());
        // the file reads again: its notes come back, with their text
        std::fs::remove_dir(&path).expect("folder removed");
        let mut saved = BTreeMap::new();
        saved.insert(
            Key::Id(Uuid::from_u128(1)),
            Note {
                date: 50,
                first_seen: false,
                reason: Some(Reason::Scam),
                text: "kept".into(),
            },
        );
        std::fs::write(&path, to_text(&saved)).expect("file");
        // (not at every tick)
        n.tick(&mutes, me, Some(&dir), 99 + RETRY);
        assert!(n.agent.is_nil(), "not opened again before its time");
        n.tick(&mutes, me, Some(&dir), 100 + RETRY);
        assert_eq!(n.agent, me);
        let ann = n.get(&Key::Id(Uuid::from_u128(1))).expect("read");
        assert_eq!((ann.date, ann.reason, ann.text.as_str()), (50, Some(Reason::Scam), "kept"));
        // no file at all: an empty set, loaded
        let other = Uuid::from_u128(98);
        assert!(read(&BlockNotes::file(&dir, &other)).is_ok_and(|notes| notes.is_empty()));
        let mut fresh = on();
        assert!(fresh.load(Some(&dir), other));
        assert_eq!(fresh.agent, other);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The cached copy used when the server stays silent is followed like
    /// a local list: an unblock made there takes its note, and the notes of
    /// entries the copy lacks stay.
    #[test]
    fn an_unblock_on_the_fallback_list_drops_its_note() {
        let me = Uuid::from_u128(99);
        let mut mutes = MuteList::default();
        mutes.reset(me);
        mutes.request(None);
        assert!(mutes.add(agent(3, "Cy"), 0).is_ok());
        mutes.state = super::super::mutes::LoadState::Degraded;
        assert!(mutes.is_loaded() && !mutes.is_loaded_from_server());
        let mut n = on();
        n.memory_only = true;
        n.set_note(Key::Id(Uuid::from_u128(1)), None, "not on the copy", 100);
        n.set_note(Key::Id(Uuid::from_u128(3)), None, "noisy", 100);
        n.tick(&mutes, me, None, 100);
        assert_eq!(n.notes.len(), 2);
        mutes.remove(&Uuid::from_u128(3), "Cy", 0).expect("unblocked");
        n.tick(&mutes, me, None, 200);
        assert!(n.get(&Key::Id(Uuid::from_u128(3))).is_none(), "unblocked here: the note goes");
        assert!(n.get(&Key::Id(Uuid::from_u128(1))).is_some(), "not on the copy, kept");
    }

    /// A note made before the account's notes were first read is joined to
    /// its file when the session ends, and a file that does not read is
    /// not written over.
    #[test]
    fn finish_reads_the_account_before_writing_an_early_note() {
        let dir = cache_dir("finish");
        let me = Uuid::from_u128(99);
        let path = BlockNotes::file(&dir, &me);
        let (ann, bob) = (Key::Id(Uuid::from_u128(1)), Key::Id(Uuid::from_u128(2)));
        let mut saved = BTreeMap::new();
        saved.insert(ann.clone(), Note::dated(50, false));
        std::fs::create_dir_all(path.parent().expect("account folder")).expect("folder");
        std::fs::write(&path, to_text(&saved)).expect("file");
        let mut n = on();
        n.set_note(bob.clone(), Some(Reason::Spam), "early", 100);
        // (a session that just ended is still writing its own)
        let (go, hold) = std::sync::mpsc::channel::<()>();
        let slow = path.clone();
        crate::saves::replace(path.clone(), move || {
            let _ = hold.recv();
            saved.insert(Key::Id(Uuid::from_u128(3)), Note::dated(60, false));
            std::fs::write(&slow, to_text(&saved)).expect("file");
        });
        assert!(!n.load(Some(&dir), me), "not read before that write");
        n.finish(me, Some(&dir));
        assert!(!n.dirty);
        go.send(()).expect("the save waits");
        assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
        let written = parse(&std::fs::read_to_string(&path).expect("written"));
        assert_eq!(written.get(&bob).map(|x| x.text.as_str()), Some("early"));
        assert!(written.contains_key(&ann), "the saved notes stay");
        assert!(written.contains_key(&Key::Id(Uuid::from_u128(3))), "and those written meanwhile");
        // a file that does not read: nothing is written over it
        let other = Uuid::from_u128(98);
        let unread = BlockNotes::file(&dir, &other);
        std::fs::create_dir_all(&unread).expect("a folder in the file's place");
        let mut early = on();
        early.set_note(bob, None, "early", 100);
        early.finish(other, Some(&dir));
        assert!(crate::saves::wait_for(&unread, std::time::Duration::from_secs(10)));
        assert!(early.owes(other) && unread.is_dir());
        // the viewer's end tries once more
        std::fs::remove_dir(&unread).expect("out of the way");
        early.save_before_exit(Some(&dir));
        assert!(crate::saves::wait_for(&unread, std::time::Duration::from_secs(10)));
        assert!(!early.owes(other));
        assert_eq!(read(&unread).expect("written").len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An entry unblocked before the file was read has no note left there,
    /// blocked again or not.
    #[test]
    fn an_unblock_before_the_file_is_read_takes_its_note() {
        let dir = cache_dir("gone");
        let me = Uuid::from_u128(99);
        let path = BlockNotes::file(&dir, &me);
        let (ann, bob) = (Key::Id(Uuid::from_u128(1)), Key::Id(Uuid::from_u128(2)));
        let mut file = on();
        file.set_note(ann.clone(), Some(Reason::Scam), "saved", 50);
        file.set_note(bob.clone(), None, "saved too", 50);
        std::fs::create_dir_all(path.parent().expect("account folder")).expect("folder");
        std::fs::write(&path, to_text(&file.notes)).expect("file");
        let mut n = BlockNotes::default();
        n.unblocked(ann.clone());
        n.unblocked(bob.clone());
        n.enabled = true;
        n.blocked(ann.clone(), "Ann", false, 200, false);
        assert!(n.load(Some(&dir), me) && n.dirty);
        assert_eq!(n.get(&ann), Some(&Note::dated(200, false)));
        assert!(n.get(&bob).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A note saved since the last tick is written by `flush` (the viewer
    /// ending, the session ending), once.
    #[test]
    fn flush_writes_a_note_not_written_yet() {
        let dir = cache_dir("flush");
        let me = Uuid::from_u128(99);
        let path = BlockNotes::file(&dir, &me);
        let mut n = on();
        assert!(n.load(Some(&dir), me));
        let key = Key::Id(Uuid::from_u128(1));
        n.set_note(key.clone(), Some(Reason::Spam), "just typed", 100);
        assert!(n.dirty);
        n.flush(Some(&dir));
        assert!(!n.dirty);
        assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
        let written = parse(&std::fs::read_to_string(&path).expect("written"));
        assert_eq!(written.get(&key).map(|x| x.text.as_str()), Some("just typed"));
        // a frame that did not ask for the folder leaves the change for the
        // next one, which asks for it
        n.set_note(key.clone(), Some(Reason::Spam), "typed again", 100);
        assert!(n.wants_files(me));
        n.flush(None);
        assert!(n.dirty && n.wants_files(me));
        n.flush(Some(&dir));
        assert!(!n.wants_files(me) && n.wants_files(Uuid::from_u128(98)), "another account is read");
        assert_eq!(path.file_name().and_then(|f| f.to_str()), Some(FILE));
        assert_eq!(path.parent(), Some(dir.join(me.to_string()).as_path()), "in the account's folder");
        // nobody's notes (no account read yet) have no file to go to
        let mut nobody = on();
        nobody.set_note(key, None, "early", 100);
        nobody.flush(Some(&dir));
        assert!(nobody.dirty, "kept for the account's first reading");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Blocking again an entry that was still blocked (the server's list had
    /// not come yet) keeps what was written of it, whether the file was read
    /// before the block or after it.
    #[test]
    fn a_block_made_again_keeps_the_written_note() {
        let dir = cache_dir("again");
        let me = Uuid::from_u128(99);
        let path = BlockNotes::file(&dir, &me);
        let (ann, bob) = (Key::Id(Uuid::from_u128(1)), Key::Id(Uuid::from_u128(2)));
        let mut file = on();
        file.set_note(ann.clone(), Some(Reason::Scam), "saved", 50);
        file.notes.insert(bob.clone(), Note::dated(50, true));
        std::fs::create_dir_all(path.parent().expect("account folder")).expect("folder");
        std::fs::write(&path, to_text(&file.notes)).expect("file");
        for read_first in [true, false] {
            let mut n = on();
            if read_first {
                assert!(n.load(Some(&dir), me));
            }
            n.blocked(ann.clone(), "Ann", false, 200, false);
            n.blocked(bob.clone(), "Bob", false, 200, false);
            if !read_first {
                assert!(n.load(Some(&dir), me));
            }
            let kept = n.get(&ann).expect("kept");
            assert_eq!((kept.date, kept.reason, kept.text.as_str()), (50, Some(Reason::Scam), "saved"));
            // nothing written of Bob: the block's own date
            assert_eq!(n.get(&bob), Some(&Note::dated(200, false)));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A reason alone, or a text alone, changes only that, whether the file
    /// was read before the dialog opened, while it was open or after it.
    #[test]
    fn a_change_of_one_part_keeps_the_other() {
        let dir = cache_dir("part");
        let me = Uuid::from_u128(99);
        let path = BlockNotes::file(&dir, &me);
        let (ann, bob) = (Key::Id(Uuid::from_u128(1)), Key::Id(Uuid::from_u128(2)));
        let mut file = on();
        file.set_note(ann.clone(), Some(Reason::Scam), "saved", 50);
        file.set_note(bob.clone(), Some(Reason::Scam), "saved", 50);
        std::fs::create_dir_all(path.parent().expect("account folder")).expect("folder");
        std::fs::write(&path, to_text(&file.notes)).expect("file");
        for read_first in [true, false] {
            let mut n = on();
            if read_first {
                assert!(n.load(Some(&dir), me));
            }
            n.change_note(ann.clone(), Some(Reason::Spam), None, &MuteList::default(), 200);
            n.change_note(bob.clone(), None, Some("newer"), &MuteList::default(), 200);
            if !read_first {
                assert!(n.load(Some(&dir), me));
            }
            let said = |key| n.get(key).map(|x| (x.date, x.reason, x.text.as_str()));
            assert_eq!(said(&ann), Some((50, Some(Reason::Spam), "saved")), "read first: {read_first}");
            assert_eq!(said(&bob), Some((50, Some(Reason::Scam), "newer")), "read first: {read_first}");
        }
        // a text taken out by hand goes
        let mut n = on();
        assert!(n.load(Some(&dir), me));
        n.change_note(ann.clone(), None, Some(""), &MuteList::default(), 200);
        assert_eq!(n.get(&ann).map(|x| (x.reason, x.text.as_str())), Some((Some(Reason::Scam), "")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The write of a logout still under way as the viewer ends, which fails
    /// only then, is tried again after it.
    #[test]
    fn a_write_that_fails_as_the_viewer_ends_is_tried_again() {
        let dir = cache_dir("late");
        let me = Uuid::from_u128(99);
        let path = BlockNotes::file(&dir, &me);
        let ann = Key::Id(Uuid::from_u128(1));
        let mut n = on();
        assert!(n.load(Some(&dir), me));
        n.set_note(ann.clone(), None, "last words", 100);
        std::fs::create_dir_all(path.join("in the way")).expect("folder");
        let (go, hold) = std::sync::mpsc::channel::<()>();
        crate::saves::in_turn(path.clone(), move || {
            let _ = hold.recv();
        });
        n.finish(me, Some(&dir));
        let freed = path.clone();
        crate::saves::in_turn(path.clone(), move || {
            std::fs::remove_dir_all(&freed).expect("out of the way");
        });
        let mut n = n.next_session();
        assert!(!n.owes(me), "not failed yet");
        n.save_before_exit(Some(&dir));
        go.send(()).expect("the save waits");
        assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
        assert_eq!(read(&path).expect("written").get(&ann).map(|x| x.text.as_str()), Some("last words"));
        assert!(!n.owes(me));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A login while a settings backup is still being restored reads the
    /// restored file, not the one before it.
    #[test]
    fn the_file_is_read_after_a_restore_under_way() {
        let config = cache_dir("restore");
        let dir = config.join("accounts");
        let me = Uuid::from_u128(99);
        let path = BlockNotes::file(&dir, &me);
        let ann = Key::Id(Uuid::from_u128(1));
        let restored = to_text(&BTreeMap::from([(ann.clone(), Note::dated(50, false))]));
        std::fs::create_dir_all(path.parent().expect("account folder")).expect("folder");
        let (go, hold) = std::sync::mpsc::channel::<()>();
        let job = config.join(crate::settings::backup::RESTORE);
        let file = path.clone();
        crate::saves::change(job.clone(), move || {
            let _ = hold.recv();
            std::fs::write(&file, restored).expect("file");
        });
        let mut n = on();
        assert!(!n.load(Some(&dir), me), "not read before the restore");
        go.send(()).expect("the restore waits");
        assert!(crate::saves::wait_for(&job, std::time::Duration::from_secs(10)));
        assert!(n.load(Some(&dir), me) && n.get(&ann).is_some());
        let _ = std::fs::remove_dir_all(&config);
    }

    /// A write that failed is tried again later, and once more as the
    /// session ends: the notes are nowhere else.
    #[test]
    fn a_failed_write_is_tried_again() {
        let dir = cache_dir("retry");
        let me = Uuid::from_u128(99);
        let path = BlockNotes::file(&dir, &me);
        let wait = || assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
        let mut mutes = MuteList::default();
        mutes.reset(me);
        let mut n = on();
        n.tick(&mutes, me, Some(&dir), 100);
        let key = Key::Id(Uuid::from_u128(1));
        n.set_note(key.clone(), None, "typed", 100);
        // a folder in the file's place: the write fails
        std::fs::create_dir_all(path.join("in the way")).expect("folder");
        n.tick(&mutes, me, Some(&dir), 100);
        wait();
        assert!(n.owes(me) && !n.dirty);
        n.tick(&mutes, me, Some(&dir), 100 + RETRY);
        wait();
        assert!(n.owes(me), "tried, and failed again");
        std::fs::remove_dir_all(&path).expect("out of the way");
        // not before its time; then written, and not again after that
        n.tick(&mutes, me, Some(&dir), 101 + RETRY);
        wait();
        assert!(!path.exists());
        n.tick(&mutes, me, Some(&dir), 100 + 2 * RETRY);
        wait();
        let written = parse(&std::fs::read_to_string(&path).expect("written"));
        assert_eq!(written.get(&key).map(|x| x.text.as_str()), Some("typed"));
        assert!(!n.owes(me));
        // the session's end does not wait for the next try
        std::fs::remove_file(&path).expect("removed");
        std::fs::create_dir_all(path.join("in the way")).expect("folder");
        n.set_note(key.clone(), None, "typed again", 100);
        n.tick(&mutes, me, Some(&dir), 100 + 2 * RETRY);
        wait();
        assert!(n.owes(me) && !n.dirty);
        std::fs::remove_dir_all(&path).expect("out of the way");
        n.finish(me, Some(&dir));
        wait();
        assert!(path.is_file() && !n.owes(me));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The write a logout asks for can fail after its session is gone: the
    /// account's next session writes it, one that ends before its file was
    /// read too, and so does the viewer's end.
    #[test]
    fn a_write_failed_at_logout_outlives_its_session() {
        let me = Uuid::from_u128(99);
        let (ann, bob) = (Key::Id(Uuid::from_u128(1)), Key::Id(Uuid::from_u128(2)));
        for end in ["next login", "short session", "exit"] {
            let dir = cache_dir("logout");
            let path = BlockNotes::file(&dir, &me);
            let wait = || assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
            let mut n = on();
            assert!(n.load(Some(&dir), me));
            n.set_note(ann.clone(), None, "last words", 100);
            std::fs::create_dir_all(path.join("in the way")).expect("folder");
            n.finish(me, Some(&dir));
            let mut n = n.next_session();
            wait();
            assert!(n.enabled && n.owes(me) && n.notes.is_empty(), "{end}");
            // another account neither reads nor takes them
            let other = Uuid::from_u128(98);
            assert!(n.load(Some(&dir), other) && n.notes.is_empty() && !n.dirty);
            let mut n = n.next_session();
            std::fs::remove_dir_all(&path).expect("out of the way");
            match end {
                "next login" => {
                    assert!(n.load(Some(&dir), me) && n.get(&ann).is_some() && n.dirty);
                    n.flush(Some(&dir));
                }
                "short session" => {
                    n.set_note(bob.clone(), None, "early", 200);
                    n.finish(me, Some(&dir));
                }
                _ => n.save_before_exit(Some(&dir)),
            }
            wait();
            let written = read(&path).expect("written");
            assert_eq!(written.get(&ann).map(|x| x.text.as_str()), Some("last words"), "{end}");
            assert_eq!(written.contains_key(&bob), end == "short session");
            assert!(!n.owes(me), "{end}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A session shorter than a restore: its early note is written after the
    /// backup's file, joined to it, and what the restore replaced stays
    /// replaced.
    #[test]
    fn an_early_note_is_written_after_a_restore_under_way() {
        let me = Uuid::from_u128(99);
        let key = |n| Key::Id(Uuid::from_u128(n));
        let config = cache_dir("early-restore");
        let dir = config.join("accounts");
        let path = BlockNotes::file(&dir, &me);
        std::fs::create_dir_all(path.parent().expect("account folder")).expect("folder");
        let noted = |text: &str| Note {
            text: text.into(),
            ..Note::dated(50, false)
        };
        std::fs::write(&path, to_text(&BTreeMap::from([(key(3), noted("replaced"))]))).expect("saved");
        let job = config.join(crate::settings::backup::RESTORE);
        let (go, held) = std::sync::mpsc::channel::<()>();
        let restored = path.clone();
        crate::saves::change(job.clone(), move || {
            let _ = held.recv();
            std::fs::write(&restored, to_text(&BTreeMap::from([(key(1), noted("from the backup"))]))).expect("restored");
        });
        let mut n = on();
        assert!(!n.load(Some(&dir), me));
        n.set_note(key(2), None, "early", 100);
        n.finish(me, Some(&dir));
        // as if the restore were slow: the file's own queue has the time to run
        assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
        assert!(!n.next_session().load(Some(&dir), me), "read before the write");
        go.send(()).expect("restore runs");
        assert!(crate::saves::wait_for(&job, std::time::Duration::from_secs(10)));
        assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
        let written = read(&path).expect("written");
        assert_eq!(
            written,
            BTreeMap::from([
                (key(1), noted("from the backup")),
                (
                    key(2),
                    Note {
                        first_seen: true,
                        date: 100,
                        ..noted("early")
                    }
                )
            ])
        );
        let _ = std::fs::remove_dir_all(&config);
    }

    /// A restore from the login screen has the last word on the session that
    /// just ended: its write still under way comes before the backup's notes.
    #[test]
    fn a_restore_comes_after_the_write_under_way() {
        restore_over(&["under way"]);
    }

    /// A write that failed before the restore is not tried again over the
    /// backup's notes. A restore that could not write leaves what is owed.
    #[test]
    fn a_restore_takes_the_place_of_the_notes_owed() {
        restore_over(&["failed", "not restored"]);
    }

    fn restore_over(cases: &[&str]) {
        let me = Uuid::from_u128(99);
        let (old, new) = (Key::Id(Uuid::from_u128(1)), Key::Id(Uuid::from_u128(2)));
        let restored = to_text(&BTreeMap::from([(new.clone(), Note::dated(50, false))]));
        for &case in cases {
            let dir = cache_dir("restore-owed").join("accounts");
            let path = BlockNotes::file(&dir, &me);
            let wait = || assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
            let mut n = on();
            assert!(n.load(Some(&dir), me));
            n.set_note(old.clone(), None, "before the restore", 100);
            let (go, hold) = std::sync::mpsc::channel::<()>();
            if case == "under way" {
                std::fs::create_dir_all(path.parent().expect("account folder")).expect("folder");
                crate::saves::in_turn(path.clone(), move || {
                    let _ = hold.recv();
                });
            } else {
                std::fs::create_dir_all(path.join("in the way")).expect("folder");
            }
            n.finish(me, Some(&dir));
            let mut n = n.next_session();
            let notes = n.for_restore();
            if case == "under way" {
                let (file, text) = (path.clone(), restored.clone());
                let restore = std::thread::spawn(move || notes.write(file, me, &text));
                // (the logout's write would land after a restore that did not wait)
                std::thread::sleep(std::time::Duration::from_millis(50));
                assert!(!path.exists(), "after the logout's write");
                go.send(()).expect("the save waits");
                restore.join().expect("restore").expect("restored");
            } else {
                wait();
                assert!(n.owes(me));
                if case == "failed" {
                    std::fs::remove_dir_all(&path).expect("out of the way");
                }
                assert_eq!(notes.write(path.clone(), me, &restored).is_ok(), case == "failed");
                assert_eq!(n.owes(me), case == "not restored");
                let _ = std::fs::remove_dir_all(&path);
            }
            n.save_before_exit(Some(&dir));
            wait();
            let kept = read(&path).expect("written");
            let expected = if case == "not restored" { &old } else { &new };
            assert_eq!(kept.keys().collect::<Vec<_>>(), [expected], "{case}");
            let _ = std::fs::remove_dir_all(dir.parent().expect("the test's folder"));
        }
    }

    /// A notes' file that is there and does not read is missing from a
    /// settings backup, which says so; one that is not there is not.
    #[test]
    fn a_settings_backup_says_which_notes_did_not_read() {
        let config = cache_dir("backup-unread");
        let dir = config.join("accounts");
        let (me, other) = (Uuid::from_u128(99), Uuid::from_u128(98));
        std::fs::create_dir_all(dir.join(other.to_string())).expect("an account without notes");
        let read_files = || crate::settings::backup::Backup::new(&crate::settings::Settings::default(), None).read_files(&config);
        let settled = Settled::default();
        assert!(read_files().is_empty() && !settled.lacks(&dir, &[]));
        let path = BlockNotes::file(&dir, &me);
        std::fs::create_dir_all(path.join("in the way")).expect("folder");
        let unread = read_files();
        assert_eq!(unread, std::slice::from_ref(&path));
        assert!(settled.lacks(&dir, &unread), "said, not hidden");
        // (the memory has them)
        let held = Settled {
            texts: BTreeMap::from([(me, String::new())]),
            missing: false,
        };
        assert!(!held.lacks(&dir, &unread));
        // the account's folder, not listed
        let folder = dir.join(me.to_string());
        assert!(settled.lacks(&dir, std::slice::from_ref(&folder)) && !held.lacks(&dir, &[folder]));
        // another file, and the whole folder
        assert!(!settled.lacks(&dir, &[dir.join(me.to_string()).join("hud_scales.json")]));
        assert!(settled.lacks(&dir, std::slice::from_ref(&dir)));
        let _ = std::fs::remove_dir_all(&config);
    }

    /// A text typed then taken out before the file is read stays out, the
    /// file read in the session or joined by its last write; an entry blocked
    /// again without a word keeps the file's.
    #[test]
    fn a_text_taken_out_before_the_file_is_read_stays_out() {
        let me = Uuid::from_u128(99);
        let key = |n| Key::Id(Uuid::from_u128(n));
        for read_in_session in [true, false] {
            let dir = cache_dir("cleared");
            let path = BlockNotes::file(&dir, &me);
            std::fs::create_dir_all(path.parent().expect("account folder")).expect("folder");
            let old = Note {
                reason: Some(Reason::Spam),
                text: "old words".into(),
                ..Note::dated(50, false)
            };
            std::fs::write(&path, to_text(&BTreeMap::from([(key(1), old.clone()), (key(2), old.clone())]))).expect("saved");
            let mut n = on();
            n.blocked(key(1), "Ann", false, 100, false);
            n.blocked(key(2), "Bob", false, 100, false);
            n.change_note(key(1), None, Some("typed"), &MuteList::default(), 100);
            n.change_note(key(1), None, Some(""), &MuteList::default(), 100);
            if read_in_session {
                assert!(n.load(Some(&dir), me));
                n.flush(Some(&dir));
            } else {
                n.finish(me, Some(&dir));
            }
            assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
            let written = read(&path).expect("written");
            let bare = Note {
                text: String::new(),
                ..old.clone()
            };
            assert_eq!(written, BTreeMap::from([(key(1), bare), (key(2), old)]), "read: {read_in_session}");
            let _ = std::fs::remove_dir_all(&dir);
        }
        // through writes owed one after the other
        let one = |text: &str, cleared: &[u128]| Unwritten {
            notes: BTreeMap::from([(
                key(1),
                Note {
                    text: text.into(),
                    ..Note::dated(100, true)
                },
            )]),
            gone: Some(BTreeSet::new()),
            cleared: cleared.iter().map(|n| key(*n)).collect(),
        };
        let file = || one("old words", &[]).notes;
        let text = |notes: BTreeMap<Key, Note>| notes[&key(1)].text.clone();
        assert_eq!(text(one("typed", &[]).then(one("", &[1])).over(file())), "");
        assert_eq!(text(one("", &[1]).then(one("", &[])).over(file())), "");
        assert_eq!(text(one("", &[1]).then(one("again", &[])).over(file())), "again");
    }

    /// The dialog saved after its entry was unblocked, here or in another
    /// viewer, or after the notes were turned off: no note is made. An entry
    /// still blocked that has none yet gets one.
    #[test]
    fn a_dialog_saved_too_late_makes_no_note() {
        let me = Uuid::from_u128(99);
        let key = |n| Key::Id(Uuid::from_u128(n));
        let dir = cache_dir("late");
        let save = |n: &mut BlockNotes, id, mutes: &MuteList| {
            n.change_note(key(id), Some(Reason::Spam), Some("late"), mutes, 300);
            n.get(&key(id)).is_some_and(Note::written)
        };
        // the file not read, no list yet: only an unblock is known
        let none = MuteList::default();
        let mut n = on();
        assert!(save(&mut n, 1, &none));
        n.unblocked(key(1));
        assert!(!save(&mut n, 1, &none));
        n.blocked(key(1), "Ann", false, 100, false);
        assert!(save(&mut n, 1, &none));
        // the server's list, then one without Bob
        let mut mutes = MuteList::default();
        mutes.reset(me);
        mutes.on_server(aurora_net::MuteListSource::ServerEmpty, Some(&dir));
        assert!(mutes.add(agent(1, "Ann"), 0).is_ok() && mutes.add(agent(2, "Bob"), 0).is_ok());
        let mut n = on();
        n.tick(&mutes, me, Some(&dir), 100);
        assert!(mutes.remove(&Uuid::from_u128(2), "Bob", 0).is_some());
        n.tick(&mutes, me, Some(&dir), 200);
        assert!(!save(&mut n, 2, &mutes));
        assert!(save(&mut n, 1, &mutes));
        // the list just changed, not followed yet: Ed came to it, Ann left it
        assert!(mutes.add(agent(5, "Ed"), 0).is_ok());
        assert!(n.get(&key(5)).is_none() && !n.listed.contains(&key(5)));
        assert!(save(&mut n, 5, &mutes));
        assert!(mutes.remove(&Uuid::from_u128(1), "Ann", 0).is_some());
        n.unblocked(key(1));
        assert!(!save(&mut n, 1, &mutes));
        // the list the viewer falls back on dates no entry
        assert!(mutes.add(agent(3, "Cy"), 0).is_ok());
        mutes.state = super::super::mutes::LoadState::Degraded;
        n.synced = Some((mutes.version, false));
        n.follow(&mutes.entries(), false, 200);
        assert!(n.get(&key(3)).is_none());
        assert!(save(&mut n, 3, &mutes));
        // off: neither saved nor asked
        n.blocked(key(4), "Di", false, 300, true);
        assert!(n.prompt.is_some());
        n.set_enabled(false, me, || None);
        assert!(n.prompt.is_none());
        assert!(!save(&mut n, 4, &mutes));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A write that waited for a restore goes from its queue to the file's
    /// between the two looks: it is still seen.
    #[test]
    fn a_write_handed_from_the_restore_to_the_file_is_seen() {
        let (restore, file) = (Path::new("restore"), Path::new("file"));
        let mut at = restore;
        assert!(under_way(Some(restore), Some(file), |path| {
            let seen = path == at;
            at = file;
            seen
        }));
        assert!(under_way(Some(restore), Some(file), |path| path == file));
        assert!(!under_way(Some(restore), Some(file), |_| false));
    }

    /// A settings backup holds the notes just saved: the write under way is
    /// waited for, and a write that failed is given from the memory.
    #[test]
    fn a_settings_backup_holds_the_notes_not_written_yet() {
        let dir = cache_dir("backup").join("accounts");
        let me = Uuid::from_u128(99);
        let path = BlockNotes::file(&dir, &me);
        let key = |n| Key::Id(Uuid::from_u128(n));
        let long = std::time::Duration::from_secs(10);
        let mut n = on();
        assert!(n.load(Some(&dir), me));
        // on its way to the disk when the backup is asked
        n.set_note(key(1), None, "just typed", 100);
        let (go, hold) = std::sync::mpsc::channel::<()>();
        crate::saves::in_turn(path.clone(), move || {
            let _ = hold.recv();
        });
        let backup = n.for_backup(me, Some(&dir));
        assert!(!n.dirty && !path.exists());
        assert!(
            backup.settle(&dir, std::time::Duration::from_millis(20)).missing,
            "said, not hidden"
        );
        go.send(()).expect("the save waits");
        assert_eq!(backup.settle(&dir, long), Settled::default(), "the file has it all");
        assert!(read(&path).expect("written").contains_key(&key(1)));
        // refused by the disk: only the memory has it
        std::fs::remove_file(&path).expect("removed");
        std::fs::create_dir_all(path.join("in the way")).expect("folder");
        n.set_note(key(1), None, "typed again", 100);
        let settled = n.for_backup(me, Some(&dir)).settle(&dir, long);
        assert!(!settled.missing);
        assert_eq!(parse(&settled.texts[&me])[&key(1)].text, "typed again");
        // early notes owed to a file that does not read: neither has them all
        let mut early = on();
        early.set_note(key(2), None, "early", 100);
        let settled = early.for_backup(me, Some(&dir)).settle(&dir, long);
        assert!(settled.missing && settled.texts.is_empty());
        // joined to the file once it does
        std::fs::remove_dir_all(&path).expect("out of the way");
        std::fs::write(&path, to_text(&BTreeMap::from([(key(3), Note::dated(50, false))]))).expect("saved");
        let backup = ForBackup {
            owed: early.owed.clone(),
            wrote: early.wrote.clone(),
        };
        let settled = backup.settle(&dir, long);
        let text = parse(&settled.texts[&me]);
        assert!(!settled.missing && text.contains_key(&key(2)) && text.contains_key(&key(3)));
        let _ = std::fs::remove_dir_all(dir.parent().expect("the test's folder"));
    }

    /// Early notes whose write failed, then others: one write of both, the
    /// later word standing.
    #[test]
    fn writes_owed_one_after_the_other_join_in_order() {
        let key = |n| Key::Id(Uuid::from_u128(n));
        let note = |date| Note::dated(date, false);
        let early = |notes: &[(u128, i64)], gone: &[u128]| Unwritten {
            notes: notes.iter().map(|(n, date)| (key(*n), note(*date))).collect(),
            gone: Some(gone.iter().map(|n| key(*n)).collect()),
            ..Default::default()
        };
        let file = || BTreeMap::from([(key(1), note(10)), (key(2), note(10)), (key(3), note(10))]);
        // 1 unblocked then blocked again; 4 blocked then unblocked
        let both = early(&[(4, 20)], &[1]).then(early(&[(1, 30)], &[4, 2]));
        assert_eq!(both.over(file()), BTreeMap::from([(key(1), note(30)), (key(3), note(10))]));
        // over a whole file: still one; a whole file takes it all
        let whole = Unwritten {
            notes: BTreeMap::from([(key(5), note(40))]),
            ..Default::default()
        };
        let joined = whole.clone().then(early(&[(6, 50)], &[]));
        assert_eq!(joined.over(file()), BTreeMap::from([(key(5), note(40)), (key(6), note(50))]));
        assert_eq!(early(&[(6, 50)], &[]).then(whole.clone()).over(file()), whole.notes);
        assert!(early(&[], &[]).is_empty() && !early(&[], &[1]).is_empty());
    }

    /// Turned off, the notes made until then are written, their account's
    /// file read or not; from then on nothing new is, the ends of the
    /// session and of the viewer included, until it is on again. A write
    /// that failed as it turned off is tried again as the viewer ends.
    #[test]
    fn turned_off_writes_what_was_noted_then_nothing() {
        let me = Uuid::from_u128(99);
        let (ann, bob) = (Key::Id(Uuid::from_u128(1)), Key::Id(Uuid::from_u128(2)));
        for read_first in [true, false] {
            let dir = cache_dir("off");
            let path = BlockNotes::file(&dir, &me);
            let wait = || assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(10)));
            let mut n = on();
            if read_first {
                assert!(n.load(Some(&dir), me));
            }
            n.set_note(ann.clone(), None, "kept", 100);
            n.set_note(bob.clone(), None, "kept too", 100);
            n.set_enabled(false, me, || Some(dir.clone()));
            wait();
            assert_eq!(read(&path).expect("written").len(), 2, "read first: {read_first}");
            // unblocked while off: remembered, not written
            n.unblocked(ann.clone());
            n.set_enabled(false, me, || unreachable!("no change"));
            n.finish(me, Some(&dir));
            n.save_before_exit(Some(&dir));
            wait();
            assert_eq!(read(&path).expect("as it was").len(), 2);
            // on again: it reaches the file
            n.set_enabled(true, me, || unreachable!("turned on"));
            if !read_first {
                assert!(n.load(Some(&dir), me));
            }
            n.flush(Some(&dir));
            wait();
            let written = read(&path).expect("written");
            assert!(written.contains_key(&bob) && !written.contains_key(&ann));
            // a write that failed waits for the viewer's end
            std::fs::remove_file(&path).expect("removed");
            std::fs::create_dir_all(path.join("in the way")).expect("folder");
            n.set_note(bob.clone(), None, "changed", 200);
            n.set_enabled(false, me, || Some(dir.clone()));
            wait();
            std::fs::remove_dir_all(&path).expect("out of the way");
            n.finish(me, Some(&dir));
            wait();
            assert!(n.owes(me) && !path.exists(), "off: not at the session's end");
            n.save_before_exit(Some(&dir));
            wait();
            let written = read(&path).expect("written");
            assert_eq!(written.get(&bob).map(|x| x.text.as_str()), Some("changed"));
            assert!(!n.owes(me));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn the_file_keeps_notes_dates_and_awkward_text() {
        let mut notes = BTreeMap::new();
        notes.insert(
            Key::Id(Uuid::from_u128(7)),
            Note {
                date: 1_765_000_000,
                first_seen: false,
                reason: Some(Reason::Spam),
                text: "Spammed\tlinks\nin group chat \\o/".into(),
            },
        );
        notes.insert(Key::Name("Tip\\jar\tbox".into()), Note::dated(1_700_000_000, true));
        let text = to_text(&notes);
        assert!(text.starts_with(HEADER));
        // one line per entry, whatever the note holds
        assert_eq!(text.lines().count(), 3);
        assert_eq!(parse(&text), notes);
    }

    #[test]
    fn unreadable_lines_are_skipped() {
        let text = format!(
            "{HEADER}\ni\tnot-an-id\t1\tb\t\tx\ni\t{}\t2\tb\t\tnil\nn\t\t3\tb\t\tempty\ni\t{}\tsoon\tb\t\tdate\nn\tBox\t4\tb\tlater-code\tok\n",
            Uuid::nil(),
            Uuid::from_u128(1)
        );
        let notes = parse(&text);
        assert_eq!(notes.len(), 1);
        // a reason code from a later version reads as none, the text stays
        let b = &notes[&Key::Name("Box".into())];
        assert_eq!((b.reason, b.text.as_str()), (None, "ok"));
    }

    #[test]
    fn sync_dates_new_entries_as_first_seen_and_drops_the_unblocked() {
        let mut n = on();
        n.blocked(Key::Id(Uuid::from_u128(1)), "Ann", false, 100, false);
        n.set_note(Key::Id(Uuid::from_u128(1)), Some(Reason::Harassment), "rude", 100);
        n.set_note(Key::Id(Uuid::from_u128(9)), None, "gone", 100);
        n.sync(&[agent(1, "Ann"), agent(2, "Bob"), by_name("Spam box")], 500);
        let ann = n.get(&Key::Id(Uuid::from_u128(1))).expect("kept");
        assert_eq!(
            (ann.date, ann.first_seen, ann.reason, ann.text.as_str()),
            (100, false, Some(Reason::Harassment), "rude")
        );
        let bob = n.get(&Key::Id(Uuid::from_u128(2))).expect("dated");
        assert_eq!((bob.date, bob.first_seen), (500, true));
        assert!(n.get(&Key::Name("Spam box".into())).is_some_and(|x| x.first_seen));
        // unblocked elsewhere: its note goes
        assert!(n.get(&Key::Id(Uuid::from_u128(9))).is_none());
        // a later sync keeps the first-seen date
        n.sync(&[agent(2, "Bob")], 900);
        assert_eq!(n.get(&Key::Id(Uuid::from_u128(2))).map(|x| x.date), Some(500));
        assert!(n.get(&Key::Id(Uuid::from_u128(1))).is_none());
    }

    #[test]
    fn a_block_from_aurora_has_its_date_and_asks_why_only_when_on() {
        let mut off = BlockNotes::default();
        off.blocked(Key::Id(Uuid::from_u128(1)), "Ann", false, 100, true);
        assert!(off.get(&Key::Id(Uuid::from_u128(1))).is_none());
        assert!(off.prompt.is_none());
        let mut n = on();
        n.blocked(Key::Id(Uuid::from_u128(1)), "Ann", false, 100, true);
        assert_eq!(
            n.prompt,
            Some(Prompt {
                key: Key::Id(Uuid::from_u128(1)),
                name: "Ann".into(),
                object: false,
            })
        );
        assert_eq!(n.get(&Key::Id(Uuid::from_u128(1))).map(|x| x.first_seen), Some(false));
        // an automatic block (the omnifilter) is dated without a question
        let mut n = on();
        n.blocked(Key::Id(Uuid::from_u128(2)), "Box", true, 100, false);
        assert!(n.prompt.is_none());
        assert!(n.get(&Key::Id(Uuid::from_u128(2))).is_some());
    }

    #[test]
    fn notes_are_trimmed_and_capped() {
        let mut n = on();
        let key = Key::Id(Uuid::from_u128(1));
        n.set_note(key.clone(), Some(Reason::Other), &format!("  {}  ", "é".repeat(NOTE_MAX + 20)), 1);
        assert_eq!(n.get(&key).map(|x| x.text.chars().count()), Some(NOTE_MAX));
    }

    #[test]
    fn objects_get_their_own_list_of_reasons() {
        let person = Reason::choices(false);
        assert_eq!(person, Reason::ALL.to_vec());
        let object = Reason::choices(true);
        assert_eq!(object.first(), Some(&Reason::Noisy));
        assert!(!object.contains(&Reason::Harassment));
        assert_eq!(object.len(), Reason::ALL.len() - 1);
        assert_eq!(object.last(), Some(&Reason::Other));
        for r in Reason::ALL {
            assert_eq!(Reason::from_code(r.code()), Some(r));
        }
    }

    #[test]
    fn changing_only_the_reason_is_saved() {
        let mut n = on();
        let key = Key::Id(Uuid::from_u128(1));
        n.set_note(key.clone(), None, "x", 1);
        let v = n.version;
        n.set_note(key.clone(), Some(Reason::Scam), "x", 1);
        assert!(n.version > v);
        assert_eq!(n.get(&key).and_then(|x| x.reason), Some(Reason::Scam));
    }

    #[test]
    fn by_name_entries_are_keyed_by_name() {
        assert_eq!(Key::of_mute(&by_name("Spam box")), Key::Name("Spam box".into()));
        assert_eq!(Key::of_mute(&agent(3, "Cy")), Key::Id(Uuid::from_u128(3)));
        assert_eq!(Key::of(&Uuid::nil(), "Spam box"), Key::Name("Spam box".into()));
    }
}
