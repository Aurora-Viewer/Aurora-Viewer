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
//! The profile is named after a pid, and a later plugin can get the same
//! pid, so its profile would have the same name:
//! - the end of the process must be confirmed (it was reaped) before its
//!   profile is touched; a process let go without that keeps its profile for
//!   the start-up purge;
//! - every web page plugin this viewer launches is registered under its pid
//!   in the same lock as its launch, and a profile is set aside only under
//!   that lock and only while no plugin of ours runs with its pid: a new
//!   plugin either gets its pid after the rename and makes a fresh profile,
//!   or is seen and keeps it;
//! - like the start-up purge, the profile is renamed `<pid>_old` first, then
//!   deleted outside the lock: Windows refuses the rename while a process
//!   holds files in it (Chromium's helper processes for a moment after the
//!   plugin, another viewer's plugin that got the same pid), and the start-up
//!   purge deletes what a removal cut short leaves under that name. Linux
//!   and macOS rename a folder whatever is open in it: there a profile whose
//!   pid runs again, in another viewer too, is left alone.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long Chromium's helper processes may keep files of the profile once
/// the plugin process has ended.
const RELEASE_TIMEOUT: Duration = Duration::from_secs(20);
const RETRY: Duration = Duration::from_millis(500);

/// The pids of the web page plugins this viewer launched whose end has not
/// been handled yet, one entry per launch. Held around each launch and each
/// rename of a profile.
static LAUNCHED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn registry() -> std::sync::MutexGuard<'static, Vec<u32>> {
    LAUNCHED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Launch a web page plugin, registered under its pid in the same lock.
pub(crate) fn spawn(cmd: &mut Command) -> std::io::Result<(Child, Profile)> {
    let mut launched = registry();
    let child = cmd.spawn()?;
    let pid = child.id();
    launched.push(pid);
    Ok((
        child,
        Profile {
            pid,
            dir: None,
            ended: false,
        },
    ))
}

/// The profile MediaPluginCEF makes for the process `pid` from the cache path
/// it is given: it appends `cef_cache`, the system's separator and its pid.
/// None without a cache path: the plugin then writes in its own folder, which
/// is not the viewer's cache.
fn profile_dir(cache_path: &str, pid: u32) -> Option<PathBuf> {
    (!cache_path.is_empty()).then(|| PathBuf::from(format!("{cache_path}cef_cache")).join(pid.to_string()))
}

/// A web page plugin's process and its profile: dropped once the process has
/// ended, which removes the profile on a thread of its own when the end was
/// confirmed.
pub(crate) struct Profile {
    pid: u32,
    /// None until the plugin is told its cache path.
    dir: Option<PathBuf>,
    /// The process was reaped: its pid may be given to another one now.
    ended: bool,
}

impl Profile {
    /// The profile is made under `cache_path` (MediaPlugin's
    /// "set_user_data_path").
    pub(crate) fn set_cache_path(&mut self, cache_path: &str) {
        self.dir = profile_dir(cache_path, self.pid);
    }

    /// The process was reaped.
    pub(crate) fn ended(&mut self) {
        self.ended = true;
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let pid = self.pid;
        {
            let mut launched = registry();
            if let Some(i) = launched.iter().position(|p| *p == pid) {
                launched.swap_remove(i);
            }
        }
        let Some(dir) = self.dir.take() else {
            return;
        };
        if !self.ended {
            log::info!("media: a browser plugin was let go before its end was seen, its profile is removed at the next start");
            return;
        }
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

enum SetAside {
    Renamed,
    /// Never written, or set aside by an earlier try.
    Gone,
    /// A process holds files in it: tried again.
    Held,
    /// Another plugin runs with the pid: the profile is its own now.
    Taken,
}

/// Rename `dir` to `old`, under the launch lock, unless a plugin with `pid`
/// runs.
fn set_aside(dir: &Path, old: &Path, pid: u32) -> SetAside {
    let launched = registry();
    if launched.contains(&pid) || pid_runs(pid) {
        return SetAside::Taken;
    }
    match std::fs::rename(dir, old) {
        Ok(()) => SetAside::Renamed,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !dir.exists() => SetAside::Gone,
        Err(_) => SetAside::Held,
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
        // an earlier removal of the same name, cut short, goes first (the
        // rename does not replace it), and outside the lock
        if removed(&old) {
            if renamed {
                // set aside by an earlier try, and now deleted
                log::info!("media: browser profile of an ended plugin removed");
                return true;
            }
            match set_aside(dir, &old, pid) {
                SetAside::Taken => {
                    log::info!("media: a browser profile is in use again, it is removed at the next start");
                    return false;
                }
                SetAside::Renamed => {
                    renamed = true;
                    if removed(&old) {
                        log::info!("media: browser profile of an ended plugin removed");
                        return true;
                    }
                }
                SetAside::Gone => return true,
                SetAside::Held => {}
            }
        }
        if Instant::now() >= deadline {
            log::info!("media: a browser profile is still in use, it is removed at the next start");
            return false;
        }
        std::thread::sleep(RETRY);
    }
}

/// Whether a process with this pid runs: another viewer's plugin, once ours
/// was reaped. Windows needs no check: the rename fails while that process
/// holds files in the profile.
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

    // pids far above any pid_max: no process runs with them on Unix, and
    // each test has its own, as the launch registry is shared
    const PATH: u32 = 2_147_483_001;
    const ENDED: u32 = 2_147_483_002;
    const OTHER: u32 = 2_147_483_003;
    const NEVER_WRITTEN: u32 = 2_147_483_004;
    const DROPPED: u32 = 2_147_483_005;
    const LET_GO: u32 = 2_147_483_006;
    const REUSED: u32 = 2_147_483_007;

    fn root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-cef-profile-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn cache_path(root: &Path) -> String {
        // the viewer's cache path ends with the separator (media::browser_settings)
        format!("{}{}", root.display(), std::path::MAIN_SEPARATOR)
    }

    fn profile(cache: &Path, name: &str) -> PathBuf {
        let dir = cache.join(name);
        std::fs::create_dir_all(dir.join("Default").join("Cache")).expect("profile");
        std::fs::write(dir.join("Default").join("Cache").join("data_0"), b"page").expect("file");
        dir
    }

    /// What `spawn` returns for a plugin of `pid`, without a process.
    fn launch(pid: u32) -> Profile {
        registry().push(pid);
        Profile {
            pid,
            dir: None,
            ended: false,
        }
    }

    fn gone(dir: &Path) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while dir.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        !dir.exists()
    }

    #[test]
    fn the_profile_is_where_the_plugin_makes_it() {
        let root = root("path");
        assert_eq!(
            profile_dir(&cache_path(&root), PATH),
            Some(root.join("cef_cache").join(PATH.to_string()))
        );
        assert_eq!(profile_dir("", PATH), None, "no cache path: not the viewer's folder");
    }

    #[test]
    fn the_profile_of_an_ended_plugin_is_removed_and_the_others_stay() {
        let root = root("ended");
        let cache = root.join("cef_cache");
        let ended = profile(&cache, &ENDED.to_string());
        let other = profile(&cache, &OTHER.to_string());
        // what an earlier removal of the same name left
        let left = profile(&cache, &format!("{ENDED}_old"));
        assert!(remove(&ended, ENDED, Duration::from_secs(5)));
        assert!(!ended.exists() && !left.exists());
        assert!(other.join("Default").join("Cache").join("data_0").is_file(), "only its own profile");
        // a plugin that never wrote its profile
        assert!(remove(&cache.join(NEVER_WRITTEN.to_string()), NEVER_WRITTEN, Duration::ZERO));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_profile_goes_once_the_end_of_its_plugin_is_confirmed() {
        let root = root("drop");
        let cache = root.join("cef_cache");
        let dir = profile(&cache, &DROPPED.to_string());
        let mut p = launch(DROPPED);
        p.set_cache_path(&cache_path(&root));
        p.ended();
        drop(p);
        assert!(gone(&dir));
        assert!(!registry().contains(&DROPPED), "no longer registered");
        // let go before its end was seen (its exit thread could not start,
        // or the wait failed): the process may still run, the profile stays
        let dir = profile(&cache, &LET_GO.to_string());
        let mut p = launch(LET_GO);
        p.set_cache_path(&cache_path(&root));
        drop(p);
        std::thread::sleep(Duration::from_millis(300));
        assert!(dir.join("Default").join("Cache").join("data_0").is_file());
        assert!(!registry().contains(&LET_GO));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A new plugin of ours got the pid of one that ended, before the
    /// profile was set aside: the profile is the new plugin's now.
    #[test]
    fn a_plugin_launched_again_with_the_pid_keeps_the_profile() {
        let root = root("reused");
        let cache = root.join("cef_cache");
        let dir = profile(&cache, &REUSED.to_string());
        let mut first = launch(REUSED);
        first.set_cache_path(&cache_path(&root));
        first.ended();
        let second = launch(REUSED);
        drop(first);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!remove(&dir, REUSED, Duration::from_secs(5)));
        assert!(dir.join("Default").join("Cache").join("data_0").is_file(), "nothing deleted");
        // once that one has ended too, the profile goes
        drop(second);
        assert!(remove(&dir, REUSED, Duration::from_secs(5)));
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A process holding a file of the profile, as Chromium's helpers do for
    /// a moment, or another viewer's plugin that got the same pid: the rename
    /// fails and nothing in the profile is deleted.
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
        let root = root("running");
        // another viewer's plugin runs with that pid (our own stands in for it)
        let pid = std::process::id();
        let dir = profile(&root.join("cef_cache"), &pid.to_string());
        assert!(!remove(&dir, pid, Duration::from_secs(5)));
        assert!(dir.join("Default").join("Cache").join("data_0").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }
}
