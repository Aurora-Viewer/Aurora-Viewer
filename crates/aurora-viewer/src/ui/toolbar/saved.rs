//! The saved interfaces of this PC: one list for all its accounts, in
//! `interfaces.json` beside settings.json (human request, 2026-12-03). The
//! list no longer comes from the notecards of `#Aurora/Aurora Interfaces`:
//! a notecard is only read by "Import from notecard" and by the one-time
//! reading of an account's folder (`notecards::migration`), and written by
//! "Export to notecard".
//!
//! An entry holds the interface as a notecard does (`profile::write`), so an
//! export then an import gives the same interface back. Several viewers may
//! be open on several accounts: a change is applied to the file as it is on
//! the disk at that time, never written from this viewer's copy of the list,
//! and the list is read again once the file changed.
use super::profile;
use crate::file_watch::FileWatch;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use uuid::Uuid;

/// The file of the saved interfaces, in the settings folder.
pub(crate) const FILE: &str = "interfaces.json";
const VERSION: u8 = 1;
/// The longest name, an inventory item's: an interface exports under its own.
pub(crate) const NAME_CHARS: usize = 63;
/// How often the file is looked at for another viewer's change.
const REFRESH: Duration = Duration::from_secs(2);
/// How long until changes the disk refused are tried again.
const RETRY: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub id: Uuid,
    pub name: String,
    /// One more at each save over this interface: an account that selected
    /// it sees at its next login that another one changed it
    /// (`Selection::revision`).
    #[serde(default)]
    pub revision: u32,
    /// The interface, as a notecard holds it (`profile::write`).
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Document {
    version: u8,
    interfaces: Vec<Entry>,
    /// The accounts whose `#Aurora/Aurora Interfaces` notecards were read
    /// into the list (`notecards::migration`).
    migrated: BTreeSet<Uuid>,
}

impl Document {
    fn sort(&mut self) {
        self.interfaces.sort_by_cached_key(|entry| (entry.name.to_lowercase(), entry.id));
    }
}

/// A change of the list, applied to this viewer's copy then to the file.
#[derive(Clone)]
enum Change {
    Put(Entry),
    Remove(Uuid),
    Migrated(Uuid),
}

fn apply(document: &mut Document, change: &Change) {
    match change {
        Change::Put(entry) => {
            if let Some(existing) = document.interfaces.iter_mut().find(|existing| existing.id == entry.id) {
                // two viewers saving over the same interface both count
                let revision = existing.revision.max(entry.revision.saturating_sub(1)).saturating_add(1);
                *existing = Entry { revision, ..entry.clone() };
            } else {
                document.interfaces.push(entry.clone());
            }
            document.sort();
        }
        Change::Remove(id) => document.interfaces.retain(|entry| entry.id != *id),
        Change::Migrated(account) => {
            document.migrated.insert(*account);
        }
    }
    document.version = VERSION;
}

/// The list in the file; `Ok(None)` when there is none yet.
fn read(path: &Path) -> Result<Option<Document>, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Document>(&bytes)
            .map(|mut document| {
                document.interfaces.retain(|entry| valid_name(&entry.name));
                document.sort();
                Some(document)
            })
            .map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn write(path: &Path, document: &Document) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(document).map_err(|e| format!("cannot encode the interfaces: {e}"))?;
    crate::atomic_file::write(path, &bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// The file's date and size, None without a file: what tells that another
/// viewer wrote it.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= NAME_CHARS && !name.chars().any(char::is_control)
}

/// `name` as an interface may be called: no control character, trimmed, an
/// inventory name's length; `None` when nothing is left.
pub(crate) fn clean_name(name: &str) -> Option<String> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name: String = name.trim().chars().take(NAME_CHARS).collect();
    let name = name.trim_end().to_owned();
    (!name.is_empty()).then_some(name)
}

fn unavailable() -> String {
    aurora_i18n::tr!("toolbar-preset-save-unavailable").into()
}

/// What `Library::add` did with an interface read from a notecard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Added {
    /// Added to the list, under this id and this name.
    New(Uuid, String),
    /// The list already holds this interface under this name.
    Existing(Uuid),
}

/// The changes the file does not hold yet, in their order. One the disk
/// refused stays, and is written with the ones after it: the mark that an
/// account's notecards were read never reaches the file without them.
#[derive(Default)]
struct Unsaved {
    changes: Vec<Change>,
    /// The last write was refused: when it is tried again.
    retry_at: Option<Instant>,
    /// The user knows of the refusal; a change made since is told again.
    told: bool,
    /// A refusal to tell the user (`Library::take_refused`).
    tell: bool,
}

/// Writes every change waiting, on the file's save thread.
fn save_unsaved(path: &Path, unsaved: &Mutex<Unsaved>) {
    // (the lock is never held over the disk: the frame takes it)
    let changes = unsaved.lock().changes.clone();
    if changes.is_empty() {
        return;
    }
    let saved = write_changes(path, &changes);
    let mut unsaved = unsaved.lock();
    match saved {
        Ok(()) => {
            unsaved.changes.drain(..changes.len());
            unsaved.retry_at = None;
            unsaved.told = false;
            // (a refusal not told yet is over)
            unsaved.tell = false;
        }
        Err(e) => {
            log::warn!("saved interfaces: not saved, tried again: {e}");
            unsaved.retry_at = Some(Instant::now() + RETRY);
            unsaved.tell |= !std::mem::replace(&mut unsaved.told, true);
        }
    }
}

/// Applies `changes` to the file as it is now.
fn write_changes(path: &Path, changes: &[Change]) -> Result<(), String> {
    let mut document = match read(path) {
        Ok(document) => document.unwrap_or_default(),
        Err(e) => {
            // a file this build cannot read is the user's: set aside, never
            // written over; still in its place, the changes wait rather than
            // every interface of the file lost
            let aside = path.with_extension("unreadable.json");
            std::fs::rename(path, &aside)
                .map_err(|refused| format!("{} cannot be read ({e}) nor set aside ({refused})", path.display()))?;
            log::warn!(
                "saved interfaces: {} cannot be read ({e}), kept as {}",
                path.display(),
                aside.display()
            );
            Document::default()
        }
    };
    for change in changes {
        apply(&mut document, change);
    }
    write(path, &document)
}

pub(crate) struct Library {
    /// None keeps the list in memory only (tests, demo scenarios).
    path: Option<PathBuf>,
    document: Document,
    /// The file as it was last read; None since a change of ours.
    stamp: Stamp,
    /// Looks at the file for another viewer's change. None in memory, or
    /// when the system refused its thread.
    watch: Option<FileWatch<Stamp>>,
    /// Shared with the save thread. The file is not read back before these
    /// changes are in it, which would take them out of the list.
    unsaved: Arc<Mutex<Unsaved>>,
}

impl Default for Library {
    fn default() -> Self {
        Self::memory()
    }
}

impl Library {
    pub(crate) fn memory() -> Self {
        Self {
            path: None,
            document: Document::default(),
            stamp: None,
            watch: None,
            unsaved: Default::default(),
        }
    }

    /// The list kept in the file at `path`.
    pub(crate) fn open(path: PathBuf) -> Self {
        let mut library = Self {
            path: Some(path),
            watch: FileWatch::start("aurora-toolbars", REFRESH, stamp),
            ..Self::memory()
        };
        library.reload();
        library
    }

    fn reload(&mut self) -> bool {
        let Some(path) = &self.path else { return false };
        crate::saves::wait_for(path, crate::saves::BEFORE_READ);
        self.stamp = stamp(path);
        let document = match read(path) {
            Ok(document) => document.unwrap_or_default(),
            Err(e) => {
                // kept as it is on the disk until a change is saved
                // (`commit` sets it aside first)
                log::warn!("saved interfaces: {} cannot be read ({e})", path.display());
                return false;
            }
        };
        let changed = document != self.document;
        self.document = document;
        changed
    }

    /// Reads the list as it is on the disk now: at a login, before the
    /// account's selected interface is compared with it. True when the list
    /// changed.
    pub(crate) fn reread(&mut self) -> bool {
        self.path.is_some() && self.unsaved.lock().changes.is_empty() && self.reload()
    }

    /// Reads the list again when another viewer changed the file. True when
    /// the list changed. Called every frame: only a changed file is read
    /// here, the watch looks at it on its own thread.
    pub(crate) fn refresh(&mut self) -> bool {
        if !self.unsaved.lock().changes.is_empty() {
            return false;
        }
        let (Some(path), Some(watch)) = (&self.path, &mut self.watch) else {
            return false;
        };
        // (a look from before a save or a reading of ours is never taken for
        // the file as it is: at most, the file is read once more)
        let changed = watch.poll(path, Instant::now()).is_some_and(|seen| seen != self.stamp);
        changed && self.reload()
    }

    fn commit(&mut self, change: Change) {
        apply(&mut self.document, &change);
        if self.path.is_none() {
            return;
        }
        // the stamp is no longer the file's: the list is read back once the
        // change is written, with whatever another viewer added meanwhile
        self.stamp = None;
        {
            let mut unsaved = self.unsaved.lock();
            unsaved.changes.push(change);
            unsaved.told = false;
        }
        self.save();
    }

    /// Hands the changes waiting to the file's save thread.
    fn save(&self) {
        let Some(path) = self.path.clone() else { return };
        let unsaved = Arc::clone(&self.unsaved);
        crate::saves::change(path.clone(), move || save_unsaved(&path, &unsaved));
    }

    /// Tries again the changes the disk refused, once their wait is over.
    /// Called every frame, on every screen and with the interface off too.
    pub(crate) fn retry(&self) {
        {
            let mut unsaved = self.unsaved.lock();
            if unsaved.retry_at.is_none_or(|at| at > Instant::now()) {
                return;
            }
            unsaved.retry_at = None;
        }
        self.save();
    }

    /// The viewer closing: changes not in the file yet are tried once more,
    /// by the save threads it then waits for. After a write under way, which
    /// may be refused; one that is not leaves nothing to do.
    pub(crate) fn save_before_exit(&self) {
        if !self.unsaved.lock().changes.is_empty() {
            self.save();
        }
    }

    #[cfg(test)]
    pub(super) fn refuse_for_test(&self) {
        self.unsaved.lock().tell = true;
    }

    /// True once when the last changes could not be saved: they stay in the
    /// list and are tried again, but the user has to know.
    pub(crate) fn take_refused(&self) -> bool {
        std::mem::take(&mut self.unsaved.lock().tell)
    }

    /// The saved interfaces, by name.
    pub(crate) fn entries(&self) -> &[Entry] {
        &self.document.interfaces
    }

    pub(crate) fn get(&self, id: Uuid) -> Option<&Entry> {
        self.document.interfaces.iter().find(|entry| entry.id == id)
    }

    /// The interface `id`, read and checked as a notecard's is.
    pub(crate) fn profile(&self, id: Uuid) -> Result<(profile::Profile, &Entry), String> {
        let entry = self.get(id).ok_or_else(|| aurora_i18n::tr!("toolbar-saved-missing").to_owned())?;
        Ok((profile::read(&entry.text)?, entry))
    }

    /// The interface a save under `name` replaces: the one chosen in the
    /// Save dialog while it keeps its name, or the only one of that name.
    /// `Ok(None)` saves a new one.
    pub(crate) fn target(&self, name: &str, selected: Option<Uuid>) -> Result<Option<&Entry>, String> {
        let name = name.trim();
        if !valid_name(name) {
            return Err(unavailable());
        }
        let entries = &self.document.interfaces;
        if let Some(entry) = selected.and_then(|id| entries.iter().find(|entry| entry.id == id && entry.name == name)) {
            return Ok(Some(entry));
        }
        let mut matches = entries.iter().filter(|entry| entry.name == name);
        let first = matches.next();
        if matches.next().is_some() {
            return Err(unavailable());
        }
        Ok(first)
    }

    /// Saves `text` under `name`, over the interface `target` or as a new
    /// one: its id and its revision.
    pub(crate) fn put(&mut self, target: Option<Uuid>, name: &str, text: String) -> (Uuid, u32) {
        let id = target.unwrap_or_else(Uuid::new_v4);
        let revision = self.get(id).map_or(0, |entry| entry.revision.saturating_add(1));
        self.commit(Change::Put(Entry {
            id,
            name: name.into(),
            revision,
            text,
        }));
        (id, self.get(id).map_or(revision, |entry| entry.revision))
    }

    /// Adds the interface of a notecard named `name`, under `id` when that
    /// id is free. The same interface under the same name is not added
    /// twice; a name taken by another interface gets a number, "Name (2)".
    pub(crate) fn add(&mut self, id: Uuid, name: &str, text: &str) -> Result<Added, String> {
        let added = profile::read(text)?;
        let name = clean_name(name).unwrap_or_else(|| aurora_i18n::tr!("toolbar-notecard-name").to_owned());
        let same = |entry: &Entry| entry.text == text || profile::read(&entry.text).is_ok_and(|held| held == added);
        // its own notecard read a second time, or the same one in another
        // account's folder
        if let Some(entry) = self.get(id).filter(|entry| same(entry)) {
            return Ok(Added::Existing(entry.id));
        }
        let base = numbered(&name).map_or(name.as_str(), |(base, _)| base).to_owned();
        if let Some(entry) = self
            .document
            .interfaces
            .iter()
            .find(|entry| (entry.name == name || numbered(&entry.name).is_some_and(|(held, _)| held == base)) && same(entry))
        {
            return Ok(Added::Existing(entry.id));
        }
        let taken = |name: &str| self.document.interfaces.iter().any(|entry| entry.name == name);
        let mut free = name.clone();
        let mut number = 2;
        while taken(&free) {
            let suffix = format!(" ({number})");
            let room = NAME_CHARS.saturating_sub(suffix.chars().count());
            free = format!("{}{suffix}", name.chars().take(room).collect::<String>().trim_end());
            number += 1;
        }
        let id = if self.get(id).is_some() { Uuid::new_v4() } else { id };
        self.commit(Change::Put(Entry {
            id,
            name: free.clone(),
            revision: 0,
            text: text.into(),
        }));
        Ok(Added::New(id, free))
    }

    /// Takes the interface `id` out of the list. No inventory notecard is
    /// touched.
    pub(crate) fn remove(&mut self, id: Uuid) -> bool {
        let held = self.get(id).is_some();
        if held {
            self.commit(Change::Remove(id));
        }
        held
    }

    /// The notecards of `account` were read into the list.
    pub(crate) fn migrated(&self, account: Uuid) -> bool {
        self.document.migrated.contains(&account)
    }

    pub(crate) fn set_migrated(&mut self, account: Uuid) {
        if !self.migrated(account) {
            self.commit(Change::Migrated(account));
        }
    }
}

/// "Name (2)": the name and the number `Library::add` gave it.
fn numbered(name: &str) -> Option<(&str, u32)> {
    let (base, number) = name.strip_suffix(')')?.rsplit_once(" (")?;
    let number = number.parse().ok().filter(|number| *number >= 2)?;
    Some((base, number))
}

/// What the list changed for the account's selected interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reconciled {
    Unchanged,
    /// The interface left the list: the bars stay, as a custom interface.
    Detached,
    /// Another account saved over it: its new version is in place.
    Updated,
}

/// Brings the selected interface of `settings` in step with the list.
///
/// - Its saved interface left the list (another account deleted it): the
///   bars stay as they are and become a custom interface. Not while the
///   notecards of the account that held it are still to be read
///   (`notecards::migration`): it is only not in the list yet.
/// - With `update`, at a login: another account saved over it since this
///   one last used it. The new version replaces the bars, unless this
///   account has changes of its own that it never saved, which it keeps
///   (human's decision, 2026-12-03).
pub(crate) fn reconcile(
    settings: &mut crate::settings::Settings,
    library: &Library,
    layout: &crate::ui::skin::Layout,
    update: bool,
) -> Reconciled {
    let Some(selection) = settings.toolbar_selection.as_mut() else {
        return Reconciled::Unchanged;
    };
    let super::selection::Source::Personal { item, name, owner } = &mut selection.source else {
        return Reconciled::Unchanged;
    };
    let Some(entry) = library.get(*item) else {
        if owner.is_nil() || library.migrated(*owner) {
            selection.source = super::selection::Source::Custom;
            return Reconciled::Detached;
        }
        return Reconciled::Unchanged;
    };
    name.clone_from(&entry.name);
    // in the list: it no longer waits for an account's notecards
    *owner = Uuid::nil();
    if !update || entry.revision == selection.revision {
        return Reconciled::Unchanged;
    }
    let Some(toolbar) = settings.toolbar.as_ref() else {
        return Reconciled::Unchanged;
    };
    // (the login comes before the frame that adds the Command Search button)
    selection.migrate_command_search_button(toolbar);
    if !selection.untouched(&profile::snapshot(toolbar, layout, !settings.classic_bars)) {
        return Reconciled::Unchanged;
    }
    let Ok(profile) = profile::read(&entry.text) else {
        return Reconciled::Unchanged;
    };
    let revision = entry.revision;
    profile::apply(profile, settings);
    let baseline = settings
        .toolbar
        .as_ref()
        .map(|toolbar| profile::snapshot(toolbar, layout, !settings.classic_bars));
    if let (Some(selection), Some(baseline)) = (settings.toolbar_selection.as_mut(), baseline) {
        selection.baseline = baseline;
        selection.revision = revision;
    }
    Reconciled::Updated
}

/// The notecards whose interface the list holds under another id
/// (`notecards::migration`: the same interface in two accounts' folders):
/// what named the notecard names that interface, in the selected interface,
/// the eyes, the shortcuts and the buttons' looks. True when something did.
pub(crate) fn follow(settings: &mut crate::settings::Settings, renamed: &std::collections::HashMap<Uuid, Uuid>) -> bool {
    let mut changed = false;
    if let Some(selection) = settings.toolbar_selection.as_mut()
        && let super::selection::Source::Personal { item, owner, .. } = &mut selection.source
        && let Some(id) = renamed.get(item)
    {
        *item = *id;
        *owner = Uuid::nil();
        changed = true;
    }
    let Some(toolbar) = settings.toolbar.as_mut() else {
        return changed;
    };
    for (from, to) in renamed {
        let (from, to) = (from.to_string(), to.to_string());
        if toolbar.hidden_interfaces.remove(&from) {
            toolbar.hidden_interfaces.insert(to.clone());
            changed = true;
        }
        let prefix = super::drawers::INTERFACE_PREFIX;
        let (from, to) = (format!("{prefix}{from}"), format!("{prefix}{to}"));
        // what the interface kept already has stays
        if let Some(binding) = toolbar.shortcuts.remove(&from) {
            toolbar.shortcuts.entry(to.clone()).or_insert(binding);
            changed = true;
        }
        if let Some(look) = toolbar.appearance.remove(&from) {
            toolbar.appearance.entry(to).or_insert(look);
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        file_watch::testing::{PATIENCE, frames, held},
        ui::{
            skin::Layout,
            toolbar::{presets::Preset, selection},
        },
    };

    fn text(preset: Preset) -> String {
        let layout = Layout::default();
        profile::write(&preset.layout(&layout), &layout, true).expect("interface")
    }

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-interfaces-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("scratch folder");
        dir.join(FILE)
    }

    fn flush() {
        assert!(crate::saves::wait(Duration::from_secs(10)));
    }

    /// A viewer that looks at the file now, whatever it read before.
    fn look(library: &mut Library) -> bool {
        library.watch.as_mut().expect("a watched file").due_now();
        frames(|| {
            let changed = library.refresh();
            (changed || !looking(library)).then_some(changed)
        })
    }

    fn looking(library: &Library) -> bool {
        library.watch.as_ref().is_some_and(FileWatch::under_way)
    }

    fn names(library: &Library) -> Vec<&str> {
        library.entries().iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn saved_interfaces_survive_a_restart_and_are_one_list_for_two_viewers() {
        let path = scratch();
        let mut first = Library::open(path.clone());
        let mut second = Library::open(path.clone());
        assert!(first.entries().is_empty() && second.entries().is_empty());
        let (studio, _) = first.put(None, "Studio", text(Preset::Photographer));
        flush();
        // the other viewer, open on another account, sees it without a restart
        assert!(look(&mut second));
        assert_eq!(second.get(studio).expect("shared").name, "Studio");
        // and its own save keeps the first one's: the file is changed, never
        // replaced by a viewer's copy of the list
        let mut stale = Library::open(path.clone());
        let (portrait, _) = second.put(None, "Portrait", text(Preset::OldSchool));
        let (other, _) = stale.put(None, "Other", text(Preset::Light));
        flush();
        let restarted = Library::open(path.clone());
        assert_eq!(names(&restarted), ["Other", "Portrait", "Studio"]);
        assert!(look(&mut first));
        assert!(first.get(portrait).is_some() && first.get(other).is_some());
        // each one may change or delete what another saved
        let (same, revision) = second.put(Some(studio), "Studio", text(Preset::Legacy));
        assert_eq!((same, revision), (studio, 1));
        assert!(first.remove(portrait));
        flush();
        let restarted = Library::open(path.clone());
        assert!(restarted.get(portrait).is_none());
        let (profile, entry) = restarted.profile(studio).expect("the saved interface reads");
        assert_eq!((entry.revision, profile.base), (1, profile::Base::Aurora));
        assert_eq!(entry.text, text(Preset::Legacy));
        let _ = std::fs::remove_dir_all(path.parent().expect("scratch"));
    }

    #[test]
    fn a_look_from_before_a_save_never_brings_the_old_list_back() {
        let path = scratch();
        let mut library = Library::open(path.clone());
        library.put(None, "Studio", text(Preset::Photographer));
        flush();
        library.reread();
        let before = library.stamp;
        assert!(before.is_some());
        // the disk is slow: a look is under way when the user saves another
        // interface, and its write waits
        let (watch, started, end) = held(REFRESH);
        library.watch.insert(watch).due_now();
        assert!(!library.refresh());
        assert_eq!(started.recv_timeout(PATIENCE).expect("a look"), path);
        let (write, held_write) = std::sync::mpsc::channel::<()>();
        crate::saves::change(path.clone(), move || {
            let _ = held_write.recv();
        });
        library.put(None, "Portrait", text(Preset::OldSchool));
        end.send(before).expect("the look ends");
        for _ in 0..20 {
            assert!(!library.refresh());
            assert_eq!(names(&library), ["Portrait", "Studio"]);
            std::thread::sleep(Duration::from_millis(1));
        }
        // once written, that look only makes the file be read as it is now
        drop(write);
        flush();
        frames(|| {
            library.refresh();
            (!looking(&library)).then_some(())
        });
        assert_eq!(library.stamp, stamp(&path));
        assert_eq!(names(&library), ["Portrait", "Studio"]);
        let _ = std::fs::remove_dir_all(path.parent().expect("scratch"));
    }

    #[test]
    fn a_look_from_before_a_login_does_not_undo_its_reading() {
        let path = scratch();
        let mut library = Library::open(path.clone());
        let (watch, started, end) = held(REFRESH);
        library.watch.insert(watch).due_now();
        assert!(!library.refresh());
        assert_eq!(started.recv_timeout(PATIENCE).expect("a look"), path);
        // another viewer saves its first interface, then an account logs in
        Library::open(path.clone()).put(None, "Studio", text(Preset::Photographer));
        flush();
        assert!(library.reread());
        // that look saw no file yet
        end.send(None).expect("the look ends");
        frames(|| {
            assert!(!library.refresh());
            (!looking(&library)).then_some(())
        });
        assert_eq!(library.stamp, stamp(&path));
        assert_eq!(names(&library), ["Studio"]);
        let _ = std::fs::remove_dir_all(path.parent().expect("scratch"));
    }

    #[test]
    fn an_unreadable_file_is_set_aside_not_written_over() {
        let path = scratch();
        std::fs::write(&path, b"{ not json").expect("damaged file");
        let mut library = Library::open(path.clone());
        assert!(library.entries().is_empty());
        library.put(None, "Studio", text(Preset::Photographer));
        flush();
        assert_eq!(std::fs::read(path.with_extension("unreadable.json")).expect("kept"), b"{ not json");
        assert_eq!(Library::open(path.clone()).entries().len(), 1);
        let _ = std::fs::remove_dir_all(path.parent().expect("scratch"));
    }

    /// A file that can be neither read nor set aside: the user is told, the
    /// changes stay in the list and reach the file together once it lets
    /// them, the mark of the notecards read never before what they gave.
    #[test]
    fn changes_the_disk_refuses_are_told_and_written_later_together() {
        let path = scratch();
        let aside = path.with_extension("unreadable.json");
        std::fs::write(&path, b"{ not json").expect("damaged file");
        // (a folder in the place it would be set aside to)
        std::fs::create_dir(&aside).expect("folder");
        let account = Uuid::from_u128(7);
        let mut library = Library::open(path.clone());
        library.put(None, "Studio", text(Preset::Photographer));
        flush();
        assert!(library.take_refused() && !library.take_refused(), "told once");
        library.set_migrated(account);
        flush();
        assert!(library.take_refused(), "another change, told again");
        assert_eq!(std::fs::read(&path).expect("in place"), b"{ not json");
        assert!(!library.refresh() && !library.reread(), "the list keeps them");
        assert_eq!(names(&library), ["Studio"]);
        library.save_before_exit();
        flush();
        assert!(!library.take_refused(), "a retry says nothing more");
        // the file can be read again, before the mark's own turn
        std::fs::remove_file(&path).expect("free");
        library.unsaved.lock().retry_at = Some(Instant::now());
        library.refuse_for_test();
        library.retry();
        flush();
        assert!(!library.take_refused(), "saved since: nothing to tell");
        let saved = Library::open(path.clone());
        assert_eq!(names(&saved), ["Studio"]);
        assert!(saved.migrated(account));
        assert!(library.unsaved.lock().changes.is_empty());
        let _ = std::fs::remove_dir_all(path.parent().expect("scratch"));
    }

    #[test]
    fn a_notecard_adds_its_interface_once_and_a_taken_name_gets_a_number() {
        let mut library = Library::memory();
        let (card, studio) = (Uuid::from_u128(7), text(Preset::Photographer));
        assert_eq!(library.add(card, "Studio", &studio), Ok(Added::New(card, "Studio".into())));
        // its notecard read again, the same one from another account's
        // folder, or with another indentation: no duplicate
        assert_eq!(library.add(card, "Studio", &studio), Ok(Added::Existing(card)));
        assert_eq!(library.add(Uuid::from_u128(8), "Studio", &studio), Ok(Added::Existing(card)));
        let compact = serde_json::from_str::<serde_json::Value>(&studio).expect("json").to_string();
        assert_eq!(library.add(Uuid::from_u128(9), " Studio ", &compact), Ok(Added::Existing(card)));
        assert_eq!(library.entries().len(), 1);
        // another interface under the same name: both are kept
        let other = text(Preset::OldSchool);
        let Ok(Added::New(second, name)) = library.add(Uuid::from_u128(10), "Studio", &other) else {
            panic!("a different interface is added")
        };
        assert_eq!((second, name.as_str()), (Uuid::from_u128(10), "Studio (2)"));
        assert_eq!(library.add(Uuid::from_u128(11), "Studio", &other), Ok(Added::Existing(second)));
        let Ok(Added::New(_, name)) = library.add(Uuid::from_u128(12), "Studio", &text(Preset::Legacy)) else {
            panic!("a third one")
        };
        assert_eq!(name, "Studio (3)");
        // an id already taken by another interface is not reused
        let Ok(Added::New(id, _)) = library.add(card, "Light", &text(Preset::Light)) else {
            panic!("another interface")
        };
        assert_ne!(id, card);
        // what is not an interface is refused, and nothing is added
        let count = library.entries().len();
        assert!(library.add(Uuid::new_v4(), "Notes", "Shopping list").is_err());
        assert!(
            library
                .add(Uuid::new_v4(), "Old", &studio.replace("\"version\": 2", "\"version\": 1"))
                .is_err()
        );
        assert_eq!(library.entries().len(), count);
        // a long name keeps room for its number, and a name of control
        // characters takes the default one
        let long = "x".repeat(80);
        let Ok(Added::New(_, first)) = library.add(Uuid::new_v4(), &long, &studio) else {
            panic!("long name")
        };
        let Ok(Added::New(_, second)) = library.add(Uuid::new_v4(), &long, &other) else {
            panic!("long name twice")
        };
        assert_eq!(first.chars().count(), NAME_CHARS);
        assert!(second.chars().count() <= NAME_CHARS && second.ends_with(" (2)"));
        let Ok(Added::New(_, unnamed)) = library.add(Uuid::new_v4(), "\u{7}\n", &text(Preset::Legacy)) else {
            panic!("unnamed")
        };
        assert!(unnamed.starts_with(aurora_i18n::tr!("toolbar-notecard-name")));
    }

    #[test]
    fn a_save_replaces_the_chosen_interface_or_the_only_one_of_its_name() {
        let mut library = Library::memory();
        let (studio, _) = library.put(None, "Studio", text(Preset::Photographer));
        assert!(library.target("Portrait", None).expect("a new name").is_none());
        assert_eq!(library.target(" Studio ", None).expect("its name").expect("target").id, studio);
        // a name changed in the dialog after a row was chosen saves a new one
        assert!(library.target("Studio 2", Some(studio)).expect("renamed").is_none());
        for name in ["", "   ", &"x".repeat(64), "a\nb"] {
            assert!(library.target(name, None).is_err(), "{name:?}");
        }
        let (again, revision) = library.put(Some(studio), "Studio", text(Preset::Legacy));
        assert_eq!((again, revision, library.entries().len()), (studio, 1, 1));
    }

    fn selected(settings: &mut crate::settings::Settings, library: &Library, id: Uuid, owner: Uuid) {
        let layout = Layout::default();
        let (profile, entry) = library.profile(id).expect("saved interface");
        let (name, revision) = (entry.name.clone(), entry.revision);
        profile::apply(profile, settings);
        settings.toolbar_selection = Some(selection::Selection {
            source: selection::Source::Personal { item: id, name, owner },
            baseline: profile::snapshot(settings.toolbar.as_ref().expect("bars"), &layout, !settings.classic_bars),
            revision,
        });
    }

    #[test]
    fn an_interface_another_account_changed_comes_at_the_next_login_unless_this_one_has_edits() {
        let layout = Layout::default();
        let mut library = Library::memory();
        let (studio, _) = library.put(None, "Studio", text(Preset::Photographer));
        let mut settings = crate::settings::Settings::default();
        selected(&mut settings, &library, studio, Uuid::nil());
        let before = settings.toolbar.clone();
        assert_eq!(reconcile(&mut settings, &library, &layout, true), Reconciled::Unchanged);
        // another account saves over it
        library.put(Some(studio), "Studio", text(Preset::OldSchool));
        // not while this one is in the world: at its next login
        assert_eq!(reconcile(&mut settings, &library, &layout, false), Reconciled::Unchanged);
        assert_eq!(settings.toolbar, before);
        let mut edited = settings.clone();
        assert_eq!(reconcile(&mut settings, &library, &layout, true), Reconciled::Updated);
        assert_ne!(settings.toolbar, before);
        let selection = settings.toolbar_selection.clone().expect("still selected");
        assert_eq!(selection.source.personal(), Some(studio));
        assert_eq!(selection.revision, 1);
        let mut view = selection::View::default();
        view.refresh(settings.toolbar.as_ref().expect("bars"), &layout, true);
        assert!(!view.dirty(Some(&selection)), "the new version is its clean state");
        assert_eq!(reconcile(&mut settings, &library, &layout, true), Reconciled::Unchanged);
        // unsaved changes of its own are kept, and still shown as unsaved
        let toolbar = edited.toolbar.as_mut().expect("bars");
        toolbar.address_visible = Some(!toolbar.address_visible.unwrap_or(true));
        let kept = edited.toolbar.clone();
        assert_eq!(reconcile(&mut edited, &library, &layout, true), Reconciled::Unchanged);
        assert_eq!(edited.toolbar, kept);
        assert_eq!(edited.toolbar_selection.as_ref().map(|selection| selection.revision), Some(0));
    }

    /// Locking the interface, hiding one with its eye or giving it a
    /// shortcut is no edit of this one: the version another account saved
    /// still comes in, and these choices stay (#7487).
    #[test]
    fn the_users_own_choices_do_not_hold_back_another_accounts_version() {
        let layout = Layout::default();
        // bars of this version, then those saved before the Command Search
        // button, without it and once the update gave it
        for (locked, earlier, migrated) in [(false, false, false), (true, false, false), (true, true, false), (true, true, true)] {
            let mut library = Library::memory();
            let (studio, _) = library.put(None, "Studio", text(Preset::Photographer));
            let mut settings = crate::settings::Settings::default();
            settings.toolbar.get_or_insert_default().locked = !locked;
            selected(&mut settings, &library, studio, Uuid::nil());
            if earlier {
                let selection = settings.toolbar_selection.as_mut().expect("selected");
                for bars in [settings.toolbar.as_mut().expect("bars"), &mut selection.baseline.toolbar] {
                    let bottom = bars.buttons.as_mut().expect("bottom bar");
                    bottom.retain(|button| button.command != "command_search");
                    bars.command_search_button_migrated = false;
                }
            }
            if migrated {
                assert!(settings.migrate_toolbar(Uuid::from_u128(1)));
            }
            // chosen since: the lock, an interface's eye and its shortcut
            let bars = settings.toolbar.as_mut().expect("bars");
            bars.locked = locked;
            bars.hidden_interfaces.insert("legacy".into());
            bars.shortcuts.insert(
                "interface:legacy".into(),
                crate::keybinds::Binding {
                    input: crate::keybinds::Input::Key("F9".into()),
                    ctrl: true,
                    shift: true,
                    alt: false,
                },
            );
            library.put(Some(studio), "Studio", text(Preset::OldSchool));
            assert_eq!(
                reconcile(&mut settings, &library, &layout, true),
                Reconciled::Updated,
                "locked={locked} earlier={earlier} migrated={migrated}"
            );
            let bars = settings.toolbar.as_ref().expect("bars");
            assert_eq!(bars.locked, locked, "the user's lock stays");
            assert!(bars.hidden_interfaces.contains("legacy"), "so does the eye");
            assert!(bars.shortcuts.contains_key("interface:legacy"), "and the shortcut");
        }
    }

    /// The Command Search button the update gives an account's bars is no
    /// change of its own: another account's version still comes in, at the
    /// first login after the update as at the next ones.
    #[test]
    fn the_command_search_button_does_not_keep_another_accounts_version_out() {
        let layout = Layout::default();
        for migrated in [false, true] {
            let mut library = Library::memory();
            let (studio, _) = library.put(None, "Studio", text(Preset::Photographer));
            let mut settings = crate::settings::Settings::default();
            selected(&mut settings, &library, studio, Uuid::nil());
            // as an earlier version saved them
            let selection = settings.toolbar_selection.as_mut().expect("selected");
            for bars in [settings.toolbar.as_mut().expect("bars"), &mut selection.baseline.toolbar] {
                let bottom = bars.buttons.as_mut().expect("bottom bar");
                bottom.retain(|button| button.command != "command_search");
                bars.command_search_button_migrated = false;
            }
            if migrated {
                assert!(settings.migrate_toolbar(Uuid::from_u128(1)));
                assert!(settings.toolbar.as_ref().expect("bars").placed("command_search", &layout));
            }
            library.put(Some(studio), "Studio", text(Preset::OldSchool));
            assert_eq!(
                reconcile(&mut settings, &library, &layout, true),
                Reconciled::Updated,
                "after the button came: {migrated}"
            );
        }
    }

    /// The keyboard of a Quick Find button saved before it had its bolt is no
    /// change of the user's: another account's version comes in at the first
    /// login, whether the update added the button or the interface had it.
    #[test]
    fn the_quick_find_buttons_former_icon_does_not_keep_another_accounts_version_out() {
        let layout = Layout::default();
        for added in [false, true] {
            let mut library = Library::memory();
            let before = if added {
                text_without_command_search(Preset::Photographer)
            } else {
                text(Preset::Photographer)
            };
            let (studio, _) = library.put(None, "Studio", before);
            let mut settings = crate::settings::Settings::default();
            selected(&mut settings, &library, studio, Uuid::nil());
            if added {
                settings = from_an_earlier_version(&settings);
                assert!(settings.migrate_toolbar(Uuid::from_u128(1)));
            }
            // as the version with the keyboard saved them
            let selection = settings.toolbar_selection.as_mut().expect("selected");
            let mut keyboards = 0;
            for bars in [settings.toolbar.as_mut().expect("bars"), &mut selection.baseline.toolbar] {
                let bottom = bars.buttons.as_mut().expect("bottom bar");
                for button in bottom.iter_mut().filter(|button| button.command == "command_search") {
                    button.icon = "keyboard-filled".into();
                    keyboards += 1;
                }
            }
            assert_eq!(keyboards, if added { 1 } else { 2 }, "added by the update: {added}");
            library.put(Some(studio), "Studio", text(Preset::OldSchool));
            assert_eq!(
                reconcile(&mut settings, &library, &layout, true),
                Reconciled::Updated,
                "added by the update: {added}"
            );
        }
    }

    /// `preset` as an interface saved without the Command Search button.
    fn text_without_command_search(preset: Preset) -> String {
        let layout = Layout::default();
        let mut bars = preset.layout(&layout);
        let bottom = bars.buttons.as_mut().expect("bottom bar");
        bottom.retain(|button| button.command != "command_search");
        profile::write(&bars, &layout, true).expect("interface")
    }

    /// The user puts Command Search right after Search, where the update
    /// would have put it.
    fn add_command_search(settings: &mut crate::settings::Settings) {
        let bars = settings.toolbar.as_mut().expect("bars");
        assert!(!bars.placed("command_search", &Layout::default()));
        let bottom = bars.buttons.as_mut().expect("bottom bar");
        let search = bottom.iter().position(|button| button.command == "search").expect("Search");
        bottom.insert(search + 1, crate::ui::bars::top::button("command_search", "keyboard-filled"));
    }

    /// The bars and the interface they came from as a version from before
    /// the Command Search button saved them, read at the next start.
    fn from_an_earlier_version(settings: &crate::settings::Settings) -> crate::settings::Settings {
        let mut saved = serde_json::to_value(settings).expect("settings");
        for bars in ["/toolbar_common", "/toolbar_selection/baseline/toolbar"] {
            let fields = saved.pointer_mut(bars).and_then(|bars| bars.as_object_mut()).expect("bars");
            assert!(fields.remove("command_search_button_migrated").is_some(), "{bars}");
        }
        let read: crate::settings::Settings = serde_json::from_value(saved).expect("restart");
        assert!(read.toolbar_selection.is_some(), "the selected interface still reads");
        read
    }

    /// A Command Search button the user added, not the update, is a change
    /// of their own like any other: another account's version does not
    /// replace it, whenever it was added.
    #[test]
    fn a_command_search_button_added_by_hand_keeps_another_accounts_version_out() {
        let layout = Layout::default();
        for case in [
            "this version",
            "earlier version, at its login",
            "earlier version, later",
            "after an update",
        ] {
            let mut library = Library::memory();
            let (studio, _) = library.put(None, "Studio", text_without_command_search(Preset::Photographer));
            let mut settings = crate::settings::Settings::default();
            selected(&mut settings, &library, studio, Uuid::nil());
            if case == "after an update" {
                // the update gave its button, then another account's version
                // without one came in
                settings = from_an_earlier_version(&settings);
                assert!(settings.migrate_toolbar(Uuid::from_u128(1)));
                library.put(Some(studio), "Studio", text_without_command_search(Preset::Light));
                assert_eq!(reconcile(&mut settings, &library, &layout, true), Reconciled::Updated);
            }
            add_command_search(&mut settings);
            if case.starts_with("earlier version") {
                settings = from_an_earlier_version(&settings);
            }
            if case == "earlier version, later" {
                assert!(settings.migrate_toolbar(Uuid::from_u128(1)));
            }
            library.put(Some(studio), "Studio", text_without_command_search(Preset::OldSchool));
            let (bars, revision) = (settings.toolbar.clone(), settings.toolbar_selection.as_ref().map(|s| s.revision));
            assert_eq!(reconcile(&mut settings, &library, &layout, true), Reconciled::Unchanged, "{case}");
            assert_eq!(settings.toolbar, bars, "{case}");
            assert_eq!(settings.toolbar_selection.as_ref().map(|s| s.revision), revision, "{case}");
            // shown as unsaved until saved
            let mut view = selection::View::default();
            view.refresh(settings.toolbar.as_ref().expect("bars"), &layout, true);
            assert!(view.dirty(settings.toolbar_selection.as_ref()), "{case}");
        }
    }

    /// The button the update gave is still no change of the user's after a
    /// restart, and the interface shows it as unsaved until it is saved or
    /// removed.
    #[test]
    fn the_command_search_button_of_the_update_is_remembered_through_a_restart() {
        let layout = Layout::default();
        let mut library = Library::memory();
        let (studio, _) = library.put(None, "Studio", text_without_command_search(Preset::Photographer));
        let mut settings = crate::settings::Settings::default();
        selected(&mut settings, &library, studio, Uuid::nil());
        settings = from_an_earlier_version(&settings);
        assert!(settings.migrate_toolbar(Uuid::from_u128(1)));
        let saved = serde_json::to_string(&settings).expect("settings");
        settings = serde_json::from_str(&saved).expect("restart");
        assert!(!settings.migrate_toolbar(Uuid::from_u128(1)), "once");
        let bars = settings.toolbar.as_ref().expect("bars");
        assert!(bars.placed("command_search", &layout));
        let mut view = selection::View::default();
        view.refresh(bars, &layout, true);
        assert!(view.dirty(settings.toolbar_selection.as_ref()));
        let mut removed = bars.clone();
        let bottom = removed.buttons.as_mut().expect("bottom bar");
        bottom.retain(|button| button.command != "command_search");
        view.refresh(&removed, &layout, true);
        assert!(!view.dirty(settings.toolbar_selection.as_ref()));
        library.put(Some(studio), "Studio", text(Preset::OldSchool));
        assert_eq!(reconcile(&mut settings, &library, &layout, true), Reconciled::Updated);
    }

    #[test]
    fn an_interface_another_account_deleted_leaves_the_bars_as_a_custom_interface() {
        let layout = Layout::default();
        let mut library = Library::memory();
        let (studio, _) = library.put(None, "Studio", text(Preset::Photographer));
        let mut settings = crate::settings::Settings::default();
        selected(&mut settings, &library, studio, Uuid::nil());
        let bars = settings.toolbar.clone();
        library.remove(studio);
        assert_eq!(reconcile(&mut settings, &library, &layout, false), Reconciled::Detached);
        assert_eq!(settings.toolbar, bars);
        assert_eq!(
            settings.toolbar_selection.as_ref().map(|selection| &selection.source),
            Some(&selection::Source::Custom)
        );
        // an interface selected before the update, whose notecard is in the
        // folder of an account that has not logged in since: not in the
        // list yet, and still selected
        let owner = Uuid::from_u128(42);
        let mut library = Library::memory();
        let (studio, _) = library.put(None, "Studio", text(Preset::Photographer));
        let mut settings = crate::settings::Settings::default();
        selected(&mut settings, &library, studio, owner);
        library.remove(studio);
        assert_eq!(reconcile(&mut settings, &library, &layout, true), Reconciled::Unchanged);
        assert_eq!(settings.toolbar_selection.as_ref().and_then(|s| s.source.personal()), Some(studio));
        library.set_migrated(owner);
        assert_eq!(reconcile(&mut settings, &library, &layout, true), Reconciled::Detached);
    }

    #[test]
    fn what_named_a_notecard_follows_it_to_the_interface_the_list_kept() {
        let mut library = Library::memory();
        let (kept, _) = library.put(None, "Studio", text(Preset::Photographer));
        let (card, other) = (Uuid::from_u128(7), Uuid::from_u128(8));
        let mut settings = crate::settings::Settings::default();
        selected(&mut settings, &library, kept, Uuid::nil());
        let Some(selection) = settings.toolbar_selection.as_mut() else {
            panic!("selected")
        };
        selection.source = selection::Source::Personal {
            item: card,
            name: "Studio".into(),
            owner: Uuid::from_u128(42),
        };
        let prefix = crate::ui::toolbar::drawers::INTERFACE_PREFIX;
        let binding = crate::keybinds::Binding {
            input: crate::keybinds::Input::Key("F9".into()),
            ctrl: true,
            shift: false,
            alt: false,
        };
        let toolbar = settings.toolbar.as_mut().expect("bars");
        toolbar.hidden_interfaces.insert(card.to_string());
        toolbar.hidden_interfaces.insert(other.to_string());
        toolbar.shortcuts.insert(format!("{prefix}{card}"), binding.clone());
        toolbar.appearance.insert(format!("{prefix}{card}"), Default::default());
        let renamed = std::collections::HashMap::from([(card, kept)]);
        assert!(follow(&mut settings, &renamed));
        assert_eq!(
            settings.toolbar_selection.as_ref().map(|selection| &selection.source),
            Some(&selection::Source::Personal {
                item: kept,
                name: "Studio".into(),
                owner: Uuid::nil(),
            })
        );
        let toolbar = settings.toolbar.as_ref().expect("bars");
        let eyes: Vec<_> = toolbar.hidden_interfaces.iter().cloned().collect();
        let mut expected = vec![kept.to_string(), other.to_string()];
        expected.sort();
        assert_eq!(eyes, expected);
        assert_eq!(toolbar.shortcuts.get(&format!("{prefix}{kept}")), Some(&binding));
        assert!(toolbar.appearance.contains_key(&format!("{prefix}{kept}")));
        assert!(!toolbar.shortcuts.contains_key(&format!("{prefix}{card}")));
        // nothing named: nothing changes
        assert!(!follow(&mut settings, &renamed));
        assert!(!follow(&mut settings, &Default::default()));
    }
}
