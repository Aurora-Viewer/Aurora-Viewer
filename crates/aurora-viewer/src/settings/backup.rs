// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterpreference.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Zi Ree (FIRE-1723, settings backup and restore)
//   newview/skins/default/xui/en/panel_preferences_backup.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Zi Ree (FIRE-1723, the files and folders backed up)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Back up the settings to one file and restore them (#683), after the
//! Legacy Viewer's Backup tab (FSPanelPreferenceBackup::doBackupSettings and
//! doRestoreSettings, llfloaterpreference.cpp; panel_preferences_backup.xml).
//!
//! A backup holds the preferences (`settings.json`, with the colours, the
//! shortcuts and the bars), the windows' layout (`ui_layout.ron`), the
//! skin's `theme.json` and `layout.json`, and the preference files of each
//! account (the Legacy Viewer's per-account list, the ones Aurora has).
//! Deliberate differences: one file instead of a folder, to carry to another
//! PC as it is; a restore applies at once instead of quitting the viewer;
//! nothing of the login goes in it (the Legacy Viewer copies bin_conf.dat,
//! the saved credentials), nor what belongs to this PC (window, folders,
//! audio devices, machine id, the user's GIF service keys): a restore keeps
//! this PC's values of those.

use super::Settings;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// What the file says it is: any other JSON file is refused.
const FORMAT: &str = "aurora-settings-backup";
const VERSION: u32 = 1;

/// Settings of the login and of this PC, left out of a backup and kept by
/// a restore (`keep_this_pc`).
const THIS_PC: &[&str] = &[
    "username",
    "remember_username",
    // the proxies of this PC's network (Preferences › Network › Proxy)
    "proxy",
    "last_login",
    "remember_password",
    "grid",
    "custom_login_uri",
    "start_location",
    "start_region",
    "window_width",
    "window_height",
    "window_x",
    "window_y",
    "window_display",
    "outside_window_placements",
    "window_maximized",
    "cache_location",
    "chat_log_location",
    "log_legacy_layout",
    "chat_log_accounts",
    "chat_log_legacy_default",
    // a file of this PC (Preferences › Language and updates)
    "custom_language_file",
];
/// The same inside `audio`: the devices of this PC.
const THIS_PC_AUDIO: &[&str] = &["output_device", "voice_output_device", "input_device"];
/// The same inside `gifs`: the user's own service keys, and this viewer's
/// random id. A backup file is carried around and shared; keys are not.
const THIS_PC_GIFS: &[&str] = &["giphy_key", "klipy_key", "customer_id"];
/// The nested sections that hold settings of this PC, and those settings.
const THIS_PC_NESTED: &[(&str, &[&str])] = &[("audio", THIS_PC_AUDIO), ("gifs", THIS_PC_GIFS)];

/// Whether the path of a setting (`gifs.giphy_key`) names a setting of the
/// login or of this PC.
pub(super) fn is_this_pc(key: &str) -> bool {
    match key.split_once('.') {
        None => THIS_PC.contains(&key),
        // a section of THIS_PC is this PC's with all its settings
        Some((section, _)) if THIS_PC.contains(&section) => true,
        Some((section, inner)) => THIS_PC_NESTED.iter().any(|(name, keys)| *name == section && keys.contains(&inner)),
    }
}

/// The name a restore's writes wait under in the save threads' queue
/// (saves.rs), in the settings folder. No file bears it: who reads an
/// account's file asks whether a restore is still under way with it.
pub const RESTORE: &str = "settings-backup-restore";

/// An account's files that are preferences. Only these names are read from
/// a backup: a name in the file is never taken as a path.
const ACCOUNT_FILES: &[&str] = &[
    crate::world::contact_sets::CONTACT_SETS_FILE,
    crate::world::groups::FAVORITE_GROUPS_FILE,
    crate::world::calls::VOLUMES_FILE,
    crate::world::derender::FILE,
    crate::world::block_notes::FILE,
    crate::media::filter::FILE,
    crate::world::favorites::FILE,
    crate::world::hud_scale::FILE,
    crate::world::hud_lock::FILE,
    crate::world::hover_height::FILE,
    crate::world::tphistory::TELEPORT_HISTORY_FILE,
    super::autoresponse_account::FILE,
];

/// Whether an account's file of this name is a preference: one of
/// [`ACCOUNT_FILES`], or one of those there are per grid, the studio lights
/// kept on. A texture is an item of the inventory there, never an asset id.
fn is_account_file(name: &str) -> bool {
    ACCOUNT_FILES.contains(&name) || crate::snapshot::kept_lights::is_file(name)
}

/// The skin whose files are kept (`ui/skin.rs`), and those files; its icons
/// are pictures and stay out.
const SKIN: &str = "aurora";
const SKIN_FILES: &[&str] = &["theme.json", "layout.json"];

/// A backup file.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Backup {
    format: String,
    version: u32,
    /// The viewer that wrote it, and when (local time).
    viewer: String,
    created: String,
    settings: Option<Value>,
    /// egui's memory as `ui_layout.ron` holds it.
    layout: Option<String>,
    skin: BTreeMap<String, String>,
    accounts: BTreeMap<Uuid, BTreeMap<String, String>>,
}

/// The parts of a backup, those it holds or those a restore puts back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parts {
    pub settings: bool,
    pub layout: bool,
    pub skin: bool,
    pub accounts: bool,
}

impl Backup {
    /// What is taken on the frame: the settings as they are saved, and the
    /// windows' layout. The files follow off the frame (`read_files`).
    pub fn new(settings: &Settings, layout: Option<String>) -> Backup {
        let mut value = serde_json::to_value(settings.to_saved()).ok();
        if let Some(Value::Object(map)) = &mut value {
            for key in THIS_PC {
                map.remove(*key);
            }
            for (section, keys) in THIS_PC_NESTED {
                if let Some(Value::Object(inner)) = map.get_mut(*section) {
                    for key in *keys {
                        inner.remove(*key);
                    }
                }
            }
        }
        if let Some(shots) = value.as_mut().and_then(|v| v.get_mut("camera_shots")).and_then(Value::as_array_mut) {
            shots.retain_mut(|shot| {
                let Some(shot) = shot.as_object_mut() else {
                    return true;
                };
                // a camera preset's own environment holds the asset ids of the
                // settings applied, whatever their rights: they stay out of a
                // file made to be moved or shared. Without its light, the
                // preset leaves the light shown as it is; one that held
                // nothing else is left out, or it would come back as a view
                if shot.get("light").is_some_and(|light| light["environment"].is_string()) {
                    shot.remove("light");
                    return ["anchor", "lens", "looks", "placed"]
                        .iter()
                        .any(|part| shot.get(*part).is_some_and(|v| !v.is_null()));
                }
                true
            });
        }
        Backup {
            format: FORMAT.into(),
            version: VERSION,
            viewer: aurora_version::version().to_string(),
            created: crate::snapshot::local_stamp(),
            settings: value,
            layout,
            ..Backup::default()
        }
    }

    /// Adds the skin's and the accounts' files of the profile folder
    /// `config` (`settings::config_dir`). Returns what is there and could
    /// not be read, left out of the backup: an account's file, or the folder
    /// of the accounts.
    pub fn read_files(&mut self, config: &Path) -> Vec<PathBuf> {
        let skin = config.join("skins").join(SKIN);
        for name in SKIN_FILES {
            if let Ok(Some(text)) = read_text(&skin.join(name)) {
                self.skin.insert((*name).to_owned(), text);
            }
        }
        let folder = config.join("accounts");
        let accounts = match std::fs::read_dir(&folder) {
            Ok(accounts) => accounts,
            Err(e) if e.kind() == ErrorKind::NotFound => return Vec::new(),
            Err(e) => {
                log::warn!("settings backup: {} could not be read, left out ({e})", folder.display());
                return vec![folder];
            }
        };
        let mut unread = Vec::new();
        for entry in accounts {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    log::warn!("settings backup: an account could not be listed, left out ({e})");
                    unread.push(folder.clone());
                    continue;
                }
            };
            let Some(id) = entry.file_name().to_str().and_then(|name| Uuid::parse_str(name).ok()) else {
                continue;
            };
            let folder = entry.path();
            let names = match std::fs::read_dir(&folder) {
                Ok(names) => names,
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => continue,
                Err(e) => {
                    log::warn!("settings backup: {} could not be read, left out ({e})", folder.display());
                    unread.push(folder);
                    continue;
                }
            };
            let mut files = BTreeMap::new();
            for file in names {
                let name = match file {
                    Ok(file) => file.file_name().into_string(),
                    Err(e) => {
                        log::warn!("settings backup: a file of {id} could not be listed, left out ({e})");
                        unread.push(folder.clone());
                        continue;
                    }
                };
                let Some(name) = name.ok().filter(|name| is_account_file(name)) else {
                    continue;
                };
                let path = folder.join(&name);
                let text = if crate::snapshot::kept_lights::is_file(&name) {
                    read_lights(&path)
                } else {
                    read_text(&path)
                };
                match text {
                    Ok(Some(text)) => {
                        files.insert(name, text);
                    }
                    Ok(None) => {}
                    Err(_) => unread.push(path),
                }
            }
            if !files.is_empty() {
                self.accounts.insert(id, files);
            }
        }
        unread
    }

    /// The text of the account `id`'s file `name` (`ACCOUNT_FILES`), over what
    /// `read_files` found: one whose last write did not reach the disk.
    pub fn put_account_file(&mut self, id: Uuid, name: &str, text: String) {
        self.accounts.entry(id).or_default().insert(name.to_owned(), text);
    }

    pub fn to_bytes(&self) -> serde_json::Result<Vec<u8>> {
        serde_json::to_vec_pretty(self)
    }

    /// A backup file read back; `None` (logged) when it is not one.
    pub fn parse(bytes: &[u8]) -> Option<Backup> {
        let backup = match serde_json::from_slice::<Backup>(bytes) {
            Ok(backup) => backup,
            Err(e) => {
                log::warn!("settings backup: not readable ({e})");
                return None;
            }
        };
        if backup.format != FORMAT {
            log::warn!("settings backup: not a backup of Aurora's settings");
            return None;
        }
        if backup.version > VERSION {
            // read what this build knows of it, as the settings themselves
            log::info!(
                "settings backup: written by a newer Aurora ({}), read as version {VERSION}",
                backup.viewer
            );
        }
        Some(backup)
    }

    /// The parts the file holds.
    pub fn parts(&self) -> Parts {
        Parts {
            settings: self.settings.is_some(),
            layout: self.layout.is_some(),
            skin: !self.skin.is_empty(),
            accounts: !self.accounts.is_empty(),
        }
    }

    /// The version of the viewer that wrote it.
    pub fn viewer(&self) -> &str {
        &self.viewer
    }

    pub fn accounts(&self) -> impl Iterator<Item = &Uuid> {
        self.accounts.keys()
    }

    /// When it was written, `YYYY-MM-DD HH:MM`.
    pub fn created(&self) -> String {
        let c = &self.created;
        match (c.get(..10), c.get(11..13), c.get(13..15)) {
            (Some(date), Some(h), Some(m)) => format!("{date} {h}:{m}"),
            _ => c.clone(),
        }
    }

    /// The backup's settings, migrated and bounded as a settings file, with
    /// this PC's login, window, folders and devices; `None` when they are
    /// not readable.
    pub fn settings(&self, current: &Settings) -> Option<Settings> {
        let read = crate::tolerant::from_value::<Settings>(self.settings.clone()?, "settings backup")?;
        let mut restored = read.value.sanitized();
        restored.keep_this_pc(current);
        Some(restored)
    }

    /// The backup's settings in the place of `current`; false, and nothing
    /// changed, when they are not readable. This PC's own values stay held
    /// for the test variables of this launch (test_hold.rs).
    pub fn restore_settings(&self, current: &mut Settings) -> bool {
        let mut read = false;
        current.choose(|s| {
            if let Some(restored) = self.settings(s) {
                *s = restored;
                read = true;
            }
        });
        read
    }

    pub fn layout(&self) -> Option<&str> {
        self.layout.as_deref()
    }

    /// Writes the skin's files into the profile folder `config`; the skin
    /// reloads them on its own (`Skin::maybe_reload`).
    pub fn write_skin(&self, config: &Path) -> std::io::Result<()> {
        let dir = config.join("skins").join(SKIN);
        std::fs::create_dir_all(&dir)?;
        for (name, text) in known(&self.skin, SKIN_FILES) {
            crate::atomic_file::write(&dir.join(name), text.as_bytes())?;
        }
        Ok(())
    }

    /// Writes the accounts' files into the profile folder `config`, but for
    /// the account logged in (`skip`), whose files the session holds and
    /// saves over; how many accounts were written. The block notes go
    /// through `notes` (the account, the file, its text): the viewer may
    /// still have some of its own to write there (`block_notes::ForRestore`).
    /// Notes not written do not hold back the other files: the error comes
    /// once those are.
    pub fn write_accounts(
        &self,
        config: &Path,
        skip: Option<Uuid>,
        notes: &dyn Fn(Uuid, PathBuf, &str) -> std::io::Result<()>,
    ) -> std::io::Result<usize> {
        let mut written = 0;
        let mut notes_error = None;
        for (id, files) in self.accounts.iter().filter(|(id, _)| Some(**id) != skip) {
            let dir = config.join("accounts").join(id.to_string());
            std::fs::create_dir_all(&dir)?;
            for (name, text) in files.iter().filter(|(name, _)| is_account_file(name)) {
                let path = dir.join(name);
                if name == crate::world::block_notes::FILE {
                    if let Err(e) = notes(*id, path, text) {
                        log::warn!("settings backup: the block notes of {id} not restored ({e})");
                        notes_error.get_or_insert(e);
                    }
                } else if crate::snapshot::kept_lights::is_file(name) {
                    crate::snapshot::kept_lights::write_restored(&path, text.as_bytes())?;
                } else {
                    crate::atomic_file::write(&path, text.as_bytes())?;
                }
            }
            written += 1;
        }
        notes_error.map_or(Ok(written), Err)
    }
}

/// The files of a backup whose name is one of `names`.
fn known<'a>(files: &'a BTreeMap<String, String>, names: &'a [&str]) -> impl Iterator<Item = (&'a str, &'a String)> {
    names.iter().filter_map(|name| Some((*name, files.get(*name)?)))
}

/// A text file; nothing when there is none, an error (logged) when it is
/// there and does not read as text.
fn read_text(path: &Path) -> std::io::Result<Option<String>> {
    text_of(path, std::fs::read(path))
}

/// The same for the studio lights kept on: their last state, on the disk or
/// still owed to it.
fn read_lights(path: &Path) -> std::io::Result<Option<String>> {
    match crate::snapshot::kept_lights::read_for_backup(path) {
        Some(bytes) => text_of(path, Ok(bytes)),
        // it does not say why
        None => read_text(path),
    }
}

/// The text of the file at `path`, from what reading it gave.
fn text_of(path: &Path, read: std::io::Result<Vec<u8>>) -> std::io::Result<Option<String>> {
    let text = match read {
        Ok(bytes) => String::from_utf8(bytes).map_err(|e| std::io::Error::new(ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => Err(e),
    };
    text.map(Some)
        .inspect_err(|e| log::warn!("settings backup: {} could not be read, left out ({e})", path.display()))
}

impl Settings {
    /// Takes this PC's values of what a backup leaves out (`THIS_PC`), and
    /// gives the account logged in its own height options from the backup.
    fn keep_this_pc(&mut self, current: &Settings) {
        self.username = current.username.clone();
        self.remember_username = current.remember_username;
        self.proxy = current.proxy.clone();
        self.last_login = current.last_login.clone();
        self.remember_password = current.remember_password;
        self.grid = current.grid.clone();
        self.custom_login_uri = current.custom_login_uri.clone();
        self.start_location = current.start_location.clone();
        self.start_region = current.start_region.clone();
        self.window_width = current.window_width;
        self.window_height = current.window_height;
        self.window_x = current.window_x;
        self.window_y = current.window_y;
        self.window_display = current.window_display.clone();
        self.outside_window_placements = current.outside_window_placements.clone();
        self.window_maximized = current.window_maximized;
        self.cache_location = current.cache_location.clone();
        self.chat_log_location = current.chat_log_location.clone();
        self.log_legacy_layout = current.log_legacy_layout;
        self.chat_log_accounts = current.chat_log_accounts.clone();
        self.chat_log_legacy_default = current.chat_log_legacy_default.clone();
        self.custom_language_file = current.custom_language_file.clone();
        self.audio.output_device = current.audio.output_device.clone();
        self.audio.voice_output_device = current.audio.voice_output_device.clone();
        self.audio.input_device = current.audio.input_device.clone();
        self.gifs.giphy_key = current.gifs.giphy_key.clone();
        self.gifs.klipy_key = current.gifs.klipy_key.clone();
        self.gifs.customer_id = current.gifs.customer_id.clone();
        self.mfa_hash = current.mfa_hash.clone();
        self.mfa_hash_for = current.mfa_hash_for.clone();
        self.debug = current.debug;
        // a newer build's own values are not the backup's to drop
        self.newer_file = current.newer_file.clone();
        if let Some(account) = current.hover_height_account {
            self.select_hover_account(account);
        }
        // the backup's settings hold the shared responses; the account logged
        // in keeps the ones it has now, which those settings do not hold
        if let Some((file, account)) = current.autoresponse_binding() {
            let shared = self.autoresponse_shared_part();
            self.bind_autoresponse(file, shared, account);
        }
        // the backup's bars are the ones in place from now on, and the
        // account logged in keeps its file, which takes them
        self.interface_account = current.interface_account.clone();
        self.chat_log_account = current.chat_log_account.clone();
        self.remember_chat_log_account();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #3239: the demo's scripted cache folder (AURORA_DEMO_CACHE_MOVE) is
    /// never written, even once the settings were replaced by a backup
    /// restored, Debug Settings or Reset everything, which carry the
    /// current folder over without anything of the demo.
    #[test]
    fn a_scripted_demo_cache_folder_is_never_saved_after_a_restore() {
        let hold = crate::cache_location::ScriptedHold::new("/tmp/demo-chosen", "/the/folder/of/the/file");
        let current = Settings {
            cache_location: hold.scripted.clone(),
            ..Settings::default()
        };
        let backup = Backup::new(&Settings::default(), None);
        let restored = backup.settings(&current).expect("backup settings");
        assert_eq!(restored.cache_location, hold.scripted, "the restore keeps this PC's folder");
        let dir = scratch();
        let path = dir.join("settings.json");
        restored.to_saved_holding(Some(&hold)).write_saved(&path);
        assert_eq!(
            Settings::load_from(&path).cache_location,
            hold.stored,
            "the file keeps its own folder"
        );
        // Reset everything keeps the scripted choice, so the file keeps its
        // own folder, not the default one
        let mut reset = restored.clone();
        reset.reset_keeping_account_holding(Some(&hold));
        assert_eq!(reset.cache_location, hold.scripted);
        reset.to_saved_holding(Some(&hold)).write_saved(&path);
        assert_eq!(Settings::load_from(&path).cache_location, hold.stored);
        // a folder chosen by hand is saved, and reset to the default one
        reset.cache_location = "/picked/by/hand".into();
        reset.to_saved_holding(Some(&hold)).write_saved(&path);
        assert_eq!(Settings::load_from(&path).cache_location, "/picked/by/hand");
        reset.reset_keeping_account_holding(Some(&hold));
        assert_eq!(reset.cache_location, "");
        reset.to_saved_holding(Some(&hold)).write_saved(&path);
        assert_eq!(Settings::load_from(&path).cache_location, "");
        // the scripted folder itself picked by hand is the user's choice:
        // saved, and reset to the default one like any other
        hold.picked(&hold.scripted, true);
        reset.cache_location = hold.scripted.clone();
        reset.to_saved_holding(Some(&hold)).write_saved(&path);
        assert_eq!(Settings::load_from(&path).cache_location, hold.scripted);
        reset.reset_keeping_account_holding(Some(&hold));
        assert_eq!(reset.cache_location, "");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn scratch() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-settings-backup-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Settings whose login, window, folders and devices are this PC's.
    fn this_pc() -> Settings {
        let mut s = Settings {
            username: "someone".into(),
            remember_username: true,
            remember_password: true,
            grid: crate::settings::GridChoice::Custom,
            custom_login_uri: "http://grid.test/".into(),
            start_location: "last".into(),
            start_region: "Somewhere".into(),
            window_width: 1234,
            window_height: 777,
            window_x: Some(12),
            window_y: Some(34),
            window_maximized: true,
            cache_location: "D:\\cache".into(),
            chat_log_location: "D:\\logs".into(),
            ..Settings::default()
        };
        s.proxy.socks_enabled = true;
        s.proxy.socks_host = "proxy.of.this.pc.test".into();
        s.proxy.web_host = "proxy.test".into();
        s.select_chat_log_account("agni", Uuid::from_u128(1));
        s.select_chat_log_account("agni", Uuid::from_u128(2));
        s.chat_log_location = "D:\\logs-second".into();
        s.select_chat_log_account("agni", Uuid::from_u128(1));
        s.window_display = Some(crate::window_display::SavedDisplay {
            name: Some("monitor-of-this-pc".into()),
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
            scale_milli: 1000,
        });
        s.outside_window_placements.insert(
            egui::Id::unique("conversations").value(),
            crate::window_display::SavedWindowPlacement {
                position: Some((-1820, 80)),
                display: Some(crate::window_display::SavedDisplay {
                    name: Some("detached-monitor-of-this-pc".into()),
                    x: -1920,
                    y: 0,
                    width: 1920,
                    height: 1080,
                    scale_milli: 1000,
                }),
            },
        );
        s.audio.output_device = "Speakers".into();
        s.audio.voice_output_device = "Headset".into();
        s.audio.input_device = "Microphone".into();
        s.gifs.giphy_key = "giphy-key-of-this-pc".into();
        s.gifs.klipy_key = "klipy-key-of-this-pc".into();
        s.gifs.customer_id = "id-of-this-pc".into();
        s
    }

    #[test]
    fn a_backup_holds_nothing_of_the_login_nor_of_this_pc() {
        let backup = Backup::new(&this_pc(), None);
        let text = String::from_utf8(backup.to_bytes().unwrap()).unwrap();
        for value in [
            "someone",
            "grid.test",
            "Somewhere",
            "monitor-of-this-pc",
            "detached-monitor-of-this-pc",
            "D:\\\\cache",
            "D:\\\\logs",
            "D:\\\\logs-second",
            "Speakers",
            "Headset",
            "Microphone",
            "giphy-key-of-this-pc",
            "klipy-key-of-this-pc",
            "id-of-this-pc",
        ] {
            assert!(!text.contains(value), "{value} written in the backup");
        }
        let settings = backup.settings.as_ref().unwrap();
        for key in THIS_PC {
            assert!(settings.get(*key).is_none(), "{key} written in the backup");
        }
        for (section, keys) in THIS_PC_NESTED {
            for key in *keys {
                assert!(settings[section].get(*key).is_none(), "{section}.{key} written in the backup");
            }
        }
    }

    #[test]
    fn every_key_left_out_is_a_setting() {
        // a renamed setting would quietly go into the backups again
        let saved = serde_json::to_value(this_pc().to_saved()).unwrap();
        for key in THIS_PC {
            assert!(saved.get(*key).is_some(), "{key} is not a setting");
        }
        for (section, keys) in THIS_PC_NESTED {
            for key in *keys {
                assert!(saved[section].get(*key).is_some(), "{section}.{key} is not a setting");
            }
        }
    }

    #[test]
    fn a_restore_takes_the_backup_and_keeps_this_pc() {
        let mut other = Settings::default();
        other.draw_distance = 256.0;
        other.vsync = !other.vsync;
        other.colors.chat_direct = [1, 2, 3, 255];
        other.window_width = 640;
        other.audio.output_device = "Elsewhere".into();
        other.audio.voice_output_device = "Other headset".into();
        other.gifs.giphy_key = "giphy-key-elsewhere".into();
        other.gifs.rating = crate::gif_search::Rating::Strict;
        let backup = Backup::parse(&Backup::new(&other, Some("layout".into())).to_bytes().unwrap()).unwrap();
        let current = this_pc();
        let restored = backup.settings(&current).unwrap();
        assert_eq!(restored.draw_distance, 256.0);
        assert_eq!(restored.vsync, other.vsync);
        assert_eq!(restored.colors.chat_direct, [1, 2, 3, 255]);
        // the rest of the GIF settings are the backup's
        assert_eq!(restored.gifs.rating, other.gifs.rating);
        let (restored, current) = (serde_json::to_value(&restored).unwrap(), serde_json::to_value(&current).unwrap());
        for key in THIS_PC {
            assert_eq!(restored[key], current[key], "{key} not kept");
        }
        for (section, keys) in THIS_PC_NESTED {
            for key in *keys {
                assert_eq!(restored[section][key], current[section][key], "{section}.{key} not kept");
            }
        }
        assert_eq!(backup.layout(), Some("layout"));
    }

    #[test]
    fn a_restore_gives_the_account_logged_in_its_saved_heights() {
        let account = Uuid::from_u128(7);
        let mut saved = Settings::default();
        saved.select_hover_account(account);
        saved.auto_hover_height = true;
        saved.auto_hover_offset = -0.12;
        let backup = Backup::new(&saved, None);
        let mut current = Settings::default();
        current.select_hover_account(account);
        let restored = backup.settings(&current).unwrap();
        assert_eq!(restored.hover_height_account, Some(account));
        assert!(restored.auto_hover_height);
        assert_eq!(restored.auto_hover_offset, -0.12);
    }

    #[test]
    fn a_restore_keeps_this_pcs_chat_log_accounts_and_ignores_backups() {
        let (account_a, account_b, account_c) = (Uuid::from_u128(10), Uuid::from_u128(20), Uuid::from_u128(30));
        let mut other = Settings::default();
        other.select_chat_log_account("agni", account_c);
        other.chat_log_location = "X:\\elsewhere".into();
        let backup = Backup::parse(&Backup::new(&other, None).to_bytes().unwrap()).unwrap();

        let mut current = Settings::default();
        current.select_chat_log_account("agni", account_b);
        current.chat_log_location = "D:\\logs-b".into();
        current.select_chat_log_account("agni", account_a);
        current.chat_log_location = "D:\\logs-a".into();

        let mut restored = backup.settings(&current).unwrap();
        assert_eq!(
            restored.chat_log_account,
            Some(crate::settings::chat_log::account_key("agni", account_a))
        );
        assert_eq!(restored.chat_log_location, "D:\\logs-a");

        restored.select_chat_log_account("agni", account_b);
        assert_eq!(restored.chat_log_location, "D:\\logs-b");

        restored.select_chat_log_account("agni", account_c);
        assert!(restored.chat_log_location.is_empty());
    }

    #[test]
    fn another_json_file_is_not_a_backup() {
        assert!(Backup::parse(b"{\"draw_distance\": 128}").is_none());
        assert!(Backup::parse(b"not json").is_none());
        assert!(Backup::parse(&serde_json::to_vec(&Settings::default()).unwrap()).is_none());
    }

    #[test]
    fn a_newer_backup_is_read_for_what_this_build_knows() {
        let mut value = serde_json::to_value(Backup::new(&Settings::default(), None)).unwrap();
        value["version"] = 99.into();
        value["a_newer_part"] = "anything".into();
        value["settings"]["a_newer_setting"] = 1.into();
        let backup = Backup::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(backup.settings(&Settings::default()).is_some());
    }

    #[test]
    fn the_environments_saved_for_parcels_stay_out_of_settings_and_backups() {
        // they hold the asset ids of what was applied (`world/parcel_env.rs`)
        let asset = Uuid::from_u128(0x5E7_A55E7);
        let from = scratch();
        let dir = from.join("accounts").join(Uuid::from_u128(1).to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let name = crate::world::parcel_env::file_name("agni");
        assert!(!ACCOUNT_FILES.contains(&name.as_str()));
        std::fs::write(dir.join(&name), format!("[{{\"environment\":\"{{'sky_id':u{asset}}}\"}}]")).unwrap();
        let mut backup = Backup::new(&Settings::default(), None);
        backup.read_files(&from);
        let text = String::from_utf8(backup.to_bytes().unwrap()).unwrap();
        assert!(!text.contains(&asset.to_string()), "an asset id written in the backup");
        assert!(!text.contains("parcel_environments"), "the file named in the backup");
        let settings = serde_json::to_string(&Settings::default().to_saved()).unwrap();
        assert!(!settings.contains("parcel_environments"), "a settings key");
        let _ = std::fs::remove_dir_all(from);
    }

    /// The studio lights kept on are the account's, one file per grid: each
    /// goes in the backup and back, and no other name is taken for one.
    #[test]
    fn the_studio_lights_kept_on_go_with_the_account() {
        let (from, to) = (scratch(), scratch());
        let id = Uuid::from_u128(1);
        let folder = |root: &Path| root.join("accounts").join(id.to_string());
        std::fs::create_dir_all(folder(&from)).unwrap();
        let grids = ["agni", "custom_example_org"].map(crate::snapshot::kept_lights::file_name);
        for name in &grids {
            std::fs::write(folder(&from).join(name), format!("{{\"lights\":[],\"of\":\"{name}\"}}")).unwrap();
        }
        std::fs::write(folder(&from).join("studio_lights-agni.newer-backup.json"), "{}").unwrap();
        let mut backup = Backup::new(&Settings::default(), None);
        assert!(backup.read_files(&from).is_empty());
        assert_eq!(backup.accounts[&id].keys().collect::<Vec<_>>(), grids.iter().collect::<Vec<_>>());
        let elsewhere = "studio_lights-../../../settings.json";
        backup.accounts.get_mut(&id).unwrap().insert(elsewhere.into(), "{}".into());
        let notes = |_, path: PathBuf, text: &str| crate::atomic_file::write(&path, text.as_bytes());
        assert_eq!(backup.write_accounts(&to, None, &notes).unwrap(), 1);
        for name in &grids {
            assert!(std::fs::read_to_string(folder(&to).join(name)).unwrap().contains(name));
        }
        assert!(!to.join("settings.json").exists());
        assert_eq!(std::fs::read_dir(folder(&to)).unwrap().count(), grids.len());
        for dir in [from, to] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_camera_presets_environment_stays_out_of_backups() {
        let asset = Uuid::from_u128(0x5E7_A55E7);
        let shot = |environment: Option<String>| crate::camera::CameraShot {
            light: Some(crate::camera::presets::Light {
                environment,
                time_of_day: 2,
            }),
            ..crate::camera::CameraShot::at_avatar("Window seat".into(), [0.0; 3], [0.0; 3])
        };
        let settings = Settings {
            camera_shots: vec![
                shot(Some(format!("{{'sky_id':u{asset}}}"))),
                shot(None),
                // the light alone: nothing left of it
                crate::camera::CameraShot {
                    anchor: None,
                    ..shot(Some(format!("{{'sky_id':u{asset}}}")))
                },
            ],
            ..Default::default()
        };
        let backup = Backup::new(&settings, None);
        let text = String::from_utf8(backup.to_bytes().unwrap()).unwrap();
        assert!(!text.contains(&asset.to_string()), "an asset id written in the backup");
        let back = backup.settings(&Settings::default()).expect("settings");
        assert_eq!(back.camera_shots.len(), 2, "the presets themselves are kept");
        assert_eq!(back.camera_shots[0].light, None);
        assert_eq!(back.camera_shots[1].light, settings.camera_shots[1].light);
    }

    #[test]
    fn files_go_back_where_they_came_from_and_nowhere_else() {
        let (from, to) = (scratch(), scratch());
        let (first, second) = (Uuid::from_u128(1), Uuid::from_u128(2));
        std::fs::create_dir_all(from.join("skins/aurora")).unwrap();
        std::fs::write(from.join("skins/aurora/theme.json"), "{\"violet\":\"#123456\"}").unwrap();
        for id in [first, second] {
            let dir = from.join("accounts").join(id.to_string());
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(crate::world::contact_sets::CONTACT_SETS_FILE), format!("sets of {id}")).unwrap();
            // a transcript is not a preference
            std::fs::write(dir.join("notification_history.json"), "[]").unwrap();
        }
        // a folder that is not an account
        std::fs::create_dir_all(from.join("accounts/not-an-account")).unwrap();
        std::fs::write(from.join("accounts/not-an-account/hud_scales.json"), "{}").unwrap();
        let mut backup = Backup::new(&Settings::default(), None);
        backup.read_files(&from);
        assert_eq!(backup.accounts().count(), 2);
        let mut backup = Backup::parse(&backup.to_bytes().unwrap()).unwrap();
        // names in the file are never paths
        backup.skin.insert("../escape.json".into(), "x".into());
        if let Some(files) = backup.accounts.get_mut(&first) {
            files.insert("..\\..\\escape.txt".into(), "x".into());
        }
        backup.write_skin(&to).unwrap();
        // the account logged in keeps its own files
        let notes = |_, path: PathBuf, text: &str| crate::atomic_file::write(&path, text.as_bytes());
        assert_eq!(backup.write_accounts(&to, Some(second), &notes).unwrap(), 1);
        assert_eq!(
            std::fs::read_to_string(to.join("skins/aurora/theme.json")).unwrap(),
            "{\"violet\":\"#123456\"}"
        );
        let first_dir = to.join("accounts").join(first.to_string());
        assert_eq!(
            std::fs::read_to_string(first_dir.join(crate::world::contact_sets::CONTACT_SETS_FILE)).unwrap(),
            format!("sets of {first}")
        );
        assert!(!first_dir.join("notification_history.json").exists());
        assert!(!to.join("accounts").join(second.to_string()).exists());
        assert!(!to.join("skins/escape.json").exists() && !to.join("escape.txt").exists());
        let _ = std::fs::remove_dir_all(from);
        let _ = std::fs::remove_dir_all(to);
    }

    #[test]
    fn notes_not_written_leave_the_other_files_restored() {
        let to = scratch();
        let mut backup = Backup::default();
        let accounts = [Uuid::from_u128(1), Uuid::from_u128(2)];
        for id in accounts {
            for name in ACCOUNT_FILES {
                backup.put_account_file(id, name, format!("{name} of {id}"));
            }
        }
        let refused = |_: Uuid, _: PathBuf, _: &str| -> std::io::Result<()> { Err(ErrorKind::TimedOut.into()) };
        let error = backup.write_accounts(&to, None, &refused).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::TimedOut, "the restore is not said complete");
        for id in accounts {
            for name in ACCOUNT_FILES.iter().filter(|name| **name != crate::world::block_notes::FILE) {
                let path = to.join("accounts").join(id.to_string()).join(name);
                assert_eq!(std::fs::read_to_string(path).unwrap(), format!("{name} of {id}"));
            }
        }
        let _ = std::fs::remove_dir_all(to);
    }

    #[test]
    fn the_creation_time_reads_as_a_date_and_an_hour() {
        let backup = Backup {
            created: "2026-10-22_143005".into(),
            ..Backup::default()
        };
        assert_eq!(backup.created(), "2026-10-22 14:30");
    }
}
