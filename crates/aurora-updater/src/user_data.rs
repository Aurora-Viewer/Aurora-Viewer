// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llappviewer.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Maintenance happens after the old process exits. Backups live beside each
//! data path, so portable installations and profiles may be on different disks.
//! Selective settings reset follows llappviewer.cpp's startup purge (Firestorm,
//! originally LGPL 2.1): preserve unrelated profile files. Release thresholds
//! and recoverable backups are Aurora's explicit publication policy.

use crate::{
    Maintenance,
    install::{plain_dir, validate_tree},
};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};

struct Entry {
    original: PathBuf,
    /// The backup, or for a deferred clear the marker that asks for it.
    saved: PathBuf,
    directory: bool,
    existed: bool,
    /// The cache could not be set aside: the new viewer clears it at its
    /// start ([`clear_deferred_cache`]), and a rollback only drops the marker.
    deferred: bool,
}

/// How long a held cache gets to be let go of after the old viewer exits:
/// the browser plugin's processes outlive it for a few seconds, and an
/// antivirus scans the files it just wrote. Windows refuses to rename a
/// folder while any file in it is open.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(6);

/// Next to the cache, asks the new viewer to clear it at its start.
fn pending_marker(cache: &Path) -> Option<PathBuf> {
    let name = cache.file_name()?.to_string_lossy();
    Some(cache.with_file_name(format!("{name}.aurora-clear-pending")))
}

/// What a deferred clear renames the cache to, deleted in the background.
const CLEARED: &str = ".aurora-cleared-";

fn rename_patiently(from: &Path, to: &Path, patience: std::time::Duration) -> std::io::Result<()> {
    let start = std::time::Instant::now();
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if start.elapsed() >= patience => return Err(e),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(250)),
        }
    }
}

pub(crate) struct Backup {
    entries: Vec<Entry>,
}

fn paths(install: &Path) -> Result<(PathBuf, PathBuf)> {
    if let Some(root) = std::env::var_os("AURORA_UPDATE_TEST_ROOT") {
        let root = PathBuf::from(root).canonicalize()?;
        ensure!(root.join("install") == install, "test data outside isolated installation");
        let marker: serde_json::Value = serde_json::from_slice(&fs::read(root.join("aurora-update-test.json"))?)?;
        ensure!(marker["schema"].as_u64() == Some(1), "invalid test data marker");
        crate::feed::Source::local(marker["feed"].as_str().context("test feed")?)?;
        return Ok((root.join("cache"), root.join("profile/settings.json")));
    }
    let dirs = directories::ProjectDirs::from("org", "Aurora", "AuroraViewer").context("user data directories unavailable")?;
    Ok((dirs.cache_dir().into(), dirs.config_dir().join("settings.json")))
}

fn validate(path: &Path, directory: bool) -> Result<()> {
    if directory {
        validate_tree(path)
    } else {
        let metadata = fs::symlink_metadata(path)?;
        ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "settings is not a regular file"
        );
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(metadata.file_attributes() & 0x400 == 0, "settings is a reparse point");
        }
        Ok(())
    }
}

impl Backup {
    pub(crate) fn prepare(install: &Path, token: &str, maintenance: Maintenance) -> Result<Self> {
        let (cache, settings) = paths(install)?;
        Self::from_paths(&cache, &settings, token, maintenance, PATIENCE)
    }

    fn from_paths(cache: &Path, settings: &Path, token: &str, maintenance: Maintenance, patience: std::time::Duration) -> Result<Self> {
        ensure!(uuid::Uuid::parse_str(token).is_ok(), "invalid data backup token");
        let mut backup = Self { entries: Vec::new() };
        for (original, requested, directory) in [
            (cache, maintenance.clear_cache, true),
            (settings, maintenance.reset_settings, false),
        ] {
            if !requested {
                continue;
            }
            let existed = original.try_exists()?;
            // Resolve the parent, keeping the final component un-followed. A
            // junction in the data itself is rejected below before any rename.
            let parent = original.parent().context("data parent")?;
            fs::create_dir_all(parent)?;
            let parent = parent.canonicalize()?;
            plain_dir(&parent)?;
            let name = original.file_name().context("data name")?;
            let original = parent.join(name);
            let saved = parent.join(format!("{}.aurora-before-update-{token}", name.to_string_lossy()));
            ensure!(!saved.try_exists()?, "data backup already exists");
            let moved = if existed {
                validate(&original, directory)
                    .and_then(|()| rename_patiently(&original, &saved, patience).map_err(Into::into))
                    .context("cannot back up user data")
            } else {
                Ok(())
            };
            match moved {
                Ok(()) => backup.entries.push(Entry {
                    original,
                    saved,
                    directory,
                    existed,
                    deferred: false,
                }),
                // A cache that cannot be set aside never stops the update
                // (only data the viewer downloads again): the new viewer
                // clears it at its start, once whatever held it let go.
                Err(e) if directory => {
                    let marker = pending_marker(&original).context("cache marker")?;
                    fs::write(&marker, token).context("cannot defer the cache clear")?;
                    log::warn!("update: cache cleared at the new viewer's start instead ({e:#})");
                    backup.entries.push(Entry {
                        original,
                        saved: marker,
                        directory,
                        existed,
                        deferred: true,
                    });
                }
                Err(e) => return Err(e),
            }
        }
        Ok(backup)
    }

    pub(crate) fn commit(&mut self) {
        for entry in self.entries.drain(..) {
            // a deferred clear's marker stays for the new viewer
            if !entry.existed || entry.deferred {
                continue;
            }
            if let Err(e) = validate(&entry.saved, entry.directory).and_then(|()| {
                if entry.directory {
                    fs::remove_dir_all(&entry.saved)
                } else {
                    fs::remove_file(&entry.saved)
                }
                .map_err(Into::into)
            }) {
                // The new viewer is running: retain the recoverable backup,
                // never turn a cleanup failure into an installation rollback.
                log::warn!("update user data backup cleanup: {e:#}");
            }
        }
    }

    fn restore(&mut self) -> Result<()> {
        let mut failures = Vec::new();
        for entry in self.entries.drain(..).rev() {
            let result = (|| -> Result<()> {
                if entry.deferred {
                    // the cache was never moved: the old viewer keeps it
                    return match fs::remove_file(&entry.saved) {
                        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                        _ => Ok(()),
                    };
                }
                if entry.existed {
                    validate(&entry.saved, entry.directory)?;
                }
                if entry.original.try_exists()? {
                    validate(&entry.original, entry.directory)?;
                    if entry.directory {
                        fs::remove_dir_all(&entry.original)?;
                    } else {
                        fs::remove_file(&entry.original)?;
                    }
                }
                if entry.existed {
                    fs::rename(&entry.saved, &entry.original)?;
                }
                Ok(())
            })();
            if let Err(e) = result {
                failures.push(format!("{e:#}"));
            }
        }
        ensure!(failures.is_empty(), "user data restoration: {}", failures.join("; "));
        Ok(())
    }
}

impl Drop for Backup {
    fn drop(&mut self) {
        if let Err(e) = self.restore() {
            log::error!("update retained user data backup after restoration failure: {e:#}");
        }
    }
}

/// The cache clear an update could not do (`Backup::from_paths`), at the
/// start of the viewer it installed, before anything opens the cache: the
/// folder is renamed at once and deleted in the background. Still held, it
/// is tried again at the next start.
pub fn clear_deferred_cache() {
    let result = (|| -> Result<()> {
        let exe = std::env::current_exe()?.canonicalize()?;
        let (cache, _) = paths(exe.parent().context("installation")?)?;
        clear_deferred_at(&cache)
    })();
    if let Err(e) = result {
        log::warn!("update: the cache clear asked by the update waits for the next start: {e:#}");
    }
}

fn clear_deferred_at(cache: &Path) -> Result<()> {
    let marker = pending_marker(cache).context("cache marker")?;
    let parent = cache.parent().context("cache parent")?.to_path_buf();
    let name = cache.file_name().context("cache name")?.to_string_lossy().into_owned();
    if marker.try_exists()? {
        if cache.try_exists()? {
            let aside = parent.join(format!("{name}{CLEARED}{}", uuid::Uuid::new_v4()));
            fs::rename(cache, &aside).context("cache still in use")?;
        }
        fs::remove_file(&marker)?;
        log::info!("update: cache cleared, as the update asked");
    }
    // the folders set aside, this time or by a run cut short since
    let prefix = format!("{name}{CLEARED}");
    let old: Vec<PathBuf> = fs::read_dir(&parent)?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .map(|e| e.path())
        .collect();
    if !old.is_empty() {
        // `remove_dir_all` deletes a link inside, never what it leads to
        let _ = std::thread::Builder::new().name("aurora-cache-cleared".into()).spawn(move || {
            for dir in old {
                if let Err(e) = fs::remove_dir_all(&dir) {
                    log::warn!("update: an old cache is left for the next start ({e})");
                }
            }
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No wait for a held cache: the tests hold theirs on purpose.
    fn now(cache: &Path, settings: &Path, token: &str, maintenance: Maintenance) -> Result<Backup> {
        Backup::from_paths(cache, settings, token, maintenance, std::time::Duration::ZERO)
    }

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("aurora-data-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&path).expect("fixture");
            Self(path)
        }
        fn paths(&self) -> (PathBuf, PathBuf) {
            let cache = self.0.join("cache");
            let profile = self.0.join("profile");
            fs::create_dir(&cache).expect("cache");
            fs::create_dir(&profile).expect("profile");
            fs::write(cache.join("old-texture"), b"cache").expect("fixture");
            fs::write(profile.join("settings.json"), b"old settings").expect("fixture");
            fs::write(profile.join("contacts.json"), b"contacts").expect("fixture");
            (cache, profile.join("settings.json"))
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn successful_update_applies_each_choice_and_preserves_other_profile_files() {
        for clear_cache in [false, true] {
            for reset_settings in [false, true] {
                let tmp = Temp::new();
                let (cache, settings) = tmp.paths();
                let mut backup = now(
                    &cache,
                    &settings,
                    &uuid::Uuid::new_v4().to_string(),
                    Maintenance {
                        clear_cache,
                        reset_settings,
                    },
                )
                .expect("backup");
                assert_eq!(cache.exists(), !clear_cache);
                assert_eq!(settings.exists(), !reset_settings);
                assert_eq!(fs::read(settings.with_file_name("contacts.json")).expect("contacts"), b"contacts");
                backup.commit();
                assert!(
                    !fs::read_dir(&tmp.0)
                        .expect("root")
                        .any(|e| e.expect("entry").file_name().to_string_lossy().contains("aurora-before"))
                );
                assert!(
                    !fs::read_dir(settings.parent().expect("profile")).expect("profile").any(|e| e
                        .expect("entry")
                        .file_name()
                        .to_string_lossy()
                        .contains("aurora-before"))
                );
            }
        }
    }

    #[test]
    fn failed_start_restores_cache_and_settings_even_after_new_viewer_writes() {
        let tmp = Temp::new();
        let (cache, settings) = tmp.paths();
        let backup = now(
            &cache,
            &settings,
            &uuid::Uuid::new_v4().to_string(),
            Maintenance {
                clear_cache: true,
                reset_settings: true,
            },
        )
        .expect("backup");
        fs::create_dir(&cache).expect("new cache");
        fs::write(cache.join("new-texture"), b"new").expect("new cache");
        fs::write(&settings, b"new settings").expect("new settings");
        drop(backup);
        assert_eq!(fs::read(cache.join("old-texture")).expect("restored cache"), b"cache");
        assert!(!cache.join("new-texture").exists());
        assert_eq!(fs::read(&settings).expect("restored settings"), b"old settings");
    }

    #[test]
    fn rollback_restores_absence_when_the_profile_had_no_cache_or_settings() {
        let tmp = Temp::new();
        let cache = tmp.0.join("cache");
        let settings = tmp.0.join("profile/settings.json");
        let backup = now(
            &cache,
            &settings,
            &uuid::Uuid::new_v4().to_string(),
            Maintenance {
                clear_cache: true,
                reset_settings: true,
            },
        )
        .expect("empty data backup");
        fs::create_dir(&cache).expect("new cache");
        fs::write(cache.join("new-texture"), b"new").expect("fixture");
        fs::write(&settings, b"new settings").expect("fixture");
        drop(backup);
        assert!(!cache.exists());
        assert!(!settings.exists());
    }

    /// Something keeps the cache from being set aside: a file open in it on
    /// Windows (the browser plugin, an antivirus), a link in it elsewhere.
    fn hold(cache: &Path) -> impl Sized {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(cache.join("old-texture"))
                .expect("held file")
        }
        #[cfg(not(windows))]
        {
            std::os::unix::fs::symlink(cache.join("old-texture"), cache.join("link")).expect("link");
        }
    }

    #[test]
    fn a_held_cache_never_stops_the_update_and_is_cleared_at_the_new_start() {
        let tmp = Temp::new();
        let (cache, settings) = tmp.paths();
        let marker = pending_marker(&cache).expect("marker");
        let held = hold(&cache);
        let mut backup = now(
            &cache,
            &settings,
            &uuid::Uuid::new_v4().to_string(),
            Maintenance {
                clear_cache: true,
                reset_settings: true,
            },
        )
        .expect("the update goes on");
        assert!(marker.exists() && cache.join("old-texture").exists());
        assert!(!settings.exists(), "the settings reset is still done");
        backup.commit();
        assert!(marker.exists(), "the marker stays for the new viewer");
        drop(held);
        clear_deferred_at(&cache).expect("cleared at the start");
        assert!(!cache.exists() && !marker.exists());
    }

    #[test]
    fn a_rollback_keeps_the_held_cache_and_drops_the_marker() {
        let tmp = Temp::new();
        let (cache, settings) = tmp.paths();
        let marker = pending_marker(&cache).expect("marker");
        let held = hold(&cache);
        let backup = now(
            &cache,
            &settings,
            &uuid::Uuid::new_v4().to_string(),
            Maintenance {
                clear_cache: true,
                reset_settings: false,
            },
        )
        .expect("the update goes on");
        drop(backup);
        drop(held);
        assert!(!marker.exists());
        assert_eq!(fs::read(cache.join("old-texture")).expect("cache kept"), b"cache");
        clear_deferred_at(&cache).expect("nothing asked");
        assert!(cache.join("old-texture").exists());
    }

    #[test]
    fn partial_preparation_failure_restores_the_already_moved_cache() {
        let tmp = Temp::new();
        let (cache, settings) = tmp.paths();
        fs::remove_file(&settings).expect("fixture");
        fs::create_dir(&settings).expect("invalid settings");
        assert!(
            now(
                &cache,
                &settings,
                &uuid::Uuid::new_v4().to_string(),
                Maintenance {
                    clear_cache: true,
                    reset_settings: true
                }
            )
            .is_err()
        );
        assert!(cache.join("old-texture").exists());
        assert!(settings.is_dir());
    }
}
