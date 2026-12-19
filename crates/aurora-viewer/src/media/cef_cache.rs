// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llappviewer.cpp, newview/llappviewer.h,
//   media_plugins/cef/media_plugin_cef.cpp
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Hecklezz (FS:TJ, CEF cache purge thread)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The shared browser cache emptied at every start, like the Legacy Viewer.
//!
//! The CEF plugin gives each of its processes a profile of its own,
//! `<cache_path>cef_cache/<plugin pid>` ("set_user_data_path" in
//! indra/media_plugins/cef/media_plugin_cef.cpp): every prim media, web
//! window or profile page of every session leaves a full Chromium profile
//! there, and no later process reads it again. Left alone they grow without
//! bound (#1714: 92 GB in 770,000 files).
//!
//! Port of LLAppViewer::startCefCachePurge and FSCefCachePurgeThread
//! (indra/newview/llappviewer.cpp, originally LGPL 2.1): at start, before any
//! browser, each
//! profile of an earlier run is renamed `<pid>_old`, and a background thread
//! then deletes everything renamed, so a large cache never slows the start.
//! A purge cut short by the exit carries on at the next start.
//!
//! Aurora gives each plugin a folder of its own instead,
//! `<cache_path><viewer pid>-<n>/`, removed as soon as its process has ended
//! (`aurora-media/src/cef_profile.rs`, an Aurora addition: one session alone
//! can leave more than 32 GB), and [`purge`] also removes the ones no running
//! viewer holds: those of plugins still running at the exit or a crash, and
//! those a removal could not finish. What is left in the shared `cef_cache`
//! is the profiles of earlier versions, and of a plugin that could not get a
//! folder of its own.
//!
//! On Windows the whole `cef_cache` folder is renamed `cef_cache_old` first;
//! when that fails (another running viewer holds files in it, or an
//! unfinished purge left the old one), each profile folder is renamed
//! instead, and the ones in use refuse it and stay where they are.
//!
//! Linux and macOS rename a folder whatever is open in it, so the rename of
//! the whole folder would also take the live profiles of another running
//! viewer, and the purge would delete them under it (the Legacy Viewer has
//! the same gap). There the whole folder is never renamed, and a profile is
//! set aside only when no process with its pid runs.

use std::path::{Path, PathBuf};

/// The folder the plugin appends to the cache path it is given.
pub const DIR: &str = "cef_cache";
const OLD: &str = "_old";

fn is_old(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n.to_string_lossy().ends_with(OLD))
}

fn with_old(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(OLD);
    path.with_file_name(name)
}

/// Rename the profiles of the earlier runs under `root` (the browsers'
/// cache path) so that [`purge`] deletes them. Cheap: renames only, called
/// on the main thread before the first browser starts.
pub fn set_aside(root: &Path) {
    let cache = root.join(DIR);
    if !cache.is_dir() || set_aside_whole(&cache) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(&cache) else {
        return;
    };
    for dir in entries.flatten().map(|e| e.path()) {
        // a profile another viewer still uses stays: Windows refuses its
        // rename, elsewhere its plugin still runs
        if dir.is_dir() && !is_old(&dir) && !in_use(&dir) {
            let _ = std::fs::rename(&dir, with_old(&dir));
        }
    }
}

/// Windows refuses to rename a folder that holds files in use.
#[cfg(not(unix))]
fn set_aside_whole(cache: &Path) -> bool {
    std::fs::rename(cache, with_old(cache)).is_ok()
}

/// Unix renames it anyway, profiles of running viewers included: never.
#[cfg(unix)]
fn set_aside_whole(_cache: &Path) -> bool {
    false
}

/// Whether the plugin that owns this profile, named after its pid, still
/// runs. On Windows the rename itself tells. A pid reused since by another
/// process keeps a dead profile until a later start: nothing is lost.
#[cfg(unix)]
fn in_use(profile: &Path) -> bool {
    profile
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.parse::<libc::pid_t>().ok())
        .is_some_and(super::process_runs)
}

#[cfg(not(unix))]
fn in_use(_profile: &Path) -> bool {
    false
}

/// Delete what [`set_aside`] renamed, now or at an earlier start, and the
/// plugins' own folders no running viewer holds. Slow on a large cache: run
/// off the main thread.
pub fn purge(root: &Path) {
    let cache = root.join(DIR);
    let mut stale: Vec<PathBuf> = vec![with_old(&cache)];
    if let Ok(entries) = std::fs::read_dir(&cache) {
        stale.extend(entries.flatten().map(|e| e.path()).filter(|p| is_old(p)));
    }
    let mut removed = 0usize;
    for dir in stale.iter().filter(|d| d.is_dir()) {
        match std::fs::remove_dir_all(dir) {
            Ok(()) => removed += 1,
            Err(e) => log::warn!("browser cache: could not remove an old profile ({e}), it is tried again at the next start"),
        }
    }
    if removed > 0 {
        log::info!("browser cache: {removed} old profile folder(s) removed");
    }
    // the folders of their own (cef_profile.rs)
    aurora_media::sweep_browser_profiles(root);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-cef-cache-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn profile(cache: &Path, pid: &str) -> PathBuf {
        let dir = cache.join(pid);
        std::fs::create_dir_all(dir.join("Default").join("Cache")).expect("profile");
        std::fs::write(dir.join("Default").join("Cache").join("data_0"), b"page").expect("file");
        dir
    }

    #[cfg(not(unix))]
    #[test]
    fn the_earlier_profiles_are_deleted_at_start() {
        let root = root("whole");
        let cache = root.join(DIR);
        profile(&cache, "1234");
        profile(&cache, "5678");
        set_aside(&root);
        assert!(!cache.exists(), "the whole folder is set aside");
        assert!(root.join("cef_cache_old").join("1234").is_dir());
        purge(&root);
        assert!(!root.join("cef_cache_old").exists());
        // what the plugin of this run then creates is left alone
        let live = profile(&cache, "4321");
        purge(&root);
        assert!(live.is_dir());
        let _ = std::fs::remove_dir_all(&root);
    }

    // plugin ids far above any pid_max: no process runs with them on Unix
    #[test]
    fn without_the_whole_folder_each_profile_is_set_aside() {
        let root = root("each");
        let cache = root.join(DIR);
        // an unfinished purge left the old folder: the rename of the whole
        // folder fails, as it does when another viewer holds files in it
        // (on Unix it is never tried)
        let unfinished = profile(&root.join("cef_cache_old"), "2147483001");
        let a = profile(&cache, "2147483002");
        let left = profile(&cache, "2147483003_old");
        std::fs::write(cache.join("stray.txt"), b"x").expect("file");
        set_aside(&root);
        assert!(!a.exists() && cache.join("2147483002_old").is_dir());
        assert!(
            left.is_dir() && !cache.join("2147483003_old_old").exists(),
            "an old folder is not renamed again"
        );
        purge(&root);
        assert!(!unfinished.exists() && !root.join("cef_cache_old").exists());
        assert!(!cache.join("2147483002_old").exists() && !left.exists());
        assert!(cache.join("stray.txt").is_file(), "only profile folders are touched");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn the_profile_of_a_running_plugin_is_kept() {
        let root = root("live");
        let cache = root.join(DIR);
        // another viewer's plugin, still running (our own pid stands in for
        // it), and the profile of a plugin that has exited
        let live = profile(&cache, &std::process::id().to_string());
        let gone = profile(&cache, "2147483000");
        set_aside(&root);
        assert!(cache.is_dir() && !root.join("cef_cache_old").exists(), "the whole folder stays");
        assert!(live.is_dir() && !gone.exists() && cache.join("2147483000_old").is_dir());
        purge(&root);
        assert!(live.join("Default").join("Cache").join("data_0").is_file());
        assert!(!cache.join("2147483000_old").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn nothing_to_do_without_a_cache() {
        let root = root("none");
        set_aside(&root);
        purge(&root);
        assert!(!root.exists());
    }
}
