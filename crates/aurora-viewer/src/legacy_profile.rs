// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llfilesystem/lldir.cpp, llfilesystem/lldir.h,
//   llfilesystem/lldir_linux.cpp, llfilesystem/lldir_mac.cpp,
//   llfilesystem/lldir_win32.cpp, newview/llsechandler_basic.cpp,
//   newview/llstartup.cpp, newview/llviewernetwork.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/fsgridhandler.cpp (Firestorm)
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, arminweatherwax
//     Authors: James Cook, Richard Nelson
//     originally LGPL 2.1 only
//   newview/app_settings/grids.xml, newview/skins/default/xui/en/strings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Firestorm] llcommon/llstring.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Where a Legacy Viewer keeps an account's files on this computer, for what
//! is imported from it: the folder of each viewer, and the account's folder
//! in it. Nothing here writes; these folders are another viewer's.
//!
//! The folders follow LLDir_Linux, LLDir_Win32 and LLDir_Mac::initAppDirs and
//! LLDir::setLindenUserDir (indra/llfilesystem, originally LGPL 2.1).

use std::path::{Path, PathBuf};

/// The per-user folders read, by application name: the `initAppDirs` name
/// of each viewer of the Third Party Viewer Directory whose transcripts use
/// the LL line format, the 64-bit name first, then the macOS and former one.
/// `SecondLife` is also the folder of the RLV viewer, and of the Lovense
/// viewer on macOS; Aperture shares `Firestorm` there. A name a system does
/// not use costs one failed directory read. Viewers with another line
/// format (Singularity, Genesis, Cool VL) and any other folder go through
/// the folder dialog.
const APPS: [&str; 14] = [
    "Firestorm_x64",
    "Firestorm",
    "SecondLife",
    "AlchemyNext",
    // Alchemy's 2025-2026 test and develop builds
    "AlchemyViewer",
    "Alchemy",
    "Aperture Viewer_x64",
    "BlackDragon",
    // the DirectX builds, then the OpenGL ones (Windows only)
    "Kirstens S24 DX",
    "Kirstens S24",
    "Kokua",
    "Catznip",
    "Megapahit",
    "SLLovenseViewer",
];

/// Alchemy's Linux folder since it follows the XDG layout
/// (`~/.local/share/alchemynext`, LLDir_Linux of the Alchemy sources); older
/// builds keep `~/.alchemynext`, which `APPS` covers.
const XDG_APPS: [&str; 1] = ["alchemynext"];

/// Label of the beta grid in the folder names (SECOND_LIFE_BETA_LABEL): the
/// account's beta-grid folder when none exists yet.
const BETA_SUFFIX: &str = ".second_life_beta";

/// The beta grid's labels as viewers write them after `<first_last>.`, its
/// label lower-cased with spaces as `_` (LLDir::setLindenUserDir and
/// setPerAccountChatLogsDir, given LLGridManager::getGridLabel in
/// llstartup.cpp): `second_life_beta` for "Second Life Beta"
/// (SECOND_LIFE_BETA_LABEL, indra/newview/llviewernetwork.h; the `gridname`
/// of `util.aditi.lindenlab.com` in app_settings/grids.xml), and `aditi`,
/// the grid's nick there and its id in LLGridManager::initialize. The
/// "(Aditi)" names of strings.xml are only shown at the login.
const BETA_LABELS: [&str; 2] = ["second_life_beta", "aditi"];

/// Whether `label`, after `<first_last>.`, is one of the beta grid's labels
/// (`BETA_LABELS`, any case). Any other label, an OpenSim grid's or the
/// demo's, even one holding "beta", is not: its files never mix with the
/// beta grid's.
fn is_beta_label(label: &str) -> bool {
    BETA_LABELS.iter().any(|beta| label.eq_ignore_ascii_case(beta))
}

/// The account's beta-grid folders in `root` (`<base>.<beta label>`, any
/// case), the most recently changed first.
fn beta_folders(root: &Path, base: &str) -> Vec<String> {
    let found = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            beta_label_of(&name, base)?;
            let changed = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            Some((changed, name))
        })
        .collect();
    newest_first(found)
}

/// Folder names by the time they last changed, the most recent first (then
/// by name, for a stable choice).
fn newest_first(mut found: Vec<(std::time::SystemTime, String)>) -> Vec<String> {
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    found.into_iter().map(|(_, name)| name).collect()
}

/// The beta-grid label of an account folder's name `<base>.<label>`.
fn beta_label_of<'a>(name: &'a str, base: &str) -> Option<&'a str> {
    let head = name.get(..base.len())?;
    let label = name.get(base.len()..)?.strip_prefix('.')?;
    (head.eq_ignore_ascii_case(base) && !label.is_empty() && is_beta_label(label)).then_some(label)
}

/// Which viewer family owns a chat log root folder (`APPS`, `XDG_APPS`), or
/// `Other` when the user chose another folder: what its new 1:1 files are
/// named like when the folder has none yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RootViewer {
    /// The Legacy Viewer and Aperture.
    Legacy,
    Alchemy,
    SecondLife,
    BlackDragon,
    Catznip,
    /// Other known third-party viewers listed in `APPS` (`Kokua`, `Kirstens S24`,
    /// `Kirstens S24 DX`, `Megapahit`, `SLLovenseViewer`).
    ThirdParty,
    Other,
}

impl RootViewer {
    fn of(root: &Path) -> Self {
        let Some(raw) = root.file_name().and_then(|n| n.to_str()) else {
            return Self::Other;
        };
        let name = raw.trim_start_matches('.').to_ascii_lowercase();
        if name.starts_with("firestorm") || name.starts_with("aperture") {
            Self::Legacy
        } else if name.starts_with("alchemy") {
            Self::Alchemy
        } else if name == "secondlife" {
            Self::SecondLife
        } else if name == "blackdragon" {
            Self::BlackDragon
        } else if name == "catznip" {
            Self::Catznip
        } else if matches!(
            name.as_str(),
            "kokua" | "kirstens s24 dx" | "kirstens s24" | "megapahit" | "sllovenseviewer"
        ) {
            Self::ThirdParty
        } else {
            Self::Other
        }
    }
}

/// Whether `root` belongs to a viewer whose default 1:1 transcript naming
/// scheme is the username form (`jane_doe.txt`: SecondLife, Alchemy,
/// BlackDragon) rather than the Legacy form (`Jane Doe.txt`: the Legacy Viewer,
/// Catznip, other TPVs or an unknown folder).
pub fn uses_username_log_names(root: Option<&Path>) -> bool {
    matches!(
        root.map(RootViewer::of),
        Some(RootViewer::SecondLife | RootViewer::Alchemy | RootViewer::BlackDragon)
    )
}

/// Whether `root`'s name is a known Second Life or third-party viewer
/// application folder (`APPS` / `XDG_APPS`).
pub fn is_viewer_root(root: &Path) -> bool {
    RootViewer::of(root) != RootViewer::Other
}

fn has_subfolder(root: &Path, name: &str) -> bool {
    if root.join(name).is_dir() {
        return true;
    }
    std::fs::read_dir(root)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| e.file_name().to_str().is_some_and(|n| n.eq_ignore_ascii_case(name)) && e.file_type().is_ok_and(|t| t.is_dir()))
}

/// Who to look for in a Legacy Viewer's folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub first: String,
    pub last: String,
    /// `chat_log::grid_name`.
    pub grid: String,
    /// On another grid than Second Life's, the labels Firestorm may have
    /// given it in its folder names (`legacy_labels`): empty when not known.
    pub labels: Vec<String>,
}

impl Account {
    /// LLSecAPIBasicCredential::userID: `first_last` in lower case; the last
    /// name of a one-word name is "Resident".
    pub fn folder(&self) -> String {
        format!("{}_{}", self.first, self.last).to_lowercase().replace(' ', "_")
    }

    /// The account's folder in a viewer's chat log root `root`
    /// (LLDir::setPerAccountChatLogsDir, indra/llfilesystem/lldir.cpp,
    /// originally LGPL 2.1: `<first_last>`, then `.` and the grid's label,
    /// lower-cased with spaces as `_`, unless that label is `second_life`):
    /// `first_last` on the main grid, `.demo` for the demo. On the beta grid
    /// each viewer writes its own label for it, so a beta-grid folder that
    /// already exists is taken (the most recently changed when there are
    /// several), else `.second_life_beta`; never the bare main-grid folder,
    /// even where a viewer writes the beta grid's files there. Lists `root`
    /// on the beta grid: placement only, off the frame. None on another
    /// grid: a Legacy Viewer's folder is shared on Second Life's grids only
    /// (`grid_known`).
    pub fn chat_folder(&self, root: &Path) -> Option<String> {
        let base = self.folder();
        match self.grid.as_str() {
            "agni" => Some(base),
            "aditi" => Some(
                beta_folders(root, &base)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| format!("{base}{BETA_SUFFIX}")),
            ),
            _ if self.is_custom() => None,
            grid => Some(format!("{base}.{grid}")),
        }
    }

    /// Whether `dir` is itself this account's Legacy Viewer subfolder (for
    /// example when the user picked `<root>/<first_last>` directly instead
    /// of `<root>`). A bare `<custom>/<first_last>` outside a known viewer
    /// root only counts when it already holds Legacy Viewer files, so a custom
    /// root whose folder name happens to match `first_last` stays a root.
    pub fn is_account_dir(&self, dir: &Path) -> bool {
        let Some(leaf) = dir.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let base = self.folder();
        let in_account_layout =
            || dir.parent().is_some_and(is_viewer_root) || crate::world::chat_log::names::has_legacy_account_files(dir, false);
        match self.grid.as_str() {
            "agni" => leaf.eq_ignore_ascii_case(&base) && !has_subfolder(dir, &base) && in_account_layout(),
            // a beta-grid folder only, never the bare main-grid one
            "aditi" => beta_label_of(leaf, &base).is_some(),
            _ if self.is_custom() => false,
            grid => leaf.eq_ignore_ascii_case(&format!("{base}.{grid}")),
        }
    }

    /// When logged into Aditi (`aditi`) and `dir` is this account's own
    /// main-grid folder (`<first_last>` under a viewer root or holding
    /// transcripts) rather than a subfolder accepted by `is_account_dir`,
    /// returns the leaf name so UI can warn about the grid mismatch instead
    /// of blaming another account.
    pub fn is_own_main_grid_dir(&self, dir: &Path) -> Option<String> {
        if self.grid != "aditi" {
            return None;
        }
        let leaf = dir.file_name()?.to_str()?;
        let base = self.folder();
        if !leaf.eq_ignore_ascii_case(&base) || self.is_account_dir(dir) {
            return None;
        }
        let looks_like_account =
            dir.parent().is_some_and(is_viewer_root) || crate::world::chat_log::names::has_legacy_account_files(dir, false);
        looks_like_account.then(|| leaf.to_owned())
    }

    /// Resolve the account's shared chat folder and the viewer root it lives
    /// under for a user-chosen `root` (which may be either `<viewer_root>`
    /// or the account subfolder `<viewer_root>/<account>` itself).
    pub fn resolve_chat_dir(&self, root: &Path) -> Option<(PathBuf, PathBuf)> {
        if self.is_account_dir(root) {
            let viewer_root = root.parent().unwrap_or(root).to_path_buf();
            return Some((root.to_path_buf(), viewer_root));
        }
        let name = self.chat_folder(root)?;
        Some((root.join(name), root.to_path_buf()))
    }

    /// Another grid than Second Life's (and the demo's).
    pub fn is_custom(&self) -> bool {
        self.grid.starts_with("custom_")
    }

    /// Whether this grid's folders can be told from another grid's. On
    /// another grid than Second Life's, the label comes from the other
    /// viewer's grid list (`LLGridManager::getGridLabel`): only when Aurora
    /// knows the labels Firestorm gives the grid (`labels`); else only the
    /// user can choose the folder. Sharing a Legacy Viewer's transcript
    /// folder (`chat_folder`) stays on Second Life's grids.
    pub fn grid_known(&self) -> bool {
        !self.is_custom() || !self.labels.is_empty()
    }

    /// Whether a folder in an application's folder may be this account's,
    /// for a folder the user picked. Without the grid's labels (see
    /// `grid_known`), any label but the beta grid's will do on another
    /// grid; with them too, so that a folder picked by hand is taken as it
    /// is. The folders looked for without the user go through `listed`.
    pub fn owns(&self, name: &str) -> bool {
        let base = self.folder();
        match self.grid.as_str() {
            "aditi" => beta_label_of(name, &base).is_some(),
            _ if self.is_custom() => name
                .strip_prefix(base.as_str())
                .and_then(|rest| rest.strip_prefix('.'))
                .is_some_and(|label| !label.is_empty() && !is_beta_label(label)),
            _ => name == base,
        }
    }

    /// Whether a folder found in an application's folder is this account's
    /// on this grid: on another grid whose labels are known, only
    /// `<first_last>.<label>` (any case), never another grid's folder.
    pub fn listed(&self, name: &str) -> bool {
        if !self.is_custom() || self.labels.is_empty() {
            return self.owns(name);
        }
        let base = self.folder();
        self.labels
            .iter()
            .any(|label| name.eq_ignore_ascii_case(&format!("{base}.{label}")))
    }
}

/// A grid's name as Firestorm writes it in a folder name, after
/// `<first_last>.`: lower-cased, spaces as `_` (LLDir::setLindenUserDir and
/// LLDir::setPerAccountChatLogsDir, indra/llfilesystem/lldir.cpp). Empty
/// for `second_life`, which Firestorm leaves out. Its `LLStringUtil::toLower`
/// lowers each byte with C's `tolower` (indra/llcommon/llstring.h), so only
/// ASCII letters change: "Étoile" stays "Étoile".
fn folder_label(name: &str) -> String {
    let label = name.trim().to_ascii_lowercase().replace(' ', "_");
    if label == "second_life" { String::new() } else { label }
}

/// The labels Firestorm may give another grid than Second Life's in its
/// per-account folder names (`<first_last>.<label>`): the grid's
/// `gridname`, which Firestorm reads from the grid's `get_grid_info`
/// (LLGridManager::gridInfoResponderCB, newview/fsgridhandler.cpp) as
/// Aurora does (`grids::parse_info`), and the grid's id, which Firestorm
/// uses when the grid gives no name: its login address without the scheme,
/// the final `/` nor a Hypergrid region (LLGridManager::addGrid and
/// trimHypergrid), taken here as the address's `host[:port]` (`address`,
/// `grids::authority`), which a folder name can hold. Firestorm keeps a port
/// typed in the address, even the scheme's default one, which Aurora's list
/// no longer holds (`grids::service`): an address without a port also gives
/// the label with its scheme's default one. `name` is the grid's
/// name in Aurora's grid list: without it the grid's `gridname` is not
/// known, and no label is given rather than one that would miss the
/// folder. Alchemy and the Second Life viewer add no label: their files on
/// another grid share the Second Life folder, never taken for another grid.
pub fn legacy_labels(name: &str, address: Option<&str>) -> Vec<String> {
    let mut labels = Vec::new();
    let names = std::iter::once(name.to_owned()).chain(address.map(address_labels).unwrap_or_default());
    for label in names.map(|name| folder_label(&name)) {
        if !label.is_empty() && !is_beta_label(&label) && !labels.contains(&label) {
            labels.push(label);
        }
    }
    labels
}

/// The labels of a grid's login address (`legacy_labels`): its `host[:port]`,
/// and with no port, also `host:80` (`:443` for https) as Firestorm keeps it
/// when it was typed.
fn address_labels(address: &str) -> Vec<String> {
    let Some(authority) = crate::grids::authority(address) else {
        return Vec::new();
    };
    let has_port = authority
        .rsplit_once(':')
        .is_some_and(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
    if has_port {
        return vec![authority];
    }
    let secure = crate::grids::service(address).is_ok_and(|service| service.starts_with("https://"));
    let port = if secure { 443 } else { 80 };
    vec![authority.clone(), format!("{authority}:{port}")]
}

/// `<user folder>/<application>` for a home folder and the system's folder
/// of application data: `~/.firestorm_x64` on Linux, `%APPDATA%\\Firestorm_x64`
/// on Windows and `~/Library/Application Support/Firestorm` on macOS. On
/// Linux `data` is `~/.local/share`, for the XDG folders.
fn app_folders_in(home: &Path, data: &Path, dotted: bool) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = APPS
        .iter()
        .map(|app| {
            if dotted {
                home.join(format!(".{}", app.to_lowercase()))
            } else {
                data.join(app)
            }
        })
        .collect();
    if dotted {
        folders.extend(XDG_APPS.iter().map(|app| data.join(app)));
    }
    folders
}

/// The application folders of this system.
pub fn app_folders() -> Vec<PathBuf> {
    match directories::BaseDirs::new() {
        Some(dirs) => app_folders_in(dirs.home_dir(), dirs.data_dir(), cfg!(not(any(windows, target_os = "macos")))),
        None => Vec::new(),
    }
}

/// The account's folders under these application folders (`app_folders`, or
/// the demo's and the tests'), the viewers' order kept.
pub fn account_folders(apps: &[PathBuf], account: &Account) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for app in apps {
        let Ok(entries) = std::fs::read_dir(app) else {
            continue;
        };
        let mut here: Vec<PathBuf> = entries
            .flatten()
            .filter(|e| e.file_name().to_str().is_some_and(|n| account.listed(n)))
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        here.sort();
        found.append(&mut here);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(grid: &str) -> Account {
        Account {
            first: "Jane".into(),
            last: "Doe".into(),
            grid: grid.into(),
            labels: Vec::new(),
        }
    }

    #[test]
    fn the_folders_of_each_system() {
        let (home, data) = (Path::new("/home/j"), Path::new("/data"));
        assert_eq!(app_folders_in(home, data, true)[0], Path::new("/home/j/.firestorm_x64"));
        assert_eq!(app_folders_in(home, data, true)[3], Path::new("/home/j/.alchemynext"));
        assert_eq!(app_folders_in(home, data, false)[0], Path::new("/data/Firestorm_x64"));
        // the macOS build's folder
        assert_eq!(app_folders_in(home, data, false)[1], Path::new("/data/Firestorm"));
    }

    #[test]
    fn the_other_viewers_folders() {
        let (home, data) = (Path::new("/home/j"), Path::new("/data"));
        let windows = app_folders_in(home, data, false);
        for app in [
            "BlackDragon",
            "Kokua",
            "Catznip",
            "Megapahit",
            "Aperture Viewer_x64",
            "Kirstens S24 DX",
        ] {
            assert!(windows.contains(&data.join(app)), "{app}");
        }
        // no XDG folder off Linux
        assert_eq!(windows.len(), APPS.len());
        let linux = app_folders_in(home, data, true);
        assert!(linux.contains(&home.join(".blackdragon")));
        assert!(linux.contains(&home.join(".aperture viewer_x64")));
        assert_eq!(linux.last(), Some(&data.join("alchemynext")));
    }

    #[test]
    fn an_accounts_folder_on_each_grid() {
        assert!(account("agni").owns("jane_doe"));
        assert!(!account("agni").owns("jane_doe.second_life_beta"));
        assert!(account("aditi").owns("jane_doe.second_life_beta"));
        assert!(!account("aditi").owns("jane_doe"));
        assert!(account("custom_x").owns("jane_doe.osgrid"));
        assert!(!account("custom_x").owns("jane_doe"));
        assert!(!account("custom_x").owns("jane_doe.second_life_beta"));
        assert!(!account("custom_x").grid_known());
        assert!(account("agni").grid_known() && account("aditi").grid_known());
        assert!(!account("agni").owns("jane_doe2"));
        let resident = Account {
            first: "JaneDoe".into(),
            last: "Resident".into(),
            grid: "agni".into(),
            labels: Vec::new(),
        };
        assert!(resident.owns("janedoe_resident"));
    }

    #[test]
    fn another_grids_labels_as_firestorm_writes_them() {
        // the grid's name, then its login address's host and port; with no
        // port, the scheme's default one too, which Firestorm keeps when it
        // was typed and Aurora's list does not
        assert_eq!(
            legacy_labels("OSGrid", Some("http://login.osgrid.org/")),
            ["osgrid", "login.osgrid.org", "login.osgrid.org:80"]
        );
        assert_eq!(
            legacy_labels("My Grid", Some("https://Grid.Example:8002/")),
            ["my_grid", "grid.example:8002"]
        );
        assert_eq!(
            legacy_labels("Secure", Some("https://grid.example/")),
            ["secure", "grid.example", "grid.example:443"]
        );
        // the address as Aurora's list stores one typed with `:80`
        let typed = crate::grids::service("http://grid.example:80/").unwrap();
        assert_eq!(legacy_labels("Typed", Some(&typed)), ["typed", "grid.example", "grid.example:80"]);
        // a grid that gives no name: Aurora names it by its address too
        assert_eq!(legacy_labels("127.0.0.1:9000", Some("http://127.0.0.1:9000/")), ["127.0.0.1:9000"]);
        // never Second Life's main grid (no label) nor its beta grid's
        let other = Some("http://grid.example/");
        assert_eq!(legacy_labels("Second Life", other), ["grid.example", "grid.example:80"]);
        assert_eq!(legacy_labels("Second Life Beta", other), ["grid.example", "grid.example:80"]);
        assert!(legacy_labels(" ", None).is_empty());
        // only ASCII letters are lowered, as Firestorm's byte-wise tolower does
        assert_eq!(legacy_labels("Étoile Grid", None), ["Étoile_grid"]);
    }

    #[test]
    fn another_grids_folders_found_by_its_labels() {
        let mut osgrid = account("custom_http___login_osgrid_org");
        // without its labels: any other grid's folder, for the user to choose
        assert!(!osgrid.grid_known());
        assert!(osgrid.listed("jane_doe.osgrid") && osgrid.listed("jane_doe.metropolis"));
        osgrid.labels = legacy_labels("OSGrid", Some("login.osgrid.org"));
        assert!(osgrid.grid_known());
        assert!(osgrid.listed("jane_doe.osgrid"));
        assert!(osgrid.listed("Jane_Doe.OSGrid"));
        assert!(osgrid.listed("jane_doe.login.osgrid.org"));
        assert!(osgrid.listed("jane_doe.login.osgrid.org:80"));
        assert!(!osgrid.listed("jane_doe.metropolis"));
        assert!(!osgrid.listed("jane_doe"));
        assert!(!osgrid.listed("jane_doe.second_life_beta"));
        assert!(!osgrid.listed("john_doe.osgrid"));
        // a folder picked by hand is still taken as it is
        assert!(osgrid.owns("jane_doe.metropolis"));
        // a name with other letters than ASCII, as Firestorm writes it
        let mut star = account("custom_http___grid_example");
        star.labels = legacy_labels("Étoile", Some("http://grid.example/"));
        assert!(star.listed("jane_doe.Étoile") && star.listed("JANE_DOE.Étoile"));
        assert!(!star.listed("jane_doe.étoile"));
        // a Legacy Viewer's folder is shared on Second Life's grids only
        assert_eq!(osgrid.chat_folder(Path::new("/data/Firestorm_x64")), None);
        assert!(!osgrid.is_account_dir(Path::new("/data/Firestorm_x64/jane_doe.osgrid")));

        let custom = std::env::temp_dir().join(format!("aurora-legacy-profile-{}", uuid::Uuid::new_v4()));
        let app = custom.join("Firestorm_x64");
        for name in ["jane_doe", "jane_doe.osgrid", "jane_doe.metropolis", "jane_doe.second_life_beta"] {
            std::fs::create_dir_all(app.join(name)).expect("account folder");
        }
        assert_eq!(account_folders(std::slice::from_ref(&app), &osgrid), [app.join("jane_doe.osgrid")]);
        std::fs::remove_dir_all(&custom).expect("clean");
    }

    #[test]
    fn the_chat_folder_written_like_the_legacy_viewer() {
        let root = Path::new("/data/Firestorm_x64");
        assert_eq!(account("agni").chat_folder(root).as_deref(), Some("jane_doe"));
        assert_eq!(account("aditi").chat_folder(root).as_deref(), Some("jane_doe.second_life_beta"));
        // never the main grid's folder
        assert_eq!(account("demo").chat_folder(root).as_deref(), Some("jane_doe.demo"));
        assert_eq!(account("custom_osgrid_org").chat_folder(root), None);
        // the folder it writes is the one the import reads
        for grid in ["agni", "aditi"] {
            let a = account(grid);
            assert!(a.owns(&a.chat_folder(root).expect("folder")), "{grid}");
        }
    }

    #[test]
    fn the_beta_grid_folder_by_the_general_rule() {
        let aditi = account("aditi");
        // no beta-grid folder yet: `.second_life_beta` under every root, a
        // known viewer's or not
        for root in [
            "/data/Firestorm_x64",
            "/data/AlchemyNext",
            "/data/SecondLife",
            "/data/BlackDragon",
            "/data/Catznip",
            "/home/j/.local/share/alchemynext",
        ] {
            assert_eq!(
                aditi.chat_folder(Path::new(root)).as_deref(),
                Some("jane_doe.second_life_beta"),
                "{root}"
            );
        }
        // the beta grid's labels, never another grid's nor the main grid's,
        // even one that holds "beta" or "aditi"
        for (name, beta) in [
            ("jane_doe.second_life_beta", true),
            ("Jane_Doe.Aditi", true),
            ("JANE_DOE.SECOND_LIFE_BETA", true),
            ("jane_doe.second_life_beta_(aditi)", false),
            ("jane_doe.second_life_beta_test_grid_(aditi)", false),
            ("jane_doe.beta", false),
            ("jane_doe.my_beta_grid", false),
            ("jane_doe.aditi_beta", false),
            ("jane_doe", false),
            ("jane_doe.", false),
            ("jane_doe.osgrid", false),
            ("jane_doe.demo", false),
            ("john_doe.aditi", false),
        ] {
            assert_eq!(beta_label_of(name, "jane_doe").is_some(), beta, "{name}");
            assert_eq!(aditi.owns(name), beta, "{name}");
        }
        // on another grid, any label but the beta grid's: an OpenSim grid
        // whose label holds "beta" is its own
        let other = account("custom_beta_example_org");
        assert!(other.owns("jane_doe.my_beta_grid"));
        assert!(other.owns("jane_doe.osgrid"));
        assert!(!other.owns("jane_doe.second_life_beta"));
        assert!(!other.owns("jane_doe.aditi"));
        assert!(!other.owns("jane_doe"));
        // several: the most recently changed, then by name
        let at = |s| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        assert_eq!(
            newest_first(vec![
                (at(10), "jane_doe.second_life_beta".into()),
                (at(20), "jane_doe.aditi".into()),
                (at(20), "jane_doe.aditi_beta".into()),
            ]),
            ["jane_doe.aditi", "jane_doe.aditi_beta", "jane_doe.second_life_beta"]
        );

        // an existing beta-grid folder is taken, whichever viewer's root;
        // the bare main-grid one and another grid's never
        let custom = std::env::temp_dir().join(format!("aurora-legacy-profile-{}", uuid::Uuid::new_v4()));
        for root in [custom.join("Firestorm_x64"), custom.join("SecondLife"), custom.join("archive")] {
            std::fs::create_dir_all(root.join("jane_doe")).expect("main-grid folder");
            std::fs::create_dir_all(root.join("jane_doe.osgrid")).expect("another grid's folder");
            assert_eq!(aditi.chat_folder(&root).as_deref(), Some("jane_doe.second_life_beta"), "{root:?}");
            std::fs::create_dir_all(root.join("jane_doe.aditi")).expect("beta-grid folder");
            assert_eq!(aditi.chat_folder(&root).as_deref(), Some("jane_doe.aditi"), "{root:?}");
            // the folder it writes is the one the import reads
            assert!(aditi.owns("jane_doe.aditi"));
            assert!(aditi.is_account_dir(&root.join("jane_doe.aditi")));
            assert!(!aditi.is_account_dir(&root.join("jane_doe")));
            assert_eq!(
                aditi.resolve_chat_dir(&root.join("jane_doe.aditi")),
                Some((root.join("jane_doe.aditi"), root.clone()))
            );
        }
        // on the beta grid, the bare folder is the account's main-grid one,
        // under any viewer's root
        for root in ["Firestorm_x64", "SecondLife"] {
            let bare = custom.join(root).join("jane_doe");
            assert_eq!(aditi.is_own_main_grid_dir(&bare).as_deref(), Some("jane_doe"), "{root}");
        }

        // Selecting an empty custom root named `<first_last>` stays a root, while
        // `<viewer_root>/<first_last>` or a custom folder holding transcripts normalizes.
        let agni = account("agni");
        let fs_root = custom.join("Firestorm_x64");
        let empty_custom_named_root = custom.join("nested_empty").join("jane_doe");
        std::fs::create_dir_all(&empty_custom_named_root).expect("empty custom root");
        assert!(!agni.is_account_dir(&empty_custom_named_root));
        assert_eq!(
            agni.resolve_chat_dir(&empty_custom_named_root),
            Some((empty_custom_named_root.join("jane_doe"), empty_custom_named_root.clone()))
        );
        let populated_custom_sub = custom.join("transcripts").join("jane_doe");
        std::fs::create_dir_all(&populated_custom_sub).expect("populated custom account");
        std::fs::write(populated_custom_sub.join("Bob.txt"), "[2026/10/12 14:00]  Bob: hi\n").unwrap();
        assert_eq!(
            agni.resolve_chat_dir(&populated_custom_sub),
            Some((populated_custom_sub.clone(), custom.join("transcripts")))
        );
        assert_eq!(
            agni.resolve_chat_dir(&fs_root.join("jane_doe")),
            Some((fs_root.join("jane_doe"), fs_root.clone()))
        );
        assert_eq!(aditi.is_own_main_grid_dir(&empty_custom_named_root), None);
        assert_eq!(aditi.is_own_main_grid_dir(&fs_root.join("jane_doe.aditi")), None);
        for viewer in [
            "Firestorm_x64",
            "SecondLife",
            "AlchemyNext",
            "Kokua",
            "Kirstens S24",
            "Kirstens S24 DX",
            "Megapahit",
            "SLLovenseViewer",
        ] {
            assert!(is_viewer_root(&custom.join(viewer)), "{viewer}");
        }
        assert!(!is_viewer_root(&custom));
        std::fs::remove_dir_all(&custom).expect("cleanup");
    }
}
