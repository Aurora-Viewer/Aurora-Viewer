//! NVIDIA DLSS installed from the viewer (Windows x86-64 and Linux x86-64,
//! a `dlss` build): after the user accepts NVIDIA's licence, the files
//! aurora-render's dlss.rs looks for are put in its folder, without the
//! user running anything outside the viewer. It does what
//! scripts/dlss-setup.ps1 and scripts/dlss-setup.sh do, with the same
//! sources and checks:
//!
//! - Windows: NVIDIA's signed Streamline release (windows.rs). Only the
//!   files the viewer needs are read out of the release's zip, by HTTP
//!   range requests (about 58 MB of its 276 MB), each checked against its
//!   SHA-256 and NVIDIA's signature;
//! - Linux: NVIDIA's DLSS SDK files, and sl-ngx (MIT) built against them
//!   with the system's `g++` (linux.rs).
//!
//! Every file comes from a pinned release or commit and is checked against
//! its SHA-256 before use; nothing of NVIDIA's is shipped with the viewer.
//! Streamline is started with the device, at start only, so DLSS draws
//! after a restart.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(windows)]
use windows as platform;

#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
mod linux;

/// NVIDIA's licence, as the user accepted it, in the folder (the scripts'
/// name for it).
const LICENCE_NAME: &str = "NVIDIA-DLSS-LICENSE.txt";

#[cfg_attr(windows, allow(dead_code))]
/// A file fetched by URL: its path under the release's base URL, where it
/// goes in the work folder, and what it must be.
struct Remote {
    path: &'static str,
    name: &'static str,
    size: u64,
    sha256: &'static str,
}

#[cfg_attr(windows, allow(dead_code))]
const fn remote(path: &'static str, name: &'static str, size: u64, sha256: &'static str) -> Remote {
    Remote { path, name, size, sha256 }
}

/// What the installation is doing, shown by the dialog in the user's language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Starting,
    Downloading,
    /// (Linux: sl-ngx built with g++)
    #[cfg_attr(windows, allow(dead_code))]
    Building,
    Installing,
}

/// Where the installation is, for the Preferences dialog.
#[derive(Clone, Debug, Default)]
pub enum State {
    /// Nothing asked.
    #[default]
    Idle,
    /// The licence is being fetched to be shown.
    Fetching,
    /// NVIDIA's licence, waiting for Accept or Cancel.
    Licence(Arc<Licence>),
    /// Downloading or building: which step, and how far (0..1).
    Working(Step, f32),
    /// The files are in place: a restart turns DLSS on.
    Done,
    Failed(String),
}

/// NVIDIA's licence: as shown, and as fetched (its bytes go in the folder
/// unchanged, so that `dlss-setup.sh --update` finds the same file as its
/// own download).
#[derive(Debug)]
pub struct Licence {
    pub shown: String,
    bytes: Vec<u8>,
}

#[derive(Default)]
pub struct Installer {
    state: Arc<Mutex<State>>,
}

impl Installer {
    pub fn state(&self) -> State {
        lock(&self.state).clone()
    }

    pub fn active(&self) -> bool {
        !matches!(self.state(), State::Idle)
    }

    /// The dialog closed. While fetching or working the dialog stays (each
    /// request gives up on a stalled connection, `Net::new`).
    pub fn close(&self) {
        let mut s = lock(&self.state);
        if !matches!(*s, State::Working(..) | State::Fetching) {
            // what the licence was read from, kept for Accept (a part of
            // it after a failed download)
            platform::forget();
            *s = State::Idle;
        }
    }

    /// "Install NVIDIA DLSS…": fetches the licence to show.
    pub fn ask(&self) {
        self.set(State::Fetching);
        let state = self.state.clone();
        spawn(
            move || {
                let bytes = platform::licence(&Net::new()?)?;
                let shown = String::from_utf8_lossy(&bytes).replace('\r', "");
                *lock(&state) = State::Licence(Arc::new(Licence { shown, bytes }));
                Ok(())
            },
            self.state.clone(),
        );
    }

    /// "Accept and install": downloads, checks and installs into `folder`.
    pub fn install(&self, folder: PathBuf) {
        let licence = match self.state() {
            State::Licence(l) => l,
            _ => return,
        };
        self.set(State::Working(Step::Starting, 0.0));
        let state = self.state.clone();
        spawn(
            move || {
                install(&folder, &licence.bytes, &state)?;
                *lock(&state) = State::Done;
                log::info!("DLSS: installed in {}", folder.display());
                Ok(())
            },
            self.state.clone(),
        );
    }

    /// Accept with nowhere to install (the renderer gave no folder).
    pub fn fail(&self, why: &str) {
        log::warn!("DLSS install: {why}");
        platform::forget();
        self.set(State::Failed(why.to_owned()));
    }

    fn set(&self, s: State) {
        *lock(&self.state) = s;
    }
}

impl Drop for Installer {
    /// The viewer quit on the licence: its zip is not kept for later.
    fn drop(&mut self) {
        if matches!(*lock(&self.state), State::Licence(_)) {
            platform::forget();
        }
    }
}

/// (a worker that panicked holds no lock: the state is still whole)
fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn spawn(work: impl FnOnce() -> Result<(), String> + Send + 'static, state: Arc<Mutex<State>>) {
    let thread = state.clone();
    let started = std::thread::Builder::new().name("dlss-install".into()).spawn(move || {
        // a panic fails the step instead of leaving the dialog on it
        let e = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
            Ok(Ok(())) => return,
            Ok(Err(e)) => e,
            Err(_) => String::from("the installer stopped unexpectedly"),
        };
        log::warn!("DLSS install: {e}");
        *lock(&thread) = State::Failed(e);
    });
    if let Err(e) = started {
        log::warn!("DLSS install: no thread: {e}");
        *lock(&state) = State::Failed(e.to_string());
    }
}

/// The installer thread's HTTP client, on a runtime of its own.
struct Net {
    rt: tokio::runtime::Runtime,
    client: reqwest::Client,
}

impl Net {
    fn new() -> Result<Self, String> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        // through the user's proxy setting, like every request of the viewer;
        // a stalled connection fails the step instead of holding the dialog
        // (no limit on the whole download: a slow link still gets there)
        let client = aurora_proxy::http_client(|b| {
            b.user_agent(aurora_version::user_agent())
                .connect_timeout(std::time::Duration::from_secs(30))
                .read_timeout(std::time::Duration::from_secs(60))
        })
        .map_err(|e| e.to_string())?;
        Ok(Self { rt, client })
    }

    #[cfg_attr(windows, allow(dead_code))]
    /// `base`/`r.path`, checked against its size and SHA-256.
    fn download(&self, base: &str, r: &Remote, mut progress: impl FnMut(u64)) -> Result<Vec<u8>, String> {
        let url = format!("{base}/{}", r.path);
        let name = r.path.rsplit('/').next().unwrap_or(r.path);
        let out = self.rt.block_on(async {
            let mut resp = self
                .client
                .get(&url)
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map_err(|e| format!("{name}: {e}"))?;
            let mut out = Vec::with_capacity(r.size as usize);
            while let Some(chunk) = resp.chunk().await.map_err(|e| format!("{name}: {e}"))? {
                out.extend_from_slice(&chunk);
                if out.len() as u64 > r.size {
                    return Err(format!("{name} is larger than expected"));
                }
                progress(out.len() as u64);
            }
            Ok(out)
        })?;
        if out.len() as u64 != r.size || sha256(&out) != r.sha256 {
            return Err(format!("{name} is not the file expected from {base}"));
        }
        Ok(out)
    }
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// What the platform's steps report: the step, and how far (0..1).
type Report<'a> = &'a dyn Fn(Step, f32);

/// The work folder, inside the folder (on its filesystem: each file then
/// moves in one step). Never the folder itself, nor a folder beside it
/// that is not the installer's: `AURORA_DLSS_DIR` may be `.`, `..` or a
/// drive's root, where a name derived from the folder's would be the
/// folder itself or one of the user's.
fn work_folder(folder: &Path) -> PathBuf {
    folder.join(".aurora-dlss-installing")
}

fn install(folder: &Path, licence: &[u8], state: &Mutex<State>) -> Result<(), String> {
    let report = |step: Step, f: f32| *lock(state) = State::Working(step, f);
    let work = work_folder(folder);
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let result = (|| {
        platform::prepare(&Net::new()?, &work, &report)?;
        std::fs::write(work.join(LICENCE_NAME), licence).map_err(|e| format!("{LICENCE_NAME}: {e}"))?;

        report(Step::Installing, 0.98);
        // (a rename replaces the file there, on Windows as on Linux: an
        // earlier install stays whole until its file is replaced)
        for name in platform::INSTALLED.into_iter().chain([LICENCE_NAME]) {
            let to = folder.join(name);
            std::fs::rename(work.join(name), &to).map_err(|e| format!("{}: {e}", to.display()))?;
        }
        // what an earlier setup left in the folder in their place
        platform::remove_old(folder);
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&work);
    platform::forget();
    result
}

/// A restart asked from the dialog, done as the viewer ends (main.rs).
static RESTART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn request_restart() {
    RESTART.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The quit asked with the restart was turned down (unsaved work, the exit
/// prompt): a later quit does not restart.
pub fn cancel_restart() {
    RESTART.store(false, std::sync::atomic::Ordering::Relaxed);
}

pub fn restart_requested() -> bool {
    RESTART.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::work_folder;
    use std::path::Path;

    #[test]
    fn the_work_folder_is_never_the_folder_nor_beside_it() {
        // `AURORA_DLSS_DIR` as `.`, `..`, a drive's root or a name with a
        // dot: the work folder, removed whole, is the installer's own
        for folder in [".", "..", "/", "C:\\", "dlss", "my.dlss", "a/b/"] {
            let folder = Path::new(folder);
            let work = work_folder(folder);
            assert_ne!(work, folder);
            assert_eq!(work.parent(), Some(folder), "{} is not inside {}", work.display(), folder.display());
            assert_eq!(work.file_name().and_then(|n| n.to_str()), Some(".aurora-dlss-installing"));
        }
    }
}
