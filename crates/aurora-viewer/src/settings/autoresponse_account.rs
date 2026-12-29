// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/settings.xml,
//   newview/app_settings/settings_per_account.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Tonya Souther (autoresponse modes and texts) and
//     PanteraPolnocy (refusal modes, conferences ignored, away response)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The automatic responses of each account (#5024). The Legacy Viewer keeps
//! the autorespond modes, the rejections and every response text in
//! settings_per_account.xml (FSAutorespondMode, FSAutorespondNonFriendsMode,
//! FSRejectTeleportOffersMode, FSRejectAllGroupInvitesMode,
//! FSRejectFriendshipRequestsMode, DoNotDisturbModeResponse,
//! FSAutorespondModeResponse, FSSendAwayAvatarResponse,
//! FSSendMutedAvatarResponse, VoiceCallsFriendsOnly...), and the ad hoc and
//! away timing options in settings.xml (FSIgnoreAdHocSessions, AFKTimeout,
//! AvatarSitOnAway, QuitAfterSecondsOfAFK). Aurora kept all of them in
//! settings.json, so every account of the PC shared one auto-reply.
//!
//! Each account's part is a file of its own folder, written only by the
//! viewer logged in to it: two viewers open on two accounts never write
//! each other's choice. While an account is logged in, `Settings::autoresponse`
//! holds its values (the Preferences and the Online status menu change them
//! there) and settings.json keeps the values it had before the login.
//!
//! An account with no file yet takes those values once: the first account
//! gets all of them, as the shared settings were before; the next ones get
//! the texts only, with every mode off (the do not disturb response on), like
//! an account Firestorm has never seen.
use super::Settings;
use crate::world::status::AutoResponse;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The file of an account's automatic responses, in its folder.
pub const FILE: &str = "autoresponse.json";

/// The per-account part of `AutoResponse`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Account {
    autorespond: bool,
    autorespond_nonfriends: bool,
    reject_teleports: bool,
    reject_group_invites: bool,
    reject_friendship: bool,
    send_dnd: bool,
    send_away: bool,
    send_muted: bool,
    dont_reject_friends_teleports: bool,
    friends_only: bool,
    dnd_text: String,
    autorespond_text: String,
    nonfriends_text: String,
    away_text: String,
    muted_text: String,
    reject_teleports_text: String,
    reject_friendship_text: String,
}

impl Default for Account {
    fn default() -> Self {
        Account::current(&AutoResponse::default())
    }
}

impl Account {
    fn current(a: &AutoResponse) -> Self {
        Account {
            autorespond: a.autorespond,
            autorespond_nonfriends: a.autorespond_nonfriends,
            reject_teleports: a.reject_teleports,
            reject_group_invites: a.reject_group_invites,
            reject_friendship: a.reject_friendship,
            send_dnd: a.send_dnd,
            send_away: a.send_away,
            send_muted: a.send_muted,
            dont_reject_friends_teleports: a.dont_reject_friends_teleports,
            friends_only: a.friends_only,
            dnd_text: a.dnd_text.clone(),
            autorespond_text: a.autorespond_text.clone(),
            nonfriends_text: a.nonfriends_text.clone(),
            away_text: a.away_text.clone(),
            muted_text: a.muted_text.clone(),
            reject_teleports_text: a.reject_teleports_text.clone(),
            reject_friendship_text: a.reject_friendship_text.clone(),
        }
    }

    fn apply(&self, a: &mut AutoResponse) {
        a.autorespond = self.autorespond;
        a.autorespond_nonfriends = self.autorespond_nonfriends;
        a.reject_teleports = self.reject_teleports;
        a.reject_group_invites = self.reject_group_invites;
        a.reject_friendship = self.reject_friendship;
        a.send_dnd = self.send_dnd;
        a.send_away = self.send_away;
        a.send_muted = self.send_muted;
        a.dont_reject_friends_teleports = self.dont_reject_friends_teleports;
        a.friends_only = self.friends_only;
        a.dnd_text.clone_from(&self.dnd_text);
        a.autorespond_text.clone_from(&self.autorespond_text);
        a.nonfriends_text.clone_from(&self.nonfriends_text);
        a.away_text.clone_from(&self.away_text);
        a.muted_text.clone_from(&self.muted_text);
        a.reject_teleports_text.clone_from(&self.reject_teleports_text);
        a.reject_friendship_text.clone_from(&self.reject_friendship_text);
    }

    /// The texts, every mode and option back to its default (off, but for
    /// the do not disturb response, which is sent unless turned off).
    fn texts_only(self) -> Self {
        let off = Account::default();
        Account {
            autorespond: off.autorespond,
            autorespond_nonfriends: off.autorespond_nonfriends,
            reject_teleports: off.reject_teleports,
            reject_group_invites: off.reject_group_invites,
            reject_friendship: off.reject_friendship,
            send_dnd: off.send_dnd,
            send_away: off.send_away,
            send_muted: off.send_muted,
            dont_reject_friends_teleports: off.dont_reject_friends_teleports,
            friends_only: off.friends_only,
            ..self
        }
    }
}

/// The account logged in: its file, and what settings.json keeps meanwhile.
#[derive(Debug, Clone)]
pub(crate) struct Binding {
    /// None when the file is there and could not be read: what the session
    /// holds without it is not written over it (`tolerant::read_list`).
    path: Option<PathBuf>,
    shared: Account,
    /// The values last given to the save thread: a settings save that did
    /// not change them does not write the file again. Emptied by a write
    /// the disk refused, which the next settings save then tries again.
    written: Arc<Mutex<Option<Account>>>,
}

/// The saved values of an account, `Ok(None)` when it has none yet, and the
/// file to save them to. A save of the file still under way (a logout
/// followed at once by a login) is waited for, as for the other files read
/// back (saves.rs).
fn read(path: PathBuf) -> (Result<Option<Account>, String>, Option<PathBuf>) {
    crate::saves::wait_for(&path, crate::saves::BEFORE_READ);
    let file = crate::tolerant::read_list(path.clone());
    let saved = match file.bytes {
        Some(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|e| {
            // the next save replaces it: what it held stays in a copy
            crate::tolerant::backup_bytes(&path, bytes);
            e.to_string()
        }),
        None if file.save_to.is_some() => Ok(None),
        None => Err("refused".into()),
    };
    (saved, file.save_to)
}

/// Writes the account's file, on the disk before it replaces the older one
/// (`atomic_file::write`, as for settings.json): a viewer or a PC that stops
/// during the write leaves the file it had, never a part of one, which the
/// next login could not read and would replace by the shared texts.
fn write(path: &Path, account: &Account) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(account).map_err(|e| format!("cannot encode the responses: {e}"))?;
    crate::atomic_file::write(path, &bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

impl Binding {
    /// Hands the account's values to the save thread, when they changed
    /// since the last time.
    fn save(&self, account: Account) {
        let Some(path) = self.path.clone() else { return };
        {
            let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
            if written.as_ref() == Some(&account) {
                return;
            }
            *written = Some(account.clone());
            // (released before the save is queued: the save takes the lock
            // on a refusal, wherever it runs, saves.rs)
        }
        let written = Arc::clone(&self.written);
        crate::saves::replace(path.clone(), move || {
            let Err(e) = write(&path, &account) else {
                return;
            };
            log::warn!("autoresponse: {e}");
            // not on the disk: unless newer values were asked since, the
            // next settings save writes these again
            let mut written = written.lock().unwrap_or_else(|e| e.into_inner());
            if written.as_ref() == Some(&account) {
                *written = None;
            }
        });
    }
}

impl Settings {
    /// Gives the account whose responses are kept in `file` its own values,
    /// before the first world update. Called at each login.
    pub(crate) fn select_autoresponse_account(&mut self, file: PathBuf) {
        self.release_autoresponse_account();
        let shared = Account::current(&self.autoresponse);
        let name = file.display().to_string();
        let (saved, save_to) = read(file);
        let account = match saved {
            Ok(Some(saved)) => saved,
            Ok(None) if !self.autoresponse_imported => {
                self.autoresponse_imported = true;
                shared.clone()
            }
            Ok(None) => shared.clone().texts_only(),
            Err(e) => {
                // never turn a reply on from a file that cannot be read
                log::warn!("autoresponse: {} cannot be read ({e}), its modes start off", name);
                shared.clone().texts_only()
            }
        };
        self.bind_autoresponse(save_to, shared, account);
    }

    /// Binds `account` to `file` (none: not saved, `Binding::path`), `shared`
    /// being what settings.json keeps.
    pub(super) fn bind_autoresponse(&mut self, file: Option<PathBuf>, shared: Account, account: Account) {
        account.apply(&mut self.autoresponse);
        self.autoresponse_account = Some(Binding {
            path: file,
            shared,
            written: Default::default(),
        });
    }

    /// At logout: writes the account's values and gives the login screen
    /// back the shared ones, so that an edit there changes no account.
    pub(crate) fn release_autoresponse_account(&mut self) {
        let Some(binding) = self.autoresponse_account.take() else {
            return;
        };
        binding.save(Account::current(&self.autoresponse));
        binding.shared.apply(&mut self.autoresponse);
    }

    /// The file and values of the account logged in, for a change that
    /// rebuilds the settings (a backup restored, a reset).
    pub(super) fn autoresponse_binding(&self) -> Option<(Option<PathBuf>, Account)> {
        let b = self.autoresponse_account.as_ref()?;
        Some((b.path.clone(), Account::current(&self.autoresponse)))
    }

    /// Every settings save writes the account's file too (when it changed).
    pub(super) fn save_autoresponse_account(&self) {
        if let Some(binding) = &self.autoresponse_account {
            binding.save(Account::current(&self.autoresponse));
        }
    }

    /// settings.json takes the shared values, never the account's.
    pub(super) fn shared_autoresponse(&mut self) {
        if let Some(binding) = self.autoresponse_account.take() {
            binding.shared.apply(&mut self.autoresponse);
        }
    }

    /// The shared part of `autoresponse` as it is now.
    pub(super) fn autoresponse_shared_part(&self) -> Account {
        Account::current(&self.autoresponse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-autoresponse-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// settings.json written and read back, as at a restart.
    fn restart(settings: &Settings) -> Settings {
        serde_json::from_slice(&serde_json::to_vec(&settings.to_saved()).unwrap()).unwrap()
    }

    fn flush() {
        assert!(crate::saves::wait(std::time::Duration::from_secs(10)));
    }

    #[test]
    fn each_account_keeps_its_own_reply_through_saves_and_restarts() {
        let dir = scratch();
        let (store, alt) = (dir.join("store").join(FILE), dir.join("alt").join(FILE));
        let mut s = Settings::default();
        s.select_autoresponse_account(store.clone());
        s.autoresponse.autorespond = true;
        s.autoresponse.autorespond_text = "Back soon, the store is open".into();
        s.save_autoresponse_account();
        s.release_autoresponse_account();
        flush();
        let mut s = restart(&s);
        s.select_autoresponse_account(alt.clone());
        assert!(!s.autoresponse.autorespond, "the store's reply does not reach the alt");
        s.autoresponse.reject_teleports = true;
        s.release_autoresponse_account();
        flush();
        let mut s = restart(&s);
        s.select_autoresponse_account(store.clone());
        assert!(s.autoresponse.autorespond && !s.autoresponse.reject_teleports);
        assert_eq!(s.autoresponse.autorespond_text, "Back soon, the store is open");
        s.select_autoresponse_account(alt);
        assert!(!s.autoresponse.autorespond && s.autoresponse.reject_teleports);
        std::fs::remove_dir_all(dir).ok();
    }

    /// The do not disturb response's switch: per account, on for a new
    /// account and for a file written before the switch existed.
    #[test]
    fn the_do_not_disturb_switch_is_kept_per_account_and_starts_on() {
        let dir = scratch();
        let (store, alt) = (dir.join("store").join(FILE), dir.join("alt").join(FILE));
        let mut s = Settings::default();
        s.select_autoresponse_account(store.clone());
        assert!(s.autoresponse.send_dnd);
        s.autoresponse.send_dnd = false;
        s.autoresponse.dnd_text = "Building, back at noon".into();
        s.release_autoresponse_account();
        flush();
        let mut s = restart(&s);
        s.select_autoresponse_account(alt);
        assert!(s.autoresponse.send_dnd, "the store's choice does not reach the alt");
        s.select_autoresponse_account(store);
        assert!(!s.autoresponse.send_dnd);
        assert_eq!(s.autoresponse.dnd_text, "Building, back at noon", "the text is kept while off");
        let older = dir.join("older.json");
        std::fs::write(&older, br#"{"send_away": true, "dnd_text": "busy"}"#).unwrap();
        s.select_autoresponse_account(older);
        assert!(s.autoresponse.send_dnd && s.autoresponse.send_away);
        assert_eq!(s.autoresponse.dnd_text, "busy");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn settings_json_never_takes_the_account_values() {
        let dir = scratch();
        let mut s = Settings::default();
        s.select_autoresponse_account(dir.join(FILE));
        s.autoresponse.autorespond = true;
        s.autoresponse.dnd_text = "mine".into();
        // the shared options stay in settings.json
        s.autoresponse.away_after_minutes = 12;
        let saved = restart(&s);
        assert!(!saved.autoresponse.autorespond);
        assert_eq!(saved.autoresponse.dnd_text, AutoResponse::default().dnd_text);
        assert_eq!(saved.autoresponse.away_after_minutes, 12);
        // the live values are untouched by the save
        assert!(s.autoresponse.autorespond);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn two_viewers_on_two_accounts_do_not_overwrite_each_other() {
        let dir = scratch();
        let (store, alt) = (dir.join("store").join(FILE), dir.join("alt").join(FILE));
        let mut first = Settings::default();
        let mut second = Settings::default();
        first.select_autoresponse_account(store.clone());
        second.select_autoresponse_account(alt.clone());
        first.autoresponse.autorespond = true;
        first.save_autoresponse_account();
        second.autoresponse.autorespond = false;
        second.autoresponse.reject_friendship = true;
        second.save_autoresponse_account();
        // the store's viewer saves again, after the alt turned it off
        first.autoresponse.away_text = "later".into();
        first.save_autoresponse_account();
        flush();
        let mut s = Settings::default();
        s.select_autoresponse_account(alt);
        assert!(!s.autoresponse.autorespond && s.autoresponse.reject_friendship);
        s.select_autoresponse_account(store);
        assert!(s.autoresponse.autorespond && !s.autoresponse.reject_friendship);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_former_shared_values_go_once_to_the_first_account_and_texts_to_all() {
        let dir = scratch();
        let mut s: Settings = serde_json::from_value(serde_json::json!({
            "autoresponse": {"autorespond": true, "reject_teleports": true, "friends_only": true,
                "autorespond_text": "shared text", "dnd_text": "busy"}
        }))
        .unwrap();
        s.select_autoresponse_account(dir.join("first").join(FILE));
        assert!(s.autoresponse.autorespond && s.autoresponse.reject_teleports && s.autoresponse.friends_only);
        assert_eq!(s.autoresponse.autorespond_text, "shared text");
        s.release_autoresponse_account();
        flush();
        // a restart keeps the import done
        let mut s = restart(&s);
        assert!(s.autoresponse.autorespond, "the login screen shows the former values");
        s.select_autoresponse_account(dir.join("second").join(FILE));
        assert!(!s.autoresponse.autorespond && !s.autoresponse.reject_teleports && !s.autoresponse.friends_only);
        assert_eq!(s.autoresponse.autorespond_text, "shared text");
        assert_eq!(s.autoresponse.dnd_text, "busy");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_unreadable_file_starts_with_every_mode_off() {
        let dir = scratch();
        let file = dir.join(FILE);
        std::fs::write(&file, b"{ not json").unwrap();
        let mut s = Settings::default();
        s.autoresponse.autorespond = true;
        s.autoresponse.autorespond_text = "kept".into();
        s.select_autoresponse_account(file);
        assert!(!s.autoresponse.autorespond);
        assert_eq!(s.autoresponse.autorespond_text, "kept");
        assert!(!s.autoresponse_imported, "a broken file does not use up the import");
        std::fs::remove_dir_all(dir).ok();
    }

    /// A file there that cannot be read (here a folder in its place) is not
    /// saved over, nor after a reset, and settings.json takes nothing of it.
    #[test]
    fn a_refused_file_is_not_saved_over() {
        let dir = scratch();
        let file = dir.join(FILE);
        std::fs::create_dir_all(file.join("kept")).unwrap();
        let mut s = Settings::default();
        s.select_autoresponse_account(file.clone());
        assert!(s.autoresponse_account.as_ref().is_some_and(|b| b.path.is_none()));
        s.autoresponse.autorespond = true;
        s.save_autoresponse_account();
        assert!(!restart(&s).autoresponse.autorespond);
        s.reset_keeping_account();
        assert!(s.autoresponse_account.as_ref().is_some_and(|b| b.path.is_none()));
        s.release_autoresponse_account();
        flush();
        assert!(file.join("kept").is_dir());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn reset_everything_resets_the_account_logged_in_only() {
        let dir = scratch();
        let (store, alt) = (dir.join("store").join(FILE), dir.join("alt").join(FILE));
        let mut s = Settings::default();
        s.select_autoresponse_account(store.clone());
        s.autoresponse.autorespond = true;
        s.select_autoresponse_account(alt.clone());
        s.autoresponse.reject_teleports = true;
        s.reset_keeping_account();
        assert!(!s.autoresponse.reject_teleports);
        s.save_autoresponse_account();
        flush();
        s.select_autoresponse_account(alt);
        assert!(!s.autoresponse.reject_teleports, "the reset reached the alt's file");
        s.select_autoresponse_account(store);
        assert!(s.autoresponse.autorespond, "the store keeps its reply");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_save_that_changes_nothing_does_not_write_again() {
        let dir = scratch();
        let file = dir.join(FILE);
        let mut s = Settings::default();
        s.select_autoresponse_account(file.clone());
        s.save_autoresponse_account();
        flush();
        std::fs::remove_file(&file).unwrap();
        s.save_autoresponse_account();
        flush();
        assert!(!file.exists());
        s.autoresponse.send_away = true;
        s.save_autoresponse_account();
        flush();
        assert!(file.exists());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_refused_write_is_tried_again_at_the_next_save() {
        let dir = scratch();
        // a file where the account's folder goes: the write is refused
        let folder = dir.join("account");
        std::fs::write(&folder, b"").unwrap();
        let file = folder.join(FILE);
        let mut s = Settings::default();
        s.select_autoresponse_account(file.clone());
        s.autoresponse.autorespond = true;
        s.save_autoresponse_account();
        flush();
        assert!(!file.exists());
        std::fs::remove_file(&folder).unwrap();
        // the same values: only the refusal has them written again
        s.save_autoresponse_account();
        flush();
        let mut s = Settings::default();
        s.select_autoresponse_account(file);
        assert!(s.autoresponse.autorespond);
        std::fs::remove_dir_all(dir).ok();
    }
}
