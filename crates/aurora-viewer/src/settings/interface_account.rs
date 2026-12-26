//! The interface of each account (human request, 2026-12-03): the saved
//! interfaces are one list for the PC (`ui::toolbar::saved`), and each
//! account keeps the one it chose. Until then the bars and the selected
//! interface were only in settings.json, so the last account to change them
//! changed them for every account.
//!
//! An account's part is a file of its own folder, written only by the viewer
//! logged in to it: its bars as they are (a change it never saved included),
//! their base (Aurora islands or Legacy bars), the interface it selected and
//! its "Previous interface". Two viewers open on two accounts never write
//! each other's choice.
//!
//! settings.json keeps the bars last used on the PC, as before: they are
//! what the login screen's demo and an account with no file yet start from,
//! so an account's first login after this change finds the bars it had.
use super::Settings;
use crate::ui::toolbar::{
    ToolbarSettings,
    profile::Profile,
    selection::{self, Selection},
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The file of an account's interface, in its folder.
pub const FILE: &str = "interface.json";

/// The per-account part of the interface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Account {
    /// The bars' base: the Legacy bars, or the Aurora islands.
    #[serde(default)]
    classic_bars: bool,
    /// The bug report button follows the bars (`profile::apply`).
    #[serde(default)]
    show_bug_report: bool,
    toolbar: ToolbarSettings,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "selection::or_none")]
    selection: Option<Selection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous: Option<Profile>,
}

impl Account {
    /// Nothing while the bars are not resolved yet (`Settings::migrate_toolbar`).
    fn current(s: &Settings) -> Option<Self> {
        Some(Account {
            classic_bars: s.classic_bars,
            show_bug_report: s.show_bug_report,
            toolbar: s.toolbar.clone()?,
            selection: s.toolbar_selection.clone(),
            previous: s.toolbar_previous.clone(),
        })
    }

    /// The settings hold these very values: nothing to copy nor to write.
    fn held(&self, s: &Settings) -> bool {
        self.classic_bars == s.classic_bars
            && self.show_bug_report == s.show_bug_report
            && s.toolbar.as_ref() == Some(&self.toolbar)
            && self.selection == s.toolbar_selection
            && self.previous == s.toolbar_previous
    }

    fn apply(self, s: &mut Settings) {
        s.classic_bars = self.classic_bars;
        s.show_bug_report = self.show_bug_report;
        s.toolbar = Some(self.toolbar);
        s.toolbar_selection = self.selection;
        s.toolbar_previous = self.previous;
    }
}

/// The account logged in: its file.
#[derive(Debug, Clone)]
pub(crate) struct Binding {
    path: PathBuf,
    /// The values last given to the save thread: a settings save that did
    /// not change them does not write the file again. Emptied by a write
    /// the disk refused, which the next settings save then tries again.
    written: Arc<Mutex<Option<Account>>>,
}

/// The saved interface of an account, none when it has none yet or this
/// build cannot use it, and the file to save to. A file this build cannot
/// use (a newer build's) is copied before the next save replaces it
/// (`tolerant::backup_bytes`); one that cannot be read at all is not saved to. A
/// save of the file still under way (a logout followed at once by a login)
/// is waited for, as for the other files read back (saves.rs).
fn read(path: PathBuf) -> (Option<Account>, Option<PathBuf>) {
    crate::saves::wait_for(&path, crate::saves::BEFORE_READ);
    let file = crate::tolerant::read_list(path.clone());
    let account = file.bytes.and_then(|bytes| {
        serde_json::from_slice::<Account>(&bytes)
            .inspect_err(|e| {
                log::warn!("interface: {} is unreadable ({e}), the bars in place are kept", path.display());
                crate::tolerant::backup_bytes(&path, bytes);
            })
            .ok()
    });
    let account = account.map(|mut account| {
        account.toolbar.sanitize();
        account
    });
    (account, file.save_to)
}

/// Writes the account's file, on the disk before it replaces the older one
/// (`atomic_file::write`, as for settings.json).
fn write(path: &Path, account: &Account) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(account).map_err(|e| format!("cannot encode the interface: {e}"))?;
    crate::atomic_file::write(path, &bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

impl Binding {
    /// Hands the account's interface to the save thread, when it changed
    /// since the last time.
    fn save(&self, s: &Settings) {
        let account = {
            let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
            if written.as_ref().is_some_and(|written| written.held(s)) {
                return;
            }
            let Some(account) = Account::current(s) else { return };
            *written = Some(account.clone());
            // (released before the save is queued: the save takes the lock
            // on a refusal, wherever it runs, saves.rs)
            account
        };
        let (path, written) = (self.path.clone(), Arc::clone(&self.written));
        crate::saves::replace(path.clone(), move || {
            let Err(e) = write(&path, &account) else {
                return;
            };
            log::warn!("interface: {e}");
            // not on the disk: unless a newer interface was asked since, the
            // next settings save writes this one again
            let mut written = written.lock().unwrap_or_else(|e| e.into_inner());
            if written.as_ref() == Some(&account) {
                *written = None;
            }
        });
    }
}

impl Settings {
    /// Gives the account whose interface is kept in `file` its own bars and
    /// its selected interface, before the first world frame. Called at each
    /// login. True when the bars in place were replaced by the account's.
    pub(crate) fn select_interface_account(&mut self, file: PathBuf) -> bool {
        self.release_interface_account();
        let mut replaced = false;
        let mut written = None;
        let (saved, save_to) = read(file);
        // none: the bars in place stay, and the next settings save writes
        // them to its file (its first login with an interface of its own)
        if let Some(saved) = saved {
            replaced = !saved.held(self);
            written = Some(saved.clone());
            saved.apply(self);
        }
        self.interface_account = save_to.map(|path| Binding {
            path,
            written: Arc::new(Mutex::new(written)),
        });
        replaced
    }

    /// At logout: writes the account's interface. The bars stay in place
    /// for the login screen and for an account that has none yet.
    pub(crate) fn release_interface_account(&mut self) {
        if let Some(binding) = self.interface_account.take() {
            binding.save(&self.own());
        }
    }

    /// Every settings save writes the account's file too (when it changed).
    pub(super) fn save_interface_account(&self) {
        if let Some(binding) = &self.interface_account {
            binding.save(self);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{
        skin::Layout,
        toolbar::{presets::Preset, selection::Source},
    };
    use uuid::Uuid;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-interface-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn flush() {
        assert!(crate::saves::wait(std::time::Duration::from_secs(10)));
    }

    /// settings.json written and read back, as at a restart.
    fn restart(settings: &Settings) -> Settings {
        serde_json::from_slice(&serde_json::to_vec(&settings.to_saved()).unwrap()).unwrap()
    }

    /// The account selects the saved interface `item`, as a click on it.
    fn choose(settings: &mut Settings, item: Uuid, name: &str, preset: Preset) {
        let layout = Layout::default();
        let text = crate::ui::toolbar::profile::write(&preset.layout(&layout), &layout, preset != Preset::Legacy).unwrap();
        let profile = crate::ui::toolbar::profile::read(&text).unwrap();
        crate::ui::toolbar::profile::apply(profile.clone(), settings);
        let baseline = crate::ui::toolbar::profile::snapshot(settings.toolbar.as_ref().unwrap(), &layout, !settings.classic_bars);
        settings.toolbar_selection = Some(Selection {
            source: Source::Personal {
                item,
                name: name.into(),
                owner: Uuid::nil(),
            },
            baseline,
            revision: 0,
        });
    }

    fn chosen(settings: &Settings) -> Option<Uuid> {
        settings
            .toolbar_selection
            .as_ref()
            .and_then(|selection| selection.source.personal())
    }

    #[test]
    fn each_account_keeps_the_interface_it_chose_through_logins_and_restarts() {
        let dir = scratch();
        let (first, second) = (dir.join("first").join(FILE), dir.join("second").join(FILE));
        let (studio, classic) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut s = Settings::default();
        Preset::Light.apply(&mut s, &Layout::default());
        // the first account's first login: the bars in place stay
        assert!(!s.select_interface_account(first.clone()));
        choose(&mut s, studio, "Studio", Preset::Photographer);
        s.save_interface_account();
        s.release_interface_account();
        flush();
        // the second account starts from the bars in place, then chooses
        assert!(!s.select_interface_account(second.clone()));
        assert_eq!(chosen(&s), Some(studio));
        choose(&mut s, classic, "Classic", Preset::Legacy);
        assert!(s.classic_bars);
        s.release_interface_account();
        flush();
        // each login gives the account its own back, whoever was last
        let mut s = restart(&s);
        assert_eq!(chosen(&s), Some(classic), "settings.json keeps the bars last used");
        assert!(s.select_interface_account(first.clone()));
        assert_eq!(chosen(&s), Some(studio));
        assert!(!s.classic_bars);
        let studio_bars = s.toolbar.clone();
        s.release_interface_account();
        flush();
        assert!(s.select_interface_account(second.clone()));
        assert_eq!(chosen(&s), Some(classic));
        assert!(s.classic_bars && s.toolbar != studio_bars);
        // the same account again: nothing to replace
        s.release_interface_account();
        flush();
        assert!(!s.select_interface_account(second));
    }

    #[test]
    fn an_accounts_unsaved_change_of_its_bars_is_its_own() {
        let dir = scratch();
        let (first, second) = (dir.join("first").join(FILE), dir.join("second").join(FILE));
        let mut s = Settings::default();
        s.select_interface_account(first.clone());
        choose(&mut s, Uuid::from_u128(1), "Studio", Preset::Photographer);
        // edited, never saved as an interface
        let toolbar = s.toolbar.as_mut().unwrap();
        toolbar.address_visible = Some(!toolbar.address_visible.unwrap_or(true));
        let edited = s.toolbar.clone();
        s.release_interface_account();
        flush();
        s.select_interface_account(second);
        choose(&mut s, Uuid::from_u128(2), "Classic", Preset::Legacy);
        s.release_interface_account();
        flush();
        assert!(s.select_interface_account(first));
        assert_eq!(s.toolbar, edited);
        assert_eq!(chosen(&s), Some(Uuid::from_u128(1)));
    }

    #[test]
    fn two_viewers_on_two_accounts_never_write_each_others_interface() {
        let dir = scratch();
        let (first_file, second_file) = (dir.join("first").join(FILE), dir.join("second").join(FILE));
        let (mut first, mut second) = (Settings::default(), Settings::default());
        first.select_interface_account(first_file.clone());
        second.select_interface_account(second_file.clone());
        choose(&mut first, Uuid::from_u128(1), "Studio", Preset::Photographer);
        choose(&mut second, Uuid::from_u128(2), "Classic", Preset::Legacy);
        first.save_interface_account();
        second.save_interface_account();
        first.save_interface_account();
        flush();
        let mut s = Settings::default();
        s.select_interface_account(first_file);
        assert_eq!(chosen(&s), Some(Uuid::from_u128(1)));
        s.select_interface_account(second_file);
        assert_eq!(chosen(&s), Some(Uuid::from_u128(2)));
    }

    #[test]
    fn a_file_that_cannot_be_read_leaves_the_bars_in_place() {
        let file = scratch().join(FILE);
        std::fs::write(&file, b"{ not an interface").unwrap();
        let mut s = Settings::default();
        choose(&mut s, Uuid::from_u128(1), "Studio", Preset::Photographer);
        assert!(!s.select_interface_account(file.clone()));
        assert_eq!(chosen(&s), Some(Uuid::from_u128(1)));
        // the next save replaces the file, a copy keeps what it held
        s.save_interface_account();
        flush();
        assert!(serde_json::from_slice::<Account>(&std::fs::read(&file).unwrap()).is_ok());
        assert_eq!(std::fs::read(crate::tolerant::backup_path(&file)).unwrap(), b"{ not an interface");
        // and before the bars are resolved nothing is written
        let mut unresolved = Settings {
            toolbar: None,
            ..Default::default()
        };
        let untouched = scratch().join(FILE);
        unresolved.select_interface_account(untouched.clone());
        unresolved.save_interface_account();
        unresolved.release_interface_account();
        flush();
        assert!(!untouched.exists());
    }

    #[test]
    fn a_settings_save_that_changes_no_bar_does_not_write_the_file_again() {
        let file = scratch().join(FILE);
        let mut s = Settings::default();
        Preset::Light.apply(&mut s, &Layout::default());
        s.select_interface_account(file.clone());
        s.save_interface_account();
        flush();
        let first = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::fs::remove_file(&file).unwrap();
        s.draw_distance += 1.0;
        s.save_interface_account();
        flush();
        assert!(!file.exists(), "written once ({first:?})");
        let toolbar = s.toolbar.as_mut().unwrap();
        toolbar.address_visible = Some(!toolbar.address_visible.unwrap_or(true));
        s.save_interface_account();
        flush();
        assert!(file.exists());
    }
}
