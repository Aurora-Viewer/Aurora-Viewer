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
    Downgrade, Maintenance,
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
    /// Only the folder itself is checked ([`Aside::Downgrade`]).
    shallow: bool,
}

impl Entry {
    /// `path` (the data or its backup) is still what was set aside: a
    /// shallow entry's folder only, since a rename and `remove_dir_all`
    /// never follow a link inside it.
    fn check(&self, path: &Path) -> Result<()> {
        if self.shallow {
            plain_dir(path)
        } else {
            validate(path, self.directory)
        }
    }
}

/// How [`Backup::set_aside`] treats data it cannot move.
#[derive(Clone, Copy, PartialEq)]
enum Aside {
    /// An update: a link anywhere in the data refuses the move, and a cache
    /// that cannot be moved is cleared at the new viewer's start instead.
    Update,
    /// Going back to a stable version: the cache must be moved, since an
    /// older version may not clear it at its start; a link inside it (the
    /// browser's lock files after a crash) does not refuse the move.
    Downgrade,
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
    /// Going back to a stable version: the copy of the settings folder.
    config: Option<ConfigCopy>,
}

/// The folder a cache chosen in the preferences gets inside the chosen one
/// (the viewer's `cache_location::ROOT_NAME` is this one).
pub const CHOSEN_CACHE: &str = "AuroraViewerCache";

/// The cache a downgrade's plan names, once it is one the viewer made: its
/// default folder, or its own folder inside a chosen one. Anything else
/// would be another program's folder, never set aside.
fn downgrade_cache(planned: &Path, default: &Path) -> Result<PathBuf> {
    // the viewer and the helper may spell the default folder differently
    // (through a link, or one canonical and one not): the folder itself counts
    let same = |a: &Path, b: &Path| a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b);
    ensure!(
        planned.is_absolute() && (same(planned, default) || planned.file_name().is_some_and(|n| n == CHOSEN_CACHE)),
        "the cache to clear is not the viewer's"
    );
    Ok(planned.to_path_buf())
}

/// What a copy of the settings folder leaves out, at any depth: the
/// conversation transcripts and the photos (large, only ever added to, and
/// never rewritten in another form), and the key of the cache's encryption
/// (a secret kept in one place).
const NOT_COPIED: &[&str] = &["chat_logs", "chat_service", "photos", "cache.key"];

/// The name the last downgrade's copy of the settings folder keeps beside
/// it, until the next downgrade replaces it.
pub const BEFORE_DOWNGRADE: &str = ".aurora-before-downgrade";

/// The settings folder copied aside before going back to a stable version
/// (`Backup::for_downgrade`). A start that fails puts the beta's files back
/// over whatever the stable version wrote; a start that works keeps the copy
/// as `<folder>.aurora-before-downgrade`, the beta's settings as they were,
/// for the tester to put back by hand on joining the beta again. One copy is
/// kept: the next downgrade replaces it.
struct ConfigCopy {
    original: PathBuf,
    copy: PathBuf,
}

impl ConfigCopy {
    fn make(config: &Path, token: &str) -> Result<Self> {
        let parent = config.parent().context("settings folder parent")?.canonicalize()?;
        plain_dir(&parent)?;
        let name = config.file_name().context("settings folder name")?.to_string_lossy().into_owned();
        let original = parent.join(&name);
        plain_dir(&original)?;
        let copy = parent.join(format!("{name}{BEFORE_DOWNGRADE}-{token}"));
        ensure!(!copy.try_exists()?, "settings copy already exists");
        if let Err(e) = copy_tree(&original, &copy) {
            if copy.try_exists().unwrap_or(false) {
                let _ = fs::remove_dir_all(&copy);
            }
            return Err(e.context("cannot copy the settings folder aside"));
        }
        Ok(Self { original, copy })
    }

    /// The stable version started: the copy replaces the previous one.
    fn keep(self) {
        let name = self
            .original
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let kept = self.original.with_file_name(format!("{name}{BEFORE_DOWNGRADE}"));
        let result = (|| -> Result<()> {
            if kept.try_exists()? {
                plain_dir(&kept)?;
                fs::remove_dir_all(&kept)?;
            }
            fs::rename(&self.copy, &kept)?;
            Ok(())
        })();
        match result {
            Ok(()) => log::info!("update: the beta's settings are kept in {}", kept.display()),
            Err(e) => log::warn!("update: the beta's settings are kept in {} ({e:#})", self.copy.display()),
        }
    }

    /// The stable version did not start: the beta's files go back over what
    /// it wrote, and the copy goes. Files it added stay (the beta never had
    /// them). Kept when anything could not go back.
    fn restore(self) -> Result<()> {
        put_back(&self.copy, &self.original).with_context(|| format!("the beta's settings are kept in {}", self.copy.display()))?;
        fs::remove_dir_all(&self.copy).with_context(|| format!("the settings went back; their copy stays in {}", self.copy.display()))?;
        Ok(())
    }
}

/// Copies the folder `from` to the new folder `to` (see [`copy_entries`]).
/// Each folder of the copy is made readable by its owner alone, and takes
/// its source's permissions once it is filled (a read-only folder would
/// refuse its files): no folder of the copy is ever more open than its
/// source. It stays writable by its owner, to be replaced or removed later.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(to)?;
    }
    #[cfg(not(unix))]
    fs::create_dir(to)?;
    copy_entries(from, to)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(from)?.permissions().mode() | 0o700;
        fs::set_permissions(to, fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

/// Copies what is in the folder `from` into `to`, leaving out [`NOT_COPIED`]
/// and anything but folders and plain files: a link is neither followed nor
/// copied, so nothing outside the settings folder is read.
fn copy_entries(from: &Path, to: &Path) -> Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if NOT_COPIED.iter().any(|n| name == *n) {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &to.join(&name))?;
        } else if kind.is_file() {
            fs::copy(entry.path(), to.join(&name))?;
        } else {
            log::info!("update: {} is not copied aside (not a plain file)", entry.path().display());
        }
    }
    Ok(())
}

/// Copies every file of `copy` over the same path in `original`. A file
/// that cannot go back does not stop the others: all are tried, and the
/// ones that failed are named.
fn put_back(copy: &Path, original: &Path) -> Result<()> {
    let mut failures = Vec::new();
    put_back_into(copy, original, &mut failures);
    ensure!(failures.is_empty(), "not put back: {}", failures.join("; "));
    Ok(())
}

fn put_back_into(copy: &Path, original: &Path, failures: &mut Vec<String>) {
    let entries = fs::create_dir_all(original).and_then(|()| fs::read_dir(copy));
    let entries = match entries {
        Ok(entries) => entries,
        Err(e) => return failures.push(format!("{}: {e}", original.display())),
    };
    for entry in entries {
        let result = entry.and_then(|entry| {
            let target = original.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                put_back_into(&entry.path(), &target, failures);
                Ok(())
            } else {
                fs::copy(entry.path(), &target)
                    .map(drop)
                    .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", target.display())))
            }
        });
        if let Err(e) = result {
            failures.push(e.to_string());
        }
    }
}

/// `path` with every link in it resolved, itself absent or not: the cache
/// may not exist yet.
fn resolved(path: &Path) -> Result<PathBuf> {
    if let Ok(path) = path.canonicalize() {
        return Ok(path);
    }
    let parent = path.parent().context("data parent")?;
    let name = path.file_name().context("data name")?;
    Ok(resolved(parent)?.join(name))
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
    pub(crate) fn prepare(install: &Path, token: &str, maintenance: Maintenance, downgrade: Option<&Downgrade>) -> Result<Self> {
        let (cache, settings) = paths(install)?;
        match downgrade {
            None => Self::from_paths(&cache, &settings, token, maintenance, PATIENCE),
            Some(downgrade) => {
                let config = settings.parent().context("settings folder")?;
                Self::for_downgrade(&downgrade_cache(&downgrade.cache, &cache)?, config, token, PATIENCE)
            }
        }
    }

    fn from_paths(cache: &Path, settings: &Path, token: &str, maintenance: Maintenance, patience: std::time::Duration) -> Result<Self> {
        ensure!(uuid::Uuid::parse_str(token).is_ok(), "invalid data backup token");
        let mut backup = Self {
            entries: Vec::new(),
            config: None,
        };
        for (original, requested, directory) in [
            (cache, maintenance.clear_cache, true),
            (settings, maintenance.reset_settings, false),
        ] {
            if requested {
                backup.set_aside(original, directory, token, patience, Aside::Update)?;
            }
        }
        Ok(backup)
    }

    /// Going back to a stable version: the cache set aside, then the
    /// settings folder copied aside. A cache that cannot be set aside stops
    /// the install, unlike an update's: the stable version may not clear it
    /// at its start (an older one clears only the default folder), and it
    /// must not read the beta's cache. It goes first, so that a held cache
    /// stops the install before any copy exists, and nothing then puts an
    /// older copy back over settings another viewer may have saved since.
    pub(crate) fn for_downgrade(cache: &Path, config: &Path, token: &str, patience: std::time::Duration) -> Result<Self> {
        ensure!(uuid::Uuid::parse_str(token).is_ok(), "invalid data backup token");
        let (c, s) = (resolved(cache)?, resolved(config)?);
        ensure!(
            !c.starts_with(&s) && !s.starts_with(&c),
            "the cache and the settings folder overlap: {} and {}",
            c.display(),
            s.display()
        );
        let mut backup = Self {
            entries: Vec::new(),
            config: None,
        };
        backup.set_aside(cache, true, token, patience, Aside::Downgrade)?;
        let copied = (|| -> Result<Option<ConfigCopy>> {
            if config.try_exists()? {
                return Ok(Some(ConfigCopy::make(config, token)?));
            }
            Ok(None)
        })();
        match copied {
            Ok(copy) => backup.config = copy,
            // the cache goes back now: what could not joins the reason (the
            // helper has no log of its own)
            Err(e) => {
                return Err(match backup.restore() {
                    Ok(()) => e,
                    Err(kept) => e.context(format!("{kept:#}")),
                });
            }
        }
        Ok(backup)
    }

    /// Moves `original` aside (`.aurora-before-update-<token>`). A cache
    /// that cannot be moved on an update leaves a marker instead.
    fn set_aside(&mut self, original: &Path, directory: bool, token: &str, patience: std::time::Duration, aside: Aside) -> Result<()> {
        let shallow = aside == Aside::Downgrade && directory;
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
            if shallow {
                plain_dir(&original)
            } else {
                validate(&original, directory)
            }
            .and_then(|()| rename_patiently(&original, &saved, patience).map_err(Into::into))
            .context("cannot back up user data")
        } else {
            Ok(())
        };
        match moved {
            Ok(()) => self.entries.push(Entry {
                original,
                saved,
                directory,
                existed,
                deferred: false,
                shallow,
            }),
            // A cache that cannot be set aside never stops the update
            // (only data the viewer downloads again): the new viewer
            // clears it at its start, once whatever held it let go.
            Err(e) if directory && aside == Aside::Update => {
                let marker = pending_marker(&original).context("cache marker")?;
                fs::write(&marker, token).context("cannot defer the cache clear")?;
                log::warn!("update: cache cleared at the new viewer's start instead ({e:#})");
                self.entries.push(Entry {
                    original,
                    saved: marker,
                    directory,
                    existed,
                    deferred: true,
                    shallow,
                });
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }

    pub(crate) fn commit(&mut self) {
        if let Some(config) = self.config.take() {
            config.keep();
        }
        for entry in self.entries.drain(..) {
            // a deferred clear's marker stays for the new viewer
            if !entry.existed || entry.deferred {
                continue;
            }
            if let Err(e) = entry.check(&entry.saved).and_then(|()| {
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

    /// Puts the cache and the settings back, at once (the helper's failed
    /// start, which reports what could not go back) or when dropped.
    pub(crate) fn restore(&mut self) -> Result<()> {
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
                    entry.check(&entry.saved)?;
                }
                if entry.original.try_exists()? {
                    entry.check(&entry.original)?;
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
                failures.push(if entry.existed && !entry.deferred {
                    format!("{} is kept as {} ({e:#})", entry.original.display(), entry.saved.display())
                } else {
                    format!("{} ({e:#})", entry.original.display())
                });
            }
        }
        if let Some(config) = self.config.take()
            && let Err(e) = config.restore()
        {
            failures.push(format!("{e:#}"));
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

    fn back(cache: &Path, settings: &Path) -> Result<Backup> {
        back_with(cache, settings, &uuid::Uuid::new_v4().to_string())
    }

    fn back_with(cache: &Path, settings: &Path, token: &str) -> Result<Backup> {
        let config = settings.parent().expect("profile");
        Backup::for_downgrade(cache, config, token, std::time::Duration::ZERO)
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

    /// The names in `dir`, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// A settings folder with an account's transcripts, photos and the
    /// cache key beside the settings.
    fn full_profile(profile: &Path) {
        let account = profile.join("accounts/a");
        fs::create_dir_all(account.join("chat_logs/agni")).expect("fixture");
        fs::write(account.join("chat_logs/agni/friend.txt"), b"hello").expect("fixture");
        fs::create_dir_all(account.join("chat_service/agni")).expect("fixture");
        fs::write(account.join("chat_service/agni/history"), b"history").expect("fixture");
        fs::write(account.join("contact_sets.json"), b"sets").expect("fixture");
        fs::create_dir(profile.join("photos")).expect("fixture");
        fs::write(profile.join("photos/a.png"), b"png").expect("fixture");
        fs::write(profile.join("cache.key"), b"secret").expect("fixture");
    }

    #[test]
    fn going_back_copies_the_settings_aside_clears_the_cache_and_keeps_one_copy() {
        let tmp = Temp::new();
        let (cache, settings) = tmp.paths();
        let profile = settings.parent().expect("profile").to_path_buf();
        full_profile(&profile);
        let kept = tmp.0.join(format!("profile{BEFORE_DOWNGRADE}"));
        fs::create_dir(&kept).expect("an earlier copy");
        fs::write(kept.join("settings.json"), b"an earlier beta").expect("fixture");
        fs::write(kept.join("only-earlier.json"), b"earlier").expect("fixture");
        let mut backup = back(&cache, &settings).expect("going back");
        assert!(!cache.exists(), "the stable version starts with an empty cache");
        assert_eq!(
            fs::read(&settings).expect("settings"),
            b"old settings",
            "the stable version reads the beta's settings"
        );
        fs::write(&settings, b"stable settings").expect("the stable version saves");
        backup.commit();
        assert_eq!(names(&tmp.0), ["profile", "profile.aurora-before-downgrade"]);
        assert_eq!(fs::read(kept.join("settings.json")).expect("copy"), b"old settings");
        assert_eq!(fs::read(kept.join("contacts.json")).expect("copy"), b"contacts");
        assert_eq!(fs::read(kept.join("accounts/a/contact_sets.json")).expect("copy"), b"sets");
        assert!(!kept.join("only-earlier.json").exists(), "one copy: the earlier one is replaced");
        for left_out in ["accounts/a/chat_logs", "accounts/a/chat_service", "photos", "cache.key"] {
            assert!(!kept.join(left_out).exists(), "{left_out} is not copied");
        }
        assert_eq!(fs::read(&settings).expect("settings"), b"stable settings");
        assert!(profile.join("accounts/a/chat_logs/agni/friend.txt").exists());
        assert!(profile.join("cache.key").exists());
    }

    #[test]
    fn a_failed_start_after_going_back_puts_the_betas_files_and_cache_back() {
        let tmp = Temp::new();
        let (cache, settings) = tmp.paths();
        let profile = settings.parent().expect("profile").to_path_buf();
        full_profile(&profile);
        let backup = back(&cache, &settings).expect("going back");
        fs::write(&settings, b"stable settings").expect("fixture");
        fs::write(profile.join("accounts/a/contact_sets.json"), b"stable sets").expect("fixture");
        fs::write(profile.join("stable-only.json"), b"new").expect("fixture");
        fs::create_dir(&cache).expect("new cache");
        fs::write(cache.join("new-texture"), b"new").expect("fixture");
        drop(backup);
        assert_eq!(names(&tmp.0), ["cache", "profile"], "no copy left beside");
        assert_eq!(fs::read(&settings).expect("settings"), b"old settings");
        assert_eq!(fs::read(profile.join("accounts/a/contact_sets.json")).expect("sets"), b"sets");
        assert!(profile.join("stable-only.json").exists(), "a file the beta never had stays");
        assert_eq!(fs::read(cache.join("old-texture")).expect("cache"), b"cache");
        assert!(!cache.join("new-texture").exists());
        assert!(profile.join("accounts/a/chat_logs/agni/friend.txt").exists());
    }

    /// Something keeps the cache from being moved when going back, where a
    /// link inside it does not: a file open in it on Windows, the cache
    /// itself a link elsewhere.
    fn hold_for_going_back(cache: &Path) -> impl Sized {
        #[cfg(windows)]
        {
            hold(cache)
        }
        #[cfg(not(windows))]
        {
            let real = cache.with_file_name("elsewhere");
            fs::rename(cache, &real).expect("fixture");
            std::os::unix::fs::symlink(&real, cache).expect("link");
        }
    }

    #[test]
    fn a_held_cache_stops_going_back_before_any_copy_and_leaves_everything_as_it_was() {
        let tmp = Temp::new();
        let (cache, settings) = tmp.paths();
        // a settings file another viewer saved long ago: a copy put back
        // over it would rewrite it
        let saved_at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        fs::File::options()
            .write(true)
            .open(&settings)
            .and_then(|f| f.set_modified(saved_at))
            .expect("fixture");
        let held = hold_for_going_back(&cache);
        assert!(back(&cache, &settings).is_err());
        drop(held);
        assert_eq!(
            fs::metadata(&settings).and_then(|m| m.modified()).expect("settings"),
            saved_at,
            "the settings file was not rewritten"
        );
        assert!(
            !pending_marker(&cache).expect("marker").exists(),
            "no clear left for a start that may ignore it"
        );
        assert!(
            !names(&tmp.0).iter().any(|n| n.contains("aurora-before")),
            "no copy of the settings was made, so none is put back over another viewer's"
        );
        assert_eq!(fs::read(cache.join("old-texture")).expect("cache"), b"cache");
        assert_eq!(fs::read(&settings).expect("settings"), b"old settings");
    }

    #[test]
    fn a_settings_copy_that_cannot_be_made_puts_the_cache_back() {
        let tmp = Temp::new();
        let (cache, settings) = tmp.paths();
        let token = uuid::Uuid::new_v4().to_string();
        let in_the_way = tmp.0.join(format!("profile{BEFORE_DOWNGRADE}-{token}"));
        fs::create_dir(&in_the_way).expect("fixture");
        assert!(back_with(&cache, &settings, &token).is_err());
        assert_eq!(names(&tmp.0), ["cache", "profile", &format!("profile{BEFORE_DOWNGRADE}-{token}")]);
        assert_eq!(fs::read(cache.join("old-texture")).expect("cache"), b"cache");
        assert_eq!(fs::read(&settings).expect("settings"), b"old settings");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_inside_the_cache_does_not_stop_going_back_and_is_never_followed() {
        let tmp = Temp::new();
        let (cache, settings) = tmp.paths();
        let outside = tmp.0.join("outside");
        fs::create_dir(&outside).expect("fixture");
        fs::write(outside.join("keep"), b"keep").expect("fixture");
        // the browser's lock, left by a crash
        fs::create_dir_all(cache.join("web-private/cef_cache/1234")).expect("fixture");
        std::os::unix::fs::symlink(&outside, cache.join("web-private/cef_cache/1234/SingletonLock")).expect("link");
        let mut backup = back(&cache, &settings).expect("going back");
        assert!(!cache.exists());
        backup.commit();
        assert_eq!(names(&tmp.0), ["outside", "profile", "profile.aurora-before-downgrade"]);
        assert_eq!(fs::read(outside.join("keep")).expect("outside"), b"keep");
    }

    #[test]
    fn going_back_refuses_a_cache_and_settings_folder_inside_each_other() {
        let tmp = Temp::new();
        let (_, settings) = tmp.paths();
        let profile = settings.parent().expect("profile").to_path_buf();
        for cache in [profile.clone(), profile.join("cache"), tmp.0.clone()] {
            assert!(back(&cache, &settings).is_err(), "{}", cache.display());
            assert_eq!(fs::read(&settings).expect("settings"), b"old settings");
            assert!(!names(&tmp.0).iter().any(|n| n.contains("aurora-before")));
        }
    }

    #[test]
    fn a_file_that_cannot_go_back_does_not_stop_the_others() {
        let tmp = Temp::new();
        let (cache, settings) = tmp.paths();
        let profile = settings.parent().expect("profile").to_path_buf();
        full_profile(&profile);
        let backup = back(&cache, &settings).expect("going back");
        fs::write(&settings, b"stable settings").expect("fixture");
        fs::write(profile.join("accounts/a/contact_sets.json"), b"stable sets").expect("fixture");
        // a file the stable version turned into a folder cannot be copied over
        fs::remove_file(profile.join("contacts.json")).expect("fixture");
        fs::create_dir(profile.join("contacts.json")).expect("fixture");
        let mut backup = backup;
        let error = format!("{:#}", backup.restore().expect_err("one file did not go back"));
        drop(backup);
        assert_eq!(fs::read(&settings).expect("settings"), b"old settings");
        assert_eq!(fs::read(profile.join("accounts/a/contact_sets.json")).expect("sets"), b"sets");
        let copy: Vec<String> = names(&tmp.0).into_iter().filter(|n| n.contains(BEFORE_DOWNGRADE)).collect();
        assert_eq!(copy.len(), 1, "the copy is kept for what did not go back");
        // the helper writes it in `failure.txt`, which the beta then shows
        assert!(error.contains(&copy[0]) && error.contains("contacts.json"), "{error}");
        assert_eq!(fs::read(tmp.0.join(&copy[0]).join("contacts.json")).expect("copy"), b"contacts");
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_folder_in_the_settings_is_copied_and_the_copy_stays_removable() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = Temp::new();
        let (cache, settings) = tmp.paths();
        let profile = settings.parent().expect("profile").to_path_buf();
        let skins = profile.join("skins");
        fs::create_dir(&skins).expect("fixture");
        fs::write(skins.join("dark.json"), b"dark").expect("fixture");
        fs::set_permissions(&skins, fs::Permissions::from_mode(0o555)).expect("read-only");
        let mut backup = back(&cache, &settings).expect("going back");
        backup.commit();
        let kept = tmp.0.join(format!("profile{BEFORE_DOWNGRADE}"));
        assert_eq!(fs::read(kept.join("skins/dark.json")).expect("copy"), b"dark");
        // the next downgrade replaces it
        fs::create_dir_all(&cache).expect("cache");
        let mut again = back(&cache, &settings).expect("going back again");
        again.commit();
        assert_eq!(fs::read(kept.join("skins/dark.json")).expect("copy"), b"dark");
        fs::set_permissions(&skins, fs::Permissions::from_mode(0o755)).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn the_copy_of_the_settings_folder_never_follows_a_link_out_of_it() {
        let tmp = Temp::new();
        let (cache, settings) = tmp.paths();
        let outside = tmp.0.join("outside");
        fs::create_dir(&outside).expect("fixture");
        fs::write(outside.join("private"), b"private").expect("fixture");
        let profile = settings.parent().expect("profile");
        std::os::unix::fs::symlink(&outside, profile.join("folder-link")).expect("link");
        std::os::unix::fs::symlink(outside.join("private"), profile.join("file-link")).expect("link");
        let mut backup = back(&cache, &settings).expect("a link does not stop going back");
        backup.commit();
        let kept = tmp.0.join(format!("profile{BEFORE_DOWNGRADE}"));
        assert_eq!(names(&kept), ["contacts.json", "settings.json"]);
        assert!(profile.join("folder-link").exists());
    }

    #[test]
    fn only_the_viewers_own_cache_is_cleared_on_going_back() {
        let tmp = Temp::new();
        let default = tmp.0.join("cache");
        let chosen = tmp.0.join("Games").join(CHOSEN_CACHE);
        assert_eq!(downgrade_cache(&default, &default).expect("default"), default);
        assert_eq!(downgrade_cache(&chosen, &default).expect("chosen"), chosen);
        for refused in [tmp.0.join("Games"), tmp.0.join("Documents"), PathBuf::from(CHOSEN_CACHE)] {
            assert!(downgrade_cache(&refused, &default).is_err(), "{}", refused.display());
        }
        // the default folder spelt another way by the viewer is still it
        fs::create_dir_all(&default).expect("cache");
        fs::create_dir_all(tmp.0.join("Games")).expect("Games");
        let spelt = tmp.0.join("Games").join("..").join("cache");
        assert_eq!(downgrade_cache(&spelt, &default).expect("same folder"), spelt);
    }
}
