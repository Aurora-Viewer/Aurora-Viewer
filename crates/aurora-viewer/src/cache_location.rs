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
/// settings file held at the launch. Every save writes the held location
/// in place of the scripted folder, whatever replaced the settings in the
/// meantime (Debug Settings, a backup restored, Reset everything), so the
/// demo's settings, shared by every worktree, never move their cache. A
/// folder chosen by hand is not the scripted one and is saved as usual.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptedHold {
    pub scripted: String,
    pub stored: String,
}

impl ScriptedHold {
    /// The location to write in place of `location`.
    pub fn saved<'a>(&'a self, location: &'a str) -> &'a str {
        if location == self.scripted { &self.stored } else { location }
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
        let _ = SCRIPTED.set(ScriptedHold {
            scripted,
            stored: wanted.clone(),
        });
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
    let root = if root.file_name().is_some_and(|n| n == "demo") {
        root.parent().unwrap_or(root)
    } else {
        root
    };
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
        let hold = ScriptedHold {
            scripted: "/tmp/demo-cache".into(),
            stored: String::new(),
        };
        assert_eq!(hold.saved("/tmp/demo-cache"), "", "the scenario's folder: the file keeps its own");
        assert_eq!(
            hold.saved("/a/folder/picked"),
            "/a/folder/picked",
            "a folder picked by hand is saved"
        );
        assert_eq!(hold.saved(""), "", "the default folder, chosen by hand");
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
