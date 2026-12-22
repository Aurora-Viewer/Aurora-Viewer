//! A helper outside the installation swaps the package's own entries: the
//! old ones stay recoverable until the new process acknowledges a frame, and
//! whatever else the folder holds is never moved. Windows keeps the running
//! executable mapped, so the helper is a copy run from the transaction
//! folder; Linux and the other Unix systems would not need it for that, but
//! the swap is the same on every system, and the helper also waits for the
//! old viewer to close.

use crate::media_pack::Locked;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
    process::{Child, Command},
    time::{Duration, Instant},
};

/// The viewer's executable, as the package names it.
pub(crate) const EXE: &str = if cfg!(windows) { "aurora-viewer.exe" } else { "aurora-viewer" };
/// The helper is a copy of the viewer, run from the transaction folder
/// ([`Workspace::handoff`]).
const HELPER: &str = if cfg!(windows) { "helper.exe" } else { "helper" };
const ACK_ENV: &str = "AURORA_UPDATE_ACK";
/// Set on the previous viewer restored after a failed update: the
/// transaction folder, whose `failure.txt` says why ([`failed_update`]).
/// Older helpers set it to `1`.
pub const ROLLBACK_ENV: &str = "AURORA_UPDATE_ROLLBACK";
/// Why the update failed, written by the helper before the rollback.
const FAILURE: &str = "failure.txt";
/// Written by the helper just before it starts the new viewer: a failure
/// without it happened while installing, before any start.
const LAUNCHING: &str = "launching";

/// A failed update, told by its helper to the viewer it restored.
pub struct FailedUpdate {
    /// The helper's own words (`failure.txt`).
    pub reason: String,
    /// The new viewer was being started: it failed to start or to show a
    /// frame. Otherwise the installation itself failed and the previous
    /// one was never stopped from starting.
    pub launched: bool,
}
/// Written by the new viewer once its startup splash is on screen: the
/// helper's own update window can then go without a gap.
const SPLASH_SHOWN: &str = "splash-shown";
/// Written by the new viewer each time its start moves on (a pipeline made,
/// the next step): the helper waits as long as it keeps moving
/// ([`gives_up`]). Older viewers never write it.
const START_PROGRESS: &str = "start-progress";

/// The new viewer is ended when it showed no sign of its start for this
/// long: since its launch while it writes no [`START_PROGRESS`] (a viewer
/// stuck before its renderer, or one older than this rule: the fixed 90 s
/// every helper waited before), since its last step otherwise. A first start
/// compiles every pipeline again (the cache's identity names the build), and
/// slower PCs took more than 90 s for them while the splash counted them:
/// those updates were rolled back (#3072, #3273, #4100 and others).
const START_STALL: Duration = Duration::from_secs(90);
/// However far it moves, a start that has shown no frame after this long is
/// ended.
const START_CEILING: Duration = Duration::from_secs(15 * 60);

/// Whether the helper ends the new viewer, `since_launch` after its launch
/// and `since_progress` after its last step (`None`: none seen).
fn gives_up(since_launch: Duration, since_progress: Option<Duration>) -> bool {
    since_launch >= START_CEILING || since_progress.unwrap_or(since_launch) >= START_STALL
}

/// The step of a [`START_PROGRESS`] file, when it is this transaction's
/// (`expected`: its token and version, one per line).
fn progress_step<'a>(text: &'a str, expected: &str) -> Option<&'a str> {
    text.strip_prefix(expected)?.strip_prefix('\n').filter(|s| !s.is_empty())
}

/// What the helper is doing, for the window the viewer's `main` shows over
/// the whole switch (`splash/`): between the old window's close and the new
/// one's first frame nothing of Aurora was on screen for several seconds
/// (the old process's shutdown, the swap, a cache set aside, the antivirus
/// scan of the new executable).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelperStage {
    /// The previous viewer finishes closing.
    Closing,
    /// The installation folders are swapped.
    Installing,
    /// The cache is set aside (a release that asks for an empty cache).
    ClearingCache,
    /// The new viewer was launched and has not shown anything yet.
    Launching,
    /// The new viewer shows its own splash or window: this one goes.
    Handed,
}
/// The entries of a package folder, the only ones an update moves there.
const PACKAGE: &[&str] = &[
    EXE,
    "assets",
    "LICENSE",
    "NOTICE.md",
    "README.md",
    "version.txt",
    "aurora-install.json",
    // the Linux package's desktop entry and icon (`package.ps1`), named after
    // the viewer's app_id (cli.rs DESKTOP_ID)
    #[cfg(target_os = "linux")]
    "aurora-viewer.desktop",
    #[cfg(target_os = "linux")]
    "aurora-viewer.svg",
];
const MANIFEST: &str = "aurora-install.json";

/// What an update replaces in the folder of the running viewer. Anything
/// else there (a shortcut, notes, a whole Desktop) stays where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    /// The folder of the release archive: the viewer, its `assets`, its
    /// notices and the manifest only the archive has, so a repository's own
    /// `assets` or `LICENSE` beside a copied viewer are never taken for it.
    Package,
    /// The viewer alone, copied out of its folder (it runs on its own): the
    /// update replaces that file only.
    Executable,
}

impl Layout {
    fn entries(self) -> &'static [&'static str] {
        match self {
            Self::Package => PACKAGE,
            Self::Executable => &[EXE],
        }
    }
}

pub struct Workspace {
    pub root: PathBuf,
    install: PathBuf,
    token: String,
    _lock: Locked,
    handed_off: bool,
}

fn lock_path(install: &Path) -> Result<PathBuf> {
    Ok(install.parent().context("installation parent")?.join(format!(
        ".{}.update.lock",
        install.file_name().context("installation name")?.to_string_lossy()
    )))
}

fn lock(install: &Path) -> Result<Locked> {
    let path = lock_path(install)?;
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path)?;
    file.try_lock().context("another updater owns this installation")?;
    hide(&path);
    Ok(Locked(file))
}

/// The lock of an installation an update already ran in, when no update
/// runs there now. Never creates the file: an installation never updated
/// gets nothing beside it.
fn lock_existing(install: &Path) -> Option<Locked> {
    let path = lock_path(install).ok()?;
    let file = OpenOptions::new().read(true).write(true).open(&path).ok()?;
    file.try_lock().ok()?;
    hide(&path);
    Some(Locked(file))
}

/// Windows shows a name that starts with a dot, which Linux and macOS hide:
/// the lock beside the viewer's folder (on a Desktop, often) gets the hidden
/// attribute. Older versions left it visible: it is hidden the next time it
/// is taken. The transaction folder is not hidden: it holds the executable
/// the helper runs, and a program started from a hidden folder looks
/// suspicious to some antivirus programs.
#[cfg(windows)]
fn hide(path: &Path) {
    use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL, SetFileAttributesW};
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return;
    };
    let attributes = metadata.file_attributes();
    if attributes & FILE_ATTRIBUTE_HIDDEN != 0 {
        return;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // NORMAL is valid alone only
    let attributes = (attributes & !FILE_ATTRIBUTE_NORMAL) | FILE_ATTRIBUTE_HIDDEN;
    // SAFETY: `wide` is a NUL-terminated path that outlives the call.
    if unsafe { SetFileAttributesW(wide.as_ptr(), attributes) } == 0 {
        log::warn!("update lock not hidden: {}", std::io::Error::last_os_error());
    }
}

#[cfg(not(windows))]
fn hide(_: &Path) {}

pub(crate) fn plain_dir(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(metadata.is_dir() && !metadata.file_type().is_symlink(), "directory is a link");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(metadata.file_attributes() & 0x400 == 0, "directory is a reparse point");
    }
    Ok(())
}

/// The installation sits directly at the root of a drive (`E:\Aurora
/// Viewer`, `/aurora`): its parent has no parent, which `validate_install`
/// refuses, so the update's folder, backup and lock are never written at a
/// drive's root.
pub fn at_drive_root(install: &Path) -> bool {
    install.parent().is_some_and(|p| p.parent().is_none())
}

fn validate_install(install: &Path) -> Result<Layout> {
    ensure!(
        install.is_absolute() && install.parent().is_some_and(|p| p.parent().is_some()),
        "unsafe installation root: a drive root or a folder directly at a drive root"
    );
    plain_dir(install)?;
    let exe = fs::symlink_metadata(install.join(EXE)).context("no viewer in this folder")?;
    ensure!(exe.is_file(), "the viewer is a link or not a file");
    let layout = if install.join(MANIFEST).is_file() && install.join("assets").is_dir() && install.join("LICENSE").is_file() {
        Layout::Package
    } else {
        Layout::Executable
    };
    // the archive kept the executable bit and the swap keeps it: a copy of
    // this file is the helper, and the new viewer is started from it
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            fs::metadata(install.join(EXE))?.permissions().mode() & 0o111 != 0,
            "viewer is not executable"
        );
    }
    // Only these entries are ever moved; a link among them, or a junction
    // nested in the assets, must never be followed by the cleanup.
    for name in layout.entries() {
        let path = install.join(name);
        if fs::symlink_metadata(&path).is_ok() {
            plain_entry(&path)?;
        }
    }
    Ok(layout)
}

/// The folder an update was extracted into: exactly a package, nothing else.
fn validate_package(root: &Path) -> Result<()> {
    plain_dir(root)?;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        ensure!(
            PACKAGE.iter().any(|n| entry.file_name().eq_ignore_ascii_case(n)),
            "the update holds a file foreign to the package"
        );
        plain_entry(&entry.path())?;
    }
    ensure!(
        root.join(EXE).is_file() && root.join("assets").is_dir() && root.join("LICENSE").is_file(),
        "incomplete viewer package"
    );
    Ok(())
}

/// A file, or a folder whose whole tree holds no link.
fn plain_entry(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(!metadata.file_type().is_symlink(), "package entry is a link");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(metadata.file_attributes() & 0x400 == 0, "package entry is a reparse point");
    }
    if metadata.is_dir() {
        validate_tree(path)?;
    }
    Ok(())
}

/// Moves those of `names` that `from` holds into `to`, all or none: after a
/// failure the ones already moved go back. Returns the names moved.
fn move_entries(names: &[&'static str], from: &Path, to: &Path) -> Result<Vec<&'static str>> {
    fs::create_dir_all(to)?;
    let mut moved = Vec::new();
    for &name in names {
        if fs::symlink_metadata(from.join(name)).is_err() {
            continue;
        }
        if let Err(error) = fs::rename(from.join(name), to.join(name)) {
            let error = anyhow::Error::from(error).context(format!("cannot move {name}"));
            for &back in moved.iter().rev() {
                fs::rename(to.join(back), from.join(back)).with_context(|| format!("{error:#}; and {back} could not be put back"))?;
            }
            return Err(error);
        }
        moved.push(name);
    }
    Ok(moved)
}

pub(crate) fn validate_tree(path: &Path) -> Result<()> {
    plain_dir(path)?;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let metadata = fs::symlink_metadata(entry.path())?;
        ensure!(!metadata.file_type().is_symlink(), "package contains a link");
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(metadata.file_attributes() & 0x400 == 0, "package contains a reparse point");
        }
        if metadata.is_dir() {
            validate_tree(&entry.path())?;
        }
    }
    Ok(())
}

/// The refusal a sandbox gives by itself, before the layout and write checks:
/// its folder is a read-only package, so `Protected` must win over the
/// `Unsupported` answer ("extract it into a dedicated folder") that a folder
/// without the release layout would otherwise get. `None` outside a sandbox.
#[cfg(target_os = "linux")]
pub fn sandboxed() -> Option<crate::Failure> {
    let sandbox = sandbox()?;
    log::warn!("update: the viewer runs in a {sandbox} sandbox, which owns its folder");
    Some(crate::Failure::Protected)
}

#[cfg(not(target_os = "linux"))]
pub fn sandboxed() -> Option<crate::Failure> {
    None
}

/// Why this installation cannot replace itself in place, when it cannot: the
/// viewer runs in a sandbox whose folder belongs to a package mounted
/// read-only (Flatpak, Snap, AppImage), or the folder above the installation
/// is not writable by this account (a system package installed by root).
/// `None` when it can. Linux only: Windows has no sandbox of that kind, and
/// its own errors already say that the folder cannot be written.
#[cfg(target_os = "linux")]
pub fn self_update_problem(install: &Path) -> Option<crate::Failure> {
    if let Some(problem) = sandboxed() {
        return Some(problem);
    }
    let parent = install.parent()?;
    // what `Workspace::new` writes a moment later: the staging folder, the
    // lock and the backup all go beside the installation
    let probe = parent.join(format!(".aurora-write-probe-{}", uuid::Uuid::new_v4()));
    match fs::create_dir(&probe) {
        Ok(()) => {
            let _ = fs::remove_dir(&probe);
            None
        }
        Err(error) => {
            log::warn!("update: nothing can be written next to the installation ({error})");
            Some(
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
                ) {
                    crate::Failure::Protected
                } else {
                    crate::Failure::Filesystem
                },
            )
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn self_update_problem(_: &Path) -> Option<crate::Failure> {
    None
}

/// The sandbox the viewer runs in, when it runs in one: its folder is part of
/// a package the sandbox mounts read-only, so the package manager or the
/// bundle replaces the viewer, never an update of ours.
#[cfg(target_os = "linux")]
fn sandbox() -> Option<&'static str> {
    if std::env::var_os("FLATPAK_ID").is_some() || Path::new("/.flatpak-info").exists() {
        return Some("Flatpak");
    }
    if std::env::var_os("SNAP").is_some() {
        return Some("Snap");
    }
    if std::env::var_os("APPIMAGE").is_some() || std::env::var_os("APPDIR").is_some() {
        return Some("AppImage");
    }
    None
}

impl Workspace {
    /// Whether the viewer may update itself in place, and why not.
    pub fn check_install(install: &Path) -> Result<()> {
        validate_install(install).map(|_| ())
    }
    pub fn new(install: &Path) -> Result<Self> {
        validate_install(install)?;
        let install = install.canonicalize()?;
        let lock = lock_for_update(&install)?;
        sweep_finished(&install);
        let token = uuid::Uuid::new_v4().to_string();
        let root = install
            .parent()
            .context("installation parent")?
            .join(format!(".aurora-update-{token}"));
        fs::create_dir(&root).context("cannot write next to installation")?;
        Ok(Self {
            root,
            install,
            token,
            _lock: lock,
            handed_off: false,
        })
    }

    /// Called on a worker; copies the helper before the viewer shuts down.
    /// `downgrade`: a beta going back to a stable version (`crate::Downgrade`).
    pub fn handoff(mut self, version: &str, maintenance: crate::Maintenance, downgrade: Option<crate::Downgrade>) -> Result<()> {
        let exe = std::env::current_exe()?.canonicalize()?;
        ensure!(exe == self.install.join(EXE), "updater is not running from its installation");
        fs::copy(&exe, self.root.join(HELPER))?;
        let args: Vec<String> = std::env::args_os()
            .skip(1)
            .map(|a| a.into_string().map_err(|_| anyhow::anyhow!("non-Unicode restart argument")))
            .collect::<Result<_>>()?;
        let plan = Plan {
            install: self.install.clone(),
            token: self.token.clone(),
            parent: std::process::id(),
            args,
            version: version.into(),
            maintenance,
            downgrade,
        };
        let mut file = OpenOptions::new().write(true).create_new(true).open(self.root.join("plan.json"))?;
        file.write_all(&serde_json::to_vec(&plan)?)?;
        file.sync_all()?;
        drop(file);
        let mut command = Command::new(self.root.join(HELPER));
        command.arg("--aurora-update-helper").arg(&self.root).current_dir(&self.root);
        hidden(&mut command);
        let mut child = command.spawn().context("cannot start update helper")?;
        let start = Instant::now();
        while !self.root.join("helper-ready").exists() {
            if child.try_wait()?.is_some() || start.elapsed() >= Duration::from_secs(15) {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("update helper did not start");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.handed_off = true;
        // Drop the installation lock now: the helper waits for the parent process
        // to exit before taking it and making any change.
        Ok(())
    }
}

use std::io::Write;
impl Drop for Workspace {
    fn drop(&mut self) {
        if !self.handed_off {
            let root = self.root.clone();
            let install = self.install.clone();
            let token = self.token.clone();
            std::thread::spawn(move || {
                if let Err(e) = cleanup_work(&root, &install, &token) {
                    log::warn!("update staging cleanup: {e:#}");
                }
            });
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Plan {
    install: PathBuf,
    token: String,
    parent: u32,
    args: Vec<String>,
    version: String,
    #[serde(default)]
    maintenance: crate::Maintenance,
    /// Absent from the plan of a viewer older than going back to Stable.
    #[serde(default)]
    downgrade: Option<crate::Downgrade>,
}

fn validate_work(work: &Path, plan: &Plan) -> Result<()> {
    ensure!(uuid::Uuid::parse_str(&plan.token).is_ok(), "invalid transaction token");
    ensure!(
        work.is_absolute()
            && work.parent() == plan.install.parent()
            && work
                .file_name()
                .is_some_and(|n| n == format!(".aurora-update-{}", plan.token).as_str()),
        "unsafe transaction directory"
    );
    plain_dir(work)?;
    ensure!(
        plan.install.parent().is_some_and(|p| p.parent().is_some()) && plan.install != work,
        "unsafe installation directory"
    );
    Ok(())
}

fn cleanup_work(work: &Path, install: &Path, token: &str) -> Result<()> {
    let plan = Plan {
        install: install.into(),
        token: token.into(),
        parent: 0,
        args: vec![],
        version: String::new(),
        maintenance: Default::default(),
        downgrade: None,
    };
    validate_work(work, &plan)?;
    validate_tree(work)?;
    remove_transaction(work)
}

/// What tells a transaction's folder apart, removed last and in this order:
/// the files that say it is over ([`finished`]), then its plan, which alone
/// names it once they are gone ([`abandoned`]).
const KEPT_LAST: [&str; 3] = [FAILURE, "committed", "plan.json"];

/// Removes a transaction's folder, what tells it apart last: a removal that
/// stops halfway leaves it, and the next attempt removes the rest. The
/// helper goes first: Windows refuses to delete it while its process ends
/// or an antivirus reads it. `remove_dir_all` alone deleted in name order,
/// `committed` before it reached a helper still running, and the folder
/// stayed beside the installation for good. Blocking (the empty folder is
/// retried): every caller runs on a thread of its own.
fn remove_transaction(work: &Path) -> Result<()> {
    remove_file_if_there(&work.join(HELPER))?;
    for entry in fs::read_dir(work)? {
        let entry = entry?;
        let name = entry.file_name();
        if KEPT_LAST.iter().any(|m| name == *m) {
            continue;
        }
        // `validate_tree` refused links and reparse points
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    for name in KEPT_LAST {
        remove_file_if_there(&work.join(name))?;
    }
    remove_empty_dir(work)?;
    Ok(())
}

/// The emptied folder, which nothing tells apart any more: a handle open on
/// it without sharing its deletion (an Explorer window, an antivirus) is
/// usually gone within a second, so its removal is tried for that long.
fn remove_empty_dir(work: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::remove_dir(work) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound && tries < 10 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

fn remove_file_if_there(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// A finished transaction: committed, or failed (`failure.txt`) with the
/// previous installation put back. Its folder holds a whole copy of the
/// viewer, the failed one included, and nothing resumes it. A committed
/// one's `backup` is the version it replaced, which `apply` could not
/// remove (an antivirus reading it): the new version runs, it goes too. A
/// failed one whose `backup` is still there is never removed: the
/// restoration failed and that backup is the previous installation.
fn finished(work: &Path) -> bool {
    work.join("committed").exists() || (work.join(FAILURE).exists() && !work.join("backup").exists())
}

/// A transaction an older version left half removed: its markers went
/// before the helper, which still ran ([`remove_transaction`] says why),
/// and nothing ever saw it finished again. Its plan names this
/// installation, no `backup` holds a previous installation, and no helper
/// runs from it any more: its copy is gone, or Windows lets it be removed
/// now, which it refuses while the helper's process runs. The caller holds
/// the installation's lock: no update of this installation is being
/// prepared, and none hands off before the caller lets it go.
fn abandoned(work: &Path, install: &Path, token: &str) -> bool {
    let Some(plan) = fs::read(work.join("plan.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Plan>(&bytes).ok())
    else {
        return false;
    };
    if plan.token != token
        || plan.install != install
        || work.join("backup").exists()
        || validate_work(work, &plan).is_err()
        || validate_tree(work).is_err()
    {
        return false;
    }
    let helper = work.join(HELPER);
    match fs::symlink_metadata(&helper) {
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        // Linux and macOS delete a running program: no proof there, and
        // their removal never stopped at the helper
        Ok(_) => cfg!(windows) && fs::remove_file(&helper).is_ok(),
    }
}

/// The folders earlier updates left beside the installation, finished or
/// [`abandoned`], removed under the installation lock the caller holds.
fn sweep_finished(install: &Path) {
    let Some(Ok(entries)) = install.parent().map(fs::read_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(token) = name.to_str().and_then(|n| n.strip_prefix(".aurora-update-")) else {
            continue;
        };
        let work = entry.path();
        if uuid::Uuid::parse_str(token).is_ok()
            && (finished(&work) || abandoned(&work, install, token))
            && let Err(e) = cleanup_work(&work, install, token)
        {
            log::warn!("update: an earlier update's folder is left ({e:#})");
        }
    }
}

/// Held by this process's sweep at start ([`sweep_leftovers`]) for as long
/// as it holds the installation's lock: an update prepared meanwhile waits
/// for it ([`lock_for_update`]) instead of finding the lock taken.
static SWEEPING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The installation's lock for an update being prepared: this process's
/// sweep at start is waited for, another updater is refused at once.
fn lock_for_update(install: &Path) -> Result<Locked> {
    let _sweep = SWEEPING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    lock(install)
}

/// Removes what earlier updates left beside this installation, at a normal
/// start: a folder the new viewer could not remove in time (its helper
/// still ending, an antivirus reading a file) waited for the next update
/// before. Only where an update already ran (its lock file is there: none
/// is made) and none runs now. Blocking: call it on a thread of its own.
pub fn sweep_leftovers(install: &Path) {
    if validate_install(install).is_err() {
        return;
    }
    let Ok(install) = install.canonicalize() else {
        return;
    };
    let _sweeping = SWEEPING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(_lock) = lock_existing(&install) else {
        return;
    };
    sweep_finished(&install);
}

/// Why the update that restored this viewer failed, when it did; its
/// transaction folder is then removed in the background, once the helper
/// that restored the viewer has exited. A helper of an older version only
/// says that it failed (`None`).
pub fn failed_update() -> Option<FailedUpdate> {
    let work = PathBuf::from(std::env::var_os(ROLLBACK_ENV)?);
    let result = (|| -> Result<(FailedUpdate, Plan)> {
        let plan: Plan = serde_json::from_slice(&fs::read(work.join("plan.json"))?)?;
        validate_work(&work, &plan)?;
        ensure!(
            std::env::current_exe()?.canonicalize()? == plan.install.join(EXE),
            "rollback notice for another installation"
        );
        let reason = fs::read_to_string(work.join(FAILURE))?;
        let failed = FailedUpdate {
            reason: reason.trim().chars().take(400).collect(),
            launched: work.join(LAUNCHING).exists(),
        };
        Ok((failed, plan))
    })();
    match result {
        Ok((failed, plan)) => {
            let when = if failed.launched { "at its start" } else { "while installing" };
            log::warn!(
                "update: the previous version was restored, the new one failed {when}: {}",
                failed.reason
            );
            std::thread::spawn(move || {
                for _ in 0..120 {
                    if !finished(&work) {
                        return;
                    }
                    if let Ok(_lock) = lock(&plan.install)
                        && cleanup_work(&work, &plan.install, &plan.token).is_ok()
                    {
                        return;
                    }
                    // the helper's own executable is in it until it exits
                    std::thread::sleep(Duration::from_millis(500));
                }
                log::warn!("update: the failed update's folder is left for the next update");
            });
            Some(failed)
        }
        Err(e) => {
            log::warn!("update: the previous version was restored, reason unknown ({e:#})");
            None
        }
    }
}

fn hidden(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    #[cfg(not(windows))]
    {
        let _ = command;
    }
}

/// The private helper route runs before CLI parsing, logging, GPU or settings.
/// `stage` hears each step of the switch, with the new version.
pub fn run_helper(stage: &mut dyn FnMut(&str, HelperStage)) -> Result<bool> {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_none_or(|a| a != "--aurora-update-helper") {
        return Ok(false);
    }
    let work = PathBuf::from(args.next().context("missing update transaction")?);
    let plan: Plan = serde_json::from_slice(&fs::read(work.join("plan.json"))?)?;
    validate_work(&work, &plan)?;
    ensure!(
        std::env::current_exe()?.canonicalize()? == work.join(HELPER),
        "helper outside transaction"
    );
    let parent = Parent::open(plan.parent)?;
    let version = plan.version.clone();
    let mut stage = |s: HelperStage| stage(&version, s);
    fs::write(work.join("helper-ready"), b"ready")?;
    // after the old viewer's go: its wait for this helper never includes
    // the window's start
    stage(HelperStage::Closing);
    parent.wait()?;
    let result = (|| -> Result<()> {
        stage(HelperStage::Installing);
        let _lock = lock(&plan.install)?;
        validate_install(&plan.install)?;
        validate_package(&work.join("prepared"))?;
        apply(&plan.install, &work, || {
            if plan.maintenance.clear_cache || plan.downgrade.is_some() {
                stage(HelperStage::ClearingCache);
            }
            let mut data = crate::user_data::Backup::prepare(&plan.install, &plan.token, plan.maintenance, plan.downgrade.as_ref())?;
            let launched = (|| -> Result<bool> {
                stage(HelperStage::Launching);
                let mut command = Command::new(plan.install.join(EXE));
                // a viewer restored by an earlier failure passes its notice on:
                // the new one would open with "the update did not complete"
                command
                    .args(&plan.args)
                    .env(ACK_ENV, &work)
                    .env_remove(ROLLBACK_ENV)
                    .current_dir(&plan.install);
                hidden(&mut command);
                fs::write(work.join(LAUNCHING), b"")?;
                let mut child = command.spawn()?;
                let result = await_frame(&mut child, &work, &plan.token, &plan.version, &mut || stage(HelperStage::Handed));
                if !matches!(result, Ok(true)) {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                result
            })();
            match launched {
                Ok(true) => {
                    data.commit();
                    Ok(())
                }
                failed => {
                    let error = failed
                        .err()
                        .unwrap_or_else(|| anyhow::anyhow!("updated viewer did not render a frame"));
                    restored(data, error)
                }
            }
        })
    })();
    // the new viewer shows, or the old one comes back with its notice
    stage(HelperStage::Handed);
    if let Err(error) = result {
        fs::write(work.join(FAILURE), format!("{error:#}"))?;
        // `apply` restored the directory; launch the old viewer with a visible
        // localized rollback notice. Backups are retained if restoration failed.
        if plan.install.join(EXE).is_file() && !work.join("backup").exists() {
            let mut command = Command::new(plan.install.join(EXE));
            command
                .args(&plan.args)
                .env(ROLLBACK_ENV, &work)
                .env_remove(ACK_ENV)
                .current_dir(&plan.install);
            hidden(&mut command);
            command.spawn()?;
        }
    }
    Ok(true)
}

/// The cache and settings put back after a failed start, now rather than
/// when the backup drops: what could not go back, and where the beta's
/// settings are then kept, joins the reason in `failure.txt`, which the
/// restored viewer shows (the helper has no log of its own).
fn restored(mut data: crate::user_data::Backup, error: anyhow::Error) -> Result<()> {
    match data.restore() {
        Ok(()) => Err(error),
        Err(kept) => Err(error.context(format!("{kept:#}"))),
    }
}

/// The rollback path is shared with tests using an intentionally failing child.
pub fn apply(install: &Path, work: &Path, launch: impl FnOnce() -> Result<()>) -> Result<()> {
    let install = install.canonicalize()?;
    let install = install.as_path();
    let work = work.canonicalize()?;
    let work = work.as_path();
    let token = work
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix(".aurora-update-"))
        .context("invalid staging name")?;
    validate_work(
        work,
        &Plan {
            install: install.into(),
            token: token.into(),
            parent: 0,
            args: vec![],
            version: String::new(),
            maintenance: Default::default(),
            downgrade: None,
        },
    )?;
    let entries = validate_install(install)?.entries();
    let prepared = work.join("prepared");
    validate_package(&prepared)?;
    let backup = work.join("backup");
    ensure!(!backup.exists(), "backup already exists");
    // `backup` left behind means the previous viewer is in it: only an
    // empty one goes (`remove_dir`), once everything is back in place
    if let Err(error) = move_entries(entries, install, &backup) {
        let _ = fs::remove_dir(&backup);
        return Err(error.context("cannot move old viewer; close other instances"));
    }
    if let Err(error) = move_entries(entries, &prepared, install) {
        move_entries(entries, &backup, install).context("cannot restore old viewer")?;
        let _ = fs::remove_dir(&backup);
        return Err(error);
    }
    match launch() {
        Ok(()) => {
            // A successful new viewer is already running. Cleanup errors cannot
            // turn that into a rollback; leave the backup for later cleanup.
            if let Err(e) = fs::write(work.join("committed"), b"ok") {
                log::warn!("update commit marker: {e}");
            }
            if let Err(e) = validate_tree(&backup).and_then(|()| fs::remove_dir_all(&backup).map_err(Into::into)) {
                log::warn!("update backup cleanup: {e:#}");
            }
            Ok(())
        }
        Err(error) => {
            move_entries(entries, install, &work.join("failed")).context("cannot move failed update")?;
            move_entries(entries, &backup, install).context("cannot restore backup")?;
            if let Err(e) = fs::remove_dir(&backup) {
                log::warn!("update: the emptied backup folder is left ({e})");
            }
            Err(error)
        }
    }
}

/// `handed` runs once the new viewer's splash shows, or its first frame.
/// Waits while the start moves on ([`gives_up`]).
fn await_frame(child: &mut Child, work: &Path, token: &str, version: &str, handed: &mut dyn FnMut()) -> Result<bool> {
    let start = Instant::now();
    let expected = format!("{token}\n{version}");
    let mut splash = false;
    // the last step read, and when it changed
    let mut progress: Option<(String, Instant)> = None;
    loop {
        if child.try_wait()?.is_some() {
            return Ok(false);
        }
        if fs::read_to_string(work.join("first-frame")).is_ok_and(|s| s == expected) {
            if !splash {
                handed();
            }
            return Ok(true);
        }
        if !splash && fs::read_to_string(work.join(SPLASH_SHOWN)).is_ok_and(|s| s == expected) {
            splash = true;
            handed();
        }
        if let Some(text) = fs::read_to_string(work.join(START_PROGRESS)).ok()
            && let Some(step) = progress_step(&text, &expected)
            && progress.as_ref().is_none_or(|(last, _)| last != step)
        {
            progress = Some((step.to_owned(), Instant::now()));
        }
        if gives_up(start.elapsed(), progress.as_ref().map(|(_, at)| at.elapsed())) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// For the crash watcher of a viewer an update's helper started (it
/// inherits `AURORA_UPDATE_ACK`), once that viewer has ended: whether the
/// helper ended it itself. The helper gives the new version a while to
/// present its first frame, ends it when none came, puts the previous
/// installation back and writes `failure.txt`; the viewer it restores then
/// says that the update did not complete (`failed_update`). That is no
/// crash to report. Waits up to `wait` for `failure.txt` (the restoration
/// comes first); a first frame seen, the update committed or a folder that
/// is not this version's transaction says no. So does a rollback whose
/// restoration failed: `backup` is kept, the previous viewer is not
/// relaunched (`run_helper`'s condition) and no notice shows, so the crash
/// window is the only thing the user sees.
pub fn ended_by_update(wait: Duration) -> bool {
    let Some(path) = std::env::var_os(ACK_ENV) else { return false };
    ended_by_update_at(Path::new(&path), aurora_version::version(), wait)
}

fn ended_by_update_at(work: &Path, version: &str, wait: Duration) -> bool {
    let framed = (|| -> Result<(bool, Plan)> {
        let plan: Plan = serde_json::from_slice(&fs::read(work.join("plan.json"))?)?;
        validate_work(work, &plan)?;
        ensure!(plan.version == version, "another version's update");
        let expected = format!("{}\n{}", plan.token, plan.version);
        Ok((fs::read_to_string(work.join("first-frame")).is_ok_and(|s| s == expected), plan))
    })();
    let plan = match framed {
        Ok((false, plan)) => plan,
        _ => return false,
    };
    let deadline = Instant::now() + wait;
    loop {
        if work.join(FAILURE).exists() {
            // written after `apply` returned, so `backup` is final: the
            // previous version came back with its notice only as `run_helper`
            // relaunches it
            return plan.install.join(EXE).is_file() && !work.join("backup").exists();
        }
        if work.join("committed").exists() || !work.exists() || Instant::now() >= deadline {
            return false;
        }
        // short: the restored viewer, started right after `failure.txt`,
        // must not find the session folder before this watcher removes it
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// This viewer was started by an update's helper, which waits for its first
/// frame.
pub fn started_by_update() -> bool {
    std::env::var_os(ACK_ENV).is_some()
}

/// On the new viewer started by an update: `step` is read every 250 ms on a
/// thread of its own and written for the helper when it changes, until it
/// gives `None` (the first frame is shown). Nothing when the viewer was not
/// started by an update. `step` is any value that changes as the start moves
/// on; the helper only compares it with the last one.
pub fn report_start(step: impl Fn() -> Option<u64> + Send + 'static) {
    let Some(path) = std::env::var_os(ACK_ENV) else { return };
    let spawned = std::thread::Builder::new().name("aurora-update-progress".into()).spawn(move || {
        let opened = (|| -> Result<(PathBuf, Plan)> {
            let work = PathBuf::from(path);
            let plan: Plan = serde_json::from_slice(&fs::read(work.join("plan.json"))?)?;
            validate_work(&work, &plan)?;
            ensure!(plan.version == aurora_version::version(), "update acknowledgement mismatch");
            Ok((work, plan))
        })();
        let (work, plan) = match opened {
            Ok(o) => o,
            Err(e) => {
                log::warn!("update start progress: {e:#}");
                return;
            }
        };
        let mut written = None;
        let mut warned = false;
        while let Some(now) = step() {
            if written != Some(now) {
                // a new file swapped in whole: the helper never reads half
                let part = work.join(format!("{START_PROGRESS}.part"));
                let wrote = fs::write(&part, format!("{}\n{}\n{now}", plan.token, plan.version))
                    .and_then(|()| fs::rename(&part, work.join(START_PROGRESS)));
                match wrote {
                    Ok(()) => written = Some(now),
                    // tried again at the next step; the helper waits 90 s
                    Err(e) if !warned => {
                        warned = true;
                        log::warn!("update start progress: {e}");
                    }
                    Err(_) => {}
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    });
    if let Err(e) = spawned {
        log::warn!("update start progress: no thread ({e})");
    }
}

/// The new viewer's startup splash is on screen: the helper's update window
/// goes. Called from the splash's reader thread; nothing when the viewer was
/// not started by an update.
pub fn acknowledge_splash() {
    let Some(path) = std::env::var_os(ACK_ENV) else { return };
    let result = (|| -> Result<()> {
        let work = PathBuf::from(path);
        let plan: Plan = serde_json::from_slice(&fs::read(work.join("plan.json"))?)?;
        validate_work(&work, &plan)?;
        ensure!(plan.version == aurora_version::version(), "update acknowledgement mismatch");
        fs::write(work.join(SPLASH_SHOWN), format!("{}\n{}", plan.token, plan.version))?;
        Ok(())
    })();
    if let Err(e) = result {
        log::warn!("update splash acknowledgement: {e:#}");
    }
}

/// Call only after the render thread reports a presented frame. Disk I/O and
/// waiting for the helper's cleanup stay off the UI thread.
pub fn acknowledge_frame() {
    let Some(path) = std::env::var_os(ACK_ENV) else { return };
    std::thread::spawn(move || {
        let result = (|| -> Result<()> {
            let work = PathBuf::from(path);
            let plan: Plan = serde_json::from_slice(&fs::read(work.join("plan.json"))?)?;
            validate_work(&work, &plan)?;
            ensure!(
                plan.version == aurora_version::version() && std::env::current_exe()?.canonicalize()? == plan.install.join(EXE),
                "update acknowledgement mismatch"
            );
            fs::write(work.join("first-frame"), format!("{}\n{}", plan.token, plan.version))?;
            for _ in 0..300 {
                std::thread::sleep(Duration::from_millis(200));
                if work.join("committed").exists()
                    && let Ok(_lock) = lock(&plan.install)
                    && cleanup_work(&work, &plan.install, &plan.token).is_ok()
                {
                    break;
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            log::warn!("update first-frame acknowledgement: {e:#}");
        }
    });
}

#[cfg(windows)]
struct Parent(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Parent {
    fn open(id: u32) -> Result<Self> {
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
        // SAFETY: a PID is passed by our parent; the returned owned handle is
        // used only to wait, never to inspect process memory or credentials.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, id) };
        ensure!(!handle.is_null(), "cannot wait for parent process");
        Ok(Self(handle))
    }
    fn wait(&self) -> Result<()> {
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        // SAFETY: the owned handle stays alive throughout the bounded wait.
        ensure!(unsafe { WaitForSingleObject(self.0, 120_000) } == 0, "parent viewer did not exit");
        Ok(())
    }
}
#[cfg(windows)]
impl Drop for Parent {
    fn drop(&mut self) {
        // SAFETY: this is the uniquely owned OpenProcess handle.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
#[cfg(target_os = "linux")]
struct Parent(u32, u64);
#[cfg(target_os = "linux")]
impl Parent {
    /// Opened while the viewer that started the helper is still running (it
    /// waits for `helper-ready`), so the start time read here names it.
    fn open(id: u32) -> Result<Self> {
        let started = process_state(id).context("cannot wait for parent process")?.started;
        Ok(Self(id, started))
    }
    /// The parent exited when its `/proc` entry is gone, or when it is a
    /// zombie the system has not reaped yet. A later process given the same
    /// PID has another start time: the wait does not take it for the parent.
    fn wait(&self) -> Result<()> {
        let start = Instant::now();
        while let Some(state) = process_state(self.0) {
            if state.dead || state.started != self.1 {
                return Ok(());
            }
            ensure!(start.elapsed() < Duration::from_secs(120), "parent viewer did not exit");
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
}

/// What `/proc/<pid>/stat` says of a process, for [`Parent`].
#[cfg(target_os = "linux")]
struct ProcessState {
    dead: bool,
    started: u64,
}

#[cfg(target_os = "linux")]
fn process_state(pid: u32) -> Option<ProcessState> {
    parse_stat(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// `pid (comm) state ppid … starttime …` (proc_pid_stat(5)): the name may
/// hold spaces and parentheses, so the fields are counted after its last
/// `)`. `state` is field 3, `starttime` field 22. The same rule names a
/// process in `crash::native` (aurora-viewer), which cannot be reached here.
#[cfg(target_os = "linux")]
fn parse_stat(text: &str) -> Option<ProcessState> {
    let mut fields = text.get(text.rfind(')')? + 1..)?.split_ascii_whitespace();
    let state = fields.next()?;
    let started = fields.nth(18)?.parse().ok()?;
    Some(ProcessState {
        dead: matches!(state, "Z" | "X" | "x"),
        started,
    })
}

#[cfg(not(any(windows, target_os = "linux")))]
struct Parent;
#[cfg(not(any(windows, target_os = "linux")))]
impl Parent {
    fn open(_: u32) -> Result<Self> {
        anyhow::bail!("automatic installation is not supported on this system")
    }
    fn wait(&self) -> Result<()> {
        anyhow::bail!("automatic installation is not supported on this system")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disposable folder with an installation of `version`, a cache and a
    /// settings folder beside it.
    struct Going(PathBuf);
    impl Going {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("aurora-going-back-{}", uuid::Uuid::new_v4()));
            installed(&root.join("install"), b"beta");
            fs::create_dir_all(root.join("cache")).expect("cache");
            fs::write(root.join("cache/texture"), b"beta cache").expect("cache");
            fs::create_dir_all(root.join("profile")).expect("profile");
            fs::write(root.join("profile/settings.json"), b"beta settings").expect("settings");
            Self(root)
        }
        fn install(&self) -> PathBuf {
            self.0.join("install")
        }
        fn cache(&self) -> PathBuf {
            self.0.join("cache")
        }
        fn profile(&self) -> PathBuf {
            self.0.join("profile")
        }
        /// A transaction with the stable version prepared, as the helper finds it.
        fn stable(&self) -> Workspace {
            let work = Workspace::new(&self.install()).expect("workspace");
            installed(&work.root.join("prepared"), b"stable");
            work
        }
        /// What the helper does between the swap and the start (`run_helper`),
        /// the start failing after `stable_runs` (`Backup::for_downgrade`, the
        /// helper's real call, from `Backup::prepare`).
        fn failed_start(&self, work: &Workspace, stable_runs: impl FnOnce(&Self)) -> Result<()> {
            apply(&self.install(), &work.root, || {
                let data = crate::user_data::Backup::for_downgrade(&self.cache(), &self.profile(), &work.token, Duration::ZERO)?;
                assert_eq!(fs::read(self.install().join(EXE))?, b"stable");
                stable_runs(self);
                restored(data, anyhow::anyhow!("updated viewer did not render a frame"))
            })
        }
        fn copies(&self) -> Vec<String> {
            fs::read_dir(&self.0)
                .expect("root")
                .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
                .filter(|n| n.contains("aurora-before"))
                .collect()
        }
    }
    impl Drop for Going {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn installed(path: &Path, version: &[u8]) {
        fs::create_dir_all(path.join("assets")).expect("assets");
        fs::write(path.join(EXE), version).expect("viewer");
        fs::write(path.join("assets/dictionary.dic"), version).expect("asset");
        fs::write(path.join("LICENSE"), b"license").expect("license");
        fs::write(path.join(MANIFEST), version).expect("manifest");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path.join(EXE), fs::Permissions::from_mode(0o755)).expect("executable");
        }
    }

    #[test]
    fn a_plan_to_go_back_names_the_cache_to_set_aside() {
        let plan = Plan {
            install: PathBuf::from("/opt/aurora"),
            token: uuid::Uuid::new_v4().to_string(),
            parent: 0,
            args: Vec::new(),
            version: "0.9.14".into(),
            maintenance: Default::default(),
            downgrade: Some(crate::Downgrade {
                cache: PathBuf::from("/data/AuroraViewerCache"),
            }),
        };
        let read: Plan = serde_json::from_slice(&serde_json::to_vec(&plan).expect("plan")).expect("parse");
        assert_eq!(read.downgrade, plan.downgrade);
        // an update's plan carries none
        let update: Plan = serde_json::from_slice(&serde_json::to_vec(&Plan { downgrade: None, ..plan }).expect("plan")).expect("parse");
        assert_eq!(update.downgrade, None);
    }

    #[test]
    fn a_failed_start_after_going_back_puts_the_files_cache_and_settings_back() {
        let going = Going::new();
        let work = going.stable();
        let error = going
            .failed_start(&work, |g| {
                assert!(!g.cache().exists(), "the stable version starts with an empty cache");
                fs::write(g.profile().join("settings.json"), b"stable settings").expect("the stable version saves");
            })
            .expect_err("rolled back");
        assert_eq!(format!("{error:#}"), "updated viewer did not render a frame");
        assert_eq!(fs::read(going.install().join(EXE)).expect("viewer"), b"beta");
        assert_eq!(fs::read(going.cache().join("texture")).expect("cache"), b"beta cache");
        assert_eq!(fs::read(going.profile().join("settings.json")).expect("settings"), b"beta settings");
        assert!(going.copies().is_empty(), "everything went back: no copy left");
    }

    #[test]
    fn a_settings_file_that_cannot_go_back_is_told_with_where_the_copy_is() {
        let going = Going::new();
        let work = going.stable();
        let error = going
            .failed_start(&work, |g| {
                // the stable version turned the file into a folder
                fs::remove_file(g.profile().join("settings.json")).expect("fixture");
                fs::create_dir(g.profile().join("settings.json")).expect("fixture");
            })
            .expect_err("rolled back");
        let copies = going.copies();
        assert_eq!(copies.len(), 1, "the copy is kept");
        // `failure.txt` holds it, and the restored beta shows it
        let reason = format!("{error:#}");
        for said in [copies[0].as_str(), "settings.json", "did not render a frame"] {
            assert!(reason.contains(said), "{said}: {reason}");
        }
        assert_eq!(fs::read(going.install().join(EXE)).expect("viewer"), b"beta");
        assert_eq!(fs::read(going.cache().join("texture")).expect("cache"), b"beta cache");
    }

    #[test]
    fn a_held_cache_stops_going_back_and_puts_the_betas_files_back_untouched() {
        let going = Going::new();
        // a cache another program holds: a file open in it on Windows, a
        // link elsewhere here (never moved either)
        #[cfg(windows)]
        let held = {
            use std::os::windows::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(going.cache().join("texture"))
                .expect("held file")
        };
        #[cfg(not(windows))]
        {
            let real = going.0.join("elsewhere");
            fs::rename(going.cache(), &real).expect("fixture");
            std::os::unix::fs::symlink(&real, going.cache()).expect("link");
        }
        let work = going.stable();
        let error = going
            .failed_start(&work, |_| panic!("the stable version never starts"))
            .expect_err("refused");
        #[cfg(windows)]
        drop(held);
        assert!(!format!("{error:#}").contains("did not render a frame"), "{error:#}");
        assert_eq!(fs::read(going.install().join(EXE)).expect("viewer"), b"beta");
        assert_eq!(fs::read(going.profile().join("settings.json")).expect("settings"), b"beta settings");
        assert_eq!(fs::read(going.cache().join("texture")).expect("cache"), b"beta cache");
        assert!(going.copies().is_empty(), "no copy was made");
    }

    #[test]
    fn a_start_that_says_nothing_is_ended_after_90_s_as_before() {
        assert!(!gives_up(Duration::from_secs(89), None));
        assert!(gives_up(Duration::from_secs(90), None));
    }

    #[test]
    fn a_start_that_moves_on_is_waited_for_until_it_stalls_90_s() {
        let min = |m: u64| Duration::from_secs(m * 60);
        // compiling for 5 min, its last pipeline 10 s ago
        assert!(!gives_up(min(5), Some(Duration::from_secs(10))));
        // its last step 89 s ago, then 90
        assert!(!gives_up(min(5), Some(Duration::from_secs(89))));
        assert!(gives_up(min(5), Some(Duration::from_secs(90))));
        // still moving, but no frame after 15 min
        assert!(!gives_up(min(15) - Duration::from_secs(1), Some(Duration::ZERO)));
        assert!(gives_up(min(15), Some(Duration::ZERO)));
    }

    #[test]
    fn only_this_transactions_progress_counts() {
        let expected = "0b6e4b5c-1f6f-4c4e-9a55-2d2f4e8f0a11\n0.9.12";
        assert_eq!(progress_step(&format!("{expected}\n42"), expected), Some("42"));
        // another transaction, another version, a file being written
        assert_eq!(progress_step("ffffffff-1f6f-4c4e-9a55-2d2f4e8f0a11\n0.9.12\n42", expected), None);
        assert_eq!(progress_step(&format!("{expected}0\n42"), expected), None);
        assert_eq!(progress_step(&format!("{expected}\n"), expected), None);
        assert_eq!(progress_step(expected, expected), None);
    }

    #[test]
    fn a_folder_directly_at_a_drive_root_is_told_apart() {
        assert!(at_drive_root(Path::new("/Aurora Viewer")));
        assert!(!at_drive_root(Path::new("/games/Aurora Viewer")));
        assert!(!at_drive_root(Path::new("/")));
        #[cfg(windows)]
        {
            assert!(at_drive_root(Path::new(r"E:\Aurora Viewer")));
            assert!(!at_drive_root(Path::new(r"E:\Games\Aurora Viewer")));
        }
    }

    #[test]
    fn finished_updates_are_swept_and_a_failed_ones_backup_stays() {
        let root = std::env::temp_dir().join(format!("aurora-sweep-test-{}", uuid::Uuid::new_v4()));
        let install = root.join("Aurora Viewer");
        fs::create_dir_all(&install).expect("install");
        let work = |marker: &[&str]| {
            let dir = root.join(format!(".aurora-update-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(dir.join("failed")).expect("work");
            fs::write(dir.join("failed").join(EXE), b"new").expect("copy");
            for name in marker {
                if *name == "backup" {
                    fs::create_dir(dir.join(name)).expect("backup");
                } else {
                    fs::write(dir.join(name), b"x").expect("marker");
                }
            }
            dir
        };
        let failed = work(&[FAILURE]);
        let committed = work(&["committed"]);
        // the replaced version, which an antivirus kept from going at once
        let replaced = work(&["committed", "backup"]);
        let unrestored = work(&[FAILURE, "backup"]);
        let running = work(&["plan.json"]);
        let canonical = install.canonicalize().expect("canonical");
        sweep_finished(&canonical);
        assert!(!failed.exists() && !committed.exists() && !replaced.exists());
        assert!(unrestored.join("backup").exists(), "the previous installation stays");
        assert!(running.exists(), "a transaction in progress stays");
        fs::remove_dir_all(&root).expect("cleanup");
    }

    /// A program another thread is starting holds a copy of this viewer's
    /// open files until it runs. A second handle on the lock file stands for
    /// that copy.
    #[cfg(unix)]
    #[test]
    fn an_installation_let_go_is_free_while_a_copy_of_its_lock_is_open() {
        let root = std::env::temp_dir().join(format!("aurora-lock-test-{}", uuid::Uuid::new_v4()));
        let install = root.join("Aurora Viewer");
        fs::create_dir_all(&install).expect("install");
        let held = lock(&install).expect("free");
        let copy = held.0.try_clone().expect("copy");
        assert!(lock(&install).is_err(), "held: no other updater gets it");
        drop(held);
        assert!(lock(&install).is_ok(), "let go: free at once, though a copy is open");
        drop(copy);
        fs::remove_dir_all(&root).expect("cleanup");
    }

    /// A transaction folder beside an installation, with its plan.
    fn transaction(version: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("aurora-ended-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).expect("root");
        let root = root.canonicalize().expect("canonical root");
        let install = root.join("Aurora Viewer");
        fs::create_dir_all(&install).expect("install");
        fs::write(install.join(EXE), b"previous").expect("restored viewer");
        let token = uuid::Uuid::new_v4().to_string();
        let work = root.join(format!(".aurora-update-{token}"));
        fs::create_dir_all(&work).expect("work");
        let plan = Plan {
            install,
            token,
            parent: 0,
            args: Vec::new(),
            version: version.into(),
            maintenance: Default::default(),
            downgrade: None,
        };
        fs::write(work.join("plan.json"), serde_json::to_vec(&plan).expect("plan")).expect("plan file");
        (root, work)
    }

    /// The token in a transaction folder's name.
    fn token_of(work: &Path) -> String {
        let name = work.file_name().and_then(|n| n.to_str()).expect("name");
        name.strip_prefix(".aurora-update-").expect("transaction").to_owned()
    }

    /// A file open the way a running program or an antivirus holds it:
    /// Windows refuses to delete it until it is closed.
    #[cfg(windows)]
    fn held(path: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ alone, without FILE_SHARE_DELETE
        OpenOptions::new().read(true).share_mode(1).open(path).expect("held")
    }

    #[cfg(windows)]
    #[test]
    fn a_removal_the_helper_stops_keeps_the_folder_finished_for_the_next_one() {
        let (root, work) = transaction("1.2.3");
        let install = root.join("Aurora Viewer");
        for name in [HELPER, "committed", "first-frame", "launching"] {
            fs::write(work.join(name), b"x").expect("transaction file");
        }
        fs::create_dir(work.join("prepared")).expect("prepared");
        // the helper's process still ending
        let helper = held(&work.join(HELPER));
        assert!(cleanup_work(&work, &install, &token_of(&work)).is_err());
        assert!(
            work.join("committed").exists() && work.join("plan.json").exists(),
            "nothing removed while the helper is held"
        );
        drop(helper);
        sweep_finished(&install);
        assert!(!work.exists(), "the next sweep finishes it");
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_an_older_version_left_half_removed_goes_once_its_helper_has_ended() {
        let (root, work) = transaction("1.2.3");
        let install = root.join("Aurora Viewer");
        // what `remove_dir_all` left: the markers gone, the helper and the rest kept
        for name in [HELPER, "launching", "splash-shown", "start-progress"] {
            fs::write(work.join(name), b"x").expect("transaction file");
        }
        fs::create_dir(work.join("prepared")).expect("prepared");
        let helper = held(&work.join(HELPER));
        sweep_finished(&install);
        assert!(
            work.join(HELPER).exists() && work.join("plan.json").exists(),
            "its helper may still run"
        );
        drop(helper);
        sweep_finished(&install);
        assert!(!work.exists());
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_folder_without_markers_goes_only_when_its_plan_names_this_installation_and_no_backup() {
        // its helper already gone
        let (root, work) = transaction("1.2.3");
        let install = root.join("Aurora Viewer");
        fs::create_dir(work.join("backup")).expect("backup");
        sweep_finished(&install);
        assert!(work.join("backup").exists(), "a previous installation stays");
        fs::remove_dir(work.join("backup")).expect("no backup");
        let other = root.join("Another Viewer");
        fs::create_dir_all(&other).expect("another installation");
        sweep_finished(&other);
        assert!(work.exists(), "another installation's transaction stays");
        sweep_finished(&install);
        assert!(!work.exists(), "this installation's goes");
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn the_sweep_at_start_makes_no_lock_and_leaves_a_running_update_alone() {
        let (root, work) = transaction("1.2.3");
        let install = root.join("Aurora Viewer");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(install.join(EXE), fs::Permissions::from_mode(0o755)).expect("executable");
        }
        fs::write(work.join("committed"), b"ok").expect("committed");
        let lock_file = lock_path(&install).expect("lock path");
        sweep_leftovers(&install);
        assert!(!lock_file.exists(), "never updated here: nothing made beside the folder");
        assert!(work.exists());
        // an update running holds the lock
        let update = lock(&install).expect("free");
        sweep_leftovers(&install);
        assert!(work.exists(), "left to the running update");
        drop(update);
        sweep_leftovers(&install);
        assert!(!work.exists());
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn an_update_prepared_during_the_sweep_at_start_waits_for_it() {
        let (root, _work) = transaction("1.2.3");
        let install = root.join("Aurora Viewer");
        let (started, sweep_started) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let sweep = {
            let install = install.clone();
            std::thread::spawn(move || {
                let _sweeping = SWEEPING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let held = lock(&install).expect("free");
                started.send(()).expect("started");
                released.recv().expect("released");
                drop(held);
            })
        };
        sweep_started.recv().expect("sweep started");
        assert!(lock(&install).is_err(), "another updater is refused at once");
        let (done, update_done) = std::sync::mpsc::channel();
        let update = {
            let install = install.clone();
            std::thread::spawn(move || done.send(lock_for_update(&install).is_ok()).expect("done"))
        };
        assert!(
            update_done.recv_timeout(Duration::from_millis(100)).is_err(),
            "the update waits for the sweep"
        );
        release.send(()).expect("release");
        assert_eq!(update_done.recv_timeout(Duration::from_secs(10)), Ok(true), "then takes the lock");
        sweep.join().expect("sweep");
        update.join().expect("update");
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[cfg(windows)]
    #[test]
    fn a_half_removed_folder_keeps_its_plan_while_a_file_is_held() {
        let (root, work) = transaction("1.2.3");
        let install = root.join("Aurora Viewer");
        // no marker, no helper: only its plan names it
        for name in ["launching", "splash-shown", "start-progress"] {
            fs::write(work.join(name), b"x").expect("transaction file");
        }
        // an antivirus reading one of them
        let read = held(&work.join("start-progress"));
        sweep_finished(&install);
        assert!(work.join("plan.json").exists(), "still named by its plan");
        drop(read);
        sweep_finished(&install);
        assert!(!work.exists());
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[cfg(windows)]
    #[test]
    fn the_lock_beside_the_installation_is_hidden() {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
        let (root, _work) = transaction("1.2.3");
        let install = root.join("Aurora Viewer");
        let path = lock_path(&install).expect("lock path");
        let hidden = || fs::metadata(&path).expect("lock").file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0;
        // an older version's lock, left visible
        fs::write(&path, b"").expect("old lock");
        assert!(!hidden());
        drop(lock(&install).expect("free"));
        assert!(hidden());
        // a hidden lock opens again: no truncation, which Windows refuses on it
        drop(lock(&install).expect("free again"));
        assert!(hidden());
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_viewer_the_helper_ended_before_its_first_frame_is_no_crash() {
        let wait = Duration::from_millis(50);
        // ended, the update rolled back
        let (root, work) = transaction("1.2.3");
        fs::write(work.join(FAILURE), "updated viewer did not render a frame").expect("failure");
        assert!(ended_by_update_at(&work, "1.2.3", wait));
        // another version's transaction: not ours to say
        assert!(!ended_by_update_at(&work, "1.2.4", wait));
        // the restoration failed: `backup` kept, no viewer relaunched and no
        // notice, so the crash window is reported
        fs::create_dir_all(work.join("backup")).expect("backup");
        assert!(!ended_by_update_at(&work, "1.2.3", wait));
        fs::remove_dir_all(work.join("backup")).expect("no backup");
        // no viewer in the installation: nothing was relaunched either
        let plan: Plan = serde_json::from_slice(&fs::read(work.join("plan.json")).expect("plan")).expect("parse");
        fs::remove_file(plan.install.join(EXE)).expect("no viewer");
        assert!(!ended_by_update_at(&work, "1.2.3", wait));
        fs::write(plan.install.join(EXE), b"previous").expect("viewer back");
        assert!(ended_by_update_at(&work, "1.2.3", wait));
        // a missing or unreadable plan: report
        fs::write(work.join("plan.json"), b"{ not json").expect("bad plan");
        assert!(!ended_by_update_at(&work, "1.2.3", wait));
        fs::remove_file(work.join("plan.json")).expect("no plan");
        assert!(!ended_by_update_at(&work, "1.2.3", wait));
        fs::remove_dir_all(&root).expect("cleanup");
        // a first frame was presented: the helper did not end it
        let (root, work) = transaction("1.2.3");
        let plan: Plan = serde_json::from_slice(&fs::read(work.join("plan.json")).expect("plan")).expect("parse");
        fs::write(work.join("first-frame"), format!("{}\n{}", plan.token, plan.version)).expect("frame");
        fs::write(work.join(FAILURE), "x").expect("failure");
        assert!(!ended_by_update_at(&work, "1.2.3", wait));
        fs::remove_dir_all(&root).expect("cleanup");
        // committed, or nothing said within the wait
        let (root, work) = transaction("1.2.3");
        fs::write(work.join("committed"), "").expect("committed");
        assert!(!ended_by_update_at(&work, "1.2.3", wait));
        fs::remove_file(work.join("committed")).expect("uncommit");
        assert!(!ended_by_update_at(&work, "1.2.3", wait));
        fs::remove_dir_all(&root).expect("cleanup");
        // the transaction folder removed during the wait: report
        let (root, work) = transaction("1.2.3");
        let gone = work.clone();
        let remover = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            fs::remove_dir_all(gone).expect("remove");
        });
        let start = Instant::now();
        assert!(!ended_by_update_at(&work, "1.2.3", Duration::from_secs(5)));
        assert!(start.elapsed() < Duration::from_secs(4), "it waited for the deadline");
        remover.join().expect("remover");
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn the_rollback_note_is_waited_for_while_the_installation_is_restored() {
        let (root, work) = transaction("1.2.3");
        let late = work.join(FAILURE);
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            fs::write(late, "updated viewer did not render a frame").expect("failure");
        });
        assert!(ended_by_update_at(&work, "1.2.3", Duration::from_secs(5)));
        writer.join().expect("writer");
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_folder_at_a_drive_root_is_refused_with_that_reason() {
        let error = validate_install(Path::new("/Aurora Viewer")).expect_err("refused");
        assert!(error.to_string().contains("drive root"), "{error:#}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_this_account_cannot_write_beside_is_refused_as_protected() {
        use std::os::unix::fs::PermissionsExt;
        // inside a package's sandbox the refusal comes first, before any probe
        if sandbox().is_some() {
            return;
        }
        let root = std::env::temp_dir().join(format!("aurora-updater-protected-{}", uuid::Uuid::new_v4()));
        let parent = root.join("parent");
        fs::create_dir_all(&parent).expect("test directory");
        let install = parent.join("install");
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o555)).expect("read-only");
        let writable = fs::write(parent.join("probe"), b"x").is_ok();
        let problem = self_update_problem(&install);
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).expect("writable again");
        if writable {
            // running as root: the permission bits refuse nothing
            let _ = fs::remove_file(parent.join("probe"));
            fs::remove_dir_all(&root).expect("cleanup");
            return;
        }
        assert!(matches!(problem, Some(crate::Failure::Protected)), "{problem:?}");
        assert!(self_update_problem(&install).is_none());
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_start_time_is_read_after_the_last_parenthesis_of_the_name() {
        let tail = "S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 987654 20 21";
        let state = parse_stat(&format!("4242 (aurora-viewer) {tail}")).expect("stat");
        assert!(!state.dead);
        assert_eq!(state.started, 987654);
        // a process may name itself with spaces and parentheses
        assert_eq!(parse_stat(&format!("4242 (a) b (c) {tail}")).map(|s| s.started), Some(987654));
        assert!(parse_stat(&format!("4242 (x) Z{}", &tail[1..])).is_some_and(|s| s.dead));
        assert!(parse_stat("4242 (aurora-viewer) S 1 2").is_none());
        assert!(parse_stat("").is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_helper_leaves_as_soon_as_its_parent_is_gone() {
        let mut child = Command::new("sleep").arg("30").spawn().expect("child");
        let parent = Parent::open(child.id()).expect("parent");
        assert!(
            process_state(child.id()).is_some_and(|state| !state.dead),
            "the parent is still running"
        );
        child.kill().expect("kill");
        child.wait().expect("reap");
        let start = Instant::now();
        parent.wait().expect("wait");
        assert!(start.elapsed() < Duration::from_secs(5), "the end was seen at once");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_parent_that_exited_but_was_not_reaped_yet_is_gone_too() {
        let mut child = Command::new("true").spawn().expect("child");
        let parent = Parent::open(child.id()).expect("parent");
        let start = Instant::now();
        // the test is the child's parent: it stays a zombie until reaped here
        while process_state(child.id()).is_some_and(|state| !state.dead) {
            assert!(start.elapsed() < Duration::from_secs(10), "the child never exited");
            std::thread::sleep(Duration::from_millis(10));
        }
        parent.wait().expect("wait");
        child.wait().expect("reap");
    }
}
