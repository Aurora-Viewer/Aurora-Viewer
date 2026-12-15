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

//! The browser profile of a web page plugin, removed as soon as its process
//! has ended.
//!
//! MediaPluginCEF gives each of its processes a Chromium profile of its own,
//! `<cache_path>cef_cache/<plugin pid>` ("set_user_data_path" in
//! indra/media_plugins/cef/media_plugin_cef.cpp), and no later process reads
//! it again. The Second Life viewer and Firestorm remove these profiles only
//! at the next start (LLAppViewer::purgeCefStaleCaches,
//! indra/newview/llappviewer.cpp; the viewer's `media/cef_cache.rs`), so a
//! long session fills the disk: every prim media loaded again as the camera
//! moves, every web window or profile page opened, leaves a profile of up to
//! hundreds of MB (more than 32 GB reported after one session). Aurora
//! removes each profile once its plugin process has ended, off the UI
//! thread; the start-up purge stays for what the exit or a crash leaves.
//!
//! Like the start-up purge, the profile is renamed `<pid>_old` first, then
//! deleted: Windows refuses the rename while a process holds files in it
//! (Chromium's helper processes for a moment after the plugin, or a new
//! plugin that got the same pid), so a profile in use is never emptied
//! under its browser, and the start-up purge deletes what a removal cut
//! short leaves under that name. Linux and macOS rename a folder whatever
//! is open in it: there a profile whose pid runs again is left alone.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long Chromium's helper processes may keep files of the profile once
/// the plugin process has ended.
const RELEASE_TIMEOUT: Duration = Duration::from_secs(20);
const RETRY: Duration = Duration::from_millis(500);

/// The profile of one web page plugin's process: dropped once that process
/// has ended, which removes the profile on a thread of its own.
pub(crate) struct Profile {
    dir: PathBuf,
    pid: u32,
}

impl Profile {
    /// The profile MediaPluginCEF makes for the process `pid` from the cache
    /// path it is given: it appends `cef_cache`, the system's separator and
    /// its pid. None without a cache path: the plugin then writes in its own
    /// folder, which is not the viewer's cache.
    pub(crate) fn of(cache_path: &str, pid: u32) -> Option<Profile> {
        (!cache_path.is_empty()).then(|| Profile {
            dir: PathBuf::from(format!("{cache_path}cef_cache")).join(pid.to_string()),
            pid,
        })
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let (dir, pid) = (std::mem::take(&mut self.dir), self.pid);
        let spawned = std::thread::Builder::new()
            .name("media profile removal".into())
            .spawn(move || remove(&dir, pid, RELEASE_TIMEOUT));
        if let Err(e) = spawned {
            log::warn!("media: no thread to remove a browser profile ({e}), it is removed at the next start");
        }
    }
}

fn with_old(dir: &Path) -> PathBuf {
    let mut name = dir.file_name().unwrap_or_default().to_os_string();
    name.push("_old");
    dir.with_file_name(name)
}

fn removed(dir: &Path) -> bool {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound || !dir.exists(),
    }
}

/// Set `dir`, the profile of the ended process `pid`, aside and delete it,
/// trying again until `timeout` while something still holds its files.
/// Returns whether it is gone.
fn remove(dir: &Path, pid: u32, timeout: Duration) -> bool {
    let old = with_old(dir);
    let deadline = Instant::now() + timeout;
    let mut renamed = false;
    loop {
        if pid_runs(pid) {
            // a new process got the pid: the profile is its own now
            log::info!("media: a browser profile is in use again, it is removed at the next start");
            return false;
        }
        // an earlier removal of the same name, cut short, goes first: the
        // rename does not replace it
        if removed(&old) {
            let gone = match std::fs::rename(dir, &old) {
                Ok(()) => {
                    renamed = true;
                    removed(&old)
                }
                // never written, or set aside by an earlier try
                Err(e) => e.kind() == std::io::ErrorKind::NotFound && !dir.exists(),
            };
            if gone {
                if renamed {
                    log::info!("media: browser profile of an ended plugin removed");
                }
                return true;
            }
        }
        if Instant::now() >= deadline {
            log::info!("media: a browser profile is still in use, it is removed at the next start");
            return false;
        }
        std::thread::sleep(RETRY);
    }
}

/// Whether a process with this pid runs. Ours has been reaped by now, so
/// one that runs is another. Windows needs no check: the rename fails
/// while that process holds files in the profile.
#[cfg(unix)]
fn pid_runs(pid: u32) -> bool {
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

#[cfg(not(unix))]
fn pid_runs(_pid: u32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pid far above any pid_max: no process runs with it on Unix.
    const ENDED: u32 = 2_147_483_001;

    fn root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-cef-profile-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn profile(cache: &Path, name: &str) -> PathBuf {
        let dir = cache.join(name);
        std::fs::create_dir_all(dir.join("Default").join("Cache")).expect("profile");
        std::fs::write(dir.join("Default").join("Cache").join("data_0"), b"page").expect("file");
        dir
    }

    #[test]
    fn the_profile_is_where_the_plugin_makes_it() {
        let root = root("path");
        // the viewer's cache path ends with the separator (media::browser_settings)
        let cache_path = format!("{}{}", root.display(), std::path::MAIN_SEPARATOR);
        let p = Profile::of(&cache_path, ENDED).expect("profile");
        assert_eq!(p.dir, root.join("cef_cache").join(ENDED.to_string()));
        assert!(Profile::of("", ENDED).is_none(), "no cache path: not the viewer's folder");
    }

    #[test]
    fn the_profile_of_an_ended_plugin_is_removed_and_the_others_stay() {
        let root = root("ended");
        let cache = root.join("cef_cache");
        let ended = profile(&cache, &ENDED.to_string());
        let other = profile(&cache, "2147483002");
        // what an earlier removal of the same name left
        let left = profile(&cache, &format!("{ENDED}_old"));
        assert!(remove(&ended, ENDED, Duration::from_secs(5)));
        assert!(!ended.exists() && !left.exists());
        assert!(other.join("Default").join("Cache").join("data_0").is_file(), "only its own profile");
        // a plugin that never wrote its profile
        assert!(remove(&cache.join("2147483003"), 2_147_483_003, Duration::ZERO));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_dropped_profile_is_removed() {
        let root = root("drop");
        let cache_path = format!("{}{}", root.display(), std::path::MAIN_SEPARATOR);
        let dir = profile(&root.join("cef_cache"), &ENDED.to_string());
        drop(Profile::of(&cache_path, ENDED));
        let deadline = Instant::now() + Duration::from_secs(10);
        while dir.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A process holding a file of the profile, as Chromium's helpers do for
    /// a moment, or a new plugin that got the same pid: the rename fails and
    /// nothing in the profile is deleted.
    #[cfg(windows)]
    #[test]
    fn a_profile_held_open_is_left_whole() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        let root = root("held");
        let dir = profile(&root.join("cef_cache"), "1234");
        std::fs::write(dir.join("Cookies"), b"db").expect("file");
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(dir.join("Cookies"))
            .expect("open");
        assert!(!remove(&dir, 1234, Duration::from_millis(600)));
        assert!(dir.join("Default").join("Cache").join("data_0").is_file(), "nothing deleted");
        drop(held);
        assert!(remove(&dir, 1234, Duration::from_secs(5)), "removed once let go");
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn the_profile_of_a_running_pid_is_left_alone() {
        let root = root("reused");
        // a process runs with that pid (our own stands in for it)
        let pid = std::process::id();
        let dir = profile(&root.join("cef_cache"), &pid.to_string());
        assert!(!remove(&dir, pid, Duration::from_secs(5)));
        assert!(dir.join("Default").join("Cache").join("data_0").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }
}
