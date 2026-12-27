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
//!   before the folder is, and checked to be still the file of that name
//!   once locked (a sweep may have taken and removed it in between): a
//!   folder whose lock is held is in use, whatever viewer holds it. A name
//!   already taken is never reused: an earlier viewer of the same pid may
//!   have left it, the sweep removes it;
//! - the lock file holds the plugin's pid, written before the folder is
//!   made (no folder of its own when it cannot be written): a viewer that
//!   exits or crashes lets its locks go while its plugins may still run for
//!   a moment, and the sweep leaves the folder of a plugin whose pid still
//!   runs, as the start-up purge of the shared folder does
//!   (`media/cef_cache.rs`), and a folder whose lock cannot be read. An
//!   empty lock beside a folder is no viewer's (a viewer writes the pid
//!   before it makes the folder): one a sweep made, or one left by a sweep
//!   that was stopped, and the next sweep finishes the work;
//! - once the end of the process is seen (the process reaped), the folder is
//!   deleted off the UI thread, tried again while Chromium's helper
//!   processes still hold files in it, then its lock let go for the next
//!   start;
//! - a process let go without its end seen (its exit thread could not start,
//!   the wait failed) may still run: its folder stays locked until the
//!   viewer exits;
//! - at start, [`sweep`] takes the lock of each folder, checked like the
//!   viewer's own, and removes those no running viewer or plugin holds: what
//!   an exit, a crash or a removal cut short left. A folder without a lock
//!   (made by no viewer this way) gets one from the sweep while it is
//!   removed, so no viewer of the same pid makes a folder of that name
//!   meanwhile.
//!
//! The cache path must be absolute: the plugin runs in its own folder, and
//! a relative path would not name the same folder for both.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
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
    /// Held while the folder is ours.
    lock: Option<Locked>,
    /// The process was reaped.
    ended: bool,
}

/// A lock file this process has locked, unlocked when dropped. Closing the
/// file is not enough: the lock belongs to the open file (`flock`), and on
/// Linux a program another thread is starting holds a copy of it until it
/// runs, so a lock let go would stay held for that moment and a sweep would
/// leave its folder.
pub struct Locked(pub File);

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn lock_path(root: &Path, name: &str) -> PathBuf {
    root.join(format!("{name}.lock"))
}

impl Profile {
    /// A new empty folder under the browsers' shared `cache_path`, for the
    /// plugin process `plugin`. None without an absolute cache path or when
    /// it cannot be made: the plugin then gets the shared path, emptied at
    /// the next start.
    pub(crate) fn create(cache_path: &str, plugin: u32) -> Option<Profile> {
        let root = Path::new(cache_path);
        if cache_path.is_empty() || !root.is_absolute() {
            return None;
        }
        let next_name = || format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        match Profile::make(root, plugin, next_name) {
            Ok(profile) => Some(profile),
            Err(e) => {
                log::warn!("media: no browser profile folder of its own ({e}), the shared one is emptied at the next start");
                None
            }
        }
    }

    /// In the first free name `next_name` gives.
    fn make(root: &Path, plugin: u32, mut next_name: impl FnMut() -> String) -> std::io::Result<Profile> {
        std::fs::create_dir_all(root)?;
        let mut last = std::io::Error::other("no free name");
        for _ in 0..NAME_TRIES {
            let name = next_name();
            let lock_path = lock_path(root, &name);
            // never a name already taken: left by an earlier viewer of the
            // same pid, the sweep removes it
            let lock = match new_lock(&lock_path) {
                Ok(lock) => lock,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            let Some(mut lock) = hold(lock, &lock_path) else {
                last = std::io::Error::other("its lock was taken by a sweep");
                continue;
            };
            let dir = root.join(&name);
            // a folder left without its lock: never this plugin's, so its pid
            // is not noted beside it (no one else makes a folder of this name
            // while the lock is held)
            if std::fs::symlink_metadata(&dir).is_ok() {
                let _ = std::fs::remove_file(&lock_path);
                last = std::io::Error::from(ErrorKind::AlreadyExists);
                continue;
            }
            // for the sweep, once this viewer has let it go: without it, a
            // folder could be removed under a plugin still running
            if let Err(e) = lock.0.write_all(plugin.to_string().as_bytes()) {
                // still held: no one else takes it meanwhile
                let _ = std::fs::remove_file(&lock_path);
                return Err(e);
            }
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

/// A new lock file at `path`: fails when the name is taken.
fn new_lock(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().read(true).write(true).create_new(true).open(path)
}

/// `lock`, opened or made at `path`, now locked and still the file of that
/// name. None when someone else holds it, or when it was removed before we
/// locked it (and perhaps made again): a lock on a removed file holds
/// nothing, and a folder made or removed behind it would be no one's. A lock
/// is removed only by whoever holds it, so once this returns it stays named.
fn hold(lock: File, path: &Path) -> Option<Locked> {
    lock.try_lock().ok()?;
    let lock = Locked(lock);
    is_file_at(&lock.0, path).then_some(lock)
}

/// Whether `file` is the file at `path` (a removed one is no longer, and a
/// new one of the same name is another).
#[cfg(unix)]
fn is_file_at(file: &File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(open), Ok(named)) = (file.metadata(), std::fs::metadata(path)) else {
        return false;
    };
    open.dev() == named.dev() && open.ino() == named.ino()
}

/// Whether `file` is the file at `path` (a removed one is no longer, and a
/// new one of the same name is another): the same volume and file index.
#[cfg(windows)]
fn is_file_at(file: &File, path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    // no access asked: only its identity is read; a file being removed
    // refuses to open
    let Ok(named) = OpenOptions::new().access_mode(0).open(path) else {
        return false;
    };
    matches!((file_id(file), file_id(&named)), (Some(a), Some(b)) if a == b)
}

/// The volume and file index of an open file (the stable library keeps them
/// to itself).
#[cfg(windows)]
fn file_id(file: &File) -> Option<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
    // SAFETY: a plain data structure, filled in below.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle of an open file, and an output structure of the
    // type the call fills.
    let read = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0;
    read.then_some((info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow))
}

#[cfg(not(any(unix, windows)))]
fn is_file_at(_file: &File, path: &Path) -> bool {
    path.exists()
}

/// The lock at `path`, held and still named: None when it is missing or
/// held.
fn take(path: &Path) -> Option<Locked> {
    let lock = OpenOptions::new().read(true).write(true).open(path).ok()?;
    hold(lock, path)
}

/// The lock at `path`, held and still named, made when it is missing (then
/// with `true`). None when someone else holds it.
fn claim(path: &Path) -> Option<(Locked, bool)> {
    match OpenOptions::new().read(true).write(true).open(path) {
        Ok(lock) => hold(lock, path).map(|lock| (lock, false)),
        Err(e) if e.kind() == ErrorKind::NotFound => new_lock(path).ok().and_then(|lock| hold(lock, path)).map(|lock| (lock, true)),
        Err(_) => None,
    }
}

/// What a held lock says of the plugin of its folder.
#[derive(Debug, PartialEq)]
enum Noted {
    /// Nothing: a lock a sweep made, never a viewer's (its pid is written
    /// before its folder is made).
    Nothing,
    /// The plugin's pid.
    Plugin(u32),
    /// Something else, or a read that failed: the folder is kept.
    Unreadable,
}

fn noted(lock: &mut Locked) -> Noted {
    let mut text = String::new();
    if lock.0.read_to_string(&mut text).is_err() {
        return Noted::Unreadable;
    }
    let text = text.trim();
    if text.is_empty() {
        return Noted::Nothing;
    }
    text.parse().map_or(Noted::Unreadable, Noted::Plugin)
}

/// Whether a process of this id runs.
#[cfg(unix)]
fn process_runs(pid: u32) -> bool {
    // 0 and negative ids name process groups
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    // SAFETY: kill with signal 0 sends nothing; it only reports whether the
    // process exists and may be signalled.
    let r = unsafe { libc::kill(pid, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Whether a process of this id runs.
#[cfg(windows)]
fn process_runs(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: OpenProcess takes plain values; a null handle is checked.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        // gone, or not ours to look at: a process of another account
        // shares no cache with this viewer
        return false;
    }
    let mut code = 0u32;
    // SAFETY: a valid process handle and an output pointer to a local.
    let queried = unsafe { GetExitCodeProcess(process, &mut code) } != 0;
    // SAFETY: the handle was opened above and is closed once.
    unsafe { CloseHandle(process) };
    queried && code == STILL_ACTIVE as u32
}

#[cfg(not(any(unix, windows)))]
fn process_runs(_pid: u32) -> bool {
    false
}

/// Whether the profile folder of a plugin that may still run is under
/// `root`: its lock is held until the plugin was reaped and the folder
/// removed. Chromium writes its files once more as it exits and makes its
/// folders again for that, so a folder removed from under it comes back.
pub fn in_use(root: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(root) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let is_lock = name.to_str().and_then(|n| n.strip_suffix(".lock")).is_some_and(is_profile_name);
        let path = entry.path();
        // a lock removed meanwhile cannot be taken either
        is_lock && take(&path).is_none() && path.exists()
    })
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
            // a lock beside no folder: a viewer stopped while making one (a
            // folder is made only behind its held lock)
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
        // held by a running viewer: left alone
        let Some((mut lock, made)) = claim(&lock_path) else {
            continue;
        };
        // its viewer has let it go, but its plugin may still run for a
        // moment: left for the next start, as when the lock cannot be read.
        // A lock without a pid (made now, or left by a sweep that was
        // stopped or that lost it to this one) is no viewer's.
        let free = match noted(&mut lock) {
            Noted::Nothing => true,
            Noted::Plugin(pid) => !process_runs(pid),
            Noted::Unreadable => false,
        };
        if !free {
            continue;
        }
        if removed(&dir) {
            count += 1;
            let _ = std::fs::remove_file(&lock_path);
        } else {
            if made {
                let _ = std::fs::remove_file(&lock_path);
            }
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

    /// The pid of no process.
    const NO_PROCESS: u32 = 2_147_483_000;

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
    fn a_folder_is_in_use_until_its_plugin_has_ended() {
        let root = root("in-use");
        assert!(!in_use(&root), "no folder");
        let mut p = Profile::create(&cache_path(&root), NO_PROCESS).expect("profile");
        write_profile(&p);
        assert!(in_use(&root));
        let (dir, lock_path) = (p.dir.clone(), p.lock_path.clone());
        p.ended();
        drop(p);
        assert!(gone(&dir) && gone(&lock_path));
        assert!(!in_use(&root));
        // a lock nobody holds (left by a crash), and another program's file
        std::fs::write(&lock_path, NO_PROCESS.to_string()).expect("lock");
        std::fs::write(root.join("in-use.lock"), b"").expect("file");
        assert!(!in_use(&root));
        // let go without its end seen: it may still run
        let p = Profile::create(&cache_path(&root), NO_PROCESS).expect("profile");
        drop(p);
        assert!(in_use(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn each_plugin_gets_a_folder_of_its_own_held_while_it_runs() {
        let root = root("create");
        let mut a = Profile::create(&cache_path(&root), NO_PROCESS).expect("profile");
        let mut b = Profile::create(&cache_path(&root), NO_PROCESS).expect("profile");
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
        assert!(Profile::create("", NO_PROCESS).is_none());
        assert!(Profile::create("cache/cef/", NO_PROCESS).is_none(), "a relative cache path");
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
        let mut p = Profile::make(&root, NO_PROCESS, || {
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
        assert!(Profile::make(&root, NO_PROCESS, || "7-0".into()).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_folder_goes_once_the_end_of_its_plugin_is_seen() {
        let root = root("ended");
        let mut p = Profile::create(&cache_path(&root), NO_PROCESS).expect("profile");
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
        let p = Profile::create(&cache_path(&root), NO_PROCESS).expect("profile");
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
        std::fs::write(root.join("999999-0.lock"), NO_PROCESS.to_string()).expect("lock");
        let bare = root.join("999999-1");
        std::fs::create_dir_all(&bare).expect("bare");
        std::fs::write(root.join("999999-2.lock"), b"").expect("lone lock");
        // a lock whose plugin cannot be told: kept
        let unknown = root.join("999999-3");
        std::fs::create_dir_all(&unknown).expect("unknown");
        std::fs::write(root.join("999999-3.lock"), b"not a pid").expect("unreadable lock");
        // an empty lock, left by a sweep that was stopped: no viewer's
        let stopped = root.join("999999-4");
        std::fs::create_dir_all(stopped.join("cef_cache")).expect("stopped");
        std::fs::write(root.join("999999-4.lock"), b"").expect("empty lock");
        // a running plugin's folder, of this viewer or of another one
        let mut live = Profile::create(&cache_path(&root), NO_PROCESS).expect("live");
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
        assert!(
            !bare.exists() && !root.join("999999-1.lock").exists(),
            "the lock it made while removing it is gone"
        );
        assert!(!root.join("999999-2.lock").exists());
        assert!(unknown.is_dir() && root.join("999999-3.lock").is_file());
        assert!(!stopped.exists() && !root.join("999999-4.lock").exists());
        assert!(live.dir.join("cef_cache").is_dir() && held(&live), "a folder in use is left alone");
        assert!(shared.is_dir() && other.is_dir() && root.join("12-34").is_file());
        live.ended();
        drop(live);
        // nothing to do without the folder
        let _ = std::fs::remove_dir_all(&root);
        sweep(&root);
    }

    /// The hand-off between a viewer making a folder and another viewer's
    /// sweep, in each order: a lock the sweep took or removed before it was
    /// locked is given up, and one locked first is left alone.
    #[test]
    fn a_lock_a_sweep_took_or_removed_first_is_given_up() {
        let root = root("handoff");
        std::fs::create_dir_all(&root).expect("root");
        // made, then taken and removed by a sweep (a lock without its
        // folder) before it is locked
        let removed = root.join("7-0.lock");
        let lock = new_lock(&removed).expect("lock");
        sweep(&root);
        assert!(!removed.exists());
        assert!(hold(lock, &removed).is_none(), "a lock on a removed file holds nothing");
        // made, then held by a sweep while it is locked
        let taken = root.join("7-1.lock");
        let lock = new_lock(&taken).expect("lock");
        let sweeping = take(&taken).expect("the sweep takes it");
        assert!(hold(lock, &taken).is_none());
        drop(sweeping);
        // locked first: the sweep leaves it
        let kept = root.join("7-2.lock");
        let lock = hold(new_lock(&kept).expect("lock"), &kept).expect("held");
        sweep(&root);
        assert!(kept.is_file());
        drop(lock);
        // removed and made again under the same name before it was locked:
        // the old one, locked, is not the lock of that name (where the
        // system frees a name at once, as Linux, macOS and Windows 10 and
        // later on NTFS do)
        let again = root.join("7-5.lock");
        let first = new_lock(&again).expect("lock");
        std::fs::remove_file(&again).expect("removed");
        if let Ok(second) = new_lock(&again) {
            let second = hold(second, &again).expect("the new one is the named one");
            assert!(hold(first, &again).is_none());
            drop(second);
        }
        // a folder without a lock, being removed by a sweep: no viewer of
        // the same pid makes a folder of that name meanwhile
        let retiring = root.join("7-6");
        std::fs::create_dir_all(retiring.join("cef_cache")).expect("folder");
        let (sweeping, made) = claim(&lock_path(&root, "7-6")).expect("claimed");
        assert!(made);
        let names = ["7-6", "7-7"];
        let mut n = 0;
        let mut p = Profile::make(&root, NO_PROCESS, || {
            n += 1;
            names[n - 1].to_string()
        })
        .expect("profile");
        assert_eq!(p.dir, root.join("7-7"));
        assert!(retiring.join("cef_cache").is_dir());
        p.ended();
        drop((p, sweeping));
        // through the maker: the next name
        let names = ["7-3", "7-4"];
        let mut n = 0;
        let mut q = Profile::make(&root, NO_PROCESS, || {
            n += 1;
            names[n - 1].to_string()
        })
        .expect("profile");
        assert_eq!(q.dir, root.join("7-3"));
        q.ended();
        drop(q);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Two sweeps and a new launch of the same name (a viewer that got the
    /// pid of a crashed one): the slower sweep touches neither the new
    /// folder nor its lock.
    #[test]
    fn two_sweeps_and_a_new_launch_keep_the_new_folder() {
        let root = root("two-sweeps");
        let name = "7-0";
        let dir = root.join(name);
        let lock = lock_path(&root, name);
        // left by a crash, its plugin gone: a folder and its free lock
        std::fs::create_dir_all(dir.join("cef_cache")).expect("folder");
        std::fs::write(&lock, NO_PROCESS.to_string()).expect("lock");
        // the slower sweep opens the lock; the other one removes the folder
        // and the lock
        let slower = OpenOptions::new().read(true).write(true).open(&lock).expect("opened");
        sweep(&root);
        assert!(!dir.exists() && !lock.exists());
        // where the system frees a name at once (Linux, macOS, Windows 10
        // and later on NTFS), a new launch makes the same name again
        match Profile::make(&root, NO_PROCESS, || name.into()) {
            Ok(mut launched) => {
                // the slower sweep locks what it opened: no longer the lock of
                // that name, so it neither removes the folder nor the lock
                assert!(hold(slower, &lock).is_none());
                // a sweep that comes later finds the new lock held
                sweep(&root);
                assert!(launched.dir.is_dir() && held(&launched));
                launched.ended();
                drop(launched);
                assert!(gone(&dir) && gone(&lock));
            }
            // the name is still taken while the slower sweep holds it open
            Err(_) => drop(slower),
        }
        // a folder without a lock: one sweep removes it, a new launch makes
        // it again, and the slower sweep, which found it without a lock,
        // finds the new lock held
        std::fs::create_dir_all(dir.join("cef_cache")).expect("folder");
        sweep(&root);
        assert!(!dir.exists() && !lock.exists(), "the lock it made while removing it is gone");
        let mut launched = Profile::make(&root, NO_PROCESS, || name.into()).expect("launched");
        assert!(claim(&lock).is_none());
        sweep(&root);
        assert!(launched.dir.is_dir() && held(&launched));
        launched.ended();
        drop(launched);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Two sweeps on a folder without a lock: the first makes the lock and
    /// loses it to the second before it holds it. The second, finding the
    /// lock empty, finishes the work, and the first gives up.
    #[test]
    fn a_sweep_that_loses_the_lock_it_made_leaves_the_work_to_the_other() {
        let root = root("lost-claim");
        let name = "7-0";
        let dir = root.join(name);
        let lock = lock_path(&root, name);
        std::fs::create_dir_all(dir.join("cef_cache")).expect("folder");
        // the first sweep makes the lock, not yet held
        let first = new_lock(&lock).expect("made");
        // the second sweep
        sweep(&root);
        assert!(!dir.exists() && !lock.exists());
        assert!(hold(first, &lock).is_none());
        // stopped after making the lock: the next sweep finishes the work
        std::fs::create_dir_all(dir.join("cef_cache")).expect("folder");
        drop(new_lock(&lock).expect("made"));
        sweep(&root);
        assert!(!dir.exists() && !lock.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A viewer that exits or crashes lets its locks go while its plugins
    /// may still run for a moment: the sweep leaves their folders.
    #[test]
    fn the_sweep_leaves_the_folder_of_a_plugin_still_running() {
        let root = root("orphan");
        // its viewer gone (its lock let go), its plugin running: this test
        // process stands in for it
        let left = |pid: u32| {
            let mut p = Profile::create(&cache_path(&root), pid).expect("profile");
            write_profile(&p);
            let paths = (p.dir.clone(), p.lock_path.clone());
            drop(p.lock.take());
            drop(p);
            paths
        };
        let (running, running_lock) = left(std::process::id());
        let (ended, ended_lock) = left(NO_PROCESS);
        sweep(&root);
        assert!(
            running.join("cef_cache").is_dir() && running_lock.is_file(),
            "its plugin still runs"
        );
        assert!(!ended.exists() && !ended_lock.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A program started by another thread holds a copy of this viewer's open
    /// files until it runs (between fork and exec): a lock let go by closing
    /// its file stayed held until then, and the sweep left its folder now and
    /// then. A second handle on the lock file stands for that copy.
    #[cfg(unix)]
    #[test]
    fn a_lock_let_go_is_free_while_a_copy_of_it_is_open() {
        let root = root("copy");
        let mut p = Profile::create(&cache_path(&root), NO_PROCESS).expect("profile");
        let (dir, lock_path) = (p.dir.clone(), p.lock_path.clone());
        let lock = p.lock.take().expect("lock");
        let copy = lock.0.try_clone().expect("copy");
        sweep(&root);
        assert!(dir.exists(), "held: the sweep leaves its folder");
        drop(lock);
        sweep(&root);
        assert!(!dir.exists() && !lock_path.exists(), "let go: swept at once, though a copy is open");
        drop(copy);
        let _ = std::fs::remove_dir_all(&root);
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
