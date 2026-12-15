// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] media_plugins/cef/media_plugin_cef.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llappviewer.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! A folder of its own for each web page plugin's browser profile, removed
//! as soon as its process has ended.
//!
//! MediaPluginCEF gives each of its processes a Chromium profile,
//! `<cache_path>cef_cache/<plugin pid>` ("set_user_data_path" in
//! indra/media_plugins/cef/media_plugin_cef.cpp), and no later process reads
//! it again. The Second Life viewer and Firestorm give every plugin the same
//! cache path and remove the profiles only at the next start
//! (LLAppViewer::purgeCefStaleCaches, indra/newview/llappviewer.cpp; the
//! viewer's `media/cef_cache.rs`), so a long session fills the disk: every
//! prim media loaded again as the camera moves, every web window or profile
//! page opened, leaves a profile of up to hundreds of MB (more than 32 GB
//! reported after one session).
//!
//! Aurora gives each plugin a cache path of its own instead,
//! `<cache_path><viewer pid>-<n>/`, as the private profile of the Search
//! window does (the viewer's `media/private_profile.rs`). A profile named
//! after a plugin pid could belong to a later plugin, of this viewer or of
//! another one sharing the cache, that got the same pid; this folder belongs
//! to one launch, and only its owner or a sweep that holds its lock removes
//! it:
//! - its lock file, `<viewer pid>-<n>.lock` beside it, is made and locked
//!   before the folder is: a folder whose lock is held is in use, whatever
//!   viewer holds it. A name already taken is never reused: an earlier
//!   viewer of the same pid may have left it, the sweep removes it;
//! - once the end of the process is seen (the process reaped), the folder is
//!   deleted off the UI thread, tried again while Chromium's helper
//!   processes still hold files in it, then its lock let go for the next
//!   start;
//! - a process let go without its end seen (its exit thread could not start,
//!   the wait failed) may still run: its folder stays locked until the
//!   viewer exits;
//! - at start, [`sweep`] takes the lock of each folder and removes those no
//!   running viewer holds: what an exit, a crash or a removal cut short
//!   left.
//!
//! The cache path must be absolute: the plugin runs in its own folder, and
//! a relative path would not name the same folder for both.

use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// How long Chromium's helper processes may keep files of the profile once
/// the plugin process has ended.
const RELEASE_TIMEOUT: Duration = Duration::from_secs(20);
const RETRY: Duration = Duration::from_millis(500);
/// Names tried before giving up (taken by leftovers, or by a sweep).
const NAME_TRIES: usize = 8;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// The folder of one web page plugin's profile, held while its process may
/// run, deleted once its end was seen.
pub(crate) struct Profile {
    dir: PathBuf,
    lock_path: PathBuf,
    /// Locked while the folder is ours.
    lock: Option<File>,
    /// The process was reaped.
    ended: bool,
}

fn lock_path(root: &Path, name: &str) -> PathBuf {
    root.join(format!("{name}.lock"))
}

impl Profile {
    /// A new empty folder under the browsers' shared `cache_path`. None
    /// without an absolute cache path or when it cannot be made: the plugin
    /// then gets the shared path, emptied at the next start.
    pub(crate) fn create(cache_path: &str) -> Option<Profile> {
        let root = Path::new(cache_path);
        if cache_path.is_empty() || !root.is_absolute() {
            return None;
        }
        let next_name = || format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        match Profile::make(root, next_name) {
            Ok(profile) => Some(profile),
            Err(e) => {
                log::warn!("media: no browser profile folder of its own ({e}), the shared one is emptied at the next start");
                None
            }
        }
    }

    /// In the first free name `next_name` gives.
    fn make(root: &Path, mut next_name: impl FnMut() -> String) -> std::io::Result<Profile> {
        std::fs::create_dir_all(root)?;
        let mut last = std::io::Error::other("no free name");
        for _ in 0..NAME_TRIES {
            let name = next_name();
            let lock_path = lock_path(root, &name);
            // never a name already taken: left by an earlier viewer of the
            // same pid, the sweep removes it
            let lock = match OpenOptions::new().write(true).create_new(true).open(&lock_path) {
                Ok(lock) => lock,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            // a sweep took it first: it removes it
            if let Err(e) = lock.try_lock() {
                last = std::io::Error::other(e);
                continue;
            }
            let dir = root.join(&name);
            match std::fs::create_dir(&dir) {
                Ok(()) => {
                    return Ok(Profile {
                        dir,
                        lock_path,
                        lock: Some(lock),
                        ended: false,
                    });
                }
                Err(e) => {
                    // still held: no one else takes it meanwhile
                    let _ = std::fs::remove_file(&lock_path);
                    if e.kind() != ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                    last = e;
                }
            }
        }
        Err(last)
    }

    /// The cache path the plugin is given: it appends `cef_cache` and its
    /// pid to it as it is, so it ends with the system's separator.
    pub(crate) fn cache_path(&self) -> String {
        format!("{}{}", self.dir.display(), std::path::MAIN_SEPARATOR)
    }

    #[cfg(test)]
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// The process was reaped.
    pub(crate) fn ended(&mut self) {
        self.ended = true;
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let Some(lock) = self.lock.take() else {
            return;
        };
        if !self.ended {
            // the plugin may still run: held until the viewer exits, then
            // removed by the next start's sweep
            log::info!("media: a browser plugin was let go before its end was seen, its profile is removed at the next start");
            std::mem::forget(lock);
            return;
        }
        let dir = std::mem::take(&mut self.dir);
        let lock_path = std::mem::take(&mut self.lock_path);
        let spawned = std::thread::Builder::new().name("media profile removal".into()).spawn(move || {
            if remove(&dir, RELEASE_TIMEOUT) {
                // still held: no one takes the name meanwhile
                let _ = std::fs::remove_file(&lock_path);
            }
            drop(lock);
        });
        if let Err(e) = spawned {
            log::warn!("media: no thread to remove a browser profile ({e}), it is removed at the next start");
        }
    }
}

fn removed(dir: &Path) -> bool {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => true,
        Err(e) => e.kind() == ErrorKind::NotFound || !dir.exists(),
    }
}

/// Delete `dir`, trying again until `timeout` while something still holds
/// its files. Returns whether it is gone.
fn remove(dir: &Path, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if removed(dir) {
            log::info!("media: browser profile of an ended plugin removed");
            return true;
        }
        if Instant::now() >= deadline {
            log::info!("media: a browser profile is still in use, it is removed at the next start");
            return false;
        }
        std::thread::sleep(RETRY);
    }
}

/// `<viewer pid>-<n>`, the name [`Profile::create`] gives: nothing else
/// under the cache path is touched.
fn is_profile_name(name: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    name.split_once('-').is_some_and(|(pid, n)| digits(pid) && digits(n))
}

/// The lock at `path`, taken: None when it is missing or held.
fn take(path: &Path) -> Option<File> {
    let lock = OpenOptions::new().read(true).write(true).open(path).ok()?;
    lock.try_lock().ok()?;
    Some(lock)
}

/// At start, off the UI thread: remove the profile folders under `root`
/// (the browsers' shared cache path) that no running viewer holds, and the
/// locks left without a folder.
pub fn sweep(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut count = 0usize;
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        let (name, is_lock) = match file_name.strip_suffix(".lock") {
            Some(name) => (name, true),
            None => (file_name, false),
        };
        if !is_profile_name(name) {
            continue;
        }
        let dir = root.join(name);
        let lock_path = lock_path(root, name);
        if is_lock {
            // a lock beside no folder: a viewer stopped while making one
            if !dir.exists()
                && let Some(lock) = take(&lock_path)
            {
                if !dir.exists() {
                    let _ = std::fs::remove_file(&lock_path);
                }
                drop(lock);
            }
            continue;
        }
        if !dir.is_dir() {
            continue;
        }
        // a folder is made after its lock: without one it is no one's
        let lock = if lock_path.exists() {
            match take(&lock_path) {
                Some(lock) => Some(lock),
                // held by a running viewer
                None => continue,
            }
        } else {
            None
        };
        if removed(&dir) {
            count += 1;
            if lock.is_some() {
                let _ = std::fs::remove_file(&lock_path);
            }
        } else {
            log::warn!("browser cache: a profile folder of an earlier run could not be removed, it is tried again at the next start");
        }
        drop(lock);
    }
    if count > 0 {
        log::info!("browser cache: {count} profile folder(s) of earlier runs removed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-cef-profile-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn cache_path(root: &Path) -> String {
        // the viewer's cache path ends with the separator (media::browser_settings)
        format!("{}{}", root.display(), std::path::MAIN_SEPARATOR)
    }

    /// What the plugin writes: `<cache_path>cef_cache/<pid>`.
    fn write_profile(p: &Profile) -> PathBuf {
        let dir = PathBuf::from(format!("{}cef_cache", p.cache_path())).join("1234");
        std::fs::create_dir_all(dir.join("Default").join("Cache")).expect("profile");
        std::fs::write(dir.join("Default").join("Cache").join("data_0"), b"page").expect("file");
        dir
    }

    fn held(p: &Profile) -> bool {
        p.lock_path.is_file() && take(&p.lock_path).is_none()
    }

    fn gone(path: &Path) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while path.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        !path.exists()
    }

    #[test]
    fn each_plugin_gets_a_folder_of_its_own_held_while_it_runs() {
        let root = root("create");
        let mut a = Profile::create(&cache_path(&root)).expect("profile");
        let mut b = Profile::create(&cache_path(&root)).expect("profile");
        assert_ne!(a.dir, b.dir);
        let name = a.dir.file_name().and_then(|n| n.to_str()).expect("name").to_string();
        assert!(a.dir.starts_with(&root) && is_profile_name(&name));
        assert_eq!(a.lock_path, root.join(format!("{name}.lock")));
        assert!(
            a.cache_path().ends_with(std::path::MAIN_SEPARATOR),
            "the plugin appends cef_cache to it"
        );
        assert!(held(&a) && held(&b));
        // no folder the plugin would not find the same
        assert!(Profile::create("").is_none());
        assert!(Profile::create("cache/cef/").is_none(), "a relative cache path");
        a.ended();
        b.ended();
        drop((a, b));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An earlier viewer of the same pid left the next names: they are
    /// skipped, never emptied.
    #[test]
    fn a_name_left_by_an_earlier_viewer_is_not_reused() {
        let root = root("taken");
        std::fs::create_dir_all(&root).expect("root");
        // a lock left alone, and a folder left without its lock
        std::fs::write(root.join("7-0.lock"), b"").expect("lock");
        let left = root.join("7-1");
        std::fs::create_dir_all(&left).expect("left");
        std::fs::write(left.join("Cookies"), b"db").expect("file");
        let mut n = 0;
        let mut p = Profile::make(&root, || {
            n += 1;
            format!("7-{}", n - 1)
        })
        .expect("profile");
        assert_eq!(p.dir, root.join("7-2"));
        assert!(
            root.join("7-0.lock").is_file() && left.join("Cookies").is_file(),
            "left as they were"
        );
        assert!(!root.join("7-1.lock").exists(), "the lock of a name not taken is not left");
        p.ended();
        drop(p);
        // every name taken: no folder, the shared one is used
        assert!(Profile::make(&root, || "7-0".into()).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_folder_goes_once_the_end_of_its_plugin_is_seen() {
        let root = root("ended");
        let mut p = Profile::create(&cache_path(&root)).expect("profile");
        let profile = write_profile(&p);
        let (dir, lock) = (p.dir.clone(), p.lock_path.clone());
        p.ended();
        drop(p);
        assert!(gone(&dir) && gone(&lock));
        assert!(!profile.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Let go before its end was seen (its exit thread could not start, or
    /// the wait failed): the process may still run, so the folder stays,
    /// still held, and the sweep leaves it.
    #[test]
    fn a_plugin_let_go_before_its_end_keeps_its_folder() {
        let root = root("let-go");
        let p = Profile::create(&cache_path(&root)).expect("profile");
        let profile = write_profile(&p);
        let (dir, lock) = (p.dir.clone(), p.lock_path.clone());
        drop(p);
        std::thread::sleep(Duration::from_millis(300));
        assert!(profile.join("Default").join("Cache").join("data_0").is_file());
        assert!(take(&lock).is_none(), "still held");
        sweep(&root);
        assert!(dir.is_dir() && lock.is_file(), "held: not swept");
    }

    #[test]
    fn the_sweep_removes_what_no_running_viewer_holds() {
        let root = root("sweep");
        // left by a crash: a lock nobody holds, a folder without one, a
        // lock without its folder
        let crashed = root.join("999999-0");
        std::fs::create_dir_all(crashed.join("cef_cache").join("1234")).expect("crashed");
        std::fs::write(root.join("999999-0.lock"), b"").expect("lock");
        let bare = root.join("999999-1");
        std::fs::create_dir_all(&bare).expect("bare");
        std::fs::write(root.join("999999-2.lock"), b"").expect("lone lock");
        // a running plugin's folder, of this viewer or of another one
        let mut live = Profile::create(&cache_path(&root)).expect("live");
        write_profile(&live);
        // what the sweep must not touch: the shared folder of the plugins
        // without a folder of their own (cef_cache.rs empties it), other
        // names, files
        let shared = root.join("cef_cache").join("5678");
        std::fs::create_dir_all(&shared).expect("shared");
        let other = root.join("notes-1");
        std::fs::create_dir_all(&other).expect("other");
        std::fs::write(root.join("12-34"), b"file").expect("file");
        sweep(&root);
        assert!(!crashed.exists() && !root.join("999999-0.lock").exists());
        assert!(!bare.exists() && !root.join("999999-2.lock").exists());
        assert!(live.dir.join("cef_cache").is_dir() && held(&live), "a folder in use is left alone");
        assert!(shared.is_dir() && other.is_dir() && root.join("12-34").is_file());
        live.ended();
        drop(live);
        // nothing to do without the folder
        let _ = std::fs::remove_dir_all(&root);
        sweep(&root);
    }

    #[test]
    fn only_the_names_it_gives_are_profiles() {
        for name in ["123-0", "4567-89"] {
            assert!(is_profile_name(name), "{name}");
        }
        for name in ["cef_cache", "cef_cache_old", "123", "123-", "-1", "a-1", "1-2-3", "1234_old"] {
            assert!(!is_profile_name(name), "{name}");
        }
    }

    /// A process holding a file of the profile, as Chromium's helpers do for
    /// a moment: the removal is tried again until it lets go.
    #[cfg(windows)]
    #[test]
    fn a_profile_held_open_is_removed_once_let_go() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        let root = root("held");
        let dir = root.join("1-0");
        std::fs::create_dir_all(&dir).expect("profile");
        std::fs::write(dir.join("Cookies"), b"db").expect("file");
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(dir.join("Cookies"))
            .expect("open");
        assert!(!remove(&dir, Duration::from_millis(600)));
        drop(held);
        assert!(remove(&dir, Duration::from_secs(5)), "removed once let go");
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
