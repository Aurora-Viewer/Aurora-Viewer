// Original copyright notices of the code this file ports or follows, from the
// Firestorm and Alchemy sources (indra/):
//   [Firestorm] newview/llappviewer.cpp, newview/llappviewer.h
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] newview/llappviewer.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The cache folder chosen in the preferences (Legacy Viewer: CacheLocation
//! / NewCacheLocation, LLAppViewer::initCache in llappviewer.cpp, originally
//! LGPL 2.1). Like there, a new folder applies at the next start, and the
//! cache left in the previous folder is then removed (it is not moved).
//!
//! The choice is read from the settings file at startup, before anything
//! touches the cache (`init`, from main), so that every `settings::cache_dir`
//! of the run gives the same folder. The viewer writes in a folder of its own
//! inside the chosen one, so removing the previous cache never touches the
//! user's other files; a marker in the settings folder remembers which cache
//! was used last.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// The viewer's folder inside the chosen one.
pub const ROOT_NAME: &str = "AuroraViewerCache";
/// The cache used by the last run (in the settings folder).
const MARKER: &str = "cache_location.txt";

/// The chosen folder of this run (None: the default one).
static CHOSEN: OnceLock<Option<PathBuf>> = OnceLock::new();

/// The demo's scripted folder choice (`AURORA_DEMO_CACHE_MOVE`), held from
/// the launch: the settings file keeps the folder it had (`ScriptedHold`).
static SCRIPTED: OnceLock<ScriptedHold> = OnceLock::new();

/// The folder `AURORA_DEMO_CACHE_MOVE` chooses, and the location the
/// settings file held at the launch. While the settings hold the
/// scenario's own choice, every save writes the held location in place of
/// it, whatever replaced the settings in the meantime (Debug Settings, a
/// backup restored, Reset everything), so the demo's settings, shared by
/// every worktree, never move their cache. The scenario's choice is told
/// apart from the user's by where it came from, not by its path alone
/// (`picked`): a folder chosen by hand is saved as usual, the scripted
/// folder itself included.
#[derive(Debug)]
pub struct ScriptedHold {
    pub scripted: String,
    pub stored: String,
    /// The last cache folder picked was the scripted folder, picked by hand
    /// (the folder dialog): from then on that path is the user's choice.
    by_hand: AtomicBool,
}

impl ScriptedHold {
    pub fn new(scripted: impl Into<String>, stored: impl Into<String>) -> Self {
        ScriptedHold {
            scripted: scripted.into(),
            stored: stored.into(),
            by_hand: AtomicBool::new(false),
        }
    }

    /// `location` is the scenario's own choice: its folder, not picked by
    /// hand since.
    pub fn holds(&self, location: &str) -> bool {
        location == self.scripted && !self.by_hand.load(Ordering::Relaxed)
    }

    /// The location to write in place of `location`.
    pub fn saved<'a>(&'a self, location: &'a str) -> &'a str {
        if self.holds(location) { &self.stored } else { location }
    }

    /// A cache folder picked, by the user (`by_hand`: the folder dialog,
    /// Default folder) or by the scenario. The scripted folder picked by
    /// hand becomes the user's own choice; any other pick leaves that path
    /// the scenario's, so that it is held again if it comes back without a
    /// pick (an undo, Debug Settings): the shared file is never moved
    /// unless the user picked that folder last.
    pub fn picked(&self, location: &str, by_hand: bool) {
        self.by_hand.store(by_hand && location == self.scripted, Ordering::Relaxed);
    }
}

/// A cache folder picked (`ScriptedHold::picked`), in a run with a
/// scripted demo choice; nothing otherwise.
pub fn picked(location: &str, by_hand: bool) {
    if let Some(hold) = SCRIPTED.get() {
        hold.picked(location, by_hand);
    }
}

/// The scripted demo choice of this run, if any (`init`).
pub fn scripted_hold() -> Option<&'static ScriptedHold> {
    SCRIPTED.get()
}

/// The folder `AURORA_DEMO_CACHE_MOVE` chooses in the demo, as the app
/// gives it to the settings (`App::set_folder`).
pub fn scripted_folder() -> Option<String> {
    std::env::var_os("AURORA_DEMO")?;
    std::env::var_os("AURORA_DEMO_CACHE_MOVE")
        .filter(|f| !f.is_empty())
        .map(|f| f.to_string_lossy().into_owned())
}

/// The cache root for a choice of the settings ("" = the default folder),
/// before the demo's own subfolder.
pub fn root_for(chosen: &str) -> Option<PathBuf> {
    let chosen = chosen.trim();
    (!chosen.is_empty()).then(|| Path::new(chosen).join(ROOT_NAME))
}

/// The chosen root of this run, once `init` ran.
pub fn chosen() -> Option<&'static Path> {
    CHOSEN.get().and_then(|c| c.as_deref())
}

/// The viewer's own folder in each folder chosen for the cache: this run's
/// and the one `next` (the settings) names. Never a chosen folder itself,
/// which is the user's. Then, apart, the last run's when it is another one
/// (the marker), which a change of folder leaves until the next start: the
/// marker says where a cache was, not whose that folder is by now.
pub fn own_roots(next: &str) -> (Vec<PathBuf>, Option<PathBuf>) {
    let last = std::fs::read_to_string(crate::settings::config_dir().join(MARKER)).ok();
    told_apart(chosen(), next, last.as_deref())
}

fn told_apart(in_use: Option<&Path>, next: &str, last: Option<&str>) -> (Vec<PathBuf>, Option<PathBuf>) {
    let known = own_roots_from(in_use, next, None);
    let previous = own_roots_from(in_use, next, last).into_iter().find(|root| !known.contains(root));
    (known, previous)
}

fn own_roots_from(in_use: Option<&Path>, next: &str, last: Option<&str>) -> Vec<PathBuf> {
    let last = last.map(|root| without_demo(Path::new(root.trim())).to_path_buf());
    let mut out = Vec::new();
    for root in in_use.map(Path::to_path_buf).into_iter().chain(root_for(next)).chain(last) {
        if root.file_name().is_some_and(|name| name == ROOT_NAME) && !out.contains(&root) {
            out.push(root);
        }
    }
    out
}

/// A cache root without the demo's own subfolder.
fn without_demo(root: &Path) -> &Path {
    if root.file_name().is_some_and(|name| name == "demo") {
        root.parent().unwrap_or(root)
    } else {
        root
    }
}

/// The cache root a move waits for: the one `location` names (the default
/// root for ""), when it is not the root in use. Firestorm's and Alchemy's
/// NewCacheLocation that differs from CacheLocation, which initCache
/// (llappviewer.cpp) applies at the next start.
pub fn pending(location: &str) -> Option<PathBuf> {
    pending_from(root_for(location), chosen())
}

fn pending_from(wanted: Option<PathBuf>, in_use: Option<&Path>) -> Option<PathBuf> {
    (wanted.as_deref() != in_use).then(|| wanted.unwrap_or_else(crate::settings::default_cache_root))
}

/// A folder as the user reads it: Windows' verbatim prefix taken off, a
/// drive path (`\\?\C:\…` → `C:\…`) and a network share
/// (`\\?\UNC\server\share` → `\\server\share`) alike.
pub fn display(path: &Path) -> String {
    let text = path.display().to_string();
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{share}")
    } else if let Some(local) = text.strip_prefix(r"\\?\") {
        local.to_owned()
    } else {
        text
    }
}

/// Reads the choice from the settings file, checks the folder can be
/// written (else the default folder is used, like initCache's fallback),
/// and removes the cache the previous run used when it was elsewhere.
pub fn init() {
    let wanted = crate::settings::Settings::saved_text("cache_location");
    // held before anything of the demo changes the settings
    if let Some(scripted) = scripted_folder() {
        let _ = SCRIPTED.set(ScriptedHold::new(scripted, wanted.clone()));
    }
    let chosen = root_for(&wanted).filter(|root| match std::fs::create_dir_all(root) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("cache folder not usable ({e}): the default one is used");
            false
        }
    });
    let _ = CHOSEN.set(chosen);
    let now = crate::settings::cache_dir();
    log::info!("cache folder: {}", now.display());
    let marker = crate::settings::config_dir().join(MARKER);
    let last = std::fs::read_to_string(&marker).ok().map(|s| PathBuf::from(s.trim()));
    let unchanged = last.as_deref() == Some(now.as_path());
    if let Some(last) = last.filter(|l| !l.as_os_str().is_empty() && *l != now)
        && is_ours(&last)
    {
        log::info!("cache folder changed: the previous cache is removed");
        let _ = std::thread::Builder::new().name("aurora-cache-purge".into()).spawn(move || {
            if let Err(e) = std::fs::remove_dir_all(&last)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("previous cache not removed: {e}");
            }
        });
    }
    // written on the disk (a marker emptied by a reset forgot the folder,
    // #1809), only when it changes: this runs before the window shows
    if unchanged {
        return;
    }
    if let Some(dir) = marker.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = crate::atomic_file::write(&marker, now.to_string_lossy().as_bytes()) {
        log::warn!("cache folder marker not written: {e}");
    }
}

/// A cache root the viewer made: the default folder, or its own folder in a
/// chosen one (with the demo's subfolder). Anything else is never removed.
fn is_ours(root: &Path) -> bool {
    let root = without_demo(root);
    root.file_name().is_some_and(|n| n == ROOT_NAME) || crate::settings::default_cache_dirs().iter().any(|d| d == root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_folder_gets_the_viewers_own_folder_inside() {
        assert_eq!(root_for(""), None);
        assert_eq!(root_for("   "), None);
        assert_eq!(root_for("D:\\Games"), Some(Path::new("D:\\Games").join(ROOT_NAME)));
    }

    #[test]
    fn the_removal_names_the_viewers_own_folder_in_every_folder_chosen() {
        let (used, next, last) = (Path::new("used"), Path::new("next"), Path::new("last"));
        let marker = last.join(ROOT_NAME).join("demo");
        assert_eq!(
            own_roots_from(Some(&used.join(ROOT_NAME)), "next", marker.to_str()),
            [used.join(ROOT_NAME), next.join(ROOT_NAME), last.join(ROOT_NAME)]
        );
        // the command line knows no folder in use: a folder changed before
        // the viewer was quit is in the marker alone
        assert_eq!(own_roots_from(None, "", marker.to_str()), [last.join(ROOT_NAME)]);
        // the same folder once
        let same = used.join(ROOT_NAME);
        assert_eq!(own_roots_from(Some(&same), "used", same.to_str()), std::slice::from_ref(&same));
        // the default folder has its own row, and no other folder is ours
        assert!(own_roots_from(None, " ", Some("some/default/cache")).is_empty());
        assert!(own_roots_from(None, "", Some("")).is_empty());
    }

    #[test]
    fn the_last_runs_folder_is_told_apart_from_the_ones_in_use() {
        let (used, last) = (Path::new("used").join(ROOT_NAME), Path::new("last").join(ROOT_NAME));
        assert_eq!(
            told_apart(None, "used", last.join("demo").to_str()),
            (vec![used.clone()], Some(last.clone()))
        );
        assert_eq!(told_apart(Some(&used), "", last.to_str()), (vec![used.clone()], Some(last)));
        // the usual case: the last run used the same folder, or the default
        assert_eq!(told_apart(None, "used", used.to_str()), (vec![used.clone()], None));
        assert_eq!(told_apart(Some(&used), "used", Some("some/default/cache")), (vec![used], None));
    }

    #[test]
    fn a_move_waits_only_for_another_folder_than_the_one_in_use() {
        let mine = Path::new("D:\\Games").join(ROOT_NAME);
        let other = Path::new("E:\\Cache").join(ROOT_NAME);
        assert_eq!(pending_from(None, None), None, "the default folder, in use");
        assert_eq!(pending_from(Some(mine.clone()), Some(&mine)), None, "the chosen folder, in use");
        assert_eq!(pending_from(Some(other.clone()), Some(&mine)), Some(other.clone()));
        assert_eq!(pending_from(Some(other.clone()), None), Some(other));
        assert_eq!(
            pending_from(None, Some(&mine)),
            Some(crate::settings::default_cache_root()),
            "back to the default folder"
        );
    }

    #[test]
    fn folders_read_without_the_verbatim_prefix() {
        assert_eq!(display(Path::new(r"\\?\D:\Games\AuroraViewerCache")), r"D:\Games\AuroraViewerCache");
        assert_eq!(display(Path::new(r"\\?\UNC\server\share\cache")), r"\\server\share\cache");
        assert_eq!(display(Path::new(r"\\server\share")), r"\\server\share");
        assert_eq!(display(Path::new("/home/someone/cache")), "/home/someone/cache");
    }

    #[test]
    fn the_scripted_demo_folder_alone_is_held() {
        let hold = ScriptedHold::new("/tmp/demo-cache", "");
        assert_eq!(hold.saved("/tmp/demo-cache"), "", "the scenario's folder: the file keeps its own");
        assert_eq!(
            hold.saved("/a/folder/picked"),
            "/a/folder/picked",
            "a folder picked by hand is saved"
        );
        assert_eq!(hold.saved(""), "", "the default folder, chosen by hand");
    }

    #[test]
    fn the_scripted_folder_picked_by_hand_is_the_users() {
        let hold = ScriptedHold::new("/tmp/demo-cache", "/the/file/s");
        hold.picked("/tmp/demo-cache", false);
        assert_eq!(hold.saved("/tmp/demo-cache"), "/the/file/s", "the scenario's pick: held");
        hold.picked("/tmp/demo-cache", true);
        assert_eq!(
            hold.saved("/tmp/demo-cache"),
            "/tmp/demo-cache",
            "the same path picked by hand: saved"
        );
        // another folder picked: the scripted path is the scenario's again,
        // held if it comes back without a pick (an undo)
        hold.picked("/elsewhere", true);
        assert_eq!(hold.saved("/elsewhere"), "/elsewhere");
        assert_eq!(hold.saved("/tmp/demo-cache"), "/the/file/s");
        hold.picked("/tmp/demo-cache", true);
        hold.picked("", true);
        assert_eq!(hold.saved("/tmp/demo-cache"), "/the/file/s", "after Default folder");
        hold.picked("/tmp/demo-cache", true);
        hold.picked("/tmp/demo-cache", false);
        assert_eq!(hold.saved("/tmp/demo-cache"), "/the/file/s", "the scenario's pick again: held");
    }

    #[test]
    fn only_the_viewers_own_folders_are_removed() {
        let mine = Path::new("D:\\Games").join(ROOT_NAME);
        assert!(is_ours(&mine));
        assert!(is_ours(&mine.join("demo")));
        assert!(!is_ours(Path::new("D:\\Games")));
        assert!(!is_ours(Path::new("D:\\Games\\demo")));
        for d in crate::settings::default_cache_dirs() {
            assert!(is_ours(&d));
        }
    }
}
