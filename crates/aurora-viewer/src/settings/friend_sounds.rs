//! Friends-only sound follows the account-file convention used by automatic
//! responses. Separate grid files also isolate an avatar on the beta grid.
use super::Settings;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

// Retries belong to the file, so logout cannot discard a refused write.
pub(super) static OWED: crate::save_retry::OwedFiles =
    crate::save_retry::OwedFiles::new("aurora-friend-sounds-retry", "friends-only sound preferences");

#[derive(Clone, Debug)]
pub(crate) struct Binding {
    pub account: Uuid,
    pub path: PathBuf,
    pub shared: bool,
    before_reset: Option<bool>,
    last: Arc<Mutex<Option<bool>>>,
}

fn filename(grid: &str) -> String {
    use sha2::{Digest, Sha256};
    // Keep custom login addresses out of filenames and portable backups.
    let digest = Sha256::digest(grid.as_bytes());
    use std::fmt::Write;
    let mut name = String::from("friend_sounds_");
    for byte in digest {
        write!(name, "{byte:02x}").expect("writing to a string");
    }
    name.push_str(".json");
    name
}

pub(super) fn is_file(name: &str) -> bool {
    name.strip_prefix("friend_sounds_")
        .and_then(|n| n.strip_suffix(".json"))
        .is_some_and(|id| id.len() == 64 && id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
}

pub(super) fn read(path: &Path) -> std::io::Result<Option<bool>> {
    if !crate::saves::wait_for(path, crate::saves::BEFORE_READ) {
        return Err(std::io::ErrorKind::TimedOut.into());
    }
    read_in_turn(path)
}

// The caller either waited off the frame thread or is already on this
// file's queue. Never wait for the queue from its own worker.
fn read_in_turn(path: &Path) -> std::io::Result<Option<bool>> {
    if let Some(bytes) = OWED.owed(path) {
        return Ok(Some(serde_json::from_slice(&bytes)?));
    }
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn write(path: &Path, value: bool) -> std::io::Result<()> {
    // OwedFiles also retries other accounts. Only this file determines
    // whether its restore succeeded.
    match OWED.write(path, value.to_string().into_bytes()) {
        Err(_) if OWED.owed(path).is_none() => Ok(()),
        result => result,
    }
}

/// Called on the backup worker. Order restore after any pending logout
/// write, and supersede older refused writes before reporting success.
pub(super) fn restore(path: PathBuf, text: &str) -> std::io::Result<()> {
    let value: bool = serde_json::from_str(text)?;
    let (tx, rx) = std::sync::mpsc::channel();
    crate::saves::in_turn(path.clone(), move || {
        let _ = tx.send(write(&path, value));
    });
    rx.recv_timeout(crate::saves::BEFORE_READ)
        .map_err(|_| std::io::ErrorKind::TimedOut)?
}

struct Pending {
    account: Uuid,
    path: PathBuf,
    result: std::sync::mpsc::Receiver<std::io::Result<Option<bool>>>,
}

/// A login owns its receiver. Logout or another login drops it, so a late
/// read can never bind the previous account to the current session.
#[derive(Default)]
pub(crate) struct Load {
    pending: Option<Pending>,
    failed: bool,
}

impl Load {
    pub(crate) fn start(&mut self, settings: &mut Settings, account: Uuid) {
        let grid = crate::world::chat_log::grid_name(&settings.grid, &settings.custom_login_uri, false);
        self.start_at(settings, account, super::account_dir(&account).join(filename(&grid)));
    }

    fn start_at(&mut self, settings: &mut Settings, account: Uuid, path: PathBuf) {
        settings.release_friend_sounds_account();
        *self = Self::default();
        if account.is_nil() {
            return;
        }
        let (tx, result) = std::sync::mpsc::channel();
        self.pending = Some(Pending {
            account,
            path: path.clone(),
            result,
        });
        crate::saves::in_turn(path.clone(), move || {
            let _ = tx.send(read_in_turn(&path));
        });
    }

    pub(crate) fn poll(&mut self, settings: &mut Settings) -> bool {
        if let Some(load) = &self.pending {
            match load.result.try_recv() {
                // Keep non-friends silent until the account's choice is known.
                Err(std::sync::mpsc::TryRecvError::Empty) => return true,
                Ok(Ok(saved)) => settings.apply_friend_sounds(load.account, load.path.clone(), saved),
                Ok(Err(e)) => log::warn!("friends-only sound preference cannot be read ({e}), leaving the file untouched"),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => log::warn!("friends-only sound preference worker disconnected"),
            }
            // An unreadable account file may contain an opt-in. Keep filtering
            // for this login without binding or overwriting that file.
            self.failed = settings.friend_sounds_account.is_none();
            self.pending = None;
        }
        self.failed || settings.audio.gesture_sounds_friends_only
    }
}

impl Settings {
    // A preview never binds a synthetic account.
    pub(crate) fn demo_friend_sounds(&mut self) {
        self.friend_sounds_demo.get_or_insert(self.audio.gesture_sounds_friends_only);
        self.audio.gesture_sounds_friends_only = true;
    }

    pub(crate) fn friend_sounds_enabled(&self) -> bool {
        self.friend_sounds_account.is_some() || self.friend_sounds_demo.is_some()
    }

    #[cfg(test)]
    fn bind_friend_sounds(&mut self, account: Uuid, path: PathBuf) {
        let mut load = Load::default();
        load.start_at(self, account, path.clone());
        assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
        load.poll(self);
        assert!(self.friend_sounds_account.is_some());
    }

    fn apply_friend_sounds(&mut self, account: Uuid, path: PathBuf, saved: Option<bool>) {
        let shared = self.audio.gesture_sounds_friends_only;
        // The earlier preview build stored all accounts in settings.json.
        let choice = saved.or_else(|| self.friend_sounds_accounts.get(&account).copied());
        // A reset during login has already replaced the shared fallback.
        // Only Undo needs its original value. Logout keeps the reset default.
        let before_reset = self.friend_sounds_reset.take().map(|original| choice.unwrap_or(original));
        if before_reset.is_none() {
            self.audio.gesture_sounds_friends_only = choice.unwrap_or(shared);
        }
        self.friend_sounds_account = Some(Binding {
            before_reset,
            account,
            path,
            shared,
            last: Arc::new(Mutex::new(saved)),
        });
        self.save_friend_sounds();
    }

    /// Undo snapshots can predate a completed login. Keep the live binding
    /// and its choice unless undoing the reset that superseded that read.
    pub(crate) fn keep_friend_sounds_on_undo(&mut self, current: &Settings, undo_all: bool) {
        let same = match (&self.friend_sounds_account, &current.friend_sounds_account) {
            (Some(old), Some(live)) => Arc::ptr_eq(&old.last, &live.last),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let original = current.friend_sounds_account.as_ref().and_then(|b| b.before_reset);
            self.audio.gesture_sounds_friends_only =
                if undo_all && self.friend_sounds_account.is_none() && self.friend_sounds_reset.is_none() {
                    original.unwrap_or(current.audio.gesture_sounds_friends_only)
                } else {
                    current.audio.gesture_sounds_friends_only
                };
            self.friend_sounds_account.clone_from(&current.friend_sounds_account);
            self.friend_sounds_reset = current.friend_sounds_reset;
        }
    }

    pub(crate) fn release_friend_sounds_account(&mut self) {
        self.friend_sounds_reset = None;
        self.save_friend_sounds();
        self.shared_friend_sounds();
    }

    pub(super) fn shared_friend_sounds(&mut self) {
        if let Some(value) = self.friend_sounds_demo.take() {
            self.audio.gesture_sounds_friends_only = value;
        }
        if let Some(binding) = self.friend_sounds_account.take() {
            self.audio.gesture_sounds_friends_only = binding.shared;
        }
    }

    pub(super) fn save_friend_sounds(&self) {
        let Some(binding) = &self.friend_sounds_account else { return };
        let value = self.friend_sounds_demo.unwrap_or(self.audio.gesture_sounds_friends_only);
        {
            let mut saved = binding.last.lock().unwrap_or_else(|e| e.into_inner());
            if *saved == Some(value) {
                return;
            }
            *saved = Some(value);
        }
        let path = binding.path.clone();
        crate::saves::replace(path.clone(), move || {
            if let Err(e) = write(&path, value) {
                log::warn!("friends-only sound preference not saved ({e}), will retry");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{backup::Backup, registry};

    #[test]
    fn friends_sounds_login_polls_without_waiting_and_ignores_late_results() {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir_all(&root).unwrap();
        let a = root.join("a");
        let b = root.join("b");
        std::fs::write(&b, b"false").unwrap();
        let (release, wait) = std::sync::mpsc::channel();
        let delayed = a.clone();
        crate::saves::in_turn(a.clone(), move || {
            if wait.recv_timeout(crate::saves::BEFORE_READ).is_ok() {
                std::fs::write(delayed, b"true").unwrap();
            }
        });
        let mut settings = Settings::default();
        let mut load = Load::default();
        load.start_at(&mut settings, Uuid::from_u128(1), a.clone());
        assert!(load.poll(&mut settings));
        assert!(!settings.friend_sounds_enabled());
        load.start_at(&mut settings, Uuid::from_u128(2), b.clone());
        assert!(crate::saves::wait_for(&b, crate::saves::BEFORE_READ));
        assert!(!load.poll(&mut settings));
        release.send(()).unwrap();
        assert!(crate::saves::wait_for(&a, crate::saves::BEFORE_READ));
        assert!(!load.poll(&mut settings));
        assert_eq!(settings.friend_sounds_account.unwrap().account, Uuid::from_u128(2));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn friends_sounds_reset_after_login_resets_the_shared_fallback_and_undo_keeps_it() {
        let path = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let mut settings = Settings::default();
        settings.audio.gesture_sounds_friends_only = true;
        settings.bind_friend_sounds(Uuid::from_u128(1), path.clone());
        let mut before = settings.clone();
        settings.reset_keeping_account_holding(None);
        assert!(!settings.audio.gesture_sounds_friends_only);
        let mut projected = settings.clone();
        projected.shared_friend_sounds();
        assert!(!projected.audio.gesture_sounds_friends_only);
        before.keep_friend_sounds_on_undo(&settings, true);
        settings.release_friend_sounds_account();
        assert!(!settings.audio.gesture_sounds_friends_only);
        before.release_friend_sounds_account();
        assert!(before.audio.gesture_sounds_friends_only);
        assert_eq!(read(&path).unwrap(), Some(true));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn friends_sounds_reset_during_login_persists_and_undo_restores_the_loaded_choice() {
        let path = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::write(&path, b"true").unwrap();
        let mut settings = Settings::default();
        let mut load = Load::default();
        load.start_at(&mut settings, Uuid::from_u128(1), path.clone());
        let mut before = settings.clone();
        settings.reset_keeping_account_holding(None);
        assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
        assert!(!load.poll(&mut settings));
        assert_eq!(read(&path).unwrap(), Some(false));
        before.keep_friend_sounds_on_undo(&settings, true);
        assert!(before.friend_sounds_enabled());
        assert!(before.audio.gesture_sounds_friends_only);
        before.release_friend_sounds_account();
        assert_eq!(read(&path).unwrap(), Some(true));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn friends_sounds_undo_uses_the_original_shared_choice_only_for_the_first_reset() {
        for twice in [false, true] {
            let path = std::env::temp_dir().join(Uuid::new_v4().to_string());
            let mut settings = Settings::default();
            if twice {
                std::fs::write(&path, b"true").unwrap();
            } else {
                settings.audio.gesture_sounds_friends_only = true;
            }
            let mut load = Load::default();
            load.start_at(&mut settings, Uuid::from_u128(1), path.clone());
            if twice {
                settings.reset_keeping_account_holding(None);
            }
            let mut before = settings.clone();
            settings.reset_keeping_account_holding(None);
            assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
            assert!(!load.poll(&mut settings));
            before.keep_friend_sounds_on_undo(&settings, true);
            assert_eq!(before.audio.gesture_sounds_friends_only, !twice);
            before.release_friend_sounds_account();
            assert!(!before.audio.gesture_sounds_friends_only, "logout keeps the reset shared default");
            assert_eq!(read(&path).unwrap(), Some(!twice));
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn friends_sounds_page_undo_preserves_a_completed_login() {
        let path = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::write(&path, b"true").unwrap();
        let mut settings = Settings::default();
        let mut before = settings.clone();
        settings.bind_friend_sounds(Uuid::from_u128(1), path.clone());
        before.keep_friend_sounds_on_undo(&settings, false);
        assert!(before.friend_sounds_enabled());
        assert!(before.audio.gesture_sounds_friends_only);
        let mut bound = before.clone();
        before.reset_keeping_account_holding(None);
        bound.keep_friend_sounds_on_undo(&before, true);
        assert!(bound.audio.gesture_sounds_friends_only);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn friends_sounds_failed_read_keeps_filtering_until_next_login_without_writing() {
        let path = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::write(&path, b"invalid").unwrap();
        let mut settings = Settings::default();
        let mut load = Load::default();
        let account = Uuid::from_u128(1);
        load.start_at(&mut settings, account, path.clone());
        assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
        assert!(load.poll(&mut settings));
        assert!(load.poll(&mut settings));
        assert!(!settings.friend_sounds_enabled());
        settings.release_friend_sounds_account();
        assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
        assert_eq!(std::fs::read(&path).unwrap(), b"invalid");
        std::fs::write(&path, b"false").unwrap();
        load.start_at(&mut settings, account, path.clone());
        assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
        assert!(!load.poll(&mut settings));
        assert!(settings.friend_sounds_enabled());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn friends_sounds_isolate_viewers_grids_and_older_profile_writes() {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let path = |id: Uuid, grid| root.join("accounts").join(id.to_string()).join(filename(grid));
        let mut first = Settings::default();
        let mut second = first.clone();
        first.bind_friend_sounds(a, path(a, "agni"));
        second.bind_friend_sounds(b, path(b, "agni"));
        registry::set(&mut first, "audio.gesture_sounds_friends_only", true.into()).unwrap();
        let defaults = serde_json::to_value(Settings::default()).unwrap();
        assert!(
            registry::entries(&first, &defaults)
                .iter()
                .any(|e| e.key == "audio.gesture_sounds_friends_only" && e.value == true)
        );
        assert!(!first.to_saved().audio.gesture_sounds_friends_only);
        first.save_friend_sounds();
        second.release_friend_sounds_account();
        first.bind_friend_sounds(a, path(a, "aditi"));
        assert!(!first.audio.gesture_sounds_friends_only);
        first.release_friend_sounds_account();
        let mut restarted: Settings = serde_json::from_value(serde_json::to_value(second.to_saved()).unwrap()).unwrap();
        restarted.bind_friend_sounds(a, path(a, "agni"));
        assert!(restarted.audio.gesture_sounds_friends_only);
        assert_eq!(read(&path(b, "agni")).unwrap(), Some(false));
        assert_eq!(read(&path(a, "aditi")).unwrap(), Some(false));
        let mut backup = Backup::new(&restarted, None);
        backup.read_files(&root);
        restarted.reset_keeping_account();
        assert!(!restarted.audio.gesture_sounds_friends_only);
        let restored = backup.settings(&restarted).unwrap();
        assert!(!restored.audio.gesture_sounds_friends_only, "active account is kept");
        restarted.release_friend_sounds_account();
        assert_eq!(read(&path(a, "agni")).unwrap(), Some(false));
        backup.write_accounts(&root, None).unwrap();
        assert_eq!(read(&path(a, "agni")).unwrap(), Some(true));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn friends_sounds_logout_failure_is_retryable_and_restore_supersedes_it() {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let dir = root.join("account");
        let path = dir.join(filename("agni"));
        let mut s = Settings::default();
        s.bind_friend_sounds(Uuid::from_u128(1), path.clone());
        assert_eq!(read(&path).unwrap(), Some(false));
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
        std::fs::write(&dir, b"blocked").unwrap();
        s.audio.gesture_sounds_friends_only = true;
        s.release_friend_sounds_account();
        assert_eq!(read(&path).unwrap(), Some(true));
        std::fs::remove_file(&dir).unwrap();
        restore(path.clone(), "false").unwrap();
        assert_eq!(read(&path).unwrap(), Some(false));
        assert!(OWED.owed(&path).is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn friends_sounds_demo_restore_never_binds_or_saves_an_account() {
        let mut s = Settings::default();
        let before = serde_json::to_value(s.to_saved()).unwrap();
        s.demo_friend_sounds();
        registry::set(&mut s, "show_huds", true.into()).unwrap();
        let backup = Backup::new(&Settings::default(), None);
        let mut restored = backup.settings(&s).unwrap();
        assert!(restored.friend_sounds_account.is_none());
        assert!(restored.audio.gesture_sounds_friends_only);
        restored.release_friend_sounds_account();
        assert_eq!(serde_json::to_value(restored.to_saved()).unwrap(), before);
    }
}
